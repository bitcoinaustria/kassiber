//! Local presentation only. Never copy daemon payloads or pairing material into this feed.
use super::*;
use crate::format::parse_ts;

#[cfg(feature = "pro")]
const LIMIT: usize = 100;

pub(crate) struct Transfer {
    at: String,
    book: bool,
    queue: bool,
    sent: bool,
    alias: String,
}

impl Transfer {
    fn enabled(&self, prefs: &crate::app::Prefs) -> bool {
        if self.book {
            prefs.experimental_sync
        } else {
            prefs.experimental_pro && prefs.experimental_sharing
        }
    }

    pub(crate) fn row(&self, app: &App, tk: &Tk, compact: bool, last: bool) -> El {
        use crate::ui::table as tb;
        let (glyph, ink) = if self.queue {
            (&I::ARROW_RIGHT_LEFT, tk.primary)
        } else if self.sent {
            (&I::ARROW_UP_RIGHT, tk.chart_btc)
        } else {
            (&I::ARROW_DOWN_LEFT, tk.primary)
        };
        let title = t(if self.queue {
            "review:activity.queueExchanged"
        } else {
            match (self.book, self.sent) {
                (true, true) => "review:activity.bookSent",
                (true, false) => "review:activity.bookReceived",
                (false, true) => "review:activity.psbtSent",
                (false, false) => "review:activity.psbtReceived",
            }
        });
        let name = if self.alias.is_empty() || app.prefs.hide_sensitive() {
            t("review:activity.otherDevice")
        } else {
            self.alias.clone()
        };
        let when = Some(self.at.as_str());
        let mut line = tb::tr(tk, last)
            .role("listitem")
            .px(tk.r(tb::EDGE))
            .py(tk.r(0.625))
            .gap(tk.r(0.75));
        if !compact {
            line = line.child(rune::el().w(tk.r(0.875))).child(
                text(time::short_time(when))
                    .font(tk.txs(400.).features("'tnum' 1"))
                    .color(tk.muted_fg)
                    .w(tk.r(4.25))
                    .single_line()
                    .help(time::history_date(when)),
            );
        }
        line = line
            .child(
                row()
                    .size(tk.r(1.75), tk.r(1.75))
                    .radius(tk.r(0.375))
                    .center()
                    .fill(ink.alpha(0.12))
                    .child(ic(glyph, tk.r(0.95), ink).a11y_hidden()),
            )
            .child(
                col()
                    .grow(1.)
                    .w(0.)
                    .min_w(0.)
                    .gap(tk.r(0.125))
                    .child(text(title).font(tk.tsm(500.)).color(tk.fg).wrap())
                    .child(
                        text(name)
                            .font(tk.txs(400.))
                            .color(tk.muted_fg)
                            .single_line()
                            .truncate()
                            .min_w(0.),
                    ),
            );
        if compact {
            line.child(
                text(time::history_date(when))
                    .font(tk.txs(400.))
                    .color(tk.muted_fg),
            )
        } else if app.reports.diag.act.transfers_only {
            line
        } else {
            line.child(crate::ui::tag(
                tk,
                tk.muted_fg,
                None,
                t("review:activity.session"),
            ))
        }
    }
}

#[cfg(feature = "pro")]
pub(crate) enum Payload {
    Book,
    Psbt,
    Queue,
}

