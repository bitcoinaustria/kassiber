//! Prepare one range from a single observer revision. Only a live dialog
//! can publish these bytes to a new file selected by the user.
use super::*;
use crate::app::moved::Moved;
use crate::new_export::{SaveError, write_new};
use crate::ui::button::{Size, button};
use std::rc::Rc;

pub(in crate::wallets::detail) const TAG: &str = "wallets.detail.address_export";

#[derive(Default)]
pub(in crate::wallets::detail) struct State {
    branch: usize,
    from: TextEdit,
    to: TextEdit,
    ticket: Option<Ticket>,
    error: Option<String>,
    prepared: Option<Rc<Prepared>>,
    choosing: bool,
    /// Asked again as soon as the list shows the wallet as it is now.
    again: bool,
    moved: Moved,
    /// The place is being chosen for a file that is no longer written. One picker at a time.
    outdated: bool,
}

struct Prepared {
    name: String,
    bytes: String,
}

fn range(s: &State) -> Option<(u32, u32)> {
    let first = parse_index(&s.from.text)?;
    let count = parse_index(&s.to.text)?.checked_sub(first)? + 1;
    (count <= 1000).then_some((first, count))
}

pub(in crate::wallets::detail) fn open(a: &mut App) {
    if !active(a) {
        return;
    }
    let d = &mut a.wallets.detail;
    let s = &mut d.addresses;
    let Some(start) = target(s) else { return };
    let Some(branch) = s
        .pages
        .iter()
        .position(|p| p.page.is_some() && p.start == start)
    else {
        return;
    };
    if s.due.is_some() || s.export.is_some() {
        return;
    }
    s.export = Some(Box::new(State {
        branch,
        from: TextEdit::new(start.to_string()),
        to: TextEdit::new((start + 249).min(LIMIT - 1).to_string()),
        ..Default::default()
    }));
}

fn close(a: &mut App) {
    a.wallets.detail.addresses.export = None;
}

fn request(a: &mut App) {
    if !active(a) {
        return;
    }
    let d = &a.wallets.detail;
    let Some(s) = &d.addresses.export else { return };
    if s.ticket.is_some() || s.prepared.is_some() {
        return;
    }
    let Some((first, count)) = range(s) else {
        return;
    };
    let ticket = super::request(a, s.branch, first, count, true, TAG);
    if let Some(s) = &mut a.wallets.detail.addresses.export {
        s.ticket = Some(ticket);
        s.error = None;
    }
}

fn prepare(s: &State, v: &Value, wallet: &str, branch: usize) -> Option<Prepared> {
    let (first, count) = range(s)?;
    if !valid_rows(v, wallet, branch, first, count) {
        return None;
    }
    let last = first + count - 1;
    let branch_name = if branch == 0 { "receive" } else { "change" };
    let bytes = csv(v, count as usize)?;
    Some(Prepared {
        name: format!("bitcoin-{branch_name}-{first}-{last}.csv"),
        bytes,
    })
}

pub(in crate::wallets::detail) fn reply(a: &mut App, r: &Reply) {
    if !active(a) {
        return;
    }
    let d = &a.wallets.detail;
    let Some(s) = &d.addresses.export else { return };
    if !s.ticket.as_ref().is_some_and(|ticket| ticket.answers(a)) {
        return;
    }
    let valid = r.error.is_none()
        && r.kind == KIND
        && d.addresses.pages[s.branch]
            .page
            .as_ref()
            .is_some_and(|p| same_snapshot(p, &r.data));
    let prepared = valid
        .then(|| prepare(s, &r.data, &d.wallet, s.branch))
        .flatten();
    let Some(s) = &mut a.wallets.detail.addresses.export else {
        return;
    };
    s.ticket = None;
    let Some(file) = prepared else {
        // The file and the list beside it always show the same state of the wallet.
        s.again = r.error.is_none() && s.moved.again(false);
        if s.again {
            a.wallets.detail.addresses.due = Some(Instant::now());
        } else {
            s.error = Some(t("connections:explorer.changed"));
        }
        return;
    };
    s.moved = Moved::default();
    s.prepared = Some(Rc::new(file));
}

