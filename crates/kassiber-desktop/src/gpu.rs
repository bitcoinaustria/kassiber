//! What draws the window, and what the view leaves out for it.
//!
//! Rune opens a window on its CPU renderer (`CpuPainter`) and hands it to the GPU once one is
//! made. On a machine whose only GPU is a software one (Mesa's lavapipe on Linux, no Metal device
//! on macOS) the window stays on the CPU renderer, which repaints only the tiles that changed,
//! until a frame needs something only the GPU draws: a layer blur (`El::blur`), a layer turned by
//! anything but a multiple of 90°, a backdrop blur inside a layer, or a compositor effect slot.
//! On Linux that frame hands the window to lavapipe for good, which redraws the whole window on
//! the CPU every frame; on macOS the CPU renderer draws it without the effect, which would show a
//! blurred hidden amount in the clear.
//!
//! So while the CPU renderer draws (`Cx::renderer_kind`, recorded by the root view each run), the
//! view stays within what it draws ([`cpu_safe`]): hidden values are masked rather than blurred
//! (`Privacy`, `ui::sensitive`), glass drops its blur, turns snap to quarter turns ([`turn`]), and the transaction
//! graph draws its 2.5D fallback. On a machine with a hardware GPU that lasts only until the
//! hand-over shortly after launch.
//!
//! A window that does draw on a software GPU (read from the device Rune hands the compositor,
//! `txdetail::graph::gpu`) also gets reduced effects ([`reduced_effects`]): no backdrop blur
//! (glass surfaces go nearly opaque to stay readable) and reduced motion, since every frame
//! there redraws the whole window.
//!
//! `KASSIBER_REDUCED_EFFECTS=1` turns both on with any renderer. `=0` restores full effects
//! on a GPU. The CPU painter always needs the compatible view, even with that override.
//! See [`summary`] for the renderer in diagnostics.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

use rune::{Color, El, wgpu};

const UNKNOWN: u8 = 0;
const HARDWARE: u8 = 1;
const SOFTWARE: u8 = 2;

/// The adapter kind the compositor last saw.
static KIND: AtomicU8 = AtomicU8::new(UNKNOWN);
static SUMMARY: Mutex<String> = Mutex::new(String::new());
/// Whether the CPU renderer draws the window, as the root view last saw it.
static CPU_RENDERER: AtomicBool = AtomicBool::new(false);

/// The opacity a glass surface's fill takes when its blur is off: enough that text behind a
/// dialog doesn't read through it.
const SOLID: f32 = 0.97;
/// The privacy modes' blur, in points (`.sensitive`).
const PRIVACY_BLUR: f32 = 3.5;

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

/// Records which renderer draws this run of the view (the root view, every run). Rune runs the
/// view again when it changes.
pub fn observe_renderer(kind: rune::RendererKind) {
    CPU_RENDERER.store(kind.is_cpu(), Ordering::Relaxed);
}

