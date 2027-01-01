//! A selection stays in Rune until the user presses Cite. Only the two message
//! bodies opt in. Local cards, tool output and approval previews never do.
use super::chat;
use crate::app::App;
use crate::i18n::t;
use crate::theme::Tk;
use crate::ui::button::{self, Size, Variant};
use rune::{Cx, El, Key, KeyEvent, TextEdit, Tx, col, row, text, text_input};

pub(super) fn selectable(body: El, id: &str) -> El {
    let id = id.to_owned();
    body.on_selection_change(move |s: &mut App, change, _| {
        let active = &mut s.assistant.thread.quote_selection;
        if let Some(sel) = change.selection()
            && !change.dragging()
            && !sel.truncated()
            && !sel.text().trim().is_empty()
        {
            *active = Some((
                id.clone(),
                sel.backward(),
                sel.text().encode_utf16().count() > 8000,
            ));
        } else if active.as_ref().is_some_and(|(key, ..)| key == &id) {
            *active = None;
        }
    })
}

/// Selection lines use window coordinates. Place the pill inside the scrolling
/// viewport's frame so the panel and the maximized conversation share a layout.
pub(super) fn action(app: &App, cx: &Cx<App>, tk: &Tk, frame: &str) -> Option<El> {
    let (id, backwards, too_long) = app.assistant.thread.quote_selection.as_ref()?;
    let [left, top, width, height] = cx.layout(frame)?;
    let lines = cx.selection_rects();
    let mut visible = lines.iter().filter(|[x, y, w, h]| {
        *x < left + width && x + w > left && *y < top + height && y + h > top
    });
    let &[x, y, w, line_h] = if *backwards {
        visible.next()?
    } else {
        visible.next_back()?
    };
    let gap = tk.r(0.375);
    let h = tk.r(1.75);
    let pill = tk.r(if *too_long { 11. } else { 5.5 });
    if height < h + gap || width < pill {
        return None;
    }
    let at = if *backwards { x } else { x + w };
    let px = (at - left - pill / 2.).clamp(0., width - pill);
    let above = y - top - h - gap;
    let below = y - top + line_h + gap;
    let py = if above < 0. || (!backwards && below + h <= height) {
        below
    } else {
        above
    };
    let id = id.clone();
    let label = t(if *too_long {
        "assistant:composer.shortenQuote"
    } else {
        "assistant:composer.quote"
    });
    let action = button::button(
        tk,
        "asst-quote-selection",
        Variant::Ghost,
        Size::Xs,
        Some(&QUOTE),
        &label,
        !too_long,
    )
    .absolute(px, py.clamp(0., height - h))
    .w(pill)
    .radius(tk.r(0.5))
    .fill(tk.card)
    .border(1., tk.border)
    .border_layout()
    .keeps_text_selection();
    if *too_long {
        return Some(action);
    }
    Some(action.on_press(move |s: &mut App, tx: &mut Tx| {
        let Some(sel) = tx
            .text_selection()
            .filter(|v| !v.truncated() && !v.text().trim().is_empty())
        else {
            return;
        };
        let a = &s.assistant;
        if a.thread
            .quote_selection
            .as_ref()
            .is_none_or(|(key, _, long)| key != &id || *long)
            || !a.messages.iter().any(|m| m.id == id)
            || a.book
                .as_ref()
                .is_some_and(|b| Some(b) != chat::book_now(s).as_ref())
        {
            return;
        }
        let a = &mut s.assistant;
        let mut editor = Editor::new(
            None,
            Quote {
                workbook: None,
                file_index: None,
                text: sel.text().to_owned(),
                comment: String::new(),
            },
        );
        editor.anchor = Some([at, y, 0., line_h]);
        a.thread.quote_editor = Some(editor);
        a.thread.quote_selection = None;
        a.pending_send = None;
        tx.clear_text_selection();
        tx.focus("asst-quote-comment", true);
    }))
}

const QUOTE: rune::Icon = rune::Icon {
    name: "citation",
    view: 24.,
    body: r#"<path d="M4 5h6v7c0 3-2 6-6 7l-1-2c2-1 3-2 3-4H4z M15 5h6v7c0 3-2 6-6 7l-1-2c2-1 3-2 3-4h-2z" stroke="currentColor" fill="none" stroke-width="1.8" stroke-linejoin="round"/>"#,
};

#[derive(Clone, Debug)]
pub(crate) struct Quote {
    workbook: Option<std::sync::Weak<Vec<u8>>>,
    file_index: Option<usize>,
    text: String,
    comment: String,
}

impl Quote {
    fn label(&self) -> String {
        let src = if self.comment.is_empty() {
            &self.text
        } else {
            &self.comment
        };
        let flat = src.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut chars = flat.chars();
        let mut short = chars.by_ref().take(24).collect::<String>();
        if chars.next().is_some() {
            short.push('…');
        }
        short
    }
}

pub(crate) struct Editor {
    anchor: Option<[f32; 4]>,
    id: Option<String>,
    quote: Quote,
    comment: TextEdit,
}

