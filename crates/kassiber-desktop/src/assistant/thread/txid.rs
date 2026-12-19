//! An assistant answer can propose a hash, never a row or a command.
//! Resolve only on click, against the active book, before opening details.
use crate::app::{App, Reply, Ticket, ToastTone};
use crate::assistant::chat::{Book, book_now};
use crate::i18n::t;
use crate::theme::Tk;
use crate::ui::button::{self, Size, Variant};
use rune::{El, col, row, text};
use serde_json::{Value, json};

pub(in crate::assistant) struct Lookup {
    ticket: Ticket,
    book: Book,
    hash: String,
}
pub(in crate::assistant) struct Choice {
    book: Book,
    rows: Vec<(String, String)>,
    truncated: bool,
}

pub(super) fn valid(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit())
}

pub(super) fn lookup(app: &mut App, hash: &str) {
    if !valid(hash) || app.locked {
        return;
    }
    let Some(book) = book_now(app) else {
        return;
    };
    let hash = hash.to_ascii_lowercase();
    let ticket = app.send_ticket(
        "ui.transactions.resolve",
        json!({"query":hash}),
        "assistant.txid",
    );
    app.assistant.thread.tx_lookup = Some(Lookup { ticket, book, hash });
}

fn candidates(data: &Value, hash: &str) -> Vec<(String, String)> {
    let tx = &data["transaction"];
    if !tx["externalId"]
        .as_str()
        .is_some_and(|s| s.eq_ignore_ascii_case(hash))
    {
        return vec![];
    }
    let Some(id) = tx["id"].as_str().filter(|s| !s.is_empty()) else {
        return vec![];
    };
    let mut rows = vec![(
        id.to_owned(),
        tx["account"].as_str().unwrap_or_default().to_owned(),
    )];
    for other in data["sharedExternalIdMatches"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if let Some(id) = other["transaction_id"].as_str().filter(|s| !s.is_empty())
            && other["external_id"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(hash))
        {
            let wallet = other["wallet"].as_str().unwrap_or_default();
            rows.push((id.to_owned(), wallet.to_owned()));
        }
    }
    rows
}

pub(super) fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    if tag != "assistant.txid"
        || !app
            .assistant
            .thread
            .tx_lookup
            .as_ref()
            .is_some_and(|l| l.ticket.answers(app))
    {
        return;
    }
    let Some(Lookup { book, hash, .. }) = app.assistant.thread.tx_lookup.take() else {
        return;
    };
    if app.locked || book_now(app).as_ref() != Some(&book) {
        return;
    }
    let d = &r.data;
    if r.error.is_some() {
        app.toast(
            ToastTone::Error,
            &t("assistant:insights.lookupFailed"),
            None,
            None,
        );
        return;
    }
    if d["workspaceId"] != book.0 || d["profileId"] != book.1 || d["query"] != hash {
        return;
    }
    let rows = candidates(d, &hash);
    let count = d["sharedExternalIdCount"].as_u64().unwrap_or(0) as usize;
    if rows.is_empty() {
        app.toast(
            ToastTone::Info,
            &t("assistant:insights.missing"),
            None,
            None,
        );
    } else if count == 1 && rows.len() == 1 {
        super::open_transaction(app, &rows[0].0);
    } else {
        app.assistant.thread.tx_choice = Some(Choice {
            book,
            truncated: count > rows.len(),
            rows,
        });
    }
}

