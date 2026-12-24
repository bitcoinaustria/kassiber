//! The wallet-material scanner's camera: what `qr-scanner` does in the web (open a camera with
//! `getUserMedia`, show it, decode QR codes in the centre of the frame eight times a second),
//! natively.
//!
//! - **macOS**: AVFoundation capture (`AVCaptureSession`, a device input, an
//!   `AVCaptureVideoDataOutput` delivering BGRA frames on a serial queue). The preview and local QR
//!   decoder use the same bounded centre square, copied while Core Video holds a read lock.
//!   Nothing leaves the machine.
//! - **Permission**: asked only when the dialog opens (the user pressed Scan), as the web's
//!   camera start does. A refusal, a missing camera or a failed start ends in the web's messages.
//! - **Linux Pro** uses the local V4L capture path shared with air-gapped signers.
//! - **Other platforms** and every headless run (snapshots, scripts, tests): no camera, the web's
//!   "Camera not found." state. That also keeps agent tooling from ever prompting for a camera.
//!
//! Frames and texts never reach a log. The bundle declares `NSCameraUsageDescription`, as the
//! Tauri bundle does. Neither app's signing entitlements carry `com.apple.security.device.camera`
//! (`kassiber-release` pins the exact set), so a hardened-runtime release build is refused the
//! camera and ends in the "denied" state until the release tool adds that entitlement.

use std::sync::{Arc, Mutex};

/// qr-scanner's message when no camera can be opened.
pub const NOT_FOUND: &str = "Camera not found.";
/// WebKit's `NotAllowedError` text, as the web shows a refused camera.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path (and its tests)
pub const DENIED: &str = "The request is not allowed by the user agent or the platform in the current context, possibly because the user denied permission.";

/// A camera the user can switch to (`QrScanner.Camera`).
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub label: String,
}

#[derive(Debug, PartialEq)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path (and its tests)
pub enum Event {
    /// The camera runs; the cameras there are (`listCameras`).
    Started(Vec<Device>),
    /// A QR code's text.
    Decoded(String),
    /// The start (or a switch) failed.
    Failed(String),
}

/// What the capture side hands the UI thread.
#[derive(Clone, Default)]
pub struct Inbox(Arc<Mutex<Vec<Event>>>);

impl Inbox {
    pub fn push(&self, e: Event) {
        self.0.lock().unwrap().push(e);
        if let Some(w) = crate::native::waker() {
            w();
        }
    }

