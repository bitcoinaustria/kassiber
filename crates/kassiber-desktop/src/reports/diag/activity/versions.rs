//! An explicitly opened, paged local view. No pairing or network request.
use super::*;
use crate::{
    app::Ticket,
    settings::{
        self,
        controls::{PressIf, desc, group, input, srow},
    },
};

const TAG: &str = "reports.diag.act.versions";
const KIND: &str = "ui.books.exchange";
#[derive(Default)]
pub(crate) struct Versions {
    pub(super) open: bool,
    settings: bool,
    pending: Option<Ticket>,
    data: Value,
    name: TextEdit,
    editing: bool,
    failed: bool,
    selected: Option<i64>,
    proof_open: bool,
    scroll_top: bool,
    directory: bool,
    directory_cursor: Option<i64>,
    directory_trail: VecDeque<Option<i64>>,
    device: Option<(i64, String)>,
    search: String,
    year: String,
    query: TextEdit,
    cursor: Option<i64>,
    trail: VecDeque<Option<i64>>,
}
fn msg(key: &str) -> String {
    t(&format!("review:versions.{key}"))
}
fn allowed(a: &App, settings: bool) -> bool {
    cfg!(feature = "pro")
        && !a.locked
        && a.prefs.experimental_sync
        && if settings {
            a.shell.settings_open && settings::current(a) == settings::SYNC
        } else {
            a.route.path() == "/activity" && a.prefs.developer_tools
        }
}
pub(crate) fn close(a: &mut App) {
    a.reports.diag.act.versions = Default::default();
}
pub(crate) fn open(a: &mut App, settings: bool) {
    if allowed(a, settings) {
        close_menu(a);
        a.reports.diag.act.versions = Versions {
            open: true,
            settings,
            ..Default::default()
        };
        load(a, None);
    }
}
fn load(a: &mut App, before: Option<i64>) {
    let st = &mut a.reports.diag.act.versions;
    if st.pending.is_some() {
        return;
    }
    if before.is_none() {
        st.trail.clear();
    }
    let mut args = if st.directory {
        json!({"action":"devices","query":st.search})
    } else {
        let mut arg = json!({"action":"history","edits":!st.settings});
        if let Some((seq, _)) = &st.device {
            arg["device"] = json!(seq);
        }
        if !st.year.is_empty() {
            arg["year"] = json!(st.year);
        }
        arg
    };
    if let Some(seq) = before {
        args[if st.directory { "after" } else { "before" }] = json!(seq);
    }
    st.scroll_top = true;
    st.cursor = before;
    st.data = Value::Null;
    request(a, args)
}

pub(crate) fn scroll(a: &mut App, tx: &mut Tx, settings: bool) {
    let st = &mut a.reports.diag.act.versions;
    if st.open && st.settings == settings && std::mem::take(&mut st.scroll_top) {
        tx.scroll_to_instant(
            if settings {
                "set-body-sync"
            } else {
                "app-main"
            },
            0.,
            0.,
        );
    }
}

fn valid_query(st: &Versions) -> bool {
    let draft = st.query.text.trim();
    if st.directory {
        draft.chars().count() <= 64
    } else {
        draft.is_empty() || draft.len() == 4 && draft.bytes().all(|v| v.is_ascii_digit())
    }
}

fn apply_filter(a: &mut App) {
    let hidden = a.prefs.hide_sensitive();
    let st = &mut a.reports.diag.act.versions;
    if st.pending.is_some() || !valid_query(st) || (st.directory && hidden) {
        return;
    }
    let q = st.query.text.trim().to_owned();
    if st.directory {
        st.search = q;
    } else {
        st.year = q;
    }
    load(a, None);
}

