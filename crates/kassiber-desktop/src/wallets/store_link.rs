//! Quick actions on the Wallets list: a right-click menu on a wallet row or a BTCPay store's
//! header, and "Add to store…", which links a wallet the user already tracks to a BTCPay store
//! (`ui.connections.btcpay.attach`, docs/reference/daemon.md#btcpay-store-groups).
//!
//! Linking is the user's statement of where a store's payments settle: on-chain methods to an
//! on-chain wallet (BTCPay provenance on its payments), Lightning methods to a Lightning wallet
//! (the store's invoices link to its payments by hash). The wallet keeps its own sync and balance;
//! the core refuses a Lightning link while a payment ledger books the same store's Lightning.

use rune::{El, col, el, row, text};
use rune_kit::Placement;

use super::bulk::{self, Action};
use super::conn::Conn;
use super::detail::ui::{dialog, dialog_footer, dialog_header};
use super::groups::{self, Group};
use crate::app::{App, Reply, Ticket, ToastTone};
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};
use crate::ui::ic;
use crate::ui::popup::TriggerExt;

/// What a right-click opened its menu on.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A wallet row (its id).
    Wallet(String),
    /// A store's section header (its group key).
    Store(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    pub target: Target,
    pub at: Anchor,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Anchor {
    Pointer(f32, f32),
    Button(String),
}

/// Reserved after the balance on both wallet rows and store headers.
pub const MORE_REM: f32 = 1.75;

/// Both ways of opening a row's actions use the same menu and focus handling.
pub fn more(app: &App, tk: &Tk, key: String, target: Target, name: &str) -> El {
    let open = app
        .wallets
        .list
        .row_menu
        .as_ref()
        .is_some_and(|m| matches!(&m.at,Anchor::Button(k) if k==&key));
    crate::ui::button::icon_button(
        tk,
        key.clone(),
        Variant::Ghost,
        tk.r(MORE_REM),
        &I::ELLIPSIS,
        tk.r(1.0),
        tr("connections:storeLink.menu.label", &[("name", name)]),
    )
    .group_opacity(if open { 1.0 } else { 0.45 }, 1.0)
    .menu_trigger(open, move |a: &mut App| {
        a.wallets.list.row_menu = (!open).then(|| Menu {
            target: target.clone(),
            at: Anchor::Button(key.clone()),
        });
    })
}

/// The "Add to store…" dialog: opened from a wallet (pick its store) or from a store (pick the
/// wallet); the payment methods follow from the wallet.
#[derive(Clone, Debug, Default)]
pub struct Form {
    pub wallet: Option<String>,
    pub store: Option<String>,
    /// Payment method ids the user keeps ticked.
    pub methods: Vec<String>,
    /// Requests still out, one per method: only their answers reach this dialog.
    pub out: Vec<(Ticket, String)>,
    pub error: Option<String>,
    /// Whether it opened on a store (the wallet is the choice) or a wallet.
    pub from_store: bool,
}

/// The payment methods a wallet can take from a store, by what it tracks: a Lightning wallet the
/// store's Lightning and LNURL, an on-chain wallet the matching chain. Wallets setup created from
/// BTCPay, exchanges and backends take none.
pub fn methods_for(c: &Conn) -> Vec<&'static str> {
    if c.deprecated || c.is_backend() || c.sync_source.as_deref() == Some("btcpay") {
        return vec![];
    }
    // The wallet's own chain, never its name (a Bitcoin wallet named "Liquid savings" is
    // still Bitcoin).
    let liquid = c.chain.as_deref() == Some("liquid")
        || c.network
            .as_deref()
            .is_some_and(|n| n.starts_with("liquid"))
        || c.asset
            .as_deref()
            .is_some_and(|a| a.eq_ignore_ascii_case("lbtc"));
    match c.kind.as_str() {
        "lnd" | "core-ln" | "coreln" | "nwc" | "phoenix" => vec!["BTC-LN", "BTC-LNURL"],
        kind if onchain_settlement(kind) => {
            if liquid {
                vec!["LBTC-CHAIN"]
            } else {
                vec!["BTC-CHAIN"]
            }
        }
        _ => vec![],
    }
}