pub(super) fn dialog(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    let Some(choice) = &app.assistant.thread.tx_choice else {
        return;
    };
    if book_now(app).as_ref() != Some(&choice.book) {
        return;
    }
    let close = |a: &mut App| a.assistant.thread.tx_choice = None;
    let title = t("assistant:insights.choose");
    let mut list = col()
        .w_full()
        .gap(tk.r(0.375))
        .max_h(app.shell.window_h * 0.55)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        });
    for (i, (id, name)) in choice.rows.iter().enumerate() {
        let (id, book) = (id.clone(), choice.book.clone());
        let label = if app.prefs.hide_sensitive() {
            format!("{} {}", crate::theme::MASK, i + 1)
        } else {
            format!("{} · {}", name, id.chars().take(10).collect::<String>())
        };
        list = list.child(
            button::button(
                tk,
                format!("asst-match-{i}"),
                Variant::Outline,
                Size::Sm,
                None,
                &label,
                true,
            )
            .on_press(move |a: &mut App| {
                close(a);
                if !a.locked && book_now(a).as_ref() == Some(&book) {
                    super::open_transaction(a, &id)
                }
            }),
        );
    }
    if choice.truncated {
        list = list.child(
            text(t("assistant:insights.truncated"))
                .font(tk.txs(400.0))
                .color(tk.muted_fg),
        );
    }
    let dialog = col()
        .key("asst-match-dialog")
        .w_full()
        .max_w(tk.r(26.0))
        .padding(tk.r(1.0))
        .gap(tk.r(0.75))
        .radius(tk.r(0.625))
        .fill(tk.background)
        .border(1.0, tk.border)
        .role("dialog")
        .label(title.clone())
        .modal(true, close)
        .child(text(title).font(tk.tsm(600.0)).color(tk.fg))
        .child(list)
        .child(
            button::button(
                tk,
                "asst-match-close",
                Variant::Ghost,
                Size::Sm,
                None,
                &t("common:actions.close"),
                true,
            )
            .on_press(close),
        );
    layer.push(
        crate::shell::window_backdrop("asst-match-scrim", crate::shell::dialog_wash(tk))
            .on_press(close)
            .role("none"),
    );
    layer.push(
        row()
            .key("asst-match-layer")
            .pin(
                Some(0.0),
                Some(crate::shell::window_top_inset()),
                Some(0.0),
                Some(0.0),
            )
            .center()
            .padding(tk.r(1.0))
            .child(dialog),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(app: &mut App, hash: &str) -> String {
        lookup(app, hash);
        app.pending
            .iter()
            .find(|(_, (tag, _, _))| *tag == "assistant.txid")
            .unwrap()
            .0
            .clone()
    }

    fn answer(app: &mut App, request: &str, hash: &str, profile: &str, count: usize) {
        app.deliver_as(
            "assistant.txid",
            request,
            Reply {
                kind: "ui.transactions.resolve".into(),
                data: json!({"query":hash,"workspaceId":"w","profileId":profile,
                "sharedExternalIdCount":count,"transaction":{"id":"row","externalId":hash}}),
                error: None,
                error_detail: Value::Null,
                elapsed: std::time::Duration::ZERO,
            },
        );
    }

    #[test]
    fn only_a_current_unique_lookup_opens_details_without_navigating() {
        let hash = "a".repeat(64);
        let mut app = crate::assistant::chat::tests::ready_app();
        let stale = request(&mut app, &hash);
        lookup(&mut app, &hash);
        let current = app
            .pending
            .iter()
            .find(|(id, (tag, _, _))| *tag == "assistant.txid" && **id != stale)
            .unwrap()
            .0
            .clone();
        answer(&mut app, &stale, &hash, "p", 1);
        assert!(app.detail.open.is_none());
        answer(&mut app, &current, &hash, "p", 1);
        assert!(app.detail.open.is_some());
        assert_eq!(app.route.0, "/reports");
    }

    #[test]
    fn foreign_replies_are_ignored_and_shared_ids_require_selection() {
        for (profile, count, choose) in [("foreign", 1, false), ("p", 2, true)] {
            let hash = "b".repeat(64);
            let mut app = crate::assistant::chat::tests::ready_app();
            let id = request(&mut app, &hash);
            answer(&mut app, &id, &hash, profile, count);
            assert!(app.detail.open.is_none());
            assert_eq!(app.assistant.thread.tx_choice.is_some(), choose);
        }
    }

    #[test]
    fn shared_hash_keeps_both_local_rows_and_rejects_an_unrelated_id() {
        let hash = "a".repeat(64);
        let d = json!({"transaction":{"externalId":hash,"id":"a","account":"Cold"},"sharedExternalIdMatches":[{"transaction_id":"b","external_id":hash,"wallet":"Shop"},{"transaction_id":"x","external_id":"other"}]});
        assert_eq!(
            candidates(&d, &hash),
            [("a".into(), "Cold".into()), ("b".into(), "Shop".into())]
        );
        assert!(candidates(&d, "other").is_empty());
    }
}
