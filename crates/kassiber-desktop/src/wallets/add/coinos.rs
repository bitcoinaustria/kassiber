//! The one Coinos setup in Add connection (docs/reference/coinos.md#desktop-setup), mirroring
//! BTCPay's guide → check → plan → create: the user pastes a read-only token, picks a coinos v3
//! history export, or both; the daemon recognizes each and plans the wallets.
//!
//! Contract with the dialog (`wallets::add`):
//! - `reset` when the setup step opens; it asks for the local guide (`key_guide`, no egress).
//! - `panel` draws it with the dialog's `footer` (sync after create).
//! - `submit` returns the `ui.connections.coinos.create` args once the plan matches the inputs.
//! - `created` turns the create reply into the saved wallets to refresh and the toast.
//!
//! Check (`ui.connections.coinos.discover`) contacts Coinos only when a token is pasted, and
//! only from its button. Tags `"wallets.coinos.…"`.

use rune::{Cx, El, TextEdit, Tx, col, row, text};
use serde_json::{Map, Value, json};

use super::btcpay::form::{self, input, setup_field, xs};
use super::btcpay::model::Tone;
use super::exchange::{SetupRead, cancel_setup, model::ErrorInfo};
use super::submit::SyncTarget;
use crate::app::{App, Reply, ToastTone};
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button, button_busy};
use crate::ui::{field_error, ic};

const DOCS: &str = "https://coinos.io/docs";

#[derive(Default)]
pub struct State {
    pub token: TextEdit,
    pub file: TextEdit,
    pub savings_key: TextEdit,
    /// The guide's docs page (`key_guide`), until it answers the public one.
    pub docs_url: Option<String>,
    /// The last plan and the inputs (token, file) it was made for.
    pub plan: Option<(Value, (String, String))>,
    pub error: Option<ErrorInfo>,
    /// The check in flight and the inputs it was sent for. A reset drops the ticket, so a
    /// closed form's answer reaches nobody and a reopened form can check at once.
    check: Option<SetupRead<(String, String)>>,
    pub show_errors: bool,
    pub link_error: Option<String>,
}

fn st(app: &App) -> &State {
    &app.wallets.add.coinos
}

fn stm(app: &mut App) -> &mut State {
    &mut app.wallets.add.coinos
}

fn inputs(s: &State) -> (String, String) {
    (
        s.token.text.trim().to_owned(),
        s.file.text.trim().to_owned(),
    )
}

/// The plan, when it was made for the current inputs.
fn plan(s: &State) -> Option<&Value> {
    s.plan
        .as_ref()
        .filter(|(_, at)| *at == inputs(s))
        .map(|(p, _)| p)
}

fn inputs_changed(app: &mut App) {
    let s = stm(app);
    s.error = None;
    s.plan = None;
    if let Some(check) = s.check.take()
        && !check.inputs.0.is_empty()
    {
        cancel_setup(app, &check.id);
    }
}

pub(super) fn clear(app: &mut App) {
    inputs_changed(app);
    *stm(app) = State::default();
}

pub fn reset(app: &mut App) {
    clear(app);
    // Local: the guide names the server's docs page; nothing leaves the machine.
    app.send(
        "ui.connections.coinos.key_guide",
        json!({}),
        "wallets.coinos.guide",
    );
}

fn args(inputs: &(String, String)) -> Map<String, Value> {
    let mut args = Map::new();
    if !inputs.0.is_empty() {
        args.insert("token".into(), json!(inputs.0));
    }
    if !inputs.1.is_empty() {
        args.insert("file".into(), json!(inputs.1));
    }
    args
}

