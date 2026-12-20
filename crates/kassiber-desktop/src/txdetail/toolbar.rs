//! Transaction commands belong to the record. The tab strip controls the panel itself.
use super::{
    Open, Select, actions, confirmation, dialogs,
    draft::{opt_s, s},
    graph, hex,
    widgets::{close_select, toggle_select},
};
use crate::{
    app::App,
    i18n::{t, tr},
    icons as I, shell,
    theme::Tk,
    ui::{
        button::{Variant, icon_button},
        popup::{Popup, TriggerExt},
    },
};
use rune::{El, Tx, col, row};
use rune_kit::Placement;
use serde_json::Value;

pub(super) fn identifier(r: &Value) -> String {
    opt_s(r, "explorerId")
        .or_else(|| opt_s(r, "externalId"))
        .unwrap_or_else(|| s(r, "id").to_owned())
}

pub(super) fn identifier_label(r: &Value) -> (String, Option<String>) {
    let explorer = opt_s(r, "explorerId").is_some();
    if !explorer && opt_s(r, "externalId").is_none() {
        return (t("transactions:sourceRecord.kassiberRow"), None);
    }
    if r["paymentMethod"] == "Lightning" || (r["paymentMethod"] == "Exchange" && !explorer) {
        (
            t("transactions:details.externalId"),
            Some(t("transactions:details.externalIdHint")),
        )
    } else {
        (
            t("transactions:details.transactionId"),
            Some(t("transactions:details.transactionIdHint")),
        )
    }
}

fn trigger(control: El, o: &Open, kind: Select) -> El {
    control.menu_trigger(o.select == Some(kind), move |a| toggle_select(a, kind))
}

pub(super) fn attach(tk: &Tk, o: &Open) -> El {
    if o.busy.attach {
        return crate::ui::loading(tk.r(1.), tk.muted_fg)
            .label(t("transactions:attachments.picking"));
    }
    trigger(
        icon_button(
            tk,
            "txd-attach",
            Variant::Ghost,
            tk.r(1.75),
            &I::PLUS,
            tk.r(1.),
            t("transactions:attachments.add"),
        ),
        o,
        Select::Attach,
    )
}

fn more_available(app: &App, o: &Open, r: &Value) -> bool {
    app.prefs.ai_features || dialogs::explorer_target(app, r).is_some() || o.visible_in_book(app)
}

pub(super) fn view(app: &App, tk: &Tk, o: &Open, r: &Value) -> Option<El> {
    let mut actions = Vec::new();
    actions.extend(graph::analysis_action(app, tk, r));
    if confirmation::eligible(app, o) || hex::available(app, o) {
        actions.push(trigger(
            icon_button(
                tk,
                "txd-export",
                Variant::Ghost,
                tk.r(1.75),
                &I::DOWNLOAD,
                tk.r(1.),
                t("common:actions.export"),
            ),
            o,
            Select::Export,
        ));
    }
    #[cfg(feature = "pro")]
    actions.extend(super::bump::action(app, tk, o));
    if more_available(app, o, r) {
        actions.push(trigger(
            icon_button(
                tk,
                "txd-more",
                Variant::Ghost,
                tk.r(1.75),
                &I::ELLIPSIS,
                tk.r(1.),
                t("chrome:shell.tools"),
            ),
            o,
            Select::More,
        ));
    }
    (!actions.is_empty()).then(|| {
        row()
            .key("txd-chain-actions")
            .center_y()
            .gap(tk.r(0.125))
            .children(actions)
    })
}

