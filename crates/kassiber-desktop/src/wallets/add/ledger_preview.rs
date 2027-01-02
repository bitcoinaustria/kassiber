//! components/kb/GenericLedgerPreview.tsx: the read-only preview of a generic-ledger import in
//! the Add connection dialog.
//!
//! On a chosen file it reads `ui.wallets.ledger_preview` (`{filename, source_bytes_base64}`, a
//! local parse: nothing is persisted, nothing leaves the machine) and shows what would import:
//! the "N of M rows ready" badge, an error-count badge, the recognised columns, up to five
//! normalised rows (date, type, amount, value; amounts blurred by the privacy modes), and the
//! first three row-numbered problems. A file whose columns are not the template's opens the
//! column matcher (`wallets::columns`) in the dialog's place. `blocks_submit` is the web's `onBlockSubmitChange` value: the dialog's import button stays
//! disabled until the preview is confident, error-free and has rows.

use std::collections::VecDeque;

use rune::{Color, El, col, el, row, text};
use serde_json::{Value, json};

use crate::app::{App, Reply};
use crate::i18n::{Lang, lang, t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::{ic, sensitive};
use crate::wallets::columns::Source as Table;

/// The file the preview reads (`GenericLedgerPreviewSource`).
#[derive(Clone, Debug)]
pub struct Source {
    pub filename: String,
    pub bytes_base64: String,
    /// False for a browser-picked file the daemon cannot read by path: previewable, not importable.
    pub importable: bool,
}

#[derive(Default)]
pub struct State {
    pub source: Option<Source>,
    /// Bumped on every new source; a reply for an older one is dropped (the query key changed).
    generation: u64,
    /// Generations of the requests in flight, in send order.
    in_flight: VecDeque<u64>,
    pub data: Option<Value>,
    pub error: Option<String>,
}

impl State {
    fn fetching(&self) -> bool {
        self.in_flight.contains(&self.generation)
    }
}

/// The dialog opens afresh: previews still out keep their entries and the counter its count,
/// so their answers are dropped instead of taken for the next file's.
pub fn restart(old: State) -> State {
    State {
        generation: old.generation,
        in_flight: old.in_flight,
        ..State::default()
    }
}

/// Stores `source` and starts its preview read (None clears it).
pub fn set_source(app: &mut App, source: Option<Source>) {
    let st = &mut app.wallets.add.ledger;
    st.generation += 1;
    st.data = None;
    st.error = None;
    st.source = source.clone();
    // A new file asks its own fee question.
    app.wallets.add.form.amount_includes_fee = None;
    let Some(src) = source else { return };
    let generation = st.generation;
    let args = json!({"filename": src.filename, "source_bytes_base64": src.bytes_base64});
    if app
        .send("ui.wallets.ledger_preview", args, "wallets.ledger.preview")
        .is_some()
    {
        app.wallets.add.ledger.in_flight.push_back(generation);
    }
}

/// `blocksSubmit`: not importable, still reading, failed, no data, unrecognised columns, any
/// row error, or nothing mapped.
pub fn blocks_submit(app: &App) -> bool {
    let st = &app.wallets.add.ledger;
    let Some(src) = &st.source else { return false };
    let Some(d) = st.data.as_ref() else {
        return true;
    };
    !src.importable
        || st.fetching()
        || st.error.is_some()
        || d.get("confident").and_then(Value::as_bool) == Some(false)
        || num(d, "errors") > 0.0
        || num(d, "mapped") <= 0.0
}

/// Sends with a fee in the previewed file: it must say whether their amounts include it.
pub fn sends_with_fee(app: &App) -> bool {
    app.wallets
        .add
        .ledger
        .data
        .as_ref()
        .is_some_and(|d| num(d, "sends_with_fee") > 0.0)
}

/// The import waits for the user's answer to the fee question.
pub fn needs_fee_answer(app: &App) -> bool {
    sends_with_fee(app) && app.wallets.add.form.amount_includes_fee.is_none()
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    if tag != "wallets.ledger.preview" {
        return;
    }
    let st = &mut app.wallets.add.ledger;
    let Some(generation) = st.in_flight.pop_front() else {
        return;
    };
    if generation != st.generation {
        return;
    }
    match &r.error {
        Some(e) => {
            st.error = Some(e.clone());
            st.data = None;
        }
        None => {
            st.error = None;
            st.data = Some(r.data.clone());
        }
    }
    if r.error.is_none() && r.data["confident"] == false {
        match_columns(app);
    }
}

/// Another table than the template: its columns are matched on their own page, for the wallet
/// the dialog was opened for.
fn match_columns(app: &mut App) {
    let source = app.wallets.add.ledger.source.as_ref();
    let Some(source) = source
        .filter(|s| s.importable)
        .map(|s| Table::File(s.filename.clone()))
    else {
        return;
    };
    if !app.ov.add_open || super::submitting(app) {
        return;
    }
    let wallet = super::history_target(app).and_then(|w| Some(w["id"].as_str()?.to_owned()));
    super::close(app);
    crate::wallets::columns::open(app, source, wallet);
}

/// Headless runs: wait for the preview read.
pub fn prime(app: &mut App) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while app.wallets.add.ledger.fetching() && std::time::Instant::now() < deadline {
        app.pump();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn num(v: &Value, k: &str) -> f64 {
    v.get(k).and_then(Value::as_f64).unwrap_or(0.0)
}

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str).filter(|x| !x.is_empty())
}

