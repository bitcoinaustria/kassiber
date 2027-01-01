//! The composer (components/ai-02.tsx): the frosted `kb-composer-glass` box with the chat's
//! context cards and files, the auto-growing text field, the toolbar (attach, model picker,
//! send) and the starter suggestions; plus the file card (ChatAttachmentCard.tsx). The context
//! cards (`tray`) replaced the web's single "About" chip (AssistantFocusChip.tsx).
//!
//! Return or the send button sends (`sendPrompt`); while an answer streams the same button
//! queues the question and a Stop button ends the answer. Shift+Return breaks the line.
//!
//! The box shows what the next message carries: the page (a card when this chat has not shared
//! it yet, a one-line pill after), the other context and the files it adds. A file a sent
//! message carried is drawn on that message, not here. Queued questions wait in the queue tray
//! above the box (`queue_tray`), each with its own files.
//!
//! Attachments and the staging-token rule: the web's renderer never names a file path (the
//! Tauri shell stages a picked or dropped file and hands the page an opaque token). Rune is one
//! native process with no untrusted renderer, and goes further: the file the user picked or
//! dropped is read here and its bytes are handed to the daemon in chunks
//! (`ui.chat.attachments.upload`, the web's path for pasted files), which keeps them in a private
//! temporary file and returns the staging token. The daemon and the model only ever see that
//! token; no path leaves this process, and nothing leaves the device.

use crate::gpu::Frost;
use rune::{Color, Cx, El, Icon, Key, KeyEvent, Shadow, TextEdit, Tx, col, row, text, text_input};
use serde_json::json;

use super::model::{AttachmentView, ChatFile, FileState, Role};
use super::{chat, picker, tray};
use crate::app::{App, ToastTone};
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{self, Size, Variant};
use crate::ui::{Cut, ic, oneline};

/// T3 Code's stop mark (ai-02.tsx `StopIcon`).
static STOP_MARK: Icon = Icon {
    name: "kb-stop-mark",
    view: 12.0,
    body: r##"<rect x="2" y="2" width="8" height="8" rx="1.5" fill="currentColor"/>"##,
};

/// T3 Code's send arrow (ai-02.tsx `SendArrowIcon`), a touch lighter than lucide's ArrowUp.
static SEND_ARROW: Icon = Icon {
    name: "kb-send-arrow",
    view: 14.0,
    body: r##"<path d="M7 11.5V2.5M7 2.5L3 6.5M7 2.5L11 6.5" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"##,
};

/// `CHAT_ATTACHMENT_EXTENSIONS`.
pub const EXTENSIONS: [&str; 10] = [
    "csv", "tsv", "xlsx", "xlsm", "pdf", "png", "jpg", "jpeg", "webp", "gif",
];
/// `MAX_CHAT_ATTACHMENTS`: a chat's files in all, sent, queued and in the composer
/// (`chat::file_count`).
pub const MAX_FILES: usize = 8;
/// `MAX_CHAT_UPLOAD_BYTES`.
const MAX_UPLOAD: usize = 25 * 1024 * 1024;
/// Below the daemon's request line limit once base64-encoded.
const CHUNK: usize = 512 * 1024;

/// `DEFAULT_COMPOSER_PROMPT_KEYS`.
pub const PROMPTS: [(&Icon, &str); 3] = [
    (&I::TRIANGLE_ALERT, "reviewQuarantine"),
    (&I::REFRESH_CW, "reprocessJournals"),
    (&I::FILE_SPREADSHEET, "prepareTaxExport"),
];

/// How a host shows the composer.
#[derive(Clone, Copy)]
pub struct Opts {
    /// Keys the field and the picker.
    pub host: &'static str,
    /// The empty page's hero: a taller box (`min-h-[96px]`) and `gap-4`.
    pub hero: bool,
    /// Starter questions under the box (`prompts` not emptied by the host).
    pub suggestions: bool,
    /// The closed bar's folded composer (`compact` without focus): one line, the send or stop
    /// button inside it, no toolbar.
    pub compact: bool,
}

/// A file being handed to the daemon.
pub struct Upload {
    pub key: String,
    pub bytes: Vec<u8>,
    pub offset: usize,
    pub upload_id: Option<String>,
    /// The book the file was chosen in; the daemon stages it for that book only.
    pub book: chat::Book,
}

fn ext(name: &str) -> String {
    name.rsplit_once('.')
        .filter(|(stem, _)| !stem.is_empty())
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default()
}

/// `chatAttachmentKind`.
pub fn kind_of(name: &str, staged: Option<&str>) -> Option<&'static str> {
    match staged {
        Some("spreadsheet") => return Some("spreadsheet"),
        Some("delimited") => return Some("delimited"),
        Some("pdf") => return Some("pdf"),
        Some("image") => return Some("image"),
        _ => {}
    }
    match ext(name).as_str() {
        "xlsx" | "xlsm" => Some("spreadsheet"),
        "csv" | "tsv" => Some("delimited"),
        "pdf" => Some("pdf"),
        "png" | "jpg" | "jpeg" | "webp" | "gif" => Some("image"),
        _ => None,
    }
}

/// `formatAttachmentSize`: `42 B`, `48 kB`, `1.2 MB` (decimal units, Intl's short unit names).
pub fn format_size(bytes: u64) -> String {
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let units = ["byte", "kB", "MB"];
    let (mut v, mut u) = (bytes as f64, 0);
    while v >= 1000.0 && u < units.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    let digits = if u == 0 || v >= 10.0 { 0 } else { 1 };
    let mut n = format!("{v:.digits$}");
    if matches!(
        crate::i18n::lang(),
        crate::i18n::Lang::De | crate::i18n::Lang::DeDe
    ) {
        n = n.replace('.', ",");
    }
    format!("{n} {}", units[u])
}

/// A single action beside Send when existing history or files would travel
/// to a different recipient. Escape and outside clicks leave the draft alone.
fn recipient_menu(app: &App, tk: &Tk, pending: &chat::PendingSend, layer: &mut Vec<El>) {
    let Some((provider, model)) = &app.assistant.selection else {
        return;
    };
    let name = picker::selected(app)
        .0
        .map_or_else(|| provider.clone(), |p| p.label());
    let label = tr(
        if !chat::private(app) && pending.includes_files(app) {
            "assistant:composer.sendWithFiles"
        } else {
            "assistant:composer.sendWithHistory"
        },
        &[("provider", &name), ("model", model)],
    );
    let mut popup = crate::ui::popup::Popup::menu("asst-composer-panel", |s: &mut App| {
        s.assistant.pending_send = None;
    })
    .list_key("asst-send-review");
    // Reopened chats retain their mode. Explain its current scope in the
    // existing recipient menu before sending any history or book data.
    let disclosure = chat::disclosure_hint(app);
    popup.add(
        col().w_full().px(tk.r(0.625)).py(tk.r(0.375)).child(
            text(disclosure.clone())
                .key("asst-send-scope")
                .font(tk.txs(400.).lh(tk.r(1.)))
                .color(tk.muted_fg)
                .wrap(),
        ),
    );
    let request = pending.clone();
    let action = row()
        .key("asst-send-reviewed")
        .w_full()
        .padding(tk.r(0.625))
        .role("menuitem")
        .label(label.clone())
        .help(disclosure)
        .focusable(true)
        .radius(tk.r(0.5))
        .hover(tk.accent)
        .focus_highlight(tk.accent)
        .child(
            text(label.clone())
                .font(tk.tsm(500.))
                .color(tk.fg)
                .wrap_anywhere()
                .shrink(),
        )
        .on_press(move |s: &mut App| request.confirm(s));
    popup.item(action, "asst-send-reviewed", label, true, false);
    let cancel = t("common:actions.cancel");
    popup.item(
        crate::shell::menu_row(tk, "asst-cancel-send", None, &cancel, None)
            .on_press(|s: &mut App| s.assistant.pending_send = None),
        "asst-cancel-send",
        cancel.clone(),
        true,
        false,
    );
    popup.mount(
        tk,
        layer,
        col()
            .w(tk.r(18.))
            .padding(tk.r(0.25))
            .label(t("assistant:composer.sendMessage")),
        |l| crate::shell::glass(tk, l),
        rune_kit::Placement::TopEnd,
        4.,
    );
}