fn filter_bar(a: &App, tk: &Tk) -> El {
    let st = &a.reports.diag.act.versions;
    let ready = st.pending.is_none();
    let hidden = a.prefs.hide_sensitive();
    let directory = st.directory;
    let mut bar = row().w_full().center_y().gap(tk.r(0.5)).flex_wrap();
    if !hidden || directory {
        let label = if directory {
            msg("allDevices")
        } else if let Some((_, alias)) = &st.device {
            alias.clone()
        } else {
            msg("devices")
        };
        bar = bar.child(
            button(
                tk,
                "version-devices",
                Variant::Outline,
                Size::Sm,
                Some(if directory {
                    &I::CHEVRON_LEFT
                } else {
                    &I::MONITOR
                }),
                &label,
                ready,
            )
            .press_if(ready, move |a| {
                let st = &mut a.reports.diag.act.versions;
                st.directory = !directory;
                st.device = None;
                let before = if directory {
                    st.search.clear();
                    st.directory_cursor = None;
                    st.directory_trail.clear();
                    st.query = TextEdit::new(st.year.clone());
                    None
                } else {
                    st.trail = std::mem::take(&mut st.directory_trail);
                    st.query = TextEdit::new(st.search.clone());
                    st.directory_cursor.take()
                };
                load(a, before)
            }),
        );
    }
    if directory && hidden {
        return bar;
    }
    let label = msg(if directory { "deviceSearch" } else { "year" });
    let valid = valid_query(st);
    let mut filter = rune_kit::TextInput::new(&st.query)
        .label(label.clone())
        .placeholder(label)
        .height(tk.r(2.))
        .width(None)
        .text_style(tk.tsm(400.))
        .disabled(!ready)
        .on_edit(|a: &mut App| &mut a.reports.diag.act.versions.query)
        .on_submit(|a: &mut App, _: &mut Tx| apply_filter(a));
    if !st.query.text.is_empty() {
        filter = filter
            .clear_button()
            .clear_button_label(msg("reset"))
            .on_action(|a: &mut App, _| {
                a.reports.diag.act.versions.query = TextEdit::default();
                apply_filter(a);
            });
    }
    let filter = if directory {
        crate::ui::fields::search_input(tk, filter)
    } else {
        crate::ui::fields::field(tk, filter.build(&crate::ui::fields::form_kit(tk)))
    };
    bar = bar
        .child(
            filter
                .key("version-filter")
                .w(tk.r(if directory { 16. } else { 7. })),
        )
        .child(
            button(
                tk,
                "version-search",
                Variant::Ghost,
                Size::Sm,
                None,
                &msg("filter"),
                ready && valid,
            )
            .press_if(ready && valid, apply_filter),
        );
    if st.device.is_some()
        || (!directory && !st.year.is_empty())
        || (directory && !st.search.is_empty())
    {
        bar = bar.child(
            button(
                tk,
                "version-clear",
                Variant::Link,
                Size::Xs,
                None,
                &msg("reset"),
                ready,
            )
            .press_if(ready, |a| {
                let st = &mut a.reports.diag.act.versions;
                st.query = TextEdit::default();
                st.device = None;
                st.directory_cursor = None;
                st.directory_trail.clear();
                st.year.clear();
                st.search.clear();
                load(a, None)
            }),
        );
    }
    bar
}

fn directory_list(a: &App, tk: &Tk, items: &[Value]) -> El {
    let mut devices = group().row(
        text(msg("directoryHelp"))
            .font(tk.txs(400.))
            .color(tk.muted_fg)
            .wrap()
            .padding(tk.r(0.9)),
    );
    if a.prefs.hide_sensitive() {
        return devices
            .row(srow(a, tk, msg("hidden"), None, vec![]))
            .build(a, tk);
    }
    if items.is_empty() {
        devices = devices.row(srow(a, tk, msg("noResults"), None, vec![]));
    }
    for item in items {
        let Some(seq) = item["registration"].as_i64() else {
            continue;
        };
        let alias = item["alias"].as_str().unwrap_or_default().to_owned();
        let fingerprint = item["key"].as_str().unwrap_or_default();
        let entry = row()
            .key(format!("version-use-{seq}"))
            .role("button")
            .label(format!("{} · {alias} · {fingerprint}", msg("show")))
            .w_full()
            .center_y()
            .gap(tk.r(0.8))
            .px(tk.r(1.))
            .py(tk.r(0.8))
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .hover(tk.muted.alpha(0.4))
            .child(ic(&I::MONITOR, tk.r(1.), tk.muted_fg))
            .child(
                text(alias.clone())
                    .font(tk.tsm(500.))
                    .color(tk.fg)
                    .grow(1.)
                    .w(0.)
                    .min_w(0.)
                    .wrap_anywhere(),
            )
            .child(
                text(fingerprint.to_owned())
                    .font(tk.txs(400.).mono())
                    .color(tk.muted_fg),
            )
            .child(ic(&I::CHEVRON_RIGHT, tk.r(0.9), tk.muted_fg))
            .on_press(move |a: &mut App| {
                if a.prefs.hide_sensitive() {
                    return;
                }
                let st = &mut a.reports.diag.act.versions;
                if !st.directory || st.pending.is_some() {
                    return;
                }
                st.directory_cursor = st.cursor;
                st.directory_trail = std::mem::take(&mut st.trail);
                st.directory = false;
                let label = if alias.chars().count() > 22 {
                    format!("{}…", alias.chars().take(21).collect::<String>())
                } else {
                    alias.clone()
                };
                st.device = Some((seq, label));
                st.query = TextEdit::new(st.year.clone());
                load(a, None);
            });
        devices = devices.row(entry);
    }
    devices.build(a, tk)
}