/// `formatUiNumber(num, {maximumFractionDigits: 8})`: en `1,234.015`, de-AT `1 234,015`.
fn format_number(v: f64, lang: Lang) -> String {
    let s = format!("{:.8}", v.abs());
    let (int, frac) = s.split_once('.').unwrap_or((&s, ""));
    let frac = frac.trim_end_matches('0');
    let (group, dec) = match lang {
        Lang::En => (',', '.'),
        Lang::De => ('\u{a0}', ','),
        Lang::DeDe => ('.', ','),
        Lang::DeCh => ('’', '.'),
    };
    let mut g = String::new();
    // de-AT groups plain numbers only from five digits (`1234`, `12 345`).
    let min = if lang == Lang::De { 5 } else { 4 };
    for (i, ch) in int.chars().enumerate() {
        if int.len() >= min && i > 0 && (int.len() - i) % 3 == 0 {
            g.push(group);
        }
        g.push(ch);
    }
    let sign = if v < 0.0 && (int != "0" || !frac.is_empty()) {
        "-"
    } else {
        ""
    };
    if frac.is_empty() {
        format!("{sign}{g}")
    } else {
        format!("{sign}{g}{dec}{frac}")
    }
}

/// `formatAssetAmount`: a number with its asset (BTC when absent), or the raw text.
fn format_asset_amount(value: Option<&str>, asset: Option<&str>, lang: Lang) -> String {
    let Some(v) = value else { return String::new() };
    match v.trim().parse::<f64>() {
        Ok(n) if n.is_finite() => format!("{} {}", format_number(n, lang), asset.unwrap_or("BTC")),
        _ => v.to_owned(),
    }
}

/// `formatDate`: `{year: numeric, month: short, day: numeric}` in the UI locale, or the raw text.
fn format_date(iso: Option<&str>) -> String {
    let Some(v) = iso else { return String::new() };
    match crate::format::Day::parse(v) {
        Some(d) => d.long_ui(),
        None => v.to_owned(),
    }
}

/// A status label: destructive ink on a destructive fill, else muted (`crate::ui::tag`).
fn badge(tk: &Tk, label: String, fill: Color, _ink: Color) -> El {
    let ink = if fill == tk.muted {
        tk.muted_fg
    } else {
        tk.destructive
    };
    crate::ui::tag(tk, ink, None, label)
}

