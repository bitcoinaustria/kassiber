//! Where a wallet's imported data ends. After its last row the lane is hatched:
//! an empty stretch there means that nobody knows, not that nothing happened.
//! The daemon decides which files are behind (`ui.sources.coverage`).
use std::collections::BTreeMap;

use rune::{El, LineCap, Shape, canvas, col, el, row, text};
use rune_kit::Placement;
use serde_json::{Value, json};

use super::board::Board;
use super::index::{Scale, Slot};
use super::{answer, paths};
use crate::app::{App, Reply, Ticket, ToastTone};
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::{
    self,
    button::{Variant, icon_button},
};

pub(in crate::transactions) const TAG: &str = "txs.timeline.tail";
const READ: &str = "txs.timeline.tail.read";
const SAVE: &str = "txs.timeline.tail.save";
const CARD: &str = "history-tail";

struct End {
    wallet_id: String,
    /// Date of the last imported row.
    through: String,
}

#[derive(Default)]
pub(in crate::transactions) struct Tails {
    scope: Value,
    book: u64,
    reading: Option<Ticket>,
    saving: Option<(Ticket, String)>,
    ends: BTreeMap<String, End>,
    open: Option<String>,
}

impl Tails {
    pub fn close(&mut self) -> bool {
        self.open.take().is_some()
    }
}

pub(in crate::transactions) fn poll(a: &mut App) -> bool {
    if a.txs.refreshing {
        return false;
    }
    if !paths::eligible(a) {
        return a.txs.tails.close();
    }
    let scope = a.expected_scope();
    let tails = &a.txs.tails;
    if scope["profile_id"].as_str().is_none_or(str::is_empty)
        || tails.scope == scope && tails.book == a.book_generation
    {
        return false;
    }
    let ticket = a.send_ticket("ui.sources.coverage", json!({}), READ);
    let (book, tails) = (a.book_generation, &mut a.txs.tails);
    if tails.scope != scope {
        *tails = Tails::default();
    }
    tails.scope = scope;
    tails.book = book;
    tails.reading = Some(ticket);
    true
}

pub(in crate::transactions) fn reply(a: &mut App, tag: &str, r: &Reply) {
    let answers = |ticket: Option<&Ticket>| ticket.is_some_and(|ticket| ticket.answers(a));
    if tag == SAVE {
        if !answers(a.txs.tails.saving.as_ref().map(|(ticket, _)| ticket)) {
            return;
        }
        let (_, wallet) = a.txs.tails.saving.take().unwrap();
        if let Some(e) = &r.error {
            a.toast(
                ToastTone::Error,
                &t("transactions:timeline.answer.failed"),
                Some(e.clone()),
                Some("tx-tail"),
            );
            return;
        }
        if r.data["cleared"] != true {
            a.txs.tails.close();
            a.txs.tails.ends.retain(|_, end| end.wallet_id != wallet);
            remembered(a, wallet);
        }
        a.refresh_reads();
        return;
    }
    if tag != READ || !answers(a.txs.tails.reading.as_ref()) {
        return;
    }
    a.txs.tails.reading = None;
    if r.error.is_some() {
        return;
    }
    let mut ends = BTreeMap::new();
    let mut names = BTreeMap::<&str, usize>::new();
    let sources = r.data["sources"].as_array();
    for s in sources.into_iter().flatten() {
        let (Some(name), Some(id)) = (s["wallet"].as_str(), s["wallet_id"].as_str()) else {
            continue;
        };
        *names.entry(name).or_default() += 1;
        if s["source_mode"] == "file"
            && s["reason"] == "file_ends_before_period_end"
            && let Some(at) = s["covered_through"].as_str()
        {
            let end = End {
                wallet_id: id.to_owned(),
                through: at.replace('T', " "),
            };
            ends.insert(name.to_owned(), end);
        }
    }
    // Lanes go by name. Two wallets sharing one cannot share an end.
    ends.retain(|name, _| names[name.as_str()] == 1);
    a.txs.tails.ends = ends;
    if a.txs
        .tails
        .open
        .as_ref()
        .is_some_and(|w| !a.txs.tails.ends.contains_key(w))
    {
        a.txs.tails.close();
    }
}