fn run_check(a: &mut App) {
    let at = inputs(st(a));
    if (at.0.is_empty() && at.1.is_empty()) || st(a).check.is_some() {
        return;
    }
    let (id, ticket) = a.send_independent(
        "ui.connections.coinos.discover",
        Value::Object(args(&at)),
        "wallets.coinos.discover",
    );
    let s = stm(a);
    s.error = None;
    s.plan = None;
    s.check = Some(SetupRead {
        id,
        ticket,
        inputs: at,
    });
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    match tag {
        "wallets.coinos.guide" => {
            stm(app).docs_url = r.data["docs_url"].as_str().map(str::to_owned);
        }
        "wallets.coinos.discover" => {
            if !st(app)
                .check
                .as_ref()
                .is_some_and(|check| check.ticket.answers(app))
            {
                return;
            }
            let s = stm(app);
            let Some(SetupRead { inputs: at, .. }) = s.check.take() else {
                return;
            };
            match &r.error {
                None => s.plan = Some((r.data.clone(), at)),
                Some(m) => {
                    s.plan = None;
                    s.error = Some(ErrorInfo::from_reply(&r.error_detail, Some(m)));
                }
            }
        }
        _ => {}
    }
}

pub fn submit(app: &mut App, sync: bool) -> Result<Value, String> {
    stm(app).show_errors = true;
    let s = st(app);
    let at = inputs(s);
    if at.0.is_empty() && at.1.is_empty() {
        return Err(t("connections:coinos.issue.empty"));
    }
    let Some(plan) = plan(s) else {
        return Err(t("connections:coinos.issue.checkFirst"));
    };
    let mut args = args(&at);
    // The create refuses an export that changed since Check planned it.
    if let Some(token) = plan["file"]["preview_token"].as_str() {
        args.insert("preview_token".into(), json!(token));
    }
    let key = s.savings_key.text.trim();
    let mut labels = Map::new();
    for w in plan["wallets"].as_array().into_iter().flatten() {
        let role = w["role"].as_str().unwrap_or_default();
        if role != "savings" || !key.is_empty() {
            labels.insert(role.into(), w["label"].clone());
        }
    }
    if !key.is_empty() {
        args.insert("savings_key".into(), json!(key));
    }
    args.insert("labels".into(), Value::Object(labels));
    args.insert("sync".into(), json!(sync));
    Ok(Value::Object(args))
}

pub(super) fn account(data: &Value) -> Option<&Value> {
    data["wallets"]
        .as_array()
        .and_then(|wallets| wallets.iter().find(|wallet| wallet["role"] == "coinos"))
}

/// Resolve the refresh list only against the same save receipt. A name can
/// already have changed hands while the account's first read was pending.
fn refresh_targets(data: &Value) -> Option<Vec<SyncTarget>> {
    let wallets = data["wallets"].as_array()?;
    let mut targets = Vec::new();
    for name in data["refresh"].as_array()? {
        let label = name.as_str()?;
        let mut matches = wallets.iter().filter(|w| w["label"] == label);
        let wallet = matches.next()?;
        let id = wallet["id"].as_str()?;
        if matches.next().is_some()
            || !matches!(wallet["role"].as_str(), Some("coinosv3" | "savings"))
            || id.trim().is_empty()
            || wallets.iter().filter(|w| w["id"] == id).count() != 1
            || targets
                .iter()
                .any(|t| matches!(t, SyncTarget::Saved { id: previous, .. } if previous == id))
        {
            return None;
        }
        targets.push(SyncTarget::Saved {
            id: id.into(),
            label: label.into(),
        });
    }
    Some(targets)
}

pub(super) fn created(
    data: &Value,
    sync_after: bool,
) -> (Vec<SyncTarget>, String, String, ToastTone) {
    let n = data["wallets"].as_array().map_or(0, Vec::len);
    let mut body = tc("connections:coinos.added.body", n, &[]);
    let mut tone = ToastTone::Success;
    let label = account(data)
        .and_then(|wallet| wallet["label"].as_str())
        .unwrap_or("Coinos");
    if data["sync_error"].is_object() {
        let info = ErrorInfo::from_reply(&data["sync_error"], None);
        let message = super::exchange::error_text("Coinos", &info);
        body = format!(
            "{body} {}",
            tr(
                "connections:coinos.added.syncFailed",
                &[("message", &message), ("label", label)]
            )
        );
        tone = ToastTone::Warning;
    } else if data["sync"].is_object() {
        body = format!(
            "{body} {}",
            crate::wallets::reimport::toast_body(label, &data["sync"])
        );
    }
    let refresh = if sync_after {
        refresh_targets(data).unwrap_or_else(|| {
            tone = ToastTone::Warning;
            body.push(' ');
            body.push_str(&t("connections:coinos.added.refreshSkipped"));
            Vec::new()
        })
    } else {
        Vec::new()
    };
    (refresh, t("connections:coinos.added.title"), body, tone)
}

