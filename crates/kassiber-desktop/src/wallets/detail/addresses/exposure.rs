//! Optional, wallet-scoped projection of the existing local Key Exposure report.
//! Never derive a finding from the BDK output count or a shortened address.
use super::{
    App, BranchPage, El, I, Reply, Ticket, Tk, Value, Variant, active, json, row, t, text, tr, ui,
};
use crate::{
    provenance::key_exposure::{self as ke, Risk},
    ui::{
        button::{Size, button, button_trailing},
        ic,
        kit_menu::{self, Entry, Item},
    },
};
use std::collections::HashMap;

pub(in crate::wallets::detail) const TAG: &str = "wallets.detail.addresses.exposure";
const KIND: &str = "ui.reports.key_exposure";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum Filter {
    #[default]
    All,
    Spend,
    Receipt,
    Hidden,
    Reused,
    Unknown,
    Excluded,
}
impl Filter {
    fn label(self) -> String {
        match self {
            Self::All => t("keyExposure:explorer.all"),
            Self::Spend => ke::risk_label(Risk::Revealed),
            Self::Receipt => ke::risk_label(Risk::ByType),
            Self::Hidden => t("keyExposure:explorer.hidden"),
            Self::Reused => t("keyExposure:explorer.reused"),
            Self::Excluded => t("keyExposure:explorer.excluded"),
            Self::Unknown => t("keyExposure:explorer.unknown"),
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    ticket: Option<Ticket>,
    scope: Value,
    taproot_hidden: bool,
    rows: Option<HashMap<String, HashMap<String, Value>>>,
    complete: bool,
    pub(super) revision: u64,
    pub(super) filter: Filter,
    menu: bool,
    selected: Option<(usize, usize)>,
}

pub(super) fn request(a: &mut App) {
    if !active(a) {
        return;
    }
    let scope = a.expected_scope();
    let taproot_hidden = a.provenance.key_exposure.taproot_hidden;
    let args = json!({"expected_scope":scope, "wallet":a.wallets.detail.wallet, "taproot_hidden":taproot_hidden});
    let ticket = a.send_ticket(KIND, args, TAG);
    let d = &mut a.wallets.detail;
    d.dialogs += 1;
    d.addresses.exposure = Some(State {
        ticket: Some(ticket),
        scope,
        taproot_hidden,
        revision: d.dialogs,
        ..Default::default()
    });
}

pub(in crate::wallets::detail) fn enable_for_visit(a: &mut App) {
    if !active(a) {
        return;
    }
    a.wallets.detail.addresses.input = Default::default();
    if a.wallets.detail.addresses.exposure.is_none() {
        request(a);
    }
}

fn toggle(a: &mut App) {
    if !active(a) {
        return;
    }
    let enable = a.wallets.detail.addresses.exposure.take().is_none();
    a.prefs.wallet_key_exposure = enable;
    if enable {
        request(a);
    }
}

pub(in crate::wallets::detail) fn reply(a: &mut App, r: &Reply) {
    let Some(state) = &a.wallets.detail.addresses.exposure else {
        return;
    };
    if !active(a)
        || !state
            .ticket
            .as_ref()
            .is_some_and(|ticket| ticket.answers(a))
    {
        return;
    }
    let p = &r.data;
    let current = r.error.is_none()
        && state.scope == a.expected_scope()
        && state.taproot_hidden == a.provenance.key_exposure.taproot_hidden
        && p["schema_version"] == 1
        && p["profile"]["id"].as_str().is_some_and(|id| !id.is_empty())
        && p["profile"]["id"] == state.scope["profile_id"]
        && p["scope"]["wallet"]["id"] == a.wallets.detail.wallet
        && p["options"]["taproot_exposed"] == !state.taproot_hidden;
    let d = &mut a.wallets.detail;
    let Some(state) = &mut d.addresses.exposure else {
        return;
    };
    state.ticket = None;
    d.dialogs += 1;
    state.revision = d.dialogs;
    if !current {
        return;
    }
    let Some(rows) = p["addresses"].as_array() else {
        return;
    };
    let mut index = HashMap::<String, HashMap<String, Value>>::new();
    for row in rows {
        // Bare scripts have no corresponding address in the explorer.
        let Some(address) = row["address"].as_str() else {
            continue;
        };
        let Some(network) = row["network"].as_str() else {
            return;
        };
        if !matches!(
            row["exposure"].as_str(),
            Some("spent" | "on_receive" | "hidden")
        ) || !row["wallets"]
            .as_array()
            .is_some_and(|ws| ws.iter().any(|w| w["id"] == d.wallet))
            || index
                .entry(network.to_owned())
                .or_default()
                .insert(address.to_owned(), row.clone())
                .is_some()
        {
            return;
        }
    }
    state.complete = p["coverage"]["complete"] == true;
    state.rows = Some(index);
}

impl State {
    pub(super) fn ready(&self) -> bool {
        self.rows.is_some()
    }
    fn lookup(&self, page: &BranchPage, row: &Value) -> Option<&Value> {
        let network = page.page.as_ref()?["network"].as_str()?;
        self.rows
            .as_ref()?
            .get(network)?
            .get(row["address"].as_str()?)
    }

    fn kind(&self, item: Option<&Value>) -> Filter {
        match item.and_then(|v| v["exposure"].as_str()) {
            Some("on_receive") => Filter::Receipt,
            Some("spent") => Filter::Spend,
            Some("hidden")
                if self.taproot_hidden && item.is_some_and(|v| v["script_type"] == "p2tr") =>
            {
                Filter::Excluded
            }
            Some("hidden") if self.complete => Filter::Hidden,
            _ => Filter::Unknown,
        }
    }

    pub(super) fn offsets(&self, page: &BranchPage, rows: &[Value]) -> Option<Vec<usize>> {
        if self.filter == Filter::All {
            return None;
        }
        Some(
            rows.iter()
                .enumerate()
                .filter_map(|(i, r)| {
                    let item = self.lookup(page, r);
                    let matches = if self.filter == Filter::Reused {
                        item.is_some_and(|v| v["receive_count"].as_u64().unwrap_or_default() > 1)
                    } else {
                        self.kind(item) == self.filter
                    };
                    matches.then_some(i)
                })
                .collect(),
        )
    }

    fn presentation(&self, item: &Value) -> (Risk, String) {
        match self.kind(Some(item)) {
            Filter::Spend => (Risk::Revealed, Filter::Spend.label()),
            Filter::Receipt => (Risk::ByType, Filter::Receipt.label()),
            Filter::Excluded => (Risk::EmptyClean, Filter::Excluded.label()),
            Filter::Hidden if item["receive_count"].as_u64().unwrap_or_default() > 1 => {
                (Risk::ReusedHidden, ke::risk_label(Risk::ReusedHidden))
            }
            Filter::Hidden => (Risk::Safe, Filter::Hidden.label()),
            _ => (Risk::EmptyClean, Filter::Unknown.label()),
        }
    }
}

pub(super) fn tools(a: &App, tk: &Tk, mut tools: El) -> El {
    let state = &a.wallets.detail.addresses.exposure;
    let label = t("keyExposure:explorer.title");
    if let Some(s) = state
        && s.rows.is_some()
    {
        tools = tools.child(
            button_trailing(
                tk,
                "wa-filter",
                Variant::Ghost,
                Size::Xs,
                None,
                &s.filter.label(),
                &I::CHEVRON_DOWN,
                true,
            )
            .expanded(s.menu)
            .help(t("keyExposure:explorer.range"))
            .on_press(|a: &mut App| {
                if let Some(s) = &mut a.wallets.detail.addresses.exposure {
                    s.menu = !s.menu;
                }
            }),
        );
    }
    tools.child(
        row()
            .gap(tk.r(0.375))
            .center_y()
            .pr(tk.r(0.375))
            .child(
                crate::ui::switch(tk, "wa-exposure", state.is_some(), &label)
                    .help(t("keyExposure:why.local"))
                    .on_press(toggle),
            )
            .child(text(label).font(tk.txs(500.)).color(tk.fg)),
    )
}

pub(super) fn notice(a: &App, tk: &Tk) -> Option<El> {
    let s = a.wallets.detail.addresses.exposure.as_ref()?;
    if s.ticket.is_some() {
        return Some(ui::helper(tk, &t("keyExposure:loading")));
    }
    if s.rows.is_none() {
        return Some(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.5))
                .child(
                    text(t("keyExposure:unavailable.title"))
                        .font(tk.txs(500.))
                        .color(tk.muted_fg),
                )
                .child(
                    button(
                        tk,
                        "wa-retry",
                        Variant::Outline,
                        Size::Xs,
                        Some(&I::REFRESH_CW),
                        &t("keyExposure:retry"),
                        true,
                    )
                    .on_press(request),
                ),
        );
    }
    (!s.complete).then(|| {
        text(t("keyExposure:explorer.partial"))
            .font(tk.txs(500.))
            .color(ui::amber(tk).2)
            .wrap()
            .role("alert")
    })
}