/// The wallet changed: a file made before is not written any more, and made again.
pub(super) fn outdated(a: &mut App) {
    if let Some(s) = &mut a.wallets.detail.addresses.export {
        let asked = s.ticket.take().is_some() | s.prepared.take().is_some();
        s.again |= asked;
        s.outdated |= s.choosing;
    }
}

pub(super) fn poll(a: &mut App, tx: &mut Tx) -> bool {
    let list = &a.wallets.detail.addresses;
    let read = list.due.is_none() && list.pages.iter().all(|p| p.pending.is_none());
    if let Some(s) = &mut a.wallets.detail.addresses.export
        && read
        && std::mem::take(&mut s.again)
    {
        request(a);
    }
    let Some(s) = a.wallets.detail.addresses.export.as_mut() else {
        return false;
    };
    if s.choosing {
        return false;
    }
    let Some(file) = &s.prepared else {
        return false;
    };
    s.choosing = true;
    let requested = Rc::downgrade(file);
    let dialog = rune::FileDialogOptions {
        title: t("connections:explorer.export"),
        file_name: Some(file.name.clone()),
        ..Default::default()
    }
    .filter("CSV", &["csv"]);
    tx.save_file(dialog, move |a: &mut App, result, _| {
        if !active(a) {
            return;
        }
        let Some(s) = a.wallets.detail.addresses.export.as_mut() else {
            return;
        };
        let Some(file) = s
            .prepared
            .as_ref()
            .filter(|v| requested.ptr_eq(&Rc::downgrade(v)))
        else {
            if std::mem::take(&mut s.outdated) {
                s.choosing = false;
                if matches!(result, Ok(None)) {
                    (s.again, s.ticket, s.prepared) = (false, None, None);
                }
            }
            return;
        };
        let error = match result {
            Ok(None) => {
                close(a);
                return;
            }
            Ok(Some(path))
                if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("csv")) =>
            {
                match write_new(&path, file.bytes.as_bytes()) {
                    Ok(()) => {
                        close(a);
                        crate::toastopen::file_saved(a, &path, "wa-saved");
                        return;
                    }
                    Err(SaveError::DirectorySync) => "connections:explorer.syncFailed",
                    Err(SaveError::NotSaved(std::io::ErrorKind::AlreadyExists)) => {
                        "connections:explorer.exists"
                    }
                    Err(_) => "connections:explorer.writeError",
                }
            }
            _ => "connections:explorer.writeError",
        };
        s.error = Some(t(error));
        s.choosing = false;
        s.prepared = None;
    });
    true
}

fn state(a: &mut App) -> &mut State {
    a.wallets
        .detail
        .addresses
        .export
        .get_or_insert_with(Default::default)
}