fn set_file(a: &mut App, path: String) {
    inputs_changed(a);
    stm(a).file = TextEdit::new(&path);
}

// ---- view ---------------------------------------------------------------------------------

fn steps(tk: &Tk, title: String, keys: &[&str]) -> El {
    let mut c = col()
        .min_w(0.0)
        .gap(tk.r(0.25))
        .child(text(title).font(tk.txs(500.0)).color(tk.fg));
    for (i, key) in keys.iter().enumerate() {
        let body = xs(tk, t(key), tk.muted_fg);
        c = c.child(form::list_item(tk, &format!("{}.", i + 1), body));
    }
    c
}

fn guide(app: &App, tk: &Tk) -> El {
    let s = st(app);
    let url = s.docs_url.clone().unwrap_or_else(|| DOCS.to_owned());
    let mut c = col()
        .w_full()
        .padding(tk.r(0.75))
        .gap(tk.r(0.75))
        .radius(tk.r(0.375))
        .border(1.0, tk.border)
        .border_layout()
        .fill(tk.muted.alpha(0.3))
        .role("region")
        .label(t("connections:coinos.guide.title"))
        .child(
            row()
                .gap(tk.r(0.5))
                .center_y()
                .child(ic(&I::KEY_ROUND, tk.r(1.0), tk.fg))
                .child(
                    text(t("connections:coinos.guide.title"))
                        .font(tk.tsm(500.0))
                        .color(tk.fg)
                        .role("heading"),
                ),
        )
        .child(steps(
            tk,
            t("connections:coinos.guide.tokenTitle"),
            &[
                "connections:coinos.guide.token1",
                "connections:coinos.guide.token2",
                "connections:coinos.guide.token3",
            ],
        ))
        .child(
            row().child(
                button(
                    tk,
                    "coinos-docs-page",
                    Variant::Link,
                    Size::Xs,
                    Some(&I::EXTERNAL_LINK),
                    &t("connections:coinos.guide.open"),
                    true,
                )
                .on_press(move |a: &mut App, tx: &mut Tx| {
                    stm(a).link_error = tx.open_url(&url).err().map(|e| format!("{e:?}"));
                }),
            ),
        )
        .child(steps(
            tk,
            t("connections:coinos.guide.exportTitle"),
            &[
                "connections:coinos.guide.export1",
                "connections:coinos.guide.export2",
            ],
        ));
    if let Some(e) = &s.link_error {
        c = c.child(field_error(tk, e.clone(), false));
    }
    c
}

