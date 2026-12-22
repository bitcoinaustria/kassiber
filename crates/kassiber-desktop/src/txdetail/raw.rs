//! The raw bytes of the shown Bitcoin transaction, decoded field by field.
//!
//! Nothing is read until the section is expanded. The daemon owns the bytes
//! and their meaning (`ui.transactions.raw`); this view colours, explains,
//! copies and saves them. Closing the section, changing the transaction or
//! hiding amounts drops the reply.
use super::Open;
use crate::{
    app::{App, Reply, Ticket, ToastTone},
    i18n::{t, tr},
    icons as I,
    new_export::{SaveError, write_new},
    theme::Tk,
    ui::{
        self,
        button::{Size, Variant, button, icon_button},
    },
};
use rune::{El, Tx, col, row, text};
use serde_json::{Value, json};
use std::ops::Range;

pub(super) const TAG: &str = "txd.raw";
const KIND: &str = "ui.transactions.raw";
/// Hex characters per page. Bounds text layout for a transaction with
/// thousands of outputs; copy and save always use all of it.
const PAGE: usize = 2048;

pub(super) struct State {
    row: String,
    generation: u64,
    /// This expansion: a late reply or a native picker must not act on another.
    serial: u64,
    pending: Option<Ticket>,
    error: Option<&'static str>,
    shown: Option<Preview>,
}

struct Preview {
    txid: String,
    hex: String,
    own_server: bool,
    fields: Vec<Field>,
    page: usize,
    selected: Option<usize>,
}

struct Field {
    bytes: Range<usize>,
    kind: String,
    part: Option<(Part, usize)>,
    item: Option<u64>,
    value: Value,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Input,
    Output,
    Witness,
}

impl Field {
    /// Ranges must follow each other without a gap, or the reply is unusable.
    fn read(raw: &Value, at: usize) -> Option<Field> {
        let start = raw["at"].as_u64()? as usize;
        let len = raw["len"].as_u64().filter(|n| *n > 0)? as usize;
        let part = match raw["part"].as_str() {
            None => None,
            Some(part) => Some((
                match part {
                    "input" => Part::Input,
                    "output" => Part::Output,
                    "witness" => Part::Witness,
                    _ => return None,
                },
                raw["index"].as_u64()? as usize,
            )),
        };
        (start == at).then_some(Field {
            bytes: start..start.checked_add(len)?,
            kind: raw["kind"].as_str()?.to_owned(),
            part,
            item: raw["item"].as_u64(),
            value: raw["value"].clone(),
        })
    }

    fn color(&self, tk: &Tk) -> rune::Color {
        if self.kind.ends_with("_length") || self.kind == "marker" {
            return tk.muted_fg;
        }
        if matches!(
            self.kind.as_str(),
            "flag" | "previous_index" | "sighash" | "witness_count"
        ) {
            return tk.fg;
        }
        match self.part {
            None => tk.kb_accent_text,
            Some((Part::Input, _)) => tk.sky.text,
            Some((Part::Output, _)) => tk.good.text,
            Some((Part::Witness, _)) => tk.warn.text,
        }
    }

    /// An input and its witness belong together, as do an output's fields.
    fn related(&self, other: &Field) -> bool {
        match (self.part, other.part) {
            (Some((a, i)), Some((b, j))) => i == j && (a == Part::Output) == (b == Part::Output),
            _ => self.bytes == other.bytes,
        }
    }

    fn value(&self) -> String {
        let number = |n: u64| match usize::try_from(n) {
            Ok(n) => crate::format::count_in(n, crate::i18n::lang()),
            Err(_) => n.to_string(),
        };
        match (&self.value, self.value.as_u64()) {
            (_, Some(n)) if self.kind.ends_with("_length") => format!("{n} B"),
            (_, Some(n)) if self.kind == "amount_sat" => format!("{} sat", number(n)),
            (Value::String(v), _) => v.clone(),
            (Value::Null, _) => String::new(),
            (v, _) => v.to_string(),
        }
    }

    fn describe(&self) -> String {
        let mut label = match self.part {
            None => String::new(),
            Some((part, i)) => {
                let name = if part == Part::Output {
                    "transactions:raw.output"
                } else {
                    "transactions:raw.input"
                };
                format!("{} #{i} · ", t(name))
            }
        };
        label.push_str(&t(&format!("transactions:raw.fields.{}", self.kind)));
        if let Some(item) = self.item {
            label.push_str(&format!(" #{item}"));
        }
        let value = self.value();
        if !value.is_empty() {
            label.push_str(if value.len() >= 40 { "\n" } else { " · " });
            label.push_str(&value);
        }
        let start = self.bytes.start;
        let place = if self.bytes.len() == 1 {
            tr("transactions:raw.byte", &[("at", &start.to_string())])
        } else {
            tr(
                "transactions:raw.bytes",
                &[
                    ("from", &start.to_string()),
                    ("to", &(self.bytes.end - 1).to_string()),
                    ("count", &self.bytes.len().to_string()),
                ],
            )
        };
        format!("{label}\n{place}")
    }
}

