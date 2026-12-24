//! BTCPay store groups on the Wallets list (`ui.sources.groups`,
//! docs/reference/daemon.md#btcpay-store-groups): each store is a section over the wallets it
//! pays into, each member names the payment methods that reach it, and methods no wallet books
//! show as invoice records only. A group is display structure: balances and sync stay per wallet,
//! and a wallet two stores share is one wallet shown under both.

use crate::ui::button::{Size, Variant, button};
use rune::{El, col, row, text};
use serde_json::Value;

use crate::app::App;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::logos::{self, RailLogo};
use crate::theme::Tk;
use crate::ui::ic;
use crate::ui::reveal::Reveal;
use crate::ui::table::{Tone, chip, tone};

#[derive(Clone, Debug, PartialEq)]
pub struct Method {
    pub id: String,
    /// `btc_onchain` | `liquid_onchain` | `lightning` | `lnurl` | `bark` | `plugin` | `non_bitcoin`.
    pub settlement: String,
}

impl Method {
    pub fn rail(&self) -> Option<RailLogo> {
        super::common::btcpay_rail(&self.id, &self.settlement)
    }
}

/// One icon can represent Lightning and LNURL together. Mixed or unknown
/// methods retain the generic store or records icon.
pub(super) fn shared_rail(methods: &[Method]) -> Option<RailLogo> {
    let rail = methods.first()?.rail()?;
    methods
        .iter()
        .all(|m| m.rail() == Some(rail))
        .then_some(rail)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub wallet_id: String,
    /// `mapped` | `wallet_source` | `payment_ledger`.
    pub role: String,
    pub methods: Vec<Method>,
    pub store_count: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub key: String,
    pub backend: String,
    pub store_id: String,
    pub label: Option<String>,
    pub wallets: Vec<Member>,
    pub records_only: Vec<Method>,
    pub record_sync: Option<RecordSync>,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub struct RecordSync {
    pub last_success_at: Option<String>,
    pub failed: bool,
    pub invoices_seen: Option<u64>,
    pub payouts_seen: Option<u64>,
}

fn s(v: &Value, k: &str) -> String {
    v.get(k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn methods(v: Option<&Value>) -> Vec<Method> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|m| Method {
            id: s(m, "id"),
            settlement: s(m, "settlement"),
        })
        .collect()
}

/// The groups of a `ui.sources.groups` reply, in its order.
pub fn parse(v: &Value) -> Vec<Group> {
    v.get("groups")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|g| Group {
            key: s(g, "key"),
            backend: s(g, "backend"),
            store_id: s(g, "store_id"),
            label: g
                .get("label")
                .and_then(Value::as_str)
                .filter(|l| !l.trim().is_empty())
                .map(str::to_owned),
            wallets: g
                .get("wallets")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|m| Member {
                    wallet_id: s(m, "wallet_id"),
                    role: s(m, "role"),
                    methods: methods(m.get("payment_methods")),
                    // A missing count cannot establish exclusive membership for archiving.
                    store_count: m.get("store_count").and_then(Value::as_u64).unwrap_or(0) as usize,
                })
                .collect(),
            records_only: methods(g.get("records_only")),
            record_sync: g
                .get("record_sync")
                .and_then(|v| serde_json::from_value(v.clone()).ok()),
        })
        .collect()
}

/// Use only the host and port from the local, redacted settings read. Backend
/// names remain the identity even when several saved keys use the same domain.
pub fn server_host(app: &App, backend: &str) -> Option<String> {
    let b = app.read("ui.backends.settings.list")?["backends"]
        .as_array()?
        .iter()
        .find(|b| b["kind"] == "btcpay" && b["name"] == backend)?;
    crate::settings::model::Url::parse(b["url"].as_str()?)
        .map(|u| u.host_port())
        .filter(|h| !h.is_empty())
}

pub fn server_label(app: &App, backend: &str) -> String {
    server_host(app, backend)
        .filter(|host| host != backend)
        .map_or_else(|| backend.into(), |host| format!("{host} · {backend}"))
}

/// Number of saved backends represented by the groups.
pub fn backend_count(v: &Value) -> usize {
    v.pointer("/summary/backends")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize
}

impl Group {
    /// Search each membership separately. Keep full IDs and server hosts out
    /// of the sidebar's visible and accessible store names.
    pub(super) fn search_fields(&self, app: &App) -> [String; 3] {
        [
            self.name().to_lowercase(),
            self.store_id.to_lowercase(),
            server_label(app, &self.backend).to_lowercase(),
        ]
    }

    /// The store's name, or its shortened id when setup never recorded one.
    pub fn name(&self) -> String {
        match &self.label {
            Some(l) => l.clone(),
            None => {
                let short: String = self.store_id.chars().take(8).collect();
                let more = if self.store_id.chars().count() > 8 {
                    "…"
                } else {
                    ""
                };
                tr(
                    "connections:groups.unnamed",
                    &[("id", &format!("{short}{more}"))],
                )
            }
        }
    }