/// The same on-chain source types are eligible in setup and Manage.
pub(crate) fn onchain_settlement(kind: &str) -> bool {
    matches!(
        kind,
        "descriptor" | "xpub" | "address" | "wasabi" | "samourai" | "ledgerlive"
    )
}

fn settlement(method: &str) -> &'static str {
    match method {
        "BTC-LN" => "lightning",
        "BTC-LNURL" => "lnurl",
        "LBTC-CHAIN" => "liquid_onchain",
        _ => "btc_onchain",
    }
}

fn stores(app: &App) -> Vec<Group> {
    app.wallets
        .list
        .groups
        .as_ref()
        .map(groups::parse)
        .unwrap_or_default()
}

/// The methods `c` can still take from `g` (those it does not already carry there).
fn open_methods(c: &Conn, g: &Group) -> Vec<&'static str> {
    let carried: Vec<&str> = g
        .wallets
        .iter()
        .filter(|m| m.wallet_id == c.id)
        .flat_map(|m| m.methods.iter().map(|x| x.id.as_str()))
        .collect();
    methods_for(c)
        .into_iter()
        .filter(|m| !carried.contains(m))
        .collect()
}

fn close_menu(a: &mut App) {
    a.wallets.list.row_menu = None;
}

pub fn close_form(a: &mut App) {
    if a.wallets
        .list
        .attach
        .as_ref()
        .is_some_and(|f| !f.out.is_empty())
    {
        return;
    }
    a.wallets.list.attach = None;
}

/// Opens the dialog for a wallet (`store` none) or a store (`wallet` none).
pub fn open(a: &mut App, wallet: Option<String>, store: Option<String>) {
    a.wallets.list.row_menu = None;
    let from_store = wallet.is_none();
    let mut f = Form {
        wallet,
        store,
        from_store,
        ..Form::default()
    };
    preselect(a, &mut f);
    a.wallets.list.attach = Some(f);
}

/// Picks the only choice there is, and ticks every method the pair can take.
fn preselect(a: &App, f: &mut Form) {
    let all = super::conn::all(a);
    let groups = stores(a);
    if f.store.is_none() && groups.len() == 1 {
        f.store = Some(groups[0].key.clone());
    }
    if f.wallet.is_none() {
        let g = f
            .store
            .as_ref()
            .and_then(|k| groups.iter().find(|g| &g.key == k));
        let fits: Vec<&Conn> = all
            .iter()
            .filter(|c| g.is_some_and(|g| !open_methods(c, g).is_empty()))
            .collect();
        if fits.len() == 1 {
            f.wallet = Some(fits[0].id.clone());
        }
    }
    f.methods = match (
        f.wallet
            .as_ref()
            .and_then(|w| all.iter().find(|c| &c.id == w)),
        f.store
            .as_ref()
            .and_then(|k| groups.iter().find(|g| &g.key == k)),
    ) {
        (Some(c), Some(g)) => open_methods(c, g).into_iter().map(str::to_owned).collect(),
        _ => vec![],
    };
}

fn choose_store(a: &mut App, key: String) {
    // The choice is frozen while its requests are out.
    if a.wallets
        .list
        .attach
        .as_ref()
        .is_some_and(|f| !f.out.is_empty())
    {
        return;
    }
    if let Some(mut f) = a.wallets.list.attach.take() {
        f.store = Some(key);
        f.error = None;
        preselect(a, &mut f);
        a.wallets.list.attach = Some(f);
    }
}

fn choose_wallet(a: &mut App, id: String) {
    // The choice is frozen while its requests are out.
    if a.wallets
        .list
        .attach
        .as_ref()
        .is_some_and(|f| !f.out.is_empty())
    {
        return;
    }
    if let Some(mut f) = a.wallets.list.attach.take() {
        f.wallet = Some(id);
        f.error = None;
        preselect(a, &mut f);
        a.wallets.list.attach = Some(f);
    }
}

fn toggle_method(a: &mut App, m: &'static str) {
    if let Some(f) = a.wallets.list.attach.as_mut().filter(|f| f.out.is_empty()) {
        if let Some(i) = f.methods.iter().position(|x| x == m) {
            f.methods.remove(i);
        } else {
            f.methods.push(m.to_owned());
        }
        f.error = None;
    }
}