/// The composer: box, then the suggestion chips below it.
pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, o: Opts, layer: &mut Vec<El>) -> El {
    let a = &app.assistant;
    let trimmed = a.draft.text.trim();
    let mut surface = glass(
        tk,
        col()
            .key(format!("asst-composer-{}", o.host))
            .w_full()
            .radius(tk.r(1.0))
            .min_h(if o.hero { 96.0 } else { 72.0 }),
    )
    .focus_within_ring(2.0, 2.0, tk.ring.alpha(0.55))
    .on_drop_files(|s: &mut App, files: &[std::path::PathBuf], _tx: &mut Tx| {
        s.assistant.thread_drop = false;
        attach_paths(s, files);
    })
    .on_drop_hover(|s: &mut App, over: bool, _tx: &mut Tx| s.assistant.thread_drop = over);
    if !o.compact
        && let Some(pending) = a.pending_send.as_ref().filter(|p| p.current(app))
    {
        recipient_menu(app, tk, pending, layer);
    }
    let context = context_cards(app, tk, o.host, o.compact);
    // The files earlier messages brought into the chat, as one pill that lists them. The
    // folded dock leaves it out, as it leaves out the page.
    let sent_files =
        (!o.compact && !a.chat_files.is_empty()).then(|| chat_files_pill(app, tk, o.host, layer));
    if !context.is_empty() || !a.files.is_empty() || sent_files.is_some() {
        // What the next question carries: the page and other context first, then the files.
        let mut files = row()
            .key(format!("asst-attachments-{}", o.host))
            .w_full()
            .flex_wrap()
            .gap(tk.r(0.375))
            .px(tk.r(0.75))
            .pt(tk.r(0.75))
            .center_y()
            .role("list")
            .label(t("assistant:composer.contextLabel"));
        for card in context {
            files = files.child(card);
        }
        if let Some(pill) = sent_files {
            files = files.child(pill);
        }
        for f in &a.files {
            let uploading = f.state == FileState::Uploading;
            let remove = (!uploading).then(|| f.key.clone());
            files = files.child(attachment_card(tk, &f.view, uploading, remove));
        }
        surface = surface.child(files);
    }
    if o.compact {
        surface = surface.min_h(52.0);
        let button = if app.assistant.streaming {
            stop_button(tk, o.host)
        } else {
            send_button(app, tk, o.host)
        };
        surface = surface.child(
            row()
                .w_full()
                .grow(1.0)
                .center_y()
                .child(field(app, tk, o))
                .child(button.mr(tk.r(0.625))),
        );
    } else {
        surface = surface.child(field(app, tk, o));
        surface = surface.child(toolbar(app, cx, tk, o, layer));
    }
    if a.thread_drop {
        surface = surface.child(
            row()
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .center()
                .gap(tk.r(0.5))
                .radius(tk.r(1.0))
                .border(2.0, tk.ring.alpha(0.6))
                .fill(tk.background.alpha(0.85))
                .inert()
                .child(ic(&I::PAPERCLIP, tk.r(1.0), tk.fg))
                .child(
                    text(t("assistant:composer.dropToAttach"))
                        .font(tk.tsm(500.0))
                        .color(tk.fg),
                ),
        );
    }
    // The questions waiting their turn, right above the box they were typed in.
    let boxed = if !o.compact && !a.queued.is_empty() {
        col()
            .w_full()
            .gap(tk.r(0.5))
            .child(queue_tray(app, tk, o.host, layer))
            .child(surface)
    } else {
        surface
    };
    let mut c = col()
        .w_full()
        .gap(if o.hero { tk.r(1.0) } else { tk.r(0.75) })
        .child(boxed);
    let show_suggestions = o.suggestions && !a.streaming;
    let _ = trimmed;
    if show_suggestions {
        c = c.child(suggestions(tk, o.host));
    }
    c
}

/// `.kb-composer-glass`: the card (dark: card mixed 8 % toward the foreground) at the glass
/// opacity over a 12 px backdrop blur; light: a black 8 % hairline and a 1 px drop; dark: a
/// white 5 % hairline and a 3 % top highlight.
pub fn glass(tk: &Tk, el: El) -> El {
    if tk.dark {
        let surface = rune::color::hex("#292929").unwrap_or(tk.card);
        el.frost(surface.alpha(0.8), 12.0)
            .box_shadow(Shadow {
                spread: 1.0,
                color: Color::WHITE.alpha(0.05),
                ..Shadow::default()
            })
            .box_shadow(Shadow {
                y: 1.0,
                color: Color::WHITE.alpha(0.03),
                inset: true,
                ..Shadow::default()
            })
    } else {
        el.frost(tk.card.alpha(0.8), 12.0)
            .box_shadow(Shadow {
                spread: 1.0,
                color: Color::BLACK.alpha(0.08),
                ..Shadow::default()
            })
            .box_shadow(Shadow {
                y: 1.0,
                blur: 2.0,
                color: Color::BLACK.alpha(0.05),
                ..Shadow::default()
            })
    }
}

/// "3 files in this chat": the files earlier messages (or a tool) brought into the chat, which
/// every later turn names again. One quiet pill beside the page's; a press lists them, each
/// row removing its file from the chat (`chat::remove_chat_file`).
fn chat_files_pill(app: &App, tk: &Tk, host: &'static str, layer: &mut Vec<El>) -> El {
    let a = &app.assistant;
    let key = format!("asst-chat-files-{host}");
    let open = a.files_menu == Some(host);
    let label = crate::i18n::tc(
        "assistant:composer.chatFiles.count",
        a.chat_files.len(),
        &[],
    );
    let h = tk.r(1.5);
    let pill = row()
        .key(key.clone())
        .h(h)
        .min_w(0.0)
        .pl(tk.r(0.5))
        .pr(tk.r(0.375))
        .gap(tk.r(0.375))
        .center_y()
        .radius(h / 2.0)
        .fill(button::soft_fill(tk))
        .hover(tk.fg.alpha(if tk.dark { 0.06 } else { 0.05 }))
        .hover_group()
        .role("button")
        .label(label.clone())
        .help(t("assistant:composer.chatFiles.help"))
        .focusable(true)
        .child(ic(&I::PAPERCLIP, tk.r(0.75), tk.muted_fg).a11y_hidden())
        .child(
            oneline::revealed(label, Cut::End)
                .font(tk.txs(500.0))
                .color(tk.fg),
        )
        .child(
            ic(&I::CHEVRON_DOWN, tk.r(0.75), tk.muted_fg)
                .group_color(tk.fg)
                .a11y_hidden(),
        );
    let pill = crate::ui::popup::trigger(
        pill,
        crate::ui::popup::Kind::Menu,
        open,
        move |s: &mut App| {
            s.assistant.files_menu = if s.assistant.files_menu == Some(host) {
                None
            } else {
                Some(host)
            };
        },
    );
    if open {
        let mut p =
            crate::ui::popup::Popup::menu(key.clone(), |s: &mut App| s.assistant.files_menu = None)
                .list_key(format!("{key}-menu"));
        p.add(
            col()
                .w_full()
                .px(tk.r(0.5))
                .pt(tk.r(0.25))
                .pb(tk.r(0.375))
                .gap(2.0)
                .child(
                    text(t("assistant:composer.chatFiles.title"))
                        .font(tk.txs(500.0))
                        .color(tk.fg),
                )
                .child(
                    text(t("assistant:composer.chatFiles.hint"))
                        .font(tk.t2xs(400.0))
                        .color(tk.muted_fg)
                        .wrap(),
                ),
        );
        for (i, f) in a.chat_files.iter().enumerate() {
            let item = format!("{key}-file-{i}");
            let named = tr(
                "assistant:composer.chatFiles.removeNamed",
                &[("filename", &f.view.filename)],
            );
            let id = f.key.clone();
            p.item(
                chat_file_row(tk, &f.view, named).on_press(move |s: &mut App| {
                    chat::remove_chat_file(s, &id);
                }),
                item,
                f.view.filename.clone(),
                true,
                false,
            );
        }
        p.mount(
            tk,
            layer,
            col()
                .w(tk.r(20.0))
                .max_w(tk.r(20.0))
                .padding(tk.r(0.25))
                .label(t("assistant:composer.chatFiles.title")),
            |l| crate::shell::glass(tk, l),
            rune_kit::Placement::TopStart,
            4.0,
        );
    }
    row()
        .max_w(tk.r(16.0))
        .shrink()
        .role("listitem")
        .label(t("assistant:composer.chatFiles.title"))
        .child(pill)
}