    pub(super) fn bark_history(&self) -> bool {
        self.wallets
            .iter()
            .any(|w| w.role == "wallet_source" && w.methods.iter().any(|m| m.settlement == "bark"))
    }

    /// Every payment method of the store, each once, in the core's rail order.
    pub fn all_methods(&self) -> Vec<&Method> {
        let mut out: Vec<&Method> = Vec::new();
        for m in self
            .wallets
            .iter()
            .flat_map(|w| &w.methods)
            .chain(&self.records_only)
        {
            if !out.iter().any(|x| x.id == m.id) {
                out.push(m);
            }
        }
        out.sort_by_key(|m| rank(&m.settlement));
        out
    }
}

fn rank(settlement: &str) -> u8 {
    match settlement {
        "btc_onchain" => 0,
        "liquid_onchain" => 1,
        "lightning" => 2,
        "lnurl" => 3,
        "bark" => 4,
        "plugin" => 5,
        _ => 6,
    }
}

/// A payment method's short name: its rail, or the plugin's own id.
pub fn method_label(m: &Method) -> String {
    if let Some(label) = m.rail().and_then(super::common::plugin_label) {
        return label;
    }
    match m.settlement.as_str() {
        "btc_onchain" | "liquid_onchain" | "lightning" | "lnurl" => {
            t(&format!("connections:groups.method.{}", m.settlement))
        }
        _ => m.id.clone(),
    }
}

/// A payment method as an outlined pill.
fn pill(app: &App, scale: f32, tk: &Tk, method: &Method) -> El {
    row()
        .min_w(0.)
        .shrink()
        .px(tk.r(0.375))
        .py(tk.r(0.0625))
        .radius(tk.r(0.375))
        .border(1.0, tk.border)
        .border_layout()
        .center_y()
        .gap(tk.r(0.25))
        .children(method.rail().map(|rail| {
            let size = tk.r(1.0);
            logos::fitted_at(app, scale, rail.logo(tk.dark), size, size).a11y_hidden()
        }))
        .child(crate::ui::table::cell_text(
            method_label(method),
            tk.txs(500.0),
            tk.muted_fg,
        ))
}

