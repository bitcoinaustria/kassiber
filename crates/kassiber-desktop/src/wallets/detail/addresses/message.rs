//! Check a signature that was made elsewhere: an address, its message and the signature go to the
//! local daemon, and the answer says only what a signature can show. Nothing is saved.
use super::*;
use crate::settings::controls::PressIf;
use crate::ui::button::{Size, button};

const KIND: &str = "ui.wallets.verify_message";
pub(in crate::wallets::detail) const TAG: &str = "wallets.detail.message";

#[derive(Default)]
pub(in crate::wallets::detail) struct State {
    address: TextEdit,
    message: TextEdit,
    signature: TextEdit,
    ticket: Option<Ticket>,
    /// The texts last sent, and the answer once it is there. An edit makes it no longer count.
    asked: Option<Texts>,
    answer: Option<Result<String, String>>,
}

type Texts = [String; 3];

impl State {
    fn texts(&self) -> Texts {
        [&self.address, &self.message, &self.signature].map(|field| field.text.clone())
    }
    fn answer(&self) -> Option<&Result<String, String>> {
        (self.asked.as_ref() == Some(&self.texts()))
            .then_some(self.answer.as_ref())
            .flatten()
    }
}

/// It holds nothing of the book, so unlike the address lists it stays through a refresh, on
/// whatever tab the page then shows.
fn shown(a: &App) -> bool {
    !a.locked
        && !a.prefs.hide_sensitive()
        && !a.shell.settings_open
        && !a.ov.add_open
        && !crate::wallets::detail::switching_book(a)
        && crate::wallets::route_id(a).as_deref() == Some(&a.wallets.detail.wallet)
}

pub(in crate::wallets::detail) fn open(a: &mut App) {
    if active(a) && a.wallets.detail.message.is_none() {
        a.wallets.detail.message = Some(Default::default());
    }
}

fn close(a: &mut App) {
    a.wallets.detail.message = None;
}

fn state(a: &mut App) -> &mut State {
    a.wallets
        .detail
        .message
        .get_or_insert_with(Default::default)
}

fn check(a: &mut App) {
    let Some(s) = a.wallets.detail.message.as_ref() else {
        return;
    };
    let texts = s.texts();
    if !shown(a) || s.ticket.is_some() || !complete(&texts) {
        return;
    }
    let [address, message, signature] = &texts;
    let args = json!({"address": address, "message": message, "signature": signature});
    let ticket = a.send_ticket(KIND, args, TAG);
    let s = state(a);
    s.ticket = Some(ticket);
    s.asked = Some(texts);
    s.answer = None;
}

/// An empty message can be signed too.
fn complete([address, _, signature]: &Texts) -> bool {
    !address.trim().is_empty() && !signature.trim().is_empty()
}

pub(in crate::wallets::detail) fn reply(a: &mut App, r: &Reply) {
    let answers = (a.wallets.detail.message.as_ref())
        .and_then(|s| s.ticket.as_ref())
        .is_some_and(|ticket| ticket.answers(a));
    if !answers {
        return;
    }
    let s = state(a);
    s.ticket = None;
    s.answer = Some(match (&r.error, r.data["result"].as_str()) {
        (None, Some(result)) => Ok(result.to_owned()),
        _ if r.error_detail["code"] == "invalid_address" => {
            Err(t("connections:message.wrongAddress"))
        }
        _ => Err(t("connections:message.failed")),
    });
}

/// The answer in two lines: the outcome, then what it does and does not mean.
fn outcome(tk: &Tk, result: &str) -> El {
    let (glyph, ink, key) = match result {
        "valid" => (&I::CIRCLE_CHECK, tk.good.text, "valid"),
        "invalid" => (&I::CIRCLE_X, tk.destructive, "invalid"),
        _ => (&I::CIRCLE_HELP, tk.muted_fg, "unsupported"),
    };
    let title = t(&format!("connections:message.{key}.title"));
    let detail = t(&format!("connections:message.{key}.detail"));
    row()
        .key("wa-message-result")
        .role("status")
        .label(format!("{title}. {detail}"))
        .w_full()
        .gap(tk.r(0.6))
        .items_start()
        .child(crate::ui::ic(glyph, tk.r(1.1), ink))
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(tk.r(0.25))
                .child(text(title).font(tk.tsm(550.)).color(tk.fg).wrap().w_full())
                .child(ui::helper(tk, &detail)),
        )
}