pub(super) fn indicator(
    a: &App,
    tk: &Tk,
    branch: usize,
    serial: u64,
    i: usize,
    r: &Value,
    width: f32,
) -> Option<El> {
    let pages = &a.wallets.detail.addresses;
    let s = pages.exposure.as_ref()?;
    s.rows.as_ref()?;
    let compact = width < tk.r(40.);
    let w = tk.r(if compact { 1.75 } else { 12. });
    let cell = row()
        .w(w)
        .min_w(w)
        .center_y()
        .gap(tk.r(0.4))
        .py(tk.r(0.35))
        .px(tk.r(0.375))
        .radius(tk.r(0.4));
    let Some(item) = s.lookup(&pages.pages[branch], r) else {
        return Some(
            cell.child(text("—").font(tk.txs(400.)).color(tk.muted_fg))
                .label(Filter::Unknown.label())
                .help(Filter::Unknown.label()),
        );
    };
    let (risk, label) = s.presentation(item);
    let name = tr(
        "keyExposure:explorer.inspect",
        &[("index", &r["index"].to_string()), ("kind", &label)],
    );
    // Show the evidence already loaded for this address, even in icon-only rows.
    // Absent counts are unknown, not zero.
    let evidence = item["outputs"]
        .as_array()
        .filter(|outputs| !a.prefs.hide_sensitive() && !outputs.is_empty())
        .and_then(|outputs| {
            let unspent = item["funded_output_count"].as_u64()?;
            Some(tr(
                "keyExposure:row.outputsHead",
                &[
                    ("count", &crate::format::count(outputs.len())),
                    (
                        "unspent",
                        &crate::format::count(usize::try_from(unspent).ok()?),
                    ),
                ],
            ))
        });
    let mut cell = cell
        .key(format!("wa-evidence-{branch}-{i}"))
        .fill(rune::Color::TRANSPARENT)
        .group_fill(tk.fg.alpha(0.05))
        .role("button")
        .label(name.clone())
        .help(name)
        .cursor(rune::Cursor::Pointer)
        .focusable(true)
        .hover(tk.accent)
        .focus_highlight(tk.accent)
        .on_press(move |a: &mut App| {
            if !active(a) {
                return;
            }
            let pages = &mut a.wallets.detail.addresses;
            if pages.pages[branch].serial == serial
                && let Some(s) = &mut pages.exposure
            {
                s.selected = Some((branch, i));
                a.provenance.key_exposure.open.remove("proof-key");
            }
        });
    if let Some(detail) = evidence {
        cell = cell.description(detail.clone()).help_row(detail);
    }
    let color = if item["funded_output_count"] == 0 {
        tk.muted_fg
    } else {
        ke::ink(tk, risk)
    };
    cell = cell.child(ic(&I::KEY_ROUND, tk.r(0.875), color).a11y_hidden());
    if !compact {
        cell = cell.child(
            text(label)
                .font(tk.txs(400.))
                .color(if item["funded_output_count"] == 0 {
                    tk.muted_fg
                } else {
                    tk.fg
                })
                .wrap()
                .min_w(0.),
        );
    }
    Some(cell)
}