fn confirm(a: &mut App) {
    let Some(f) = a.wallets.list.attach.clone() else {
        return;
    };
    let groups = stores(a);
    let (Some(wallet), Some(g)) = (
        f.wallet.clone(),
        f.store
            .as_ref()
            .and_then(|k| groups.iter().find(|g| &g.key == k)),
    ) else {
        return;
    };
    // The local snapshot may have refreshed while the dialog was open.
    if super::conn::find(a, &wallet).is_none_or(|c| {
        let open = open_methods(&c, g);
        f.methods.is_empty() || f.methods.iter().any(|m| !open.contains(&m.as_str()))
    }) {
        if let Some(form) = &mut a.wallets.list.attach {
            form.error = Some(t("connections:manage.changed"));
        }
        return;
    }
    let mut out = Vec::new();
    for m in &f.methods {
        let args = serde_json::json!({
            "wallet": wallet,
            "backend": g.backend,
            "store_id": g.store_id,
            "payment_method_id": m,
        });
        let ticket = a.send_ticket("ui.connections.btcpay.attach", args, "wallets.list.attach");
        out.push((ticket, m.clone()));
    }
    if let Some(f) = a.wallets.list.attach.as_mut() {
        f.out = out;
        f.error = None;
    }
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    if tag != "wallets.list.attach" {
        return;
    }
    // Only an answer to this dialog's own requests (one closed and reopened meanwhile holds
    // none of them).
    let Some(i) = app
        .wallets
        .list
        .attach
        .as_ref()
        .and_then(|f| f.out.iter().position(|(t, _)| t.answers(app)))
    else {
        return;
    };
    let Some(f) = app.wallets.list.attach.as_mut() else {
        return;
    };
    let (_, method) = f.out.remove(i);
    if r.error.is_none() {
        // Linked: a retry after another method failed sends only what is still open.
        f.methods.retain(|m| *m != method);
    }
    if let Some(e) = &r.error {
        // The first refusal stays; the core names the conflict (a ledger already books it).
        if f.error.is_none() {
            f.error = Some(if e.is_empty() {
                t("connections:storeLink.failed")
            } else {
                e.clone()
            });
        }
    }
    if !f.out.is_empty() {
        return;
    }
    let failed = f.error.is_some();
    let (wallet, store) = (f.wallet.clone(), f.store.clone());
    if !failed {
        let wallet = wallet
            .and_then(|w| super::conn::find(app, &w))
            .map(|c| c.label)
            .unwrap_or_default();
        let store = store
            .and_then(|k| stores(app).into_iter().find(|g| g.key == k))
            .map(|g| g.name())
            .unwrap_or_default();
        app.wallets.list.attach = None;
        app.toast(
            ToastTone::Success,
            &tr("connections:storeLink.doneTitle", &[("store", &store)]),
            Some(tr(
                "connections:storeLink.doneBody",
                &[("wallet", &wallet), ("store", &store)],
            )),
            Some("store-link"),
        );
    }
    // A partial success changed the book too.
    app.refresh_reads();
}

fn menu_row(tk: &Tk, key: &str, glyph: &'static rune::Icon, label: &str, destructive: bool) -> El {
    let ink = if destructive { tk.destructive } else { tk.fg };
    row()
        .key(key.to_owned())
        .w_full()
        .h(tk.r(0.375) * 2.0 + tk.r(1.25))
        .px(tk.r(0.5))
        .gap(tk.r(0.5))
        .center_y()
        .radius(tk.r(0.25))
        .hover(if destructive {
            tk.destructive.alpha(0.1)
        } else {
            tk.accent
        })
        .focus_highlight(if destructive {
            tk.destructive.alpha(0.1)
        } else {
            tk.accent
        })
        .role("menuitem")
        .label(label.to_owned())
        .child(ic(
            glyph,
            tk.r(1.0),
            if destructive {
                tk.destructive
            } else {
                tk.muted_fg
            },
        ))
        .child(text(label.to_owned()).font(tk.tsm(400.0)).color(ink))
}