fn request(a: &mut App, args: Value) {
    let st = &a.reports.diag.act.versions;
    if !st.open || st.pending.is_some() || !allowed(a, st.settings) {
        return;
    }
    let ticket = a.send_ticket(KIND, args, TAG);
    let st = &mut a.reports.diag.act.versions;
    st.pending = Some(ticket);
    st.failed = false;
    st.selected = None;
    st.proof_open = false;
}
pub(super) fn reply(a: &mut App, r: &Reply) {
    let st = &a.reports.diag.act.versions;
    if !st.pending.as_ref().is_some_and(|t| t.answers(a)) {
        return;
    }
    if !allowed(a, st.settings) {
        close(a);
        return;
    }
    let st = &mut a.reports.diag.act.versions;
    st.pending = None;
    st.failed = r.error.is_some() || r.kind != KIND || !r.data["items"].is_array();
    if !st.failed {
        st.data = r.data.clone();
        st.editing = false;
        st.name = TextEdit::default();
    }
}
#[cfg(feature = "pro")]
pub(crate) fn settings_open(a: &App) -> bool {
    let st = &a.reports.diag.act.versions;
    st.open && st.settings && allowed(a, true)
}
pub(super) fn activity_open(a: &App) -> bool {
    let st = &a.reports.diag.act.versions;
    st.open && !st.settings && allowed(a, false)
}

fn device_form(a: &App, tk: &Tk) -> El {
    let st = &a.reports.diag.act.versions;
    let mut section = group().title(msg("deviceTitle"));
    if a.prefs.hide_sensitive() {
        return section
            .row(srow(a, tk, msg("hidden"), None, vec![]))
            .build(a, tk);
    }
    if let Some(alias) = st.data["local"].as_str().filter(|_| !st.editing) {
        let ready = st.pending.is_none();
        return row()
            .w_full()
            .center_y()
            .gap(tk.r(0.55))
            .px(tk.r(0.25))
            .child(ic(&I::MONITOR, tk.r(1.), tk.muted_fg))
            .child(
                text(msg("deviceTitle"))
                    .font(tk.tsm(400.))
                    .color(tk.muted_fg),
            )
            .child(
                text(alias.to_owned())
                    .font(tk.tsm(500.))
                    .color(tk.fg)
                    .w(0.)
                    .grow(1.)
                    .wrap_anywhere(),
            )
            .child(
                button(
                    tk,
                    "version-rename",
                    Variant::Link,
                    Size::Xs,
                    Some(&I::PENCIL),
                    &msg("rename"),
                    ready,
                )
                .press_if(ready, |a| {
                    let s = &mut a.reports.diag.act.versions;
                    s.name = TextEdit::new(s.data["local"].as_str().unwrap_or_default());
                    s.editing = true;
                }),
            );
    }
    let label = msg("name");
    let value = st.name.text.trim();
    let ok = st.pending.is_none()
        && !value.is_empty()
        && value.chars().count() <= 48
        && st.data["local"] != value;
    let field = input(
        tk,
        &st.name,
        "version-name",
        &label,
        &msg("example"),
        false,
        st.pending.is_none(),
        tk.r(2.),
        false,
        |a| &mut a.reports.diag.act.versions.name,
    )
    .w(tk.r(12.));
    let action = msg(if st.editing {
        "save"
    } else if st.data["items"].as_array().is_some_and(|v| !v.is_empty()) {
        "enroll"
    } else {
        "register"
    });
    let save = button(
        tk,
        "version-save",
        Variant::Default,
        Size::Sm,
        None,
        &action,
        ok,
    )
    .press_if(ok, |a| {
        if !a.prefs.hide_sensitive() {
            let args =
                json!({"action":"register","name":a.reports.diag.act.versions.name.text.trim()});
            request(a, args)
        }
    });
    section = section.row(srow(
        a,
        tk,
        label,
        desc(tk, msg("consent")),
        vec![field, save],
    ));
    section.build(a, tk)
}