/// One file of the chat in its list: the type's glyph, the name (cut in its middle), its type
/// and size, and the row's one action, Remove.
fn chat_file_row(tk: &Tk, f: &AttachmentView, label: String) -> El {
    let glyph: &'static Icon = match kind_of(&f.filename, f.kind.as_deref()) {
        Some("spreadsheet" | "delimited") => &I::FILE_SPREADSHEET,
        Some("pdf") => &I::FILE_TEXT,
        Some("image") => &I::FILE_IMAGE,
        _ => &I::FILE,
    };
    let mut parts = vec![ext(&f.filename).to_uppercase()];
    if let Some(n) = f.size_bytes.filter(|n| *n > 0) {
        parts.push(format_size(n));
    }
    parts.retain(|p| !p.is_empty());
    row()
        .w_full()
        .min_w(0.0)
        .px(tk.r(0.5))
        .py(tk.r(0.375))
        .gap(tk.r(0.5))
        .center_y()
        .radius(tk.r(0.25))
        .hover(tk.accent)
        .focus_highlight(tk.accent)
        .hover_group()
        .role("menuitem")
        .label(label)
        .child(ic(glyph, tk.r(1.0), tk.muted_fg).a11y_hidden())
        .child(
            col()
                .grow(1.0)
                .w(0.0)
                .min_w(0.0)
                .child(
                    oneline::revealed(f.filename.clone(), Cut::Middle)
                        .font(tk.txs(500.0))
                        .color(tk.fg),
                )
                .child(card_caption(tk, parts.join(" · "))),
        )
        .child(
            text(t("assistant:composer.chatFiles.remove"))
                .font(tk.txs(500.0))
                .color(tk.muted_fg)
                .group_color(tk.fg)
                .a11y_hidden(),
        )
}

/// The queue tray's height (rem) once it scrolls: three rows (3.25 rem each, more for one cut
/// at two lines or carrying files) and enough of the next that it reads as cut off.
const QUEUE_MAX_H: f32 = 12.5;

/// The queue tray: the questions waiting their turn, in the order they will be sent, on the
/// composer's own glass right above its box. More than three scroll inside it.
fn queue_tray(app: &App, tk: &Tk, host: &'static str, layer: &mut Vec<El>) -> El {
    let a = &app.assistant;
    let mut list = col()
        .key(format!("asst-queue-{host}"))
        .w_full()
        .role("list")
        .label(t("assistant:queue.label"));
    for (i, q) in a.queued.iter().enumerate() {
        if i > 0 {
            list =
                list.child(crate::ui::hairline(tk.border.alpha(tk.border.a * 0.7)).a11y_hidden());
        }
        list = list.child(queue_row(app, tk, host, i == 0, q, layer));
    }
    if a.queued.len() > 3 {
        list = list.max_h(tk.r(QUEUE_MAX_H)).scroll(rune::ScrollSpec {
            stick_bottom: false,
        });
    }
    // The rows clip to the corners inside the glass, whose hairline is drawn outside its box.
    let rows = col().w_full().clip_rounded(tk.r(1.0)).child(list);
    glass(tk, col().w_full().radius(tk.r(1.0)).child(rows))
}

/// One queued question: its text cut to two lines (whole on hover), how many files it carries,
/// then Send now, Edit, Remove and, on every row but the first, ⋯ with Move to front.
fn queue_row(
    app: &App,
    tk: &Tk,
    host: &'static str,
    first: bool,
    q: &chat::Queued,
    layer: &mut Vec<El>,
) -> El {
    let key = format!("asst-queue-{host}-{}", q.id);
    let files_only = q.prompt.is_empty();
    let title = if files_only {
        t("assistant:queue.addMessage")
    } else {
        q.prompt.clone()
    };
    let mut body = col().grow(1.0).w(0.0).min_w(tk.r(6.0)).gap(2.0).child(
        text(title.clone())
            .font(tk.tsm(400.0))
            .color(tk.fg)
            .wrap_anywhere()
            .max_lines(2)
            .help_when_truncated(title.clone()),
    );
    if q.held && !files_only {
        body = body.child(
            text(t("assistant:queue.held"))
                .font(tk.txs(400.0))
                .color(tk.muted_fg),
        );
    }
    if !q.files.is_empty() {
        body = body.child(
            row()
                .gap(tk.r(0.25))
                .center_y()
                .child(ic(&I::PAPERCLIP, tk.r(0.75), tk.muted_fg).a11y_hidden())
                .child(
                    text(crate::i18n::tc("assistant:queue.files", q.files.len(), &[]))
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg),
                ),
        );
    }
    let icon = |part: &str, glyph: &'static Icon, label: String| {
        button::icon_button(
            tk,
            format!("{key}-{part}"),
            Variant::Ghost,
            tk.r(1.75),
            glyph,
            tk.r(0.875),
            label,
        )
    };
    let id = q.id.clone();
    let send = button::button(
        tk,
        format!("{key}-send"),
        Variant::Outline,
        Size::Xs,
        Some(&I::CORNER_DOWN_RIGHT),
        &t("assistant:queue.sendNow"),
        true,
    )
    .help({
        let help = t(if app.assistant.streaming {
            "assistant:queue.sendNowHelp"
        } else {
            "assistant:queue.sendFirstHelp"
        });
        // The shortcut sends the first row (`send_now_key`).
        if first {
            format!("{help}  {}", send_now_shortcut())
        } else {
            help
        }
    })
    .on_press(move |s: &mut App| chat::send_now(s, &id));
    let id = q.id.clone();
    let edit = icon("edit", &I::PENCIL, t("assistant:queue.edit"));
    let edit = if chat::uploading(app) {
        edit.disabled(true)
            .focusable(false)
            .opacity(0.5)
            .help(t("assistant:composer.attachmentUploading"))
    } else {
        edit.on_press(move |s: &mut App| chat::edit_queued(s, &id))
    };
    let id = q.id.clone();
    let remove = icon("remove", &I::TRASH_2, t("assistant:queue.remove"))
        .on_press(move |s: &mut App| chat::remove_queued(s, &id));
    let mut controls = row().gap(tk.r(0.125)).center_y();
    if !files_only {
        controls = controls.child(send.mr(tk.r(0.25)));
    }
    controls = controls.child(edit).child(remove);
    // On the first row the menu would be empty: it is already at the front. Its place stays,
    // so the rows' controls line up.
    if first {
        controls = controls.child(rune::el().size(tk.r(1.75), tk.r(1.75)).a11y_hidden());
    } else {
        let open = app.assistant.queue_menu.as_deref() == Some(q.id.as_str());
        let id = q.id.clone();
        controls = controls.child(crate::ui::popup::trigger(
            icon("more", &I::ELLIPSIS, t("assistant:page.moreActions")),
            crate::ui::popup::Kind::Menu,
            open,
            move |s: &mut App| {
                s.assistant.queue_menu = if s.assistant.queue_menu.as_deref() == Some(id.as_str()) {
                    None
                } else {
                    Some(id.clone())
                };
            },
        ));
        if open {
            let mut p = crate::ui::popup::Popup::menu(format!("{key}-more"), |s: &mut App| {
                s.assistant.queue_menu = None
            })
            .list_key(format!("{key}-menu"));
            let id = q.id.clone();
            let l = t("assistant:queue.moveToFront");
            p.item(
                crate::shell::menu_row(tk, format!("{key}-front"), Some(&I::ARROW_UP), &l, None)
                    .on_press(move |s: &mut App| {
                        s.assistant.queue_menu = None;
                        chat::move_to_front(s, &id);
                    }),
                format!("{key}-front"),
                l,
                true,
                false,
            );
            p.mount(
                tk,
                layer,
                col()
                    .min_w(tk.r(11.0))
                    .padding(tk.r(0.25))
                    .label(t("assistant:page.moreActions")),
                |l| crate::shell::glass(tk, l),
                rune_kit::Placement::TopEnd,
                4.0,
            );
        }
    }
    row()
        .key(key)
        .w_full()
        .min_h(tk.r(3.25))
        .px(tk.r(0.75))
        .py(tk.r(0.5))
        .gap(tk.r(0.5))
        .center_y()
        .role("listitem")
        .label(title)
        .child(body)
        .child(controls)
}

