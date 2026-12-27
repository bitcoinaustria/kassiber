//! Exact import originals. Only a deliberate expansion requests a page.
//! A picker or late reply cannot follow a panel into another book.
use super::{Open, Target};
use crate::{
    app::{App, Reply, Ticket, ToastTone},
    i18n::t,
    icons as I,
    theme::Tk,
    ui::{
        self,
        button::{Size, Variant, button, icon_button},
        table as tb,
    },
};
use rune::{El, Tx, col, row, text};
use serde_json::{Value, json};
pub(super) const TAG: &str = "txd.original";
const LIST: &str = "ui.attachments.import_sources";
const PREVIEW: &str = "ui.attachments.preview_original";
const SAVE: &str = "ui.attachments.export_evidence";
const RESTORE: &str = "ui.attachments.restore_original";

#[derive(Default)]
pub(super) struct State {
    list: Value,
    reading: Option<Ticket>,
    pending: Option<Ticket>,
    restoring: Option<String>,
    expanded: bool,
    reveal: bool,
    selected: Option<usize>,
    page: Value,
    failed: bool,
}
impl State {
    pub(super) fn close(&mut self) -> bool {
        // A separate attachment export can be pending with the preview closed.
        if !self.expanded {
            return false;
        }
        self.expanded = false;
        self.page = Value::Null;
        self.failed = false;
        self.selected = None;
        self.pending = None;
        self.restoring = None;
        self.reveal = false;
        true
    }

    pub(super) fn reveal_preview(&mut self, tx: &mut Tx) {
        if std::mem::take(&mut self.reveal) {
            tx.scroll_into_view_in("txd-scroll", "txd-src-preview");
        }
    }
}
pub(super) fn read(app: &mut App, to: &Target) {
    let args = json!({"transaction":to.tx,"expected_scope":app.expected_scope()});
    let ticket = app.send_ticket(LIST, args, TAG);
    if let Some(o) = super::panel_mut(app, to) {
        o.originals.reading = Some(ticket);
    }
}

pub(super) fn reply(app: &mut App, r: &Reply) {
    if r.kind == LIST {
        let serial = app
            .detail
            .open
            .iter()
            .chain(app.detail.tabs.iter().filter_map(|tab| tab.parked.as_ref()))
            .find(|o| {
                o.originals
                    .reading
                    .as_ref()
                    .is_some_and(|ticket| ticket.answers(app))
            })
            .map(|o| o.serial);
        if let Some(serial) = serial
            && let Some(o) = super::panel_mut(
                app,
                &Target {
                    panel: serial,
                    ..Target::nowhere()
                },
            )
        {
            o.originals.reading = None;
            if o.originals.list != r.data {
                o.originals.close();
            }
            o.originals.list = r.data.clone();
        }
        return;
    }
    let Some(o) = app.detail.open.as_deref().filter(|o| {
        o.visible_in_book(app)
            && o.originals
                .pending
                .as_ref()
                .is_some_and(|ticket| ticket.answers(app))
    }) else {
        return;
    };
    let to = o.target(Value::Null);
    let st = &mut app.detail.open.as_mut().unwrap().originals;
    st.pending = None;
    let restoring = st.restoring.take();
    if r.kind == PREVIEW {
        st.failed = r.error.is_some();
        st.page = r.data.clone();
        st.reveal = true;
        return;
    }
    if r.error.is_some() {
        app.toast(
            ToastTone::Error,
            &t(if r.kind == RESTORE {
                "transactions:original.mismatch"
            } else {
                "transactions:original.saveError"
            }),
            None,
            None,
        );
    } else if r.kind == RESTORE {
        // The user just located the original. Open its matching record
        // without asking them to find the file again in the list.
        let restored = restoring.and_then(|hash| {
            st.list["sources"]
                .as_array()?
                .iter()
                .position(|f| f["sha256"] == hash)
        });
        if let Some(i) = restored {
            st.list["sources"][i]["saved"] = json!(true);
            show(app, to.panel, i, None);
        } else {
            read(app, &to);
        }
    } else {
        app.toast(
            ToastTone::Success,
            &t("transactions:original.saved"),
            None,
            None,
        );
    }
}