pub(in crate::wallets::detail) fn mount(a: &App, tk: &Tk, layer: &mut Vec<El>) {
    let Some(s) = &a.wallets.detail.addresses.export else {
        return;
    };
    if !active(a) {
        return;
    }
    let title = t("connections:explorer.export");
    let mut body = col()
        .w_full()
        .gap(tk.r(0.875))
        .child(ui::dialog_header(tk, &title, ""));
    let busy = s.ticket.is_some() || s.prepared.is_some() || s.again;
    let mut buttons = vec![
        button(
            tk,
            "wa-cancel",
            Variant::Outline,
            Size::Sm,
            None,
            &t("common:actions.cancel"),
            true,
        )
        .on_press(close),
    ];
    if busy {
        body =
            body.child(ui::helper(tk, &t("connections:explorer.loading")).key("wa-export-loading"));
    } else {
        let tabs = [
            "connections:explorer.deposit",
            "connections:explorer.change",
        ]
        .into_iter()
        .enumerate()
        .map(|(branch, label)| {
            let tab = crate::ui::segment(
                tk,
                &format!("wa-export-{branch}"),
                t(label),
                s.branch == branch,
            );
            if a.wallets.detail.addresses.pages[branch].page.is_none() {
                tab.disabled(true)
            } else {
                tab.on_press(move |a: &mut App| state(a).branch = branch)
            }
        })
        .collect();
        body = body.child(crate::ui::segmented(tk, tabs));
        let field = |key: &str, label: &str, value: &TextEdit, access: ui::EditFn| {
            let label = t(label);
            col()
                .w(0.)
                .grow(1.)
                .gap(tk.r(0.375))
                .child(ui::label(tk, &label))
                .child(ui::input(tk, key, value, &label, "", access, false))
        };
        body = body.child(
            row()
                .w_full()
                .gap(tk.r(0.75))
                .child(field(
                    "wa-from",
                    "connections:explorer.from",
                    &s.from,
                    |a| &mut state(a).from,
                ))
                .child(field("wa-to", "connections:explorer.to", &s.to, |a| {
                    &mut state(a).to
                })),
        );
        if let Some((_, count)) = range(s) {
            body = body.child(ui::helper(
                tk,
                &tc("connections:explorer.count", count as usize, &[]),
            ));
        } else {
            body = body.child(crate::ui::error_line(
                tk,
                t("connections:explorer.rangeError"),
            ));
        }
        body = body.child(ui::helper(tk, &t("connections:explorer.disclosure")));
        if let Some(e) = &s.error {
            body = body.child(crate::ui::error_line(tk, e));
        }
        let enabled = range(s).is_some();
        let mut b = button(
            tk,
            "wa-continue",
            Variant::Default,
            Size::Sm,
            None,
            &t("common:actions.save"),
            enabled,
        );
        if enabled {
            b = b.on_press(request);
        }
        buttons.push(b);
    }
    body = body.child(
        ui::dialog_footer(tk, buttons)
            .key("wa-export-actions")
            .flex_wrap(),
    );
    ui::dialog(
        a,
        tk,
        layer,
        "wa-export",
        tk.r(29.),
        &title,
        body.key(if busy {
            "wa-export-progress"
        } else {
            "wa-export-options"
        }),
        close,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, inject, inject_ticket};

    fn test_wallet() -> App {
        let mut a = crate::app::tests::quiet_app();
        a.route = crate::app::Route("/connections/w".into());
        a.prefs.privacy = crate::app::Privacy::Normal;
        a.wallets.detail.wallet = "w".into();
        a.wallets.detail.generation = a.book_generation;
        a.sent.clear();
        a
    }

    #[test]
    fn bounded_inclusive_range_and_immutable_csv() {
        let mut a = test_wallet();
        scene(&mut a);
        open(&mut a);
        let mut page = a.wallets.detail.addresses.pages[1].page.clone().unwrap();
        let s = state(&mut a);
        assert_eq!(range(s), Some((0, 250)));
        s.from = TextEdit::new("10");
        for (to, expected) in [
            ("9", None),
            ("10", Some((10, 1))),
            ("1009", Some((10, 1000))),
            ("1010", None),
            ("2147483648", None),
        ] {
            s.to = TextEdit::new(to);
            assert_eq!(range(s), expected);
        }
        s.from = TextEdit::new("0");
        s.to = TextEdit::new("49");
        let file = prepare(s, &page, "w", 1).unwrap();
        assert_eq!(file.name, "bitcoin-change-0-49.csv");
        assert_eq!(file.bytes.lines().count(), 51);
        assert!(prepare(s, &page, "w", 0).is_none());
        page["rows"][3]["balance_sat"] = json!(7);
        assert_ne!(file.bytes, prepare(s, &page, "w", 1).unwrap().bytes);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(&file.name);
        write_new(&path, file.bytes.as_bytes()).unwrap();
        assert!(write_new(&path, b"other").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), file.bytes.as_bytes());
    }

    #[test]
    fn export_reads_the_chosen_unloaded_range_and_rejects_a_new_observer_epoch() {
        for changed in [false, true] {
            let mut a = test_wallet();
            scene(&mut a);
            open(&mut a);
            let s = state(&mut a);
            s.branch = 1;
            s.from = TextEdit::new("1200");
            s.to = TextEdit::new("1249");
            request(&mut a);
            let (kind, args) = a.sent.last().unwrap();
            assert_eq!(kind, KIND);
            assert_eq!(args["wallet"], "w");
            assert_eq!(args["export"], true);
            assert_eq!(args["index"], 1200);
            assert_eq!(args["count"], 50);
            assert_eq!(args["branch"], 1);
            let mut data = a.wallets.detail.addresses.pages[1].page.clone().unwrap();
            data["start"] = json!(1200);
            for (i, row) in data["rows"].as_array_mut().unwrap().iter_mut().enumerate() {
                row["index"] = json!(1200 + i);
            }
            if changed {
                data["epoch"] = json!(2);
            }
            crate::app::tests::drop_answers(&mut a);
            let id = a
                .pending
                .iter()
                .find(|(_, (tag, _, _))| *tag == TAG)
                .unwrap()
                .0
                .clone();
            answer(&mut a, &id, KIND, data);
            a.pump();
            let s = state(&mut a);
            assert!(s.ticket.is_none() && s.error.is_none());
            assert_eq!((s.again, s.prepared.is_some()), (changed, !changed));
            // The list behind it is read first, then the file for the same range.
            assert_eq!(a.wallets.detail.addresses.due.is_some(), changed);
            if changed {
                let count = |a: &App| a.sent.iter().filter(|(_, v)| v["export"] == true).count();
                assert!(!poll(&mut a, &mut Tx::default()));
                assert_eq!(count(&a), 1);
                a.wallets.detail.addresses.due = None;
                poll(&mut a, &mut Tx::default());
                assert_eq!(count(&a), 2);
                assert_eq!(a.sent.last().unwrap().1["index"], 1200);
            }
            assert!(a.read(KIND).is_none());
        }
    }

    /// A refresh, for example after a sync of Kassiber's own, reads the open list again. It
    /// neither leaves the tab nor drops the typed search or an open export.
    #[test]
    fn a_refresh_keeps_the_list_its_search_and_an_open_export() {
        let mut a = test_wallet();
        scene(&mut a);
        a.wallets.detail.addresses.input = TextEdit::new("7");
        exposure::request(&mut a);
        let keys = a.wallets.detail.addresses.exposure.as_mut().unwrap();
        keys.filter = exposure::Filter::Reused;
        let revision = keys.revision;
        open(&mut a);
        state(&mut a).to = TextEdit::new("33");
        super::follow(&mut a);
        // The list behind the open dialog is read as well.
        let sent = a.sent.len();
        assert!(super::super::poll(&mut a, &mut Tx::default()));
        assert_eq!(a.sent.len(), sent + 2);
        a.wallets.detail.addresses.due = Some(Instant::now());
        // What was known about its keys belongs to the wallet as it was.
        let keys = a.wallets.detail.addresses.exposure.as_ref().unwrap();
        assert!(keys.revision > revision && !keys.ready());
        assert!(keys.filter == exposure::Filter::Reused);
        let d = &a.wallets.detail;
        assert!(d.tab == Tab::Addresses && d.addresses.due.is_some());
        assert_eq!(d.addresses.input.text, "7");
        assert_eq!(d.addresses.export.as_ref().unwrap().to.text, "33");
        a.prefs.privacy = crate::app::Privacy::HideAll;
        super::follow(&mut a);
        assert!(a.wallets.detail.addresses.export.is_none());
    }

    /// A file made before the wallet changed is not written, and is made again. A place being
    /// chosen for it does not get a second picker beside it.
    #[test]
    fn a_file_of_the_wallet_as_it_was_is_made_again() {
        for choosing in [false, true] {
            let mut a = test_wallet();
            scene(&mut a);
            open(&mut a);
            let s = state(&mut a);
            s.prepared = Some(Rc::new(Prepared {
                name: "old.csv".into(),
                bytes: "old".into(),
            }));
            s.choosing = choosing;
            super::follow(&mut a);
            let s = state(&mut a);
            assert!(s.prepared.is_none() && s.again);
            assert_eq!((s.choosing, s.outdated), (choosing, choosing));
        }
    }

    #[test]
    fn cancelled_export_cannot_open_a_picker_after_reopening() {
        let mut a = test_wallet();
        scene(&mut a);
        open(&mut a);
        let data = a.wallets.detail.addresses.pages[0].page.clone().unwrap();
        let (id, ticket) = inject_ticket(&mut a, KIND, TAG);
        state(&mut a).ticket = Some(ticket);
        close(&mut a);
        open(&mut a);
        state(&mut a).to = TextEdit::new("49");
        answer(&mut a, &id, KIND, data);
        a.pump();
        assert!(state(&mut a).prepared.is_none());
        assert!(a.read(KIND).is_none());
    }

    fn queue_export(a: &mut App) {
        scene(a);
        open(a);
        let data = a.wallets.detail.addresses.pages[0].page.clone().unwrap();
        let (id, ticket) = inject_ticket(a, KIND, TAG);
        let s = state(a);
        s.to = TextEdit::new("49");
        s.ticket = Some(ticket);
        answer(a, &id, KIND, data);
    }

    const HIDE_WALLET: &[fn(&mut App)] = &[
        |a| a.shell.settings_open = true,
        |a| a.ov.add_open = true,
        |a| a.shell.switching_profile = Some("other".into()),
        |a| {
            inject(a, "ui.profiles.switch", "books.switch");
        },
        |a| {
            inject(a, "ui.projects.select", "shell.select");
        },
        |a| {
            inject(a, "ui.projects.create", "shell.create");
        },
    ];

    #[test]
    fn hidden_wallet_rejects_late_answers_and_cannot_launch_a_prepared_picker() {
        for hide in HIDE_WALLET {
            let mut a = test_wallet();
            queue_export(&mut a);
            hide(&mut a);
            a.pump();
            assert!(state(&mut a).prepared.is_none());

            let mut a = test_wallet();
            queue_export(&mut a);
            a.pump();
            assert!(state(&mut a).prepared.is_some());
            hide(&mut a);
            assert!(!super::super::poll(&mut a, &mut Tx::default()));
            assert!(!state(&mut a).choosing);
        }
    }

    #[test]
    fn picker_answer_only_writes_while_wallet_remains_visible() {
        for hide in HIDE_WALLET.iter().copied().map(Some).chain([None]) {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("receive.csv");
            let size = (640., 400.);
            let mut rt = rune::App::new(rune::AppSpec::new("export", size, test_wallet, |_, _| {
                rune::el()
            }))
            .headless_runtime(size, rune::Env::new(true, 1.));
            rt.update(|a, tx| {
                queue_export(a);
                a.pump();
                assert!(super::super::poll(a, tx));
            });
            if let Some(hide) = hide {
                rt.update(|a, _| hide(a));
            }
            rt.resolve_file_dialog(Some(path.clone())).unwrap();
            rt.frame(1. / 60.);
            assert_eq!(path.exists(), hide.is_none());
        }
    }

    #[test]
    fn typing_searches_both_lists_without_resetting_the_query() {
        let mut a = test_wallet();
        scene(&mut a);
        let mut tx = Tx::default();
        a.wallets.detail.addresses.input = TextEdit::new("#42");
        search(&mut a);
        a.wallets.detail.addresses.due = Some(Instant::now() - std::time::Duration::from_millis(1));
        assert!(super::super::poll(&mut a, &mut tx));
        assert_eq!(a.sent.len(), 2);
        for (branch, (kind, args)) in a.sent.iter().enumerate() {
            assert_eq!(kind, KIND);
            assert_eq!(args["branch"], branch);
            assert_eq!(args["index"], 42);
            assert_eq!(args["count"], 50);
            assert_eq!(args["export"], false);
        }
        assert_eq!(a.wallets.detail.addresses.input.text, "#42");
        clear(&mut a);
        super::super::open(&mut a);
        assert_eq!(a.sent.last().unwrap().1["index"], 42);
        a.wallets.detail.addresses.input = TextEdit::default();
        a.wallets.detail.addresses.due = Some(Instant::now() - std::time::Duration::from_millis(1));
        assert!(super::super::poll(&mut a, &mut tx));
        assert_eq!(a.sent.last().unwrap().1["index"], 0);
    }
}