/// The text field: `text-base leading-relaxed px-4 pt-4 pb-1`, growing up to 176 px.
fn field(app: &App, tk: &Tk, o: Opts) -> El {
    let style = rune::TextStyle::new(tk.r(1.0), 400.0).lh(tk.r(1.625));
    let host = o.host;
    let input = text_input(&app.assistant.draft, style)
        .key(format!("asst-input-{host}"))
        .w_full()
        .color(tk.fg)
        .placeholder(
            t(if chat::files_ready(app) {
                "assistant:composer.analyzeTableHint"
            } else {
                "assistant:composer.placeholder"
            }),
            tk.muted_fg.alpha(0.45),
        )
        .caret(tk.fg, tk.primary.alpha(0.3))
        .label(t("assistant:composer.placeholder"))
        .on_edit(|s: &mut App| &mut s.assistant.draft)
        .on_input_change(|s: &mut App, _tx: &mut Tx| {
            s.assistant.recall = None;
            // `setDraft`: a parked handoff stays only while the draft has text.
            if s.assistant.draft.text.trim().is_empty() {
                s.assistant.parked = None;
            }
        })
        // Return sends (or queues); a refused send keeps the text. Shift+Return breaks the line.
        .on_submit(move |s: &mut App, _tx: &mut Tx| submit_from(s, host))
        .on_input_key(move |s: &mut App, ev: &KeyEvent, _tx: &mut Tx| {
            // The folded dock shows no queue, so the shortcut for its first row is off there.
            (!o.compact && send_now_key(s, ev)) || recall_key(s, ev)
        });
    let grow = rune::auto_grow(input, 1, 8).max_h(176.0);
    if o.compact {
        // `pr-14 pl-4 pt-3.5 pb-0`; the button sits in the right padding.
        return col()
            .min_w(0.0)
            .grow(1.0)
            .pl(tk.r(1.0))
            .pr(tk.r(0.5))
            .pt(tk.r(0.875))
            .pb(tk.r(0.875))
            .child(grow);
    }
    col()
        .w_full()
        .min_h(0.0)
        .grow(1.0)
        .px(tk.r(1.0))
        .pt(tk.r(1.0))
        .pb(tk.r(0.25))
        .child(grow)
}

/// A send from the closed bar opens the panel so the answer is in view; the panel's composer
/// takes focus when the panel was not already showing the assistant (useAssistantComposer).
fn submit_from(s: &mut App, host: &str) {
    if host == "bar" {
        let focus = !s.assistant.tab_open;
        super::open_panel(s);
        if focus {
            s.assistant.draft.focused = true;
        }
    }
    chat::submit(s);
}

/// `⌘↩` on macOS, `Ctrl+Enter` elsewhere: Send now on the first queued question.
fn send_now_shortcut() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘↩"
    } else {
        "Ctrl+Enter"
    }
}

/// ⌘↩ / Ctrl+Enter in the composer: the first queued question's Send now (`chat::send_now`),
/// whatever is being typed; the draft stays. With nothing queued the key is the field's own.
fn send_now_key(s: &mut App, ev: &KeyEvent) -> bool {
    let m = ev.mods;
    if ev.key != Key::Enter || !(m.cmd || m.ctrl) || m.shift || m.alt {
        return false;
    }
    let Some(id) = s.assistant.queued.first().map(|q| q.id.clone()) else {
        return false;
    };
    chat::send_now(s, &id);
    true
}

/// ArrowUp/ArrowDown recall of this conversation's earlier prompts (composerPromptHistory.ts):
/// only from an empty field or an active recall, and only at the text's edge.
fn recall_key(s: &mut App, ev: &KeyEvent) -> bool {
    let up = match ev.key {
        Key::Up => true,
        Key::Down => false,
        _ => return false,
    };
    if ev.mods.shift || ev.mods.alt || ev.mods.cmd || ev.mods.ctrl {
        return false;
    }
    let a = &mut s.assistant;
    // Files wait for the next message: the arrows stay with the text being written for them.
    if !a.files.is_empty() {
        return false;
    }
    if a.recall.is_none() && !a.draft.text.is_empty() {
        return false;
    }
    let caret = a.draft.focus;
    let at_edge = if up {
        !a.draft.text[..caret.min(a.draft.text.len())].contains('\n')
    } else {
        !a.draft.text[caret.min(a.draft.text.len())..].contains('\n')
    };
    if !at_edge {
        return false;
    }
    let prompts: Vec<String> = a
        .messages
        .iter()
        .filter(|m| m.role == Role::User && !m.content.trim().is_empty())
        .map(|m| m.content.clone())
        .collect();
    if prompts.is_empty() {
        return false;
    }
    let next = match (a.recall, up) {
        (None, true) => Some(prompts.len() - 1),
        (None, false) => return false,
        (Some(0), true) => return false,
        (Some(i), true) => Some(i - 1),
        (Some(i), false) if i + 1 < prompts.len() => Some(i + 1),
        // Past the newest: back to an empty draft.
        (Some(_), false) => None,
    };
    let text = next.map(|i| prompts[i].clone()).unwrap_or_default();
    let mut e = TextEdit::new(&text);
    e.focused = true;
    e.set_caret(text.len());
    a.draft = e;
    a.recall = next;
    a.parked = None;
    true
}

/// The toolbar: attach, the model picker, then send
/// (`min-h-[44px] px-2.5 pb-2.5 gap-1`).
fn toolbar(app: &App, cx: &mut Cx<App>, tk: &Tk, o: Opts, layer: &mut Vec<El>) -> El {
    let attach = crate::ui::icon_button(
        tk,
        &format!("asst-attach-{}", o.host),
        &I::PLUS,
        &t("assistant:composer.attach"),
    )
    .on_press(|s: &mut App, tx: &mut Tx| attach_file(s, tx));
    if app.assistant.picker.open == Some(o.host) {
        picker::mount(app, cx, tk, o.host, layer);
    }
    // Keep the model and any chat override together by Send. Measure the actual
    // composer, since the panel and page can be resized independently.
    let compact = cx
        .layout_size(&format!("asst-composer-{}", o.host))
        .is_some_and(|[w, _]| w < tk.r(30.0));
    let mut pick = row()
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .justify_end()
        .gap(2.0)
        .center_y()
        .child(picker::trigger(app, tk, o.host));
    if app.assistant.permission != chat::default_mode(app) {
        pick = pick.child(picker::view::permission_trigger(
            app, tk, o.host, false, compact,
        ));
    }
    let streaming = app.assistant.streaming;
    let mut actions = row().gap(tk.r(0.5)).center_y();
    if streaming {
        actions = actions.child(stop_button(tk, o.host));
    }
    if !streaming || !app.assistant.draft.text.trim().is_empty() || chat::files_ready(app) {
        actions = actions.child(send_button(app, tk, o.host));
    }
    let bar = row()
        .w_full()
        .min_h(44.0)
        .px(tk.r(0.625))
        .pb(tk.r(0.625))
        .gap(tk.r(0.25))
        .center_y()
        .child(attach);
    if app.assistant.picker.perm_open == Some(o.host) {
        picker::view::permission_menu(app, tk, o.host, layer);
    }
    bar.child(pick).child(actions)
}

/// The round Stop button: a secondary circle beside Send rather than a destructive red, as
/// stopping an answer loses nothing.
fn stop_button(tk: &Tk, host: &str) -> El {
    button::icon_button(
        tk,
        format!("asst-stop-{host}"),
        Variant::Outline,
        tk.r(2.0),
        &STOP_MARK,
        12.0,
        t("assistant:composer.stopGenerating"),
    )
    .on_press(chat::abort)
}

/// The round send button, the composer's primary (a dimmed primary while there is nothing to
/// send). While an answer streams it queues (`ListPlus`). Named by why it is held, else by what
/// it does; the tooltip adds the keys.
fn send_button(app: &App, tk: &Tk, host: &str) -> El {
    let blocked = chat::send_blocked_reason(app);
    let can = chat::can_submit(app);
    let queue = can && app.assistant.streaming;
    let label = blocked.clone().unwrap_or_else(|| {
        t(if queue {
            "assistant:composer.queueMessage"
        } else {
            "assistant:composer.sendMessage"
        })
    });
    let tip = blocked.clone().unwrap_or_else(|| {
        let (send, newline) = if cfg!(target_os = "macos") {
            ("↩", "⇧↩")
        } else {
            ("Enter", "Shift+Enter")
        };
        format!(
            "{label}  {send}   {}  {newline}",
            t("assistant:composer.newLine")
        )
    });
    let (glyph, size): (&'static Icon, f32) = if queue {
        (&I::LIST_PLUS, tk.r(1.0))
    } else {
        (&SEND_ARROW, 14.0)
    };
    let b = button::icon_button(
        tk,
        format!("asst-send-{host}"),
        Variant::Default,
        tk.r(2.0),
        glyph,
        size,
        label,
    )
    .help(tip);
    if can {
        b.on_press({
            let host = host.to_owned();
            move |s: &mut App| submit_from(s, &host)
        })
    } else {
        b.focusable(false).disabled(true).opacity(0.5)
    }
}

/// `Suggestions`: `flex-wrap justify-center gap-2` pills that put the prompt in the field.
fn suggestions(tk: &Tk, host: &'static str) -> El {
    let mut r = row().w_full().flex_wrap().justify_center().gap(tk.r(0.5));
    for (i, (glyph, key)) in PROMPTS.iter().enumerate() {
        let label = t(&format!("assistant:prompts.{key}.text"));
        let prompt_key = format!("assistant:prompts.{key}.prompt");
        r = r.child(
            button::button(
                tk,
                format!("asst-suggest-{host}-{i}"),
                Variant::Outline,
                Size::Sm,
                Some(*glyph),
                &label,
                true,
            )
            .on_press(move |s: &mut App| fill_prompt(s, &t(&prompt_key))),
        );
    }
    r
}