#[cfg(feature = "pro")]
impl Payload {
    /// Called only on a matched response. A received book remains pollable until saved.
    pub(crate) fn completed(self, previous: &str, phase: &str, alias: &str) -> Option<Transfer> {
        if phase == previous
            || !(if matches!(self, Self::Queue) {
                phase == "queue_preview"
            } else {
                matches!(phase, "sent" | "received")
            })
        {
            return None;
        }
        let alias = alias
            .trim()
            .chars()
            .filter(|c| {
                !c.is_control() && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
            .take(64)
            .collect();
        Some(Transfer {
            at: super::super::logstore::iso_from_secs(crate::format::now_secs()),
            book: matches!(self, Self::Book),
            queue: matches!(self, Self::Queue),
            sent: phase == "sent",
            alias,
        })
    }
}

#[cfg(feature = "pro")]
pub(crate) fn record(app: &mut App, event: Transfer) {
    if !app.locked && event.enabled(&app.prefs) {
        let items = &mut app.reports.diag.act.transfers;
        items.push_front(event);
        items.truncate(LIMIT);
    }
}

#[cfg(feature = "pro")]
pub(crate) fn prune(app: &mut App) {
    let prefs = &app.prefs;
    let st = &mut app.reports.diag.act;
    st.transfers.retain(|e| e.enabled(prefs));
    if st.transfers.is_empty() {
        st.transfers_only = false;
    }
}

pub(crate) fn recent(app: &App) -> impl Iterator<Item = &Transfer> {
    app.reports
        .diag
        .act
        .transfers
        .iter()
        .filter(|e| !app.locked && e.enabled(&app.prefs))
}

pub(super) enum Entry<'a> {
    Edit(&'a Value),
    Transfer(&'a Transfer),
}

impl Entry<'_> {
    pub(super) fn when(&self) -> Option<&str> {
        match self {
            Self::Edit(e) => e["changed_at"].as_str(),
            Self::Transfer(e) => Some(&e.at),
        }
    }
}

/// Merge into the loaded page without changing the daemon order, cursor or edit count.
pub(super) fn timeline(app: &App) -> Vec<Entry<'_>> {
    let st = &app.reports.diag.act;
    let start = if st.transfers_only {
        None
    } else {
        st.start.as_deref().and_then(parse_ts)
    };
    let include = st.transfers_only
        || (st.cursor.is_none()
            && menu_filter_count(st) == 0
            && st.transaction.text.trim().is_empty());
    let mut local = recent(app)
        .filter_map(|e| {
            let at = parse_ts(&e.at)?;
            (include
                && (st.transfers_only
                    || st.date != "year"
                    || e.at.get(..4) == Some(st.year.text.trim()))
                && start.is_none_or(|s| at >= s))
            .then_some((at, e))
        })
        .collect::<Vec<_>>();
    local.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut local = local.into_iter().peekable();
    let mut result = Vec::new();
    if !st.transfers_only {
        for edit in &st.events {
            let item = Entry::Edit(edit);
            if local.peek().is_some() {
                let at = item.when().and_then(parse_ts).unwrap_or(f64::NEG_INFINITY);
                while let Some((_, e)) = local.next_if(|(ts, _)| *ts >= at) {
                    result.push(Entry::Transfer(e));
                }
            }
            result.push(item);
        }
    }
    result.extend(local.map(|(_, e)| Entry::Transfer(e)));
    result
}

#[cfg(all(feature = "tooling", feature = "pro"))]
pub(crate) fn sample(a: &mut App) {
    a.prefs.experimental_sync = true;
    a.prefs.experimental_pro = true;
    a.prefs.experimental_sharing = true;
    let now = crate::format::now_secs();
    for (payload, phase, alias, ago) in [
        (Payload::Book, "received", "Max Server", 14400.),
        (Payload::Psbt, "sent", "Bob Thinkpad", 2400.),
        (Payload::Psbt, "received", "Alice Mac", 420.),
    ] {
        if let Some(mut item) = payload.completed("waiting", phase, alias) {
            item.at = super::super::logstore::iso_from_secs(now - ago);
            record(a, item);
        }
    }
}

#[cfg(all(test, feature = "pro"))]
mod tests {
    use super::*;
    use crate::app::tests::quiet_app;

    fn enabled_app() -> App {
        let mut a = quiet_app();
        a.locked = false;
        a.prefs.experimental_sync = true;
        a.prefs.experimental_pro = true;
        a.prefs.experimental_sharing = true;
        a
    }

