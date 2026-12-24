//! The card of a running local proof, with artwork that opens on request (`blackhole`). The
//! export owns the clock and the result: the timer counts real time, the artwork never claims
//! progress, and its ending plays only when the proof was really made.

use std::time::{Duration, Instant};

use rune::{El, Tx, col, el, row, text};

use super::blackhole::{BlackHole, FINALE, SETTLED, STILL};
use crate::app::App;
use crate::art::Ink;
use crate::i18n::t;
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Variant, icon_button};

/// The artwork's own pace in seconds: smooth enough for its large pixels, and light on the
/// processor the proof needs.
const FRAME: f64 = 1.0 / 20.0;

#[derive(Default)]
pub struct ProofUi {
    /// The proof whose artwork is open, and the app clock when it opened.
    open: Option<(Instant, f64)>,
    made: Option<Made>,
    second: Option<u64>,
    /// Scenes: a proof that runs, or rests at its end, without an export.
    scene: Option<Instant>,
    art: BlackHole,
    /// The app clock at the artwork's last frame, and its inks.
    drawn: Option<(f64, Ink)>,
}

/// A proof that exists, while its ending plays.
#[derive(Clone, Copy)]
struct Made {
    started: Instant,
    seconds: u64,
    /// The app clock when the export answered.
    at: f64,
}

impl Made {
    fn end(self) -> f64 {
        self.at + f64::from(FINALE)
    }
}

/// The export made its proof. The artwork, if open, plays its ending.
pub fn succeeded(app: &mut App, started: Instant) {
    let still = app.shell.marks.reduced_motion();
    let at = app.clock;
    let proof = &mut app.shell.proof;
    if !still && proof.open.is_some_and(|(open, _)| open == started) {
        proof.made = Some(Made {
            started,
            seconds: started.elapsed().as_secs(),
            at,
        });
    }
}

/// The proof on the card, and its result once it is made.
fn shown(app: &App) -> Option<(Instant, Option<Made>)> {
    let proof = &app.shell.proof;
    app.proving_export()
        .map(|started| (started, None))
        .or_else(|| proof.made.map(|made| (made.started, Some(made))))
        .or_else(|| proof.scene.map(|started| (started, None)))
}

/// Keeps the timer live even while the artwork is closed or motion is reduced, and draws the
/// artwork's next frame when it is due.
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let Some((started, made)) = shown(app).filter(|_| !app.locked) else {
        let proof = &app.shell.proof;
        if proof.open.is_some() || proof.second.is_some() {
            app.shell.proof = ProofUi::default();
        }
        return false;
    };
    // Reduce Motion, switched on during the ending, ends it.
    let still = app.shell.marks.reduced_motion();
    let ended = made.is_some_and(|made| still || app.clock >= made.end());
    if ended && app.shell.proof.scene.is_none() {
        app.shell.proof = ProofUi::default();
        return true;
    }
    let mut changed = false;
    if made.is_none() {
        // A new proof replaces the ending of the one before.
        app.shell.proof.made = None;
        let elapsed = started.elapsed();
        let seconds = elapsed.as_secs();
        tx.wake_after(Duration::from_secs(seconds + 1) - elapsed);
        changed = app.shell.proof.second.replace(seconds) != Some(seconds);
    }
    if let Some((open, since)) = app.shell.proof.open
        && open == started
    {
        if super::wordmark::window_hidden() {
            tx.wake_after(Duration::from_millis(250));
        } else if let Some(next) = draw(app, since, made) {
            tx.wake_at(next);
        }
    }
    changed
}