/// A suggestion or launcher row: the prompt replaces the draft and the field takes focus.
pub fn fill_prompt(s: &mut App, prompt: &str) {
    let mut e = TextEdit::new(prompt);
    e.focused = true;
    e.set_caret(prompt.len());
    s.assistant.draft = e;
    s.assistant.recall = None;
    s.assistant.parked = None;
}

/// The context the next question shares, as cards beside the attached files (`tray::build`):
/// the page first, then the item and the chart selection, each removable like a file. A page
/// left out stays as a dimmed card; a press shares it again. The folded dock shows only the
/// parts beyond the page, so nothing is shared that the user cannot see before Send.
///
/// A new chat or a parked page request shows the page as a card. Ongoing chats use
/// a one-line pill. Both shapes let the user remove or restore the page before sending.
pub fn context_cards(app: &App, tk: &Tk, host: &str, compact: bool) -> Vec<El> {
    let mut cards = Vec::new();
    if !compact
        && !chat::private(app)
        && let Some((page, on)) = tray::page_chip(app)
    {
        let key = format!("asst-context-page-{host}");
        let press = if on {
            ContextPress::Remove(Box::new(tray::toggle_page))
        } else {
            ContextPress::Restore(Box::new(tray::toggle_page))
        };
        cards.push(
            if tray::page_known(app)
                || (!app.assistant.messages.is_empty() && app.assistant.parked.is_none())
            {
                context_pill(tk, key, &I::LAYOUT_DASHBOARD, page.to_owned(), press)
            } else {
                context_card(
                    tk,
                    key,
                    &I::LAYOUT_DASHBOARD,
                    page.to_owned(),
                    t("assistant:composer.contextPage"),
                    press,
                )
            },
        );
    }
    for (i, c) in tray::build(app).chips.into_iter().enumerate() {
        let part = c.part;
        if chat::private(app) && !matches!(part, tray::Part::Pinned) {
            continue;
        }
        let (glyph, kind): (&'static Icon, &str) = match part {
            tray::Part::Pinned => (&I::PIN, "assistant:composer.contextPinned"),
            tray::Part::Open => (&I::FOCUS, "assistant:composer.contextOpen"),
            tray::Part::Chart => (&I::CHART_COLUMN, "assistant:composer.contextChart"),
        };
        cards.push(context_card(
            tk,
            format!("asst-context-{host}-{i}"),
            glyph,
            c.label,
            t(kind),
            ContextPress::Remove(Box::new(move |s: &mut App| tray::remove(s, part))),
        ));
    }
    cards
}

enum ContextPress {
    /// Shared: a remove button on hover, as on a file.
    Remove(Box<dyn Fn(&mut App)>),
    /// Left out: the dimmed card itself shares it again.
    Restore(Box<dyn Fn(&mut App)>),
}

/// The frame context and file cards share: bounded width (the text inside cuts), the hairline
/// border and the background at `fill` opacity.
fn card_shell(tk: &Tk, key: String, fill: f32) -> El {
    row()
        .key(key)
        .max_w(tk.r(16.0))
        .shrink()
        .gap(tk.r(0.625))
        .center_y()
        .radius(tk.r(0.75))
        .border(1.0, tk.border.alpha(tk.border.a * 0.7))
        .border_layout()
        .fill(tk.background.alpha(fill))
        .padding(tk.r(0.375))
        .pr(tk.r(0.75))
        .hover_group()
}

/// A card's second line (what it is, or that it is left out): cut at the end, whole on hover.
fn card_caption(tk: &Tk, details: String) -> El {
    oneline::revealed(details, Cut::End)
        .font(tk.t2xs(400.0))
        .color(tk.muted_fg)
}

/// One context card, shaped like `attachment_card`: a tile, the name and what it is.
fn context_card(
    tk: &Tk,
    key: String,
    glyph: &'static Icon,
    name: String,
    kind: String,
    press: ContextPress,
) -> El {
    let off = matches!(press, ContextPress::Restore(_));
    // Page titles and item labels read as prose: cut at the end, whole on hover.
    let mut title = oneline::revealed(name.clone(), Cut::End)
        .font(tk.txs(500.0))
        .color(if off { tk.muted_fg } else { tk.fg });
    if off {
        title = title.strike(0, name.len(), None);
    }
    let details = if off {
        t("assistant:composer.contextLeftOut")
    } else {
        kind
    };
    let card = card_shell(tk, key.clone(), if off { 0.3 } else { 0.6 })
        .role("listitem")
        .label(name.clone())
        .child(
            row()
                .size(tk.r(2.25), tk.r(2.25))
                .center()
                .radius(tk.r(0.5))
                .fill(tk.muted.alpha(if off { 0.5 } else { 1.0 }))
                .a11y_hidden()
                .child(ic(glyph, tk.r(1.0), tk.muted_fg)),
        )
        .child(
            // `shrink`, not just `min_w(0)`: see `attachment_card`.
            col().shrink().child(title).child(card_caption(tk, details)),
        );
    match press {
        ContextPress::Restore(f) => card
            .hover(tk.muted.alpha(0.6))
            .role("button")
            .label(tr("assistant:composer.sharePage", &[("page", &name)]))
            .focusable(true)
            .on_press(move |s: &mut App| f(s)),
        ContextPress::Remove(f) => card.child(
            remove_badge(
                tk,
                format!("{key}-remove"),
                tr("assistant:panel.removeContext", &[("label", &name)]),
                tr("assistant:panel.removeContext", &[("label", &name)]),
            )
            .on_press(move |s: &mut App| f(s)),
        ),
    }
}

/// A context part this chat already knows, as one line: the stock removable chip
/// (`ui::filter_chip`'s 1.5 rem soft pill) with the part's icon. Shared, a press removes it
/// from the next question; left out, it is dimmed with its name struck, and a press shares it
/// again. Named as the card names the same two actions.
fn context_pill(
    tk: &Tk,
    key: String,
    glyph: &'static Icon,
    name: String,
    press: ContextPress,
) -> El {
    let off = matches!(press, ContextPress::Restore(_));
    let h = tk.r(1.5);
    let ink = if off { tk.muted_fg } else { tk.fg };
    let fill = button::soft_fill(tk);
    let mut title = oneline::revealed(name.clone(), Cut::End)
        .font(tk.txs(500.0))
        .color(ink);
    if off {
        title = title.strike(0, name.len(), None);
    }
    let label = if off {
        tr("assistant:composer.sharePage", &[("page", &name)])
    } else {
        tr("assistant:panel.removeContext", &[("label", &name)])
    };
    let mut pill = row()
        .key(format!("{key}-{}", if off { "restore" } else { "remove" }))
        .h(h)
        .min_w(0.0)
        .pl(tk.r(0.5))
        .pr(tk.r(if off { 0.625 } else { 0.375 }))
        .gap(tk.r(0.375))
        .center_y()
        .radius(h / 2.0)
        .fill(fill.alpha(fill.a * if off { 0.5 } else { 1.0 }))
        .hover(tk.fg.alpha(if tk.dark { 0.06 } else { 0.05 }))
        .hover_group()
        .role("button")
        .label(label.clone())
        .help(label)
        .focusable(true)
        .child(ic(glyph, tk.r(0.75), tk.muted_fg).a11y_hidden())
        .child(title);
    if !off {
        pill = pill.child(
            ic(&I::X, tk.r(0.75), tk.muted_fg)
                .group_color(tk.fg)
                .a11y_hidden(),
        );
    }
    let f = match press {
        ContextPress::Remove(f) | ContextPress::Restore(f) => f,
    };
    row()
        .key(key)
        .max_w(tk.r(16.0))
        .shrink()
        .role("listitem")
        .label(name)
        .child(pill.on_press(move |s: &mut App| f(s)))
}

/// The × on a card's corner, shown while the card is hovered. It stays special: a 20 px badge
/// that overlaps the card's corner, so it keeps an opaque fill and a hairline (no shadow).
fn remove_badge(tk: &Tk, key: String, label: String, help: String) -> El {
    row()
        .key(key)
        .absolute(0.0, 0.0)
        .size(20.0, 20.0)
        .offset(-6.0, -6.0)
        .center()
        .radius(tk.r(0.625))
        .border(1.0, tk.border)
        .border_layout()
        .fill(tk.background)
        .hover(tk.accent)
        .group_opacity(0.0, 1.0)
        .role("button")
        .label(label)
        .help(help)
        .focusable(true)
        .child(ic(&I::X, tk.r(0.75), tk.muted_fg))
}