/// The store's section header: chevron, BTCPay mark, name, server and wallet count, every payment
/// method, and on the right the summed balance of its wallets (`balance`, already formatted).
#[allow(clippy::too_many_arguments)]
pub fn header_at(
    app: &App,
    scale: f32,
    tk: &Tk,
    g: &Group,
    collapsed: bool,
    compact: bool,
    table_w: f32,
    bal_w: f32,
    balance: El,
) -> El {
    let name = g.name();
    let mut meta = vec![server_label(app, &g.backend)];
    if meta[0].is_empty() {
        meta[0] = t("connections:groups.kind");
    }
    meta.push(tc("connections:table.wallets", g.wallets.len(), &[]));
    // Keep the BTCPay brand on the store and the settlement logos on its wallet rows.
    let store = super::conn::Conn {
        kind: "btcpay".into(),
        ..Default::default()
    };
    let logo = super::common::asset_badge_at(app, scale, tk, &store, None, false, None);
    let mut chips = row()
        .min_w(0.)
        .shrink()
        .gap(tk.r(0.375))
        .center_y()
        .flex_wrap();
    let failed = g.record_sync.as_ref().is_some_and(|s| s.failed);
    if failed {
        chips = chips.child(chip(
            tk,
            Tone::Warning,
            Some(&I::TRIANGLE_ALERT),
            t("connections:groups.failed"),
        ));
    }
    if collapsed {
        for m in g.all_methods() {
            chips = chips.child(pill(app, scale, tk, m));
        }
    }
    let key = g.key.clone();
    let methods_key = key.clone();
    // A compact wallet's name column can be just 7.5 rem. Let the disclosure and
    // chips use the full table width, with the independent controls below them.
    let heading = if compact {
        col().w_full()
    } else {
        row().w(0.).grow(1.).center_y().flex_wrap()
    };
    let heading = heading
        .key(format!("wallets-group-{}", g.key))
        .min_w(0.)
        .padding(tk.r(0.5))
        .gaps(tk.r(0.75), tk.r(0.375))
        .hover(tk.muted.alpha(0.5))
        .role("button")
        .label(tr(
            if collapsed {
                "connections:groups.expand"
            } else {
                "connections:groups.collapse"
            },
            &[("store", &name)],
        ))
        .focusable(true)
        .on_press(move |a: &mut App| {
            let c = &mut a.wallets.list.collapsed;
            if !c.remove(&key) {
                c.insert(key.clone());
            }
        })
        .on_secondary_press({
            let key = g.key.clone();
            move |a: &mut App, p: rune::PointerPress, _: &mut rune::Tx| {
                a.wallets.list.row_menu = Some(super::store_link::Menu {
                    target: super::store_link::Target::Store(key.clone()),
                    at: super::store_link::Anchor::Pointer(p.x, p.y),
                });
            }
        })
        .help(format!("{} · {} · {}", name, g.backend, g.store_id))
        .child(
            row()
                .min_w(0.0)
                .grow(1.0)
                .gap(tk.r(0.75))
                .center_y()
                .child(
                    ic(
                        if collapsed {
                            &I::CHEVRON_RIGHT
                        } else {
                            &I::CHEVRON_DOWN
                        },
                        tk.r(1.0),
                        tk.muted_fg,
                    )
                    .group_color(tk.sky.text),
                )
                .child(logo)
                .child(
                    col()
                        .min_w(0.0)
                        .shrink()
                        .child(crate::ui::table::cell_text(
                            name.clone(),
                            tk.tsm(600.0),
                            tk.fg,
                        ))
                        .child(
                            crate::ui::table::cell_text(
                                meta.join(" · "),
                                tk.txs(400.0),
                                tk.muted_fg,
                            )
                            .mt(tk.r(0.125)),
                        ),
                ),
        )
        .children((collapsed || failed).then_some(chips));
    let actions = row()
        .center_y()
        .child(
            button(
                tk,
                format!("wallets-methods-{}", g.key),
                Variant::Outline,
                Size::Xs,
                None,
                &t("connections:groups.manage"),
                true,
            )
            .label(tr(
                "connections:storeMethods.title",
                &[("store", &g.name())],
            ))
            .on_press(move |a: &mut App| {
                super::store_methods::open(
                    a,
                    super::store_methods::Kind::Methods,
                    methods_key.clone(),
                )
            }),
        )
        .children(compact.then(|| rune::el().grow(1.)))
        .child(
            row()
                .w(bal_w)
                .px(tk.r(0.5))
                .py(tk.r(0.5))
                .center_y()
                .justify_end()
                .child(balance),
        )
        .child(super::store_link::more(
            app,
            tk,
            format!("wallets-more-{}", g.key),
            super::store_link::Target::Store(g.key.clone()),
            &name,
        ));
    let header = if compact {
        col().child(heading).child(actions.w_full().pl(tk.r(0.5)))
    } else {
        row().center_y().child(heading).child(actions)
    };
    header
        .w(table_w)
        .reveal_group()
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
        .border_layout()
        .fill(tk.muted.alpha(0.3))
}

