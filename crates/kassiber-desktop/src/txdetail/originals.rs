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
    },
};
use rune::{El, Tx, col, row, text};
use serde_json::{Value, json};
pub(super) const TAG: &str = "txd.original";
const LIST: &str = "ui.attachments.import_sources";
const PREVIEW: &str = "ui.attachments.preview_original";
const SAVE: &str = "ui.attachments.export_evidence";
const RESTORE: &str = "ui.attachments.restore_original";

pub(super) struct Restore {
    ticket: Ticket,
    panel: u64,
    scope: Value,
    batch: String,
}

fn restoring(app: &App, panel: u64) -> bool {
    app.detail.restores.iter().any(|r| r.panel == panel)
}

#[derive(Default)]
pub(super) struct State {
    list: Value,
    list_failed: bool,
    reading: Option<Ticket>,
    preview: Option<Ticket>,
    exports: Vec<Ticket>,
    restore_preview: Option<String>,
    expanded: bool,
    reveal: bool,
    selected: Option<usize>,
    page: Value,
    failed: bool,
}
impl State {
    fn update_list(&mut self, data: &Value) {
        if self.list == *data {
            return;
        }
        // A newly saved export can move to the front. Keep the preview
        // with its exact source, including a page still in flight.
        let selected = self.selected.and_then(|i| {
            let file = &self.list["sources"][i];
            let batch = file["batch"].as_str()?;
            let hash = file["sha256"].as_str()?;
            data["sources"]
                .as_array()?
                .iter()
                .position(|f| f["saved"] == true && f["batch"] == batch && f["sha256"] == hash)
        });
        if selected.is_some() {
            self.selected = selected;
        } else {
            self.close();
        }
        self.list = data.clone();
    }

    pub(super) fn close(&mut self) -> bool {
        // A separate attachment export can be pending with the preview closed.
        if !self.expanded {
            return false;
        }
        self.expanded = false;
        self.page = Value::Null;
        self.failed = false;
        self.selected = None;
        self.preview = None;
        // Closing the preview does not cancel the daemon's write.
        self.restore_preview = None;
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
    let ticket = app.send_independent(LIST, args, TAG).1;
    if let Some(o) = super::panel_mut(app, to) {
        o.originals.reading = Some(ticket);
    }
}

// Restoring a batch changes the source list of every linked transaction.
// Replace pending reads too, since they can still return the old list.
fn refresh_siblings(app: &mut App, panel: u64, batch: &str) {
    let targets: Vec<_> = app
        .detail
        .open
        .iter()
        .chain(app.detail.tabs.iter().filter_map(|tab| tab.parked.as_ref()))
        .filter(|o| o.serial != panel && o.same_book_scope(app) && o.id().is_some())
        .filter(|o| {
            o.originals.reading.is_some()
                || o.originals.list["sources"]
                    .as_array()
                    .is_some_and(|files| files.iter().any(|f| f["batch"] == batch))
        })
        .map(|o| o.target(Value::Null))
        .collect();
    for target in targets {
        read(app, &target);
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
            o.originals.list_failed = r.error.is_some() || !r.data["sources"].is_array();
            if o.originals.list_failed {
                return;
            }
            o.originals.update_list(&r.data);
        }
        return;
    }
    let restored_panel = if r.kind == RESTORE {
        let Some(index) = app
            .detail
            .restores
            .iter()
            .position(|r| r.ticket.answers(app))
        else {
            return;
        };
        let restore = app.detail.restores.swap_remove(index);
        if app.locked || restore.scope != app.expected_scope() {
            return;
        }
        if r.error.is_none() {
            crate::wallets::detail::original_restored(app, &restore.batch);
            refresh_siblings(app, restore.panel, &restore.batch);
        }
        Some(restore.panel)
    } else {
        None
    };
    let Some((o, export)) = app
        .detail
        .open
        .iter()
        .chain(app.detail.tabs.iter().filter_map(|tab| tab.parked.as_ref()))
        .find_map(|o| {
            let st = &o.originals;
            let ticket = match r.kind.as_str() {
                PREVIEW => st.preview.as_ref()?,
                RESTORE => return (restored_panel == Some(o.serial)).then_some((o, None)),
                _ => {
                    let index = st.exports.iter().position(|ticket| ticket.answers(app))?;
                    return Some((o, Some(index)));
                }
            };
            ticket.answers(app).then_some((o, None))
        })
    else {
        return;
    };
    let to = o.target(Value::Null);
    // Always consume the matching ticket. A refresh can advance the book
    // generation while an original is being written, even on a parked tab.
    let visible = o.visible_in_book(app);
    let active = super::is_active(app, &to) && visible;
    let same_book = o.same_book_scope(app);
    let st = &mut super::panel_mut(app, &to).unwrap().originals;
    if r.kind == PREVIEW {
        st.preview = None;
        if !active {
            st.close();
            return;
        }
        st.failed = r.error.is_some();
        st.page = r.data.clone();
        st.reveal = true;
        return;
    }
    let restoring = if r.kind == RESTORE {
        let preview = st.restore_preview.take().filter(|_| st.expanded);
        if !active {
            st.close();
            if same_book && r.error.is_none() {
                read(app, &to);
            }
            return;
        }
        preview
    } else {
        st.exports
            .swap_remove(export.expect("matched export ticket"));
        if !visible {
            return;
        }
        None
    };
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
        let st = &mut super::panel_mut(app, &to).unwrap().originals;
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
        }
        // Only the core knows the import sequence and which exports remain.
        read(app, &to);
    } else {
        app.toast(
            ToastTone::Success,
            &t("transactions:original.saved"),
            None,
            None,
        );
    }
}

