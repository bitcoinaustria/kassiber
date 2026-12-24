//! Trezor, over the USB interface its firmware offers for this protocol. Of
//! its messages only those for one public account key exist here: no signing, no
//! settings, and a PIN or a passphrase is only ever entered on the device.
use super::{
    Problem,
    device::{Account, Wait, single},
};
use bitcoin::{
    NetworkKind,
    bip32::{ChildNumber, Fingerprint, Xpub},
    secp256k1::PublicKey,
};
use nusb::{
    DeviceInfo, Endpoint, MaybeFuture,
    transfer::{Buffer, In, Interrupt, Out},
};
use std::time::Duration;

/// Every model, the Model One included since its firmware left HID (then `0x534c:0x0001`)
/// for this interface.
const ID: (u16, u16) = (0x1209, 0x53c1);
const VENDOR_CLASS: u8 = 0xff;
const TICK: Duration = Duration::from_millis(200);
/// It introduces itself without a confirmation.
const ANSWER: Duration = Duration::from_secs(5);
const REPORT: usize = 64;
/// Every reply used here is far smaller.
const MAX_REPLY: usize = 16 * 1024;

// Message numbers of trezor-common's `messages.proto`.
const INITIALIZE: u16 = 0;
const FAILURE: u16 = 3;
const GET_PUBLIC_KEY: u16 = 11;
const PUBLIC_KEY: u16 = 12;
const FEATURES: u16 = 17;
const PIN_MATRIX_REQUEST: u16 = 18;
const CANCEL: u16 = 20;
const BUTTON_REQUEST: u16 = 26;
const BUTTON_ACK: u16 = 27;
const PASSPHRASE_REQUEST: u16 = 41;
const PASSPHRASE_ACK: u16 = 42;

const CAPABILITY_PASSPHRASE_ENTRY: u64 = 17;
const INVALID_PROTOCOL: u64 = 17;

/// The connected Trezors. Reads what the system knows, opens none.
pub(super) fn devices() -> Vec<DeviceInfo> {
    nusb::list_devices()
        .wait()
        .into_iter()
        .flatten()
        .filter(|d| (d.vendor_id(), d.product_id()) == ID)
        .collect()
}

pub(super) fn read(account: &Account, wait: &Wait) -> Result<String, Problem> {
    let mut link = Usb::open(single(devices().into_iter())?)?;
    let result = read_account(&mut link, account, wait);
    if wait.check().is_err() {
        // Nobody waits any more. Take the request off the device's screen.
        let _ = write(&mut link, CANCEL, &[]);
    }
    let (fingerprint, key) = result?;
    account.descriptor(fingerprint, key)
}

/// The 64-byte reports both directions use.
trait Link {
    fn write(&mut self, report: [u8; REPORT]) -> Result<(), Problem>;
    fn read(&mut self, wait: &Wait) -> Result<Vec<u8>, Problem>;
}

struct Usb {
    input: Endpoint<Interrupt, In>,
    output: Endpoint<Interrupt, Out>,
}

impl Usb {
    fn open(info: DeviceInfo) -> Result<Self, Problem> {
        let device = info.open().wait().map_err(|_| Problem::Busy)?;
        // macOS leaves a vendor device without a configuration.
        if device.active_configuration().is_err() {
            let set = device.set_configuration(1).wait();
            set.map_err(|_| Problem::Busy)?;
        }
        let interface = device
            .claim_interface(0)
            .wait()
            .map_err(|_| Problem::Busy)?;
        if interface
            .descriptor()
            .is_none_or(|d| d.class() != VENDOR_CLASS)
        {
            return Err(Problem::Other);
        }
        Ok(Self {
            input: interface.endpoint(0x81).map_err(|_| Problem::Other)?,
            output: interface.endpoint(0x01).map_err(|_| Problem::Other)?,
        })
    }
}

impl Link for Usb {
    fn write(&mut self, report: [u8; REPORT]) -> Result<(), Problem> {
        let done = self
            .output
            .transfer_blocking(report.to_vec().into(), Duration::from_secs(2));
        done.status.map_err(|_| Problem::NotFound)
    }

    fn read(&mut self, wait: &Wait) -> Result<Vec<u8>, Problem> {
        loop {
            wait.check()?;
            if self.input.pending() == 0 {
                self.input.submit(Buffer::new(REPORT));
            }
            if let Some(done) = self.input.wait_next_complete(TICK) {
                done.status.map_err(|_| Problem::NotFound)?;
                return Ok(done.buffer.into_vec());
            }
        }
    }
}

