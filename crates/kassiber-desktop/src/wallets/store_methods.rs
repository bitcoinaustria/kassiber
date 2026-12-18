//! A BTCPay store's own dialogs on the Wallets list (its right-click menu): "Payment methods…"
//! shows where each method's payments go and undoes a link, and "Remove store…" undoes every
//! link at once (`ui.connections.btcpay.detach`, docs/reference/daemon.md#btcpay-store-groups).
//!
//! Only links are undone here. A wallet setup imported from BTCPay (a wallet source or a payment
//! ledger) is a wallet with its own history: it is archived or removed on its own page, so a
//! store whose payment plugin changed keeps the old wallet's period and books the new one's.

use rune::{El, col, row, text};

use super::detail::ui::{dialog, dialog_footer, dialog_header};
use super::groups::{self, Group, Member, Method};
use crate::app::{App, Reply, Ticket, ToastTone};
use crate::i18n::{t, tc, tr};
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};
use crate::ui::table::{Tone, chip};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Methods,
    Remove,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Dialog {
    pub kind: Kind,
    /// The store's group key.
    pub store: String,
    /// Requests still out: only their answers reach this dialog.
    pub out: Vec<Ticket>,
    pub error: Option<String>,
}

const TAG: &str = "wallets.list.detach";

fn store(app: &App, key: &str) -> Option<Group> {
    app.wallets
        .list
        .groups()
        .map(groups::parse)
        .unwrap_or_default()
        .into_iter()
        .find(|g| g.key == key)
}

pub fn open(a: &mut App, kind: Kind, store: String) {
    a.wallets.list.row_menu = None;
    a.wallets.list.store_dialog = Some(Dialog {
        kind,
        store,
        out: Vec::new(),
        error: None,
    });
}

pub fn close(a: &mut App) {
    if a.wallets
        .list
        .store_dialog
        .as_ref()
        .is_some_and(|d| !d.out.is_empty())
    {
        return;
    }
    a.wallets.list.store_dialog = None;
}

/// Sends one unlink: from `wallet`, or the store's invoice records when `wallet` is none.
/// `if_present` makes a link that is already gone a success (removing a store, or retrying).
fn detach(a: &mut App, g: &Group, method: &str, wallet: Option<&str>, if_present: bool) -> Ticket {
    let mut args = serde_json::json!({
        "backend": g.backend,
        "store_id": g.store_id,
        "payment_method_id": method,
    });
    if let Some(w) = wallet {
        args["wallet"] = w.into();
    }
    if if_present {
        args["if_present"] = true.into();
    }
    a.send_ticket("ui.connections.btcpay.detach", args, TAG)
}

fn started(a: &mut App, out: Vec<Ticket>) {
    if let Some(d) = a.wallets.list.store_dialog.as_mut() {
        d.out.extend(out);
        d.error = None;
    }
}

fn unlink(a: &mut App, key: &str, method: String, wallet: Option<String>) {
    let Some(g) = store(a, key) else { return };
    let ticket = detach(a, &g, &method, wallet.as_deref(), false);
    started(a, vec![ticket]);
}

/// Every link of the store: each wallet the user linked, then the invoice records of every
/// method (a Lightning link keeps them after its wallet goes, and an on-chain method may have
/// had them before a wallet was linked). Links already gone count as done, so a retry after a
/// partial failure finishes the rest.
fn remove_all(a: &mut App) {
    let Some(key) = a
        .wallets
        .list
        .store_dialog
        .as_ref()
        .map(|d| d.store.clone())
    else {
        return;
    };
    let Some(g) = store(a, &key) else { return };
    let mut out = Vec::new();
    for m in g.wallets.iter().filter(|m| m.role == "mapped") {
        for method in &m.methods {
            out.push(detach(a, &g, &method.id, Some(&m.wallet_id), true));
        }
    }
    for method in g.all_methods() {
        out.push(detach(a, &g, &method.id, None, true));
    }
    started(a, out);
}

/// Whether Remove store has anything to undo: a linked wallet, invoice records, or a Lightning
/// method (whose link left records behind). Wallets imported from BTCPay are not undone here.
fn removable(g: &Group) -> bool {
    g.wallets.iter().any(|m| m.role == "mapped")
        || !g.records_only.is_empty()
        || g.all_methods()
            .iter()
            .any(|m| matches!(m.settlement.as_str(), "lightning" | "lnurl"))
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    if tag != TAG {
        return;
    }
    let Some(i) = app
        .wallets
        .list
        .store_dialog
        .as_ref()
        .and_then(|d| d.out.iter().position(|t| t.answers(app)))
    else {
        return;
    };
    let Some(d) = app.wallets.list.store_dialog.as_mut() else {
        return;
    };
    d.out.remove(i);
    if let Some(e) = &r.error
        && d.error.is_none()
    {
        d.error = Some(if e.is_empty() {
            t("connections:storeMethods.failed")
        } else {
            e.clone()
        });
    }
    if !d.out.is_empty() {
        return;
    }
    if d.error.is_none() && d.kind == Kind::Remove {
        let key = d.store.clone();
        let name = store(app, &key).map(|g| g.name()).unwrap_or_default();
        app.wallets.list.store_dialog = None;
        app.toast(
            ToastTone::Success,
            &tr("connections:storeMethods.removedTitle", &[("store", &name)]),
            None,
            Some("store-removed"),
        );
    }
    app.refresh_reads();
}