fn remembered(a: &mut App, wallet: String) {
    let scope = a.expected_scope();
    let undo = crate::toastopen::ToastAction {
        id: "undo-tail",
        label: t("transactions:timeline.answer.undo"),
        name: t("transactions:timeline.answer.undoLong"),
        look: Default::default(),
        run: std::rc::Rc::new(move |a| {
            a.toasts.retain(|toast| toast.key != Some("tx-tail"));
            if !a.locked && a.expected_scope() == scope && a.txs.tails.saving.is_none() {
                attest(a, wallet.clone(), json!({"clear":true}));
            }
        }),
    };
    a.toast_with(
        ToastTone::Success,
        &t("transactions:timeline.tail.saved"),
        None,
        Some("tx-tail"),
        vec![undo],
    );
}

fn attest(a: &mut App, wallet: String, mut args: Value) {
    args["wallet"] = json!(wallet);
    args["expected_scope"] = a.expected_scope();
    let ticket = a.send_ticket("ui.sources.attest_coverage", args, SAVE);
    a.txs.tails.saving = Some((ticket, wallet));
}

fn quiet_since(a: &mut App) {
    let tails = &a.txs.tails;
    let Some(end) = tails.open.as_ref().and_then(|w| tails.ends.get(w)) else {
        return;
    };
    if tails.saving.is_none() {
        let day: String = end.through.chars().take(10).collect();
        let args = json!({"kind":"no_activity_after", "date":day});
        attest(a, end.wallet_id.clone(), args);
    }
}

fn import(a: &mut App) {
    let tails = &mut a.txs.tails;
    let Some(end) = tails.open.take().and_then(|w| tails.ends.get(&w)) else {
        return;
    };
    let wallet = end.wallet_id.clone();
    if !a.ov.add_open && !crate::wallets::add::submitting(a) {
        crate::wallets::add::open_history(a, Some(wallet));
    }
}

/// The hatched rest of a lane, from the first period after its last row.
pub(super) fn hatch(
    board: &Board<'_>,
    lane: usize,
    left: impl Fn(usize) -> f32,
    width: f32,
    [top, height]: [f32; 2],
) -> Option<[El; 2]> {
    if board.hide {
        return None;
    }
    let tk = board.tk;
    let name = &board.index.wallets[lane];
    let end = board.ui.tails.ends.get(name)?;
    let last = Slot::new(&end.through, board.ui.timeline.scale);
    let first = board
        .columns
        .iter()
        .position(|c| c.slot > last && c.slot != Slot::Unknown)?;
    let x = left(first).max(0.);
    let w = board
        .columns
        .iter()
        .position(|c| c.slot == Slot::Unknown)
        .map_or(width, &left)
        - x;
    if w < tk.r(1.) {
        return None;
    }
    let mut lines = Shape::new();
    let step = tk.r(0.625);
    let ink = tk.muted_fg.alpha(0.16);
    for n in 0..((w + height) / step) as usize + 1 {
        let at = n as f32 * step;
        lines = lines.line([at, 0.], [at - height, height], 1., LineCap::Butt, ink);
    }
    let day = Slot::new(&end.through, Scale::Day).label(Scale::Day);
    let label = tr("transactions:timeline.tail.until", &[("date", &day)]);
    let wallet = name.clone();
    let font = tk.t2xs(500.);
    let room = (w - tk.r(1.25)).max(0.);
    let fits = |s: &str| ui::table::text_width(s, font) + tk.r(0.75) <= room;
    // The date is the news. Without room for the sentence, keep that whole.
    let shown = [label.clone(), format!("– {day}"), day]
        .into_iter()
        .find(|s| fits(s));
    Some([
        el().key(format!("history-tail-{lane}"))
            .absolute(x, top + 1.)
            .size(w, height - 2.)
            .clip_rounded(0.)
            .role("button")
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .label(format!("{name} · {label}"))
            .hover(tk.fg.alpha(0.03))
            .on_press(move |a: &mut App| {
                a.txs.answers.close();
                a.txs.tails.open = Some(wallet.clone());
            })
            .child(canvas(lines).absolute(0., 0.).size(w, height).inert()),
        el().key(format!("history-until-{lane}"))
            .absolute(x + tk.r(0.75), top + height / 2. - tk.r(0.625))
            .size(room, tk.r(1.25))
            .inert()
            .a11y_hidden()
            .children(shown.map(|label| {
                row()
                    .h_full()
                    .center_y()
                    .px(tk.r(0.375))
                    .radius(tk.r(0.625))
                    .fill(tk.card)
                    .child(text(label).font(font).color(tk.muted_fg))
            })),
    ])
}

