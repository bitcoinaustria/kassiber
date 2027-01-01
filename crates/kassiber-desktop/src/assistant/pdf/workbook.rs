//! A selection references the live attachment. Only coordinates enter the draft.
use super::active;
use crate::app::App;
use crate::i18n::tr;
use crate::reports::viewer::grid::Selection;
use rune::Tx;
pub(super) fn ask(app: &mut App, tx: &mut Tx, id: u64, index: usize, selection: Selection) {
    if !active(app) || !super::super::assistant_in_view(app) {
        return;
    }
    let tabs = &app.assistant.thread.pdf;
    let Some(tab) = tabs.items.get(tabs.current) else {
        return;
    };

    if !tab
        .doc
        .grid
        .as_ref()
        .is_some_and(|g| g.id == id && g.selected == index && g.selection == Some(selection))
    {
        return;
    }
    let member = tab.doc.member_name().is_some();
    let snapshot = if let Some(snapshot) = tab.upload.clone() {
        snapshot
    } else {
        let Some(action) = super::Ask::new(tabs, tabs.current) else {
            return;
        };
        let snapshot = action.bytes.clone();
        action.apply(app, tx);
        if !app
            .assistant
            .uploads
            .iter()
            .any(|u| snapshot.ptr_eq(&std::sync::Arc::downgrade(&u.bytes)))
            && super::attached(app, &snapshot).is_none()
        {
            return;
        }
        snapshot
    };
    let index = if member { 0 } else { index };
    let reference = tr(
        "assistant:pdf.range",
        &[
            ("sheet", &(index + 1).to_string()),
            ("range", &selection.address()),
        ],
    );
    super::super::quote::mark_range(app, snapshot, reference);
    let tabs = &mut app.assistant.thread.pdf;
    tabs.split.maximized = false;
    tabs.chat = true;
    tabs.menu = None;
    tx.focus("asst-input-panel", true);
}