/// `?##`, the message number and length, then the message, split into reports
/// that each begin with `?`.
fn write(link: &mut impl Link, kind: u16, body: &[u8]) -> Result<(), Problem> {
    let mut message = b"##".to_vec();
    message.extend(kind.to_be_bytes());
    message.extend((body.len() as u32).to_be_bytes());
    message.extend(body);
    for chunk in message.chunks(REPORT - 1) {
        let mut report = [0; REPORT];
        report[0] = b'?';
        report[1..=chunk.len()].copy_from_slice(chunk);
        link.write(report)?;
    }
    Ok(())
}

fn receive(link: &mut impl Link, wait: &Wait) -> Result<(u16, Vec<u8>), Problem> {
    let first = link.read(wait)?;
    let (Some(b"?##"), Some(head)) = (first.get(..3), first.get(3..9)) else {
        return Err(Problem::Other);
    };
    let kind = u16::from_be_bytes([head[0], head[1]]);
    let length = u32::from_be_bytes([head[2], head[3], head[4], head[5]]) as usize;
    if length > MAX_REPLY {
        return Err(Problem::Other);
    }
    let mut body = first[9..].to_vec();
    while body.len() < length {
        match link.read(wait)?.split_first() {
            Some((b'?', rest)) if !rest.is_empty() => body.extend(rest),
            _ => return Err(Problem::Other),
        }
    }
    body.truncate(length);
    Ok((kind, body))
}

fn read_account(
    link: &mut impl Link,
    account: &Account,
    wait: &Wait,
) -> Result<(Fingerprint, Xpub), Problem> {
    write(link, INITIALIZE, &[])?;
    let quick = wait.shorter(ANSWER);
    let features = loop {
        match receive(link, &quick) {
            Ok((FEATURES, body)) => break body,
            // A Safe 7 speaks only its newer protocol, and says so.
            Ok((FAILURE, body)) if failure_code(&body) == Some(INVALID_PROTOCOL) => {
                return Err(Problem::Unsupported);
            }
            // An answer to an earlier, abandoned request.
            Ok(_) => {}
            Err(Problem::Timeout) => {
                wait.check()?;
                return Err(Problem::Other);
            }
            Err(problem) => return Err(problem),
        }
    };
    let (mut set_up, mut passphrase_entry) = (false, false);
    for field in fields(&features) {
        match field? {
            (12, Field::Number(n)) => set_up = n != 0,
            (30, Field::Number(n)) => passphrase_entry |= n == CAPABILITY_PASSPHRASE_ENTRY,
            // The same list, packed.
            (30, Field::Bytes(mut list)) => {
                while !list.is_empty() {
                    passphrase_entry |= varint(&mut list)? == CAPABILITY_PASSPHRASE_ENTRY;
                }
            }
            _ => {}
        }
    }
    if !set_up {
        return Err(Problem::NotSetUp);
    }
    let reply = public_key(link, &account.steps(), account, passphrase_entry, wait)?;
    let (root, node) = parse_public_key(&reply)?;
    let fingerprint = match root {
        Some(root) => root,
        // Older firmware does not name the master key. Its first child does.
        None => {
            let first = &account.steps()[..1];
            let reply = public_key(link, first, account, passphrase_entry, wait)?;
            let (_, first) = parse_public_key(&reply)?;
            if first.depth != 1 {
                return Err(Problem::Other);
            }
            u32::from_be_bytes(first.parent_fingerprint.to_bytes())
        }
    };
    Ok((fingerprint.to_be_bytes().into(), node))
}