/// The type column already names the common case (e.g. Lightning).
/// Keep any additional methods such as LNURL next to that type.
pub fn additional_methods(m: &Member, category: &str) -> String {
    m.methods
        .iter()
        .map(method_label)
        .filter(|name| name != category)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Keep store role and wallet details together. A payment ledger still needs
/// its own warning with the explanation of what the balance excludes.
pub fn member_line(tk: &Tk, m: &Member, mut meta: Vec<String>) -> El {
    let mut r = row()
        .w_full()
        .gaps(tk.r(0.375), tk.r(0.25))
        .center_y()
        .flex_wrap()
        .mt(tk.r(0.125));
    match m.role.as_str() {
        "mapped" if m.store_count <= 1 => {
            meta.push(t("connections:groups.paired"));
        }
        "wallet_source" => {
            meta.push(t("connections:groups.role.wallet_source"));
            r = r.help(t("connections:groups.roleHelp.wallet_source"));
        }
        "payment_ledger" => r = r.child(ledger_warning(tk)),
        _ => {}
    }
    if m.store_count > 1 {
        meta.push(tc("connections:groups.shared", m.store_count - 1, &[]));
    }
    if !meta.is_empty() {
        r = r.child(
            text(meta.join(" · "))
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .wrap(),
        );
    }
    r
}

/// Wallet and invoice rows share the same logo and text columns.
pub(super) const MEMBER_INDENT: f32 = 2.25;
pub(super) const BADGE_GAP: f32 = 0.625;

/// Show invoice-only methods once under the store's wallets.
pub fn records_line(app: &App, scale: f32, tk: &Tk, g: &Group, w: f32, last: bool) -> El {
    let invoices = &g.records_only;
    let names: Vec<String> = invoices.iter().map(method_label).collect();
    let bark = g.bark_history()
        && invoices
            .iter()
            .all(|m| matches!(m.settlement.as_str(), "lightning" | "lnurl"));
    let (_, ink, _) = tone(tk, Tone::Neutral);
    let (art, slot) = logos::role::ASSET_BADGE_SM;
    let mut r = row()
        .key(format!("wallets-group-records-{}", g.key))
        .w(w)
        .pl(tk.r(MEMBER_INDENT))
        .pr(tk.r(0.5))
        .py(tk.r(0.5))
        .gap(tk.r(BADGE_GAP))
        .center_y()
        .help(t(if bark {
            "connections:groups.barkHelp"
        } else {
            "connections:groups.recordsOnlyHelp"
        }))
        .child(match shared_rail(invoices) {
            Some(rail) => logos::fitted_at(app, scale, rail.logo(tk.dark), tk.r(art), tk.r(slot))
                .help(names.join(", ")),
            None => row().size(tk.r(slot), tk.r(slot)).center().child(ic(
                &I::RECEIPT,
                tk.r(0.875),
                tk.muted_fg,
            )),
        })
        .child(
            text(tr(
                if bark {
                    "connections:groups.barkRecords"
                } else {
                    "connections:groups.recordsOnly"
                },
                &[("methods", &names.join(", "))],
            ))
            .font(tk.txs(400.0))
            .color(if tk.dark { tk.muted_fg } else { ink }),
        );
    if !last {
        r = r
            .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
            .border_layout();
    }
    r
}

fn ledger_warning(tk: &Tk) -> El {
    row()
        .help(t("connections:groups.roleHelp.payment_ledger"))
        .child(chip(
            tk,
            Tone::Warning,
            Some(&I::TRIANGLE_ALERT),
            t("connections:groups.role.payment_ledger"),
        ))
}

fn paired_records(links: &[&Group]) -> Vec<String> {
    links
        .iter()
        .filter(|g| !g.records_only.is_empty())
        .map(|g| {
            let methods = g
                .records_only
                .iter()
                .map(method_label)
                .collect::<Vec<_>>()
                .join(", ");
            let records = tr("connections:groups.recordsOnly", &[("methods", &methods)]);
            if links.len() > 1 {
                format!("{} · {records}", g.name())
            } else {
                records
            }
        })
        .collect()
}

/// One wallet can receive payments from many stores. Show the first two
/// names inline and make every store and backend available on hover.
pub fn paired_line(tk: &Tk, wallet_id: &str, links: &[&Group]) -> El {
    let mut names = links
        .iter()
        .take(2)
        .map(|g| g.name())
        .collect::<Vec<_>>()
        .join(", ");
    if links.len() > 2 {
        names.push_str(&format!(" +{}", links.len() - 2));
    }
    let all = links
        .iter()
        .map(|g| format!("{} · {} · {}", g.name(), g.backend, g.store_id))
        .collect::<Vec<_>>()
        .join("\n");
    let mut line = col().min_w(0.0).child(
        text(format!("BTCPay · {names}"))
            .font(tk.txs(400.0))
            .color(tk.muted_fg)
            .mt(tk.r(0.25))
            .truncate()
            .help(all),
    );
    let records = paired_records(links);
    if !records.is_empty() {
        line = line.child(
            text(records.join(" · "))
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .truncate()
                .help(format!(
                    "{}\n{}",
                    records.join("\n"),
                    t("connections:groups.recordsOnlyHelp")
                )),
        );
    }
    if links
        .iter()
        .any(|g| g.record_sync.as_ref().is_some_and(|s| s.failed))
    {
        line = line.child(chip(
            tk,
            Tone::Warning,
            Some(&I::TRIANGLE_ALERT),
            t("connections:groups.failed"),
        ));
    }
    if links.iter().any(|g| {
        g.wallets
            .iter()
            .any(|m| m.wallet_id == wallet_id && m.role == "payment_ledger")
    }) {
        line = line.child(ledger_warning(tk));
    }
    line
}

/// Expand or collapse all stores on the selected server.
pub fn fold_stores(app: &App, tk: &Tk, groups: &[Group]) -> El {
    let list = &app.wallets.list;
    let keys: Vec<_> = groups
        .iter()
        .filter(|g| list.server.is_empty() || g.backend == list.server)
        .map(|g| g.key.clone())
        .collect();
    let expand = keys.iter().all(|k| list.collapsed.contains(k));
    button(
        tk,
        "wallets-fold-stores",
        Variant::Ghost,
        Size::Xs,
        None,
        &t(if expand {
            "connections:groups.expandAll"
        } else {
            "connections:groups.foldAll"
        }),
        true,
    )
    .on_press(move |a: &mut App| {
        for k in &keys {
            if expand {
                a.wallets.list.collapsed.remove(k);
            } else {
                a.wallets.list.collapsed.insert(k.clone());
            }
        }
    })
}

/// The divider before wallets no store pays into.
pub fn others_header(tk: &Tk, w: f32) -> El {
    row()
        .key("wallets-group-others")
        .w(w)
        .px(tk.r(0.5))
        .pt(tk.r(1.0))
        .pb(tk.r(0.5))
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
        .border_layout()
        .child(crate::ui::table::th_text(tk, t("connections:groups.other")))
}