impl Preview {
    fn read(data: &Value) -> Option<Preview> {
        let hex = data["hex"].as_str()?;
        if hex.is_empty() || !hex.len().is_multiple_of(2) || !hex.is_ascii() {
            return None;
        }
        let mut fields = Vec::new();
        let mut at = 0;
        for raw in data["fields"].as_array()? {
            let field = Field::read(raw, at)?;
            at = field.bytes.end;
            fields.push(field);
        }
        (at * 2 == hex.len()).then(|| Preview {
            txid: data["txid"].as_str().unwrap_or_default().to_owned(),
            hex: hex.to_owned(),
            own_server: data["source"] == "wallet_electrum",
            fields,
            page: 0,
            selected: None,
        })
    }

    fn pages(&self) -> usize {
        self.hex.len().div_ceil(PAGE)
    }
}

/// An on-chain Bitcoin row. A Lightning payment hash looks like a txid.
fn target(app: &App, o: &Open) -> Option<String> {
    if o.tab != super::Tab::Details || !o.visible_in_book(app) {
        return None;
    }
    let r = o.record.as_ref()?;
    let txid = r["externalId"].as_str()?;
    (r["asset"] == "BTC"
        && r["chain"] == "bitcoin"
        && r["paymentMethod"] != "Lightning"
        && txid.len() == 64
        && txid.bytes().all(|b| b.is_ascii_hexdigit()))
    .then(|| o.id().map(str::to_owned))
    .flatten()
}

fn current<'a>(app: &App, o: &'a Open) -> Option<&'a State> {
    o.raw.as_ref().filter(|s| {
        s.generation == app.book_generation && target(app, o).as_deref() == Some(s.row.as_str())
    })
}

/// Drops bytes whose transaction, book or privacy state is no longer shown.
/// A parked tab keeps none either; its section opens again on request.
pub(crate) fn poll(app: &mut App) -> bool {
    for parked in app.detail.tabs.iter_mut().filter_map(|t| t.parked.as_mut()) {
        parked.raw = None;
    }
    let Some(o) = app.detail.open.as_deref() else {
        return false;
    };
    if o.raw.is_none() || current(app, o).is_some() {
        return false;
    }
    app.detail.open.as_mut().unwrap().raw = None;
    true
}

/// The setting that already covers the graph's lookup from the wallet's own
/// backend. The daemon checks it again, with offline mode.
fn lookup_enabled(app: &App) -> bool {
    app.graph.auto_source.is_some()
        && app.graph.auto_enabled
        && super::graph::auto::allowed_here()
        && !super::graph::sources::offline(app)
}

fn toggle(app: &mut App, panel: u64) {
    let Some(o) = app.detail.open.as_deref().filter(|o| o.serial == panel) else {
        return;
    };
    let Some(row) = target(app, o) else { return };
    if current(app, o).is_some() {
        app.detail.open.as_mut().unwrap().raw = None;
        return;
    }
    let mut args = json!({"row": row, "expected_scope": app.expected_scope()});
    if lookup_enabled(app) {
        args["lookup"] = json!("wallet_electrum");
    }
    let ticket = app.send_ticket(KIND, args, TAG);
    let generation = app.book_generation;
    app.detail.open.as_mut().unwrap().raw = Some(State {
        row,
        generation,
        serial: super::NEXT_SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        pending: Some(ticket),
        error: None,
        shown: None,
    });
}

pub(super) fn reply(app: &mut App, r: &Reply) {
    if poll(app) {
        return;
    }
    let waiting = app
        .detail
        .open
        .as_deref()
        .and_then(|o| current(app, o))
        .and_then(|s| s.pending.as_ref())
        .is_some_and(|ticket| ticket.answers(app));
    if !waiting {
        return;
    }
    let state = app.detail.open.as_mut().unwrap().raw.as_mut().unwrap();
    state.pending = None;
    let data = &r.data;
    if r.error.is_some() || r.kind != KIND {
        state.error = Some("transactions:raw.failed");
    } else if data["supported"] == false {
        state.error = Some(if data["reason"] == "electrum_failed" {
            "transactions:raw.serverFailed"
        } else {
            "transactions:raw.unavailable"
        });
    } else {
        state.shown = (data["row"] == state.row)
            .then(|| Preview::read(data))
            .flatten();
        state.error = state.shown.is_none().then_some("transactions:raw.failed");
    }
}