pub(crate) fn view(a: &App, tk: &Tk) -> El {
    let st = &a.reports.diag.act.versions;
    let ready = st.pending.is_none();
    let mut top = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.5))
        .child(
            button(
                tk,
                "version-back",
                Variant::Ghost,
                Size::Sm,
                Some(&I::CHEVRON_LEFT),
                &msg(if st.settings { "sync" } else { "activity" }),
                true,
            )
            .on_press(close),
        )
        .child(rune::el().grow(1.))
        .child(
            button(
                tk,
                "version-newest",
                Variant::Ghost,
                Size::Sm,
                Some(&I::REFRESH_CW),
                &msg("latest"),
                ready,
            )
            .press_if(ready, |a| load(a, None)),
        );
    if !ready {
        top = top.child(crate::ui::loading(tk.r(1.), tk.muted_fg))
    }
    let mut body = col()
        .key("version-history")
        .w_full()
        .gap(tk.r(1.))
        .child(top);
    body = body.child(filter_bar(a, tk));
    if st.failed {
        return body.child(crate::ui::error_line(tk, msg("error")));
    }
    let Some(items) = st.data["items"].as_array() else {
        return body;
    };
    if st.directory {
        body = body.child(directory_list(a, tk, items));
        if a.prefs.hide_sensitive() {
            return body;
        }
    } else {
        if st.settings && st.device.is_none() && st.year.is_empty() {
            body = body.child(device_form(a, tk))
        }
        if !st.settings {
            body = body.child(
                col()
                    .w_full()
                    .gap(tk.r(0.35))
                    .child(
                        text(msg("title"))
                            .role("heading")
                            .level(1)
                            .font(tk.tlg(600.))
                            .color(tk.fg),
                    )
                    .child(
                        text(msg("scope"))
                            .font(tk.tsm(400.))
                            .color(tk.muted_fg)
                            .wrap(),
                    ),
            );
        }
        if items.is_empty() && (st.device.is_some() || !st.year.is_empty()) {
            body = body.child(text(msg("noResults")).font(tk.tsm(400.)).color(tk.muted_fg));
        } else if items.is_empty() {
            body = body.child(
                group()
                    .row(srow(a, tk, msg("empty"), desc(tk, msg("start")), vec![]))
                    .build(a, tk),
            );
        }
        // Preserve chain order even if two devices disagree about the date.
        let now = crate::format::now_secs();
        let mut remaining = items.as_slice();
        while let Some(first) = remaining.first() {
            let day = time::local_day(first["at"].as_str());
            let count = remaining
                .iter()
                .take_while(|e| time::local_day(e["at"].as_str()) == day)
                .count();
            let (entries, rest) = remaining.split_at(count);
            let heading = day
                .map(|day| time::day_heading(day, now))
                .unwrap_or_else(|| "—".into());
            body = body.child(
                group()
                    .title(heading)
                    .rows(entries.iter().map(|e| version_row(a, tk, e)))
                    .build(a, tk),
            );
            remaining = rest;
        }
    }
    let mut nav = row().w_full().center_y().gap(tk.r(0.5)).flex_wrap();
    if !st.trail.is_empty() {
        nav = nav.child(
            button(
                tk,
                "version-newer",
                Variant::Outline,
                Size::Sm,
                Some(&I::CHEVRON_LEFT),
                &msg("previous"),
                ready,
            )
            .press_if(ready, |a| {
                let cursor = a.reports.diag.act.versions.trail.pop_back().flatten();
                load(a, cursor)
            }),
        );
    }
    if let Some(next) = st.data["next"].as_i64() {
        nav = nav.child(
            button(
                tk,
                "version-older",
                Variant::Outline,
                Size::Sm,
                None,
                &msg(if st.directory { "nextDevices" } else { "older" }),
                ready,
            )
            .press_if(ready, move |a| {
                let st = &mut a.reports.diag.act.versions;
                if st.trail.len() >= 128 {
                    st.trail.pop_front();
                }
                st.trail.push_back(st.cursor);
                load(a, Some(next))
            }),
        );
    }
    body.child(nav)
}

