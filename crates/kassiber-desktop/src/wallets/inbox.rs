//! Book-scoped, local proposal counts. Never cache or display PSBTs in the shell.
use crate::{
    app::{App, Reply, Ticket, ToastTone},
    i18n::{t, tr},
    icons as I,
    theme::Tk,
    ui::button::{Size, Variant, button},
};
use rune::{El, col, row, text};
use serde_json::{Value, json};

#[derive(Default)]
pub(crate) struct State {
    generation: Option<u64>,
    pending: Option<Ticket>,
    data: Value,
    offset: usize,
    target: Option<(String, String)>,
    ready: std::collections::BTreeSet<String>,
    sent: Vec<Value>,
    failed: bool,
}
impl State {
    pub fn applied(&mut self, ready: &Value) {
        self.ready.clear();
        self.ready.extend(
            ready
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned),
        );
        while self.ready.len() > 256 {
            self.ready.pop_first();
        }
        self.invalidate();
    }
    pub fn complete(&self, revision: &Value) -> bool {
        revision.as_str().is_some_and(|v| self.ready.contains(v))
    }
    pub fn invalidate(&mut self) {
        self.pending = None;
        self.generation = None;
    }
    pub fn submitted(&mut self, wallet: &str, txid: &Value) {
        if !txid.is_string()
            || self
                .sent
                .iter()
                .any(|v| v["txid"] == *txid && v["wallet"] == wallet)
        {
            return;
        }
        self.sent.insert(0, json!({"wallet":wallet,"txid":txid}));
        self.sent.truncate(32);
        self.invalidate();
    }
}
fn enabled(a: &App) -> bool {
    a.prefs.experimental_pro && !a.locked && !a.prefs.hide_sensitive() && a.shell.book.is_some()
}
pub(super) fn poll(a: &mut App, tx: &mut rune::Tx) -> bool {
    if !enabled(a) {
        if !a.prefs.experimental_pro || a.locked {
            a.wallets.inbox = State::default()
        } else {
            let s = &mut a.wallets.inbox;
            s.target = None;
            s.data = Value::Null;
            s.invalidate();
        }
        return false;
    }
    if let Some((id, rev)) = a.wallets.inbox.target.clone()
        && super::detail::focus_proposal(a, &id, &rev)
    {
        a.wallets.inbox.target = None;
        tx.scroll_to_instant("app-main", 0., 0.);
        return true;
    }
    if a.refreshing_book()
        || a.busy.syncing
        || a.busy.processing
        || super::watch::running(a)
        || a.wallets.detail.syncing
    {
        return false;
    }
    let s = &a.wallets.inbox;
    if s.generation == Some(a.book_generation) {
        return false;
    }
    let tracked = s
        .sent
        .iter()
        .map(|e| json!({"wallet":e["wallet"],"txid":e["txid"]}))
        .collect::<Vec<_>>();
    let args = json!({"action":"inbox","offset":s.offset,"sent":tracked});
    let ticket = a.send_ticket(super::pro::SIGNERS, args, "wallets.pro.inbox");
    let s = &mut a.wallets.inbox;
    s.pending = Some(ticket);
    s.generation = Some(a.book_generation);
    true
}
pub(super) fn reply(a: &mut App, r: &Reply) {
    if !enabled(a)
        || !a
            .wallets
            .inbox
            .pending
            .as_ref()
            .is_some_and(|t| t.answers(a))
    {
        return;
    }
    let s = &mut a.wallets.inbox;
    s.pending = None;
    if s.generation != Some(a.book_generation) {
        return;
    }
    s.failed = r.error.is_some() || !r.data["items"].is_array();
    if s.failed {
        s.data = Value::Null;
        return;
    }
    let count = r.data["count"].as_u64().unwrap_or_default() as usize;
    if s.offset != 0 && s.offset >= count {
        s.offset = count.saturating_sub(1) / 6 * 6;
        s.invalidate();
        return;
    }
    s.data = r.data.clone();
    for (entry, status) in s
        .sent
        .iter_mut()
        .zip(r.data["tracked"].as_array().into_iter().flatten())
    {
        if status["confirmed"] == true && entry["state"]["confirmed"] != true {
            a.shell.note(
                &t("chrome:signing.confirmed"),
                None,
                ToastTone::Success,
                a.clock,
            );
        }
        entry["state"] = status.clone();
    }
}
pub(crate) fn count(a: &App) -> usize {
    if !enabled(a) {
        return 0;
    }
    let s = &a.wallets.inbox;
    s.data["count"].as_u64().unwrap_or_default() as usize
        + s.sent
            .iter()
            .filter(|v| v["state"]["confirmed"] != true)
            .count()
        + usize::from(s.failed)
}
fn jump(a: &mut App, v: &Value) {
    if !enabled(a) || super::focused(a) || super::holds_draft(a) {
        return;
    }
    let Some(wallet) = v["wallet"].as_str() else {
        return;
    };
    if super::conn::find(a, wallet).is_none() {
        return;
    }
    a.shell.popup = None;
    if let Some(id) = v["state"]["id"].as_str() {
        crate::txdetail::open(a, id, "details");
        return;
    }
    a.navigate(&format!("/connections/{wallet}"));
    if let Some(rev) = v["revision"].as_str() {
        a.wallets.inbox.target = Some((wallet.into(), rev.into()));
    }
}
pub(crate) fn panel(a: &App, tk: &Tk) -> Option<El> {
    if count(a) == 0 {
        return None;
    }
    let s = &a.wallets.inbox;
    let mut body = col().w_full().gap(tk.r(0.25));
    if s.failed {
        body = body.child(
            button(
                tk,
                "inbox-retry",
                Variant::Ghost,
                Size::Sm,
                Some(&I::REFRESH_CW),
                &t("chrome:signing.retry"),
                true,
            )
            .on_press(|a: &mut App| a.wallets.inbox.invalidate()),
        );
    }
    let total = s.data["count"].as_u64().unwrap_or_default() as usize;
    let mut title = row().w_full().center_y().px(tk.r(0.625)).child(
        text(t("chrome:signing.title"))
            .font(tk.tsm(600.))
            .color(tk.fg)
            .grow(1.),
    );
    if a.prefs.experimental_sharing && !super::detail::pro_busy(a) {
        title = title.child(
            crate::ui::icon_button(
                tk,
                "inbox-queue-sync",
                &I::ARROW_RIGHT_LEFT,
                &t("settings:devices.queueTitle"),
            )
            .on_press(crate::settings::devices::open_queue),
        );
    }
    if total > 6 {
        for (next, icon, key) in [
            (false, &I::CHEVRON_LEFT, "common:actions.back"),
            (true, &I::CHEVRON_RIGHT, "common:actions.next"),
        ] {
            if next {
                title = title.child(
                    text(format!("{} / {}", s.offset / 6 + 1, total.div_ceil(6)))
                        .font(tk.txs(500.))
                        .color(tk.muted_fg),
                )
            }
            let ok = s.pending.is_none()
                && if next {
                    s.offset + 6 < total
                } else {
                    s.offset > 0
                };
            let mut b = crate::ui::icon_button(tk, &format!("inbox-next-{next}"), icon, &t(key));
            if ok {
                b = b.on_press(move |a: &mut App| {
                    let s = &mut a.wallets.inbox;
                    s.offset = if next {
                        s.offset + 6
                    } else {
                        s.offset.saturating_sub(6)
                    };
                    s.invalidate()
                })
            } else {
                b = b.disabled(true).opacity(0.4)
            }
            title = title.child(b);
        }
    }
    body = body.child(title);
    let pending = s.sent.iter().filter(|v| v["state"]["confirmed"] != true);
    for (i, v) in s.data["items"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(pending)
        .enumerate()
    {
        let Some(c) = v["wallet"].as_str().and_then(|id| super::conn::find(a, id)) else {
            continue;
        };
        let conflict = v["conflict"] == true;
        let status = if conflict {
            t("chrome:signing.conflict")
        } else if v["observed"] == true {
            t("chrome:signing.observed")
        } else if a.prefs.experimental_sharing && s.complete(&v["revision"]) {
            t("connections:workspace.checkSignatures")
        } else if v["revision"].is_null() {
            t(if v["state"]["id"].is_string() {
                "chrome:signing.unconfirmed"
            } else {
                "chrome:signing.sent"
            })
        } else {
            let action = t(if v["signed"] == 0 {
                "connections:workspace.signDraft"
            } else {
                "connections:workspace.continueSigning"
            });
            let progress = tr(
                "chrome:signing.progress",
                &[
                    ("n", &v["signed"].to_string()),
                    ("k", &v["required"].to_string()),
                ],
            );
            format!("{action} · {progress}")
        };
        let item = v.clone();
        let label = format!("{} · {status}", c.label);
        body = body.child(
            row()
                .key(format!("inbox-{i}"))
                .w_full()
                .gap(tk.r(0.5))
                .center_y()
                .padding(tk.r(0.625))
                .radius(tk.r(0.5))
                .hover(tk.row_hover)
                .role("button")
                .label(label)
                .focusable(true)
                .focus_highlight(tk.accent)
                .child(crate::ui::ic(
                    if conflict {
                        &I::TRIANGLE_ALERT
                    } else {
                        &I::CLOCK
                    },
                    tk.r(1.),
                    if conflict { tk.warn.text } else { tk.muted_fg },
                ))
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .child(text(c.label).font(tk.tsm(500.)).color(tk.fg).truncate())
                        .child(
                            text(status)
                                .font(tk.txs(400.))
                                .color(tk.muted_fg)
                                .wrap_anywhere(),
                        ),
                )
                .child(crate::ui::ic(&I::CHEVRON_RIGHT, tk.r(1.), tk.muted_fg))
                .on_press(move |a: &mut App| jump(a, &item)),
        );
    }
    Some(body)
}

