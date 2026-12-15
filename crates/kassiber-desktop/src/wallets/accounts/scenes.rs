//! Synthetic, local view models for native snapshots. No writes or sync.
use super::*;
use crate::app::Scene;

const ID: &str = "7c7a61e3-48ca-4bdb-b281-40d4465f72b4";

#[cfg(feature = "pro")]
pub(in crate::wallets) fn scene_tree(a: &mut App) {
    let mut state = State {
        generation: Some(a.book_generation),
        scope: a.expected_scope(),
        ..Default::default()
    };
    state.install(
        &json!({"groups":[{"group":ID,"label":"BitBox","network":"signet","accounts":[
            {"wallet":"ops","name":"Operations","index":0,"script":"wpkh","available":true},
            {"wallet":"reserve","name":"Reserve","index":1,"script":"wpkh","available":true}
        ]}]}),
    );
    a.wallets.accounts = state;
}

fn seed(a: &mut App, details: bool) -> Value {
    if details {
        super::super::detail::scene_policy(a);
    } else {
        super::super::scene_route(a, "/connections");
        super::super::common::settle(a);
    }
    let id = if details {
        a.wallets.detail.wallet.clone()
    } else {
        "demo-ops".into()
    };
    let accounts = json!([
        {"wallet":id,"name":"Operations","index":0,"path":"m/48'/1'/0'/2'","script":"wsh","required":2,"total":3,"available":true,"selected":true,"balance_msat":3753389000i64,"utxos":1,"pending":true},
        {"wallet":"demo-reserve","name":"Reserve","index":1,"path":"m/48'/1'/1'/2'","script":"wsh","required":2,"total":3,"available":true,"selected":true,"balance_msat":18500000000i64,"utxos":14},
        {"wallet":"demo-payroll","name":"Payroll","index":2,"path":"m/48'/1'/2'/2'","script":"wsh","required":2,"total":3,"available":true,"selected":true,"balance_msat":6548000000i64,"utxos":8},
    ]);
    if let Some(snap) = a.reads.get_mut("ui.overview.snapshot") {
        let mut rows = Vec::new();
        for (i, c) in accounts.as_array().unwrap().iter().enumerate() {
            let mut item = snap.data["connections"]
                .as_array()
                .and_then(|list| list.iter().find(|r| r["id"] == id))
                .cloned()
                .unwrap_or_else(|| json!({}));
            for (field, val) in [
                ("id", c["wallet"].clone()),
                ("label", c["name"].clone()),
                ("kind", json!("descriptor")),
                ("chain", json!("bitcoin")),
                ("network", json!("regtest")),
                ("status", json!("synced")),
                ("transactionCount", json!([3, 4, 3][i])),
                ("balance", json!(c["balance_msat"].as_f64().unwrap() / 1e11)),
            ] {
                item[field] = val;
            }
            rows.push(item);
        }
        rows.push(json!({"id":"demo-travel","label":"Travel","kind":"descriptor","network":"regtest","chain":"bitcoin","status":"synced","transactionCount":38,"balance":0.012345}));
        snap.data["connections"] = json!(rows);
        snap.data["balanceSummary"]["totalBtc"] = json!(0.30035889);
        snap.data["taxFreeBalance"] =
            json!({"taxFreeQuantitySats":0,"taxableQuantitySats":30035889,"wallets":[]});
    }
    if details {
        let rows=[("12-11",612580),("11-08",-238925),("10-06",3379734)].into_iter().enumerate().map(|(i,(day,sats))|{
            let txid=demo_txid(3*i);
            json!({"id":format!("demo-tx-{}",3*i),"externalId":txid,"amountSat":sats,"asset":"BTC","chain":"bitcoin",
                "date":format!("2026-{day} 11:25"),"conf":120,"rate":78121.8,"type":if sats>0{"Deposit"}else{"Withdrawal"}})
        }).collect();
        super::super::detail::scene_account_activity(a, rows);
    }
    let mut state = State {
        generation: Some(a.book_generation),
        scope: a.expected_scope(),
        ..Default::default()
    };
    state.install(&json!({"groups":[{"group":ID,"label":"Treasury","network":"regtest","accounts":accounts,"balance_msat":28801389000i64,"utxos":23}]}));
    a.wallets.accounts = state;
    accounts
}

