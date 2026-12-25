//! What only the user can settle, one line each with its answers beside it.

use rune::{El, col, row, text};
use serde_json::Value;

use super::model::{self, Question};
use super::table::{mount, pill, toggle, unit_label};
use super::view::quiet;
use super::{Menu, st, stm};
use crate::app::App;
use crate::i18n::{has, t, tc, tr};
use crate::theme::Tk;
use crate::ui::button::{self, Size, Variant, button};
use crate::ui::kit_menu::{Entry, Item};
use crate::ui::popup::{Kind, trigger};

/// Questions shown before "more".
const FIRST: usize = 3;

/// A ledger Type in the user's language.
pub(super) fn kind_label(kind: &str) -> String {
    let key = kind.to_lowercase().replace(' ', "_");
    let key = format!("connections:columns.kind.{key}");
    if has(&key) {
        t(&key)
    } else {
        crate::overview::l10n::transaction_type(kind)
    }
}

fn ask_text(app: &App, q: &Question) -> String {
    let hidden = app.prefs.hide_sensitive();
    let shown = |v: Option<&str>| match v {
        Some(_) if hidden => crate::theme::MASK.to_owned(),
        other => other.unwrap_or("").to_owned(),
    };
    // A unit is asked for a column, by the name the file gives it.
    let columns = st(app).answer.iter().flat_map(|a| &a.columns);
    let mut columns = columns.filter(|c| Some(c.index) == q.column);
    let header = columns.next().map(|c| c.header.clone());
    let value = match q.kind.as_str() {
        "unit" | "currency" => header.unwrap_or_default(),
        _ => shown(q.value.as_deref()),
    };
    let example = shown(q.example.as_deref());
    let kind = if q.asks_status() { "status" } else { &q.kind };
    let bare = format!("connections:columns.ask.{kind}Bare");
    let key = format!("connections:columns.ask.{kind}");
    let key = if value.is_empty() && has(&bare) {
        bare
    } else {
        key
    };
    if !has(&key) {
        return value;
    }
    tr(&key, &[("value", &value), ("example", &example)])
}

fn option_label(q: &Question, option: &Value) -> String {
    let raw = option.as_str().unwrap_or("");
    if q.asks_status() {
        return t(if raw == "skip" {
            "connections:columns.option.notDone"
        } else {
            "connections:columns.option.yes"
        });
    }
    match (q.kind.as_str(), raw) {
        ("label", "Deposit") => t("connections:columns.option.in"),
        ("label", "Withdrawal") => t("connections:columns.option.out"),
        ("label", "Transfer") => t("connections:columns.option.own"),
        (_, "skip") => t("connections:columns.option.skip"),
        ("unit" | "currency", unit) => unit_label(unit),
        ("date_order", "dmy") => t("connections:columns.option.day"),
        ("date_order", "mdy") => t("connections:columns.option.month"),
        ("date_order", "ymd") => t("connections:columns.option.year"),
        ("decimal", sign) => {
            // The sign the example shows either starts the decimals or groups thousands.
            let shown = q.example.as_deref().and_then(|e| {
                let last = e.rfind([',', '.'])?;
                e.get(last..last + 1)
            });
            t(if shown.is_none_or(|s| s == sign) {
                "connections:columns.option.decimals"
            } else {
                "connections:columns.option.thousands"
            })
        }
        ("no_type", "sign") => t("connections:columns.option.sign"),
        ("fee_included", _) => t(if model::yes(option) {
            "connections:columns.option.yes"
        } else {
            "connections:columns.option.no"
        }),
        _ => kind_label(raw),
    }
}