fn request(app: &mut App, serial: u64, kind: &str, item: &Value, extras: Value) {
    let Some(o) = app
        .detail
        .open
        .as_deref()
        .filter(|o| o.serial == serial && o.visible_in_book(app))
    else {
        return;
    };
    let mut args = json!({"transaction":o.id(),"expected_scope":app.expected_scope()});
    for k in ["attachment", "batch", "sha256"] {
        if item[k].is_string() {
            args[k] = item[k].clone();
        }
    }
    if let Some(extra) = extras.as_object() {
        args.as_object_mut().unwrap().extend(extra.clone());
    }
    let ticket = app.send_ticket(kind, args, TAG);
    let st = &mut app.detail.open.as_mut().unwrap().originals;
    st.pending = Some(ticket);
    st.restoring = if kind == RESTORE {
        item["sha256"].as_str().map(str::to_owned)
    } else {
        None
    };
}
fn show(app: &mut App, serial: u64, i: usize, start: Option<usize>) {
    let Some(o) = app
        .detail
        .open
        .as_deref_mut()
        .filter(|o| o.serial == serial)
    else {
        return;
    };
    let st = &mut o.originals;
    if start.is_none() && st.selected == Some(i) {
        st.close();
        st.expanded = st.list["sources"]
            .as_array()
            .is_some_and(|items| items.len() > 1);
        return;
    }
    let item = st.list["sources"][i].clone();
    st.close();
    st.expanded = true;
    st.selected = Some(i);
    request(app, serial, PREVIEW, &item, json!({"start":start}));
}

pub(super) fn pick(app: &mut App, tx: &mut Tx, serial: u64, item: Value, restore: bool) {
    let Some(o) = app
        .detail
        .open
        .as_deref()
        .filter(|o| o.serial == serial && o.visible_in_book(app))
    else {
        return;
    };
    let id = o.id().map(str::to_owned);
    let name = item["name"].as_str().unwrap_or("original.csv");
    let options = rune::FileDialogOptions {
        title: t(if restore {
            "transactions:original.restore"
        } else {
            "transactions:original.export"
        }),
        file_name: (!restore).then(|| name.replace(['/', '\\', ':'], "_")),
        ..Default::default()
    };
    let selected = move |a: &mut App, result: Result<Option<std::path::PathBuf>, _>, _: &mut Tx| {
        let Ok(Some(path)) = result else {
            return;
        };
        if a.detail.open.as_deref().and_then(Open::id) == id.as_deref() {
            request(
                a,
                serial,
                if restore { RESTORE } else { SAVE },
                &item,
                json!({"path":path}),
            );
        }
    };
    if restore {
        tx.open_file(options, selected);
    } else {
        tx.save_file(options, selected);
    }
}