fn preview_mut(app: &mut App, serial: u64) -> Option<&mut Preview> {
    let o = app.detail.open.as_deref()?;
    if current(app, o)?.serial != serial {
        return None;
    }
    app.detail.open.as_mut()?.raw.as_mut()?.shown.as_mut()
}

fn save(app: &mut App, serial: u64, tx: &mut Tx) {
    let Some(p) = preview_mut(app, serial) else {
        return;
    };
    let dialog = rune::FileDialogOptions {
        file_name: Some(format!("{}.hex", p.txid)),
        ..Default::default()
    }
    .filter("Hex", &["hex", "txt"]);
    tx.save_file(dialog, move |a: &mut App, result, _| {
        let Some(p) = preview_mut(a, serial) else {
            return;
        };
        let error = match result {
            Ok(None) => return,
            Ok(Some(path)) => match write_new(&path, p.hex.as_bytes()) {
                Ok(()) => {
                    crate::toastopen::file_saved(a, &path, "txd-raw-saved");
                    return;
                }
                Err(SaveError::NotSaved(std::io::ErrorKind::AlreadyExists)) => {
                    "transactions:raw.exists"
                }
                Err(SaveError::DirectorySync) => "transactions:confirmation.syncFailed",
                Err(_) => "transactions:raw.saveFailed",
            },
            Err(_) => "transactions:raw.saveFailed",
        };
        a.toast(ToastTone::Error, &t(error), None, None);
    });
}

fn body(tk: &Tk, p: &Preview, serial: u64) -> El {
    let page = p.page;
    let start = page * PAGE;
    let end = (start + PAGE).min(p.hex.len());
    let first = p.fields.partition_point(|f| f.bytes.end * 2 <= start);
    let selected = p.selected.and_then(|i| p.fields.get(i));
    let mut spans = Vec::new();
    let mut helps = Vec::new();
    let mut bytes = text(p.hex[start..end].to_owned())
        .key("txd-raw-bytes")
        .font(tk.txs(400.).mono())
        .color(tk.fg)
        .wrap_anywhere()
        .w_full()
        .a11y_exclude(0..end - start)
        .no_wrap_ranges((0..end - start).step_by(2).map(|at| at..at + 2));
    for (i, field) in p.fields.iter().enumerate().skip(first) {
        if field.bytes.start * 2 >= end {
            break;
        }
        // A field split by the page keeps its full value and byte positions.
        let range =
            (field.bytes.start * 2).max(start) - start..(field.bytes.end * 2).min(end) - start;
        let color = field.color(tk);
        let mut span = rune::Span::new(range.start, range.end).color(color);
        if p.selected == Some(i) {
            span = span.color(tk.primary_fg).bg(tk.primary, 0.);
        } else if selected.is_some_and(|s| s.related(field)) {
            span = span.bg(color.alpha(0.13), 0.);
        }
        spans.push(span);
        let label = field.describe();
        helps.push(rune::TextHelp::new(range.clone(), &label).delay(0.15));
        bytes = bytes.link(
            rune::Link::new(range, format!("txd-raw-field-{i}"))
                .role("button")
                .label(label)
                .hover(rune::LinkPaint::new().color(tk.primary_fg).bg(tk.primary)),
        );
    }
    bytes
        .spans(spans)
        .text_helps(helps)
        .on_link(move |a: &mut App, id, _| {
            if let Some(i) = id
                .strip_prefix("txd-raw-field-")
                .and_then(|i| i.parse::<usize>().ok())
                && let Some(p) = preview_mut(a, serial)
                && p.page == page
                && i < p.fields.len()
            {
                p.selected = (p.selected != Some(i)).then_some(i);
            }
        })
}

fn pager(tk: &Tk, p: &Preview, serial: u64) -> Option<El> {
    let (page, count) = (p.page, p.pages());
    let arrow = |next: bool| {
        let to = if next { page + 1 } else { page.wrapping_sub(1) };
        let button = icon_button(
            tk,
            if next { "txd-raw-next" } else { "txd-raw-prev" },
            Variant::Ghost,
            tk.r(1.75),
            if next {
                &I::CHEVRON_RIGHT
            } else {
                &I::CHEVRON_LEFT
            },
            tk.r(1.),
            t(if next {
                "common:actions.next"
            } else {
                "common:actions.back"
            }),
        );
        if to >= count {
            return button.disabled(true);
        }
        button.on_press(move |a: &mut App| {
            if let Some(p) = preview_mut(a, serial)
                && p.page == page
            {
                p.page = to;
                p.selected = None;
            }
        })
    };
    (count > 1).then(|| {
        row()
            .center_y()
            .child(arrow(false))
            .child(
                text(format!("{} / {count}", page + 1))
                    .font(tk.txs(500.))
                    .color(tk.muted_fg),
            )
            .child(arrow(true))
    })
}