/// Draws the artwork if a frame is due. Returns when the next one is, or none for a still.
fn draw(app: &mut App, since: f64, made: Option<Made>) -> Option<f64> {
    let ink = if app.tk().dark {
        Ink::Night
    } else {
        Ink::Print
    };
    let still = app.shell.marks.reduced_motion();
    let now = app.clock;
    let proof = &mut app.shell.proof;
    if let Some((at, _)) = proof.drawn.filter(|(_, last)| *last == ink) {
        if still {
            return None;
        }
        if let Some(made) = made.filter(|made| at - made.at >= f64::from(SETTLED)) {
            return Some(made.end()).filter(|end| *end > now);
        }
        // The display's frames rarely land exactly: one a moment early is on time.
        if now < at + FRAME - 0.004 {
            return Some(at + FRAME);
        }
    }
    let time = if still { STILL } else { (now - since) as f32 };
    proof
        .art
        .draw(time, made.map(|made| (now - made.at) as f32), ink);
    proof.drawn = Some((now, ink));
    (!still).then_some(now + FRAME)
}

/// `--scene proof-running` and `--scene proof-made`: the open card during a proof, and playing
/// its ending, which then stays.
pub static SCENES: &[crate::app::Scene] = &[
    ("proof-running", |app| scene(app, false)),
    ("proof-made", |app| scene(app, true)),
];

fn scene(app: &mut App, made: bool) {
    let started = Instant::now();
    let at = app.clock;
    app.shell.proof.scene = Some(started);
    app.shell.proof.open = Some((started, at));
    app.shell.proof.made = made.then_some(Made {
        started,
        seconds: 75,
        at,
    });
}

