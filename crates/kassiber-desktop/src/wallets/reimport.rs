//! Re-import feedback (docs/reference/imports.md#re-importing-a-newer-export): an import's
//! counts (new, already in the book, updated) and the values the book kept, and the refusal for
//! rows that look like a stored row with its two answers.
//!
//! The daemon decides; this module only reads its results and draws them. Tags: none of its own
//! (the dialog and the exchange card send the requests).

use rune::{El, col, row, text};
use serde_json::Value;

use crate::app::App;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};
use crate::ui::ic;
use crate::wallets::add::btcpay::form::xs;

/// An import's or sync's counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Rows imported.
    pub new: u64,
    /// Rows the book already had and left as they were.
    pub known: u64,
    /// Rows the book had and the import enriched.
    pub updated: u64,
}

/// `updated`, or the length of `updated_records` for a result that does not name it; `None`
/// when the result says neither (not an import result).
pub fn updated(r: &Value) -> Option<u64> {
    r.get("updated").and_then(Value::as_u64).or_else(|| {
        r.get("updated_records")
            .and_then(Value::as_array)
            .map(|a| a.len() as u64)
    })
}

impl Counts {
    pub fn of(r: &Value) -> Counts {
        let n = |k: &str| r.get(k).and_then(Value::as_u64).unwrap_or(0);
        Counts {
            new: n("imported"),
            known: n("unchanged"),
            updated: updated(r).unwrap_or(0),
        }
    }

    /// "3 new · 120 already in the book · 2 updated" (the last two only when above zero).
    pub fn text(&self) -> String {
        let mut parts = vec![tc("connections:reimport.new", self.new as usize, &[])];
        if self.known > 0 {
            parts.push(tc("connections:reimport.known", self.known as usize, &[]));
        }
        if self.updated > 0 {
            parts.push(tc(
                "connections:reimport.updated",
                self.updated as usize,
                &[],
            ));
        }
        parts.join(" · ")
    }
}

/// The values an import found different from the book and did not write, as one line.
pub fn corrections_line(r: &Value) -> Option<String> {
    let n = r
        .get("corrections_ignored")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    (n > 0).then(|| tc("connections:reimport.corrections", n, &[]))
}

/// What an import that met changed rows did with them, as one line.
pub fn changed_line(r: &Value) -> Option<String> {
    let c = r.get("changed_rows").filter(|c| c.is_object())?;
    let n = c["reidentified"].as_u64().unwrap_or(0) + c["corrected"].as_u64().unwrap_or(0);
    if n == 0 {
        return None;
    }
    let key = match c["action"].as_str()? {
        "skip" => "connections:reimport.keptRows",
        "import" => "connections:reimport.importedRows",
        _ => return None,
    };
    Some(tc(key, n as usize, &[]))
}

/// Where an import went when another wallet already held the account's rows (`merged_into`):
/// that wallet, and the copies the named wallet still keeps.
pub fn merged_lines(r: &Value) -> Vec<String> {
    let mut out = vec![];
    let merged = r.get("merged_into").filter(|m| m.is_object());
    if let Some((wallet, from, m)) =
        merged.and_then(|m| Some((m["wallet"].as_str()?, m["requested_wallet"].as_str()?, m)))
    {
        out.push(tr(
            "connections:add.summary.mergedInto",
            &[("wallet", wallet)],
        ));
        let left = m["duplicates_left_in_requested_wallet"]
            .as_u64()
            .unwrap_or(0);
        if left > 0 {
            out.push(tc(
                "connections:add.summary.mergedLeft",
                left as usize,
                &[("wallet", from)],
            ));
        }
    }
    // Rows another wallet of the account held: filled in there, not stored again.
    let elsewhere = r["already_in_other_wallets"].as_u64().unwrap_or(0);
    if elsewhere > 0 {
        out.push(tc(
            "connections:add.summary.inOtherWallets",
            elsewhere as usize,
            &[],
        ));
    }
    out
}

/// The user's answer to a refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Skip,
    Import,
}

impl Answer {
    pub fn as_str(self) -> &'static str {
        match self {
            Answer::Skip => "skip",
            Answer::Import => "import",
        }
    }
}

/// A bounded projection of the daemon's examples. Never display raw rows,
/// references or provider messages as part of the decision.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Example {
    date: String,
    asset: String,
    amount: [String; 2],
    fee: [String; 2],
}