pub fn view(app: &App, tk: &Tk) -> Option<El> {
    let st = &app.wallets.add.ledger;
    st.source.as_ref()?;
    let fetching = st.fetching();
    if fetching && st.data.is_none() {
        // `flex items-center gap-2 rounded-md border border-dashed px-3 py-2 text-xs`.
        return Some(
            row()
                .key("ledger-preview-loading")
                .w_full()
                .px(tk.r(0.75))
                .py(tk.r(0.5))
                .gap(tk.r(0.5))
                .center_y()
                .radius(tk.r(0.375))
                .border(1.0, tk.border)
                .border_layout()
                .busy(true)
                .child(crate::ui::loading(tk.r(1.0), tk.muted_fg).a11y_hidden())
                .child(
                    text(t("connections:add.genericLedger.preview.loading"))
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg),
                ),
        );
    }
    if let Some(e) = &st.error {
        let msg = if e.trim().is_empty() {
            t("connections:add.genericLedger.preview.failed")
        } else {
            e.clone()
        };
        return Some(
            row()
                .key("ledger-preview-error")
                .w_full()
                .px(tk.r(0.75))
                .py(tk.r(0.5))
                .gap(tk.r(0.5))
                .center_y()
                .radius(tk.r(0.375))
                .border(1.0, tk.destructive.alpha(0.4))
                .border_layout()
                .fill(tk.destructive.alpha(0.05))
                .role("alert")
                .child(ic(&I::TRIANGLE_ALERT, tk.r(1.0), tk.destructive).a11y_hidden())
                .child(
                    text(msg)
                        .font(tk.txs(400.0))
                        .color(tk.destructive)
                        .wrap()
                        .grow(1.0)
                        .min_w(0.0),
                ),
        );
    }
    let d = st.data.as_ref()?;
    if d.get("confident").and_then(Value::as_bool) == Some(false) {
        let unit = d["asset_column_unmapped"] == true;
        // `border-amber-500/40 bg-amber-500/5 text-amber-700 dark:text-amber-400`.
        let amber = rune::color::hex("#f59e0b").expect("hex");
        let ink = rune::color::hex(if tk.dark { "#fbbf24" } else { "#b45309" }).expect("hex");
        return Some(
            col()
                .key("ledger-preview-unrecognized")
                .w_full()
                .px(tk.r(0.75))
                .py(tk.r(0.5))
                .gap(tk.r(0.25))
                .radius(tk.r(0.375))
                .border(1.0, amber.alpha(0.4))
                .border_layout()
                .fill(amber.alpha(0.05))
                .child(
                    row()
                        .gap(tk.r(0.5))
                        .center_y()
                        .child(ic(&I::TRIANGLE_ALERT, tk.r(1.0), ink).a11y_hidden())
                        .child(
                            text(t(if unit {
                                "connections:add.genericLedger.preview.unitRequired"
                            } else {
                                "connections:add.genericLedger.preview.notRecognized"
                            }))
                            .font(tk.txs(500.0))
                            .color(ink)
                            .wrap()
                            .min_w(0.0)
                            .grow(1.0),
                        ),
                )
                .child(
                    text(t(if unit {
                        "connections:add.genericLedger.preview.unitRequiredHint"
                    } else {
                        "connections:add.genericLedger.preview.notRecognizedHint"
                    }))
                    .font(tk.txs(400.0))
                    .color(ink)
                    .wrap()
                    .w_full(),
                ),
        );
    }
    let lang = lang();
    let hidden = app.prefs.hide_sensitive();
    let mapped = num(d, "mapped") as usize;
    let rows_read = num(d, "rows_read") as usize;
    let errors = num(d, "errors") as usize;
    let mut badges = row()
        .w_full()
        .flex_wrap()
        .gap(tk.r(0.5))
        .center_y()
        .child(badge(
            tk,
            tr(
                "connections:add.genericLedger.preview.ready",
                &[
                    ("mapped", &mapped.to_string()),
                    ("rows", &rows_read.to_string()),
                ],
            ),
            tk.muted,
            tk.fg,
        ));
    if errors > 0 {
        let fill = if tk.dark {
            tk.destructive.alpha(0.6)
        } else {
            tk.destructive
        };
        badges = badges.child(badge(
            tk,
            tc(
                "connections:add.genericLedger.preview.errorCount",
                errors,
                &[],
            ),
            fill,
            Color::WHITE,
        ));
    }
    let mut out = col()
        .key("ledger-preview")
        .w_full()
        .px(tk.r(0.75))
        .py(tk.r(0.5))
        .gap(tk.r(0.5))
        .radius(tk.r(0.375))
        .border(1.0, tk.border)
        .border_layout()
        .child(badges);
    let detected: Vec<&str> = d
        .get("detected")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|e| e.get("column").and_then(Value::as_str))
                .collect()
        })
        .unwrap_or_default();
    if !detected.is_empty() {
        out = out.child(
            text(tr(
                "connections:add.genericLedger.preview.detected",
                &[("columns", &detected.join(", "))],
            ))
            .font(tk.txs(400.0))
            .color(tk.muted_fg)
            .wrap()
            .w_full(),
        );
    }
    let rows: Vec<&Value> = d
        .get("preview")
        .and_then(Value::as_array)
        .map(|a| a.iter().take(5).collect())
        .unwrap_or_default();
    if !rows.is_empty() {
        out = out.child(table(tk, &rows, lang, hidden));
    }
    let problems: Vec<&Value> = d
        .get("problems")
        .and_then(Value::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    if !problems.is_empty() {
        let mut list = col().w_full().gap(tk.r(0.125)).role("list");
        for p in problems.iter().take(3) {
            let row_no = p
                .get("row")
                .map(|r| {
                    r.as_f64()
                        .map(|n| (n as i64).to_string())
                        .unwrap_or_else(|| r.to_string())
                })
                .unwrap_or_default();
            let message = s(p, "message").unwrap_or("");
            list = list.child(
                text(tr(
                    "connections:add.genericLedger.preview.problemRow",
                    &[("row", &row_no), ("message", message)],
                ))
                .font(tk.txs(400.0))
                .color(tk.destructive)
                .wrap()
                .w_full()
                .role("listitem"),
            );
        }
        if problems.len() > 3 {
            list = list.child(
                text(tc(
                    "connections:add.genericLedger.preview.more",
                    problems.len() - 3,
                    &[],
                ))
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .role("listitem"),
            );
        }
        out = out.child(list);
    }
    Some(out)
}

