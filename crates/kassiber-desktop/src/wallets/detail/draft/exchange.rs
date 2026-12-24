//! Represent the daemon's exact reviewed bytes for other wallets. No transaction
//! construction, merging or signing happens in these transport codecs.
use super::*;
pub(in crate::wallets) use crate::wallets::frames::Frames;
#[cfg(test)]
use crate::wallets::frames::{BLOCK, encode_qr, frame, qr};
use bitcoin::{
    base64::{Engine, engine::general_purpose::STANDARD},
    hex::{DisplayHex, FromHex},
};
const LIMIT: usize = 128 * 1024;
// Large replies can contain thousands of payment rows. Encode the two
// PSBTs compactly on the return trip to fit a single daemon request.
pub(super) fn wire(bytes: &[u8]) -> Value {
    Value::String(STANDARD.encode(bytes))
}

pub(super) fn bytes(v: &Value) -> Option<Vec<u8>> {
    let a = v.as_array().filter(|v| !v.is_empty() && v.len() <= LIMIT)?;
    a.iter().map(|n| u8::try_from(n.as_u64()?).ok()).collect()
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Format {
    Binary,
    V2,
    Base64,
    Hex,
    Transaction,
    Pdf,
}
pub(super) enum Destination {
    File(PathBuf, Format),
    Clipboard,
    PreviewTransaction,
    Qr,
    Ur,
}

impl Format {
    pub(super) fn filename(self) -> &'static str {
        match self {
            Self::Binary => "transaction.psbt",
            Self::V2 => "transaction-v2.psbt",
            Self::Base64 => "transaction.psbt.txt",
            Self::Hex => "transaction.psbt.hex",
            Self::Transaction => "transaction.hex",
            Self::Pdf => "transaction.pdf",
        }
    }
    fn encode(self, bytes: Vec<u8>, review: &Value) -> Option<Vec<u8>> {
        Some(match self {
            Self::Binary => bytes,
            Self::V2 => {
                let encoded = psbt_v2::PsbtV0::deserialize(&bytes)
                    .ok()?
                    .into_psbt()
                    .serialize();
                let normalized = normalize(&encoded)?;
                if bitcoin::Psbt::deserialize(&normalized).ok()?
                    != bitcoin::Psbt::deserialize(&bytes).ok()?
                {
                    return None;
                }
                encoded
            }
            Self::Base64 => STANDARD.encode(bytes).into_bytes(),
            Self::Hex => bytes.to_lower_hex_string().into_bytes(),
            Self::Pdf => {
                let encoded = review["pdf"]
                    .as_str()
                    .filter(|s| s.len() <= 4 * 1024 * 1024)?;
                let pdf = Vec::from_hex(encoded).ok()?;
                if !pdf.starts_with(b"%PDF-") {
                    return None;
                }
                pdf
            }
            Self::Transaction => transaction_hex::validated(review)?.0.as_bytes().to_vec(),
        })
    }
}

pub(super) fn decode_text(s: &str) -> Option<Vec<u8>> {
    if s.len() > LIMIT * 2 + 8 {
        return None;
    }
    let text = s.trim();
    if !text.starts_with("cHNidP")
        && !text
            .get(..10)
            .is_some_and(|s| s.eq_ignore_ascii_case("70736274ff"))
    {
        return None;
    }
    decode(text.as_bytes().to_vec())
}

pub(super) fn decode(bytes: Vec<u8>) -> Option<Vec<u8>> {
    if bytes.len() > LIMIT * 2 + 8 {
        return None;
    }
    let bytes = if bytes.starts_with(b"psbt\xff") {
        bytes
    } else {
        let text = std::str::from_utf8(&bytes).ok()?.trim();
        if text
            .get(..10)
            .is_some_and(|s| s.eq_ignore_ascii_case("70736274ff"))
        {
            Vec::from_hex(text).ok()?
        } else {
            STANDARD.decode(text).ok()?
        }
    };
    if bytes.len() > LIMIT || !bytes.starts_with(b"psbt\xff") {
        return None;
    }
    normalize(&bytes)
}
fn normalize(bytes: &[u8]) -> Option<Vec<u8>> {
    if psbt_v2::PsbtV0::deserialize(bytes).is_ok() {
        return Some(bytes.to_vec());
    }
    let psbt = psbt_v2::Psbt::deserialize(bytes).ok()?;
    let data = psbt_v2::PsbtV0::from_psbt(psbt.into()).ok()?.serialize();
    (data.len() <= LIMIT).then_some(data)
}