/// The open right-click menu, at the pointer.
pub fn mount_menu(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    let Some(menu) = app.wallets.list.row_menu.clone() else {
        return;
    };
    let width = tk.r(17.5);
    let inner = width - 2.0 * (tk.r(0.25) + 1.0);
    let anchor = match &menu.at {
        Anchor::Pointer(..) => "wallets-ctx-at",
        Anchor::Button(key) => key.as_str(),
    };
    let mut p = crate::ui::popup::Popup::menu(anchor, close_menu).list_key("wallets-ctx-list");
    let name = match &menu.target {
        Target::Wallet(id) => {
            let Some(c) = super::conn::find(app, id) else {
                return;
            };
            let open_l = t("connections:storeLink.menu.open");
            let target = id.clone();
            p.item(
                menu_row(tk, "wallets-ctx-open", &I::ARROW_RIGHT, &open_l, false).on_press(
                    move |a: &mut App| {
                        close_menu(a);
                        a.navigate(&format!("/connections/{target}"));
                    },
                ),
                "wallets-ctx-open",
                open_l,
                true,
                false,
            );
            if !c.is_backend() {
                let label = t("connections:manage.transactions");
                let path = format!(
                    "/transactions?wallet={}",
                    super::detail::notices_enc(&c.label)
                );
                p.item(
                    menu_row(
                        tk,
                        "wallets-ctx-transactions",
                        &I::ARROW_LEFT_RIGHT,
                        &label,
                        false,
                    )
                    .on_press(move |a: &mut App| {
                        close_menu(a);
                        a.navigate(&path);
                    }),
                    "wallets-ctx-transactions",
                    label,
                    true,
                    false,
                );
                if bulk::can_sync(&c) {
                    let label = t("connections:manage.sync");
                    let enabled = !super::detail::sync_running(app);
                    let target = id.clone();
                    let mut item = menu_row(tk, "wallets-ctx-sync", &I::REFRESH_CW, &label, false);
                    if enabled {
                        item =
                            item.on_press(move |a: &mut App| bulk::open(a, Action::Sync, &target));
                    } else {
                        item = item.disabled(true).opacity(0.5);
                    }
                    p.item(item, "wallets-ctx-sync", label, enabled, false);
                }
                if stores(app).iter().any(|g| !open_methods(&c, g).is_empty()) {
                    let label = t("connections:storeLink.menu.addToStore");
                    let target = id.clone();
                    p.item(
                        menu_row(tk, "wallets-ctx-add-to-store", &I::PLUS, &label, false)
                            .on_press(move |a: &mut App| open(a, Some(target.clone()), None)),
                        "wallets-ctx-add-to-store",
                        label,
                        true,
                        false,
                    );
                }
                let label = t("connections:storeLink.menu.rename");
                let target = id.clone();
                p.item(
                    menu_row(tk, "wallets-ctx-rename", &I::PENCIL, &label, false)
                        .on_press(move |a: &mut App| bulk::open(a, Action::Rename, &target)),
                    "wallets-ctx-rename",
                    label,
                    true,
                    false,
                );
                let label = t("common:actions.edit");
                let target = id.clone();
                p.item(
                    menu_row(tk, "wallets-ctx-edit", &I::SQUARE_PEN, &label, false).on_press(
                        move |a: &mut App| {
                            close_menu(a);
                            super::detail::open_edit(a, &target);
                        },
                    ),
                    "wallets-ctx-edit",
                    label,
                    true,
                    false,
                );
                let (action, label, icon) = if c.deprecated {
                    (
                        Action::Restore,
                        t("connections:storeLink.menu.restore"),
                        &I::UNDO_2,
                    )
                } else {
                    (
                        Action::Archive,
                        t("connections:storeLink.menu.archive"),
                        &I::FILE_ARCHIVE,
                    )
                };
                let target = id.clone();
                p.item(
                    menu_row(tk, "wallets-ctx-archive", icon, &label, false)
                        .on_press(move |a: &mut App| bulk::open(a, action, &target)),
                    "wallets-ctx-archive",
                    label,
                    true,
                    false,
                );
                p.add(el().h(1.0).my(tk.r(0.25)).w(inner).fill(tk.border));
                let label = t("connections:storeLink.menu.remove");
                let target = id.clone();
                p.item(
                    menu_row(tk, "wallets-ctx-remove", &I::TRASH_2, &label, true).on_press(
                        move |a: &mut App| {
                            close_menu(a);
                            super::detail::open_remove(a, &target);
                        },
                    ),
                    "wallets-ctx-remove",
                    label,
                    true,
                    false,
                );
            }
            c.label
        }
        Target::Store(key) => {
            let Some(g) = stores(app).into_iter().find(|g| &g.key == key) else {
                return;
            };
            let l = t("connections:storeLink.menu.methods");
            let target = key.clone();
            p.item(
                menu_row(tk, "wallets-ctx-methods", &I::LIST_CHECKS, &l, false).on_press(
                    move |a: &mut App| {
                        super::store_methods::open(
                            a,
                            super::store_methods::Kind::Methods,
                            target.clone(),
                        )
                    },
                ),
                "wallets-ctx-methods",
                l,
                true,
                false,
            );
            let l = t("connections:storeLink.menu.addWallet");
            let target = key.clone();
            p.item(
                menu_row(tk, "wallets-ctx-add-wallet", &I::PLUS, &l, false)
                    .on_press(move |a: &mut App| open(a, None, Some(target.clone()))),
                "wallets-ctx-add-wallet",
                l,
                true,
                false,
            );
            for (action, id, label_key, icon) in [
                (
                    Action::Archive,
                    "wallets-ctx-store-archive",
                    "connections:manage.storeArchive",
                    &I::FILE_ARCHIVE,
                ),
                (
                    Action::Restore,
                    "wallets-ctx-store-restore",
                    "connections:manage.storeRestore",
                    &I::UNDO_2,
                ),
            ] {
                let count = bulk::store_targets(app, &g, action).len();
                if count == 0 {
                    continue;
                }
                let label = tc(label_key, count, &[]);
                let target = key.clone();
                p.item(
                    menu_row(tk, id, icon, &label, false).on_press(move |a: &mut App| {
                        bulk::open_store(a, action, &target);
                    }),
                    id,
                    label,
                    true,
                    false,
                );
            }
            p.add(
                el().h(1.0)
                    .mx(-tk.r(0.25))
                    .my(tk.r(0.25))
                    .w(inner + tk.r(0.5))
                    .fill(tk.border),
            );
            let l = t("connections:storeLink.menu.removeStore");
            let target = key.clone();
            p.item(
                menu_row(tk, "wallets-ctx-remove-store", &I::TRASH_2, &l, true).on_press(
                    move |a: &mut App| {
                        super::store_methods::open(
                            a,
                            super::store_methods::Kind::Remove,
                            target.clone(),
                        )
                    },
                ),
                "wallets-ctx-remove-store",
                l,
                true,
                false,
            );
            g.name()
        }
    };
    if let Anchor::Pointer(x, y) = menu.at {
        layer.push(
            el().key("wallets-ctx-at")
                .absolute(x, y)
                .size(1.0, 1.0)
                .label(tr("connections:storeLink.menu.label", &[("name", &name)])),
        );
    }
    let list = col()
        .w(inner)
        .label(tr("connections:storeLink.menu.label", &[("name", &name)]));
    p.mount(
        tk,
        layer,
        list,
        |l| {
            crate::shell::glass(tk, col().min_h(0.0).padding(tk.r(0.25) + 1.0).child(l))
                .w(width)
                .key("wallets-ctx")
        },
        if matches!(menu.at, Anchor::Button(_)) {
            Placement::BottomEnd
        } else {
            Placement::BottomStart
        },
        4.0,
    );
}