// Mount above the narrow sheet as well as the dock. Recheck the live record on press
// so a click from a replaced preview cannot act on its successor.
pub(super) fn mount(app: &App, tk: &Tk, o: &Open, r: &Value, layer: &mut Vec<El>) {
    let Some(kind) = o.select else { return };
    let (anchor, title) = match kind {
        Select::Export => ("txd-export", "common:actions.export"),
        Select::More => ("txd-more", "chrome:shell.tools"),
        Select::Attach => ("txd-attach", "transactions:attachments.add"),
        _ => return,
    };
    let serial = o.serial;
    let mut popup = Popup::menu(anchor, close_select);
    let mut width = tk.r(12.);
    let mut item = |key: &'static str,
                    icon: &'static rune::Icon,
                    label: String,
                    hint: Option<String>,
                    act: fn(&mut App, &mut Tx)| {
        // Label, icon, gap, row insets and menu padding. Long translations wrap.
        let label_width = rune::text::measure(&label, &[], tk.tsm(400.), None)
            .0
            .ceil();
        width = width.max(label_width + tk.r(3.75));
        let mut row = shell::menu_row(tk, key, Some(icon), &label, None);
        if let Some(hint) = hint {
            row = row.help(hint);
        }
        popup.item(
            row.on_press(move |a: &mut App, tx: &mut Tx| {
                if a.detail
                    .open
                    .as_ref()
                    .is_some_and(|o| o.serial == serial && o.select == Some(kind))
                {
                    close_select(a);
                    act(a, tx);
                }
            }),
            key,
            label,
            true,
            false,
        );
    };
    match kind {
        Select::Export => {
            if confirmation::eligible(app, o) {
                item(
                    "txd-confirmation",
                    &I::FILE_CHECK,
                    t("transactions:detailHeader.previewPdf"),
                    Some(t("transactions:confirmation.preview")),
                    |a, _| {
                        if let Some(o) = &a.detail.open {
                            confirmation::open(a, o.serial);
                        }
                    },
                );
            }
            if hex::available(app, o) {
                item(
                    "txd-export-hex",
                    &I::FILE_TEXT,
                    t("transactions:detailHeader.viewHex"),
                    hex::lookup_enabled(app).then(|| t("connections:txHex.lookupHelp")),
                    hex::show,
                );
            }
        }
        Select::More => {
            if o.visible_in_book(app) {
                let label = tr(
                    "transactions:infoHint.copy",
                    &[("label", &identifier_label(r).0)],
                );
                item("txd-copy-id", &I::COPY, label, None, |a, tx| {
                    if let Some(o) = &a.detail.open
                        && o.visible_in_book(a)
                        && let Some(r) = &o.record
                    {
                        crate::osleaks::clipboard::copy(a, tx, identifier(r));
                    }
                });
            }
            if dialogs::explorer_target(app, r).is_some() {
                item(
                    "txd-explorer",
                    &I::EXTERNAL_LINK,
                    t("transactions:detailHeader.openExplorer"),
                    None,
                    |a, _| {
                        if let Some(o) = a.detail.open.as_mut() {
                            o.explorer_open = true;
                            o.explorer_error = None;
                        }
                    },
                );
            }
            if app.prefs.ai_features {
                item(
                    "txd-ask",
                    &I::SPARKLES,
                    t("assistant:panel.askAbout"),
                    None,
                    |a, _| {
                        if a.prefs.ai_features
                            && let Some(r) = a.detail.open.as_ref().and_then(|o| o.record.as_ref())
                        {
                            let id = s(r, "id").to_owned();
                            let date = opt_s(r, "date");
                            let held = opt_s(r, "quarantineReason").is_some();
                            crate::assistant::ask_about(a, &id, date.as_deref(), held);
                        }
                    },
                );
            }
        }
        Select::Attach => {
            item(
                "txd-attach-files",
                &I::FILE_TEXT,
                t("transactions:attachments.attachFiles"),
                None,
                actions::attach_file,
            );
            item(
                "txd-attach-links",
                &I::LINK_2,
                t("transactions:attachments.attachLinks"),
                None,
                |a, _| {
                    if let Some(o) = a.detail.open.as_mut() {
                        o.links_open = true;
                        o.links_error = None;
                        o.link_urls.focused = true;
                    }
                },
            );
            if app
                .snapshot()
                .is_some_and(|sn| sn.txs.len() + sn.activity_txs.len() > 1)
            {
                item(
                    "txd-reuse",
                    &I::COPY,
                    t("transactions:attachments.reuseEvidenceAria"),
                    Some(t("transactions:attachments.reuseEvidenceHelp")),
                    |a, _| actions::open_reuse(a),
                );
            }
        }
        _ => return,
    }
    popup.mount(
        tk,
        layer,
        col()
            .w(width.min(tk.r(20.)))
            .padding(shell::menu_pad(tk))
            .label(t(title)),
        |l| shell::glass(tk, col().min_h(0.).child(l)),
        Placement::BottomEnd,
        tk.r(0.375),
    );
}