    pub fn drain(&self) -> Vec<Event> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

/// A running camera; dropping it stops the capture.
pub struct Camera {
    #[cfg(target_os = "linux")]
    _capture: Option<crate::wallets::airgap::linux::CaptureGuard>,
    #[cfg(target_os = "macos")]
    _session: Option<mac::Session>,
}

/// Opens `device` (None: the default camera) into `surface`; events arrive in `inbox`.
pub fn start(device: Option<String>, surface: rune::NativeSurface, inbox: Inbox) -> Camera {
    if rune::is_headless() || cfg!(test) {
        inbox.push(Event::Failed(NOT_FOUND.into()));
        return Camera {
            #[cfg(target_os = "linux")]
            _capture: None,
            #[cfg(target_os = "macos")]
            _session: None,
        };
    }
    #[cfg(target_os = "macos")]
    {
        Camera {
            _session: mac::Session::start(device, surface, inbox),
        }
    }
    #[cfg(target_os = "linux")]
    {
        let _ = device;
        Camera {
            _capture: Some(crate::wallets::airgap::linux::start(surface, inbox)),
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (device, surface);
        inbox.push(Event::Failed(NOT_FOUND.into()));
        Camera {}
    }
}

/// `calculateScanRegion`: the centred square, 72 % of the short side.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path (and its tests)
pub fn scan_region(w: f64, h: f64) -> (f64, f64, f64, f64) {
    let size = (w.min(h) * 0.72).round();
    (
        ((w - size) / 2.0).round(),
        ((h - size) / 2.0).round(),
        size,
        size,
    )
}

/// qr-scanner mirrors a user-facing camera's preview (`_getFacingMode`: front, user or face in
/// the label).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // macOS-only path (and its tests)
pub fn mirrored(label: &str) -> bool {
    let l = label.to_lowercase();
    ["front", "user", "face"].iter().any(|w| l.contains(w))
}

#[cfg(any(test, target_os = "macos"))]
fn scan_square(bytes: &[u8], w: usize, h: usize, stride: usize) -> Option<(usize, Vec<u8>)> {
    if w == 0
        || h == 0
        || w > 8192
        || h > 8192
        || stride < w * 4
        || bytes.len() < stride.checked_mul(h)?
    {
        return None;
    }
    let (x, y, size, _) = scan_region(w as f64, h as f64);
    let size = size as usize;
    let step = size.div_ceil(1024);
    let side = size.div_ceil(step);
    let mut gray = Vec::with_capacity(side * side);
    for row in (0..size).step_by(step) {
        let start = (y as usize + row) * stride + x as usize * 4;
        for pixel in bytes
            .get(start..start + size * 4)?
            .as_chunks::<4>()
            .0
            .iter()
            .step_by(step)
        {
            let [b, g, r] = [pixel[0] as u32, pixel[1] as u32, pixel[2] as u32];
            gray.push(((29 * b + 150 * g + 77 * r) >> 8) as u8);
        }
    }
    Some((side, gray))
}

#[test]
fn scan_square_skips_padding_and_rejects_truncated_frames() {
    let mut bytes = vec![255; 4 * 24];
    for row in 0..4 {
        bytes[row * 24 + 16..(row + 1) * 24].fill(0);
    }
    assert_eq!(scan_square(&bytes, 4, 4, 24), Some((3, vec![255; 9])));
    assert!(scan_square(&bytes[..95], 4, 4, 24).is_none());
    assert!(scan_square(&bytes, 5, 4, 16).is_none());
    assert!(scan_square(&bytes, 0, 0, 0).is_none());
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::{AnyClass, AnyObject, Bool, NSObject};
    use objc2::{AllocAnyThread, DefinedClass, define_class, msg_send};
    use objc2_foundation::NSString;

    use super::{DENIED, Device, Event, Inbox, NOT_FOUND, mirrored, scan_square};

    // One `#[link]` per framework is how Rust links several; clippy reads the repeated
    // `kind = "framework"` as a duplicate, but removing any of them drops that framework.
    #[allow(clippy::duplicated_attributes)]
    #[link(name = "AVFoundation", kind = "framework")]
    #[link(name = "CoreMedia", kind = "framework")]
    #[link(name = "CoreVideo", kind = "framework")]
    unsafe extern "C" {
        static AVMediaTypeVideo: &'static NSString;
        static kCVPixelBufferPixelFormatTypeKey: &'static NSString;
        fn CVPixelBufferLockBaseAddress(p: *mut c_void, flags: usize) -> i32;
        fn CVPixelBufferUnlockBaseAddress(p: *mut c_void, flags: usize) -> i32;
        fn CVPixelBufferGetPixelFormatType(p: *mut c_void) -> u32;
        fn CVPixelBufferGetWidth(p: *mut c_void) -> usize;
        fn CVPixelBufferGetHeight(p: *mut c_void) -> usize;
        fn CVPixelBufferGetBytesPerRow(p: *mut c_void) -> usize;
        fn CVPixelBufferGetDataSize(p: *mut c_void) -> usize;
        fn CVPixelBufferGetBaseAddress(p: *mut c_void) -> *const u8;
        fn CMSampleBufferGetImageBuffer(sbuf: *const c_void) -> *mut c_void;
    }

    /// `maxScansPerSecond: 8`.
    const SCAN_EVERY: Duration = Duration::from_millis(125);
    const BGRA: u32 = 0x4247_5241;
    const NOT_DETERMINED: isize = 0;
    const AUTHORIZED: isize = 3;

    /// Objective-C objects used from the capture queue and the starting thread only.
    struct Objc(Retained<AnyObject>);
    // SAFETY: the retained session moves from the start thread to the stop thread.
    unsafe impl Send for Objc {}

    pub struct Shared {
        surface: rune::NativeSurface,
        inbox: Inbox,
        decoder: Mutex<quircs::Quirc>,
        last_scan: Mutex<Option<Instant>>,
        frame: AtomicU64,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "KassiberScannerFrames"]
        #[ivars = Arc<Shared>]
        struct Frames;

        impl Frames {
            #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
            fn did_output(&self, _output: *const AnyObject, sample: *const c_void, _connection: *const AnyObject) {
                let shared = self.ivars();
                // Never unwind Rust through AVFoundation's callback.
                if !matches!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| shared.frame(sample))), Ok(Some(()))) {
                    shared.inbox.push(Event::Failed(NOT_FOUND.into()));
                }
            }
        }
    );

    impl Frames {
        fn new(shared: Arc<Shared>) -> Retained<Self> {
            let this = Self::alloc().set_ivars(shared);
            unsafe { msg_send![super(this), init] }
        }
    }

    struct ReadLock(*mut c_void);
    impl Drop for ReadLock {
        fn drop(&mut self) {
            // SAFETY: created only after a successful read-only lock in capture().
            unsafe {
                CVPixelBufferUnlockBaseAddress(self.0, 1);
            }
        }
    }

    fn capture(p: *mut c_void) -> Option<(usize, Vec<u8>)> {
        // SAFETY: the sample owns this non-null pixel buffer for the callback.
        // BGRA is packed. Check its allocation and copy before releasing the lock.
        unsafe {
            if CVPixelBufferGetPixelFormatType(p) != BGRA || CVPixelBufferLockBaseAddress(p, 1) != 0
            {
                return None;
            }
            let _guard = ReadLock(p);
            let base = CVPixelBufferGetBaseAddress(p);
            let len = CVPixelBufferGetDataSize(p);
            if base.is_null() || len > isize::MAX as usize {
                return None;
            }
            scan_square(
                std::slice::from_raw_parts(base, len),
                CVPixelBufferGetWidth(p),
                CVPixelBufferGetHeight(p),
                CVPixelBufferGetBytesPerRow(p),
            )
        }
    }

    impl Shared {
        fn frame(&self, sample: *const c_void) -> Option<()> {
            use rune::native_surface::{ByteFrame, Format};
            if sample.is_null() {
                return Some(());
            }
            let now = Instant::now();
            {
                let mut last = self.last_scan.lock().ok()?;
                if last.is_some_and(|l| now.duration_since(l) < SCAN_EVERY) {
                    return Some(());
                }
                *last = Some(now);
            }
            // SAFETY: AVFoundation supplies a live sample during this callback.
            let p = unsafe { CMSampleBufferGetImageBuffer(sample) };
            if p.is_null() {
                return Some(());
            }
            let (side, gray) = capture(p)?;
            let id = self.frame.fetch_add(1, Ordering::Relaxed) + 1;
            let pixels = gray.iter().flat_map(|&v| [v, v, v, 255]).collect();
            self.surface
                .push_bytes(
                    ByteFrame {
                        width: side as u32,
                        height: side as u32,
                        format: Format::Bgra,
                        color: Default::default(),
                        planes: [pixels, Vec::new()],
                    },
                    id,
                )
                .ok()?;
            let mut decoder = self.decoder.lock().ok()?;
            let mut found = decoder.identify(side, side, &gray);
            if let Some(Ok(code)) = found.next()
                && found.next().is_none()
                && let Ok(data) = code.decode()
                && let Ok(text) = String::from_utf8(data.payload)
            {
                self.inbox.push(Event::Decoded(text));
            }
            Some(())
        }
    }

    /// A running capture session and what keeps it fed.
    pub struct Session {
        session: Arc<Mutex<Option<Objc>>>,
        /// Set when the dialog let go of the camera; a start still under way then stops the
        /// session it just began instead of leaving the camera on.
        dropped: Arc<std::sync::atomic::AtomicBool>,
        _frames: Retained<Frames>,
    }

    /// `stopRunning` blocks until capture stops; off the UI thread.
    fn stop(s: Objc) {
        std::thread::spawn(move || {
            autoreleasepool(|_| {
                let s: Objc = s;
                unsafe {
                    let _: () = msg_send![&*s.0, stopRunning];
                }
            });
        });
    }

    // SAFETY: see `Objc`; the delegate is only retained here so the output's weak reference lives.
    unsafe impl Send for Session {}

    impl Drop for Session {
        fn drop(&mut self) {
            self.dropped.store(true, Ordering::SeqCst);
            if let Some(s) = self.session.lock().unwrap().take() {
                stop(s);
            }
        }
    }

    fn devices() -> Vec<(Device, Retained<AnyObject>)> {
        let Some(cls) = AnyClass::get(c"AVCaptureDevice") else {
            return vec![];
        };
        unsafe {
            let list: *mut AnyObject = msg_send![cls, devicesWithMediaType: AVMediaTypeVideo];
            if list.is_null() {
                return vec![];
            }
            let count: usize = msg_send![list, count];
            (0..count)
                .filter_map(|i| {
                    let d: *mut AnyObject = msg_send![list, objectAtIndex: i];
                    let d = Retained::retain(d)?;
                    let id: *mut NSString = msg_send![&*d, uniqueID];
                    let name: *mut NSString = msg_send![&*d, localizedName];
                    let s =
                        |p: *mut NSString| p.as_ref().map(|s| s.to_string()).unwrap_or_default();
                    Some((
                        Device {
                            id: s(id),
                            label: s(name),
                        },
                        d,
                    ))
                })
                .collect()
        }
    }

    /// The delegate, moved to the start thread.
    struct SendFrames(Retained<Frames>);
    // SAFETY: only retained and handed to AVFoundation from the start thread.
    unsafe impl Send for SendFrames {}

    impl Session {
        pub fn start(
            device: Option<String>,
            surface: rune::NativeSurface,
            inbox: Inbox,
        ) -> Option<Session> {
            let shared = Arc::new(Shared {
                surface,
                inbox: inbox.clone(),
                decoder: Mutex::default(),
                last_scan: Mutex::new(None),
                frame: AtomicU64::new(0),
            });
            let frames = Frames::new(shared.clone());
            let session: Arc<Mutex<Option<Objc>>> = Arc::default();
            let dropped: Arc<std::sync::atomic::AtomicBool> = Arc::default();
            let out = Session {
                session: session.clone(),
                dropped: dropped.clone(),
                _frames: frames.clone(),
            };
            let frames = SendFrames(frames);
            let begin = move || {
                autoreleasepool(|_| {
                    if dropped.load(Ordering::SeqCst) {
                        return;
                    }
                    if let Err(e) = configure(device, &shared, frames, &session) {
                        shared.inbox.push(Event::Failed(e));
                    }
                    // The dialog closed while the session started: stop it now.
                    if dropped.load(Ordering::SeqCst)
                        && let Some(s) = session.lock().unwrap().take()
                    {
                        stop(s);
                    }
                });
            };
            let Some(av) = AnyClass::get(c"AVCaptureDevice") else {
                inbox.push(Event::Failed(NOT_FOUND.into()));
                return Some(out);
            };
            let status: isize =
                unsafe { msg_send![av, authorizationStatusForMediaType: AVMediaTypeVideo] };
            match status {
                AUTHORIZED => {
                    std::thread::spawn(begin);
                }
                NOT_DETERMINED => {
                    let begin = Mutex::new(Some(begin));
                    let ask = block2::RcBlock::new(move |granted: Bool| {
                        let Some(begin) = begin.lock().unwrap().take() else {
                            return;
                        };
                        if granted.as_bool() {
                            std::thread::spawn(begin);
                        } else {
                            inbox.push(Event::Failed(DENIED.into()));
                        }
                    });
                    unsafe {
                        let _: () = msg_send![av, requestAccessForMediaType: AVMediaTypeVideo, completionHandler: &*ask];
                    }
                }
                _ => inbox.push(Event::Failed(DENIED.into())),
            }
            Some(out)
        }
    }

    /// The session: input, BGRA output on a serial queue, then running.
    fn configure(
        device: Option<String>,
        shared: &Arc<Shared>,
        frames: SendFrames,
        slot: &Arc<Mutex<Option<Objc>>>,
    ) -> Result<(), String> {
        let all = devices();
        let chosen = device
            .as_deref()
            .and_then(|id| all.iter().find(|(d, _)| d.id == id))
            .or(all.first());
        let Some((info, dev)) = chosen else {
            return Err(NOT_FOUND.into());
        };
        shared.surface.set_mirrored(mirrored(&info.label));
        unsafe {
            let cls = |n: &std::ffi::CStr| AnyClass::get(n).ok_or_else(|| NOT_FOUND.to_owned());
            let mut err: *mut AnyObject = std::ptr::null_mut();
            let input: *mut AnyObject = msg_send![cls(c"AVCaptureDeviceInput")?, deviceInputWithDevice: &**dev, error: &mut err];
            if input.is_null() {
                let msg = err.as_ref().map(|e| {
                    let d: *mut NSString = msg_send![e, localizedDescription];
                    d.as_ref().map(|s| s.to_string()).unwrap_or_default()
                });
                return Err(msg
                    .filter(|m| !m.is_empty())
                    .unwrap_or_else(|| "Could not start the camera.".into()));
            }
            let session: Retained<AnyObject> = msg_send![cls(c"AVCaptureSession")?, new];
            let can: Bool = msg_send![&*session, canAddInput: input];
            if !can.as_bool() {
                return Err("Could not start the camera.".into());
            }
            let _: () = msg_send![&*session, addInput: input];
            let output: Retained<AnyObject> = msg_send![cls(c"AVCaptureVideoDataOutput")?, new];
            let number: *mut AnyObject = msg_send![cls(c"NSNumber")?, numberWithUnsignedInt: BGRA];
            // AVFoundation accepts only video output settings here. Do not pass
            // Core Video texture allocation hints to setVideoSettings:.
            let settings: *mut AnyObject = msg_send![cls(c"NSDictionary")?, dictionaryWithObject: number, forKey: kCVPixelBufferPixelFormatTypeKey];
            let _: () = msg_send![&*output, setVideoSettings: settings];
            let _: () = msg_send![&*output, setAlwaysDiscardsLateVideoFrames: true];
            let queue = dispatch2::DispatchQueue::new("at.bitcoinaustria.kassiber.scanner", None);
            let queue_ptr = &*queue as *const dispatch2::DispatchQueue as *const AnyObject;
            let _: () = msg_send![&*output, setSampleBufferDelegate: &*frames.0, queue: queue_ptr];
            let can: Bool = msg_send![&*session, canAddOutput: &*output];
            if !can.as_bool() {
                return Err("Could not start the camera.".into());
            }
            let _: () = msg_send![&*session, addOutput: &*output];
            let _: () = msg_send![&*session, startRunning];
            let running: Bool = msg_send![&*session, isRunning];
            if !running.as_bool() {
                return Err("Could not start the camera.".into());
            }
            *slot.lock().unwrap() = Some(Objc(session));
            // The queue lives as long as the output refers to it (libdispatch retains it).
            drop(queue);
        }
        shared
            .inbox
            .push(Event::Started(all.into_iter().map(|(d, _)| d).collect()));
        Ok(())
    }
}
