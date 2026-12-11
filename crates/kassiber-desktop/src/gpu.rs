//! Which GPU draws the window, and the reduced effects a software one gets.
//!
//! On Linux, Rune draws only through Vulkan. A machine without a hardware Vulkan driver (a
//! virtual machine, an old Intel or AMD GPU, nouveau without NVK) draws on Mesa's lavapipe,
//! which runs the GPU's work on the CPU and redraws the whole window every frame. The glass
//! surfaces' backdrop blurs are then the costliest part of each frame. So a CPU adapter turns on
//! reduced effects: no backdrop blur (the glass surfaces go nearly opaque to stay readable),
//! reduced motion, and the transaction graph's 2.5D fallback instead of the 3D view.
//!
//! The adapter is read from the device Rune hands the compositor each frame
//! (`txdetail::graph::gpu`), so the first frame draws in full and the next applies the result.
//! `KASSIBER_REDUCED_EFFECTS=1` forces reduced effects on any GPU, `=0` keeps full effects on a
//! software one. The chosen adapter goes into log exports and support bundles (`summary`).

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

use rune::{Color, El};

const UNKNOWN: u8 = 0;
const HARDWARE: u8 = 1;
const SOFTWARE: u8 = 2;

static KIND: AtomicU8 = AtomicU8::new(UNKNOWN);
static SUMMARY: Mutex<String> = Mutex::new(String::new());

/// The opacity a glass surface's fill takes when its blur is off: enough that text behind a
/// dialog doesn't read through it.
const SOLID: f32 = 0.97;

/// `KASSIBER_REDUCED_EFFECTS`, read once: `Some(true)` for 1/true/on, `Some(false)` for
/// 0/false/off, None when unset or anything else.
fn env_override() -> Option<bool> {
    static VALUE: OnceLock<Option<bool>> = OnceLock::new();
    *VALUE.get_or_init(|| parse_override(std::env::var("KASSIBER_REDUCED_EFFECTS").ok().as_deref()))
}

fn parse_override(value: Option<&str>) -> Option<bool> {
    match value?.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "on" | "yes" => Some(true),
        "0" | "false" | "off" | "no" => Some(false),
        _ => None,
    }
}

/// Records the adapter `device` was made on. True when that changed whether effects are
/// reduced, so the caller invalidates the view.
pub fn observe(device: &wgpu::Device) -> bool {
    let info = device.adapter_info();
    let before = reduced_effects();
    let kind = if info.device_type == wgpu::DeviceType::Cpu {
        SOFTWARE
    } else {
        HARDWARE
    };
    KIND.store(kind, Ordering::Relaxed);
    *SUMMARY.lock().unwrap_or_else(|e| e.into_inner()) =
        describe(&info.name, info.backend, info.device_type);
    reduced_effects() != before
}

fn describe(name: &str, backend: wgpu::Backend, device_type: wgpu::DeviceType) -> String {
    let name = name.trim();
    let name = if name.is_empty() {
        "unnamed adapter"
    } else {
        name
    };
    format!("{name} ({backend:?}, {device_type:?})")
}

/// Whether the window draws reduced effects: the env override, else a software adapter.
pub fn reduced_effects() -> bool {
    env_override().unwrap_or_else(|| KIND.load(Ordering::Relaxed) == SOFTWARE)
}

/// The adapter the window draws on, for diagnostics; "unknown" before the first frame.
pub fn summary() -> String {
    let adapter = SUMMARY.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let adapter = if adapter.is_empty() {
        "unknown".to_owned()
    } else {
        adapter
    };
    if reduced_effects() {
        format!("{adapter}; reduced effects")
    } else {
        adapter.to_owned()
    }
}

/// A backdrop blur's radius: none under reduced effects. For scrims, whose fill is meant to
/// show the page dimmed behind them.
pub fn blur(sigma: f32) -> f32 {
    if reduced_effects() { 0.0 } else { sigma }
}

/// Glass: `fill` over a `sigma` backdrop blur, or the fill nearly opaque and no blur under
/// reduced effects.
pub trait Frost {
    fn frost(self, fill: Color, sigma: f32) -> Self;
}

impl Frost for El {
    fn frost(self, fill: Color, sigma: f32) -> El {
        let (fill, sigma) = frost_values(fill, sigma, reduced_effects());
        self.fill(fill).backdrop_blur(sigma)
    }
}

fn frost_values(fill: Color, sigma: f32, reduced: bool) -> (Color, f32) {
    if reduced {
        (fill.alpha(fill.a.max(SOLID)), 0.0)
    } else {
        (fill, sigma)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_override_reads_common_spellings_and_ignores_the_rest() {
        assert_eq!(parse_override(None), None);
        assert_eq!(parse_override(Some("1")), Some(true));
        assert_eq!(parse_override(Some(" On ")), Some(true));
        assert_eq!(parse_override(Some("0")), Some(false));
        assert_eq!(parse_override(Some("off")), Some(false));
        assert_eq!(parse_override(Some("")), None);
        assert_eq!(parse_override(Some("maybe")), None);
    }

    #[test]
    fn reduced_glass_drops_the_blur_and_goes_nearly_opaque() {
        let fill = Color::WHITE.alpha(0.8);
        assert_eq!(frost_values(fill, 12.0, false), (fill, 12.0));
        let (solid, sigma) = frost_values(fill, 12.0, true);
        assert_eq!(sigma, 0.0);
        assert_eq!(solid.a, SOLID);
        let opaque = Color::WHITE;
        assert_eq!(frost_values(opaque, 12.0, true).0.a, 1.0);
    }

    #[test]
    fn the_summary_names_the_adapter_backend_and_kind() {
        assert_eq!(
            describe(
                "llvmpipe (LLVM 15.0.7, 256 bits)",
                wgpu::Backend::Vulkan,
                wgpu::DeviceType::Cpu
            ),
            "llvmpipe (LLVM 15.0.7, 256 bits) (Vulkan, Cpu)"
        );
        assert_eq!(
            describe("  ", wgpu::Backend::Vulkan, wgpu::DeviceType::Other),
            "unnamed adapter (Vulkan, Other)"
        );
    }
}