pub(super) fn deliver(a: &mut App, destination: Destination, review: &Value) {
    let Some(f) = &mut a.wallets.detail.draft else {
        return;
    };
    let bytes = bytes(&review["psbt"]).filter(|v| v.len() <= LIMIT && v.starts_with(b"psbt\xff"));
    let Some(bytes) = bytes else {
        f.error = Some(t("connections:draft.writeError"));
        return;
    };
    match destination {
        Destination::PreviewTransaction => {
            transaction_hex::show(a, review);
        }
        Destination::Clipboard => {
            if f.exporting {
                f.copy_pending = Some(zeroize::Zeroizing::new(STANDARD.encode(bytes)));
            }
        }
        Destination::Qr | Destination::Ur => {
            f.qr = if matches!(destination, Destination::Ur) {
                Frames::ur(&bytes, "crypto-psbt")
            } else {
                Frames::new(bytes)
            };
            if f.qr.is_none() {
                f.error = Some(t("connections:draft.writeError"));
            }
        }
        Destination::File(path, format) => {
            if format
                .encode(bytes, review)
                .is_some_and(|data| write_new(&path, &data).is_ok())
            {
                f.exporting = false;
                files::saved(
                    a,
                    &path,
                    if format == Format::Pdf {
                        files::Kind::ReceiptPdf
                    } else {
                        files::Kind::Payment
                    },
                );
            } else {
                f.error = Some(t("connections:draft.writeError"));
            }
        }
    }
}

pub(super) fn back(a: &mut App) {
    if let Some(f) = &mut a.wallets.detail.draft {
        f.qr = None;
        f.copy_pending = None;
        f.exporting = false;
        f.target = None;
        f.error = None;
    }
}