pub(in crate::wallets::detail) fn mount(a: &App, tk: &Tk, layer: &mut Vec<El>) {
    let Some(s) = &a.wallets.detail.message else {
        return;
    };
    if !shown(a) {
        return;
    }
    let title = t("connections:message.title");
    let label = |key: &str| t(&format!("connections:message.{key}"));
    let ready = s.ticket.is_none() && complete(&s.texts());
    let area = |key: &str, name: &str, value: &TextEdit, access: ui::EditFn| {
        let label = label(name);
        col()
            .w_full()
            .gap(tk.r(0.35))
            .child(ui::label(tk, &label))
            .child(ui::textarea(
                tk,
                key,
                value,
                &label,
                "",
                tk.tsm(400.),
                tk.r(4.),
                access,
            ))
    };
    let address = label("address");
    let mut body = col()
        .w_full()
        .gap(tk.r(0.9))
        .child(ui::dialog_header(tk, &title, &label("about")))
        .child(
            col()
                .w_full()
                .gap(tk.r(0.35))
                .child(ui::label(tk, &address))
                .child(ui::input(
                    tk,
                    "wa-message-address",
                    &s.address,
                    &address,
                    "",
                    |a| &mut state(a).address,
                    false,
                )),
        )
        .child(area("wa-message-text", "text", &s.message, |a| {
            &mut state(a).message
        }))
        .child(area(
            "wa-message-signature",
            "signature",
            &s.signature,
            |a| &mut state(a).signature,
        ));
    body = match s.answer() {
        Some(Ok(result)) => body.child(outcome(tk, result)),
        Some(Err(error)) => body.child(crate::ui::error_line(tk, error)),
        None => body,
    };
    body = body.child(ui::dialog_footer(
        tk,
        vec![
            button(
                tk,
                "wa-message-close",
                Variant::Outline,
                Size::Sm,
                None,
                &t("common:actions.close"),
                true,
            )
            .on_press(close),
            button(
                tk,
                "wa-message-check",
                Variant::Default,
                Size::Sm,
                None,
                &label("check"),
                ready,
            )
            .press_if(ready, check),
        ],
    ));
    ui::dialog(
        a,
        tk,
        layer,
        "wa-message-dialog",
        tk.r(32.),
        &title,
        body.key("wa-message-body"),
        close,
    );
}

/// SYNTHETIC: a vector of BIP322 with its answer.
pub(in crate::wallets::detail) fn scene(a: &mut App) {
    super::scene(a);
    open(a);
    let s = state(a);
    s.address = TextEdit::new("bc1q9vza2e8x573nczrlzms0wvx3gsqjx7vavgkx0l");
    s.message = TextEdit::new("Hello World");
    s.signature = TextEdit::new(concat!(
        "smpAkcwRAIgZRfIY3p7/DoVTty6YZbWS71bc5Vct9p9Fia83eRmw2QCICK/ENGfwLtptFluMGs2",
        "KsqoNSk89pO7F29zJLUx9a/sASECx/EgAxlkQpQ9hYjgGu6EBCPMVPwVIVJqO4XCsMvViHI="
    ));
    s.asked = Some(s.texts());
    s.answer = Some(Ok("valid".into()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, drop_answers};

    fn dialog() -> App {
        let mut a = crate::app::tests::quiet_app();
        a.route = crate::app::Route("/connections/w".into());
        a.prefs.privacy = crate::app::Privacy::Normal;
        a.wallets.detail.wallet = "w".into();
        a.wallets.detail.generation = a.book_generation;
        a.wallets.detail.tab = Tab::Addresses;
        a.sent.clear();
        open(&mut a);
        let s = state(&mut a);
        s.address = TextEdit::new("address");
        s.message = TextEdit::new(" two\nlines ");
        a
    }
    fn result(a: &App) -> Option<Result<String, String>> {
        let s = a.wallets.detail.message.as_ref()?;
        s.answer().cloned()
    }
    fn respond(a: &mut App, data: Value) {
        drop_answers(a);
        let id = a.pending.keys().next().unwrap().clone();
        answer(a, &id, KIND, data);
        a.pump();
    }

    #[test]
    fn an_answer_counts_only_for_the_texts_it_was_given_for() {
        let mut a = dialog();
        check(&mut a);
        assert!(a.sent.is_empty(), "there is no signature yet");
        state(&mut a).signature = TextEdit::new("AA==");
        check(&mut a);
        check(&mut a);
        assert_eq!(a.sent.len(), 1);
        // The message goes out as typed, and nothing else goes along.
        assert_eq!(
            a.sent[0].1,
            json!({"address": "address", "message": " two\nlines ", "signature": "AA=="})
        );
        respond(&mut a, json!({"address": "address", "result": "valid"}));
        assert_eq!(result(&a), Some(Ok("valid".into())));
        assert!(a.read(KIND).is_none());
        state(&mut a).message = TextEdit::new("two\nlines");
        assert_eq!(result(&a), None, "an edited message was not checked");

        // Edited while the answer is on its way.
        check(&mut a);
        state(&mut a).address = TextEdit::new("other");
        respond(&mut a, json!({"address": "address", "result": "valid"}));
        assert_eq!(result(&a), None);
        // A refresh of the book keeps the texts and the answer to come.
        check(&mut a);
        a.book_generation += 1;
        crate::wallets::detail::reload(&mut a);
        assert!(shown(&a));
        drop_answers(&mut a);
        let id = (a.pending.iter())
            .find(|(_, (tag, _, _))| *tag == TAG)
            .map(|(id, _)| id.clone())
            .unwrap();
        answer(&mut a, &id, KIND, json!({"result": "invalid"}));
        a.pump();
        assert_eq!(result(&a), Some(Ok("invalid".into())));
        // Closed and opened again.
        a.pending.clear();
        state(&mut a).asked = None;
        check(&mut a);
        close(&mut a);
        a.wallets.detail.message = Some(Default::default());
        respond(&mut a, json!({"address": "other", "result": "valid"}));
        assert!(result(&a).is_none());
    }
}