/// The rows table (`ScrollArea max-h-44` around a shadcn `Table`, every cell `text-xs`).
fn table(tk: &Tk, rows: &[&Value], lang: Lang, hidden: bool) -> El {
    // Auto table layout: each column takes a share roughly in proportion to its content.
    const SHARE: [f32; 4] = [1.15, 0.8, 1.25, 0.9];
    let head_cell = |label: String, i: usize, right: bool| {
        let mut c = row()
            .grow(SHARE[i])
            .min_w(0.0)
            .h(tk.r(2.5))
            .px(tk.r(0.5))
            .center_y()
            .role("columnheader");
        if right {
            c = c.justify_end();
        }
        c.child(text(label).font(tk.txs(500.0)).color(tk.fg))
    };
    let head = row()
        .w_full()
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
        .border_layout()
        .role("row")
        .child(head_cell(
            t("connections:add.genericLedger.preview.colDate"),
            0,
            false,
        ))
        .child(head_cell(
            t("connections:add.genericLedger.preview.colKind"),
            1,
            false,
        ))
        .child(head_cell(
            t("connections:add.genericLedger.preview.colAmount"),
            2,
            true,
        ))
        .child(head_cell(
            t("connections:add.genericLedger.preview.colValue"),
            3,
            true,
        ));
    let cell = |i: usize, right: bool, content: El| {
        let mut c = row()
            .grow(SHARE[i])
            .min_w(0.0)
            .padding(tk.r(0.5))
            .center_y()
            .role("cell");
        if right {
            c = c.justify_end();
        }
        c.child(content)
    };
    let mut body = col().w_full().role("rowgroup");
    let n = rows.len();
    for (idx, r) in rows.iter().enumerate() {
        let kind = s(r, "kind")
            .or_else(|| s(r, "direction"))
            .unwrap_or("")
            .to_owned();
        let amount = format_asset_amount(s(r, "amount"), s(r, "asset"), lang);
        let value = match s(r, "fiat_value") {
            Some(v) => match s(r, "fiat_currency") {
                Some(c) => format!("{v} {c}"),
                None => v.to_owned(),
            },
            None => String::new(),
        };
        let mut line = row()
            .key(format!("ledger-preview-row-{idx}"))
            .w_full()
            .hover(tk.muted.alpha(0.5))
            .role("row")
            .child(cell(
                0,
                false,
                text(format_date(s(r, "occurred_at")))
                    .font(tk.txs(400.0))
                    .color(tk.fg)
                    .truncate(),
            ))
            .child(cell(
                1,
                false,
                text(kind).font(tk.txs(400.0)).color(tk.muted_fg).truncate(),
            ))
            .child(cell(
                2,
                true,
                sensitive(amount, tk.txs(400.0).mono(), tk.fg, hidden).truncate(),
            ))
            .child(cell(
                3,
                true,
                if value.is_empty() {
                    el()
                } else {
                    sensitive(value, tk.txs(400.0), tk.muted_fg, hidden).truncate()
                },
            ));
        if idx + 1 < n {
            line = line
                .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
                .border_layout();
        }
        body = body.child(line);
    }
    col()
        .key("ledger-preview-table")
        .w_full()
        .max_h(tk.r(11.0))
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(col().w_full().role("table").child(head).child(body))
}