impl Example {
    fn of(row: &Value) -> Option<Self> {
        let date = row["occurred_at"].as_str()?.get(..10)?;
        let asset = row["asset"].as_str()?;
        if !date.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        }) || asset.is_empty()
            || asset.len() > 24
            || !asset
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b"._-".contains(&b))
        {
            return None;
        }
        // Keep exact decimal strings, including the core's exponent for
        // small quantities. A withheld value must never read as zero.
        let number = |name: &str| {
            let raw = row[name].as_str().filter(|s| s.len() <= 24)?;
            let mantissa = match raw.split_once(['e', 'E']) {
                Some((n, exponent)) => {
                    exponent.parse::<i8>().ok()?;
                    n
                }
                None => raw,
            };
            let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
            let (whole, part) = mantissa.split_once('.').unwrap_or((mantissa, "0"));
            (digits(whole) && digits(part)).then(|| raw.to_owned())
        };
        let amount = [number("stored_amount")?, number("file_amount")?];
        let fee = [number("stored_fee")?, number("file_fee")?];
        let same = amount[0] == amount[1] && fee[0] == fee[1];
        match (row["kind"].as_str()?, same) {
            ("corrected", false) | ("reidentified", true) => Some(Self {
                date: date.to_owned(),
                asset: asset.to_owned(),
                amount,
                fee,
            }),
            _ => None,
        }
    }

    fn lines(&self, out: &mut Vec<String>) {
        let date = crate::format::Day::parse(&self.date)
            .filter(|_| !crate::format::is_unknown_time(&self.date))
            .map(crate::format::Day::numeric_ui)
            .unwrap_or_else(|| crate::format::tx_date(&self.date, true));
        let value = |s: &str| format!("{} {}", crate::format::decimal_input(s), self.asset);
        let mut changed = false;
        for (key, [stored, incoming]) in [
            ("connections:reimport.refusal.amount", &self.amount),
            ("connections:reimport.refusal.fee", &self.fee),
        ] {
            if stored != incoming {
                out.push(tr(
                    key,
                    &[
                        ("date", &date),
                        ("stored", &value(stored)),
                        ("incoming", &value(incoming)),
                    ],
                ));
                changed = true;
            }
        }
        if !changed {
            out.push(tr(
                "connections:reimport.refusal.otherId",
                &[("date", &date), ("amount", &value(&self.amount[0]))],
            ));
        }
    }
}

/// An `import_changed_rows` refusal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub reidentified: u64,
    pub corrected: u64,
    digest: String,
    examples: Vec<Example>,
}

impl Refusal {
    /// The refusal in a failed request's error object, if it is one.
    pub fn of(error: &Value) -> Option<Refusal> {
        if error["code"].as_str() != Some("import_changed_rows") {
            return None;
        }
        // A persisted error code after reopening carries no actionable question.
        let details = &error["details"];
        let digest = details["changed_rows_digest"].as_str()?;
        if digest.len() != 43
            || !digest
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            return None;
        }
        let reidentified = details["reidentified"].as_u64().unwrap_or(0);
        let corrected = details["corrected"].as_u64().unwrap_or(0);
        (reidentified > 0 || corrected > 0).then(|| Refusal {
            reidentified,
            corrected,
            digest: digest.to_owned(),
            examples: details["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Example::of)
                .take(3)
                .collect(),
        })
    }

    /// The request again, with the answer.
    pub fn answered(&self, args: &Value, answer: Answer) -> Value {
        let mut args = args.clone();
        if let Some(map) = args.as_object_mut() {
            map.insert("changed_rows".into(), Value::from(answer.as_str()));
            map.insert(
                "changed_rows_digest".into(),
                Value::from(self.digest.as_str()),
            );
        }
        args
    }

    fn lines(&self, hide_sensitive: bool) -> Vec<String> {
        let mut out = vec![];
        if self.reidentified > 0 {
            out.push(tc(
                "connections:reimport.refusal.reidentified",
                self.reidentified as usize,
                &[],
            ));
        }
        if self.corrected > 0 {
            out.push(tc(
                "connections:reimport.refusal.corrected",
                self.corrected as usize,
                &[],
            ));
        }
        if !self.examples.is_empty() {
            if hide_sensitive {
                out.push(t("connections:reimport.refusal.masked"));
            } else {
                if self.reidentified.saturating_add(self.corrected) > self.examples.len() as u64 {
                    out.push(t("connections:reimport.refusal.more"));
                }
                for example in &self.examples {
                    example.lines(&mut out);
                }
            }
        }
        out
    }
}