/// A selectable row in the dialog: a radio mark, the logo, the name and a detail line.
fn choice(tk: &Tk, key: String, label: String, detail: String, chosen: bool, logo: El) -> El {
    let mark = if chosen {
        row()
            .size(tk.r(1.0), tk.r(1.0))
            .center()
            .radius(tk.r(0.5))
            .fill(tk.primary)
            .child(ic(&I::CHECK, tk.r(0.75), tk.primary_fg))
    } else {
        row()
            .size(tk.r(1.0), tk.r(1.0))
            .radius(tk.r(0.5))
            .border(1.0, tk.border)
            .border_layout()
    };
    row()
        .key(key)
        .w_full()
        .px(tk.r(0.75))
        .py(tk.r(0.5))
        .gap(tk.r(0.75))
        .center_y()
        .radius(tk.r(0.5))
        .border(1.0, if chosen { tk.ring } else { tk.border })
        .border_layout()
        .fill(if chosen {
            tk.accent
        } else {
            tk.background.alpha(0.0)
        })
        .hover(tk.accent)
        .role("radio")
        .checked(chosen)
        .label(label.clone())
        .focusable(true)
        .child(mark)
        .child(logo)
        .child(
            col()
                .min_w(0.0)
                .shrink()
                .child(text(label).font(tk.tsm(500.0)).color(tk.fg).truncate())
                .child(
                    text(detail)
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg)
                        .truncate(),
                ),
        )
}