fn role_chip(tk: &Tk, m: &Member) -> Option<El> {
    match m.role.as_str() {
        "wallet_source" => Some(chip(
            tk,
            Tone::Neutral,
            None,
            t("connections:groups.role.wallet_source"),
        )),
        "payment_ledger" => Some(chip(
            tk,
            Tone::Warning,
            None,
            t("connections:groups.role.payment_ledger"),
        )),
        _ => None,
    }
}

/// One place a method's payments go: a wallet (with Unlink, or Open for a wallet setup
/// imported), or the invoice records (with Stop).
fn holder(tk: &Tk, key: String, name: String, tag: Option<El>, action: El) -> El {
    row()
        .key(key)
        .w_full()
        .gap(tk.r(0.5))
        .center_y()
        .child(
            text(name)
                .font(tk.tsm(400.0))
                .color(tk.fg)
                .truncate()
                .shrink(),
        )
        .children(tag)
        .child(rune::el().grow(1.0))
        .child(action)
}

fn method_block(app: &App, tk: &Tk, g: &Group, method: &Method, busy: bool) -> El {
    let label = groups::method_label(method);
    let mut block = col()
        .key(format!("store-methods-{}", method.id))
        .w_full()
        .gap(tk.r(0.5))
        .padding(tk.r(0.75))
        .radius(tk.r(0.5))
        .border(1.0, tk.border)
        .border_layout()
        .child(
            row()
                .gap(tk.r(0.5))
                .center_y()
                .children(
                    method
                        .rail()
                        .map(|rail| crate::ui::table::rail_logo(app, tk, rail, &label)),
                )
                .child(text(label.clone()).font(tk.tsm(600.0)).color(tk.fg))
                .children((!label.eq_ignore_ascii_case(&method.id)).then(|| {
                    text(method.id.clone())
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg)
                })),
        );
    let holders: Vec<&Member> = g
        .wallets
        .iter()
        .filter(|m| m.methods.iter().any(|x| x.id == method.id))
        .collect();
    for m in &holders {
        let name = super::conn::find(app, &m.wallet_id)
            .map(|c| c.label)
            .unwrap_or_else(|| m.wallet_id.clone());
        let action = if m.role == "mapped" {
            let (key, id, w) = (g.key.clone(), method.id.clone(), m.wallet_id.clone());
            let b = button(
                tk,
                format!("store-methods-unlink-{}-{}", method.id, m.wallet_id),
                Variant::Outline,
                Size::Xs,
                None,
                &t("connections:storeMethods.unlink"),
                !busy,
            );
            if busy {
                b
            } else {
                b.on_press(move |a: &mut App| unlink(a, &key, id.clone(), Some(w.clone())))
            }
        } else {
            let w = m.wallet_id.clone();
            let b = button(
                tk,
                format!("store-methods-open-{}-{}", method.id, m.wallet_id),
                Variant::Ghost,
                Size::Xs,
                None,
                &t("connections:storeMethods.openWallet"),
                !busy,
            );
            if busy {
                b
            } else {
                b.on_press(move |a: &mut App| {
                    a.wallets.list.store_dialog = None;
                    a.navigate(&format!("/connections/{w}"));
                })
            }
        };
        block = block.child(holder(
            tk,
            format!("store-methods-{}-{}", method.id, m.wallet_id),
            name,
            role_chip(tk, m),
            action,
        ));
    }
    if g.records_only.iter().any(|r| r.id == method.id) {
        let (key, id) = (g.key.clone(), method.id.clone());
        let b = button(
            tk,
            format!("store-methods-stop-{}", method.id),
            Variant::Outline,
            Size::Xs,
            None,
            &t("connections:storeMethods.stopRecords"),
            !busy,
        );
        block = block.child(holder(
            tk,
            format!("store-methods-{}-records", method.id),
            t(
                if g.bark_history() && matches!(method.settlement.as_str(), "lightning" | "lnurl") {
                    "connections:groups.barkHelp"
                } else {
                    "connections:storeMethods.recordsOnly"
                },
            ),
            None,
            if busy {
                b
            } else {
                b.on_press(move |a: &mut App| unlink(a, &key, id.clone(), None))
            },
        ));
    }
    if holders.is_empty() && !g.records_only.iter().any(|r| r.id == method.id) {
        block = block.child(
            text(t("connections:storeMethods.nowhere"))
                .font(tk.txs(400.0))
                .color(tk.muted_fg),
        );
    }
    block
}