/// The answer re-sends the request. Only file imports have an import run to undo.
pub fn refusal_view(
    app: &App,
    tk: &Tk,
    key: &str,
    r: &Refusal,
    sync: bool,
    pending: bool,
    answer: impl Fn(&mut App, Answer) + Clone + 'static,
) -> El {
    let mut c = col()
        .key(key.to_owned())
        .w_full()
        .padding(tk.r(0.75))
        .gap(tk.r(0.5))
        .radius(tk.r(0.375))
        .border(1.0, tk.border.alpha(tk.border.a * 0.6))
        .border_layout()
        .role("alert")
        .label(t("connections:reimport.refusal.title"))
        .child(
            row()
                .gap(tk.r(0.375))
                .center_y()
                .child(ic(&I::COINS, tk.r(0.875), tk.fg))
                .child(
                    text(t("connections:reimport.refusal.title"))
                        .font(tk.txs(500.0))
                        .color(tk.fg)
                        .wrap()
                        .min_w(0.0),
                ),
        );
    for line in r.lines(app.prefs.hide_sensitive()) {
        c = c.child(xs(tk, line, tk.fg));
    }
    c = c.child(xs(
        tk,
        t(if sync {
            "connections:reimport.refusal.bodySync"
        } else {
            "connections:reimport.refusal.body"
        }),
        tk.muted_fg,
    ));
    let mut buttons = row().w_full().gap(tk.r(0.5)).flex_wrap();
    for (answer_key, which) in [("skip", Answer::Skip), ("import", Answer::Import)] {
        let mut b = button(
            tk,
            format!("{key}-{answer_key}"),
            Variant::Outline,
            Size::Sm,
            None,
            &t(&format!("connections:reimport.refusal.{answer_key}")),
            !pending,
        );
        if !pending {
            let answer = answer.clone();
            b = b.on_press(move |a: &mut App| answer(a, which));
        }
        buttons = buttons.child(b);
    }
    c.child(buttons)
}

/// A toast body: "<label>: 3 new · 120 already in the book", then the kept values.
pub fn toast_body(label: &str, r: &Value) -> String {
    let mut body = tr(
        "connections:reimport.toast",
        &[("label", label), ("counts", &Counts::of(r).text())],
    );
    let lines: Vec<String> = merged_lines(r)
        .into_iter()
        .chain([changed_line(r), corrections_line(r)].into_iter().flatten())
        .collect();
    if !lines.is_empty() {
        body.push_str(". ");
        body.push_str(&lines.join(" "));
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_review_compares_exact_values_without_exposing_provider_ids() {
        let row = json!({
            "kind":"corrected", "occurred_at":"2025-01-02T10:00:00Z", "asset":"BTC",
            "stored_amount":"0.12345678901", "file_amount":"0.12345678902",
            "stored_fee":"0.0001", "file_fee":"0.0002", "external_id":"private-id"
        });
        let mut malformed = row.clone();
        malformed["file_amount"] = json!("private-response");
        let question = Refusal::of(&json!({
            "code":"import_changed_rows",
            "details":{"corrected":2,"changed_rows_digest":"a".repeat(43),"rows":[row,malformed]}
        }))
        .unwrap();
        let visible = question.lines(false).join("\n");
        assert!(visible.contains("2025-01-02") && visible.contains("BTC"));
        assert!(visible.contains("0.12345678901") && visible.contains("0.12345678902"));
        assert!(visible.contains("0.0001") && visible.contains("0.0002"));
        assert!(!visible.contains("private"));
        let masked = question.lines(true).join("\n");
        assert!(!masked.contains("2025") && !masked.contains("BTC") && !masked.contains("0."));
        let previous = crate::i18n::lang();
        crate::i18n::set_lang(crate::i18n::Lang::De);
        let german = question.lines(false).join("\n");
        crate::i18n::set_lang(previous);
        assert!(german.contains("02.01.2025"));
        assert!(german.contains("0,12345678901") && german.contains("0,0002"));
    }

    #[test]
    fn reidentified_examples_are_bounded_and_do_not_change_the_answer() {
        let row = json!({
            "kind":"reidentified", "occurred_at":"2025-01-02T00:00:00Z", "asset":"ETH",
            "stored_amount":"2.75", "file_amount":"2.75", "stored_fee":"0", "file_fee":"0"
        });
        let digest = "d".repeat(43);
        let question = Refusal::of(&json!({
            "code":"import_changed_rows",
            "details":{"reidentified":80,"changed_rows_digest":digest,"rows":vec![row;20]}
        }))
        .unwrap();
        let visible = question.lines(false).join("\n");
        assert!(visible.contains("80"));
        assert_eq!(visible.matches("2.75 ETH").count(), 3);
        assert_eq!(
            question.answered(&json!({}), Answer::Import),
            json!({"changed_rows":"import","changed_rows_digest":digest})
        );
    }

    #[test]
    fn only_the_changed_rows_refusal_is_offered_answers() {
        let mut e =
            json!({"code": "import_changed_rows", "details": {"reidentified": 12, "corrected": 1}});
        assert_eq!(Refusal::of(&e), None);
        e["details"]["changed_rows_digest"] = json!("d".repeat(43));
        let r = Refusal::of(&e).unwrap();
        assert_eq!(
            r,
            Refusal {
                reidentified: 12,
                corrected: 1,
                digest: "d".repeat(43),
                examples: vec![],
            }
        );
        let lines = r.lines(false);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("12") && lines[1].contains('1'));
        assert_eq!(Refusal::of(&json!({"code": "validation"})), None);
        let args = r.answered(&json!({"wallet": "w"}), Answer::Skip);
        assert_eq!(
            args,
            json!({"wallet": "w", "changed_rows": "skip", "changed_rows_digest": "d".repeat(43)})
        );
    }
}