pub(super) fn card(a: &App, tk: &Tk, board: &Board<'_>, layer: &mut Vec<El>) {
    let tails = &a.txs.tails;
    let Some((name, end)) = tails
        .open
        .as_ref()
        .and_then(|name| Some((name, tails.ends.get(name)?)))
    else {
        return;
    };
    let Ok(lane) = board.index.wallets.binary_search(name) else {
        return;
    };
    if board.hide || !board.lanes.contains(&lane) {
        return;
    }
    let day = Slot::new(&end.through, Scale::Day).label(Scale::Day);
    let saving = tails.saving.is_some();
    let title = t("transactions:timeline.tail.title");
    let close = icon_button(
        tk,
        "history-tail-close",
        Variant::Ghost,
        tk.r(1.75),
        &I::X,
        tk.r(0.875),
        t("common:actions.close"),
    )
    .on_press(|a: &mut App| {
        a.txs.tails.close();
    });
    let choice = |key: &str, label: &str, busy: bool| {
        answer::option(
            tk,
            format!("history-tail-{key}"),
            &format!("transactions:timeline.tail.{label}"),
            t(&format!("transactions:timeline.tail.{label}Hint")),
            busy,
            !saving,
        )
    };
    let (file, quiet) = (
        choice("import", "import", false),
        choice("quiet", "quiet", saving),
    );
    let (file, quiet) = if saving {
        (file, quiet)
    } else {
        (file.on_press(import), quiet.on_press(quiet_since))
    };
    let body = col()
        .key(CARD)
        .role("dialog")
        .label(title.clone())
        .focusable(true)
        .w(tk.r(21.))
        .padding(tk.r(1.))
        .gap(tk.r(0.75))
        .child(
            row()
                .w_full()
                .gap(tk.r(0.5))
                .justify_between()
                .child(
                    col()
                        .min_w(0.)
                        .shrink()
                        .gap(tk.r(0.125))
                        .child(
                            text(name.clone())
                                .font(tk.txs(400.))
                                .color(tk.muted_fg)
                                .truncate(),
                        )
                        .child(
                            text(title)
                                .font(tk.tbase(600.))
                                .color(tk.fg)
                                .wrap()
                                .role("heading"),
                        ),
                )
                .child(close),
        )
        .child(answer::note(
            tk,
            tr("transactions:timeline.tail.body", &[("date", &day)]),
        ))
        .child(
            col()
                .role("group")
                .w_full()
                .gap(tk.r(0.375))
                .child(file)
                .child(quiet),
        );
    layer.push(crate::shell::anchored(
        tk,
        crate::shell::glass(tk, body),
        &format!("history-tail-{lane}"),
        Placement::Bottom,
        tk.r(0.375),
    ));
}

#[cfg(test)]
mod tests {
    use super::super::tests::{page, press, scene, settle};
    use super::*;
    use crate::app::Privacy;
    use crate::app::tests::{answer, drop_answers};
    use crate::i18n::Lang;
    use rune::Runtime;

