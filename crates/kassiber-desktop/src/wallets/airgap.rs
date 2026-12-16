//! Offline interchange shared by the key and payment dialogs. A scanner
//! belongs to one open form. Dropping that form also stops camera capture.
use super::add::{bbqr, camera};
use super::script::Script;
use crate::{i18n::t, theme::Tk};
use rune::{El, col, el, row, text};
use std::collections::BTreeMap;

#[cfg(target_os = "linux")]
pub(super) mod linux;
pub(super) mod output;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Purpose {
    Payment,
    #[cfg(feature = "pro")]
    Address,
    #[cfg(feature = "pro")]
    Invitation,
    #[cfg(feature = "pro")]
    Books,
    #[cfg(feature = "pro")]
    Queue,
    Wallet,
    Signer(Script),
}

const LIMIT: usize = 128 * 1024;
#[derive(Default)]
pub(super) struct Collector {
    header: Option<String>,
    frames: BTreeMap<usize, String>,
    ur: ur::Decoder,
    count: usize,
    total: usize,
    attempts: usize,
}
impl Collector {
    pub fn progress(&self) -> Option<(usize, usize)> {
        self.header.as_ref().map(|_| (self.count, self.total))
    }
    // Limit both the wire index and the CBOR fountain metadata before any
    // reconstruction. Do not mix types, conflicting frames or messages.
    pub fn push(&mut self, value: &str, purpose: Purpose) -> Result<Option<Vec<u8>>, ()> {
        let payment = purpose == Purpose::Payment;
        let v = value.trim();
        if v.is_empty() || v.len() > 4096 || !v.is_ascii() {
            return Err(());
        }
        #[cfg(feature = "pro")]
        if purpose == Purpose::Queue {
            return (v.len() <= 512 && v.starts_with("kassiber-queue:1:"))
                .then(|| Some(v.as_bytes().to_vec()))
                .ok_or(());
        }
        #[cfg(feature = "pro")]
        if purpose == Purpose::Books {
            return (v.len() <= 512
                && (v.starts_with("kassiber-setup:2:") || v.starts_with("kassiber-books:1:")))
            .then(|| Some(v.as_bytes().to_vec()))
            .ok_or(());
        }
        #[cfg(feature = "pro")]
        if purpose == Purpose::Invitation {
            return (v.len() <= 160 && v.starts_with("kassiber-psbt:1:"))
                .then(|| Some(v.as_bytes().to_vec()))
                .ok_or(());
        }
        #[cfg(feature = "pro")]
        if purpose == Purpose::Address {
            if v.get(..8)
                .is_some_and(|s| s.eq_ignore_ascii_case("bitcoin:"))
                || v.parse::<bitcoin::Address<bitcoin::address::NetworkUnchecked>>()
                    .is_ok()
            {
                return Ok(Some(v.as_bytes().to_vec()));
            }
            return Err(());
        }
        let lower = v.to_ascii_lowercase();
        let data = if lower.starts_with("ur:") {
            let (kind, _) = lower.split_once('/').ok_or(())?;
            if !matches!(
                (kind, payment),
                ("ur:crypto-psbt" | "ur:psbt", true)
                    | (
                        "ur:bytes"
                            | "ur:crypto-output"
                            | "ur:crypto-hdkey"
                            | "ur:hdkey"
                            | "ur:crypto-account"
                            | "ur:account",
                        false
                    )
            ) {
                return Err(());
            }
            if self.header.get_or_insert_with(|| kind.to_owned()) != kind {
                return Err(());
            }
            let (ty, part) = ur::decode(v).map_err(|_| ())?;
            let payload = if ty == ur::ur::Kind::SinglePart {
                if self.total != 0 {
                    return Err(());
                }
                part
            } else {
                let mut d = minicbor::Decoder::new(&part);
                if d.array().ok() != Some(Some(5)) {
                    return Err(());
                }
                let seq = d.u32().map_err(|_| ())?;
                let count = d.u32().map_err(|_| ())? as usize;
                let len = d.u32().map_err(|_| ())? as usize;
                d.u32().map_err(|_| ())?;
                let block = d.bytes().map_err(|_| ())?.len();
                if seq == 0
                    || !(1..=1024).contains(&count)
                    || !(1..=LIMIT + 8).contains(&len)
                    || block == 0
                    || len.div_ceil(block) != count
                    || d.position() != part.len()
                    || self.attempts >= count * 5 + 32
                {
                    return Err(());
                }
                self.attempts += 1;
                self.ur.receive(v).map_err(|_| ())?;
                self.total = count;
                self.count = self.ur.resolved_fragment_count().unwrap_or_default();
                let Some(data) = self.ur.message().map_err(|_| ())? else {
                    return Ok(None);
                };
                data
            };
            if kind == "ur:crypto-output" {
                if purpose != Purpose::Wallet {
                    return Err(());
                }
                return Ok(Some(output::decode(&payload).ok_or(())?.into_bytes()));
            }
            if kind.ends_with("hdkey") || kind.ends_with("account") {
                // Match exactly one public account for the selected script.
                return Ok(Some(
                    account(&payload, kind.ends_with("account"), purpose)?.into_bytes(),
                ));
            }
            let mut d = minicbor::Decoder::new(&payload);
            let bytes = d.bytes().map_err(|_| ())?;
            if d.position() != payload.len() {
                return Err(());
            }
            bytes.to_vec()
        } else if lower.starts_with("b$") {
            let part = v.to_ascii_uppercase();
            let header = part.get(..6).ok_or(())?;
            let kind = header.as_bytes()[3];
            if !(if payment {
                kind == b'P'
            } else {
                matches!(kind, b'J' | b'U' | b'B')
            }) || self.header.get_or_insert_with(|| header.to_owned()) != header
            {
                return Err(());
            }
            let n = usize::from_str_radix(&header[4..], 36).map_err(|_| ())?;
            let i = usize::from_str_radix(part.get(6..8).ok_or(())?, 36).map_err(|_| ())?;
            if i >= n || part.len() < 9 || self.frames.get(&i).is_some_and(|s| s != &part) {
                return Err(());
            }
            self.frames.insert(i, part);
            if self.frames.values().map(String::len).sum::<usize>() > 300_000 {
                return Err(());
            }
            self.total = n;
            self.count = self.frames.len();
            if self.count < n {
                return Ok(None);
            }
            let parts = self.frames.values().map(String::as_str).collect::<Vec<_>>();
            bbqr::decode_bytes(&parts).map_err(|_| ())?.1
        } else if self.header.is_none() {
            v.as_bytes().to_vec()
        } else {
            return Err(());
        };
        if data.is_empty() || data.len() > LIMIT {
            return Err(());
        }
        Ok(Some(data))
    }
}