/// Requests one public key and follows the device until it answers.
fn public_key(
    link: &mut impl Link,
    path: &[u32],
    account: &Account,
    passphrase_entry: bool,
    wait: &Wait,
) -> Result<Vec<u8>, Problem> {
    let mut request = Vec::new();
    for step in path {
        put_number(&mut request, 1, u64::from(*step));
    }
    // Shown and confirmed on the device, except for the bare fingerprint read.
    put_number(&mut request, 3, u64::from(path.len() == 3));
    let coin = if account.mainnet() {
        "Bitcoin"
    } else {
        "Testnet"
    };
    put_bytes(&mut request, 4, coin.as_bytes());
    // `InputScriptType`: the device names the account by it.
    let script = match path[0] & !(1 << 31) {
        84 => 3,
        49 => 4,
        86 => 5,
        _ => 0,
    };
    put_number(&mut request, 5, script);
    write(link, GET_PUBLIC_KEY, &request)?;
    loop {
        match receive(link, wait)? {
            (PUBLIC_KEY, body) => return Ok(body),
            (BUTTON_REQUEST, _) => write(link, BUTTON_ACK, &[])?,
            (PASSPHRASE_REQUEST, _) if passphrase_entry => {
                let mut on_device = Vec::new();
                put_number(&mut on_device, 3, 1);
                write(link, PASSPHRASE_ACK, &on_device)?;
            }
            // A Model One wants either typed on the computer.
            (kind @ (PIN_MATRIX_REQUEST | PASSPHRASE_REQUEST), _) => {
                write(link, CANCEL, &[])?;
                return Err(if kind == PIN_MATRIX_REQUEST {
                    Problem::Locked
                } else {
                    Problem::Passphrase
                });
            }
            (FAILURE, body) => return Err(failure(&body)),
            _ => return Err(Problem::Other),
        }
    }
}

/// A failure's code. Its message text stays out of the app.
fn failure_code(body: &[u8]) -> Option<u64> {
    fields(body).find_map(|f| match f {
        Ok((1, Field::Number(code))) => Some(code),
        _ => None,
    })
}

fn failure(body: &[u8]) -> Problem {
    match failure_code(body) {
        Some(4 | 6) => Problem::Refused,
        Some(5 | 7) => Problem::Locked,
        Some(11) => Problem::NotSetUp,
        Some(15) => Problem::Busy,
        _ => Problem::Other,
    }
}

/// The master key's fingerprint, if sent, and the key itself. Its parts are used
/// instead of the text form, whose prefix depends on the address type.
fn parse_public_key(body: &[u8]) -> Result<(Option<u32>, Xpub), Problem> {
    let (mut root, mut node) = (None, None);
    for field in fields(body) {
        match field? {
            (1, Field::Bytes(bytes)) => node = Some(bytes),
            (3, Field::Number(n)) => root = u32::try_from(n).ok(),
            _ => {}
        }
    }
    let (mut depth, mut parent, mut child) = (None, None, None);
    let (mut chain, mut key) = (None, None);
    for field in fields(node.ok_or(Problem::Other)?) {
        match field? {
            (1, Field::Number(n)) => depth = u8::try_from(n).ok(),
            (2, Field::Number(n)) => parent = u32::try_from(n).ok(),
            (3, Field::Number(n)) => child = u32::try_from(n).ok(),
            (4, Field::Bytes(b)) => chain = <[u8; 32]>::try_from(b).ok(),
            (6, Field::Bytes(b)) => key = PublicKey::from_slice(b).ok(),
            _ => {}
        }
    }
    let key = || {
        Some(Xpub {
            // The account sets the network.
            network: NetworkKind::Main,
            depth: depth?,
            parent_fingerprint: parent?.to_be_bytes().into(),
            child_number: ChildNumber::from(child?),
            public_key: key?,
            chain_code: chain?.into(),
        })
    };
    Ok((root, key().ok_or(Problem::Other)?))
}

// The part of protobuf these messages need: numbers and byte strings.

enum Field<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    while value > 0x7f {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn put_number(out: &mut Vec<u8>, field: u64, value: u64) {
    put_varint(out, field << 3);
    put_varint(out, value);
}

fn put_bytes(out: &mut Vec<u8>, field: u64, value: &[u8]) {
    put_varint(out, field << 3 | 2);
    put_varint(out, value.len() as u64);
    out.extend(value);
}

fn varint(bytes: &mut &[u8]) -> Result<u64, Problem> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = bytes.split_first().ok_or(Problem::Other)?;
        *bytes = rest;
        value |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Ok(value);
        }
    }
    Err(Problem::Other)
}

