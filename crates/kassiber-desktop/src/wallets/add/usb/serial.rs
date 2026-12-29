//! Jade and Specter DIY, which speak over a USB serial port. Only the public
//! reads exist here. In particular the Jade request that unlocks it through a
//! PIN server on the network does not, so a locked Jade stays locked.
use super::{
    Problem,
    device::{Account, Device, Wait, single},
};
use bitcoin::bip32::{Fingerprint, Xpub};
use minicbor::{Decoder, Encoder};
use serialport::{SerialPortInfo, SerialPortType};
use std::{
    io::{ErrorKind, Read, Write},
    time::Duration,
};

/// One read on the port, after which a cancelled job notices.
const TICK: Duration = Duration::from_millis(200);
/// How long a device that needs no confirmation may take to say anything.
const ANSWER: Duration = Duration::from_secs(5);
const MAX_REPLY: usize = 16 * 1024;

const SPECTER: (u16, u16) = (0xf055, 0x9802);
/// Blockstream's own list. All but the last two are general USB serial chips,
/// which other hardware uses too.
const JADE: [(u16, u16); 6] = [
    (0x10c4, 0xea60),
    (0x1a86, 0x55d4),
    (0x0403, 0x6001),
    (0x1a86, 0x7523),
    (0x303a, 0x4001),
    (0x303a, 0x1001),
];

fn ids(model: Device) -> &'static [(u16, u16)] {
    match model {
        Device::Jade => &JADE,
        Device::Specter => std::slice::from_ref(&SPECTER),
        _ => &[],
    }
}

fn names(model: Device, ports: Vec<SerialPortInfo>) -> Vec<String> {
    ports
        .into_iter()
        .filter(|p| match &p.port_type {
            SerialPortType::UsbPort(usb) => ids(model).contains(&(usb.vid, usb.pid)),
            _ => false,
        })
        .map(|p| p.port_name)
        // macOS lists every port twice. Opening the `tty` one waits for a modem.
        .filter(|name| !name.starts_with("/dev/tty."))
        .collect()
}

/// The ports that may belong to this model. Lists them without opening one.
pub(super) fn ports(model: Device) -> Vec<String> {
    names(model, serialport::available_ports().unwrap_or_default())
}

pub(super) fn read(model: Device, account: &Account, wait: &Wait) -> Result<String, Problem> {
    let name = single(ports(model).into_iter())?;
    let jade = model == Device::Jade;
    // DTR low while RTS is high restarts a Jade, and Linux raises both on opening. So RTS
    // goes down first, and `dtr_on_open` stays unset. Specter answers only with DTR raised.
    let mut port = serialport::new(name, if jade { 115_200 } else { 9_600 })
        .timeout(TICK)
        .open()
        .map_err(|_| Problem::Busy)?;
    port.write_request_to_send(false)
        .and_then(|()| port.write_data_terminal_ready(!jade))
        // It opened, so nobody else has it. Opening it again could disturb another device.
        .map_err(|_| Problem::Other)?;
    let (fingerprint, key) = if jade {
        read_jade(&mut port, account, wait)?
    } else {
        read_specter(&mut port, account, wait)?
    };
    account.descriptor(fingerprint, key)
}

/// Appends what the device sent since the last call. A tick without data is no
/// error, so the caller can look at its deadline.
fn receive(port: &mut impl Read, buffer: &mut Vec<u8>) -> Result<(), Problem> {
    let mut chunk = [0; 1024];
    match port.read(&mut chunk) {
        // The end of the stream: the device is gone.
        Ok(0) => return Err(Problem::NotFound),
        Ok(n) => buffer.extend_from_slice(&chunk[..n]),
        Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
        Err(_) => return Err(Problem::NotFound),
    }
    if buffer.len() > MAX_REPLY {
        return Err(Problem::Other);
    }
    Ok(())
}