// Resolve the standard undo reason on the current page. Event IDs and sequence
// numbers stay internal, including when the original edit is on an older page.
fn edit_display(st: &Versions, e: &Value) -> Value {
    let mut edit = e["edit"].clone();
    if e["kind"] == "revert"
        && let Some(id) = edit["reason"]
            .as_str()
            .and_then(|s| s.strip_prefix("Reverted transaction edit "))
    {
        let original = st.data["items"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|other| {
                other["event"] == id
                    && other["transaction"] == e["transaction"]
                    && other["seq"].as_i64() < e["seq"].as_i64()
            });
        edit["reason"] = json!(match original {
            Some(original) if original["at"].is_string() => tr(
                "review:versions.reverses",
                &[
                    ("device", &device_name(original)),
                    ("when", &time::history_date(original["at"].as_str()))
                ]
            ),
            _ => msg("earlier"),
        });
    }
    edit
}

fn device_name(e: &Value) -> String {
    if e["key"].as_str().is_some_and(|k| !k.is_empty())
        && let Some(name) = e["alias"].as_str()
    {
        name.to_owned()
    } else {
        msg("unknown")
    }
}

fn action_title(e: &Value, hidden: bool) -> String {
    let kind = e["kind"].as_str().unwrap_or_default();
    if !hidden
        && kind == "edit"
        && let Some(field) = e["fields"]
            .as_array()
            .filter(|v| v.len() == 1)
            .and_then(|v| v[0].as_str())
        && matches!(field, "tags" | "counterparty" | "note" | "label")
    {
        let label = t(&format!("transactions:details.{field}"));
        return tr("review:versions.changedField", &[("field", &label)]);
    }
    match kind {
        "import" if e["format"] == "csv" => msg("csv"),
        "device" | "add" | "remove" | "update" | "import" | "rollback" | "revert" => msg(kind),
        _ => msg("edit"),
    }
}