/// One question on one line, its answers beside it. A suggestion stands out but books nothing
/// until it is pressed; a settled one shows what holds.
fn ask(
    app: &App,
    tk: &Tk,
    layer: &mut Vec<El>,
    q: &Question,
    holds: Option<&Value>,
    last: bool,
) -> El {
    let s = st(app);
    let words = ask_text(app, q);
    let mut say = row()
        .center_y()
        .flex_wrap()
        .gap(tk.r(0.625))
        .min_w(0.)
        .child(
            text(words.clone())
                .font(tk.tsm(if holds.is_some() { 400. } else { 500. }))
                .color(if holds.is_some() { tk.muted_fg } else { tk.fg })
                .wrap()
                .shrink(),
        );
    if q.count > 0 && holds.is_none() {
        say = say.child(quiet(tk, tc("connections:columns.rows", q.count, &[])).single_line());
    }
    let pick = holds.or(q.suggestion.as_ref());
    let all = q.options.len() <= 3;
    let (first, rest) = q.meanings();
    let word = q.kind == "label" && !all && !first.is_empty();
    let side: Vec<&Value> = if q.kind == "fee_included" {
        // "Yes" reads first.
        let (yes, no): (Vec<_>, Vec<_>) = q.options.iter().partition(|o| model::yes(o));
        yes.into_iter().chain(no).collect()
    } else if all {
        q.options.iter().collect()
    } else if word {
        // What it is taken for, then what a word mostly means.
        let beside = pick.filter(|p| !first.contains(p));
        beside.into_iter().chain(first.iter().copied()).collect()
    } else {
        q.suggestion.iter().filter(|_| holds.is_none()).collect()
    };
    let mut answers = row().center_y().gap(tk.r(0.375));
    for (i, option) in side.into_iter().enumerate() {
        let on = pick.is_none() || pick == Some(option);
        let label = option_label(q, option);
        let (question, to) = (q.clone(), option.clone());
        let mut b = button(
            tk,
            format!("columns-answer-{}-{i}", q.id),
            if on { Variant::Outline } else { Variant::Ghost },
            Size::Xs,
            None,
            &label,
            true,
        )
        .label(format!("{words} {label}"))
        .on_press(move |a: &mut App| super::settle(a, &question, &to));
        if pick == Some(option) {
            b = b.checked(true);
        }
        answers = answers.child(b);
    }
    if !all {
        let anchor = format!("columns-ask-{}", q.id);
        let open = s.menu == Some(Menu::Question(q.id.clone()));
        let label = match holds {
            Some(_) if word => t("connections:columns.other"),
            Some(now) => option_label(q, now),
            None if word => t("connections:columns.other"),
            None if q.suggestion.is_some() => t("connections:columns.other"),
            None => t("connections:columns.choose"),
        };
        if open {
            let entry = |option: &Value| {
                let (question, to) = (q.clone(), option.clone());
                Entry::Item(
                    Item::new(option_label(q, option))
                        .checked(pick == Some(option))
                        .on_select(move |a: &mut App| super::settle(a, &question, &to)),
                )
            };
            // Leaving the rows out is no meaning like the others.
            let (skip, kinds): (Vec<_>, Vec<_>) = (if word {
                rest
            } else {
                q.options.iter().collect()
            })
            .into_iter()
            .partition(|o| o.as_str() == Some("skip"));
            let mut entries: Vec<Entry> = kinds.into_iter().map(entry).collect();
            if !skip.is_empty() {
                entries.push(Entry::Sep);
                entries.extend(skip.into_iter().map(entry));
            }
            mount(tk, layer, &anchor, entries);
        }
        let id = q.id.clone();
        let mut b = pill(tk, anchor, None, &label, true).label(format!("{words} {label}"));
        if word || holds.is_none() && q.suggestion.is_some() {
            // The suggestion beside it is the one that stands out.
            b = b.fill(rune::Color::TRANSPARENT);
        }
        answers = answers.child(trigger(b, Kind::Menu, open, move |a: &mut App| {
            toggle(a, Menu::Question(id.clone()))
        }));
    }
    let mut line = row()
        .key(format!("columns-question-{}", q.id))
        .w_full()
        .flex_wrap()
        .center_y()
        .justify_between()
        .gap(tk.r(0.625))
        .min_h(tk.r(2.875))
        .py(tk.r(0.5))
        .role("group")
        .label(words)
        .child(say.shrink())
        .child(answers);
    if !last {
        line = line
            .border_sides([0., 0., 1., 0.], tk.border.alpha(tk.border.a * 0.6))
            .border_layout();
    }
    line
}

/// The open questions, a few at a time, and the settled ones when asked for.
pub(super) fn view(app: &App, tk: &Tk, layer: &mut Vec<El>) -> Option<El> {
    let s = st(app);
    let open = super::questions(s);
    let done = if s.show_settled {
        super::settled(s)
    } else {
        vec![]
    };
    if open.is_empty() && done.is_empty() {
        return None;
    }
    let shown = if s.all_questions || open.len() <= FIRST {
        open.len()
    } else {
        FIRST
    };
    let more = open.len() - shown;
    let count = shown + done.len();
    let mut list = col()
        .key("columns-questions")
        .w_full()
        .px(tk.r(1.))
        .radius(tk.r(0.75))
        .fill(button::soft_fill(tk));
    let lines = open[..shown].iter().map(|q| ((*q).clone(), None));
    let lines = lines.chain(done.into_iter().map(|(q, holds)| (q, Some(holds))));
    for (i, (q, holds)) in lines.enumerate() {
        let last = i + 1 == count && more == 0;
        list = list.child(ask(app, tk, layer, &q, holds.as_ref(), last));
    }
    if more > 0 {
        list = list.child(
            row().py(tk.r(0.375)).child(
                button(
                    tk,
                    "columns-more",
                    Variant::Link,
                    Size::Xs,
                    None,
                    &tc("connections:columns.more", more, &[]),
                    true,
                )
                .on_press(|a: &mut App| stm(a).all_questions = true),
            ),
        );
    }
    Some(list)
}