// BC-UR registry HDKey and Account. Require explicit public key, chain
// code, source fingerprint and a supported hardened account path.
fn account(input: &[u8], wrapped: bool, purpose: Purpose) -> Result<String, ()> {
    let Purpose::Signer(script) = purpose else {
        return Err(());
    };
    if !wrapped {
        return public_key(input, None, script);
    }
    // A BCR-2020-015 export can include legacy, wrapped SegWit and Taproot
    // alongside the two native SegWit accounts. Never pick by array order.
    let mut d = minicbor::Decoder::new(input);
    if d.map().ok() != Some(Some(2)) || d.u8().ok() != Some(1) {
        return Err(());
    }
    let fp = d.u32().map_err(|_| ())?;
    if d.u8().ok() != Some(2) {
        return Err(());
    }
    let n = d
        .array()
        .ok()
        .flatten()
        .filter(|n| (1..=32).contains(n))
        .ok_or(())?;
    let mut found = None;
    for _ in 0..n {
        let start = d.position();
        d.skip().map_err(|_| ())?;
        let item = &input[start..d.position()];
        let mut tags = minicbor::Decoder::new(item);
        let mut tag = tags.tag().map_err(|_| ())?.as_u64();
        if tag == 308 {
            tag = tags.tag().map_err(|_| ())?.as_u64();
        }
        let expected: &[u64] = match script {
            Script::Wpkh => &[404],
            Script::Pkh => &[403],
            Script::ShWpkh => &[400, 404],
            Script::Tr => &[409],
            Script::Sh => &[400, 410],
            Script::Wsh => &[401, 410],
            Script::ShWsh => &[400, 401, 410],
        };
        if tag != expected[0]
            || !expected[1..]
                .iter()
                .all(|n| tags.tag().is_ok_and(|tag| tag.as_u64() == *n))
        {
            continue;
        }
        if tags.tag().map_err(|_| ())?.as_u64() != 303 || found.is_some() {
            return Err(());
        }
        found = Some(public_key(&item[tags.position()..], Some(fp), script)?);
    }
    if d.position() != input.len() {
        return Err(());
    }
    found.ok_or(())
}