fn version_row(a: &App, tk: &Tk, e: &Value) -> El {
    let st = &a.reports.diag.act.versions;
    let seq = e["seq"].as_i64().unwrap_or_default();
    let expanded = st.selected == Some(seq);
    let hidden = a.prefs.hide_sensitive();
    let s = |k: &str| e[k].as_str().unwrap_or_default();
    let (glyph, ink) = match s("kind") {
        "device" => (&I::MONITOR, tk.sky.text),
        "add" | "update" => (&I::LINK_2, tk.muted_fg),
        "remove" => (&I::LINK_2_OFF, tk.muted_fg),
        "import" => (&I::FILE_SPREADSHEET, tk.good.text),
        "rollback" | "revert" => (&I::UNDO_2, tk.chart_btc),
        _ => (&I::PENCIL, tk.muted_fg),
    };
    let title = action_title(e, hidden);
    let mut context = Vec::new();
    if e["btcpay"] == true {
        context.push("BTCPay".to_owned())
    }
    if !(s("format").is_empty() || s("kind") == "import" && s("format") == "csv") {
        context.push(s("format").to_ascii_uppercase());
    }
    if !hidden && !s("wallet_label").is_empty() {
        context.push(s("wallet_label").to_owned())
    }
    let context = context.join(" · ");
    let mut who = if hidden {
        msg("hidden")
    } else {
        device_name(e)
    };
    match s("source") {
        "ai_tool" => who.push_str(&format!(" · {}", t("review:activity.sourceAssistant"))),
        "cli" => who.push_str(" · CLI"),
        _ => {}
    }
    let mut subject = col()
        .w(0.)
        .min_w(0.)
        .grow(1.)
        .gap(tk.r(0.16))
        .child(text(title.clone()).font(tk.tsm(550.)).color(tk.fg).wrap());
    if !context.is_empty() {
        subject = subject.child(
            text(context.clone())
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap_anywhere(),
        );
    }
    let when = time::short_time(e["at"].as_str());
    let line = row()
        .w_full()
        .center_y()
        .py(tk.r(0.72))
        .px(tk.r(1.))
        .gap(tk.r(0.85))
        .key(format!("version-{seq}"))
        .role("button")
        .expanded(expanded)
        .focusable(true)
        .label(format!("{title} {context}, {who}, {when}"))
        .cursor(rune::Cursor::Pointer)
        .hover(tk.muted.alpha(0.4))
        .on_press(move |a: &mut App| {
            let v = &mut a.reports.diag.act.versions;
            v.selected = (!expanded).then_some(seq);
            v.proof_open = false;
        })
        .child(
            row()
                .size(tk.r(1.9), tk.r(1.9))
                .radius(tk.r(1.))
                .fill(ink.alpha(0.10))
                .center()
                .child(ic(glyph, tk.r(0.96), ink)),
        )
        .child(subject)
        .child(
            text(who)
                .font(tk.tsm(400.))
                .color(tk.muted_fg)
                .max_w(tk.r(11.))
                .wrap_anywhere(),
        )
        .child(
            row()
                .w(tk.r(if when.chars().count() > 5 { 5. } else { 3. }))
                .justify_end()
                .child(text(when).font(tk.txs(400.)).color(tk.muted_fg)),
        )
        .child(ic(
            if expanded {
                &I::CHEVRON_DOWN
            } else {
                &I::CHEVRON_RIGHT
            },
            tk.r(0.9),
            tk.muted_fg,
        ));
    let mut item = col()
        .key(format!("history-item-{seq}"))
        .w_full()
        .child(line);
    if expanded {
        let mut detail = col()
            .w_full()
            .pl(tk.r(3.75))
            .pt(tk.r(0.35))
            .pr(tk.r(1.))
            .pb(tk.r(0.8))
            .gap(tk.r(0.55));
        let mut actions = row().w_full().center_y().flex_wrap().gap(tk.r(0.4));
        if s("key").is_empty() || hidden {
            actions = actions.child(
                text(msg(if s("key").is_empty() {
                    "unsigned"
                } else {
                    "verified"
                }))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap(),
            );
        } else {
            actions = actions.child(
                button(
                    tk,
                    format!("version-proof-{seq}"),
                    Variant::Link,
                    Size::Xs,
                    Some(&I::SHIELD_CHECK),
                    &msg("verified"),
                    true,
                )
                .expanded(st.proof_open)
                .on_press(move |a: &mut App| {
                    let v = &mut a.reports.diag.act.versions;
                    if v.selected == Some(seq) {
                        v.proof_open = !v.proof_open
                    }
                }),
            );
        }
        actions = actions.child(rune::el().grow(1.));
        if !hidden && let (Some(w), Some(id)) = (e["wallet"].as_str(), e["batch"].as_str()) {
            let wallet = w.to_owned();
            let batch = json!({"id":id,"source_format":s("format")});
            actions = actions.child(
                button(
                    tk,
                    format!("version-rollback-{seq}"),
                    Variant::Outline,
                    Size::Xs,
                    Some(&I::ROTATE_CCW),
                    &msg("plan"),
                    true,
                )
                .on_press(move |a: &mut App| {
                    if !a.locked && !a.prefs.hide_sensitive() && a.prefs.experimental_sync {
                        settings::close(a);
                        crate::wallets::detail::review_import(a, &wallet, batch.clone());
                    }
                }),
            );
        } else if !hidden && let Some(tx) = e["transaction"].as_str() {
            let tx = tx.to_owned();
            actions = actions.child(
                button(
                    tk,
                    format!("version-transaction-{seq}"),
                    Variant::Outline,
                    Size::Xs,
                    Some(&I::HISTORY),
                    &msg("details"),
                    true,
                )
                .on_press(move |a: &mut App| {
                    settings::close(a);
                    crate::txdetail::open(a, &tx, "details");
                    if let Some(o) = a.detail.open.as_mut() {
                        o.history_open = true;
                    }
                }),
            );
            if !st.settings && e["edit"].is_object() {
                detail = detail.child(edit_fields(a, tk, &edit_display(st, e), 0., 0.));
                let edit = e["edit"].clone();
                let ready = !a.reports.diag.act.reverting;
                actions = actions.child(
                    button(
                        tk,
                        format!("version-undo-{seq}"),
                        Variant::Outline,
                        Size::Xs,
                        Some(&I::ROTATE_CCW),
                        &msg("undo"),
                        ready,
                    )
                    .press_if(ready, move |a| {
                        if activity_open(a) && !a.prefs.hide_sensitive() {
                            a.reports.diag.act.confirm = Some((edit.clone(), None));
                        }
                    }),
                );
            }
        }
        detail = detail.child(actions);
        if st.proof_open && !hidden && !s("key").is_empty() {
            let mut proof = col()
                .w_full()
                .gap(tk.r(0.4))
                .padding(tk.r(0.75))
                .radius(tk.r(0.5))
                .fill(tk.muted.alpha(0.35));
            for (name, value) in [
                (msg("deviceKey"), s("key")),
                ("SHA-256".to_owned(), s("digest")),
            ] {
                proof = proof.child(
                    row()
                        .w_full()
                        .gap(tk.r(0.6))
                        .child(text(name).font(tk.txs(500.)).color(tk.muted_fg).w(tk.r(8.)))
                        .child(
                            text(value.to_owned())
                                .font(tk.txs(400.).mono())
                                .color(tk.fg)
                                .w(0.)
                                .grow(1.)
                                .wrap_anywhere(),
                        ),
                );
            }
            detail = detail.child(
                proof.child(
                    text(msg("signed"))
                        .font(tk.txs(400.))
                        .color(tk.muted_fg)
                        .wrap(),
                ),
            );
        }
        item = item.child(detail);
    }
    item
}