fn plan_view(app: &App, tk: &Tk, plan: &Value) -> El {
    let n = |v: &Value| v.as_u64().unwrap_or(0) as usize;
    let mut c = col()
        .key("coinos-plan")
        .w_full()
        .gap(tk.r(0.75))
        .role("status");
    let mut lines: Vec<String> = Vec::new();
    if plan["account"].is_object() {
        let a = &plan["account"];
        lines.push(tc("connections:coinos.plan.account", n(&a["rows"]), &[]));
        if let Some(p) = a["skipped"]["unconfirmed_payments"]
            .as_u64()
            .filter(|p| *p > 0)
        {
            lines.push(tc("connections:coinos.plan.unconfirmed", p as usize, &[]));
        }
    }
    if plan["file"].is_object() {
        let f = &plan["file"];
        lines.push(tc("connections:coinos.plan.file", n(&f["rows"]), &[]));
        for (key, count) in [("held", &f["held"]), ("savingsRows", &f["savings_rows"])] {
            if n(count) > 0 {
                lines.push(tc(&format!("connections:coinos.plan.{key}"), n(count), &[]));
            }
        }
    }
    let wallets: Vec<String> = plan["wallets"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|w| {
            let label = w["label"].as_str().unwrap_or_default();
            match w["optional"].as_bool() {
                Some(true) => tr("connections:coinos.plan.optional", &[("label", label)]),
                _ => label.to_owned(),
            }
        })
        .collect();
    lines.push(tr(
        "connections:coinos.plan.creates",
        &[("list", &wallets.join(", "))],
    ));
    if super::st(app).form.sync_after
        && (plan["file"].is_object() || !st(app).savings_key.text.trim().is_empty())
    {
        lines.push(t("connections:coinos.plan.resume"));
    }
    c = c.child(form::notice_with(
        tk,
        Tone::Good,
        lines
            .into_iter()
            .map(|l| xs(tk, l, form::tone_colors(tk, Tone::Good).2))
            .collect(),
    ));
    c = c.child(setup_field(
        tk,
        &t("connections:coinos.field.savingsKey"),
        input(
            tk,
            "coinos-savings-key",
            &st(app).savings_key,
            |a: &mut App| &mut a.wallets.add.coinos.savings_key,
            &t("connections:coinos.field.savingsKey"),
            Some("zpub…"),
            false,
            |_| {},
        ),
        None,
        Some(t("connections:coinos.field.savingsHelper")),
    ));
    let others = plan["counterparts"].as_array().cloned().unwrap_or_default();
    if !others.is_empty() {
        let mut list = col()
            .w_full()
            .gap(tk.r(0.25))
            .role("list")
            .label(t("connections:coinos.counterparts.title"))
            .child(xs(
                tk,
                tc("connections:coinos.counterparts.body", others.len(), &[]),
                tk.fg,
            ));
        for o in others.iter().take(8) {
            let txid = o["txid"].as_str().unwrap_or_default();
            let short = format!(
                "{}…{}",
                &txid[..txid.len().min(10)],
                &txid[txid.len().saturating_sub(6)..]
            );
            let key = if o["direction"] == "inbound" {
                "from"
            } else {
                "to"
            };
            let line = tr(
                &format!("connections:coinos.counterparts.{key}"),
                &[
                    ("txid", &short),
                    ("amount", o["amount"].as_str().unwrap_or_default()),
                    ("network", o["network"].as_str().unwrap_or_default()),
                ],
            );
            list = list.child(form::list_item(tk, "•", xs(tk, line, tk.muted_fg)));
        }
        // A v3 board, offboard or exit is usually the Savings side: the key field explains it.
        let savings_side = others.iter().any(|o| o["source"] == "coinosv3");
        if savings_side && st(app).savings_key.text.trim().is_empty() {
            list = list.child(xs(tk, t("connections:coinos.counterparts.savings"), tk.fg));
        }
        c = c.child(form::notice_with(tk, Tone::Warning, vec![list]));
    }
    c
}

/// The Coinos setup panel.
pub fn panel(app: &App, _cx: &mut Cx<App>, tk: &Tk, browse: El, footer: El) -> El {
    let s = st(app);
    let at = inputs(s);
    let pending = s.check.is_some();
    let empty = at.0.is_empty() && at.1.is_empty();
    let mut check = button_busy(
        tk,
        "coinos-check",
        Variant::Outline,
        Size::Sm,
        pending,
        None,
        &t(if pending {
            "connections:coinos.check.pending"
        } else {
            "connections:coinos.check.button"
        }),
        !empty && !pending,
    );
    if !empty && !pending {
        check = check.on_press(run_check);
    }
    let file_row = row()
        .w_full()
        .gap(tk.r(0.5))
        .child(col().grow(1.0).min_w(0.0).child(input(
            tk,
            "coinos-file",
            &s.file,
            |a: &mut App| &mut a.wallets.add.coinos.file,
            &t("connections:coinos.field.file"),
            None,
            false,
            inputs_changed,
        )))
        .child(browse);
    let mut out = col()
        .key("coinos-setup")
        .w_full()
        .min_w(0.0)
        .gap(tk.r(1.0))
        .child(xs(tk, t("connections:coinos.intro"), tk.muted_fg))
        .child(guide(app, tk))
        .child(setup_field(
            tk,
            &t("connections:coinos.field.token"),
            input(
                tk,
                "coinos-token",
                &s.token,
                |a: &mut App| &mut a.wallets.add.coinos.token,
                &t("connections:coinos.field.token"),
                None,
                true,
                inputs_changed,
            ),
            None,
            Some(t("connections:coinos.field.tokenHelper")),
        ))
        .child(setup_field(
            tk,
            &t("connections:coinos.field.file"),
            file_row,
            None,
            Some(t("connections:coinos.field.fileHelper")),
        ))
        .child(xs(tk, t("connections:coinos.check.explain"), tk.muted_fg))
        .child(row().child(check))
        .children(super::exchange::setup_progress(
            app,
            tk,
            s.check.as_ref().map(|read| read.id.as_str()),
        ));
    if let Some(e) = &s.error {
        out = out.child(super::exchange::error_notice(tk, "Coinos", e));
    }
    match plan(s) {
        Some(p) => out = out.child(plan_view(app, tk, p)),
        None if s.show_errors => {
            let key = if empty { "empty" } else { "checkFirst" };
            out = out.child(field_error(
                tk,
                t(&format!("connections:coinos.issue.{key}")),
                false,
            ));
        }
        None => {}
    }
    out.child(footer)
}

