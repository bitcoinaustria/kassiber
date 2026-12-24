//! Render an ordinary QR or, for large policies, rotating BBQr UTF-8 frames.
use super::ui;
use crate::theme::Tk;
use qr_code::{EcLevel, QrCode, Version, bits::Bits};
use rune::{Color, El, Shape, Tx, canvas, col, row};
use std::fmt::Write;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

// Version 10-L holds 395 alphanumeric characters including the 8-byte header.
const BLOCK: usize = 180;
const INTERVAL: Duration = Duration::from_millis(330);
fn pair(value: usize) -> String {
    const DIGITS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    [DIGITS[value / 36] as char, DIGITS[value % 36] as char]
        .into_iter()
        .collect()
}
fn frame(data: &[u8], index: usize) -> Zeroizing<String> {
    let count = data.len().div_ceil(BLOCK);
    let slice = &data[index * BLOCK..((index + 1) * BLOCK).min(data.len())];
    let mut part = Zeroizing::new(String::with_capacity(8 + 2 * slice.len()));
    write!(part, "B$HU{}{}", pair(count), pair(index)).unwrap();
    for byte in slice {
        write!(part, "{byte:02X}").unwrap();
    }
    part
}

fn qr(data: &[u8], index: usize) -> Option<QrCode> {
    let mut bits = Bits::new(Version::Normal(10));
    bits.push_alphanumeric_data(frame(data, index).as_bytes())
        .ok()?;
    bits.push_terminator(EcLevel::L).ok()?;
    QrCode::with_bits(bits, EcLevel::L).ok()
}

pub(super) struct Frames {
    count: usize,
    current: QrCode,
    index: usize,
    last: Instant,
}
impl Frames {
    pub(super) fn new(value: &str) -> Option<Self> {
        if value.is_empty() || value.len() > 32768 {
            return None;
        }
        let (current, count) = if value.len() <= 1400 {
            (QrCode::new(value.as_bytes()).ok()?, 1)
        } else {
            (qr(value.as_bytes(), 0)?, value.len().div_ceil(BLOCK))
        };
        Some(Self {
            current,
            count,
            index: 0,
            last: Instant::now(),
        })
    }

    /// Whether the policy needs several rotating frames.
    pub(super) fn animated(&self) -> bool {
        self.count > 1
    }

    pub(super) fn poll(&mut self, value: &str, tx: &mut Tx) -> bool {
        if self.count <= 1 {
            return false;
        }
        if let Some(wait) = INTERVAL.checked_sub(self.last.elapsed()) {
            tx.wake_after(wait);
            return false;
        }
        let index = (self.index + 1) % self.count;
        if let Some(qr) = qr(value.as_bytes(), index) {
            self.current = qr;
            self.index = index;
            self.last = Instant::now();
            tx.wake_after(INTERVAL);
            true
        } else {
            false
        }
    }

    pub(super) fn display(&self, tk: &Tk) -> El {
        let view = col()
            .w_full()
            .gap(tk.r(0.55))
            .child(row().w_full().center().child(self.image(tk, 20.0)));
        if self.count == 1 {
            return view;
        }
        view.child(row().w_full().center().child(ui::label(
            tk,
            &format!("BBQr   {} / {}", self.index + 1, self.count),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wallets::add::bbqr::{Collector, ScanMode, ScanResult, process};

    #[test]
    fn large_descriptors_round_trip_through_the_wallet_scanner() {
        let material = "wsh(sortedmulti(2,".repeat(86);
        let mut frames = Frames::new(&material).unwrap();
        assert!(frames.count > 1);
        frames.last -= INTERVAL;
        assert!(frames.poll(&material, &mut Tx::default()));
        assert_eq!(frames.index, 1);
        let mut state = Collector::default();
        for index in (0..frames.count).rev() {
            match process(&frame(material.as_bytes(), index), ScanMode::Auto, &state) {
                ScanResult::Progress { state: next, .. } => state = next,
                ScanResult::Complete {
                    material: result, ..
                } => {
                    assert_eq!(result, material);
                    return;
                }
                _ => panic!("scanner rejected descriptor frame"),
            }
        }
        panic!("incomplete descriptor");
    }
}