fn demo_txid(i: usize) -> String {
    let i = i as u64;
    format!(
        "{:08x}{}{:08x}",
        ((i + 12) * 310921507) as u32,
        "0".repeat(48),
        i * 52081919 + 2003124
    )
}

fn home(a: &mut App) {
    let accounts = seed(a, false);
    open(a, ID);
    let mut entries = Vec::new();
    for (i, (index, n)) in [
        (0, 612580000i64),
        (2, -568000),
        (1, 2630000000),
        (0, -238925000),
        (2, -1725200000),
        (0, 3379734000),
        (1, 1500000000),
        (2, 7073200000),
        (1, 15570568000),
    ]
    .into_iter()
    .enumerate()
    {
        let mut legs = vec![
            json!({"wallet":accounts[index]["wallet"],"id":format!("demo-tx-{i}"),"delta_msat":n}),
        ];
        if i == 1 {
            legs[0]["delta_msat"] = json!(1200000000);
            legs.push(
                json!({"wallet":"demo-reserve","id":"demo-paired-tx","delta_msat":-1200568000}),
            );
        }
        let txid = demo_txid(i);
        entries.push(json!({"txid":txid,"time":format!("2026-{}-{:02}T11:25:00Z",if i<2{12}else if i<5 {11}else {10},11-i),"observations":legs,"delta_msat":n}));
    }
    a.wallets.accounts.page = Some(Page {
        group: ID.into(),
        expanded: Some(1),
        data: json!({"group":ID,"page":0,"entries":entries,"total":9,"more":false}),
        ..Default::default()
    });
}
fn edit(a: &mut App) {
    home(a);
    let mut opts = json!({"wallet":"demo-ops","group":ID,"label":"Treasury","revision":"synthetic","network":"regtest","next_index":3,"accounts":[]});
    for c in &a.wallets.accounts.groups[0].accounts {
        opts["accounts"].as_array_mut().unwrap().push(
            json!({"name":c.name,"wallet":c.wallet,"index":c.index,"path":c.path,
            "script":"wsh","required":2,"total":3,"selected":true,"available":true}),
        );
    }
    opts["accounts"].as_array_mut().unwrap().push(json!({"name":"Travel","wallet":"demo-travel","index":0,"path":"m/84'/1'/0'","script":"wpkh","total":1,"required":1,"available":true}));
    let mut edit = editor::Editor {
        anchor: "demo-ops".into(),
        ..Default::default()
    };
    edit.load(&opts);
    a.wallets.accounts.editor = Some(edit);
}
pub(in crate::wallets) const SCENES: &[Scene] = &[
    ("wallets-accounts", home),
    ("wallets-accounts-light", |a| {
        home(a);
        a.prefs.theme = crate::app::ThemeMode::Light;
    }),
    ("wallets-accounts-private", |a| {
        home(a);
        a.prefs.privacy = crate::app::Privacy::HideAll;
    }),
    ("wallets-accounts-missing", |a| {
        home(a);
        let g = &mut a.wallets.accounts.groups[0];
        g.balance_msat = None;
        g.utxos = None;
        g.accounts[1].balance_msat = None;
        g.accounts[1].utxos = None;
    }),
    ("wallets-accounts-list", |a| {
        seed(a, false);
    }),
    ("wallets-accounts-folded", |a| {
        seed(a, false);
        a.wallets.accounts.collapsed.insert(ID.into());
    }),
    ("wallets-accounts-detail", |a| {
        seed(a, true);
    }),
    ("wallets-accounts-legacy", |a| {
        seed(a, true);
        if let Some(snap) = a.reads.get_mut("ui.overview.snapshot") {
            snap.data["taxFreeBalance"] = json!({"status":"current","taxFreeQuantitySats":500000,"taxableQuantitySats":29535889,
                "wallets":[{"walletId":a.wallets.detail.wallet,"hasTaxFreeBalance":true}]});
        }
    }),
    ("wallets-accounts-switch", |a| {
        seed(a, true);
        a.wallets.detail.show_switcher();
    }),
    ("wallets-accounts-edit", edit),
    ("wallets-accounts-add", |a| {
        edit(a);
        editor::start(a);
        super::super::common::settle(a);
    }),
];