pub(super) fn menu(tk: &Tk, f: &Form, sharing: bool, items: &mut Vec<El>, buttons: &mut Vec<El>) {
    if let Some(qr) = &f.qr {
        items.push(qr.display(tk));
        if qr.parts.len() > 1 {
            buttons.push(
                button(
                    tk,
                    "export-pause",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t(if qr.paused {
                        "connections:draft.resume"
                    } else {
                        "connections:draft.pause"
                    }),
                    true,
                )
                .on_press(|a: &mut App| {
                    if let Some(q) = a.wallets.detail.draft.as_mut().and_then(|f| f.qr.as_mut()) {
                        q.paused = !q.paused;
                    }
                }),
            );
        }
    } else {
        let mut list = col().w_full();
        for (format, label, icon, detail) in [
            (Some(Format::Binary), "binary", &I::FILE_DOWN, ".psbt"),
            (None, "copyPsbt", &I::COPY, "Base64"),
            (None, "qr", &I::SCAN_LINE, "BBQr"),
            (None, "ur", &I::SCAN_LINE, "BC-UR"),
            (Some(Format::V2), "v2", &I::FILE_DOWN, "BIP 370"),
            (Some(Format::Base64), "base64", &I::FILE_TEXT, ".txt"),
            (Some(Format::Hex), "hex", &I::FILE_TEXT, ".psbt.hex"),
            (Some(Format::Transaction), "raw", &I::FILE_CHECK, ".hex"),
            (Some(Format::Pdf), "receipt", &I::FILE_TEXT, "PDF"),
        ] {
            if format == Some(Format::V2) {
                list = list
                    .children(sharing.then(|| {
                        page::choice(
                            tk,
                            "wd-invite-peer".into(),
                            &I::NETWORK,
                            &t("connections:peer.invite"),
                            "LAN",
                        )
                        .on_press(peer::send)
                    }))
                    .child(
                        button(
                            tk,
                            "export-more",
                            Variant::Ghost,
                            Size::Sm,
                            Some(if f.more_formats {
                                &I::CHEVRON_UP
                            } else {
                                &I::CHEVRON_DOWN
                            }),
                            &t("connections:advanced.formats"),
                            true,
                        )
                        .on_press(|a: &mut App| {
                            if let Some(f) = &mut a.wallets.detail.draft
                                && f.exporting
                                && f.qr.is_none()
                            {
                                f.more_formats = !f.more_formats;
                            }
                        }),
                    );
            }
            if (!f.more_formats
                && matches!(format, Some(Format::V2 | Format::Base64 | Format::Hex)))
                || (format == Some(Format::Transaction) && f.step() != 3)
            {
                continue;
            }
            if label == "receipt" {
                list = list.child(crate::wallets::workspace::divider(tk));
            }
            let title = if label == "receipt" {
                t("connections:advanced.receipt")
            } else {
                t(&format!("connections:draft.{label}"))
            };
            let item = page::choice(tk, format!("export-{label}"), icon, &title, detail);
            list = list.child(if let Some(format) = format {
                item.on_press(move |a: &mut App, tx: &mut Tx| save(a, tx, format))
            } else {
                item.on_press(move |a: &mut App| {
                    request(
                        a,
                        Action::Save(match label {
                            "ur" => Destination::Ur,
                            "copyPsbt" => Destination::Clipboard,
                            _ => Destination::Qr,
                        }),
                    )
                })
            });
        }
        items.push(list);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn psbt_transport_roundtrips_and_rejects_other_files() {
        let tx = bitcoin::Transaction {
            version: bitcoin::transaction::Version::TWO,
            lock_time: bitcoin::absolute::LockTime::ZERO,
            input: vec![bitcoin::TxIn::default()],
            output: vec![bitcoin::TxOut {
                value: bitcoin::Amount::from_sat(1000),
                script_pubkey: bitcoin::ScriptBuf::new(),
            }],
        };
        let data = bitcoin::Psbt::from_unsigned_tx(tx).unwrap().serialize();
        let upgraded = Format::V2.encode(data.clone(), &Value::Null).unwrap();
        assert_ne!(data, upgraded);
        for raw in [&data, &upgraded] {
            assert_eq!(
                decode_text(&format!(" {}\r\n", STANDARD.encode(raw))).unwrap(),
                data
            );
            assert_eq!(decode_text(&raw.to_lower_hex_string()).unwrap(), data);
        }
        assert!(decode_text(&" ".repeat(LIMIT * 2 + 9)).is_none());
        assert!(decode_text("not a PSBT").is_none());
        assert!(decode_text("70736274ffnothex").is_none());
        assert_eq!(decode(upgraded).unwrap(), data);
        for mut frames in [
            Frames::new(data.clone()).unwrap(),
            Frames::ur(&data, "crypto-psbt").unwrap(),
            Frames::ur(&vec![42; 1200], "crypto-psbt").unwrap(),
        ] {
            let mut c = crate::wallets::airgap::Collector::default();
            let n = frames.parts.len();
            frames.parts.reverse();
            let mut result = None;
            for part in frames.parts {
                assert!(qr(&part).is_some());
                result = c
                    .push(&part, crate::wallets::airgap::Purpose::Payment)
                    .unwrap();
            }
            assert_eq!(
                result.unwrap(),
                if n > 4 { vec![42; 1200] } else { data.clone() }
            );
        }
        for format in [Format::Binary, Format::Base64, Format::Hex] {
            let encoded = format.encode(data.clone(), &Value::Null).unwrap();
            assert_eq!(decode(encoded).unwrap(), data);
        }
        assert!(decode(b"deadbeef".to_vec()).is_none());
        assert!(decode(b"cHNidP8=garbage".to_vec()).is_none());
        let mut too_big = data.clone();
        too_big.resize(LIMIT + 1, 0);
        assert!(decode(too_big).is_none());
        assert!(Format::Transaction.encode(data, &Value::Null).is_none());
    }
    #[test]
    fn version_2_files_keep_the_scripts_of_nested_change() {
        let witness = bitcoin::ScriptBuf::from_bytes(vec![0x51]);
        let redeem = witness.to_p2wsh();
        let tx = bitcoin::Transaction {
            version: bitcoin::transaction::Version::TWO,
            lock_time: bitcoin::absolute::LockTime::ZERO,
            input: vec![bitcoin::TxIn::default()],
            output: vec![bitcoin::TxOut {
                value: bitcoin::Amount::from_sat(1000),
                script_pubkey: redeem.to_p2sh(),
            }],
        };
        let mut psbt = bitcoin::Psbt::from_unsigned_tx(tx).unwrap();
        // A signer needs both scripts to recognise a "3..." output as change.
        psbt.outputs[0].redeem_script = Some(redeem);
        psbt.outputs[0].witness_script = Some(witness);
        let data = psbt.serialize();
        let upgraded = Format::V2.encode(data, &Value::Null).unwrap();
        let back = bitcoin::Psbt::deserialize(&decode(upgraded).unwrap()).unwrap();
        assert_eq!(back, psbt);
    }
    #[test]
    fn late_imports_are_ignored_before_reading_any_data() {
        let mut a = super::super::page::tests::payment();
        let stale = ImportBinding::current(&a).unwrap();
        let f = a.wallets.detail.draft.as_mut().unwrap();
        f.review.as_mut().unwrap()["signed_by"] = json!(["different"]);
        stale.finish(&mut a, || panic!("stale signer"));
        let stale = ImportBinding::current(&a).unwrap();
        a.wallets.detail.draft.as_mut().unwrap().exporting = true;
        stale.finish(&mut a, || panic!("different panel"));
        back(&mut a);
        let stale = ImportBinding::current(&a).unwrap();
        a.locked = true;
        stale.finish(&mut a, || panic!("locked"));
        assert!(a.wallets.detail.draft.as_ref().unwrap().pending.is_none());
    }

    #[test]
    fn navigating_back_drops_a_revalidated_copy_before_the_next_frame() {
        let mut a = super::super::page::tests::payment();
        let bytes = b"psbt\xffexample";
        a.wallets.detail.draft.as_mut().unwrap().exporting = true;
        deliver(&mut a, Destination::Clipboard, &json!({"psbt":bytes}));
        let f = a.wallets.detail.draft.as_ref().unwrap();
        assert_eq!(
            f.copy_pending.as_ref().unwrap().as_str(),
            STANDARD.encode(bytes)
        );
        back(&mut a);
        assert!(
            a.wallets
                .detail
                .draft
                .as_ref()
                .unwrap()
                .copy_pending
                .is_none()
        );
    }

    #[test]
    fn bbqr_parts_are_equal_except_last_and_preserve_every_byte() {
        assert_eq!(frame(b"psbt\xff", 0), "B$HP010070736274FF");
        let data = (0..LIMIT).map(|i| i as u8).collect::<Vec<_>>();
        let mut decoded = vec![];
        for i in 0..data.len().div_ceil(BLOCK) {
            let text = frame(&data, i);
            assert_eq!(
                usize::from_str_radix(&text[4..6], 36).unwrap(),
                data.len().div_ceil(BLOCK)
            );
            assert_eq!(usize::from_str_radix(&text[6..8], 36).unwrap(), i);
            decoded.extend(Vec::from_hex(&text[8..]).unwrap());
        }
        assert_eq!(decoded, data);
        assert_eq!(encode_qr(&data, 0).unwrap().width(), 57);
        assert_eq!(encode_qr(&data, data.len() / BLOCK).unwrap().width(), 57);
    }
}