/// Without a flush: that waits for the device without a time limit.
fn send(port: &mut impl Write, bytes: &[u8]) -> Result<(), Problem> {
    port.write_all(bytes).map_err(|_| Problem::NotFound)
}

/// Jade's CBOR messages: `{id, method, params}` out, `{id, result | error}` back.
fn read_jade(
    port: &mut (impl Read + Write),
    account: &Account,
    wait: &Wait,
) -> Result<(Fingerprint, Xpub), Problem> {
    let info = jade_call(port, 1, "get_version_info", None, &wait.shorter(ANSWER));
    let info = info.map_err(|p| match p {
        // Another serial device, or none that talks.
        Problem::Timeout | Problem::Other => Problem::NotFound,
        p => p,
    })?;
    match jade_text(&info, Some("JADE_STATE"))?.as_str() {
        "READY" | "TEMP" => {}
        "LOCKED" => return Err(Problem::Locked),
        "UNINIT" | "UNSAVED" => return Err(Problem::NotSetUp),
        _ => return Err(Problem::Other),
    }
    let network = if account.mainnet() {
        "mainnet"
    } else {
        "testnet"
    };
    let mut key = |id, path: &[u32]| -> Result<Xpub, Problem> {
        let reply = jade_call(port, id, "get_xpub", Some((network, path)), wait)?;
        jade_text(&reply, None)?.parse().map_err(|_| Problem::Other)
    };
    let master = key(2, &[])?;
    Ok((master.fingerprint(), key(3, &account.steps())?))
}

/// Sends a request and returns the encoded result.
fn jade_call(
    port: &mut (impl Read + Write),
    id: u32,
    method: &str,
    xpub: Option<(&str, &[u32])>,
    wait: &Wait,
) -> Result<Vec<u8>, Problem> {
    // Unlike the request before this app started, so its late answer is not taken for ours.
    let id = format!("{:x}-{id}", std::process::id());
    let mut request = Vec::new();
    let mut e = Encoder::new(&mut request);
    e.map(if xpub.is_some() { 3 } else { 2 })
        .and_then(|e| e.str("id")?.str(&id)?.str("method")?.str(method))
        .expect("written to memory");
    if let Some((network, path)) = xpub {
        e.str("params")
            .and_then(|e| {
                e.map(2)?
                    .str("network")?
                    .str(network)?
                    .str("path")?
                    .encode(path)
            })
            .expect("written to memory");
    }
    send(port, &request)?;
    let mut buffer = Vec::new();
    loop {
        let mut d = Decoder::new(&buffer);
        match d.skip() {
            Ok(()) => {
                let end = d.position();
                if let Some(result) = jade_reply(&buffer[..end], &id)? {
                    return Ok(result);
                }
                buffer.drain(..end);
            }
            Err(e) if e.is_end_of_input() => {
                wait.check()?;
                receive(port, &mut buffer)?;
            }
            Err(_) => return Err(Problem::Other),
        }
    }
}

/// The result of the answer to `id`; None for any other message.
fn jade_reply(message: &[u8], id: &str) -> Result<Option<Vec<u8>>, Problem> {
    let other = |_| Problem::Other;
    let mut d = Decoder::new(message);
    let (mut ours, mut result, mut error) = (false, None, None);
    for _ in 0..d.map().map_err(other)?.ok_or(Problem::Other)? {
        match d.str().map_err(other)? {
            "id" => ours = d.str().map_err(other)? == id,
            "result" => {
                let start = d.position();
                d.skip().map_err(other)?;
                result = Some(message[start..d.position()].to_vec());
            }
            "error" => {
                for _ in 0..d.map().map_err(other)?.ok_or(Problem::Other)? {
                    if d.str().map_err(other)? == "code" {
                        error = Some(d.i32().map_err(other)?);
                    } else {
                        d.skip().map_err(other)?;
                    }
                }
            }
            _ => d.skip().map_err(other)?,
        }
    }
    if !ours {
        return Ok(None);
    }
    match (error, result) {
        (Some(-32000), _) => Err(Problem::Refused),
        (Some(-32002), _) => Err(Problem::Locked),
        (Some(-32003), _) => Err(Problem::Network),
        (None, Some(result)) => Ok(Some(result)),
        _ => Err(Problem::Other),
    }
}

