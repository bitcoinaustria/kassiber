//! The "Ask this backend" card on a saved Bitcoin backend's page: the tip, fee estimates, the
//! mempool and (Bitcoin Core) sync progress, from `ui.backends.query`
//! (docs/reference/backends.md#asking-a-backend). Each answer is one press of its button;
//! opening the page asks nothing.

use rune::{El, row, text};
use serde_json::{Value, json};

use super::controls::{PressIf, muted};
use super::model::{Backend, Net};
use super::send;
use crate::app::{App, Reply};
use crate::i18n::{t, tr};
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};

const TAG: &str = "settings.backend_query";

/// The card's state; it starts over each time the backend page opens.
#[derive(Default)]
pub struct Node {
    /// The backend the last question went to, and which question.
    pub backend: String,
    pub question: Option<&'static str>,
    pub pending: bool,
    pub answer: Option<Result<Value, String>>,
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
    let n = &mut app.settings.backend.node;
    n.backend = backend.to_owned();
    n.question = Some(question);
    n.pending = true;
    n.answer = None;
    if !send(
        app,
        "ui.backends.query",
        json!({"question": question, "backend": backend}),
        TAG,
    ) {
        app.settings.backend.node.pending = false;
    }
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    if tag != TAG {
        return;
    }
    let n = &mut app.settings.backend.node;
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
                ("headers", &num(&a["headers"]).unwrap_or_else(dash)),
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

/// The card for a saved backend, or `None` when its kind has no questions.
pub fn card(app: &App, tk: &Tk, b: &Backend) -> Option<El> {
    let offered = questions(b)?;
    let n = &app.settings.backend.node;
    let mut buttons = row().w_full().gap(tk.r(0.5)).flex_wrap();
    for &q in offered {
        let name = b.name.clone();
        let label = t(&format!("settings:nodeCard.ask.{q}"));
        buttons = buttons.child(
            button(
                tk,
                &format!("set-be-ask-{q}"),
                Variant::Outline,
                Size::Xs,
                None,
                &label,
                !n.pending,
            )
            .press_if(!n.pending, move |a| ask(a, &name, q)),
        );
    }
    let mut children = vec![muted(tk, t("settings:nodeCard.explain")), buttons];
    let current = n.backend == b.name;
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
}