#[cfg(all(feature = "tooling", feature = "pro"))]
pub(crate) fn sample(a: &mut App, directory: bool) {
    let names = [
        "Alice Mac",
        "Bob ThinkPad",
        "Max Server",
        "Wien · Buchhaltung",
        "Berlin · Empfang",
    ];
    let items=(0..25).map(|i|{
        let alias=names.get(i).map(|s|s.to_string()).unwrap_or_else(||format!("Kassiber · Team {i} · Buchhaltung und Verwaltung"));
        if directory {
            json!({"alias":alias,"registration":i+1,"key":format!("{:012x}",0x4156d37fcaa1_u64+16467981*i as u64)})
        }else{
            json!({"seq":230-i,"kind":(["import","edit","add","revert","device"][i%5]),
                "at":format!("2025-12-{:02}T{:02}:15:00Z",17-i/4,16-i%4),
                "alias":names[i%5],"key":"f1ba8437da55","wallet_label":"Bitcoin Austria","fields":["label"]})
        }
    }).collect::<Vec<_>>();
    a.reports.diag.act.versions = Versions {
        open: true,
        settings: true,
        directory,
        data: json!({"local":"Alice Mac","items":items,"next":205}),
        ..Default::default()
    };
}

#[cfg(all(test, feature = "pro"))]
mod tests {
    use super::*;
    use crate::app::tests::{inject_ticket, quiet_app};