/// A text result, or the text in one field of a result.
fn jade_text(result: &[u8], field: Option<&str>) -> Result<String, Problem> {
    let other = |_| Problem::Other;
    let mut d = Decoder::new(result);
    if let Some(field) = field {
        let mut fields = d.map().map_err(other)?.ok_or(Problem::Other)?;
        while fields > 0 && d.str().map_err(other)? != field {
            d.skip().map_err(other)?;
            fields -= 1;
        }
        if fields == 0 {
            return Err(Problem::Other);
        }
    }
    d.str().map(str::to_owned).map_err(other)
}

/// Specter DIY's text lines: a request, `ACK`, then one line with the answer.
fn read_specter(
    port: &mut (impl Read + Write),
    account: &Account,
    wait: &Wait,
) -> Result<(Fingerprint, Xpub), Problem> {
    let fingerprint = specter_call(port, "fingerprint", wait)?;
    let fingerprint = fingerprint.parse().map_err(|_| Problem::Other)?;
    let path = account.path().replace('\'', "h");
    let key = specter_call(port, &format!("xpub m/{path}"), wait)?;
    Ok((fingerprint, key.parse().map_err(|_| Problem::Other)?))
}

fn specter_call(
    port: &mut (impl Read + Write),
    request: &str,
    wait: &Wait,
) -> Result<String, Problem> {
    // The empty lines end whatever an earlier request left unfinished.
    send(port, format!("\r\n\r\n{request}\r\n").as_bytes())?;
    let mut buffer = Vec::new();
    // It acknowledges at once, but only while unlocked with USB turned on.
    let ack = specter_line(port, &mut buffer, &wait.shorter(ANSWER)).map_err(|p| match p {
        Problem::Timeout => Problem::Locked,
        p => p,
    })?;
    if ack != "ACK" {
        return Err(Problem::Other);
    }
    let answer = specter_line(port, &mut buffer, wait)?;
    match answer.strip_prefix("error:").map(str::trim) {
        None => Ok(answer),
        Some("User cancelled") => Err(Problem::Refused),
        Some(_) => Err(Problem::Other),
    }
}