pub(in crate::wallets::detail) fn modal(pages: &super::State) -> bool {
    pages
        .exposure
        .as_ref()
        .is_some_and(|s| s.selected.is_some())
}
pub(in crate::wallets::detail) fn dismiss(pages: &mut super::State) -> bool {
    let Some(s) = &mut pages.exposure else {
        return false;
    };
    s.selected.take().is_some() || std::mem::take(&mut s.menu)
}

pub(in crate::wallets::detail) fn mount(a: &App, tk: &Tk, layer: &mut Vec<El>) {
    if !active(a) {
        return;
    }
    let pages = &a.wallets.detail.addresses;
    let Some(s) = &pages.exposure else { return };
    if s.menu {
        let mut entries = vec![Entry::Label(t("keyExposure:explorer.range"))];
        for filter in [
            Filter::All,
            Filter::Spend,
            Filter::Receipt,
            Filter::Hidden,
            Filter::Reused,
            Filter::Unknown,
            Filter::Excluded,
        ] {
            if filter == Filter::Excluded && !s.taproot_hidden {
                continue;
            }
            entries.push(Entry::Item(
                Item::new(filter.label())
                    .checked(filter == s.filter)
                    .on_select(move |a| {
                        if let Some(s) = &mut a.wallets.detail.addresses.exposure {
                            s.menu = false;
                            s.filter = filter;
                        }
                    }),
            ));
        }
        kit_menu::mount(
            tk,
            layer,
            "wa-filters",
            "wa-filter",
            rune_kit::Placement::BottomEnd,
            4.,
            tk.r(14.),
            entries,
            std::rc::Rc::new(|a| {
                dismiss(&mut a.wallets.detail.addresses);
            }),
        );
    }
    let Some((branch, i)) = s.selected else {
        return;
    };
    let page = &pages.pages[branch];
    let Some(r) = page.page.as_ref().and_then(|v| v["rows"].get(i)) else {
        return;
    };
    let Some(item) = s.lookup(page, r) else {
        return;
    };
    let title = s.presentation(item).1;
    ui::dialog(
        a,
        tk,
        layer,
        "wa-proof",
        tk.r(44.),
        &title,
        ke::proof_body(a, tk, item, &title, s.complete),
        |a| {
            dismiss(&mut a.wallets.detail.addresses);
        },
    );
}