    fn respond(rt: &mut Runtime<App>, kind: &str, data: Value) -> Value {
        let mut args = Value::Null;
        rt.update(|a, _| {
            args = a
                .sent
                .iter()
                .rev()
                .find(|(k, _)| k == kind)
                .expect(kind)
                .1
                .clone();
            let id = a
                .pending
                .iter()
                .find(|(_, (tag, k, _))| tag.starts_with(TAG) && k == kind)
                .expect("pending")
                .0
                .clone();
            drop_answers(a);
            answer(a, &id, kind, data.clone());
            a.pump();
        });
        settle(rt);
        args
    }

    fn source(id: &str, wallet: &str, mode: &str, through: &str) -> Value {
        json!({"wallet_id":id,"wallet":wallet,"source_mode":mode,"covered_through":through,
            "reason":"file_ends_before_period_end"})
    }

    #[test]
    fn a_lane_is_hatched_after_its_file_ends_until_the_owner_says_it_was_quiet() {
        let mut rt = scene(1080., Lang::De);
        rt.update(|a, _| {
            a.reads.insert(
                "ui.profiles.snapshot".into(),
                Reply {
                    kind: "ui.profiles.snapshot".into(),
                    data: json!({"activeWorkspaceId":"w","activeProfileId":"p"}),
                    error: None,
                    error_detail: Value::Null,
                    elapsed: Default::default(),
                },
            );
            let row = |id: &str, wallet: &str, date: &str| json!({"id":id,"account":wallet,"date":date,"amountSat":1000,"asset":"BTC"});
            page(a, json!([
                row("1", "File", "2024-01-04 10:00"),
                row("2", "Live", "2024-01-05 10:00"),
                row("3", "Twin", "2024-01-06 10:00"),
                row("4", "Vault", "2024-06-04 10:00"),
            ]), false);
            a.txs.list_key = "{}".into();
            a.sent.clear();
            assert!(poll(a));
            assert!(!poll(a));
        });
        let sources = json!({"sources":[
            source("f", "File", "file", "2024-01-04T10:00:00Z"),
            source("l", "Live", "live", "2024-01-05T10:00:00Z"),
            source("t1", "Twin", "file", "2024-01-06T10:00:00Z"),
            source("t2", "Twin", "file", "2024-01-02T10:00:00Z"),
            // Its last row is the newest period on the board.
            source("v", "Vault", "file", "2024-06-04T10:00:00Z"),
        ]});
        respond(&mut rt, "ui.sources.coverage", sources);
        let lanes: Vec<_> = (0..4)
            .filter(|lane| rt.find(&format!("history-tail-{lane}")).is_some())
            .collect();
        assert_eq!(lanes, [0]);
        press(&mut rt, "history-tail-0");
        assert!(rt.find(CARD).is_some());
        press(&mut rt, "history-tail-quiet");
        let args = respond(
            &mut rt,
            "ui.sources.attest_coverage",
            json!({"wallet_id":"f"}),
        );
        assert_eq!(
            (&args["wallet"], &args["kind"], &args["date"]),
            (
                &json!("f"),
                &json!("no_activity_after"),
                &json!("2024-01-04")
            )
        );
        assert!(rt.find(CARD).is_none() && rt.find("history-tail-0").is_none());
        let toast = rt
            .state
            .toasts
            .iter()
            .find(|t| t.key == Some("tx-tail"))
            .unwrap();
        let undo = toast.actions[0].run.clone();
        rt.update(|a, _| undo(a));
        let args = respond(
            &mut rt,
            "ui.sources.attest_coverage",
            json!({"cleared":true}),
        );
        assert_eq!(args["clear"], true);
        rt.update(|a, _| {
            a.txs.tails.ends.insert(
                "File".into(),
                End {
                    wallet_id: "f".into(),
                    through: "2024-01-04 10:00".into(),
                },
            );
            a.prefs.privacy = Privacy::HideAmounts;
        });
        settle(&mut rt);
        assert!(rt.find("history-tail-0").is_none());
    }
}