fn section(tk: &Tk, label: String) -> El {
    text(label)
        .font(tk.txs(500.0))
        .color(tk.muted_fg)
        .role("heading")
}

/// The open "Add to store…" dialog.
pub fn mount_dialog(app: &App, cx: &rune::Cx<App>, tk: &Tk, layer: &mut Vec<El>) {
    let Some(f) = app.wallets.list.attach.as_ref() else {
        return;
    };
    let all = super::conn::all(app);
    let groups = stores(app);
    let wallet = f
        .wallet
        .as_ref()
        .and_then(|w| all.iter().find(|c| &c.id == w));
    let store = f
        .store
        .as_ref()
        .and_then(|k| groups.iter().find(|g| &g.key == k));
    let busy = !f.out.is_empty();
    let title = match (f.from_store, wallet, store) {
        (true, _, Some(g)) => tr("connections:storeLink.titleStore", &[("store", &g.name())]),
        (_, Some(c), _) => tr("connections:storeLink.titleWallet", &[("wallet", &c.label)]),
        _ => t("connections:storeLink.title"),
    };
    let mut items: Vec<El> = vec![dialog_header(tk, &title, &t("connections:storeLink.desc"))];
    if f.from_store {
        // The wallets that can take something from this store.
        let fits: Vec<&Conn> = all
            .iter()
            .filter(|c| store.is_some_and(|g| !open_methods(c, g).is_empty()))
            .collect();
        items.push(section(tk, t("connections:storeLink.wallet")));
        if fits.is_empty() {
            items.push(
                text(t("connections:storeLink.noWallets"))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg)
                    .wrap()
                    .w_full(),
            );
        }
        let mut list = col().w_full().gap(tk.r(0.5)).role("radiogroup");
        for c in fits {
            let id = c.id.clone();
            let chosen = f.wallet.as_deref() == Some(c.id.as_str());
            list = list.child(
                choice(
                    tk,
                    format!("store-link-wallet-{}", c.id),
                    c.label.clone(),
                    super::conn::category_display(c.category_label()),
                    chosen,
                    super::common::asset_badge(app, cx, tk, c, None, false),
                )
                .on_press(move |a: &mut App| choose_wallet(a, id.clone())),
            );
        }
        items.push(list);
    } else {
        items.push(section(tk, t("connections:storeLink.store")));
        if groups.is_empty() {
            items.push(
                text(t("connections:storeLink.noStores"))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg)
                    .wrap()
                    .w_full(),
            );
        }
        let btcpay = Conn {
            kind: "btcpay".into(),
            ..Default::default()
        };
        let mut list = col().w_full().gap(tk.r(0.5)).role("radiogroup");
        for g in &groups {
            let key = g.key.clone();
            let chosen = f.store.as_deref() == Some(g.key.as_str());
            list = list.child(
                choice(
                    tk,
                    format!("store-link-store-{}", g.key),
                    g.name(),
                    format!("{} · {}", t("connections:groups.kind"), g.backend),
                    chosen,
                    super::common::asset_badge(app, cx, tk, &btcpay, None, false),
                )
                .on_press(move |a: &mut App| choose_store(a, key.clone())),
            );
        }
        items.push(list);
    }
    // The methods this wallet can take from this store.
    if let (Some(c), Some(g)) = (wallet, store) {
        let open = open_methods(c, g);
        items.push(section(tk, t("connections:storeLink.methods")));
        if open.is_empty() {
            items.push(
                text(t("connections:storeLink.alreadyLinked"))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg)
                    .wrap()
                    .w_full(),
            );
        }
        let mut chips = row().gap(tk.r(0.5)).wrap();
        for m in open {
            let on = f.methods.iter().any(|x| x == m);
            let label = t(&format!("connections:groups.method.{}", settlement(m)));
            chips = chips.child(
                row()
                    .key(format!("store-link-method-{m}"))
                    .px(tk.r(0.625))
                    .py(tk.r(0.25))
                    .gap(tk.r(0.375))
                    .center_y()
                    .radius(tk.r(9.0))
                    .border(1.0, if on { tk.ring } else { tk.border })
                    .border_layout()
                    .fill(if on {
                        tk.accent
                    } else {
                        tk.background.alpha(0.0)
                    })
                    .hover(tk.accent)
                    .role("checkbox")
                    .checked(on)
                    .label(label.clone())
                    .focusable(true)
                    .children(on.then(|| ic(&I::CHECK, tk.r(0.875), tk.fg)))
                    .child(text(label).font(tk.tsm(500.0)).color(tk.fg))
                    .on_press(move |a: &mut App| toggle_method(a, m)),
            );
        }
        items.push(chips);
    }
    if let Some(e) = &f.error {
        items.push(crate::ui::error_line(tk, e));
    }
    let ready = wallet.is_some() && store.is_some() && !f.methods.is_empty() && !busy;
    let mut ok = button(
        tk,
        "store-link-confirm",
        Variant::Default,
        Size::Sm,
        None,
        &t(if busy {
            "connections:storeLink.pending"
        } else {
            "connections:storeLink.confirm"
        }),
        ready,
    );
    if ready {
        ok = ok.on_press(confirm);
    }
    items.push(dialog_footer(
        tk,
        vec![
            button(
                tk,
                "store-link-cancel",
                Variant::Outline,
                Size::Sm,
                None,
                &t("connections:storeLink.cancel"),
                !busy,
            )
            .on_press(close_form),
            ok,
        ],
    ));
    dialog(
        app,
        tk,
        layer,
        "store-link",
        tk.r(30.0),
        &title,
        col().w_full().gap(tk.r(1.0)).children(items),
        close_form,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn(kind: &str, sync_source: Option<&str>, chain: Option<&str>) -> Conn {
        Conn {
            id: "w".into(),
            kind: kind.into(),
            sync_source: sync_source.map(Into::into),
            chain: chain.map(Into::into),
            ..Conn::default()
        }
    }

    #[test]
    fn a_wallet_takes_the_methods_of_what_it_tracks() {
        let mut archived = conn("descriptor", None, Some("bitcoin"));
        archived.deprecated = true;
        assert!(methods_for(&archived).is_empty());
        assert_eq!(
            methods_for(&conn("lnd", None, None)),
            ["BTC-LN", "BTC-LNURL"]
        );
        assert_eq!(
            methods_for(&conn("core-ln", None, None)),
            ["BTC-LN", "BTC-LNURL"]
        );
        assert_eq!(
            methods_for(&conn("descriptor", None, Some("bitcoin"))),
            ["BTC-CHAIN"]
        );
        assert_eq!(
            methods_for(&conn("descriptor", None, Some("liquid"))),
            ["LBTC-CHAIN"]
        );
        assert_eq!(
            methods_for(&conn("wasabi", None, Some("bitcoin"))),
            ["BTC-CHAIN"]
        );
        // A BTCPay source, an exchange and a generic file have no settlement method.
        assert!(methods_for(&conn("custom", Some("btcpay"), None)).is_empty());
        assert!(methods_for(&conn("kraken", None, None)).is_empty());
        assert!(methods_for(&conn("custom", None, None)).is_empty());
    }

    #[test]
    fn methods_a_wallet_already_carries_in_a_store_are_not_offered_again() {
        let g = Group {
            key: "k".into(),
            backend: "b".into(),
            store_id: "s".into(),
            label: None,
            wallets: vec![groups::Member {
                wallet_id: "w".into(),
                role: "mapped".into(),
                methods: vec![groups::Method {
                    id: "BTC-LN".into(),
                    settlement: "lightning".into(),
                }],
                store_count: 1,
            }],
            records_only: vec![],
            record_sync: None,
        };
        assert_eq!(open_methods(&conn("lnd", None, None), &g), ["BTC-LNURL"]);
    }
}