fn public_key(input: &[u8], root: Option<u32>, script: Script) -> Result<String, ()> {
    use bitcoin::bip32::{ChildNumber, Xpub};
    use minicbor::data::Type;
    let mut d = minicbor::Decoder::new(input);
    if d.datatype().ok() == Some(Type::Tag)
        && !matches!(d.tag().map_err(|_| ())?.as_u64(), 303 | 40303)
    {
        return Err(());
    }
    let mut key = None;
    let mut chain = None;
    let mut path = vec![];
    let mut fp = None;
    let mut parent = None;
    let mut test = None;
    let mut prev = 0;
    for _ in 0..d.map().ok().flatten().filter(|n| *n <= 10).ok_or(())? {
        let k = d.u8().map_err(|_| ())?;
        if k <= prev {
            return Err(());
        }
        prev = k;
        match k {
            1 | 2 => {
                if d.bool().ok() != Some(false) {
                    return Err(());
                }
            }
            3 => {
                let b = d.bytes().map_err(|_| ())?;
                if b.len() != 33 {
                    return Err(());
                }
                key = Some(bitcoin::secp256k1::PublicKey::from_slice(b).map_err(|_| ())?)
            }
            4 => chain = Some(<[u8; 32]>::try_from(d.bytes().map_err(|_| ())?).map_err(|_| ())?),
            5 | 6 => {
                let tag = d.tag().map_err(|_| ())?.as_u64();
                if !matches!((k, tag), (5, 305 | 40305) | (6, 304 | 40304)) {
                    return Err(());
                }
                let mut last = 0;
                for _ in 0..d.map().ok().flatten().filter(|v| *v <= 3).ok_or(())? {
                    let id = d.u8().map_err(|_| ())?;
                    if id <= last {
                        return Err(());
                    }
                    last = id;
                    match (k, id) {
                        (5, 1) if d.u32().ok() == Some(0) => {}
                        (5, 2) => test = Some(d.u32().map_err(|_| ())?),
                        (6, 1) => {
                            let n = d
                                .array()
                                .ok()
                                .flatten()
                                .filter(|n| matches!(n, 2 | 6 | 8))
                                .ok_or(())?;
                            for _ in 0..n / 2 {
                                let v = d.u32().map_err(|_| ())?;
                                if v >= 1 << 31 || d.bool().ok() != Some(true) {
                                    return Err(());
                                }
                                path.push(v)
                            }
                        }
                        (6, 2) => fp = Some(d.u32().map_err(|_| ())?),
                        (6, 3) if d.u32().ok() == Some(path.len() as u32) => {}
                        _ => return Err(()),
                    }
                }
            }
            8 => parent = Some(d.u32().map_err(|_| ())?),
            9 | 10 => {
                d.str().map_err(|_| ())?;
            }
            _ => return Err(()),
        }
    }
    let coin = path.get(1).copied().or(test).unwrap_or_default();
    if d.position() != input.len()
        || coin > 1
        || test.is_some_and(|n| n != coin)
        || path != script.standard(coin, path.get(2).copied().unwrap_or_default())
        || (root.is_some() && fp.is_some() && root != fp)
    {
        return Err(());
    }
    let fp = fp.or(root).ok_or(())?;
    let x = Xpub {
        network: if coin == 0 {
            bitcoin::NetworkKind::Main
        } else {
            bitcoin::NetworkKind::Test
        },
        depth: path.len() as u8,
        parent_fingerprint: parent.ok_or(())?.to_be_bytes().into(),
        child_number: ChildNumber::from_hardened_idx(*path.last().ok_or(())?).map_err(|_| ())?,
        public_key: key.ok_or(())?,
        chain_code: chain.ok_or(())?.into(),
    };
    let path = path.iter().map(|n| format!("/{n}'")).collect::<String>();
    Ok(format!("[{fp:08x}{path}]{x}"))
}

#[derive(Default)]
pub(crate) struct Scan {
    collector: Collector,
    surface: Option<rune::NativeSurface>,
    camera: Option<camera::Camera>,
    started: bool,