fn specter_line(
    port: &mut impl Read,
    buffer: &mut Vec<u8>,
    wait: &Wait,
) -> Result<String, Problem> {
    loop {
        while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buffer.drain(..=end).collect();
            let line = String::from_utf8(line).map_err(|_| Problem::Other)?;
            if !line.trim().is_empty() {
                return Ok(line.trim().to_owned());
            }
        }
        wait.check()?;
        receive(port, buffer)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::VecDeque, io, sync::atomic::AtomicBool};

    const MASTER: &str = "xpub661MyMwAqRbcFW31YEwpkMuc5THy2PSt5bDMsktWQcFF8syAmRUapSCGu8ED9W6oDMSgv6Zz8idoc4a6mr8BDzTJY47LJhkJ8UB7WEGuduB";
    const KEY: &str = "xpub6BkU445MSEBXbPjD3g2c2ch6mn8yy1SXXQUM7EwjgYiq6Wt1NDwDZ45npqWcV8uQC5oi2gHuVukoCoZZyT4HKq8EpotPMqGqxdZRuapCQ23";

    /// A device that answers each request with the next reply, a few bytes at a time.
    struct Fake {
        replies: VecDeque<Vec<u8>>,
        out: VecDeque<u8>,
        sent: Vec<Vec<u8>>,
    }

    impl Fake {
        fn new(replies: impl IntoIterator<Item = Vec<u8>>) -> Self {
            Self {
                replies: replies.into_iter().collect(),
                out: VecDeque::new(),
                sent: Vec::new(),
            }
        }
    }

    impl Write for Fake {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.sent.push(bytes.to_vec());
            self.out
                .extend(self.replies.pop_front().unwrap_or_default());
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Read for Fake {
        fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
            let n = self.out.len().min(7).min(into.len());
            if n == 0 {
                return Err(ErrorKind::TimedOut.into());
            }
            for (to, from) in into.iter_mut().zip(self.out.drain(..n)) {
                *to = from;
            }
            Ok(n)
        }
    }

    fn account() -> Account {
        Account::new("p2wpkh", "main", "0").unwrap()
    }

    fn with<T>(limit: Duration, test: impl FnOnce(&Wait) -> T) -> T {
        test(&Wait::new(&AtomicBool::new(true), limit))
    }

    fn cbor(id: u32, body: impl FnOnce(&mut Encoder<&mut Vec<u8>>)) -> Vec<u8> {
        let mut out = Vec::new();
        let mut e = Encoder::new(&mut out);
        let id = format!("{:x}-{id}", std::process::id());
        e.map(2).unwrap().str("id").unwrap().str(&id).unwrap();
        body(&mut e);
        out
    }

    fn state(state: &str) -> Vec<u8> {
        cbor(1, |e| {
            e.str("result").unwrap().map(2).unwrap();
            e.str("JADE_VERSION").unwrap().str("1.0.31").unwrap();
            e.str("JADE_STATE").unwrap().str(state).unwrap();
        })
    }

    fn text(id: u32, value: &str) -> Vec<u8> {
        cbor(id, |e| {
            e.str("result").unwrap().str(value).unwrap();
        })
    }

    fn failure(id: u32, code: i32) -> Vec<u8> {
        cbor(id, |e| {
            e.str("error").unwrap().map(2).unwrap();
            e.str("code").unwrap().i32(code).unwrap();
            e.str("message").unwrap().str("secret detail").unwrap();
        })
    }

    #[test]
    fn a_ready_jade_gives_its_fingerprint_and_the_account() {
        // An answer to somebody else's earlier request comes first.
        let mut first = text(99, "stale");
        first.extend(state("READY"));
        let mut jade = Fake::new([first, text(2, MASTER), text(3, KEY)]);
        let (fingerprint, key) =
            with(ANSWER, |wait| read_jade(&mut jade, &account(), wait)).unwrap();
        assert_eq!(fingerprint, MASTER.parse::<Xpub>().unwrap().fingerprint());
        assert_eq!(key.to_string(), KEY);
        // The whole conversation: no unlock, no PIN, nothing but these reads.
        let methods: Vec<String> = jade
            .sent
            .iter()
            .map(|r| jade_text(r, Some("method")).unwrap())
            .collect();
        assert_eq!(methods, ["get_version_info", "get_xpub", "get_xpub"]);
        let request = String::from_utf8_lossy(&jade.sent[2]).into_owned();
        assert!(request.contains("mainnet") && !request.contains("testnet"));
        let path: Vec<u32> = {
            let bytes = &jade.sent[2];
            let at = bytes.windows(4).position(|w| w == b"path").unwrap() + 4;
            Decoder::new(&bytes[at..]).decode().unwrap()
        };
        assert_eq!(path, [0x8000_0054, 0x8000_0000, 0x8000_0000]);
    }

    #[test]
    fn a_locked_or_empty_jade_is_left_alone() {
        for (reply, problem) in [
            (state("LOCKED"), Problem::Locked),
            (state("UNINIT"), Problem::NotSetUp),
            (state("UNSAVED"), Problem::NotSetUp),
            (b"\xffnoise".to_vec(), Problem::NotFound),
        ] {
            let mut jade = Fake::new([reply]);
            let result = with(ANSWER, |wait| read_jade(&mut jade, &account(), wait));
            assert_eq!(result.unwrap_err(), problem);
            assert_eq!(jade.sent.len(), 1, "{problem:?}");
        }
    }

    #[test]
    fn jade_errors_become_the_next_step() {
        for (code, problem) in [
            (-32000, Problem::Refused),
            (-32002, Problem::Locked),
            (-32003, Problem::Network),
            (-32603, Problem::Other),
        ] {
            let mut jade = Fake::new([state("READY"), failure(2, code)]);
            let result = with(ANSWER, |wait| read_jade(&mut jade, &account(), wait));
            assert_eq!(result.unwrap_err(), problem);
        }
    }

    #[test]
    fn a_specter_answers_in_lines() {
        let line = |text: &str| format!("ACK\r\n{text}\r\n").into_bytes();
        let mut specter = Fake::new([line("bd16bee5"), line(KEY)]);
        let (fingerprint, key) =
            with(ANSWER, |wait| read_specter(&mut specter, &account(), wait)).unwrap();
        assert_eq!(fingerprint.to_string(), "bd16bee5");
        assert_eq!(key.to_string(), KEY);
        assert_eq!(specter.sent[1], b"\r\n\r\nxpub m/84h/0h/0h\r\n");
        for (reply, problem) in [
            (line("error: User cancelled"), Problem::Refused),
            (line("error: something private"), Problem::Other),
            (line("no fingerprint"), Problem::Other),
            (b"hello\r\n".to_vec(), Problem::Other),
        ] {
            let mut specter = Fake::new([reply]);
            let result = with(ANSWER, |wait| read_specter(&mut specter, &account(), wait));
            assert_eq!(result.unwrap_err(), problem);
        }
    }

    #[test]
    fn silence_ends_at_the_deadline_and_a_flood_at_its_limit() {
        let short = Duration::from_millis(20);
        let silent = with(short, |wait| {
            read_specter(&mut Fake::new([]), &account(), wait)
        });
        assert_eq!(silent.unwrap_err(), Problem::Locked);
        let mut endless = vec![0x5a, 0, 1, 0, 0];
        endless.resize(MAX_REPLY + 100, b'a');
        let flood = with(ANSWER, |wait| {
            jade_call(&mut Fake::new([endless]), 1, "get_xpub", None, wait)
        });
        assert_eq!(flood.unwrap_err(), Problem::Other);
        // An unplugged device ends the read at once.
        let gone = with(ANSWER, |wait| {
            specter_line(&mut io::empty(), &mut Vec::new(), wait)
        });
        assert_eq!(gone.unwrap_err(), Problem::NotFound);
        // A cancelled job stops waiting.
        let gone = AtomicBool::new(false);
        let mut jade = Fake::new([]);
        let result = jade_call(&mut jade, 1, "get_xpub", None, &Wait::new(&gone, ANSWER));
        assert_eq!(result.unwrap_err(), Problem::Other);
    }

    #[test]
    fn ports_are_matched_by_their_usb_ids_and_listed_once() {
        let port = |name: &str, vid, pid| SerialPortInfo {
            port_name: name.into(),
            port_type: SerialPortType::UsbPort(serialport::UsbPortInfo {
                vid,
                pid,
                serial_number: None,
                manufacturer: None,
                product: None,
            }),
        };
        let all = || {
            vec![
                port("/dev/cu.usbmodem1", 0xf055, 0x9802),
                port("/dev/tty.usbmodem1", 0xf055, 0x9802),
                port("/dev/ttyACM0", 0x303a, 0x4001),
                port("COM3", 0x1234, 0x5678),
                SerialPortInfo {
                    port_name: "/dev/ttyS0".into(),
                    port_type: SerialPortType::Unknown,
                },
            ]
        };
        assert_eq!(names(Device::Specter, all()), ["/dev/cu.usbmodem1"]);
        assert_eq!(names(Device::Jade, all()), ["/dev/ttyACM0"]);
        assert!(names(Device::Trezor, all()).is_empty());
    }
}