pub(super) fn card(app: &App, tk: &Tk) -> Option<El> {
    let (started, made) = shown(app)?;
    let open = app
        .shell
        .proof
        .open
        .is_some_and(|(open, _)| open == started);
    // Keep a clipped slot mounted as the card grows upward. Otherwise the newly
    // inserted artwork can overlap the controls while the glass is opening.
    let slot = row()
        .key("sh-proof-slot")
        .w_full()
        .h(if open { tk.r(12.5) } else { 0. })
        .center()
        .clip_rounded(0.)
        .children(open.then(|| {
            el().key("sh-proof-art")
                // The card's full width, so each cell covers whole points.
                .size(tk.r(20.), tk.r(12.5))
                .fill(tk.background)
                .pixels(&app.shell.proof.art.pixels)
                .a11y_hidden()
        }));
    let status = col()
        .grow(1.)
        .min_w(0.)
        .role("status")
        .child(
            text(t("chrome:notifications.feedback.proofProgressTitle"))
                .font(tk.tsm(600.))
                .color(tk.fg)
                .wrap(),
        )
        .child(
            text(t(if made.is_some() {
                "chrome:notifications.feedback.proofReady"
            } else {
                "chrome:notifications.feedback.proofProgress"
            }))
            .font(tk.txs(400.))
            .color(tk.muted_fg)
            .wrap(),
        );
    let seconds = made.map_or_else(|| started.elapsed().as_secs(), |made| made.seconds);
    let toggle = icon_button(
        tk,
        "sh-proof-toggle",
        Variant::Ghost,
        tk.r(1.75),
        if open {
            &I::CHEVRON_DOWN
        } else {
            &I::CHEVRON_UP
        },
        tk.r(1.),
        t(if made.is_some() {
            "chrome:feedback.dismiss"
        } else if open {
            "chrome:notifications.feedback.proofHide"
        } else {
            "chrome:notifications.feedback.proofShow"
        }),
    )
    .expanded(open)
    .on_press(move |app: &mut App| {
        // Closing the ending closes the card with it: the proof is made.
        let now = app.clock;
        let proof = &mut app.shell.proof;
        proof.made = None;
        proof.drawn = None;
        proof.art = BlackHole::default();
        proof.open = (!open).then_some((started, now));
        if !open {
            draw(app, now, None);
        }
    });
    let controls = row()
        .key("sh-proof-controls")
        .w_full()
        .padding(tk.r(0.75))
        .center_y()
        .gap(tk.r(0.625))
        .child(super::wordmark::proof_k(
            tk.r(0.0625),
            crate::art::orange(),
            made.is_none(),
        ))
        .child(status)
        .child(
            text(format!("{}:{:02}", seconds / 60, seconds % 60))
                .font(tk.tsm(500.).mono())
                .color(tk.fg),
        )
        .child(toggle);
    Some(
        col()
            .key("sh-export-progress")
            .w_full()
            .clip_rounded(tk.r(0.75))
            .child(slot)
            .child(controls),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, answer_error, drop_answers, quiet_app};
    use serde_json::json;

    const PDF: &str = "ui.reports.export_pdf";

    fn runtime(reduced: bool) -> rune::Runtime<App> {
        let size = (480., 640.);
        let desktop = rune::App::new(rune::AppSpec::<App> {
            fonts: crate::FONTS,
            families: (crate::sans_stack(), crate::MONO),
            setup: Some(crate::setup),
            poll: Some(|app, now, tx| {
                app.clock = now;
                poll(app, tx)
            }),
            ..rune::AppSpec::new("Kassiber", size, quiet_app, |app, cx| {
                crate::shell::wordmark::observe(app, cx);
                let mut layer = Vec::new();
                crate::shell::overlays::toasts(app, &app.tk(), &mut layer);
                col().size(480., 640.).children(layer)
            })
        });
        let mut rt = desktop.headless_runtime(size, rune::Env::new(true, 1.));
        rt.set_system_reduced_motion(reduced);
        rt.update(|app, _| app.locked = false);
        rt.frame(1. / 60.);
        rt
    }

    fn prove(rt: &mut rune::Runtime<App>, flag: &'static str) -> Instant {
        rt.update(move |app, _| {
            app.send(PDF, json!({ flag: true }), "proof.test");
            drop_answers(app);
        });
        rt.frame(1. / 60.);
        rt.state.proving_export().unwrap()
    }

    fn finish(rt: &mut rune::Runtime<App>, reply: fn(&mut App, &str)) {
        rt.update(move |app, _| {
            let id = app
                .pending
                .iter()
                .find(|(_, (_, kind, _))| kind == PDF)
                .unwrap()
                .0
                .clone();
            reply(app, &id);
            app.pump();
        });
        rt.frame(1. / 60.);
    }

    fn made() -> serde_json::Value {
        json!({"calculation_proof":true})
    }

    #[test]
    fn artwork_is_optional_and_scoped_to_the_running_proof() {
        for (flag, reduced) in [("export_proof", false), ("calculation_proof", true)] {
            let mut rt = runtime(reduced);
            rt.update(|app, _| {
                app.send(
                    "ui.reports.preview_layout",
                    json!({"export_proof":true}),
                    "reports.print.layout",
                );
                app.send("ui.transactions.export_csv", json!({}), "txs.export");
                drop_answers(app);
            });
            rt.frame(1. / 60.);
            assert!(rt.find("sh-export-progress").is_some());
            assert!(rt.find("sh-proof-toggle").is_none());

            let started = prove(&mut rt, flag);
            let toggle = rt.find("sh-proof-toggle").unwrap();
            assert!(rt.find("sh-proof-art").is_none());
            rt.click("sh-proof-toggle");
            rt.frame(1. / 60.);
            assert_eq!(rt.find("sh-proof-toggle"), Some(toggle));
            let [_, y, _, h] = rt.presented("sh-proof-slot").unwrap().0;
            assert!(y + h <= rt.presented("sh-proof-controls").unwrap().0[1] + 1.);
            rt.frame(0.5);
            assert!(rt.find("sh-proof-art").unwrap().1 < toggle.1);
            assert_eq!(rt.find("sh-proof-toggle"), Some(toggle));
            rt.click("sh-proof-toggle");
            rt.frame(1. / 60.);
            assert!(rt.find("sh-proof-art").is_none());
            assert_eq!(rt.state.proving_export(), Some(started));
            rt.click("sh-proof-toggle");
            rt.frame(1. / 60.);
            // A refused proof has no ending. The other export keeps its plain card.
            finish(&mut rt, |app, id| {
                answer_error(app, id, json!({"code":"blocked","message":"Blocked"}));
            });
            assert!(rt.find("sh-proof-art").is_none());
            assert!(rt.find("sh-proof-toggle").is_none());
            assert!(rt.find("sh-export-progress").is_some());
        }
    }

    /// Open, a proof that was made plays its ending once. Closed or under Reduce Motion the card
    /// goes at once: the saved file's own notification says the rest.
    #[test]
    fn the_ending_plays_only_for_an_open_proof_that_was_made() {
        for (open, reduced) in [(true, false), (false, false), (true, true)] {
            let mut rt = runtime(reduced);
            prove(&mut rt, "calculation_proof");
            if open {
                rt.click("sh-proof-toggle");
                rt.frame(1. / 60.);
            }
            finish(&mut rt, |app, id| answer(app, id, PDF, made()));
            assert_eq!(rt.state.proving_export(), None);
            let plays = open && !reduced;
            assert_eq!(rt.find("sh-proof-art").is_some(), plays);
            assert_eq!(rt.find("sh-export-progress").is_some(), plays);
            rt.frame(f64::from(FINALE) / 2.);
            assert_eq!(rt.find("sh-proof-art").is_some(), plays);
            rt.frame(f64::from(FINALE) / 2.);
            rt.frame(1. / 60.);
            assert!(rt.find("sh-export-progress").is_none());
        }
    }

    /// The export can succeed while its proof does not reach the disk. That is no success here.
    #[test]
    fn a_saved_export_without_its_proof_has_no_ending() {
        let answers: [fn(&mut App, &str); 3] = [
            |app, id| {
                let data = json!({"calculation_proof":false, "verify_qr":{"status":"failed"}});
                answer(app, id, PDF, data);
            },
            |app, id| answer(app, id, PDF, json!({"verify_qr":{"status":"skipped"}})),
            // A plain comparison code is not the proof that was asked for.
            |app, id| answer(app, id, PDF, json!({"verify_qr":{"status":"created"}})),
        ];
        for reply in answers {
            let mut rt = runtime(false);
            prove(&mut rt, "export_proof");
            rt.click("sh-proof-toggle");
            rt.frame(1. / 60.);
            finish(&mut rt, reply);
            assert!(rt.find("sh-export-progress").is_none());
        }
        for data in [
            json!({"proof_embedded":true, "verify_qr":{"status":"failed"}}),
            json!({"verify_qr":{"status":"created", "proof":"png"}}),
        ] {
            assert!(crate::verify_qr::proof_made(&data), "{data}");
        }
    }

    /// The ending belongs to one proof in one book, and Reduce Motion ends it.
    #[test]
    fn the_ending_leaves_nothing_behind() {
        for change in ["book", "motion", "proof"] {
            let mut rt = runtime(false);
            prove(&mut rt, "calculation_proof");
            rt.click("sh-proof-toggle");
            rt.frame(1. / 60.);
            finish(&mut rt, |app, id| answer(app, id, PDF, made()));
            assert!(rt.find("sh-proof-art").is_some());
            match change {
                "book" => rt.update(|app, _| app.reset_book_state()),
                "motion" => rt.set_system_reduced_motion(true),
                _ => {
                    prove(&mut rt, "calculation_proof");
                    assert!(rt.find("sh-proof-art").is_none());
                    finish(&mut rt, |app, id| {
                        answer_error(app, id, json!({"code":"blocked","message":"Blocked"}));
                    });
                }
            }
            for _ in 0..3 {
                rt.frame(1. / 60.);
            }
            assert!(rt.state.shell.proof.made.is_none(), "{change}");
            assert!(rt.find("sh-proof-art").is_none(), "{change}");
        }
    }

    /// The artwork's frames replace an image. They must not run the whole view again, since the
    /// proof needs the processor.
    #[test]
    fn artwork_frames_do_not_rebuild_the_view() {
        let mut rt = runtime(false);
        prove(&mut rt, "calculation_proof");
        rt.click("sh-proof-toggle");
        rt.frame(1.);
        let commits = rt.stats.commits;
        for _ in 0..5 {
            let before = rt.state.shell.proof.drawn.unwrap().0;
            rt.frame(FRAME);
            assert!(rt.state.shell.proof.drawn.unwrap().0 > before);
        }
        let rebuilt = rt.stats.commits - commits;
        assert!(rebuilt <= 1, "only the timer may rebuild: {rebuilt}");
    }
}
