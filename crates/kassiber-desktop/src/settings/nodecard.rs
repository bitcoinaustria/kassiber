//! The "Ask this backend" card on a saved Bitcoin backend's page: the tip, fee estimates, the
//! mempool and (Bitcoin Core) sync progress, from `ui.backends.query`
//! (docs/reference/backends.md#asking-a-backend). Each answer is one press of its button;
//! opening the page asks nothing.

use rune::{El, row, text};
use serde_json::{Value, json};

use super::controls::{PressIf, muted};
use super::model::{Backend, Net};
use crate::app::{App, Reply, Ticket};
use crate::i18n::{t, tr};
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};

const TAG: &str = "settings.backend_query";

/// The card's state; it starts over each time the backend page opens.
#[derive(Default)]
pub struct Node {
    /// The backend ID the last question went to, and which question.
    pub backend: String,
    pub question: Option<&'static str>,
    pub pending: bool,
    pub answer: Option<Result<Value, String>>,
    /// The claim on the running query's answer ([`App::send_ticket`]): dropped when the
    /// page switches backends or closes, or when a newer query is sent.
    pub ticket: Option<Ticket>,
}

/// The questions the card offers for a backend kind; `None` for one it cannot ask.
fn questions(b: &Backend) -> Option<&'static [&'static str]> {
    if b.net_kind != Net::Btc || b.chain.as_deref().is_some_and(|c| c != "bitcoin") {
        return None;
    }
    match b
        .kind
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "bitcoinrpc" => Some(&["tip", "sync_status", "fees", "mempool"]),
        "esplora" | "mempool" | "electrum" => Some(&["tip", "fees", "mempool"]),
        _ => None,
    }
}

fn ask(app: &mut App, backend: &str, question: &'static str) {
    let ticket = app.send_ticket(
        "ui.backends.query",
        json!({"question": question, "backend": backend}),
        TAG,
    );
    let n = &mut app.settings.backend.node;
    n.backend = backend.to_owned();
    n.question = Some(question);
    n.pending = true;
    n.answer = None;
    n.ticket = Some(ticket);
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    if tag != TAG {
        return;
    }
    if !app
        .settings
        .backend
        .node
        .ticket
        .as_ref()
        .is_some_and(|t| t.answers(app))
    {
        return;
    }
    let n = &mut app.settings.backend.node;
    n.ticket = None;
    n.pending = false;
    n.answer = Some(match &r.error {
        Some(e) => Err(e.clone()),
        None => Ok(r.data.clone()),
    });
}

