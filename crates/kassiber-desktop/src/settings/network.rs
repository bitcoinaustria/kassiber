//! Bitcoin, Lightning and Liquid (NetworkLayerSettingsPanel.tsx): the layer's backends with
//! Set as default / Edit / Add, and on Bitcoin the book network binding (BookNetworkSettings.tsx)
//! with its partition export (NetworkPartitionSettings.tsx).

use rune::{El, TextEdit, col, row, text};
use serde_json::{Value, json};

use super::controls::{
    PressIf, amber, desc, disclosure, group, input, opt, para, select, srow, summary_title, switch,
};
use super::model::{self, Backend, Layer};
use super::send;
use crate::app::{App, Reply};
use crate::i18n::{t, tc, tr};
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};
use crate::ui::error_line;

const ENVIRONMENTS: [&str; 5] = ["main", "test", "testnet4", "signet", "regtest"];

#[derive(Default)]
pub struct BookNet {
    pub env: Option<String>,
    pub instance: TextEdit,
    pub declare_all: bool,
    pub plan: Option<Value>,
    pub error: Option<String>,
    pub part_selected: Vec<String>,
    pub part_dest: TextEdit,
    pub part_pass: TextEdit,
    pub part_confirm: TextEdit,
    /// (args key, plan) of the last partition preview.
    pub part_preview: Option<(String, Value)>,
    pub part_key_sent: Option<String>,
    /// The destination of each partition export in flight, oldest first (what the daemon
    /// writes, whatever the field says by then).
    pub part_exports: std::collections::VecDeque<String>,
    pub part_error: Option<String>,
    pub part_saved: bool,
    /// `toastopen`: Show in Finder for the partition just exported.
    pub part_saved_actions: Vec<crate::toastopen::ToastAction>,
}

pub fn load(app: &mut App) {
    send(app, "ui.networks.binding", Value::Null, "settings.binding");
}

fn binding(app: &App) -> Option<&Value> {
    app.read("ui.networks.binding")
}

/// The inventory of an unbound book, when it belongs to the bound read's profile.
fn inventory(app: &App) -> Option<&Value> {
    let b = binding(app)?;
    if b["state"].as_str() != Some("unbound") {
        return None;
    }
    let inv = app.read("ui.networks.inventory")?;
    let state = inv["binding"]["state"].as_str().or(inv["state"].as_str());
    let pid = inv["binding"]["profile_id"]
        .as_str()
        .or(inv["profile_id"].as_str());
    (state == Some("unbound") && pid == b["profile_id"].as_str()).then_some(inv)
}

/// Use the whole inventory, including observations without a current wallet.
/// A conflicting history needs review and has no safe default to display.
fn network_choice(inv: &Value) -> Option<&str> {
    if matches!(inv["state"].as_str(), Some("mixed" | "conflicted")) {
        return None;
    }
    match inv["environments"].as_array().map(Vec::as_slice) {
        Some([]) | None => Some("main"),
        Some([value]) => value.as_str().filter(|e| ENVIRONMENTS.contains(e)),
        Some(_) => None,
    }
}

fn environment(app: &App) -> String {
    app.settings
        .bn
        .env
        .as_deref()
        .or_else(|| inventory(app).and_then(network_choice))
        .unwrap_or("main")
        .to_owned()
}