pub(super) fn request(app: &mut App, serial: u64, kind: &str, item: &Value, extras: Value) {
    let Some(o) = app
        .detail
        .open
        .as_deref()
        .filter(|o| o.serial == serial && o.visible_in_book(app))
    else {
        return;
    };
    // Two pickers can finish before the daemon answers the first one.
    if kind == RESTORE && restoring(app, serial) {
        return;
    }
    let scope = app.expected_scope();
    let mut args = json!({"transaction":o.id(),"expected_scope":scope});
    for k in ["attachment", "batch", "sha256"] {
        if item[k].is_string() {
            args[k] = item[k].clone();
        }
    }
    if let Some(extra) = extras.as_object() {
        args.as_object_mut().unwrap().extend(extra.clone());
    }
    // A slow preview must not hold back the save confirmation.
    let ticket = if kind == PREVIEW || kind == SAVE {
        app.send_independent(kind, args, TAG).1
    } else {
        app.send_ticket(kind, args, TAG)
    };
    let st = &mut app.detail.open.as_mut().unwrap().originals;
    if kind == PREVIEW {
        st.preview = Some(ticket);
        return;
    }
    if kind == RESTORE {
        st.restore_preview = item["sha256"].as_str().map(str::to_owned);
        app.detail.restores.push(Restore {
            ticket,
            panel: serial,
            scope,
            batch: item["batch"].as_str().unwrap_or_default().to_owned(),
        });
    } else {
        st.exports.push(ticket);
    }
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
    if restore && restoring(app, serial) {
        return;
    }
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
    if !(st.expanded || st.list_failed) || !o.visible_in_book(app) {
        return None;
    }
    let serial = o.serial;
    let mut out = col().key("txd-src-list").w_full().min_w(0.).gap(tk.r(0.5));
    if st.list_failed {
        out = out.child(
            row()
                .w_full()
                .flex_wrap()
                .center_y()
                .gap(tk.r(0.5))
                .child(
                    text(t("transactions:original.listFailed"))
                        .font(tk.txs(400.))
                        .color(tk.muted_fg)
                        .wrap()
                        .shrink()
                        .role("alert"),
                )
                .child(
                    button(
                        tk,
                        "txd-src-retry",
                        Variant::Outline,
                        Size::Xs,
                        None,
                        &t("common:actions.retry"),
                        st.reading.is_none(),
                    )
                    .on_press(move |a: &mut App| {
                        if let Some(o) = a.detail.open.as_deref()
                            && o.serial == serial
                            && o.visible_in_book(a)
                            && o.originals.list_failed
                            && o.originals.reading.is_none()
                        {
                            let to = o.target(Value::Null);
                            read(a, &to);
                        }
                    }),
                ),
        );
        if !st.expanded {
            return Some(out);
        }
    }
    let items = st.list["sources"].as_array()?;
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
                    !restoring(app, serial),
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
            } else if st.preview.is_some() {
                preview = preview.child(ui::loading(tk.r(1.), tk.muted_fg));
            } else {
                preview =
                    preview.children(ui::original::table(tk, &st.page, true, move |a, start| {
                        show(a, serial, i, Some(start))
                    }));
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