fn num(v: &Value) -> Option<String> {
    match v {
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// One line per fact of an answer, in the user's words.
fn lines(question: &str, data: &Value) -> Vec<String> {
    if data["supported"] == json!(false) {
        return vec![data["reason"].as_str().unwrap_or_default().to_owned()];
    }
    let a = &data["answer"];
    let dash = || "–".to_owned();
    match question {
        "tip" => vec![
            tr(
                "settings:nodeCard.tipLine",
                &[
                    ("height", &num(&a["height"]).unwrap_or_else(dash)),
                    ("time", a["time"].as_str().unwrap_or("–")),
                ],
            ),
            a["hash"].as_str().unwrap_or_default().to_owned(),
        ],
        "sync_status" => vec![tr(
            "settings:nodeCard.syncLine",
            &[
                ("blocks", &num(&a["blocks"]).unwrap_or_else(dash)),
                ("headers", &num(&a["known_blocks"]).unwrap_or_else(dash)),
                (
                    "progress",
                    &a["verification_progress"]
                        .as_f64()
                        .map(|p| format!("{:.2}", p * 100.0))
                        .unwrap_or_else(dash),
                ),
            ],
        )],
        "fees" => {
            let mut out: Vec<String> = a["estimates"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|e| [1, 6, 144].contains(&e["target_blocks"].as_i64().unwrap_or(0)))
                .map(|e| {
                    tr(
                        "settings:nodeCard.feeLine",
                        &[
                            ("blocks", &num(&e["target_blocks"]).unwrap_or_else(dash)),
                            ("rate", &num(&e["sat_per_vb"]).unwrap_or_else(dash)),
                        ],
                    )
                })
                .collect();
            if let Some(min) = num(&a["mempool_min_sat_per_vb"]) {
                out.push(tr("settings:nodeCard.minFeeLine", &[("rate", &min)]));
            }
            out
        }
        "mempool" => vec![tr(
            "settings:nodeCard.mempoolLine",
            &[
                ("count", &num(&a["tx_count"]).unwrap_or_else(dash)),
                (
                    "mvb",
                    &a["vsize"]
                        .as_f64()
                        .map(|v| format!("{:.2}", v / 1_000_000.0))
                        .unwrap_or_else(dash),
                ),
            ],
        )],
        _ => Vec::new(),
    }
}

fn backend_id(b: &Backend) -> String {
    if b.id.is_empty() {
        b.name.clone()
    } else {
        b.id.clone()
    }
}

/// The card for a saved backend, or `None` when its kind has no questions.
pub fn card(app: &App, tk: &Tk, b: &Backend) -> Option<El> {
    let offered = questions(b)?;
    let n = &app.settings.backend.node;
    let id = backend_id(b);
    let mut buttons = row().w_full().gap(tk.r(0.5)).flex_wrap();
    for &q in offered {
        let query_id = id.clone();
        let label = t(&format!("settings:nodeCard.ask.{q}"));
        buttons = buttons.child(
            button(
                tk,
                format!("set-be-ask-{q}"),
                Variant::Outline,
                Size::Xs,
                None,
                &label,
                !n.pending,
            )
            .press_if(!n.pending, move |a| ask(a, &query_id, q)),
        );
    }
    let mut children = vec![muted(tk, t("settings:nodeCard.explain")), buttons];
    let current = n.backend == id;
    if current && n.pending {
        children.push(muted(tk, t("settings:nodeCard.asking")));
    } else if let (true, Some(q), Some(answer)) = (current, n.question, &n.answer) {
        match answer {
            Ok(data) => {
                for line in lines(q, data) {
                    children.push(text(line).font(tk.tsm(400.0)).color(tk.fg).wrap_anywhere());
                }
                children.push(muted(tk, t("settings:nodeCard.notEvidence")));
            }
            Err(e) => children.push(muted(tk, e.clone())),
        }
    }
    Some(super::subpage::side_card(
        tk,
        "set-be-node",
        Some(t("settings:nodeCard.title")),
        children,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backend(kind: &str, net: Net) -> Backend {
        Backend {
            name: "home".into(),
            kind: Some(kind.into()),
            net_kind: net,
            ..Backend::default()
        }
    }

    #[test]
    fn only_bitcoin_core_esplora_and_electrum_get_questions() {
        assert_eq!(
            questions(&backend("bitcoinrpc", Net::Btc)).unwrap().len(),
            4
        );
        assert_eq!(questions(&backend("electrum", Net::Btc)).unwrap().len(), 3);
        assert!(questions(&backend("electrum", Net::Liquid)).is_none());
        assert!(questions(&backend("lnd", Net::Ln)).is_none());
        assert!(questions(&backend("btcpay", Net::Btc)).is_none());
    }

    #[test]
    fn an_unsupported_answer_shows_its_reason() {
        let data = json!({"supported": false, "reason": "Not here."});
        assert_eq!(lines("sync_status", &data), vec!["Not here.".to_owned()]);
    }

    #[test]
    fn sync_status_reads_known_blocks() {
        let data = json!({
            "supported": true,
            "answer": {"blocks": 850000, "known_blocks": 850100, "verification_progress": 0.9999}
        });
        let rendered = lines("sync_status", &data);
        assert_eq!(rendered.len(), 1);
        assert!(rendered[0].contains("850000"), "{rendered:?}");
        assert!(rendered[0].contains("850100"), "{rendered:?}");
    }

    #[test]
    fn a_late_reply_from_another_backend_is_dropped() {
        let mut app = crate::app::tests::quiet_app();
        let (old_id, _old_ticket) =
            crate::app::tests::inject_ticket(&mut app, "ui.backends.query", TAG);
        let (new_id, new_ticket) =
            crate::app::tests::inject_ticket(&mut app, "ui.backends.query", TAG);
        app.settings.backend.node = Node {
            backend: "node-b".into(),
            question: Some("tip"),
            pending: true,
            answer: None,
            ticket: Some(new_ticket),
        };
        crate::app::tests::answer(
            &mut app,
            &old_id,
            "ui.backends.query",
            json!({"supported": true, "answer": {"height": 1}}),
        );
        app.pump();
        assert!(app.settings.backend.node.pending);
        assert!(app.settings.backend.node.answer.is_none());

        crate::app::tests::answer(
            &mut app,
            &new_id,
            "ui.backends.query",
            json!({"supported": true, "answer": {"height": 2}}),
        );
        app.pump();
        assert!(!app.settings.backend.node.pending);
        assert_eq!(
            app.settings.backend.node.answer,
            Some(Ok(json!({"supported": true, "answer": {"height": 2}})))
        );
    }

    #[test]
    fn a_renamed_backend_queries_by_id() {
        let mut b = backend("bitcoinrpc", Net::Btc);
        b.id = "core-home".into();
        b.name = "Living room node".into();
        assert_eq!(backend_id(&b), "core-home");
    }
}
