//! Explicit Pro camera session on Linux. Use one local capture device,
//! request uncompressed luma, never save a frame or spawn a helper process.
use super::camera::{Event, Inbox};
use rune::{
    NativeSurface,
    native_surface::{ByteFrame, Format},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use v4l::{buffer::Type, io::traits::CaptureStream, prelude::*, video::Capture};

pub(in crate::wallets) struct CaptureGuard(Arc<AtomicBool>);
impl Drop for CaptureGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
pub(in crate::wallets) fn start(surface: NativeSurface, inbox: Inbox) -> CaptureGuard {
    let live = Arc::new(AtomicBool::new(true));
    let flag = live.clone();
    let failure = inbox.clone();
    if std::thread::Builder::new()
        .name("pro-camera".into())
        .spawn(move || {
            if capture(&surface, &inbox, &flag).is_none() && flag.load(Ordering::Acquire) {
                inbox.push(Event::Failed(super::camera::NOT_FOUND.into()))
            }
        })
        .is_err()
    {
        failure.push(Event::Failed(super::camera::NOT_FOUND.into()))
    }
    CaptureGuard(live)
}

fn capture(surface: &NativeSurface, inbox: &Inbox, live: &AtomicBool) -> Option<()> {
    if !live.load(Ordering::Acquire) {
        return Some(());
    }
    let dev = Device::new(0).ok()?;
    let fmt = dev
        .set_format(&v4l::Format::new(640, 480, v4l::FourCC::new(b"YUYV")))
        .ok()?;
    if fmt.fourcc != v4l::FourCC::new(b"YUYV")
        || !(128..=1920).contains(&fmt.width)
        || !(128..=1080).contains(&fmt.height)
    {
        return None;
    }
    let (width, height) = (fmt.width as usize, fmt.height as usize);
    let stride = (fmt.stride as usize).max(width * 2);
    let mut stream = MmapStream::with_buffers(&dev, Type::VideoCapture, 3).ok()?;
    stream.set_timeout(Duration::from_millis(650));
    inbox.push(Event::Started(Vec::new()));
    let mut codes = quircs::Quirc::default();
    let mut id = 0;
    let mut next = Instant::now();
    while live.load(Ordering::Acquire) {
        let (bytes, meta) = stream.next().ok()?;
        if Instant::now() < next {
            continue;
        }
        next = Instant::now() + Duration::from_millis(90);
        let y = gray(bytes.get(..meta.bytesused as usize)?, width, height, stride)?;
        let mut pixels = Vec::with_capacity(y.len() * 4);
        for &v in &y {
            pixels.extend_from_slice(&[v, v, v, 255]);
        }
        if !live.load(Ordering::Acquire) {
            break;
        }
        id += 1;
        surface
            .push_bytes(
                ByteFrame {
                    width: fmt.width,
                    height: fmt.height,
                    format: Format::Bgra,
                    color: Default::default(),
                    planes: [pixels, Vec::new()],
                },
                id,
            )
            .ok()?;
        let mut found = codes.identify(width, height, &y);
        if let Some(Ok(code)) = found.next()
            && found.next().is_none()
            && let Ok(data) = code.decode()
            && let Ok(text) = String::from_utf8(data.payload)
        {
            inbox.push(Event::Decoded(text))
        }
    }
    Some(())
}
fn gray(bytes: &[u8], w: usize, h: usize, stride: usize) -> Option<Vec<u8>> {
    let mut result = Vec::with_capacity(w * h);
    for row in 0..h {
        let start = row.checked_mul(stride)?;
        result.extend(
            bytes
                .get(start..start.checked_add(w * 2)?)?
                .iter()
                .step_by(2)
                .copied(),
        );
    }
    Some(result)
}
#[cfg(test)]
mod tests {
    #[test]
    fn padded_frames_and_short_capture() {
        let bytes = [1, 0, 2, 0, 9, 9, 3, 0, 4, 0];
        assert_eq!(super::gray(&bytes, 2, 2, 6).unwrap(), [1, 2, 3, 4]);
        assert!(super::gray(&bytes[..9], 2, 2, 6).is_none());
    }
}
