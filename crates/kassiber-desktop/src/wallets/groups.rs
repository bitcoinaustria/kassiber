//! BTCPay store groups on the Wallets list (`ui.sources.groups`,
//! docs/reference/daemon.md#btcpay-store-groups): each store is a section over the wallets it
//! pays into, each member names the payment methods that reach it, and methods no wallet books
//! show as invoice records only. A group is display structure: balances and sync stay per wallet,
//! and a wallet two stores share is one wallet shown under both.

use crate::ui::button::{Size, Variant, button};
use rune::{Cx, El, col, row, text};
use serde_json::Value;

use crate::app::App;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::ic;
use crate::ui::table::{Tone, chip, tone};

#[derive(Clone, Debug, PartialEq)]
pub struct Method {
    pub id: String,
    /// `btc_onchain` | `liquid_onchain` | `lightning` | `lnurl` | `bark` | `plugin` | `non_bitcoin`.
    pub settlement: String,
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
    match m.settlement.as_str() {
        "btc_onchain" | "liquid_onchain" | "lightning" | "lnurl" | "bark" => {
            t(&format!("connections:groups.method.{}", m.settlement))
        }
        _ => m.id.clone(),
    }
}

/// A payment method as an outlined pill.
fn pill(tk: &Tk, label: String) -> El {
    row()
        .px(tk.r(0.375))
        .py(tk.r(0.0625))
        .radius(tk.r(0.375))
        .border(1.0, tk.border)
        .border_layout()
        .child(
            text(label)
                .font(tk.txs(500.0))
                .color(tk.muted_fg)
                .single_line(),
        )
}

/// The store's section header: chevron, BTCPay mark, name, server and wallet count, every payment
/// method, and on the right the summed balance of its wallets (`balance`, already formatted).
#[allow(clippy::too_many_arguments)]
pub fn header(
    app: &App,
    cx: &Cx<App>,
    tk: &Tk,
    g: &Group,
    collapsed: bool,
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
    // The badge each member wallet's BTCPay logo gets below it, so the store lines up with them.
    let store = super::conn::Conn {
        kind: "btcpay".into(),
        ..Default::default()
    };
    let logo = super::common::asset_badge(app, cx, tk, &store, None, false);
    let mut chips = row().gap(tk.r(0.375)).center_y().wrap();
    if collapsed {
        for m in g.all_methods() {
            chips = chips.child(pill(tk, method_label(m)));
        }
    }
    let key = g.key.clone();
    let methods_key = key.clone();
    let mut heading = row()
        .key(format!("wallets-group-{}", g.key))
        .w_full()
        .items_stretch()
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
                .pl(tk.r(0.5))
                .pr(tk.r(1.5))
                .py(tk.r(0.5))
                .gap(tk.r(0.75))
                .center_y()
                .child(ic(
                    if collapsed {
                        &I::CHEVRON_RIGHT
                    } else {
                        &I::CHEVRON_DOWN
                    },
                    tk.r(1.0),
                    tk.muted_fg,
                ))
                .child(logo)
                .child(
                    rune::col()
                        .min_w(0.0)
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
                )
                .child(rune::el().grow(1.0))
                .child(chips),
        );
    if g.record_sync.as_ref().is_some_and(|s| s.failed) {
        heading = heading.child(chip(
            tk,
            Tone::Warning,
            Some(&I::TRIANGLE_ALERT),
            t("connections:groups.failed"),
        ));
    }
    row()
        .w(table_w)
        .hover_group()
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
        .border_layout()
        .center_y()
        .fill(tk.muted.alpha(0.3))
        .child(heading.min_w(0.0).grow(1.0).center_y())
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
        ))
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

/// Methods of the store no wallet books: kept as invoice records, said once under its wallets.
pub fn records_line(tk: &Tk, g: &Group, w: f32, indent: f32, last: bool) -> El {
    let names: Vec<String> = g.records_only.iter().map(method_label).collect();
    let (_, ink, _) = tone(tk, Tone::Neutral);
    let mut r = row()
        .key(format!("wallets-group-records-{}", g.key))
        .w(w)
        .pl(indent)
        .pr(tk.r(0.5))
        .py(tk.r(0.5))
        .gap(tk.r(0.5))
        .center_y()
        .help(t("connections:groups.recordsOnlyHelp"))
        .child(ic(&I::RECEIPT, tk.r(0.875), tk.muted_fg))
        .child(
            text(tr(
                "connections:groups.recordsOnly",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn methods_list_once_in_rail_order_across_wallets_and_records() {
        let g = parse(&serde_json::json!({"groups": [{
            "key": "btcpay:b:S", "backend": "b", "store_id": "S", "label": null,
            "wallets": [
                {"wallet_id": "l", "role": "payment_ledger", "store_count": 1,
                 "payment_methods": [{"id": "BTC-LN", "settlement": "lightning"}]},
                {"wallet_id": "m", "role": "mapped", "store_count": 2,
                 "payment_methods": [{"id": "BTC-CHAIN", "settlement": "btc_onchain"},
                                     {"id": "BTC-LN", "settlement": "lightning"}]}],
            "records_only": [{"id": "BTC-ARK", "settlement": "bark"}]}]}));
        let ids: Vec<&str> = g[0].all_methods().iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["BTC-CHAIN", "BTC-LN", "BTC-ARK"]);
        let records = paired_records(&[&g[0]]);
        assert_eq!(
            records,
            [tr(
                "connections:groups.recordsOnly",
                &[("methods", &method_label(&g[0].records_only[0]))]
            )]
        );
        assert_eq!(g[0].wallets[1].store_count, 2);
        let lightning = t("connections:groups.method.lightning");
        let on_chain = t("connections:groups.method.btc_onchain");
        assert_eq!(additional_methods(&g[0].wallets[0], &lightning), "");
        assert_eq!(additional_methods(&g[0].wallets[1], &on_chain), lightning);
    }
}
