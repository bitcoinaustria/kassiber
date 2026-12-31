//! Wallet matches are an opt-in disclosure for a single deposit.
use super::*;
use crate::theme::Tk;
use crate::ui::button::Variant;
use rune::{El, col, text};

pub(super) const KIND: &str = "ui.source_funds.wallet_matches";
const TAG: &str = "provenance.sof.wallet_matches";

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Mode {
    #[default]
    Path,
    History,
    /// The chosen proof no longer fits. Require a fresh choice before Save.
    Changed,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Disclosure {
    Path,
    History,
}

#[derive(PartialEq, Eq, serde::Deserialize)]
struct Gaps {
    stated: bool,
    unknown: bool,
}

#[derive(Default)]
pub(super) struct Matches {
    /// The deposit the answer is about, and the request for it.
    deposit: String,
    ticket: Option<crate::app::Ticket>,
    checked: bool,
    history: Option<Gaps>,
    stale: bool,
    mode: Mode,
    failed: bool,
}

impl Matches {
    pub(super) fn disclosure(&self, deposit: &str) -> Option<Disclosure> {
        if self.deposit != deposit {
            return Some(Disclosure::Path);
        }
        if self.mode != Mode::Path && (self.ticket.is_some() || self.failed || self.stale) {
            return None;
        }
        match self.mode {
            Mode::History => self.history.as_ref().map(|_| Disclosure::History),
            Mode::Changed => None,
            Mode::Path => Some(Disclosure::Path),
        }
    }

    fn update(&mut self, data: &Value) {
        self.checked = true;
        let Ok(history) = serde_json::from_value::<Option<Gaps>>(data["history"].clone()) else {
            self.failed = true;
            return;
        };
        self.failed = false;
        if self.mode == Mode::History && self.history != history {
            self.mode = Mode::Changed;
        }
        self.history = history;
    }

    /// Asks again the next time, after a sync or a changed link.
    pub(super) fn outdated(&mut self) {
        self.stale = true;
    }

    pub(super) fn waits(&self, deposit: &str) -> bool {
        self.disclosure(deposit).is_none()
    }

    pub(super) fn include(&self, deposit: &str, args: &mut Value) {
        if self.disclosure(deposit) == Some(Disclosure::History) {
            args["wallet_history"] = json!(true);
        }
    }
}

/// Withdrawing the proof also drops any pending local lookup.
pub(super) fn toggle_proof(app: &mut App) {
    let Some(c) = app.provenance.sof.case.as_mut() else {
        return;
    };
    c.proof = !c.proof;
    if c.proof {
        ask(app);
    } else {
        c.matches = Matches::default();
    }
}

/// Asks once per deposit and state of the book. The question stays on this computer.
pub(super) fn ask(app: &mut App) {
    let deposit = selected_tx_id(app);
    let Some(c) = app.provenance.sof.case.as_ref() else {
        return;
    };
    let same = c.matches.deposit == deposit;
    let known = same && !c.matches.stale && (c.matches.checked || c.matches.ticket.is_some());
    if deposit.is_empty() || known {
        return;
    }
    let args = json!({"transaction": deposit, "expected_scope": app.expected_scope()});
    let ticket = app.send_ticket(KIND, args, TAG);
    if let Some(c) = app.provenance.sof.case.as_mut() {
        let kept = std::mem::take(&mut c.matches);
        c.matches = Matches {
            deposit,
            ticket: Some(ticket),
            stale: false,
            ..if same { kept } else { Matches::default() }
        };
    }
}

pub(super) fn reply(app: &mut App, r: &Reply) {
    let case = app.provenance.sof.case.as_ref();
    let ticket = case.and_then(|c| c.matches.ticket.as_ref());
    if !ticket.is_some_and(|ticket| ticket.answers(app)) {
        return;
    }
    if let Some(c) = app.provenance.sof.case.as_mut() {
        c.matches.ticket = None;
        if r.error.is_some() {
            c.matches.checked = true;
            c.matches.failed = true;
            return;
        }
        c.matches.update(&r.data);
    }
}

fn label(key: &str) -> String {
    t(&format!("sourceFunds:matches.{key}"))
}

pub(super) fn option(app: &App, tk: &Tk, c: &Case, layer: &mut Vec<El>) -> Option<El> {
    let matches = &c.matches;
    if !c.proof || matches.deposit != selected_tx_id(app) {
        return None;
    }
    let mut choices = vec![("path".into(), label("plain"), false)];
    if matches.history.is_some() {
        choices.push(("history".into(), label("history"), false));
    }
    if choices.len() == 1 && matches.mode != Mode::Changed {
        return None;
    }
    let current = match matches.mode {
        Mode::Path => "path",
        Mode::History => "history",
        Mode::Changed => "",
    };
    let select = kit::select(
        app,
        tk,
        layer,
        "wallet-proof",
        &label("evidence"),
        choices,
        current,
        &label("choose"),
        tk.r(2.25),
        |a, v| {
            if let Some(c) = a.provenance.sof.case.as_mut() {
                c.matches.mode = match v {
                    "history" => Mode::History,
                    _ => Mode::Path,
                };
            }
        },
    );
    let mut out = col()
        .w_full()
        .max_w(tk.r(34.))
        .gap(tk.r(0.75))
        .child(kit::field(tk, &label("evidence"), select));
    let note = |key| {
        text(label(key))
            .font(tk.txs(400.))
            .color(tk.muted_fg)
            .wrap()
    };
    if matches.mode == Mode::Path {
        return Some(out);
    }
    if matches.mode == Mode::Changed {
        return Some(out.child(note("changed")));
    }
    if matches.ticket.is_some() || matches.stale {
        return Some(out.child(note("checking")));
    }
    if matches.failed {
        let retry = crate::ui::button::button(
            tk,
            "sof-retry-matches",
            Variant::Link,
            crate::ui::button::Size::Xs,
            None,
            &t("sourceFunds:journey.retry"),
            true,
        )
        .on_press(|a: &mut App| {
            if let Some(c) = a.provenance.sof.case.as_mut() {
                c.matches.outdated();
            }
            ask(a);
        });
        return Some(out.child(note("unavailable")).child(retry));
    }
    let gaps = matches.history.as_ref()?;
    out = out.child(note("historyAbout").key("sof-wallet-matches"));
    if gaps.stated || gaps.unknown {
        out = out.child(note("gaps"));
    }
    Some(out)
}

pub(super) fn scene(app: &mut App) {
    if let Some(c) = app.provenance.sof.case.as_mut() {
        c.proof = true;
    }
    ask(app);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let waiting = |app: &App| {
        let case = app.provenance.sof.case.as_ref();
        case.is_some_and(|c| c.matches.ticket.is_some())
    };
    while waiting(app) && std::time::Instant::now() < deadline {
        app.pump();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    if let Some(c) = app.provenance.sof.case.as_mut()
        && c.matches.history.is_some()
    {
        c.matches.mode = Mode::History;
    }
}

#[cfg(test)]
pub(super) fn changed(deposit: &str) -> Matches {
    Matches {
        deposit: deposit.into(),
        mode: Mode::Changed,
        ..Matches::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_current_explicit_choice_discloses_matches() {
        let mut matches = Matches::default();
        let data = json!({"history":{"unknown":false,"stated":false}});
        matches.update(&data);
        let args = |m: &Matches| {
            let mut args = json!({"proof":true});
            m.include("", &mut args);
            args
        };
        assert_eq!(args(&matches), json!({"proof":true}));
        matches.mode = Mode::History;
        assert_eq!(args(&matches), json!({"proof":true,"wallet_history":true}));
        matches.outdated();
        assert!(matches.waits(""));
        matches.stale = false;
        matches.update(&data);
        assert!(!matches.waits(""));
        matches.update(&json!({"history":{"unknown":true,"stated":false}}));
        assert!(matches.waits(""));
        assert!(!matches.waits("other"));
    }

    #[test]
    fn withdrawing_or_finishing_the_proof_discards_the_choice() {
        let mut app = crate::app::tests::quiet_app();
        let mut case = Case::new(&Draft::default(), "");
        case.proof = true;
        case.matches
            .update(&json!({"history":{"unknown":false,"stated":true}}));
        case.matches.mode = Mode::History;
        app.provenance.sof.case = Some(case);
        let case = app.provenance.sof.case.as_mut().unwrap();
        case.exporting = Some((false, "current".into(), None));
        assert!(!end_export(&mut app, "old"));
        assert_eq!(
            app.provenance
                .sof
                .case
                .as_ref()
                .unwrap()
                .matches
                .disclosure(""),
            Some(Disclosure::History)
        );
        assert!(end_export(&mut app, "current"));
        let case = app.provenance.sof.case.as_mut().unwrap();
        assert_eq!(case.matches.disclosure(""), Some(Disclosure::Path));
        case.matches
            .update(&json!({"history":{"unknown":false,"stated":true}}));
        case.matches.mode = Mode::History;
        toggle_proof(&mut app);
        let case = app.provenance.sof.case.as_ref().unwrap();
        assert!(!case.proof && !case.matches.checked);
        assert_eq!(case.matches.disclosure(""), Some(Disclosure::Path));
    }

    #[test]
    fn another_deposit_is_asked_about_once_and_starts_with_the_path_only() {
        let mut app = crate::app::tests::quiet_app();
        let mut case = Case::new(&Draft::default(), "");
        case.matches = changed("old");
        app.provenance.sof.case = Some(case);
        let preview = &mut app.provenance.sof.preview;
        preview.current = "key".into();
        let shown = json!({"target": {"transaction_id": "new"}});
        preview.cache.insert("key".into(), shown);
        app.sent.clear();
        ask(&mut app);
        ask(&mut app);
        assert_eq!(app.sent.len(), 1);
        assert_eq!(
            (app.sent[0].0.as_str(), &app.sent[0].1["transaction"]),
            (KIND, &json!("new"))
        );
        let matches = &app.provenance.sof.case.as_ref().unwrap().matches;
        assert!(matches.mode == Mode::Path && !matches.checked && !matches.waits("new"));
    }

    #[test]
    fn only_the_answer_to_its_own_question_counts() {
        use crate::app::tests::{answer, drop_answers};
        let mut app = crate::app::tests::quiet_app();
        let asked = |app: &mut App, keep: bool| {
            app.pending.clear();
            let ticket = app.send_ticket(KIND, json!({}), TAG);
            let mut case = Case::new(&Draft::default(), "deposit");
            case.matches.ticket = keep.then_some(ticket);
            app.provenance.sof.case = Some(case);
            drop_answers(app);
            let id = app.pending.keys().next().unwrap().clone();
            answer(app, &id, KIND, json!({"history": null}));
            app.pump();
            let case = app.provenance.sof.case.as_ref().unwrap();
            case.matches.checked
        };
        assert!(asked(&mut app, true));
        // The case was left and opened again before the answer came.
        assert!(!asked(&mut app, false));
    }
}