/// Records the adapter `device` was made on. True when that changed what the view draws, so the
/// caller invalidates it.
pub fn observe(device: &wgpu::Device) -> bool {
    let info = device.adapter_info();
    let before = (reduced_effects(), cpu_safe());
    let kind = if info.device_type == wgpu::DeviceType::Cpu {
        SOFTWARE
    } else {
        HARDWARE
    };
    KIND.store(kind, Ordering::Relaxed);
    *SUMMARY.lock().unwrap_or_else(|e| e.into_inner()) =
        describe(&info.name, info.backend, info.device_type);
    (reduced_effects(), cpu_safe()) != before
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

fn software_adapter() -> bool {
    KIND.load(Ordering::Relaxed) == SOFTWARE
}

/// Whether to reduce motion as well as avoiding GPU-only effects.
pub fn reduced_effects() -> bool {
    env_override().unwrap_or_else(software_adapter)
}

/// Whether the view keeps to what Rune's CPU renderer draws (no layer blur, quarter turns only,
/// no compositor effect slots). The override can only opt out on a GPU.
pub fn cpu_safe() -> bool {
    cpu_safe_for(
        CPU_RENDERER.load(Ordering::Relaxed),
        software_adapter(),
        env_override(),
    )
}

fn cpu_safe_for(cpu_renderer: bool, software: bool, preference: Option<bool>) -> bool {
    // The CPU painter can drop a blur and reveal the value underneath it.
    cpu_renderer || preference.unwrap_or(software)
}

/// What draws the window, for diagnostics.
pub fn summary() -> String {
    let adapter = SUMMARY.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let mut out = if CPU_RENDERER.load(Ordering::Relaxed) {
        "CPU renderer".to_owned()
    } else if adapter.is_empty() {
        "unknown".to_owned()
    } else {
        adapter
    };
    if reduced_effects() {
        out.push_str("; reduced effects");
    }
    out
}

/// A backdrop blur inside an enclosing layer requires the GPU. Keep scrims translucent
/// without it, but strengthen the fill behind text on glass surfaces.
pub trait Frost {
    fn frost(self, fill: Color, sigma: f32) -> Self;
    fn scrim_blur(self, sigma: f32) -> Self;
}

impl Frost for El {
    fn frost(self, fill: Color, sigma: f32) -> El {
        if crate::theme::opaque() {
            return self.fill(fill.alpha(1.));
        }
        glass(self, fill, sigma, cpu_safe())
    }

    fn scrim_blur(self, sigma: f32) -> El {
        if cpu_safe() || crate::theme::opaque() {
            self
        } else {
            self.backdrop_blur(sigma)
        }
    }
}

fn glass(surface: El, fill: Color, sigma: f32, cpu_safe: bool) -> El {
    if cpu_safe {
        surface.fill(fill.alpha(fill.a.max(SOLID)))
    } else {
        surface.fill(fill).backdrop_blur(sigma)
    }
}

/// How a privacy mode hides an element when `hidden`: blurred, or (while the view keeps to the
/// CPU renderer, which would draw a blur in the clear) not drawn at all, keeping its place.
pub trait Privacy {
    fn privacy(self, hidden: bool) -> Self;
}

impl Privacy for El {
    fn privacy(self, hidden: bool) -> El {
        match privacy_mask(hidden, cpu_safe()) {
            Mask::Shown => self,
            // Conceal on the first frame, even when the element inherits a spring.
            Mask::Blur => self.blur(PRIVACY_BLUR).blur_motion(rune::Anim::INSTANT),
            Mask::Blank => self.opacity(0.0).opacity_motion(rune::Anim::INSTANT),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Mask {
    Shown,
    Blur,
    Blank,
}

fn privacy_mask(hidden: bool, cpu_safe: bool) -> Mask {
    match (hidden, cpu_safe) {
        (false, _) => Mask::Shown,
        (true, false) => Mask::Blur,
        (true, true) => Mask::Blank,
    }
}

/// A turn of `angle` radians, snapped to the nearest quarter turn while the view keeps to the
/// CPU renderer.
pub fn turn(angle: f32) -> f32 {
    snap_turn(angle, cpu_safe())
}

fn snap_turn(angle: f32, cpu_safe: bool) -> f32 {
    if cpu_safe {
        let quarter = std::f32::consts::FRAC_PI_2;
        (angle / quarter).round() * quarter
    } else {
        angle
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{FRAC_PI_2, PI};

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
    fn cpu_glass_drops_the_blur_even_with_full_effects_requested() {
        let surface = |alpha, safe| {
            crate::ui::oneline::probe::elements(120.0, move || {
                glass(
                    rune::el().key("glass").size(90.0, 40.0),
                    Color::WHITE.alpha(alpha),
                    12.0,
                    safe,
                )
            })
            .into_iter()
            .find(|e| e.key.as_deref() == Some("glass"))
            .unwrap()
        };
        for preference in [None, Some(false), Some(true)] {
            let safe = cpu_safe_for(true, false, preference);
            let e = surface(0.8, safe);
            assert_eq!(e.backdrop_blur, 0.0);
            assert_eq!(e.fill.a, SOLID);
        }
        assert_eq!(surface(1.0, true).fill.a, 1.0);
        let gpu = surface(0.8, false);
        assert_eq!(gpu.fill.a, 0.8);
        assert_eq!(gpu.backdrop_blur, 12.0);
    }

    #[test]
    fn full_effects_cannot_disable_masking_on_the_cpu_renderer() {
        for preference in [None, Some(false), Some(true)] {
            let safe = cpu_safe_for(true, false, preference);
            assert!(safe);
            assert_eq!(privacy_mask(true, safe), Mask::Blank);
        }
        assert!(!cpu_safe_for(false, false, None));
        assert!(cpu_safe_for(false, true, None));
        assert!(!cpu_safe_for(false, true, Some(false)));
        assert!(cpu_safe_for(false, false, Some(true)));
    }

    #[test]
    fn a_hidden_value_is_never_drawn_unblurred() {
        assert_eq!(privacy_mask(false, false), Mask::Shown);
        assert_eq!(privacy_mask(false, true), Mask::Shown);
        assert_eq!(privacy_mask(true, false), Mask::Blur);
        // The CPU renderer draws `El::blur` in the clear: the value isn't drawn at all.
        assert_eq!(privacy_mask(true, true), Mask::Blank);
    }

    #[test]
    fn turns_snap_to_quarter_turns_only_for_the_cpu_renderer() {
        assert_eq!(snap_turn(0.3, false), 0.3);
        assert_eq!(snap_turn(0.3, true), 0.0);
        assert_eq!(snap_turn(1.2, true), FRAC_PI_2);
        assert_eq!(snap_turn(PI, true), PI);
        assert_eq!(snap_turn(-FRAC_PI_2, true), -FRAC_PI_2);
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