/// `ChatAttachmentCard`: a type tile, the name, the type and size, and a remove button on hover
/// when `remove` names the file.
pub fn attachment_card(tk: &Tk, f: &AttachmentView, uploading: bool, remove: Option<String>) -> El {
    let glyph: &'static Icon = match kind_of(&f.filename, f.kind.as_deref()) {
        Some("spreadsheet" | "delimited") => &I::FILE_SPREADSHEET,
        Some("pdf") => &I::FILE_TEXT,
        Some("image") => &I::FILE_IMAGE,
        _ => &I::FILE,
    };
    let details = if uploading {
        t("assistant:composer.attachmentUploading")
    } else {
        let mut parts = vec![ext(&f.filename).to_uppercase()];
        if let Some(n) = f.size_bytes.filter(|n| *n > 0) {
            parts.push(format_size(n));
        }
        parts.retain(|p| !p.is_empty());
        parts.join(" · ")
    };
    let mut tile = row()
        .size(tk.r(2.25), tk.r(2.25))
        .center()
        .radius(tk.r(0.5))
        .fill(tk.muted)
        .child(ic(glyph, tk.r(1.0), tk.muted_fg));
    if uploading {
        tile = tile.child(
            row()
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .center()
                .fill(tk.background.alpha(0.7))
                .child(crate::txdetail::widgets::spinner(tk, tk.r(1.0))),
        );
    }
    let key = format!(
        "asst-file-{}",
        remove.clone().unwrap_or_else(|| f.filename.clone())
    );
    let mut card = card_shell(tk, key.clone(), 0.6)
        .role("group")
        .label(f.filename.clone())
        .child(tile.a11y_hidden())
        .child(
            // `shrink`, not just `min_w(0)`: the name cuts inside the card only when this column
            // may narrow below the name's width.
            col()
                .shrink()
                .child(
                    oneline::revealed(f.filename.clone(), Cut::Middle)
                        .font(tk.txs(500.0))
                        .color(tk.fg),
                )
                .child(card_caption(tk, details)),
        );
    if let Some(k) = remove {
        let named = tr(
            "assistant:composer.removeAttachmentNamed",
            &[("filename", &f.filename)],
        );
        card = card.child(
            remove_badge(
                tk,
                format!("{key}-remove"),
                named,
                t("assistant:composer.removeAttachment"),
            )
            .on_press(move |s: &mut App| s.assistant.files.retain(|f| f.key != k)),
        );
    }
    card
}

// ---- Attaching -------------------------------------------------------------------------------

/// `attachFile`: the native picker, then the daemon stages the file for this book.
pub fn attach_file(app: &mut App, tx: &mut Tx) {
    if !app.prefs.ai_features {
        return;
    }
    if chat::book_now(app).is_none() {
        chat::refuse_book_loading(app, None);
        return;
    }
    if chat::file_count(app) >= MAX_FILES {
        limit_toast(app);
        return;
    }
    let mut options = rune::FileDialogOptions {
        title: t("assistant:composer.attach"),
        ..Default::default()
    };
    options = options.filter("Kassiber", &EXTENSIONS);
    tx.open_file(options, |a: &mut App, result, _tx| {
        if let Ok(Some(path)) = result {
            attach_paths(a, &[path]);
        }
    });
}

fn limit_toast(app: &mut App) {
    let max = MAX_FILES.to_string();
    app.toast(
        ToastTone::Info,
        &tr("assistant:composer.attachmentLimit.title", &[("max", &max)]),
        Some(tr(
            "assistant:composer.attachmentLimit.body",
            &[("max", &max)],
        )),
        Some("assistant-attachmentLimit"),
    );
}

/// A picked file's bytes, read only up to `limit` (+1 to tell it is over): a multi-gigabyte
/// pick is refused without loading it. `None`: larger than `limit`. Only regular files.
fn read_bounded(p: &std::path::Path, limit: usize) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::Read;
    let file = std::fs::File::open(p)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    if meta.len() > limit as u64 {
        return Ok(None);
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    // The file can grow between the size check and the read.
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() <= limit).then_some(bytes))
}

/// Files picked or dropped: each is read and handed to the daemon one after another, shown as an
/// uploading card meanwhile.
pub fn attach_paths(app: &mut App, paths: &[std::path::PathBuf]) {
    if !app.prefs.ai_features {
        return;
    }
    // The files belong to the book open at the user's action.
    let Some(book) = chat::book_now(app) else {
        chat::refuse_book_loading(app, None);
        return;
    };
    let mut unsupported = false;
    for p in paths {
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !EXTENSIONS.contains(&ext(&name).as_str()) {
            unsupported = true;
            continue;
        }
        if chat::file_count(app) >= MAX_FILES {
            limit_toast(app);
            break;
        }
        let bytes = match read_bounded(p, MAX_UPLOAD) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                app.toast(
                    ToastTone::Warning,
                    &t("assistant:composer.attachmentTooLarge.title"),
                    Some(tr(
                        "assistant:composer.attachmentTooLarge.bodyNamed",
                        &[("filename", &name)],
                    )),
                    Some("assistant-attachmentTooLarge"),
                );
                continue;
            }
            Err(_) => {
                app.toast(
                    ToastTone::Warning,
                    &t("assistant:composer.attachmentFailed"),
                    Some(name.clone()),
                    Some("assistant-attachment-failed"),
                );
                continue;
            }
        };
        if bytes.is_empty() {
            continue;
        }
        app.assistant.next_file += 1;
        let key = format!("upload-{}", app.assistant.next_file);
        let view = AttachmentView {
            kind: kind_of(&name, None).map(str::to_owned),
            size_bytes: Some(bytes.len() as u64),
            filename: name,
        };
        app.assistant.files.push(ChatFile {
            key: key.clone(),
            view,
            state: FileState::Uploading,
            book: Some(book.clone()),
        });
        app.assistant.uploads.push(Upload {
            key,
            bytes,
            offset: 0,
            upload_id: None,
            book: book.clone(),
        });
    }
    if unsupported {
        app.toast(
            ToastTone::Warning,
            &t("assistant:composer.attachmentUnsupported.title"),
            Some(t("assistant:composer.attachmentUnsupported.body")),
            Some("assistant-attachmentUnsupported"),
        );
    }
    start_queue(app);
}

/// Starts the upload queue unless a chunk is in flight: re-sending the pending chunk (same id
/// and offset) would fail the daemon's offset check and abort a valid upload.
fn start_queue(app: &mut App) {
    if !app.assistant.uploads.is_empty() && !app.assistant.upload_busy {
        send_chunk(app);
    }
}

/// Sends the next chunk of the first queued upload.
fn send_chunk(app: &mut App) {
    let Some(u) = app.assistant.uploads.first() else {
        app.assistant.upload_busy = false;
        return;
    };
    if !app.prefs.ai_features {
        app.assistant.uploads.clear();
        app.assistant
            .files
            .retain(|f| f.state != FileState::Uploading);
        app.assistant.upload_busy = false;
        return;
    }
    let scope = chat::scope_json(&u.book);
    let end = (u.offset + CHUNK).min(u.bytes.len());
    let chunk = base64(&u.bytes[u.offset..end]);
    let mut args = match &u.upload_id {
        None => {
            let name = app
                .assistant
                .files
                .iter()
                .find(|f| f.key == u.key)
                .map(|f| f.view.filename.clone())
                .unwrap_or_default();
            json!({"filename": name, "total_bytes": u.bytes.len(), "expected_scope": scope})
        }
        Some(id) => json!({"upload_id": id, "expected_scope": scope}),
    };
    args["offset"] = json!(u.offset);
    args["chunk_base64"] = json!(chunk);
    app.assistant.upload_busy = true;
    let key = u.key.clone();
    app.assistant.upload_sent.push_back(key);
    app.send("ui.chat.attachments.upload", args, "assistant.upload");
}