impl Editor {
    fn new(id: Option<String>, quote: Quote) -> Self {
        let mut comment = TextEdit::new(&quote.comment);
        comment.set_caret(comment.text.len());
        comment.focused = true;
        Self {
            id,
            quote,
            comment,
            anchor: None,
        }
    }
}

pub(super) fn field(input: El, tk: &Tk) -> El {
    input
        .pill_colors(tk.primary.alpha(0.09), Some(tk.fg))
        .pill_icon(|_| Some(&QUOTE))
        .on_pill_press(|s: &mut App, id, _, tx| {
            let Some(quote) = s.assistant.thread.quotes.get(id).cloned() else {
                return false;
            };
            s.assistant.thread.quote_editor = Some(Editor::new(Some(id.to_owned()), quote));
            tx.focus("asst-quote-comment", true);
            true
        })
}

fn cancel(s: &mut App) {
    s.assistant.thread.quote_editor = None;
    s.assistant.draft.focused = true;
}

fn save(s: &mut App, send_from: Option<&str>) {
    let Some(mut editor) = s.assistant.thread.quote_editor.take() else {
        return;
    };
    editor.quote.comment = editor.comment.text.trim().to_owned();
    let a = &mut s.assistant;
    let range = if let Some(old) = editor.id {
        let Some((range, _)) = a.draft.pills().find(|(_, id)| *id == old) else {
            return;
        };
        range
    } else {
        let at = a.draft.range().1;
        at..at
    };
    let id = crate::settings::model::uuid_v4();
    let label = editor.quote.label();
    a.thread.quotes.insert(id.clone(), editor.quote);
    a.draft.undo_group(|draft| {
        let at_end = range.start == draft.text.len();
        draft.replace_with_pill(range, id, &label);
        if at_end {
            draft.insert(" ");
        }
    });
    a.recall = None;
    a.pending_send = None;
    a.draft.focused = true;
    if let Some(host) = send_from {
        super::composer::submit_from(s, host);
    }
}

fn dismiss(s: &mut App) {
    if s.assistant
        .thread
        .quote_editor
        .as_ref()
        .is_some_and(|e| e.comment.text.trim() != e.quote.comment)
    {
        save(s, None);
    } else {
        cancel(s);
    }
}

pub(super) fn popover(app: &App, tk: &Tk, host: &'static str, layer: &mut Vec<El>) {
    let Some(edit) = &app.assistant.thread.quote_editor else {
        return;
    };
    let label = t("assistant:composer.quoteComment");
    let field = text_input(&edit.comment, tk.tsm(400.))
        .key("asst-quote-comment")
        .w_full()
        .color(tk.fg)
        .label(label.clone())
        .placeholder(label.clone(), tk.muted_fg)
        .caret(tk.fg, tk.primary.alpha(0.3))
        .on_edit(|s: &mut App| {
            &mut s
                .assistant
                .thread
                .quote_editor
                .as_mut()
                .expect("active quote")
                .comment
        })
        .on_submit(|s: &mut App, _: &mut Tx| save(s, None))
        .on_input_key(move |s: &mut App, ev: &KeyEvent, _: &mut Tx| {
            if ev.key == Key::Enter && (ev.mods.cmd || ev.mods.ctrl) && !ev.mods.shift {
                save(s, Some(host));
                return true;
            }
            false
        });
    let actions = row()
        .w_full()
        .justify_end()
        .gap(tk.r(0.375))
        .child(
            button::button(
                tk,
                "asst-quote-cancel",
                Variant::Ghost,
                Size::Xs,
                None,
                &t("common:actions.cancel"),
                true,
            )
            .on_press(cancel),
        )
        .child(
            button::button(
                tk,
                "asst-quote-save",
                Variant::Default,
                Size::Xs,
                None,
                &t("common:actions.save"),
                true,
            )
            .on_press(|s: &mut App| save(s, None)),
        )
        .child(
            button::button(
                tk,
                "asst-quote-send",
                Variant::Outline,
                Size::Xs,
                None,
                &t("assistant:composer.quoteSend"),
                true,
            )
            .on_press(move |s: &mut App| save(s, Some(host))),
        );
    let body = col()
        .key("asst-quote-editor")
        .role("dialog")
        .label(label)
        .w(tk.r(20.))
        .padding(tk.r(0.75))
        .gap(tk.r(0.5))
        .child(
            col()
                .w_full()
                .max_h(tk.r(6.))
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(
                    text(edit.quote.text.clone())
                        .font(tk.txs(400.))
                        .color(tk.muted_fg)
                        .wrap_anywhere()
                        .w_full(),
                ),
        )
        .child(rune::auto_grow(field, 2, 5))
        .child(actions);
    layer.push(rune_kit::scrim("asst-quote-scrim", dismiss));
    let surface = crate::shell::glass(tk, body)
        .radius(tk.r(0.75))
        .modal(true, cancel)
        .focus_return(format!("asst-input-{host}"));
    layer.push(match edit.anchor {
        Some(rect) => rune_kit::popover::anchored_rect(
            &tk.kit(),
            surface,
            rect,
            rune_kit::Placement::Bottom,
            4.,
        ),
        None => rune_kit::popover::anchored(
            &tk.kit(),
            surface,
            &format!("asst-composer-{host}"),
            rune_kit::Placement::TopStart,
            4.,
        ),
    });
}