    inbox: camera::Inbox,
    pub error: Option<String>,
    last: String,
}
impl Scan {
    pub fn start() -> Self {
        let mut s = Self::default();
        let surface = rune::NativeSurface::new();
        if let Some(w) = crate::native::waker() {
            surface.set_waker(w)
        }

        s.camera = Some(camera::start(None, surface.clone(), s.inbox.clone()));
        s.surface = Some(surface);
        s
    }
    pub fn poll(&mut self, purpose: Purpose) -> (bool, Option<Vec<u8>>) {
        let events = self.inbox.drain();
        let changed = !events.is_empty();
        for event in events {
            match event {
                camera::Event::Started(_) => self.started = true,
                camera::Event::Failed(error) => {
                    self.camera = None;

                    self.surface = None;
                    self.error = Some(t(if error == camera::DENIED {
                        "connections:scanner.messages.cameraDenied"
                    } else {
                        "connections:pro.noCamera"
                    }));
                    break;
                }
                camera::Event::Decoded(value) if value != self.last => {
                    self.last = value;
                    match self.collector.push(&self.last, purpose) {
                        Ok(Some(bytes)) => return (true, Some(bytes)),
                        Ok(None) => self.error = None,
                        Err(()) => {
                            self.error = Some(t("connections:pro.badQr"));
                            self.collector = Collector::default();
                        }
                    }
                }
                _ => {}
            }
        }
        (changed, None)
    }
    pub fn panel(&self, tk: &Tk) -> El {
        let mut body = col().w_full().gap(tk.r(0.65));
        if self.camera.is_some() && !self.started {
            body = body.child(super::detail::ui::helper(
                tk,
                &t("connections:scanner.status.startingCamera"),
            ));
        } else if let Some(surface) = &self.surface {
            let side = tk.r(17.0);
            body = body.child(
                row().w_full().center().child(
                    el().size(side, side)
                        .native_surface(surface, rune::SurfaceFit::Fill)
                        .a11y_hidden(),
                ),
            );
        }
        if self.collector.total > 0 {
            body = body.child(
                row().w_full().center().gap(tk.r(0.6)).child(
                    text(format!(
                        "{} / {}",
                        self.collector.count, self.collector.total
                    ))
                    .font(tk.tsm(600.))
                    .color(tk.fg),
                ),
            )
        }
        if let Some(msg) = &self.error {
            body = body.child(super::detail::ui::helper(tk, msg))
        }
        body
    }
}

// Native open-file fallback accepts a PNG or JPEG containing one frame,
// or a newline-separated capture of an entire QR sequence.
pub(super) fn read(path: &std::path::Path, purpose: Purpose) -> Option<Vec<u8>> {
    let bytes = super::pro::read_file(path, 8 * 1024 * 1024)?;
    decode_file(bytes, purpose)
}