/// The export picker's answer.
pub fn pick(a: &mut App, path: String) {
    set_file(a, path);
}

fn scene_open(a: &mut App) {
    crate::wallets::add::open(a, Some("coinos"));
    crate::wallets::common::settle(a);
}

/// SYNTHETIC: a checked token and export (no server is contacted).
fn with_plan(a: &mut App) {
    let s = stm(a);
    s.token = TextEdit::new("synthetic.not-a.token");
    s.file = TextEdit::new("/tmp/coinos-history-2026-01-15.csv");
    let plan = json!({
        "account": {"read_only": true, "rows": 17, "skipped": {"unconfirmed_payments": 1}},
        "file": {"rows": 11, "held": 1, "savings_rows": 5, "skipped": {"savings": 5, "pending": 1}},
        "wallets": [
            {"role": "coinos", "kind": "coinos", "label": "Coinos"},
            {"role": "coinosv3", "kind": "coinosv3", "label": "coinos v3 Spending"},
            {"role": "savings", "kind": "descriptor", "label": "coinos Savings", "optional": true},
        ],
        "counterparts": [
            {"txid": "732991d33620ad1c475e394ec183356a9d4a1b5326aa153ba9b4780140ec6318", "network": "bitcoin", "direction": "outbound", "occurred_at": "2026-01-11T10:00:00Z", "amount": "0.0002", "source": "coinosv3"},
            {"txid": "3333333333333333333333333333333333333333333333333333333333333333", "network": "liquid", "direction": "inbound", "occurred_at": "2026-01-12T10:00:00Z", "amount": "0.0005", "source": "coinos"},
        ],
        "prompts": [],
    });
    s.plan = Some((plan, inputs(s)));
}