/// The daemon's answer to a chunk: the next chunk, the staged file, or why it failed.
pub fn on_upload_reply(app: &mut App, r: &crate::app::Reply) {
    let sent = app.assistant.upload_sent.pop_front();
    // A chunk of a file the chat let go of (cleared meanwhile): the queue's first file is
    // another one, whose own chunk is already out, or the queue is empty.
    if app.assistant.uploads.first().map(|u| &u.key) != sent.as_ref() {
        if app.assistant.uploads.is_empty() {
            app.assistant.upload_busy = false;
        }
        return;
    }
    let key = app.assistant.uploads[0].key.clone();
    if let Some(e) = &r.error {
        app.assistant.uploads.remove(0);
        app.assistant.files.retain(|f| f.key != key);
        app.toast(
            ToastTone::Warning,
            &t("assistant:composer.attachmentFailed"),
            Some(e.clone()),
            Some("assistant-attachment-failed"),
        );
    } else if r.data["complete"].as_bool() == Some(true) {
        let u = app.assistant.uploads.remove(0);
        let token = r.data["document_token"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        // `stageAttachment`: a file of another book (switched meanwhile), or one already in the
        // chat, is not listed; the first file binds a fresh conversation to its book.
        let bound = app.assistant.book.clone();
        if bound.as_ref().is_some_and(|b| *b != u.book)
            || chat::book_now(app).is_some_and(|b| b != u.book)
        {
            app.assistant.files.retain(|f| f.key != u.key);
            send_chunk(app);
            return;
        }
        if chat::holds_file(app, &token) {
            app.assistant.files.retain(|f| f.key != u.key);
            send_chunk(app);
            return;
        }
        if bound.is_none() {
            app.assistant.book = Some(u.book.clone());
        }
        if let Some(f) = app.assistant.files.iter_mut().find(|f| f.key == u.key) {
            f.state = FileState::Ready;
            if !token.is_empty() {
                f.key = token;
            }
            if let Some(kind) = r.data["source"]["kind"].as_str() {
                f.view.kind = Some(kind.to_owned());
            }
        }
    } else {
        let u = &mut app.assistant.uploads[0];
        u.upload_id = r.data["upload_id"]
            .as_str()
            .map(str::to_owned)
            .or(u.upload_id.take());
        u.offset = (u.offset + CHUNK).min(u.bytes.len());
    }
    send_chunk(app);
}

/// Standard base64 (RFC 4648, padded).
fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads stop at the limit: a file over it is refused, one at it is read whole, and
    /// something that is not a regular file (a directory here) is an error.
    #[test]
    fn attachment_reads_are_bounded() {
        let dir = std::env::temp_dir().join(format!("kassiber-attach-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let at = dir.join("at.csv");
        let over = dir.join("over.csv");
        std::fs::write(&at, [7u8; 16]).unwrap();
        std::fs::write(&over, [7u8; 17]).unwrap();
        assert_eq!(read_bounded(&at, 16).unwrap().unwrap().len(), 16);
        assert!(read_bounded(&over, 16).unwrap().is_none());
        assert!(read_bounded(&dir, 16).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn queue(app: &mut App, key: &str, name: &str) {
        let book: chat::Book = ("w".into(), "p".into());
        app.assistant.files.push(ChatFile {
            key: key.into(),
            view: AttachmentView {
                filename: name.into(),
                kind: None,
                size_bytes: Some(3),
            },
            state: FileState::Uploading,
            book: Some(book.clone()),
        });
        app.assistant.uploads.push(Upload {
            key: key.into(),
            bytes: b"abc".to_vec(),
            offset: 0,
            upload_id: None,
            book,
        });
        send_chunk(app);
    }

    /// A chunk of the only queued upload in flight (a second file was refused): starting the
    /// queue again sends nothing, so the daemon never sees a duplicate offset.
    #[test]
    fn a_chunk_in_flight_is_not_sent_twice() {
        let mut app = crate::app::tests::quiet_app();
        queue(&mut app, "a", "a.csv");
        assert!(app.assistant.upload_busy);
        let sent = app.pending.len();
        start_queue(&mut app);
        assert_eq!(app.pending.len(), sent, "no duplicate chunk");
    }

    fn staged(token: &str) -> crate::app::Reply {
        crate::app::Reply {
            kind: "ui.chat.attachments.upload".into(),
            data: serde_json::json!({"complete": true, "document_token": token}),
            error: None,
            error_detail: serde_json::Value::Null,
            elapsed: Default::default(),
        }
    }

    /// Clearing the chat while file A's last chunk is out, then attaching B: A's answer must not
    /// hand A's staged document to B's card; B's own answer does.
    #[test]
    fn an_abandoned_uploads_answer_does_not_land_on_the_next_file() {
        let mut app = crate::app::tests::quiet_app();
        app.prefs.ai_features = true;
        queue(&mut app, "upload-1", "a.csv");
        chat::start_fresh(&mut app);
        queue(&mut app, "upload-2", "b.csv");
        on_upload_reply(&mut app, &staged("doc-a"));
        let f = &app.assistant.files;
        assert_eq!(f.len(), 1);
        assert_eq!(
            (f[0].key.as_str(), f[0].state),
            ("upload-2", FileState::Uploading)
        );
        on_upload_reply(&mut app, &staged("doc-b"));
        let f = &app.assistant.files[0];
        assert_eq!(
            (f.key.as_str(), f.view.filename.as_str(), f.state),
            ("doc-b", "b.csv", FileState::Ready)
        );
    }

    /// The chat's eight count what it holds anywhere: sent, queued and in the composer. A
    /// ninth file is refused before it is read; with room, the pick goes on to the read.
    #[test]
    fn the_file_limit_counts_sent_and_queued_files() {
        let book: chat::Book = ("w".into(), "p".into());
        let held = |key: &str| ChatFile {
            key: key.into(),
            view: AttachmentView::default(),
            state: FileState::Ready,
            book: Some(book.clone()),
        };
        let mut app = crate::app::tests::quiet_app();
        app.prefs.ai_features = true;
        app.reads.insert(
            "ui.profiles.snapshot".into(),
            crate::app::Reply {
                kind: "ui.profiles.snapshot".into(),
                data: serde_json::json!({"activeWorkspaceId": "w", "activeProfileId": "p"}),
                error: None,
                error_detail: serde_json::Value::Null,
                elapsed: Default::default(),
            },
        );
        app.assistant.chat_files = (0..4).map(|i| held(&format!("sent-{i}"))).collect();
        app.assistant.queued = vec![chat::Queued {
            id: "q".into(),
            held: false,
            prompt: "Later".into(),
            files: (0..2).map(|i| held(&format!("queued-{i}"))).collect(),
            parked: chat::Parked::page(serde_json::Value::Null, book.clone()),
        }];
        app.assistant.files = vec![held("ready-0"), held("ready-1")];
        assert_eq!(chat::file_count(&app), MAX_FILES);
        let missing = std::path::PathBuf::from("/nonexistent/kassiber-test/ninth.csv");
        attach_paths(&mut app, std::slice::from_ref(&missing));
        let keys =
            |app: &App| -> Vec<&'static str> { app.toasts.iter().filter_map(|t| t.key).collect() };
        assert_eq!(keys(&app), ["assistant-attachmentLimit"]);
        // One fewer queued file: there is room, so the pick is read (and this path is not there).
        app.toasts.clear();
        app.assistant.queued[0].files.pop();
        attach_paths(&mut app, &[missing]);
        assert_eq!(keys(&app), ["assistant-attachment-failed"]);
        assert!(app.assistant.uploads.is_empty());
    }

    fn queue_app() -> App {
        let mut app = crate::app::tests::quiet_app();
        app.prefs.ai_features = true;
        app.route = crate::app::Route("/reports".into());
        crate::assistant::choose_here(&mut app, "ollama", "qwen3.6:35b");
        crate::assistant::synthetic::load_queue(&mut app, 4);
        app
    }

    fn queue_view(app: &App, cx: &mut Cx<App>) -> El {
        crate::i18n::set_lang(app.prefs.lang);
        let tk = app.tk();
        let mut layer = vec![];
        let o = Opts {
            host: "panel",
            hero: false,
            suggestions: false,
            compact: app.assistant.bar_unfolded,
        };
        let composer = view(app, cx, &tk, o, &mut layer);
        rune_kit::root(col().w(420.0).padding(tk.r(1.0)).child(composer), layer)
    }

    #[test]
    fn reopened_auto_explains_the_cached_destination_before_releasing_history() {
        use crate::assistant::{
            PermissionMode,
            model::Msg,
            picker::data::{ModelRow, Snapshot},
        };
        let size = (420., 840.);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "reopened",
            size,
            chat::tests::ready_app,
            queue_view,
        ))
        .headless_runtime(size, rune::Env::new(true, 1.0));
        let app = &mut rt.state;
        app.assistant.permission = PermissionMode::Approval;
        app.assistant
            .chat_modes
            .insert("saved".into(), PermissionMode::Auto);
        app.assistant.resume_book = chat::book_now(app);
        app.assistant.resume_generation = app.assistant.generation;
        chat::resumed(
            app,
            vec![Msg::new("q", Role::User, "Previous")],
            Some("saved".into()),
        );
        assert_eq!(app.assistant.permission, PermissionMode::Auto);
        chat::replace_draft(app, "Continue", false);
        chat::submit(app);
        let old = app.assistant.pending_send.clone().unwrap();
        let mut model = ModelRow::bare("stub-model");
        model.privacy_posture = Some("remote".into());
        app.assistant.picker.listings.insert(
            "stub".into(),
            Snapshot {
                endpoint: Some("http://localhost:9/v1".into()),
                models: vec![model],
                ..Default::default()
            },
        );
        old.confirm(app);
        assert!(!app.sent.iter().any(|(kind, _)| kind == "ai.chat"));
        rt.frame(0.);
        let press = |rt: &mut rune::Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1. / 60.);
            rt.frame(0.3);
            rt.frame(0.);
        };
        for choice in ["asst-cancel-send", "asst-send-reviewed"] {
            press(&mut rt, "asst-send-panel");
            assert!(
                rt.state
                    .assistant
                    .pending_send
                    .as_ref()
                    .is_some_and(|p| p.current(&rt.state))
            );
            let hint = t("assistant:composer.autoBookHint");
            assert_eq!(chat::disclosure_hint(&rt.state), hint);
            assert!(
                rt.find("asst-send-scope").is_some(),
                "missing notice before {choice}: {}",
                rt.accessibility_json()
            );
            assert!(
                rt.accessibility_json().to_string().contains(&hint),
                "{}",
                rt.accessibility_json()
            );
            press(&mut rt, choice);
            assert!(rt.state.assistant.pending_send.is_none());
            if choice == "asst-cancel-send" {
                assert_eq!(rt.state.assistant.draft.text, "Continue");
            }
        }
        let sent: Vec<_> = rt
            .state
            .sent
            .iter()
            .filter(|(k, _)| k == "ai.chat")
            .collect();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].1["sharing"], "book");
        assert_eq!(sent[0].1["expected_provider"]["model_remote"], true);
    }

    #[test]
    fn picker_footer_and_compact_override_change_the_same_chat_mode() {
        use crate::assistant::PermissionMode;
        let size = (420., 840.);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "permissions",
            size,
            chat::tests::ready_app,
            queue_view,
        ))
        .headless_runtime(size, rune::Env::new(true, 1.0));
        let settle = |rt: &mut rune::Runtime<App>| {
            rt.frame(1. / 60.);
            rt.frame(0.3);
            rt.frame(0.);
        };
        let press = |rt: &mut rune::Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            settle(rt);
        };
        rt.state.settings.prefs.permission_mode = "approval";
        rt.state.assistant.permission = PermissionMode::Approval;
        settle(&mut rt);
        let shortcut = "asst-pick-perm-panel";
        assert!(rt.find(shortcut).is_none());
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("stub-model"))
        );
        assert!(
            rt.accessibility_json()
                .to_string()
                .contains("stub · stub-model")
        );
        press(&mut rt, "asst-picker-panel");
        press(&mut rt, "asst-pick-perm-footer-panel");
        let (x, y) = rt.find("asst-pick-perm-full_access").unwrap();
        rt.pointer_move(x, y);
        settle(&mut rt);
        assert_eq!(
            rt.state.assistant.picker.perm_preview,
            Some(PermissionMode::FullAccess)
        );
        assert_eq!(rt.state.assistant.permission, PermissionMode::Approval);
        rt.pointer_move(2., 810.);
        settle(&mut rt);
        rt.key(rune::KeyEvent {
            key: rune::Key::Down,
            mods: rune::Mods::default(),
        });
        settle(&mut rt);
        rt.key(rune::KeyEvent {
            key: rune::Key::Right,
            mods: rune::Mods::default(),
        });
        settle(&mut rt);
        assert_eq!(
            rt.state.assistant.picker.perm_preview,
            Some(PermissionMode::Auto)
        );
        assert_eq!(rt.state.assistant.permission, PermissionMode::Approval);
        press(&mut rt, "asst-pick-perm-full_access");
        assert_eq!(rt.state.assistant.permission, PermissionMode::FullAccess);
        assert_eq!(rt.state.assistant.picker.open, Some("panel"));
        rt.pointer_move(2., 810.);
        rt.pointer_down(2., 810.);
        rt.pointer_up(2., 810.);
        settle(&mut rt);
        assert!(rt.state.assistant.picker.open.is_none());
        let full = t("assistant:composer.permission.full_access.label");
        assert!(rt.accessibility_json().to_string().contains(&full));
        let controls = rt.elements();
        let button = controls
            .iter()
            .find(|e| e.key.as_deref() == Some(shortcut))
            .unwrap();
        assert!(
            button.rect[2] <= rt.state.tk().r(2.),
            "compact permission button {:?}",
            button.rect
        );
        press(&mut rt, shortcut);
        assert_eq!(rt.state.assistant.picker.perm_open, Some("panel"));
        press(&mut rt, "asst-pick-perm-approval");
        assert_eq!(rt.state.assistant.permission, PermissionMode::Approval);
        assert!(rt.find(shortcut).is_none());
    }

    /// The queue tray as the composer draws it, headless, in both languages: a labelled list
    /// with one row per question in send order, the file line on the row that carries one, and
    /// every control named; the ⋯ menu (Move to front) on every row but the first. Its
    /// controls act on their own row. The folded bar's composer draws no tray.
    #[test]
    fn the_queue_tray_is_labelled_translated_and_acts_on_its_row() {
        use crate::i18n::{Lang, t_in, tc};
        for lang in [Lang::En, Lang::De] {
            let mut rt = rune::App::new(rune::AppSpec::new(
                "queue",
                (460.0, 700.0),
                queue_app,
                queue_view,
            ))
            .headless_runtime((460.0, 700.0), rune::Env::new(true, 1.0));
            rt.state.prefs.lang = lang;
            for _ in 0..3 {
                rt.frame(1.0 / 60.0);
            }
            let found = crate::checks::a11y_findings(&rt, &rt.elements());
            assert!(found.is_empty(), "{lang:?}: {found:?}");
            let missing: Vec<String> = crate::i18n::missing()
                .into_iter()
                .filter(|k| k.contains("assistant:queue.") || k.contains("assistant:composer."))
                .collect();
            assert!(missing.is_empty(), "{lang:?}: {missing:?}");
            let tree = rt.accessibility_json().to_string();
            for key in ["label", "sendNow", "edit", "remove"] {
                let word = t_in(&format!("assistant:queue.{key}"), lang);
                assert!(tree.contains(&word), "{lang:?}: {word}");
            }
            assert!(
                tree.contains(&tc("assistant:queue.files", 1, &[])),
                "{lang:?}: {tree}"
            );
            assert!(
                tree.contains("And which swaps?"),
                "{lang:?}: the row's text"
            );
            for part in ["send", "edit", "remove"] {
                for id in ["sq0", "sq1", "sq2", "sq3"] {
                    let key = format!("asst-queue-panel-{id}-{part}");
                    assert!(rt.find(&key).is_some(), "{lang:?}: {key}");
                }
            }
            assert!(
                rt.find("asst-queue-panel-sq0-more").is_none(),
                "already first"
            );
            assert!(rt.find("asst-queue-panel-sq1-more").is_some());

            // Move to front, from the third row's menu.
            let press = |rt: &mut rune::Runtime<App>, key: &str| {
                let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} shows"));
                rt.pointer_move(x, y);
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
                rt.frame(1.0 / 60.0);
            };
            press(&mut rt, "asst-queue-panel-sq2-more");
            assert_eq!(rt.state.assistant.queue_menu.as_deref(), Some("sq2"));
            press(&mut rt, "asst-queue-panel-sq2-front");
            let order = |rt: &rune::Runtime<App>| -> Vec<String> {
                let q = rt.state.assistant.queued.iter();
                q.map(|q| q.id.clone()).collect()
            };
            assert_eq!(order(&rt), ["sq2", "sq0", "sq1", "sq3"]);
            assert!(rt.state.assistant.queue_menu.is_none());
            // Remove drops its row; Edit brings its row's text and file back to the composer.
            press(&mut rt, "asst-queue-panel-sq0-remove");
            assert_eq!(order(&rt), ["sq2", "sq1", "sq3"]);
            press(&mut rt, "asst-queue-panel-sq1-edit");
            assert_eq!(order(&rt), ["sq2", "sq3"]);
            assert!(
                rt.state
                    .assistant
                    .draft
                    .text
                    .starts_with("Here is the Kraken ledger")
            );
            assert_eq!(rt.state.assistant.files.len(), 1);
            // Folded into the closed bar: the count labels say it, no tray.
            rt.update(|s: &mut App, _tx: &mut Tx| s.assistant.bar_unfolded = true);
            rt.frame(1.0 / 60.0);
            assert!(rt.find("asst-queue-panel").is_none(), "{lang:?}");
        }
        crate::i18n::set_lang(Lang::En);
    }

    #[test]
    fn base64_matches_rfc4648() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }
}