fn decode_file(bytes: Vec<u8>, purpose: Purpose) -> Option<Vec<u8>> {
    let limit = if purpose == Purpose::Payment {
        256 * 1024 + 2
    } else {
        32768
    };
    let text = if bytes.starts_with(b"\x89PNG") || bytes.starts_with(b"\xff\xd8") {
        let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .ok()?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(4096);
        limits.max_image_height = Some(4096);
        limits.max_alloc = Some(64 * 1024 * 1024);
        reader.limits(limits);
        let gray = reader.decode().ok()?.into_luma8();
        let mut codes = quircs::Quirc::default();
        let mut iter = codes.identify(gray.width() as usize, gray.height() as usize, &gray);
        let code = iter.next()?.ok()?.decode().ok()?.payload;
        if iter.next().is_some() {
            return None;
        }
        code
    } else {
        bytes
    };
    if text
        .get(..3)
        .is_some_and(|s| s.eq_ignore_ascii_case(b"ur:"))
        || text.get(..2).is_some_and(|s| s.eq_ignore_ascii_case(b"B$"))
    {
        let mut c = Collector::default();
        let mut lines = std::str::from_utf8(&text).ok()?.lines().peekable();
        while let Some(line) = lines.next() {
            if let Some(result) = c.push(line, purpose).ok()? {
                return (lines.peek().is_none() && result.len() <= limit).then_some(result);
            }
        }
        return None;
    }
    (text.len() <= limit).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use minicbor::data::Tag;

    fn sample(types: &[u8], private: bool) -> String {
        let mut b = Vec::new();
        let mut e = minicbor::Encoder::new(&mut b);
        e.map(2)
            .unwrap()
            .u8(1)
            .unwrap()
            .u32(0x01234567)
            .unwrap()
            .u8(2)
            .unwrap()
            .array(types.len() as u64)
            .unwrap();
        for &script in types {
            e.tag(Tag::new(308)).unwrap();
            let path: &[u32] = match script {
                44 => {
                    e.tag(Tag::new(403)).unwrap();
                    &[44, 1, 7]
                }
                49 => {
                    e.tag(Tag::new(400)).unwrap().tag(Tag::new(404)).unwrap();
                    &[49, 1, 7]
                }
                86 => {
                    e.tag(Tag::new(409)).unwrap();
                    &[86, 1, 7]
                }
                48 => {
                    e.tag(Tag::new(401)).unwrap().tag(Tag::new(410)).unwrap();
                    &[48, 1, 7, 2]
                }
                84 => {
                    e.tag(Tag::new(404)).unwrap();
                    &[84, 1, 7]
                }
                _ => {
                    e.tag(Tag::new(403)).unwrap().map(0).unwrap();
                    continue;
                }
            };
            let pk = bitcoin::secp256k1::constants::GENERATOR_X;
            let mut key = vec![2];
            key.extend(pk);
            e.tag(Tag::new(303))
                .unwrap()
                .map(5)
                .unwrap()
                .u8(2)
                .unwrap()
                .bool(private)
                .unwrap()
                .u8(3)
                .unwrap()
                .bytes(&key)
                .unwrap()
                .u8(4)
                .unwrap()
                .bytes(&[0x1b; 32])
                .unwrap()
                .u8(6)
                .unwrap()
                .tag(Tag::new(304))
                .unwrap()
                .map(1)
                .unwrap()
                .u8(1)
                .unwrap()
                .array(path.len() as u64 * 2)
                .unwrap();
            for index in path {
                e.u32(*index).unwrap().bool(true).unwrap();
            }
            e.u8(8).unwrap().u32(123).unwrap();
        }
        ur::try_encode(&b, &ur::Type::Custom("crypto-account")).unwrap()
    }

    #[test]
    fn denied_camera_drops_preview_and_offers_recovery() {
        let mut scan = Scan {
            surface: Some(rune::NativeSurface::new()),
            ..Default::default()
        };
        scan.inbox
            .push(camera::Event::Failed(camera::DENIED.to_owned()));
        assert_eq!(scan.poll(Purpose::Payment), (true, None));
        assert!(scan.surface.is_none() && scan.camera.is_none());
        assert_eq!(
            scan.error,
            Some(t("connections:scanner.messages.cameraDenied"))
        );
    }

    #[test]
    fn accounts_match_exactly_one_selected_script() {
        let v = sample(&[44, 84, 48, 49, 86], false);
        for (purpose, prefix) in [
            (Purpose::Signer(Script::Pkh), "[01234567/44'/1'/7']tpub"),
            (Purpose::Signer(Script::ShWpkh), "[01234567/49'/1'/7']tpub"),
            (Purpose::Signer(Script::Tr), "[01234567/86'/1'/7']tpub"),
            (Purpose::Signer(Script::Wpkh), "[01234567/84'/1'/7']tpub"),
            (Purpose::Signer(Script::Wsh), "[01234567/48'/1'/7'/2']tpub"),
        ] {
            let key = Collector::default().push(&v, purpose).unwrap().unwrap();
            assert!(std::str::from_utf8(&key).unwrap().starts_with(prefix));
        }
        for v in [
            sample(&[84, 84], false),
            sample(&[48], false),
            sample(&[84], true),
        ] {
            assert!(
                Collector::default()
                    .push(&v, Purpose::Signer(Script::Wpkh))
                    .is_err()
            );
        }
        assert!(Collector::default().push(&v, Purpose::Payment).is_err());
    }

    #[test]
    fn qr_image_and_sequences_do_not_mix_payloads() {
        let frame = "B$HU0100616263";
        let code = qr_code::QrCode::new(frame.as_bytes()).unwrap();
        let side = (code.width() + 8) as u32 * 6;
        let img = image::GrayImage::from_fn(side, side, |x, y| {
            let (x, y) = ((x / 6) as usize, (y / 6) as usize);
            let inside = 4..4 + code.width();
            let black = inside.contains(&x)
                && inside.contains(&y)
                && code[(x - 4, y - 4)] == qr_code::Color::Dark;
            image::Luma([if black { 0 } else { 255 }])
        });
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png).unwrap();
        assert_eq!(
            decode_file(png.into_inner(), Purpose::Wallet).unwrap(),
            b"abc"
        );
        assert!(decode_file(format!("{frame}\n{frame}").into_bytes(), Purpose::Wallet).is_none());
        let mut c = Collector::default();
        assert!(c.push("B$HU020061", Purpose::Wallet).unwrap().is_none());
        assert!(c.push("B$HU020062", Purpose::Wallet).is_err());
        assert!(c.push("B$HP020162", Purpose::Wallet).is_err());
    }
}