    #[test]
    fn interleaves_without_rewriting_history_or_paging() {
        let mut a = enabled_app();
        let st = &mut a.reports.diag.act;
        st.events = vec![
            json!({"changed_at":"2026-03-01T10:01:00Z"}),
            json!({"changed_at":"2026-03-01T09:00:00Z"}),
        ];
        st.next_cursor = Some("next".into());
        let mut event = Payload::Book
            .completed("waiting", "received", "Max Server")
            .unwrap();
        event.at = "2026-03-01T10:00:00Z".into();
        record(&mut a, event);
        assert!(matches!(
            timeline(&a).as_slice(),
            [Entry::Edit(_), Entry::Transfer(_), Entry::Edit(_)]
        ));
        a.reports.diag.act.start = Some("2026-03-01T10:00:01Z".into());
        assert_eq!(timeline(&a).len(), 2);
        a.reports.diag.act.start = None;
        a.reports.diag.act.source = "gui";
        assert_eq!(timeline(&a).len(), 2);
        a.reports.diag.act.source = "all";
        a.reports.diag.act.transaction = TextEdit::new("tx");
        assert_eq!(timeline(&a).len(), 2);
        let before = args(&mut a.reports.diag.act);
        a.reports.diag.act.transfers_only = true;
        assert!(matches!(timeline(&a).as_slice(), [Entry::Transfer(_)]));
        assert_eq!(before, args(&mut a.reports.diag.act));
        assert_eq!(a.reports.diag.act.next_cursor.as_deref(), Some("next"));
        a.reports.diag.act.leave();
        assert!(!a.reports.diag.act.transfers_only);
        assert_eq!(recent(&a).count(), 1);
    }

    #[test]
    fn only_successes_survive_and_each_permission_clears_its_own_entries() {
        let mut a = enabled_app();
        for phase in [
            "waiting",
            "ready",
            "failed",
            "cancelled",
            "saved",
            "compare",
        ] {
            assert!(Payload::Book.completed("waiting", phase, "").is_none());
        }
        for i in 0..=LIMIT {
            record(
                &mut a,
                Payload::Book
                    .completed("sending", "sent", &i.to_string())
                    .unwrap(),
            );
        }
        assert_eq!(recent(&a).count(), LIMIT);
        assert_eq!(recent(&a).last().unwrap().alias, "1");
        record(
            &mut a,
            Payload::Psbt
                .completed("waiting", "received", &"A\u{202e}\n".repeat(75))
                .unwrap(),
        );
        assert_eq!(recent(&a).next().unwrap().alias, "A".repeat(64));
        a.prefs.experimental_sync = false;
        prune(&mut a);
        assert_eq!(a.reports.diag.act.transfers.len(), 1);
        a.prefs.experimental_pro = false;
        prune(&mut a);
        assert!(a.reports.diag.act.transfers.is_empty());
        a.prefs.experimental_sync = true;
        record(
            &mut a,
            Payload::Book.completed("sending", "sent", "A").unwrap(),
        );
        a.lock_session(false);
        assert!(a.reports.diag.act.transfers.is_empty());
    }

    #[test]
    fn private_alias_never_reaches_hidden_text_or_hover() {
        use crate::ui::oneline::probe::{elements, hovers};
        for compact in [true, false] {
            for hidden in [true, false] {
                let els = elements(480., move || {
                    let mut a = enabled_app();
                    if hidden {
                        a.prefs.privacy = crate::app::Privacy::HideAll;
                    }
                    Payload::Book
                        .completed("sending", "sent", "Alice Mac")
                        .unwrap()
                        .row(&a, &Tk::new(true, 1.), compact, true)
                });
                assert_eq!(
                    els.iter().any(|e| e.text.as_deref() == Some("Alice Mac")),
                    !hidden
                );
                assert!(!hovers(&els).iter().any(|h| h.contains("Alice Mac")));
            }
        }
    }
}
