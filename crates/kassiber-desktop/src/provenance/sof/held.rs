//! Optional wallet evidence for one deposit. Sign externally. The two
//! messages and their edits are deliberately separate. None are saved in
//! the case, the user's book or the recipient's PDF.
use super::*;

mod history;
use crate::theme::Tk;
use crate::ui::button::{Variant, copied, copy_button};
use rune::{El, col, row, text};

pub(super) const KIND: &str = "ui.source_funds.signers";
pub(super) const TAG: &str = "provenance.sof.signers";
/// More wallets than this on one path are a day's work to sign for.
const MOST: usize = 4;

const FIELDS: [kit::EditFn; MOST] = [
    |a| signature(a, 0),
    |a| signature(a, 1),
    |a| signature(a, 2),
    |a| signature(a, 3),
];

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Mode {
    #[default]
    Path,
    History,
    Held,
    /// The chosen proof no longer fits. Require a fresh choice before Save.
    Changed,
}

/// Only public categories belong in the preview, even while the signing
/// worksheet is collapsed or sensitive values are hidden.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Disclosure {
    Path,
    History { dated: bool, partial: bool },
    Cutoff,
}

#[derive(Default)]
pub(super) struct Held {
    /// The deposit the answer is about, and the request for it.
    deposit: String,
    ticket: Option<crate::app::Ticket>,
    signers: Option<Value>,
    /// The book changed since that answer.
    stale: bool,
    mode: Mode,
    failed: bool,
    history: Option<history::History>,
    signatures: [TextEdit; MOST],
}

fn signature(app: &mut App, n: usize) -> &mut TextEdit {
    let case = app.provenance.sof.case.as_mut().expect("case");
    &mut case.held.signatures[n]
}

impl Held {
    pub(super) fn disclosure(&self, deposit: &str) -> Option<Disclosure> {
        if self.deposit != deposit {
            return Some(Disclosure::Path);
        }
        if self.mode != Mode::Path && (self.ticket.is_some() || self.failed || self.stale) {
            return None;
        }
        match self.mode {
            Mode::History => Some(self.history.as_ref()?.disclosure()),
            Mode::Held => Some(Disclosure::Cutoff),
            Mode::Changed => None,
            Mode::Path => Some(Disclosure::Path),
        }
    }

    fn update(&mut self, data: &Value) {
        self.failed = false;
        if self.signers.as_ref() == Some(data) {
            return;
        }
        if self.mode != Mode::Path {
            self.mode = Mode::Changed;
        }
        self.signatures = Default::default();
        self.history = history::History::read(&data["history"]);
        self.signers = Some(data.clone());
    }

    fn wallets(&self) -> &[Value] {
        let wallets = self.signers.as_ref().map(|s| model::arr(s, "wallets"));
        wallets
            .filter(|wallets| wallets.len() <= MOST)
            .unwrap_or_default()
    }

    /// Asks again the next time, after a sync or a changed link.
    pub(super) fn outdated(&mut self) {
        self.stale = true;
    }

    /// A rejected message stopped the export before any network request.
    /// Reopen only the same active worksheet, without starting another save.
    pub(super) fn correct_signature(&mut self, deposit: &str, error: &Value) -> bool {
        if self.mode != Mode::History
            || self.deposit != deposit
            || self.waits(deposit)
            || error["code"] != "proof_signature_invalid"
        {
            return false;
        }
        let Some(id) = error["details"]["key_id"].as_str() else {
            return false;
        };
        self.history.as_mut().is_some_and(|h| h.select_rejected(id))
    }

    /// Whether the wallets of the path to `deposit` sign. Another one may be on screen by now.
    fn signs(&self, deposit: &str) -> bool {
        self.mode == Mode::Held && self.deposit == deposit && !self.wallets().is_empty()
    }

    /// Don't send stale signatures or silently fall back to a plain path.
    pub(super) fn waits(&self, deposit: &str) -> bool {
        match self.disclosure(deposit) {
            None => true,
            Some(Disclosure::Cutoff) => {
                let wallets = self.wallets();
                wallets.is_empty()
                    || self.signatures[..wallets.len()]
                        .iter()
                        .any(|text| text.text.trim().is_empty())
            }
            Some(Disclosure::Path | Disclosure::History { .. }) => false,
        }
    }