/// The open store dialog.
pub fn mount(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    let Some(d) = app.wallets.list.store_dialog.as_ref() else {
        return;
    };
    let Some(g) = store(app, &d.store) else {
        return;
    };
    let busy = !d.out.is_empty();
    let name = g.name();
    let identity = format!("{} · {}", groups::server_label(app, &g.backend), g.store_id);
    let mut items: Vec<El> = Vec::new();
    let title;
    let footer = match d.kind {
        Kind::Methods => {
            title = tr("connections:storeMethods.title", &[("store", &name)]);
            items.push(dialog_header(tk, &title, &identity));
            if let Some(sync) = &g.record_sync {
                let mut facts = Vec::new();
                if let Some(at) = &sync.last_success_at {
                    facts.push(tr(
                        "connections:groups.lastSync",
                        &[("date", &super::add::btcpay::format_medium(at))],
                    ));
                }
                for (key, n) in [
                    ("invoices", sync.invoices_seen),
                    ("payouts", sync.payouts_seen),
                ] {
                    if let Some(n) = n {
                        facts.push(tc(&format!("connections:groups.{key}"), n as usize, &[]));
                    }
                }
                if !facts.is_empty() {
                    items.push(
                        text(facts.join("\u{a0}· "))
                            .font(tk.tsm(500.0))
                            .color(tk.fg)
                            .wrap(),
                    );
                }
                if sync.failed {
                    items.push(chip(
                        tk,
                        Tone::Warning,
                        None,
                        t("connections:groups.failed"),
                    ));
                }
            }
            for m in g.all_methods() {
                items.push(method_block(app, tk, &g, m, busy));
            }
            let key = g.key.clone();
            vec![
                button(
                    tk,
                    "store-methods-link",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("connections:storeLink.menu.addWallet"),
                    !busy,
                )
                .on_press(move |a: &mut App| {
                    a.wallets.list.store_dialog = None;
                    super::store_link::open(a, None, Some(key.clone()));
                }),
                button(
                    tk,
                    "store-methods-done",
                    Variant::Default,
                    Size::Sm,
                    None,
                    &t("connections:storeMethods.done"),
                    !busy,
                )
                .on_press(close),
            ]
        }
        Kind::Remove => {
            title = tr("connections:storeMethods.removeTitle", &[("store", &name)]);
            let linked = g.wallets.iter().filter(|m| m.role == "mapped").count();
            items.push(dialog_header(
                tk,
                &title,
                &format!(
                    "{identity}\n{}",
                    tc("connections:storeMethods.removeDesc", linked, &[])
                ),
            ));
            let imported: Vec<String> = g
                .wallets
                .iter()
                .filter(|m| m.role != "mapped")
                .map(|m| {
                    super::conn::find(app, &m.wallet_id)
                        .map(|c| c.label)
                        .unwrap_or_else(|| m.wallet_id.clone())
                })
                .collect();
            if !imported.is_empty() {
                items.push(
                    text(tr(
                        "connections:storeMethods.removeKeeps",
                        &[("wallets", &imported.join(", "))],
                    ))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg)
                    .wrap()
                    .w_full(),
                );
            }
            // Only wallets imported from BTCPay: nothing here to undo.
            let can = removable(&g);
            if !can {
                items.push(
                    text(t("connections:storeMethods.removeNothing"))
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg)
                        .wrap()
                        .w_full(),
                );
            }
            let mut ok = button(
                tk,
                "store-remove-confirm",
                Variant::Destructive,
                Size::Sm,
                None,
                &t(if busy {
                    "connections:storeMethods.removing"
                } else {
                    "connections:storeMethods.removeConfirm"
                }),
                !busy && can,
            );
            if !busy && can {
                ok = ok.on_press(remove_all);
            }
            vec![
                button(
                    tk,
                    "store-remove-cancel",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("connections:storeLink.cancel"),
                    !busy,
                )
                .on_press(close),
                ok,
            ]
        }
    };
    if let Some(e) = &d.error {
        items.push(crate::ui::error_line(tk, e));
    }
    items.push(dialog_footer(tk, footer));
    dialog(
        app,
        tk,
        layer,
        "store-dialog",
        tk.r(32.0),
        &title,
        col().w_full().gap(tk.r(0.75)).children(items),
        close,
    );
}