/// Only live native marks resolve to a quote. Typed labels and pasted plain
/// text have no authority to retrieve excerpts. Offsets refer to trimmed text.
pub(crate) type Span = (std::ops::Range<usize>, Quote);

pub(super) fn snapshot(app: &App) -> Vec<Span> {
    let a = &app.assistant;
    let offset = a.draft.text.len() - a.draft.text.trim_start().len();
    a.draft
        .pills()
        .filter_map(|(range, id)| {
            let quote = a.thread.quotes.get(id)?;
            (range.start >= offset && a.draft.text[range.clone()] == quote.label())
                .then(|| (range.start - offset..range.end - offset, quote.clone()))
        })
        .collect()
}

pub(super) fn restore(app: &mut App, spans: Vec<Span>) {
    let a = &mut app.assistant;
    for (range, quote) in spans {
        let id = crate::settings::model::uuid_v4();
        a.draft.replace_with_pill(range, id.clone(), &quote.label());
        a.thread.quotes.insert(id, quote);
    }
    a.draft.set_caret(a.draft.text.len());
}

/// Expand only at dispatch, after the book check. Retain the plain draft
/// alongside the marks for editing and retry. Drop excerpts on a book switch.
pub(super) fn message(spans: &[Span], prompt: &str, include: bool) -> String {
    if spans.is_empty() {
        return prompt.to_owned();
    }
    let mut out = String::new();
    let mut at = 0;
    for (range, quote) in spans {
        if range.start < at || prompt.get(range.clone()) != Some(quote.label().as_str()) {
            continue;
        }
        let part = &prompt[at..range.start];
        if at == 0 {
            out.push_str(part);
        } else {
            out.push_str(part.trim_start_matches(' '));
        }
        if include {
            out.truncate(out.trim_end().len());
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            if let Some(i) = quote.file_index {
                out.push_str(&format!("> file-{i}\n"));
            }
            for line in quote.text.lines() {
                out.push_str("> ");
                out.push_str(line);
                out.push('\n');
            }
            out.push('\n');
            if !quote.comment.is_empty() {
                out.push_str(&quote.comment);
                out.push_str("\n\n");
            }
        }
        at = range.end;
    }
    out.push_str(prompt[at..].trim_start_matches(' '));
    out.trim().to_owned()
}

pub(super) fn clear(app: &mut App) {
    let spans = snapshot(app);
    if !spans.is_empty() {
        let plain = message(&spans, app.assistant.draft.text.trim(), false);
        chat::replace_draft(app, &plain, false);
    }
}

pub(super) fn mark_range(app: &mut App, workbook: std::sync::Weak<Vec<u8>>, text: String) {
    app.assistant.thread.quote_editor = Some(Editor::new(
        None,
        Quote {
            workbook: Some(workbook),
            file_index: None,
            text,
            comment: String::new(),
        },
    ));
    save(app, None);
}

// Resolve the file alias after queueing and attachment changes. Never match
// by filename, send cell values, or let another upload take a removed slot.
pub(super) fn resolve_ranges<'a>(
    spans: &mut [Span],
    files: impl Iterator<Item = &'a super::model::ChatFile> + Clone,
) -> bool {
    for (_, q) in spans {
        if let Some(snapshot) = &q.workbook {
            let Some(i) = files.clone().position(|f| {
                f.workbook
                    .as_ref()
                    .is_some_and(|w| snapshot.ptr_eq(&std::sync::Arc::downgrade(&w.0)))
            }) else {
                return false;
            };
            q.file_index = Some(i + 1);
        }
    }
    true
}

pub(super) fn sample(app: &mut App, text: &str, comment: &str) {
    app.assistant.thread.quote_editor = Some(Editor::new(
        None,
        Quote {
            workbook: None,
            file_index: None,
            text: text.into(),
            comment: comment.into(),
        },
    ));
    save(app, None);
}

#[test]
fn editing_an_inline_quote_preserves_the_excerpt_and_plain_text_cannot_recreate_it() {
    let mut app = chat::tests::ready_app();
    chat::replace_draft(&mut app, "  Before  after", false);
    app.assistant.draft.set_caret(9);
    sample(
        &mut app,
        "A longer quoted passage than fits in one chip",
        "Old",
    );
    let (_, id) = app.assistant.draft.pills().next().unwrap();
    let quote = app.assistant.thread.quotes[id].clone();
    let mut edit = Editor::new(Some(id.to_owned()), quote);
    edit.comment = TextEdit::new("New");
    app.assistant.thread.quote_editor = Some(edit);
    dismiss(&mut app);
    let contents = app.assistant.draft.text.trim().to_owned();
    assert_eq!(contents, "Before New after");
    assert_eq!(
        message(&snapshot(&app), &contents, true),
        "Before\n\n> A longer quoted passage than fits in one chip\n\nNew\n\nafter"
    );
    app.assistant.draft = TextEdit::new(&contents);
    assert!(snapshot(&app).is_empty());
}