    /// Adds the signatures to an export with a proof about `deposit`.
    pub(super) fn sign(&self, deposit: &str, args: &mut Value) {
        if self.deposit != deposit || self.waits(deposit) {
            return;
        }
        if self.mode == Mode::History {
            if let Some(history) = &self.history {
                history.sign(args);
            }
            return;
        }
        let signers = self.signers.as_ref();
        let Some(signers) = signers.filter(|_| self.signs(deposit)) else {
            return;
        };
        let wallets = self.wallets().iter().zip(&self.signatures);
        let signed = wallets.map(|(wallet, text)| {
            let text: String = text.text.split_whitespace().collect();
            json!(format!("{}={text}", model::s(wallet, "wallet_id")))
        });
        args["signatures"] = signed.collect();
        args["signed_on"] = signers["signed_on"].clone();
    }
}

/// Withdrawing the proof also drops any pending local lookup and pasted signatures.
pub(super) fn toggle_proof(app: &mut App) {
    let Some(c) = app.provenance.sof.case.as_mut() else {
        return;
    };
    c.proof = !c.proof;
    if c.proof {
        ask(app);
    } else {
        c.held = Held::default();
    }
}

/// Asks once per deposit and state of the book. The question stays on this computer.
pub(super) fn ask(app: &mut App) {
    let deposit = selected_tx_id(app);
    let Some(c) = app.provenance.sof.case.as_ref() else {
        return;
    };
    let same = c.held.deposit == deposit;
    let known = same && !c.held.stale && (c.held.signers.is_some() || c.held.ticket.is_some());
    if deposit.is_empty() || known {
        return;
    }
    let args = json!({"transaction": deposit, "expected_scope": app.expected_scope()});
    let ticket = app.send_ticket(KIND, args, TAG);
    if let Some(c) = app.provenance.sof.case.as_mut() {
        // What was typed stays until the answer shows that it no longer fits.
        let kept = std::mem::take(&mut c.held);
        c.held = Held {
            deposit,
            ticket: Some(ticket),
            stale: false,
            ..if same { kept } else { Held::default() }
        };
    }
}

pub(super) fn reply(app: &mut App, r: &Reply) {
    let case = app.provenance.sof.case.as_ref();
    let ticket = case.and_then(|c| c.held.ticket.as_ref());
    if !ticket.is_some_and(|ticket| ticket.answers(app)) {
        return;
    }
    if let Some(c) = app.provenance.sof.case.as_mut() {
        c.held.ticket = None;
        if r.error.is_some() {
            // A transient error keeps the edits, but cannot authorize using them.
            c.held.failed = true;
            c.held.signers.get_or_insert_with(|| json!({"wallets": []}));
            return;
        }
        c.held.update(&r.data);
    }
}

fn label(key: &str) -> String {
    t(&format!("sourceFunds:held.{key}"))
}

/// One line to copy: what it is, the text, and the button.
fn line(app: &App, tk: &Tk, key: &str, name: &str, value: &str) -> El {
    let done = copied(&app.provenance.sof.copied, key, app.clock);
    let mark = key.to_owned();
    col()
        .w_full()
        .gap(tk.r(0.25))
        .child(text(name.to_owned()).font(tk.txs(400.)).color(tk.muted_fg))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.5))
                .child(
                    text(value.to_owned())
                        .font(tk.txs(400.).mono())
                        .color(tk.fg)
                        .wrap_anywhere()
                        .grow(1.)
                        .min_w(0.),
                )
                .child(copy_button(
                    tk,
                    key,
                    Variant::Ghost,
                    tk.r(1.75),
                    label("copy"),
                    done,
                    value.to_owned(),
                    move |a, until| a.provenance.sof.copied = Some((mark.clone(), until)),
                )),
        )
}