fn table(tk: &Tk, p: &Value, serial: u64, i: usize) -> Option<El> {
    let headers = p["header"].as_array()?;
    let rows = p["rows"].as_array()?;
    let start = p["start"].as_u64()? as usize;
    let end = p["end"].as_u64()? as usize;
    let total = p["total"].as_u64()? as usize;
    let matched = p["matched"].as_u64()? as usize;
    let num = if total >= 1000 { tk.r(5.) } else { tk.r(3.25) };
    let mut head = tb::head(tk).child(tb::th(tk, Some(num), true, tb::th_text_compact(tk, "#")));
    let mut widths = Vec::new();
    for (j, h) in headers.iter().enumerate() {
        let label = h.as_str().unwrap_or_default();
        let width = (rows
            .iter()
            .map(|r| r["cells"][j].as_str().unwrap_or_default())
            .chain([label])
            .map(|s| tb::text_width(s, tk.txs(500.)))
            .fold(0., f32::max)
            + tk.r(2.))
        .clamp(tk.r(5.), tk.r(17.));
        widths.push(width);
        head = head.child(tb::th(
            tk,
            Some(width),
            false,
            tb::th_text_compact(tk, label),
        ));
    }
    let width = num + widths.iter().sum::<f32>();
    let mut grid = col().w(width).child(head);
    for (k, line) in rows.iter().enumerate() {
        let hit = line["hit"] == true;
        let mut r = tb::tr(tk, k + 1 == rows.len());
        let (bg, fg, _) = tb::tone(tk, tb::Tone::Info);
        if hit {
            r = r.fill(bg).key(format!("txd-evidence-hit-{k}"));
        }
        let index = if hit {
            format!("▶ {}", line["number"])
        } else {
            line["number"].to_string()
        };
        r = r.child(tb::td(
            tk,
            Some(num),
            true,
            tb::PY_COMPACT,
            tb::cell_text(index, tk.txs(600.), if hit { fg } else { tk.muted_fg }),
        ));
        for (j, w) in widths.iter().enumerate() {
            let val = line["cells"][j].as_str().unwrap_or_default();
            r = r.child(tb::td(
                tk,
                Some(*w),
                false,
                tb::PY_COMPACT,
                tb::cell_text(
                    val,
                    tk.txs(if hit { 600. } else { 400. }).features("'tnum' 1"),
                    tk.fg,
                )
                .help_when_truncated(val.to_owned()),
            ));
        }
        grid = grid.child(r);
    }
    let nav = |next: bool| {
        icon_button(
            tk,
            if next { "txd-src-next" } else { "txd-src-back" },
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
        )
        .disabled(if next { end == total } else { start == 1 })
        .on_press(move |a: &mut App| {
            show(
                a,
                serial,
                i,
                Some(if next {
                    end + 1
                } else {
                    start.saturating_sub(9).max(1)
                }),
            )
        })
    };
    let mut footer = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.5))
        .child(ui::ic(&I::SHIELD_CHECK, tk.r(1.), tk.muted_fg))
        .child(
            text(t("transactions:original.verified"))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .grow(1.)
                .min_w(0.)
                .truncate(),
        );
    if matched > 0
        && !rows.iter().any(|r| r["hit"] == true)
        && let Some(focus) = p["focus"].as_u64()
    {
        footer = footer.child(
            button(
                tk,
                "txd-src-focus",
                Variant::Ghost,
                Size::Xs,
                None,
                &t("transactions:original.focus"),
                true,
            )
            .on_press(move |a: &mut App| {
                show(
                    a,
                    serial,
                    i,
                    Some((focus as usize).saturating_sub(3).max(1)),
                )
            }),
        );
    }
    if total > rows.len() {
        footer = footer
            .child(nav(false))
            .child(
                text(format!("{start}–{end} / {total}"))
                    .font(tk.txs(500.))
                    .color(tk.muted_fg),
            )
            .child(nav(true));
    }
    let mut section = col().w_full().min_w(0.).gap(tk.r(0.5));
    if matched == 0 {
        section = section.child(
            text(t("transactions:original.unmatched"))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap(),
        );
    }
    Some(
        section
            .child(tb::hscroll(
                "txd-original-table",
                t("transactions:original.title"),
                width,
                grid,
            ))
            .child(footer),
    )
}

/// Shares the Source caption with the other detail-grid actions.
pub(super) fn toggle(app: &App, tk: &Tk, o: &Open) -> Option<El> {
    if !o.visible_in_book(app) {
        return None;
    }
    let st = &o.originals;
    let items = st.list["sources"].as_array()?.as_slice();
    let mut label = t("transactions:original.title");
    let direct = match items {
        [] => return None,
        [file] => {
            if let Some(name) = file["name"].as_str() {
                label.push_str(&format!(" · {name}"));
            }
            file["saved"] == true
        }
        // The daemon puts the most recent saved export first. Two files
        // from the same run (Bisq) are companions, not alternative exports.
        [file, rest @ ..] => {
            file["saved"] == true && rest.iter().all(|other| other["batch"] != file["batch"])
        }
    };
    let serial = o.serial;
    Some(
        icon_button(
            tk,
            "txd-src-toggle",
            Variant::Ghost,
            tk.r(1.),
            &I::FILE_SPREADSHEET,
            tk.r(0.875),
            label,
        )
        .expanded(st.expanded)
        .on_press(move |a: &mut App, tx: &mut Tx| {
            let Some(o) = a.detail.open.as_deref_mut().filter(|o| o.serial == serial) else {
                return;
            };
            if o.originals.expanded {
                o.originals.close();
            } else if direct {
                show(a, serial, 0, None);
            } else {
                o.originals.expanded = true;
                tx.scroll_into_view_in("txd-scroll", "txd-src-list");
            }
        }),
    )
}