pub(super) fn scene(a: &mut App) {
    a.wallets.inbox.pending = None;
    a.wallets.inbox.generation = Some(a.book_generation);
    a.wallets.inbox.data = json!({"count":3,"items":[
        {"wallet":a.wallets.detail.wallet,"revision":"demo-1","signed":1,"required":2},
        {"wallet":"reserve","revision":"demo-2","signed":2,"required":3},
        {"wallet":"ops","revision":"demo-3","conflict":true}
    ]});
    a.wallets.inbox.sent = vec![json!({"wallet":"donations","state":{"id":"demo"}})];
}

#[cfg(test)]
#[test]
fn bell_is_book_scoped_hides_private_data_and_bounds_submissions() {
    let mut a = crate::app::tests::quiet_app();
    a.locked = false;
    a.shell.book = Some("book".into());
    a.prefs.experimental_pro = true;
    a.prefs.privacy = crate::app::Privacy::Normal;
    scene(&mut a);
    assert_eq!(count(&a), 4);
    for i in 0..50 {
        a.wallets
            .inbox
            .submitted("ops", &json!(format!("{i:064x}")));
    }
    assert_eq!(count(&a), 35);
    a.prefs.privacy = crate::app::Privacy::HideAll;
    assert_eq!(count(&a), 0);
    assert!(panel(&a, &a.tk()).is_none());
    a.prefs.experimental_pro = false;
    poll(&mut a, &mut rune::Tx::default());
    assert!(a.wallets.inbox.sent.is_empty());
}