fn undeclared(inv: &Value) -> Vec<String> {
    inv["wallets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|w| w["requires_declaration"].as_bool() == Some(true))
        .filter_map(|w| w["wallet_id"].as_str().map(str::to_owned))
        .collect()
}

fn recipe(app: &App) -> Value {
    let env = environment(app);
    let declared: Vec<String> = if app.settings.bn.declare_all {
        inventory(app).map(undeclared).unwrap_or_default()
    } else {
        vec![]
    };
    json!({
        "environment": env,
        "chain_instance_id": if env == "regtest" { json!(app.settings.bn.instance.text) } else { Value::Null },
        "declared_wallet_ids": declared,
    })
}

fn sorted(v: &Value) -> Vec<String> {
    let mut out: Vec<String> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    out.sort();
    out
}

/// The preview still matches the book and the form.
fn current_plan(app: &App) -> Option<&Value> {
    let plan = app.settings.bn.plan.as_ref()?;
    let inv = inventory(app)?;
    let r = recipe(app);
    (plan["profile_id"] == inv["profile_id"]
        && plan["inventory_digest"] == inv["inventory_digest"]
        && plan["environment"] == r["environment"]
        && plan["chain_instance_id"] == r["chain_instance_id"]
        && sorted(&plan["declared_wallet_ids"]) == sorted(&r["declared_wallet_ids"]))
    .then_some(plan)
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    match tag {
        "settings.binding" => {
            if r.error.is_none() && r.data["state"].as_str() == Some("unbound") {
                send(
                    app,
                    "ui.networks.inventory",
                    json!({}),
                    "settings.inventory",
                );
            }
        }
        "settings.bn_plan" => match &r.error {
            None => app.settings.bn.plan = Some(r.data.clone()).filter(|d| !d.is_null()),
            Some(e) => app.settings.bn.error = Some(e.clone()),
        },
        "settings.bn_bind" => match &r.error {
            None => {
                app.settings.bn.plan = None;
                load(app);
            }
            Some(e) => app.settings.bn.error = Some(e.clone()),
        },
        "settings.part_plan" => match &r.error {
            None => {
                if let Some(k) = app.settings.bn.part_key_sent.take() {
                    app.settings.bn.part_preview = Some((k, r.data.clone()));
                }
            }
            Some(e) => app.settings.bn.part_error = Some(e.clone()),
        },
        "settings.part_export" => {
            let written = app.settings.bn.part_exports.pop_front().unwrap_or_default();
            // The form still describes this export only while it names the same destination.
            let current = app.settings.bn.part_dest.text == written;
            match &r.error {
                None => {
                    if current {
                        app.settings.bn.part_pass = TextEdit::new("");
                        app.settings.bn.part_confirm = TextEdit::new("");
                    }
                    app.settings.bn.part_saved = true;
                    // Reveal/open the file the daemon wrote.
                    app.settings.bn.part_saved_actions =
                        crate::toastopen::for_path(&written, false);
                }
                Some(e) => {
                    if current {
                        app.settings.bn.part_error = Some(e.clone())
                    }
                }
            }
        }
        _ => {}
    }
}

/// The layer page.
pub fn view(app: &App, tk: &Tk, layer: &mut Vec<El>, l: Layer) -> El {
    let backends = model::backends(
        app.read("ui.backends.settings.list"),
        app.read("ui.maintenance.settings"),
    );
    // Backends first. The book's network binding follows while it still needs a decision; once
    // bound it is reference detail, behind Advanced (an owner request; the web leads with it).
    let page = col()
        .w_full()
        .gap(tk.r(1.5))
        .child(layer_group(app, tk, layer, &backends, l));
    if l != Layer::Bitcoin {
        return page;
    }
    let page = if crate::onboarding::node::attached(app) {
        page
    } else {
        page.child(crate::onboarding::node::settings(app, tk, layer))
    };
    // Undecided, the book's network is one selector; what only matters rarely waits in Advanced.
    if is_bound(app) {
        page.child(super::controls::advanced(
            app,
            tk,
            ADVANCED,
            vec![book_network(app, tk, layer)],
        ))
    } else {
        let page = page.child(book_network(app, tk, layer));
        match inventory(app) {
            Some(inv) => {
                let mut rare: Vec<El> = connection_networks(app, tk, inv).into_iter().collect();
                rare.push(partition(app, tk, inv));
                page.child(super::controls::advanced(app, tk, ADVANCED, rare))
            }
            None => page,
        }
    }
}

/// The Bitcoin page's Advanced fold (`search::reveal_key`).
pub const ADVANCED: &str = "set-adv-bitcoin";

/// Whether the book's network is bound (the binding is then only shown, not decided).
pub fn is_bound(app: &App) -> bool {
    binding(app).is_some_and(|b| b["state"].as_str() == Some("bound"))
}

fn layer_group(app: &App, tk: &Tk, layer: &mut Vec<El>, backends: &[Backend], l: Layer) -> El {
    let id = l.id();
    let rows = model::for_layer(backends, l);
    let list = app.read("ui.backends.settings.list");
    let fallbacks = app.settings.prefs.explorer_fallbacks_allowed
        && model::public_fallbacks(backends, model::bootstrap_mode(list));
    let explorer = if l == Layer::Lightning {
        None
    } else {
        rows.iter().find_map(|b| model::explorer_base(b))
    };
    let links = match l {
        Layer::Lightning => t("settings:networkLayer.readOnly"),
        _ => match explorer {
            Some(base) => tr(
                "settings:networkLayer.explorerLinks",
                &[("host", &model::host_label(&base))],
            ),
            None if fallbacks => tr(
                "settings:networkLayer.publicLinks",
                &[(
                    "host",
                    if l == Layer::Bitcoin {
                        "mempool.bitcoin-austria.at"
                    } else {
                        "Liquid Network"
                    },
                )],
            ),
            None => t("settings:networkLayer.noPublicLinks"),
        },
    };
    let anchor = match l {
        Layer::Bitcoin => "bitcoinBackends",
        Layer::Lightning => "lightningNodes",
        Layer::Liquid => "liquidBackends",
    };
    let type_id = match l {
        Layer::Bitcoin => "bitcoin",
        Layer::Lightning => "lnd",
        Layer::Liquid => "liquid",
    };
    // Spelled out while the list is empty; next to a backend a "+" says enough.
    let add_label = t(&format!("settings:networkLayer.{id}.add"));
    let add_key = format!("set-add-{id}");
    let add = if rows.is_empty() {
        button(
            tk,
            add_key,
            Variant::Outline,
            Size::Sm,
            None,
            &add_label,
            true,
        )
    } else {
        crate::ui::icon_button(tk, &add_key, &crate::icons::PLUS, &add_label)
    }
    .on_press(move |a: &mut App| super::backend::open_add(a, Some(type_id)));
    let mut g = group()
        .anchor(anchor)
        .title(t(&format!("settings:networkLayer.{id}.heading")))
        .action(add)
        .footer(links);
    if rows.is_empty() {
        g = g.row(para(
            tk,
            t(&format!("settings:networkLayer.{id}.empty")),
            tk.muted_fg,
        ));
    } else {
        for b in rows {
            // The managed node is more than an endpoint: it leads, as its own card.
            if b.id == "kassiber-core" && crate::onboarding::node::attached(app) {
                let edit = b.clone();
                g = g.lead(crate::onboarding::node::managed::attached_card(
                    app,
                    tk,
                    layer,
                    backend_name(tk, b),
                    crate::onboarding::node::managed::Tail {
                        glyph: &crate::icons::PENCIL,
                        key: format!("set-edit-{}", b.id),
                        label: tr("settings:networkLayer.editAria", &[("name", &b.label())]),
                        press: std::rc::Rc::new(move |a| super::backend::open_edit(a, &edit)),
                    },
                ));
            } else {
                g = g.row(backend_row(app, tk, b));
            }
        }
    }
    g.build(app, tk)
}

/// The backend's name, with the Standard badge on the default one.
fn backend_name(tk: &Tk, b: &Backend) -> El {
    let mut name = row()
        .w_full()
        .min_w(0.0)
        .gap(tk.r(0.5))
        .center_y()
        .child(text(b.label()).font(tk.tsm(500.0)).color(tk.fg).truncate());
    if b.is_default {
        name = name.child(
            text(t("settings:networkLayer.default"))
                .font(tk.txs(500.0))
                .color(tk.muted_fg)
                .px(tk.r(0.375))
                .py(tk.r(0.0625))
                .radius(tk.r(0.25))
                .border(1.0, tk.border),
        );
    }
    name
}

fn backend_edit(tk: &Tk, b: &Backend) -> El {
    let edit = b.clone();
    crate::ui::icon_button(
        tk,
        &format!("set-edit-{}", b.id),
        &crate::icons::PENCIL,
        &tr("settings:networkLayer.editAria", &[("name", &b.label())]),
    )
    .on_press(move |a: &mut App| super::backend::open_edit(a, &edit))
}

/// `BackendLayerRow`: name (with a Standard badge), what it is and who runs it, the endpoint,
/// and one pencil that opens it. Setting the default and deleting live on the edit page.
fn backend_row(app: &App, tk: &Tk, b: &Backend) -> El {
    let trust = model::backend_trust(b);
    let mut parts: Vec<String> = vec![model::protocol_label(b).to_owned(), trust.label.clone()];
    if b.silent_payments == Some(true) {
        parts.push(t("settings:networkLayer.silentPayments"));
    }
    let mut left = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(tk.r(0.125))
        .child(backend_name(tk, b))
        .child(
            text(parts.join(" · "))
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .wrap_anywhere()
                .help(trust.note.clone()),
        )
        .child(
            text(b.url.clone())
                .font(tk.txs(400.0).mono())
                .color(tk.muted_fg)
                .truncate_middle(),
        );
    if model::is_coreln_commando(b) {
        left = left.child(
            text(format!(
                "{} {}",
                t("settings:networkLayer.commandoUnsupported"),
                t("settings:backendModal.corelnCommandoHint")
            ))
            .font(tk.tsm(400.0))
            .color(amber(tk))
            .wrap()
            .role("alert"),
        );
    }
    if !b.on {
        left = left.child(
            text(t("settings:networkLayer.noEndpoint"))
                .font(tk.tsm(400.0))
                .color(amber(tk)),
        );
    }
    if let Some(control) = crate::core_status::status(app, tk, &b.id) {
        left = left.child(control.pt(tk.r(0.5)));
    }
    row()
        .w_full()
        .py(tk.r(0.875))
        .gap(tk.r(1.0))
        .child(left)
        .child(backend_edit(tk, b))
}

// ---- Book network ----

fn book_network(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let bn = &app.settings.bn;
    let b = binding(app);
    let bound = b.is_some_and(|b| b["state"].as_str() == Some("bound"));
    let inv = inventory(app);
    let mut g = group().anchor("bookNetwork");
    let binding_loading = app.settings.is_busy("settings.binding") && b.is_none();
    let inv_loading = app.settings.is_busy("settings.inventory") && inv.is_none();
    if binding_loading || inv_loading {
        g = g.row(para(tk, t("common:state.loading"), tk.muted_fg));
    }
    if b.is_none() && !app.settings.is_busy("settings.binding") && app.settings.loaded.is_some() {
        g = g.row(srow(
            app,
            tk,
            t("settings:bookNetwork.loadError"),
            None,
            vec![
                button(
                    tk,
                    "set-bn-retry",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("common:actions.retry"),
                    true,
                )
                .on_press(|a: &mut App| load(a)),
            ],
        ));
    }
    if let Some(b) = b.filter(|_| bound) {
        let env = b["environment"]
            .as_str()
            .or(b["environment_id"].as_str())
            .unwrap_or("main");
        g = g.row(srow(
            app,
            tk,
            t("settings:bookNetwork.title"),
            desc(tk, t("settings:bookNetwork.immutable")),
            vec![
                text(t(&format!("settings:bookNetwork.environments.{env}")))
                    .font(tk.tsm(400.0))
                    .color(tk.fg),
            ],
        ));
    } else if let Some(inv) = inv {
        let current = bn.env.as_deref().or_else(|| network_choice(inv));
        let env_sel = select(
            app,
            tk,
            layer,
            "set-bn-env",
            &t("settings:bookNetwork.title"),
            current.unwrap_or(""),
            ENVIRONMENTS
                .iter()
                .map(|&e| {
                    let name = t(&format!("settings:bookNetwork.environments.{e}"));
                    let label = if bn.env.is_none() && current == Some(e) {
                        let key = if e == "main" {
                            "settings:bookNetwork.default"
                        } else {
                            "settings:bookNetwork.detected"
                        };
                        tr(key, &[("environment", &name)])
                    } else {
                        name
                    };
                    opt(e, label)
                })
                .collect(),
            true,
            Some(&t("settings:bookNetwork.review")),
            choose_environment,
        );
        g = g.row(srow(
            app,
            tk,
            t("settings:bookNetwork.title"),
            None,
            vec![env_sel],
        ));
    }
    // Picking a network checks the book; only the confirmation below it binds, for good.
    if let (Some(inv), Some(env)) = (inv.filter(|_| !bound), bn.env.as_deref()) {
        if env == "regtest" {
            let field = input(
                tk,
                &bn.instance,
                "set-bn-instance",
                &t("settings:bookNetwork.instance"),
                "",
                false,
                true,
                tk.r(2.0),
                true,
                |a: &mut App| &mut a.settings.bn.instance,
            )
            .w(tk.r(18.0));
            let newb = button(
                tk,
                "set-bn-new-instance",
                Variant::Outline,
                Size::Sm,
                None,
                &t("settings:bookNetwork.newInstance"),
                true,
            )
            .on_press(|a: &mut App| a.settings.bn.instance = TextEdit::new(model::uuid_v4()));
            g = g.row(srow(
                app,
                tk,
                t("settings:bookNetwork.instance"),
                None,
                vec![field, newb],
            ));
        }
        let und = undeclared(inv);
        if !und.is_empty() {
            let env_label = t(&format!("settings:bookNetwork.environments.{env}"));
            let d = desc(
                tk,
                tc(
                    "settings:bookNetwork.declareAll.description",
                    und.len(),
                    &[("environment", &env_label)],
                ),
            );
            let sw = switch(
                tk,
                "set-bn-declare",
                bn.declare_all,
                &t("settings:bookNetwork.declareAll.label"),
                true,
                |a, v| {
                    a.settings.bn.declare_all = v;
                    review(a);
                },
            );
            g = g.row(srow(
                app,
                tk,
                t("settings:bookNetwork.declareAll.label"),
                d,
                vec![sw],
            ));
        }
        let plan = current_plan(app);
        if let Some(p) = plan {
            for blocker in p["blockers"].as_array().into_iter().flatten() {
                let code = blocker["code"].as_str().unwrap_or("");
                let label = blocker["wallet_id"]
                    .as_str()
                    .and_then(|id| {
                        inv["wallets"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .find(|w| w["wallet_id"].as_str() == Some(id))
                    })
                    .and_then(|w| w["label"].as_str())
                    .unwrap_or("");
                g = g.row(para(
                    tk,
                    format!(
                        "{} {label}",
                        t(&format!("settings:bookNetwork.blockers.{code}"))
                    ),
                    tk.destructive,
                ));
            }
        }
        let can_apply = plan.is_some_and(|p| p["can_apply"].as_bool() == Some(true));
        let busy =
            app.settings.is_busy("settings.bn_plan") || app.settings.is_busy("settings.bn_bind");
        let mut actions = vec![
            button(
                tk,
                "set-bn-cancel",
                Variant::Ghost,
                Size::Sm,
                None,
                &t("common:actions.cancel"),
                !busy,
            )
            .press_if(!busy, |a| {
                let bn = &mut a.settings.bn;
                bn.env = None;
                bn.plan = None;
                bn.error = None;
                bn.declare_all = false;
            }),
        ];
        if can_apply {
            actions.push(
                button(
                    tk,
                    "set-bn-bind",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("settings:bookNetwork.bind"),
                    !busy,
                )
                .press_if(!busy, |a| {
                    a.settings.bn.error = None;
                    let plan_id =
                        current_plan(a).and_then(|p| p["plan_id"].as_str().map(str::to_owned));
                    if let Some(id) = plan_id {
                        let mut r = recipe(a);
                        r["plan_id"] = json!(id);
                        send(a, "ui.networks.bind", r, "settings.bn_bind");
                    }
                }),
            );
        } else if plan.is_none() {
            // A regtest instance still to name, a book that changed since, or a failed check.
            let ready = !busy && (env != "regtest" || !bn.instance.text.trim().is_empty());
            actions.push(
                button(
                    tk,
                    "set-bn-preview",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("settings:bookNetwork.preview"),
                    ready,
                )
                .press_if(ready, review),
            );
        }
        let env_name = t(&format!("settings:bookNetwork.environments.{env}"));
        g = g.row(srow(
            app,
            tk,
            tr(
                "settings:bookNetwork.confirmTitle",
                &[("environment", &env_name)],
            ),
            desc(tk, t("settings:bookNetwork.confirmHelp")),
            actions,
        ));
    }
    if let Some(e) = &bn.error {
        g = g.row(
            col()
                .w_full()
                .py(tk.r(0.875))
                .child(error_line(tk, e.clone())),
        );
    }
    g.build(app, tk)
}

/// Check the chosen network against the book's own records; nothing is contacted or changed.
fn review(app: &mut App) {
    app.settings.bn.error = None;
    app.settings.bn.plan = None;
    let r = recipe(app);
    send(app, "ui.networks.plan", r, "settings.bn_plan");
}

fn choose_environment(app: &mut App, env: &str) {
    app.settings.bn.env = Some(env.to_owned());
    app.settings.bn.error = None;
    app.settings.bn.plan = None;
    // A regtest book also needs its instance; the row under the selector asks for it.
    if env != "regtest" || !app.settings.bn.instance.text.trim().is_empty() {
        review(app);
    }
}

/// The confirmation as it shows once the check passed (a scene: nothing is sent).
pub fn preview_choice(app: &mut App, env: &str) {
    app.settings.bn.env = Some(env.to_owned());
    let Some(inv) = inventory(app).cloned() else {
        return;
    };
    let mut plan = recipe(app);
    plan["profile_id"] = inv["profile_id"].clone();
    plan["inventory_digest"] = inv["inventory_digest"].clone();
    plan["can_apply"] = json!(true);
    app.settings.bn.plan = Some(plan);
}

/// Each connection's recorded network, folded behind one expander row.
fn connection_networks(app: &App, tk: &Tk, inv: &Value) -> Option<El> {
    let wallets = inv["wallets"].as_array().filter(|w| !w.is_empty())?;
    let rows = wallets
        .iter()
        .map(|w| {
            let envs = w["environments"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            let envs = if envs.is_empty() {
                t("settings:bookNetwork.unknown")
            } else {
                envs
            };
            srow(
                app,
                tk,
                w["label"].as_str().unwrap_or("").to_owned(),
                desc(tk, envs),
                vec![],
            )
            .px(tk.r(1.0))
        })
        .collect();
    Some(disclosure(
        app,
        tk,
        "set-bn-wallets",
        summary_title(
            tk,
            tc("settings:bookNetwork.connectionsList", wallets.len(), &[]),
        ),
        false,
        rows,
        None,
    ))
}

fn partition_args(app: &App) -> Value {
    let env = environment(app);
    let selected = &app.settings.bn.part_selected;
    let declared: Vec<String> = if app.settings.bn.declare_all {
        inventory(app).map(undeclared).unwrap_or_default()
    } else {
        vec![]
    };
    json!({
        "environment": env,
        "chain_instance_id": if env == "regtest" { json!(app.settings.bn.instance.text) } else { Value::Null },
        "wallet_ids": selected,
        "declared_wallet_ids": declared.into_iter().filter(|id| selected.contains(id)).collect::<Vec<_>>(),
    })
}

fn partition_key(app: &App, inv: &Value) -> String {
    json!([
        inv["profile_id"],
        inv["inventory_digest"],
        partition_args(app)
    ])
    .to_string()
}

/// `NetworkPartitionSettings`.
fn partition(app: &App, tk: &Tk, inv: &Value) -> El {
    let bn = &app.settings.bn;
    let mut rows: Vec<El> = vec![para(
        tk,
        t("settings:bookNetwork.partition.help"),
        tk.muted_fg,
    )];
    for w in inv["wallets"].as_array().into_iter().flatten() {
        let id = w["wallet_id"].as_str().unwrap_or("").to_owned();
        let label = w["label"].as_str().unwrap_or("").to_owned();
        let on = bn.part_selected.contains(&id);
        let sw = switch(
            tk,
            format!("set-split-{id}"),
            on,
            &label,
            true,
            move |a, v| {
                if v {
                    if !a.settings.bn.part_selected.contains(&id) {
                        a.settings.bn.part_selected.push(id.clone());
                    }
                } else {
                    a.settings.bn.part_selected.retain(|x| x != &id);
                }
            },
        );
        rows.push(srow(app, tk, label, None, vec![sw]));
    }
    let key = partition_key(app, inv);
    let plan_busy = app.settings.is_busy("settings.part_plan");
    let can_preview = !bn.part_selected.is_empty() && !plan_busy;
    rows.push(
        row().w_full().py(tk.r(0.875)).justify_end().child(
            button(
                tk,
                "set-split-preview",
                Variant::Outline,
                Size::Sm,
                None,
                &t("settings:bookNetwork.preview"),
                can_preview,
            )
            .press_if(can_preview, |a| {
                a.settings.bn.part_error = None;
                a.settings.bn.part_saved = false;
                let inv = inventory(a).cloned();
                if let Some(inv) = inv {
                    a.settings.bn.part_key_sent = Some(partition_key(a, &inv));
                    let args = partition_args(a);
                    send(a, "ui.networks.partition_plan", args, "settings.part_plan");
                }
            }),
        ),
    );
    let current = bn
        .part_preview
        .as_ref()
        .filter(|(k, p)| {
            *k == key
                && p["profile_id"] == inv["profile_id"]
                && p["inventory_digest"] == inv["inventory_digest"]
        })
        .map(|(_, p)| p);
    if let Some(p) = current {
        let wallets = inv["wallets"].as_array().cloned().unwrap_or_default();
        for blocker in p["blockers"].as_array().into_iter().flatten() {
            let code = blocker["code"].as_str().unwrap_or("");
            let ids: Vec<String> = blocker["wallet_ids"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_else(|| {
                    blocker["wallet_id"]
                        .as_str()
                        .map(|s| vec![s.to_owned()])
                        .unwrap_or_default()
                });
            let names = ids
                .iter()
                .filter_map(|id| {
                    wallets
                        .iter()
                        .find(|w| w["wallet_id"].as_str() == Some(id))
                        .and_then(|w| w["label"].as_str())
                })
                .collect::<Vec<_>>()
                .join(", ");
            rows.push(para(
                tk,
                format!(
                    "{} {names}",
                    t(&format!("settings:bookNetwork.partition.blockers.{code}"))
                ),
                tk.destructive,
            ));
        }
        if p["can_apply"].as_bool() == Some(true) {
            rows.push(para(
                tk,
                tr(
                    "settings:bookNetwork.partition.counts",
                    &[
                        (
                            "wallets",
                            &p["counts"]["wallets"].as_u64().unwrap_or(0).to_string(),
                        ),
                        (
                            "transactions",
                            &p["counts"]["transactions"]
                                .as_u64()
                                .unwrap_or(0)
                                .to_string(),
                        ),
                    ],
                ),
                tk.fg,
            ));
            rows.push(srow(
                app,
                tk,
                t("settings:bookNetwork.partition.passphrase"),
                None,
                vec![
                    input(
                        tk,
                        &bn.part_pass,
                        "set-split-pass",
                        &t("settings:bookNetwork.partition.passphrase"),
                        "",
                        true,
                        true,
                        tk.r(2.0),
                        false,
                        |a: &mut App| &mut a.settings.bn.part_pass,
                    )
                    .w(tk.r(12.0)),
                ],
            ));
            rows.push(srow(
                app,
                tk,
                t("settings:bookNetwork.partition.confirmPassphrase"),
                None,
                vec![
                    input(
                        tk,
                        &bn.part_confirm,
                        "set-split-confirm",
                        &t("settings:bookNetwork.partition.confirmPassphrase"),
                        "",
                        true,
                        true,
                        tk.r(2.0),
                        false,
                        |a: &mut App| &mut a.settings.bn.part_confirm,
                    )
                    .w(tk.r(12.0)),
                ],
            ));
            // The destination field, and the desktop's native Save dialog that fills it
            // (`saveFile({ defaultPath: "network-partition.kassiber" })`).
            let pick = button(
                tk,
                "set-split-dest-pick",
                Variant::Outline,
                Size::Sm,
                None,
                &t("common:actions.save"),
                true,
            )
            .on_press(|_a: &mut App, tx: &mut rune::Tx| {
                let opts = rune::FileDialogOptions {
                    file_name: Some("network-partition.kassiber".into()),
                    ..Default::default()
                };
                tx.save_file(opts, |a: &mut App, result, _tx: &mut rune::Tx| {
                    if let Ok(Some(path)) = result {
                        a.settings.bn.part_dest =
                            TextEdit::new(path.to_string_lossy().into_owned());
                    }
                });
            });
            rows.push(srow(
                app,
                tk,
                t("settings:bookNetwork.partition.destination"),
                None,
                vec![
                    input(
                        tk,
                        &bn.part_dest,
                        "set-split-dest",
                        &t("settings:bookNetwork.partition.destination"),
                        "",
                        false,
                        true,
                        tk.r(2.0),
                        true,
                        |a: &mut App| &mut a.settings.bn.part_dest,
                    )
                    .w(tk.r(18.0)),
                    pick,
                ],
            ));
            let ok = bn.part_pass.text.chars().count() >= 12
                && bn.part_pass.text == bn.part_confirm.text
                && !bn.part_dest.text.is_empty()
                && !app.settings.is_busy("settings.part_export");
            let plan_id = p["plan_id"].as_str().unwrap_or("").to_owned();
            rows.push(
                row().w_full().py(tk.r(0.875)).justify_end().child(
                    button(
                        tk,
                        "set-split-export",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &t("settings:bookNetwork.partition.export"),
                        ok,
                    )
                    .press_if(ok, move |a| {
                        a.settings.bn.part_error = None;
                        a.settings.bn.part_saved = false;
                        let mut args = partition_args(a);
                        args["plan_id"] = json!(plan_id);
                        let dest = a.settings.bn.part_dest.text.clone();
                        args["file_path"] = json!(dest);
                        args["backup_passphrase"] = json!(a.settings.bn.part_pass.text);
                        if send(
                            a,
                            "ui.networks.partition_export",
                            args,
                            "settings.part_export",
                        ) {
                            a.settings.bn.part_exports.push_back(dest);
                        }
                    }),
                ),
            );
        }
    }
    if let Some(e) = &bn.part_error {
        rows.push(
            col()
                .w_full()
                .py(tk.r(0.875))
                .child(error_line(tk, e.clone())),
        );
    }
    if bn.part_saved {
        rows.push(para(tk, t("settings:bookNetwork.partition.saved"), tk.fg).role("status"));
        if !bn.part_saved_actions.is_empty() {
            rows.push(
                crate::toastopen::links(tk, &bn.part_saved_actions, |a| {
                    format!("set-split-{}", a.id)
                })
                .pb(tk.r(0.75)),
            );
        }
    }
    disclosure(
        app,
        tk,
        "set-partition",
        summary_title(tk, t("settings:bookNetwork.partition.title")),
        false,
        rows,
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mainnet_is_the_default_without_overriding_book_evidence() {
        let choice = |state: &str, environments: &[&str]| {
            network_choice(&json!({"state":state,"environments":environments})).map(str::to_owned)
        };
        assert_eq!(choice("unbound", &[]).as_deref(), Some("main"));
        for env in ENVIRONMENTS {
            assert_eq!(choice("unbound", &[env]).as_deref(), Some(env));
        }
        assert_eq!(choice("mixed", &["main", "test"]), None);
        assert_eq!(choice("conflicted", &[]), None);
    }

    #[test]
    fn picking_a_network_checks_the_book_and_never_binds_it() {
        let mut a = crate::app::tests::quiet_app();
        for (kind, data) in [
            (
                "ui.networks.binding",
                json!({"state":"unbound","profile_id":"p"}),
            ),
            (
                "ui.networks.inventory",
                json!({"state":"unbound","profile_id":"p","inventory_digest":"d","wallets":[]}),
            ),
        ] {
            a.reads.insert(kind.into(), crate::scene_reply(data, None));
        }
        let kinds = |a: &App| a.sent.iter().map(|s| s.0.clone()).collect::<Vec<_>>();
        // A regtest book still has to name its instance.
        choose_environment(&mut a, "regtest");
        assert!(kinds(&a).iter().all(|k| k != "ui.networks.plan"));
        choose_environment(&mut a, "signet");
        let (kind, args) = a.sent.last().unwrap();
        assert_eq!(kind, "ui.networks.plan");
        assert_eq!(args["environment"], "signet");
        assert!(kinds(&a).iter().all(|k| k != "ui.networks.bind"));
        // Another choice drops the check of the first, so its confirmation cannot be pressed.
        preview_choice(&mut a, "signet");
        assert!(current_plan(&a).is_some());
        choose_environment(&mut a, "main");
        assert!(current_plan(&a).is_none());
    }
}