pub(super) fn view(app: &App, tk: &Tk, o: &Open) -> Option<El> {
    let st = &o.originals;
    if !st.expanded || !o.visible_in_book(app) {
        return None;
    }
    let items = st.list["sources"].as_array()?;
    let serial = o.serial;
    let mut out = col().key("txd-src-list").w_full().min_w(0.).gap(tk.r(0.5));
    for (i, item) in items.iter().enumerate() {
        let saved = item["saved"] == true;
        let name = item["name"].as_str().unwrap_or_default().to_owned();
        let mut line = row().w_full().min_w(0.).center_y().gap(tk.r(0.5));
        let opened = st.selected == Some(i);
        let mut title = row()
            .min_w(0.)
            .grow(1.)
            .center_y()
            .gap(tk.r(0.5))
            .min_h(tk.r(2.))
            .child(ui::ic(&I::FILE_SPREADSHEET, tk.r(1.), tk.muted_fg))
            .child(
                text(name.clone())
                    .font(tk.tsm(500.))
                    .color(tk.fg)
                    .min_w(0.)
                    .truncate_middle()
                    .help_when_truncated(name.clone()),
            );
        if saved {
            title = title
                .key(format!("txd-src-{i}"))
                .role("button")
                .label(format!("{} · {name}", t("transactions:original.title")))
                .expanded(opened)
                .focusable(true)
                .cursor(rune::Cursor::Pointer)
                .child(ui::ic(
                    if opened {
                        &I::CHEVRON_DOWN
                    } else {
                        &I::CHEVRON_RIGHT
                    },
                    tk.r(1.),
                    tk.muted_fg,
                ))
                .on_press(move |a: &mut App| show(a, serial, i, None));
        }
        line = line.child(title);
        let item = item.clone();
        if saved {
            line = line.child(
                icon_button(
                    tk,
                    format!("txd-src-save-{i}"),
                    Variant::Ghost,
                    tk.r(1.75),
                    &I::DOWNLOAD,
                    tk.r(1.),
                    t("transactions:original.export"),
                )
                .on_press(move |a: &mut App, tx: &mut Tx| pick(a, tx, serial, item.clone(), false)),
            );
        } else if st.list["encrypted"] == true {
            line = line.child(
                button(
                    tk,
                    format!("txd-src-find-{i}"),
                    Variant::Outline,
                    Size::Xs,
                    None,
                    &t("transactions:original.restore"),
                    true,
                )
                .on_press(move |a: &mut App, tx: &mut Tx| pick(a, tx, serial, item.clone(), true)),
            );
        }
        if opened {
            let mut preview = col()
                .key("txd-src-preview")
                .w_full()
                .min_w(0.)
                .gap(tk.r(0.5))
                .child(line);
            if st.failed {
                preview = preview.child(
                    text(t("transactions:original.failed"))
                        .font(tk.txs(400.))
                        .color(tk.muted_fg)
                        .wrap(),
                );
            } else if st.pending.is_some() {
                preview = preview.child(ui::loading(tk.r(1.), tk.muted_fg));
            } else {
                preview = preview.children(table(tk, &st.page, serial, i));
            }
            out = out.child(preview);
        } else {
            out = out.child(line);
        }
    }
    if st.list["encrypted"] == false {
        out = out.child(
            text(t("transactions:original.lock"))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap(),
        );
    }
    Some(out)
}

#[cfg(feature = "tooling")]
pub(super) fn scene(o: &mut Open) {
    let st = &mut o.originals;
    st.reading = None;
    st.list = json!({"encrypted":true,"sources":[{"name":"kraken-spot-ledgers.csv","saved":true}]});
    st.expanded = true;
    st.selected = Some(0);
    st.page = json!({"start":1,"end":4,"total":4,"matched":2,"header":["Time","Type","Asset","Amount","Fee","Ref ID"],"rows":[
        {"number":2,"cells":["10:00:00","deposit","EUR","101","0","dep"]},
        {"number":3,"hit":true,"cells":["12:00:00","spend","EUR","-100","1","order"]},
        {"number":4,"hit":true,"cells":["12:00:00","receive","BTC","0.001","0","order"]},
        {"number":5,"cells":["13:00:00","withdrawal","BTC","-0.0009","0.0001","send"]}]});
}