/// The fields of a message in order. Fixed-width ones are skipped; none is used.
fn fields(mut bytes: &[u8]) -> impl Iterator<Item = Result<(u64, Field<'_>), Problem>> {
    fn take<'a>(bytes: &mut &'a [u8], n: u64) -> Result<&'a [u8], Problem> {
        let n = usize::try_from(n).map_err(|_| Problem::Other)?;
        let (head, rest) = bytes.split_at_checked(n).ok_or(Problem::Other)?;
        *bytes = rest;
        Ok(head)
    }
    std::iter::from_fn(move || {
        if bytes.is_empty() {
            return None;
        }
        let mut next = || {
            let tag = varint(&mut bytes)?;
            let field = match tag & 7 {
                0 => Field::Number(varint(&mut bytes)?),
                1 => Field::Bytes(take(&mut bytes, 8)?),
                2 => {
                    let n = varint(&mut bytes)?;
                    Field::Bytes(take(&mut bytes, n)?)
                }
                5 => Field::Bytes(take(&mut bytes, 4)?),
                _ => return Err(Problem::Other),
            };
            Ok((tag >> 3, field))
        };
        let result = next();
        if result.is_err() {
            bytes = &[];
        }
        Some(result)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitcoin::hex::{DisplayHex, FromHex};
    use std::{collections::VecDeque, sync::atomic::AtomicBool};

    // Messages as the vendor's own library (trezor-client 0.1.6) writes them, with made-up
    // values and the published BCR-2020-015 account key.
    const TOUCH: &str = "0a097472657a6f722e696f100218082001320973796e746865746963380140016001800101aa010154f00101f00111";
    const MODEL_ONE: &str =
        "0a097472657a6f722e696f100218082001320973796e746865746963380140016001800101aa010154";
    const EMPTY: &str =
        "0a097472657a6f722e696f100218082001320973796e746865746963380140016000800101aa010154";
    const NODE: &str = "0a52080310d7c3f76a188080808008222072ede7334d5acf91c6fda622c205199c595a31f9218ed30792d301d5ee9e3a88322103fd433450b6924b4f7efdd5d1ed017d364be95ab2b592dc8bddb3b00c1c24f63f120b7a70756249676e6f726564";
    const ROOT: &str = "18d4ddd7bd03";
    const FIRST: &str = "0a53080110d4ddd7bd0318d480808008222072ede7334d5acf91c6fda622c205199c595a31f9218ed30792d301d5ee9e3a88322103fd433450b6924b4f7efdd5d1ed017d364be95ab2b592dc8bddb3b00c1c24f63f120b7a70756249676e6f726564";
    const DECLINED: &str = "0804120943616e63656c6c6564";
    const KEY: &str = "xpub6BkU445MSEBXbPjD3g2c2ch6mn8yy1SXXQUM7EwjgYiq6Wt1NDwDZ45npqWcV8uQC5oi2gHuVukoCoZZyT4HKq8EpotPMqGqxdZRuapCQ23";

    /// One queue of reports, and what was written.
    #[derive(Default)]
    struct Fake {
        reports: VecDeque<[u8; REPORT]>,
        sent: Vec<[u8; REPORT]>,
    }

    impl Link for Fake {
        fn write(&mut self, report: [u8; REPORT]) -> Result<(), Problem> {
            self.sent.push(report);
            Ok(())
        }
        fn read(&mut self, wait: &Wait) -> Result<Vec<u8>, Problem> {
            match self.reports.pop_front() {
                Some(report) => Ok(report.to_vec()),
                None => loop {
                    wait.check()?;
                },
            }
        }
    }

    fn device(replies: &[(u16, &str)]) -> Fake {
        let mut out = Fake::default();
        for (kind, body) in replies {
            write(&mut out, *kind, &Vec::from_hex(body).unwrap()).unwrap();
        }
        Fake {
            reports: out.sent.into(),
            sent: Vec::new(),
        }
    }

    /// The messages the app sent, split by the same rules.
    fn sent(device: Fake) -> Vec<(u16, String)> {
        let mut replay = Fake {
            reports: device.sent.into(),
            sent: Vec::new(),
        };
        let mut out = Vec::new();
        while !replay.reports.is_empty() {
            let (kind, body) = receive(&mut replay, &wait(&AtomicBool::new(true))).unwrap();
            out.push((kind, body.to_lower_hex_string()));
        }
        out
    }

    fn wait(live: &AtomicBool) -> Wait<'_> {
        Wait::new(live, Duration::from_millis(50))
    }

    fn read_from(device: &mut Fake) -> Result<(Fingerprint, Xpub), Problem> {
        let account = Account::new("p2wpkh", "main", "0").unwrap();
        read_account(device, &account, &wait(&AtomicBool::new(true)))
    }

    #[test]
    fn a_touch_model_asks_for_everything_on_its_own_screen() {
        let reply = format!("{NODE}{ROOT}");
        let mut trezor = device(&[
            (PUBLIC_KEY, FIRST), // left from an abandoned request
            (FEATURES, TOUCH),
            (BUTTON_REQUEST, "0813"),
            (PASSPHRASE_REQUEST, ""),
            (BUTTON_REQUEST, "080b"),
            (PUBLIC_KEY, &reply),
        ]);
        let (fingerprint, key) = read_from(&mut trezor).unwrap();
        assert_eq!(fingerprint.to_string(), "37b5eed4");
        assert_eq!(key.to_string(), KEY);
        // m/84'/0'/0', shown on the device, Bitcoin, native SegWit.
        let request = "08d48080800808808080800808808080800818012207426974636f696e2803".to_owned();
        let expected = [
            (INITIALIZE, ""),
            (GET_PUBLIC_KEY, request.as_str()),
            (BUTTON_ACK, ""),
            (PASSPHRASE_ACK, "1801"),
            (BUTTON_ACK, ""),
        ];
        assert_eq!(sent(trezor), expected.map(|(k, b)| (k, b.to_owned())));
    }

    #[test]
    fn older_firmware_names_the_master_key_through_its_first_child() {
        let mut trezor = device(&[
            (FEATURES, MODEL_ONE),
            (PUBLIC_KEY, NODE),
            (PUBLIC_KEY, FIRST),
        ]);
        let (fingerprint, key) = read_from(&mut trezor).unwrap();
        assert_eq!(fingerprint.to_string(), "37b5eed4");
        assert_eq!(key.to_string(), KEY);
        let sent = sent(trezor);
        // The second request is for m/84' and needs no confirmation.
        assert!(sent[2].1.starts_with("08d480808008") && sent[2].1.contains("1800"));
        let mut wrong = device(&[
            (FEATURES, MODEL_ONE),
            (PUBLIC_KEY, NODE),
            (PUBLIC_KEY, NODE),
        ]);
        assert_eq!(read_from(&mut wrong), Err(Problem::Other));
    }

    #[test]
    fn a_secret_wanted_from_the_computer_ends_the_read() {
        for (request, problem) in [
            (PIN_MATRIX_REQUEST, Problem::Locked),
            (PASSPHRASE_REQUEST, Problem::Passphrase),
        ] {
            let mut trezor = device(&[(FEATURES, MODEL_ONE), (request, "")]);
            assert_eq!(read_from(&mut trezor), Err(problem));
            assert_eq!(sent(trezor).last().unwrap(), &(CANCEL, String::new()));
        }
    }

    #[test]
    fn refusals_and_broken_replies_give_no_key() {
        let mut empty = device(&[(FEATURES, EMPTY)]);
        assert_eq!(read_from(&mut empty), Err(Problem::NotSetUp));
        assert_eq!(empty.sent.len(), 1);
        // Code 17, from a model with the newer protocol. It is not asked again.
        let mut newer = device(&[(FAILURE, "0811")]);
        assert_eq!(read_from(&mut newer), Err(Problem::Unsupported));
        assert_eq!(newer.sent.len(), 1);
        let private = format!("{}2a0100", &NODE[..4]);
        for (kind, body, problem) in [
            (FAILURE, DECLINED, Problem::Refused),
            (FAILURE, "", Problem::Other),
            (PUBLIC_KEY, "", Problem::Other),
            (PUBLIC_KEY, &NODE[..40], Problem::Other),
            (PUBLIC_KEY, &private, Problem::Other),
            (PUBLIC_KEY, "ffffffffffffffffffffffff", Problem::Other),
        ] {
            let mut trezor = device(&[(FEATURES, TOUCH), (kind, body)]);
            assert_eq!(read_from(&mut trezor), Err(problem), "{body}");
        }
        // Another protocol, a length nobody sends, a sequence cut short.
        let mut report = [0; REPORT];
        report[..9].copy_from_slice(b"?##\0\x11\xff\xff\xff\xff");
        for reports in [vec![[0; REPORT]], vec![report], vec![]] {
            let mut trezor = Fake {
                reports: reports.into(),
                ..Fake::default()
            };
            assert!(read_from(&mut trezor).is_err());
        }
    }
}