/// Synthetic local history for the two branches in the wallet render fixture.
pub(in crate::wallets::detail) fn scene(a: &mut App) {
    super::scene(a);
    let d = &mut a.wallets.detail;
    let mut items = HashMap::new();
    for (branch, page) in d.addresses.pages.iter_mut().enumerate() {
        let Some(rows) = page.page.as_mut().and_then(|p| p["rows"].as_array_mut()) else {
            continue;
        };
        for (i, r) in rows.iter_mut().take(8).enumerate() {
            let spent = r["coins"] == 0;
            let reused = !spent && (i == 2 || i == 3);
            let revealed = spent || (branch == 0 && i == 0);
            let addr = r["address"].as_str().unwrap().to_owned();
            let mut outputs = Vec::new();
            if revealed {
                outputs.push(json!({"outpoint":format!("{:064x}:1", 200+branch*10+i),"amount_msat":"450000000","spent":true,"occurred_at":"2025-01-15T12:00:00Z"}));
            }
            if !spent {
                let n = if reused { 2 } else { 1 };
                for j in 0..n {
                    outputs.push(json!({"outpoint":format!("{:064x}:0",100+branch*20+i*2+j),"amount_msat":(r["balance_sat"].as_u64().unwrap()*1000/n as u64).to_string(),"spent":false,"occurred_at":"2025-11-18T12:00:00Z"}));
                }
                r["coins"] = json!(n);
            }
            r["outputs"] = json!(outputs.len());
            items.insert(addr.clone(),json!({"address":addr,"network":"regtest","script_type":"p2wsh",
                "exposure":if revealed {"spent"}else{"hidden"},"receive_count":outputs.len(),"spend_count":u8::from(revealed),
                "funded_output_count":r["coins"],"outputs":outputs,
                "status":if spent {"clean"} else if revealed {"in_danger"} else if reused {"reused_funded"} else {"clean"}}));
        }
    }
    d.addresses.exposure = Some(State {
        rows: Some(HashMap::from([("regtest".into(), items)])),
        complete: true,
        ..Default::default()
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Privacy, Route,
        tests::{answer, drop_answers, quiet_app},
    };

    fn app() -> App {
        let mut a = quiet_app();
        a.onboarding.identity = Some(Default::default());
        a.route = Route("/connections/w".into());
        a.wallets.detail.wallet = "w".into();
        a.wallets.detail.generation = a.book_generation;
        a.prefs.privacy = Privacy::Normal;
        a.prefs.wallet_key_exposure = false;
        a.reads.insert(
            "ui.profiles.snapshot".into(),
            crate::scene_reply(
                json!({"activeProfileId":"p","activeWorkspaceId":"space"}),
                None,
            ),
        );
        a.reads.insert(
            "ui.overview.snapshot".into(),
            crate::scene_reply(
                json!({"connections":[
                    {"id":"w","kind":"descriptor","chain":"bitcoin","label":"Wallet"},
                    {"id":"liquid","kind":"descriptor","chain":"liquid"},
                    {"id":"other","kind":"address","chain":"bitcoin"}
                ]}),
                None,
            ),
        );
        super::super::scene(&mut a);
        a
    }

    fn result(a: &App) -> Value {
        let row = |i: usize, exposure: &str| {
            json!({
                "network":"regtest","address":a.wallets.detail.addresses.pages[0].page.as_ref().unwrap()["rows"][i]["address"],
                "exposure":exposure,"wallets":[{"id":"w"}],"receive_count":if i==2{2}else{1},
                "script_type":"p2wsh","funded_output_count":1,"outputs":[]
            })
        };
        json!({"schema_version":1,"scope":{"wallet":{"id":"w"}},"profile":{"id":"p"},
            "options":{"taproot_exposed":!a.provenance.key_exposure.taproot_hidden},
            "coverage":{"complete":true},"addresses":[row(0,"on_receive"),row(1,"spent"),row(2,"hidden")]})
    }

    fn report_id(a: &App) -> String {
        a.pending
            .iter()
            .find(|(_, (_, kind, _))| kind == KIND)
            .unwrap()
            .0
            .clone()
    }

    fn deliver(a: &mut App, payload: Value) {
        let id = report_id(a);
        drop_answers(a);
        answer(a, &id, KIND, payload);
        a.pump();
    }

    #[test]
    fn opt_in_uses_one_scoped_read_and_drops_late_answers() {
        let mut a = app();
        a.provenance.key_exposure.taproot_hidden = true;
        super::super::open(&mut a);
        assert!(a.sent.iter().all(|(k, _)| k != KIND));
        toggle(&mut a);
        assert!(a.prefs.wallet_key_exposure);
        let id = report_id(&a);
        assert_eq!(
            a.sent_args[&id],
            json!({"wallet":"w","expected_scope":a.expected_scope(),"taproot_hidden":true})
        );
        super::super::load(&mut a, 0, 50);
        super::super::load(&mut a, 1, 50);
        assert_eq!(a.sent.iter().filter(|(k, _)| k == KIND).count(), 1);
        toggle(&mut a);
        assert!(!a.prefs.wallet_key_exposure);
        drop_answers(&mut a);
        answer(&mut a, &id, KIND, json!({}));
        a.pump();
        assert!(a.wallets.detail.addresses.exposure.is_none() && a.read(KIND).is_none());
        toggle(&mut a);
        super::super::clear(&mut a);
        super::super::open(&mut a);
        assert!(a.wallets.detail.addresses.exposure.is_some());
    }

    #[test]
    fn mismatched_or_incomplete_reports_cannot_claim_a_hidden_key() {
        for case in [
            "profile",
            "other_wallet",
            "wrong_option",
            "duplicate",
            "owner",
            "privacy",
            "generation",
            "partial",
        ] {
            let mut a = app();
            toggle(&mut a);
            let mut p = result(&a);
            match case {
                "profile" => p["profile"]["id"] = json!("q"),
                "other_wallet" => p["scope"]["wallet"]["id"] = json!("other"),
                "wrong_option" => p["options"]["taproot_exposed"] = json!(false),
                "duplicate" => p["addresses"][1] = p["addresses"][0].clone(),
                "owner" => p["addresses"][0]["wallets"] = json!([{"id":"other"}]),
                "privacy" => a.prefs.privacy = Privacy::HideAll,
                "generation" => a.book_generation += 1,
                _ => p["coverage"]["complete"] = json!(false),
            }
            deliver(&mut a, p);
            let pages = &a.wallets.detail.addresses;
            let state = pages.exposure.as_ref().unwrap();
            assert!(a.read(KIND).is_none());
            if case == "partial" {
                let page = &pages.pages[0];
                let rows = &page.page.as_ref().unwrap()["rows"];
                assert_eq!(state.kind(state.lookup(page, &rows[0])), Filter::Receipt);
                assert_eq!(state.kind(state.lookup(page, &rows[2])), Filter::Unknown);
            } else {
                assert!(!state.ready(), "{case}");
            }
        }
    }

    #[test]
    fn first_spend_excludes_unspent_taproot_without_calling_the_key_hidden() {
        let mut a = app();
        a.provenance.key_exposure.taproot_hidden = true;
        toggle(&mut a);
        let mut p = result(&a);
        p["addresses"][2]["script_type"] = json!("p2tr");
        p["addresses"][1]["script_type"] = json!("p2tr");
        deliver(&mut a, p);
        let pages = &a.wallets.detail.addresses;
        let s = pages.exposure.as_ref().unwrap();
        let page = &pages.pages[0];
        let rows = &page.page.as_ref().unwrap()["rows"];
        assert_eq!(s.kind(s.lookup(page, &rows[2])), Filter::Excluded);
        assert_eq!(s.kind(s.lookup(page, &rows[1])), Filter::Spend);
    }

    #[test]
    fn full_address_network_and_original_index_bind_filtered_evidence() {
        let mut a = app();
        toggle(&mut a);
        let p = result(&a);
        deliver(&mut a, p);
        let pages = &mut a.wallets.detail.addresses;
        let s = pages.exposure.as_mut().unwrap();
        let page = &mut pages.pages[0];
        let rows = page.page.as_ref().unwrap()["rows"].as_array().unwrap();
        for (f, i) in [
            (Filter::Spend, 1),
            (Filter::Receipt, 0),
            (Filter::Reused, 2),
            (Filter::Hidden, 2),
        ] {
            s.filter = f;
            assert_eq!(s.offsets(page, rows).unwrap(), vec![i]);
        }
        assert_eq!(s.kind(s.lookup(page, &rows[3])), Filter::Unknown);
        let row = rows[0].clone();
        page.page.as_mut().unwrap()["network"] = json!("signet");
        assert!(s.lookup(page, &row).is_none());
        assert_eq!(s.kind(None), Filter::Unknown);
    }

    #[test]
    fn analysis_link_opens_a_supported_wallet_once_without_changing_the_preference() {
        let mut a = app();
        a.route = Route(ke::ROUTE.into());
        a.wallets.detail.leave();
        for other in ["other", "liquid", "w?x", "missing"] {
            crate::wallets::detail::open_exposure(&mut a, other);
            assert_eq!(a.route.path(), ke::ROUTE);
        }
        a.prefs.privacy = Privacy::HideAmounts;
        crate::wallets::detail::open_exposure(&mut a, "w");
        assert_eq!(a.route.path(), ke::ROUTE);
        a.prefs.privacy = Privacy::Normal;
        crate::wallets::detail::open_exposure(&mut a, "w");
        assert_eq!(a.route.path(), "/connections/w");
        assert!(active(&a));
        assert!(a.wallets.detail.addresses.exposure.is_some());
        assert_eq!(a.sent.iter().filter(|(k, _)| k == KIND).count(), 1);
        assert!(!a.prefs.wallet_key_exposure);
    }

    #[test]
    fn filtered_evidence_is_separate_from_inspection_and_copy() {
        let size = (1120., 820.);
        let spec = rune::AppSpec::new("Evidence", size, app, |a: &App, _| {
            let mut layer = vec![];
            let tk = a.tk();
            mount(a, &tk, &mut layer);
            rune::col()
                .w_full()
                .child(super::super::panel(a, &tk, 1120.))
                .children(layer)
        });
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.update(|a, _| {
            a.prefs.experimental_pro = cfg!(feature = "pro");
            scene(a);
            a.wallets.detail.addresses.exposure.as_mut().unwrap().filter = Filter::Reused;
        });
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        assert!(rt.find("wa-evidence-0-1").is_none());
        let (x, y) = rt.find("wa-evidence-0-2").unwrap();
        rt.pointer_move(x, y);
        rt.frame(0.2);
        assert!(rt.find("wa-proof").is_none() && rt.state.pending.is_empty());
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("wa-evidence-0-2")
                    && e.help.as_deref().is_some_and(|s| s.contains(&tr(
                        "keyExposure:row.outputsHead",
                        &[("count", "2"), ("unspent", "2")]
                    ))))
        );
        rt.click("wa-evidence-0-2");
        rt.frame(1. / 60.);
        assert_eq!(
            rt.state
                .wallets
                .detail
                .addresses
                .exposure
                .as_ref()
                .unwrap()
                .selected,
            Some((0, 2))
        );
        assert!(rt.find("wa-proof").is_some());
        assert!(rt.state.pending.is_empty());
        rt.update(|a, _| a.prefs.privacy = Privacy::HideAll);
        rt.frame(1. / 60.);
        assert!(rt.find("wa-proof").is_none() && rt.find("wa-exposure").is_none());
    }
}