fn shown(tk: &Tk, p: &Preview, serial: u64) -> El {
    let note = |s: String| {
        text(s)
            .font(tk.txs(500.))
            .color(tk.muted_fg)
            .w_full()
            .wrap_anywhere()
    };
    let detail = p.selected.and_then(|i| p.fields.get(i));
    let actions = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.45))
        .flex_wrap()
        .child(
            button(
                tk,
                "txd-raw-copy",
                Variant::Outline,
                Size::Sm,
                Some(&I::COPY),
                &t("transactions:raw.copy"),
                true,
            )
            .on_press(move |a: &mut App, tx: &mut Tx| {
                if let Some(p) = preview_mut(a, serial) {
                    let hex = p.hex.clone();
                    crate::osleaks::clipboard::copy(a, tx, hex);
                    a.toast(
                        ToastTone::Success,
                        &t("transactions:raw.copied"),
                        None,
                        None,
                    );
                }
            }),
        )
        .child(
            button(
                tk,
                "txd-raw-save",
                Variant::Ghost,
                Size::Sm,
                Some(&I::DOWNLOAD),
                &t("transactions:raw.save"),
                true,
            )
            .on_press(move |a: &mut App, tx: &mut Tx| save(a, serial, tx)),
        )
        .children(pager(tk, p, serial));
    col()
        .w_full()
        .gap(tk.r(0.5))
        .children(
            p.own_server
                .then(|| note(t("transactions:raw.fromServer")).key("txd-raw-source")),
        )
        .child(
            col()
                .key(format!("txd-raw-view-{}", p.page))
                .w_full()
                .max_h(tk.r(9.))
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(body(tk, p, serial)),
        )
        .child(
            note(detail.map_or_else(|| t("transactions:raw.hint"), Field::describe))
                .key("txd-raw-detail"),
        )
        .child(actions)
}

pub(super) fn view(app: &App, tk: &Tk, o: &Open) -> Option<El> {
    target(app, o)?;
    let state = current(app, o);
    let panel = o.serial;
    let title = t("transactions:raw.title");
    let mut toggle = row()
        .key("txd-raw")
        .w_full()
        .min_h(tk.r(1.9))
        .center_y()
        .gap(tk.r(0.45))
        .role("button")
        .label(title.clone())
        .expanded(state.is_some())
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .focus_highlight(tk.accent)
        .hover(tk.accent)
        .radius(tk.r(0.35))
        .child(ui::ic(
            if state.is_some() {
                &I::CHEVRON_DOWN
            } else {
                &I::CHEVRON_RIGHT
            },
            tk.r(1.),
            tk.muted_fg,
        ))
        .child(text(title).font(tk.tsm(500.)).color(tk.muted_fg))
        .on_press(move |a: &mut App| toggle(a, panel));
    if state.is_none() && lookup_enabled(app) {
        toggle = toggle.help(t("transactions:raw.lookupHelp"));
    }
    let Some(state) = state else {
        return Some(toggle);
    };
    let mut section = col().w_full().gap(tk.r(0.5)).child(toggle);
    if state.pending.is_some() {
        section = section.child(ui::loading(tk.r(1.), tk.muted_fg));
    }
    if let Some(error) = state.error {
        section = section.child(
            text(t(error))
                .key("txd-raw-error")
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap()
                .w_full(),
        );
    }
    Some(section.children(state.shown.as_ref().map(|p| shown(tk, p, state.serial))))
}

/// SYNTHETIC: the section open on BIP143's published example, which the
/// core's tests compare with the daemon's own reply.
pub(super) fn scene(app: &mut App, selected: usize) {
    let mut data: Value = serde_json::from_str(include_str!("raw/example.json")).unwrap();
    let Some(o) = app.detail.open.as_deref_mut() else {
        return;
    };
    let Some(row) = o.id().map(str::to_owned) else {
        return;
    };
    data["row"] = json!(row);
    if let Some(r) = o.record.as_mut() {
        r["externalId"] = data["txid"].clone();
        r["explorerId"] = data["txid"].clone();
    }
    let mut shown = Preview::read(&data);
    if let Some(p) = &mut shown {
        p.selected = Some(selected);
    }
    o.raw = Some(State {
        row,
        generation: app.book_generation,
        serial: 0,
        pending: None,
        error: None,
        shown,
    });
}

#[cfg(test)]
mod tests;
