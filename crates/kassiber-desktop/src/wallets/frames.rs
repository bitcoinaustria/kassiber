//! Shared offline QR rendering for public wallet configurations and Pro PSBTs.
use super::detail::ui;
use crate::theme::Tk;
use bitcoin::hex::DisplayHex;
use qr_code::{EcLevel, QrCode, Version, bits::Bits};
use rune::{Color, Shape, canvas};
use rune::{El, Tx, col, row};
use std::time::{Duration, Instant};

// BBQr H (uppercase hex), P (PSBT). Fixed version 10-L fits 395 alphanumeric
// characters. 180 bytes per frame keeps even the largest file within ZZ parts.
pub(in crate::wallets) const BLOCK: usize = 180;
const INTERVAL: Duration = Duration::from_millis(330);
fn pair(value: usize) -> String {
    const DIGITS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    [DIGITS[value / 36] as char, DIGITS[value % 36] as char]
        .into_iter()
        .collect()
}
pub(in crate::wallets) fn frame(data: &[u8], index: usize) -> String {
    let count = data.len().div_ceil(BLOCK);
    let slice = &data[index * BLOCK..((index + 1) * BLOCK).min(data.len())];
    format!(
        "B$HP{}{}{}",
        pair(count),
        pair(index),
        slice.to_upper_hex_string()
    )
}
#[cfg(all(test, feature = "pro"))]
pub(in crate::wallets) fn encode_qr(data: &[u8], index: usize) -> Option<QrCode> {
    qr(&frame(data, index))
}
pub(in crate::wallets) fn qr(value: &str) -> Option<QrCode> {
    let mut bits = Bits::new(Version::Normal(10));
    bits.push_alphanumeric_data(value.as_bytes()).ok()?;
    bits.push_terminator(EcLevel::L).ok()?;
    QrCode::with_bits(bits, EcLevel::L).ok()
}
pub(in crate::wallets) struct Frames {
    pub(in crate::wallets) parts: Vec<String>,
    label: &'static str,
    current: QrCode,
    index: usize,
    last: Instant,
    pub(in crate::wallets) paused: bool,
}
impl Frames {
    pub(in crate::wallets) fn plain(value: &str) -> Option<Self> {
        if value.is_empty() || value.len() > 1400 {
            return None;
        }
        let current = QrCode::new(value.as_bytes()).ok()?;
        Some(Self {
            current,
            parts: vec![value.to_string()],
            index: 0,
            paused: true,
            last: Instant::now(),
            label: "QR",
        })
    }

    #[cfg(feature = "pro")]
    pub(in crate::wallets) fn address(tk: &Tk, address: &str) -> Option<El> {
        Self::address_sized(tk, address, 15.)
    }

    #[cfg(feature = "pro")]
    pub(in crate::wallets) fn address_sized(tk: &Tk, address: &str, size: f32) -> Option<El> {
        let current = QrCode::new(address.as_bytes()).ok()?;
        let view = Self {
            current,
            index: 0,
            last: Instant::now(),
            paused: true,
            label: "",
            parts: Vec::new(),
        };
        Some(view.image(tk, size))
    }
    #[cfg(feature = "pro")]
    pub(in crate::wallets) fn new(data: Vec<u8>) -> Option<Self> {
        if data.is_empty() || data.len() > 128 * 1024 {
            return None;
        }
        Self::parts(
            (0..data.len().div_ceil(BLOCK))
                .map(|i| frame(&data, i))
                .collect(),
            "BBQr",
        )
    }
    pub(in crate::wallets) fn wallet(data: &str, as_ur: bool) -> Option<Self> {
        if data.is_empty() || data.len() > 32768 {
            return None;
        }
        if as_ur {
            return Self::ur(data.as_bytes(), "bytes");
        }
        Self::parts(
            (0..data.len().div_ceil(BLOCK))
                .map(|i| frame(data.as_bytes(), i).replacen("B$HP", "B$HU", 1))
                .collect(),
            "BBQr",
        )
    }
    pub(in crate::wallets) fn ur(bytes: &[u8], kind: &str) -> Option<Self> {
        let mut cbor = Vec::new();
        minicbor::Encoder::new(&mut cbor).bytes(bytes).ok()?;
        Self::registry(&cbor, kind)
    }
    pub(in crate::wallets) fn registry(cbor: &[u8], kind: &str) -> Option<Self> {
        let mut enc = ur::Encoder::new(cbor, 132, kind).ok()?;
        let parts = if enc.fragment_count() == 1 {
            vec![
                ur::try_encode(cbor, &ur::Type::Custom(kind))
                    .ok()?
                    .to_ascii_uppercase(),
            ]
        } else {
            (0..enc.fragment_count())
                .map(|_| Some(enc.next_part().ok()?.to_ascii_uppercase()))
                .collect::<Option<Vec<_>>>()?
        };
        Self::parts(parts, "BC-UR")
    }
    fn parts(parts: Vec<String>, label: &'static str) -> Option<Self> {
        Some(Self {
            current: qr(parts.first()?)?,
            parts,
            label,
            index: 0,
            last: Instant::now(),
            paused: false,
        })
    }
    pub(in crate::wallets) fn poll(&mut self, tx: &mut Tx) -> bool {
        if self.paused || self.parts.len() <= 1 {
            return false;
        }
        if let Some(wait) = INTERVAL.checked_sub(self.last.elapsed()) {
            tx.wake_after(wait);
            return false;
        }
        let index = (self.index + 1) % self.parts.len();
        if let Some(qr) = qr(&self.parts[index]) {
            self.current = qr;
            self.index = index;
            self.last = Instant::now();
            tx.wake_after(INTERVAL);
            true
        } else {
            false
        }
    }
    pub(in crate::wallets) fn display(&self, tk: &Tk) -> El {
        col()
            .w_full()
            .gap(tk.r(0.55))
            .child(row().w_full().center().child(self.image(tk, 20.0)))
            .child(row().w_full().center().child(ui::label(
                tk,
                &format!("{}   {} / {}", self.label, self.index + 1, self.parts.len()),
            )))
    }
    fn image(&self, tk: &Tk, size: f32) -> El {
        let n = self.current.width();
        let scale = (tk.r(size) / (n + 8) as f32).round().max(2.0);
        let side = (n + 8) as f32 * scale;
        let mut shape = Shape::new().fill(
            vec![[0., 0.], [side, 0.], [side, side], [0., side]],
            Color::WHITE,
        );
        for y in 0..n {
            let mut x = 0;
            while x < n {
                if self.current[(x, y)] != qr_code::Color::Dark {
                    x += 1;
                    continue;
                }
                let start = x;
                while x < n && self.current[(x, y)] == qr_code::Color::Dark {
                    x += 1;
                }
                let l = (start + 4) as f32 * scale;
                let r = (x + 4) as f32 * scale;
                let top = (y + 4) as f32 * scale;
                shape = shape.fill(
                    vec![[l, top], [r, top], [r, top + scale], [l, top + scale]],
                    Color::BLACK,
                );
            }
        }
        canvas(shape).size(side, side).inert().a11y_hidden()
    }
}