    #[test]
    fn history_ignores_old_replies_and_discarded_permissions() {
        let mut a = quiet_app();
        a.locked = false;
        a.onboarding.identity = Some(Default::default());
        open(&mut a, true);
        assert!(!a.reports.diag.act.versions.open);
        a.prefs.experimental_sync = true;
        settings::open_index(&mut a, settings::SYNC);
        let response = || Reply {
            kind: KIND.into(),
            data: json!({"local":"Alice Mac","items":[]}),
            error: None,
            error_detail: Value::Null,
            elapsed: std::time::Duration::ZERO,
        };
        let (old, _) = inject_ticket(&mut a, KIND, TAG);
        let (id, t) = inject_ticket(&mut a, KIND, TAG);
        a.reports.diag.act.versions = Versions {
            open: true,
            settings: true,
            pending: Some(t),
            ..Default::default()
        };
        a.deliver_as(TAG, &old, response());
        assert!(a.reports.diag.act.versions.data.is_null());
        a.deliver_as(TAG, &id, response());
        assert_eq!(a.reports.diag.act.versions.data["local"], "Alice Mac");
        let (id, t) = inject_ticket(&mut a, KIND, TAG);
        a.reports.diag.act.versions.pending = Some(t);
        a.prefs.experimental_sync = false;
        a.deliver_as(TAG, &id, response());
        assert!(a.reports.diag.act.versions.data.is_null());
        assert!(!settings_open(&a));
    }

    #[test]
    fn revert_reference_uses_the_matching_transaction_only() {
        let mut st = Versions {
            data: json!({"items":[{"seq":5,"event":"a","transaction":"b","key":"demo","alias":"Alice Mac","at":"2026-03-01T10:00:00Z"}]}),
            ..Default::default()
        };
        let ev = json!({"kind":"revert","seq":6,"transaction":"b","edit":{"reason":"Reverted transaction edit a"}});
        assert!(
            edit_display(&st, &ev)["reason"]
                .as_str()
                .unwrap()
                .contains("Alice Mac")
        );
        st.data["items"][0]["transaction"] = json!("other");
        assert_eq!(edit_display(&st, &ev)["reason"], msg("earlier"));
        assert_eq!(ev["edit"]["reason"], "Reverted transaction edit a");
    }

    #[test]
    fn directory_hides_search_terms_and_device_identity_in_private_mode() {
        use crate::ui::oneline::probe::elements;
        let els = elements(480., || {
            let mut a = quiet_app();
            a.prefs.privacy = crate::app::Privacy::HideAll;
            a.reports.diag.act.versions = Versions {
                open: true,
                settings: true,
                directory: true,
                query: TextEdit::new("Secret search"),
                data: json!({"items":[{"registration":1,"alias":"Private name","key":"abcdef012345"}],"next":1}),
                ..Default::default()
            };
            view(&a, &Tk::new(true, 1.))
        });
        for secret in ["Private name", "abcdef012345", "Secret search"] {
            assert!(
                !els.iter()
                    .any(|e| e.text.as_deref().is_some_and(|s| s.contains(secret)))
            );
        }
    }

    #[test]
    fn private_history_hides_local_and_remote_identity_and_hashes() {
        use crate::ui::oneline::probe::{elements, hovers};
        for (hidden, proof_open) in [(false, false), (false, true), (true, true)] {
            let els = elements(640., move || {
                let mut a = quiet_app();
                if hidden {
                    a.prefs.privacy = crate::app::Privacy::HideAll;
                }
                a.reports.diag.act.versions = Versions {
                    open: true,
                    settings: true,
                    selected: Some(1),
                    proof_open,
                    data: json!({"local":"Bob Thinkpad","items":[{"kind":"add","btcpay":true,"alias":"Alice Mac","key":"123456789abc","digest":"private_digest","seq":1}]}),
                    ..Default::default()
                };
                view(&a, &Tk::new(true, 1.))
            });
            assert!(
                !els.iter()
                    .any(|e| e.text.as_deref().is_some_and(|s| s.contains("#1")))
            );
            for value in [
                "Alice Mac",
                "Bob Thinkpad",
                "123456789abc",
                "private_digest",
            ] {
                assert_eq!(
                    els.iter()
                        .any(|e| e.text.as_deref().is_some_and(|s| s.contains(value))),
                    !hidden && (proof_open || value.contains(' ')),
                    "{value}"
                );
                assert!(!hovers(&els).iter().any(|h| h.contains(value)));
            }
        }
    }
}