pub const SCENES: &[crate::app::Scene] = &[
    ("wallets-add-coinos", scene_open),
    // Submitted as it opens: the empty-input line (validation only; nothing is sent).
    ("wallets-add-coinos-errors", |a| {
        scene_open(a);
        stm(a).show_errors = true;
    }),
    ("wallets-add-coinos-plan", |a| {
        scene_open(a);
        with_plan(a);
    }),
    ("wallets-add-coinos-plan-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_open(a);
        with_plan(a);
    }),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// The create sends the plan's labels, the Savings label only with a key, and the answer
    /// to sync after create.
    #[test]
    fn submit_needs_a_plan_for_the_current_inputs() {
        let mut app = crate::app::tests::quiet_app();
        assert!(submit(&mut app, false).is_err());
        stm(&mut app).file = TextEdit::new("/tmp/coinos-history.csv");
        assert!(submit(&mut app, false).is_err());
        let plan = json!({"file": {"rows": 1, "preview_token": "tok"}, "wallets": [
            {"role": "coinosv3", "kind": "coinosv3", "label": "coinos v3 Spending"},
            {"role": "savings", "kind": "descriptor", "label": "coinos Savings", "optional": true},
        ]});
        stm(&mut app).plan = Some((plan, inputs(st(&app))));
        let args = submit(&mut app, true).unwrap();
        assert_eq!(
            args,
            json!({"file": "/tmp/coinos-history.csv", "preview_token": "tok", "labels": {"coinosv3": "coinos v3 Spending"}, "sync": true})
        );
        stm(&mut app).savings_key = TextEdit::new(" zpub6r ");
        let args = submit(&mut app, false).unwrap();
        assert_eq!(args["savings_key"], "zpub6r");
        assert_eq!(args["labels"]["savings"], "coinos Savings");
        // Another file since the check: check again.
        stm(&mut app).file = TextEdit::new("/tmp/other.csv");
        assert!(submit(&mut app, false).is_err());
    }

    #[test]
    fn a_failed_account_sync_keeps_the_file_refresh_and_names_the_saved_account() {
        let result = json!({
            "wallets":[{"role":"coinosv3", "id":"file", "label":"Earlier"}, {"role":"coinos","label":"Shop"}],
            "refresh":["Earlier"],
            "sync_error":{"code":"rate_limited","message":"provider diagnostic","details":{"retry_after_seconds":12}}
        });
        let (refresh, _, body, tone) = created(&result, true);
        assert_eq!(
            refresh,
            [SyncTarget::Saved {
                id: "file".into(),
                label: "Earlier".into()
            }]
        );
        assert_eq!(tone, ToastTone::Warning);
        assert!(body.contains("Shop") && body.contains("12"));
        assert!(!body.contains("provider diagnostic"));
    }

    #[test]
    fn follow_ups_require_consent_and_an_unambiguous_saved_file_or_savings_wallet() {
        let mut data = json!({
            "wallets":[{"role":"coinosv3","label":"Spending","id":"file"},
                       {"role":"coinos","label":"Shop","id":"account"}],
            "refresh":["Spending"]
        });
        let (targets, _, _, tone) = created(&data, false);
        assert!(targets.is_empty());
        assert_eq!(tone, ToastTone::Success);
        for refresh in [
            json!(["Shop"]),
            json!(["Unknown"]),
            json!(["Spending", "Spending"]),
        ] {
            data["refresh"] = refresh;
            assert!(refresh_targets(&data).is_none());
        }
        data["refresh"] = json!(["Spending"]);
        for id in [Value::Null, json!(" "), json!("account")] {
            data["wallets"][0]["id"] = id;
            let (targets, _, _, tone) = created(&data, true);
            assert!(targets.is_empty());
            assert_eq!(tone, ToastTone::Warning);
        }
        data["wallets"][0]["id"] = json!("file");
        data["wallets"][1]["label"] = json!("Spending");
        assert!(refresh_targets(&data).is_none());
    }

    #[test]
    fn closing_setup_releases_the_token_and_its_discovery_ticket() {
        use crate::app::tests::{answer, drop_answers, quiet_app};
        let mut app = quiet_app();
        super::super::open(&mut app, Some("coinos"));
        stm(&mut app).token = TextEdit::new("earlier");
        run_check(&mut app);
        let id = app
            .pending
            .iter()
            .find(|(_, (tag, _, _))| *tag == "wallets.coinos.discover")
            .unwrap()
            .0
            .clone();
        super::super::close(&mut app);
        assert!(st(&app).check.is_none() && st(&app).token.text.is_empty());
        assert!(
            app.sent
                .iter()
                .any(|(kind, args)| kind == "ui.connections.exchange.cancel"
                    && args["target_request_id"] == id
                    && args.get("token").is_none())
        );
        drop_answers(&mut app);
        answer(
            &mut app,
            &id,
            "ui.connections.coinos.discover",
            json!({"wallets": []}),
        );
        app.pump();
        assert!(st(&app).plan.is_none());
        assert!(app.read("ui.connections.coinos.discover").is_none());
    }

    /// Opening the setup asks only the local guide; Check is the one request that may leave
    /// the machine, and only from its press.
    #[test]
    fn opening_the_setup_sends_only_the_local_guide() {
        let mut app = crate::app::tests::quiet_app();
        reset(&mut app);
        let kinds: Vec<&str> = app.sent.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(kinds, ["ui.connections.coinos.key_guide"]);
    }
}