/// A single choice. History never authorizes a holding-period claim.
pub(super) fn option(app: &App, tk: &Tk, c: &Case, layer: &mut Vec<El>) -> Option<El> {
    let held = &c.held;
    let signers = held
        .signers
        .as_ref()
        .filter(|_| c.proof && held.deposit == selected_tx_id(app))?;
    let wallets = held.wallets();
    let mut choices = vec![("path".into(), label("plain"), false)];
    if held.history.is_some() {
        choices.push(("history".into(), label("history"), false));
    }
    if !wallets.is_empty()
        && let Some(day) = crate::format::Day::parse(model::s(signers, "before"))
    {
        let name = tr("sourceFunds:held.option", &[("date", &day.long_ui())]);
        choices.push(("held".into(), name, false));
    }
    if choices.len() == 1 && held.mode != Mode::Changed {
        return None;
    }
    let current = match held.mode {
        Mode::Path => "path",
        Mode::Held => "held",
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
                c.held.mode = match v {
                    "held" => Mode::Held,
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
    if held.mode == Mode::Path {
        return Some(out);
    }
    if held.mode == Mode::Changed {
        return Some(out.child(note("changed")));
    }
    if held.ticket.is_some() || held.stale {
        return Some(out.child(note("checking")));
    }
    if held.failed {
        let retry = crate::ui::button::button(
            tk,
            "sof-retry-signers",
            Variant::Link,
            crate::ui::button::Size::Xs,
            None,
            &t("sourceFunds:journey.retry"),
            true,
        )
        .on_press(|a: &mut App| {
            if let Some(c) = a.provenance.sof.case.as_mut() {
                c.held.outdated();
            }
            ask(a);
        });
        return Some(out.child(note("unavailable")).child(retry));
    }
    if held.mode == Mode::History {
        return Some(out.child(held.history.as_ref()?.view(app, tk, layer)));
    }
    out = out.child(note("about"));
    if app.prefs.hide_sensitive() {
        return Some(out.child(note("hidden")));
    }
    let message = model::s(signers, "message");
    out = out.child(line(
        app,
        tk,
        "sof-held-message",
        &label("message"),
        message,
    ));
    for (n, (wallet, field)) in wallets.iter().zip(FIELDS).enumerate() {
        let title = model::s(wallet, "label");
        let path = model::s(wallet, "path");
        let mut address = label("address");
        if !path.is_empty() {
            address = format!("{address} · {path}");
        }
        let name = label("signature");
        out = out.child(
            col()
                .w_full()
                .gap(tk.r(0.5))
                .child(
                    text(title.to_owned())
                        .font(tk.tsm(550.))
                        .color(tk.fg)
                        .wrap(),
                )
                .child(line(
                    app,
                    tk,
                    &format!("sof-held-address-{n}"),
                    &address,
                    model::s(wallet, "address"),
                ))
                .child(text(name.clone()).font(tk.txs(400.)).color(tk.muted_fg))
                .child(kit::textarea(
                    tk,
                    &format!("sof-held-signature-{n}"),
                    &c.held.signatures[n],
                    &format!("{name}: {title}"),
                    field,
                )),
        );
    }
    Some(out)
}

/// The option chosen, with one of the signatures given.
pub(super) fn scene(app: &mut App, history: bool) {
    if let Some(c) = app.provenance.sof.case.as_mut() {
        c.proof = true;
    }
    ask(app);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let waiting = |app: &App| {
        let case = app.provenance.sof.case.as_ref();
        case.is_some_and(|c| c.held.ticket.is_some())
    };
    while waiting(app) && std::time::Instant::now() < deadline {
        app.pump();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    if let Some(c) = app.provenance.sof.case.as_mut() {
        if history {
            if let Some(keys) = c.held.history.as_mut() {
                c.held.mode = Mode::History;
                keys.scene();
            }
        } else if !c.held.wallets().is_empty() {
            c.held.mode = Mode::Held;
            c.held.signatures[0] = TextEdit::new("IAbcdefghijklmnopqrstuvwxyz0123456789=");
        }
    }
}

#[cfg(test)]
impl Held {
    pub(super) fn about(self, deposit: &str) -> Self {
        Self {
            deposit: deposit.into(),
            ..self
        }
    }
}

/// One wallet, chosen to sign, that has not.
#[cfg(test)]
pub(super) fn missing_signature() -> Held {
    Held {
        signers: Some(json!({"wallets": [{"wallet_id": "w"}]})),
        mode: Mode::Held,
        ..Held::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(wallets: usize) -> Held {
        let wallets = (0..wallets).map(|n| {
            json!({"wallet_id": format!("w{n}"), "label": format!("Wallet {n}"),
                "address": "tb1q", "path": "m/84'/1'/0'/0/0"})
        });
        Held {
            signers: Some(
                json!({"wallets": wallets.collect::<Vec<_>>(), "before": "2021-03-01",
                "message": "Kassiber Proof 2026-12-25, deposit 0011", "signed_on": "2026-12-25"}),
            ),
            ..Held::default()
        }
    }

    #[test]
    fn an_export_takes_one_signature_of_every_wallet_and_the_day_it_was_asked() {
        let mut held = held(2);
        let plain = json!({"proof": true});
        let signed = |held: &Held| {
            let mut args = plain.clone();
            held.sign("", &mut args);
            args
        };
        // Offered is not chosen.
        assert_eq!((held.waits(""), signed(&held)), (false, plain.clone()));
        held.mode = Mode::Held;
        held.signatures[1] = TextEdit::new("HxB=");
        assert!(held.waits(""));
        // Mail and terminals wrap a signature.
        held.signatures[0] = TextEdit::new(" IAbc\n def= ");
        assert!(!held.waits(""));
        // Another deposit has nothing to do with these.
        let mut other = plain.clone();
        held.sign("another", &mut other);
        assert_eq!(other, plain);
        assert_eq!(
            signed(&held),
            json!({"proof": true, "signatures": ["w0=IAbcdef=", "w1=HxB="],
                "signed_on": "2026-12-25"})
        );
        // A stale selection must never silently become a plain proof.
        for wallets in [0, MOST + 1] {
            let mut other = self::held(wallets);
            other.mode = Mode::Held;
            assert_eq!((other.waits(""), signed(&other)), (true, plain.clone()));
            other.mode = Mode::History;
            assert_eq!((other.waits(""), signed(&other)), (true, plain.clone()));
        }
    }

    /// A sync can bring the coins the option waited for, or change who has to sign.
    #[test]
    fn a_changed_book_is_asked_again_and_voids_only_what_no_longer_fits() {
        use crate::app::tests::{answer, answer_error, drop_answers};
        let mut app = crate::app::tests::quiet_app();
        let mut case = Case::new(&Draft::default(), "");
        case.held = held(1).about("deposit");
        case.held.mode = Mode::Held;
        case.held.signatures[0] = TextEdit::new("IAbc=");
        let same = case.held.signers.clone().unwrap();
        app.provenance.sof.case = Some(case);
        let preview = &mut app.provenance.sof.preview;
        preview.current = "key".into();
        let shown = json!({"target": {"transaction_id": "deposit"}});
        preview.cache.insert("key".into(), shown);
        let mut answered = |data: Option<Value>| {
            app.pending.clear();
            ask(&mut app);
            assert!(app.pending.is_empty(), "nothing changed yet");
            invalidate(&mut app);
            ask(&mut app);
            drop_answers(&mut app);
            let id = app.pending.keys().next().unwrap().clone();
            match data {
                Some(data) => answer(&mut app, &id, KIND, data),
                None => answer_error(&mut app, &id, json!({"code": "busy", "message": "busy"})),
            }
            app.pump();
            let held = &app.provenance.sof.case.as_ref().unwrap().held;
            (held.mode == Mode::Held, held.signatures[0].text.to_string())
        };
        assert_eq!(answered(Some(same)), (true, "IAbc=".into()));
        // One failed question takes nothing away.
        assert_eq!(answered(None), (true, "IAbc=".into()));
        let other = held(2).signers.unwrap();
        assert_eq!(answered(Some(other)), (false, String::new()));

        // Without an earlier answer it hides the option, and asks no more on its own.
        let case = app.provenance.sof.case.as_mut().unwrap();
        case.held = Held::default();
        app.pending.clear();
        ask(&mut app);
        drop_answers(&mut app);
        let id = app.pending.keys().next().unwrap().clone();
        answer_error(&mut app, &id, json!({"code": "busy", "message": "busy"}));
        app.pump();
        app.sent.clear();
        ask(&mut app);
        assert!(app.sent.is_empty());
        let held = &app.provenance.sof.case.as_ref().unwrap().held;
        assert!(held.wallets().is_empty());
    }

    /// The user goes back to the list and picks another deposit, with the proof still chosen.
    #[test]
    fn another_deposit_is_asked_about_once_and_starts_unsigned() {
        let mut app = crate::app::tests::quiet_app();
        let mut case = Case::new(&Draft::default(), "");
        case.held = missing_signature().about("old");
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
        let held = &app.provenance.sof.case.as_ref().unwrap().held;
        assert!(held.mode == Mode::Path && held.signers.is_none() && !held.waits("new"));
    }

    #[test]
    fn only_the_answer_to_its_own_question_counts() {
        use crate::app::tests::{answer, drop_answers};
        let mut app = crate::app::tests::quiet_app();
        let asked = |app: &mut App, keep: bool| {
            app.pending.clear();
            let ticket = app.send_ticket(KIND, json!({}), TAG);
            let mut case = Case::new(&Draft::default(), "deposit");
            case.held.ticket = keep.then_some(ticket);
            app.provenance.sof.case = Some(case);
            drop_answers(app);
            let id = app.pending.keys().next().unwrap().clone();
            answer(app, &id, KIND, json!({"wallets": []}));
            app.pump();
            let case = app.provenance.sof.case.as_ref().unwrap();
            case.held.signers.is_some()
        };
        assert!(asked(&mut app, true));
        // The case was left and opened again before the answer came.
        assert!(!asked(&mut app, false));
    }
}
