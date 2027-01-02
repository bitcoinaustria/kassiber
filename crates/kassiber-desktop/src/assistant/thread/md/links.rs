//! Translate only confirmed report names into local actions. Never let a model
//! choose a file path or fetch an image while rendering a message.
use super::super::report;
use super::{App, El, Event, Tag, Tk, Tx, events};
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::toastopen::Act;
use rune::{PointerPress, col, el};
use rune_kit::{InputEdit, InputTransform, Markdown, MissingImage, TextLink};
use rune_markdown::TagEnd;
use std::rc::Rc;

fn route(url: &str) -> bool {
    matches!(
        url.split(['?', '#']).next(),
        Some("/overview" | "/reports" | "/transactions" | "/review")
    )
}

fn web(url: &str) -> bool {
    !url.contains('\\') && crate::txdetail::actions::external_url(url).is_ok()
}

#[derive(Clone)]
enum Target {
    Report(String),
    Route(String),
    Web(String),
}

impl Target {
    fn open(&self, app: &mut App) {
        match self {
            Self::Report(name) => report::open(app, name),
            Self::Route(url) => app.navigate(url),
            Self::Web(url) => {
                crate::txdetail::open_external(url);
            }
        }
    }

    fn help(&self) -> String {
        match self {
            Self::Report(name) => tr(
                "chrome:notifications.action.openFileLabel",
                &[("name", name)],
            ),
            Self::Web(url) | Self::Route(url) => url.clone(),
        }
    }

    fn secondary(self, app: &mut App, pos: PointerPress, tx: &mut Tx) {
        crate::ui::popup::note_open(tx.by_keys());
        app.assistant.thread.link_menu = Some(LinkMenu {
            target: self,
            pos: [pos.x, pos.y],
        });
    }
}

fn filenames<'a>(
    text: &'a str,
    name: &'a str,
) -> impl Iterator<Item = std::ops::Range<usize>> + 'a {
    let part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '/' | '\\');
    text.match_indices(name).filter_map(move |(start, _)| {
        let end = start + name.len();
        let after = &text[end..];
        (!text[..start].chars().next_back().is_some_and(part)
            && !after.chars().next().is_some_and(part)
            && !after
                .strip_prefix('.')
                .and_then(|s| s.chars().next())
                .is_some_and(part))
        .then_some(start..end)
    })
}

/// Suppress a separate receipt only for a visible filename in ordinary
/// prose. A destination, image, path or literal block has no file action.
pub(in crate::assistant::thread) fn links_report(src: &str, name: &str) -> bool {
    if !src.contains(name) {
        return false;
    }
    let mut skip = 0usize;
    events(src).any(|(event, _)| match event {
        Event::Start(Tag::CodeBlock(_) | Tag::Image { .. } | Tag::Link { .. }) => {
            skip += 1;
            false
        }
        Event::End(TagEnd::CodeBlock | TagEnd::Image | TagEnd::Link) => {
            skip -= 1;
            false
        }
        Event::Text(text) if skip == 0 => filenames(&text, name).next().is_some(),
        Event::Code(code) if skip == 0 => code == name,
        _ => false,
    })
}

#[test]
fn literal_or_hidden_filenames_keep_their_receipt() {
    let name = "kassiber-report-2026.pdf";
    for src in [
        String::new(),
        format!("```\n{name}\n```"),
        format!("[Download](kassiber://{name})"),
        format!("/tmp/{name}"),
        format!("{name}.backup"),
    ] {
        assert!(!links_report(&src, name), "{src}");
    }
    assert!(links_report(&format!("Saved {name}."), name));
    assert!(links_report(&format!("Saved `{name}`."), name));
}

// Rune delivers the same string for authored and app-added links. Give each
// receipt an opaque, view-local destination so authored links cannot imitate it.
#[derive(Clone, Default)]
struct Links(Rc<Vec<(String, String)>>);

impl Links {
    fn new(reports: &[&str]) -> Self {
        Self(Rc::new(
            reports
                .iter()
                .filter_map(|name| {
                    let id = getrandom::u64().ok()?;
                    Some((name.to_string(), format!("report-{id:016x}")))
                })
                .collect(),
        ))
    }

    fn target(&self, url: &str) -> Option<Target> {
        if route(url) {
            return Some(Target::Route(url.to_owned()));
        }
        if web(url) {
            return Some(Target::Web(url.to_owned()));
        }
        self.0
            .iter()
            .find(|(_, id)| url == id)
            .map(|(name, _)| Target::Report(name.clone()))
    }
}

// Escape text from parsed labels before putting it back into Markdown.
fn literal(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Only inspect slices that can contain an image or a link masking a report.
/// Rune supplies the source ranges, including reference links and nested labels.
fn edits(src: &str, links: &Links) -> Vec<InputEdit> {
    if !src.contains("![") && (links.0.is_empty() || !src.contains(['[', '`'])) {
        return vec![];
    }
    let mut edits = Vec::new();
    let mut iter = events(src);
    while let Some((event, range)) = iter.next() {
        let image = match event {
            Event::Start(Tag::Image { dest_url, .. }) => Some(dest_url),
            Event::Start(Tag::Link { .. }) => None,
            // Use the same visible, underlined link for backticked filenames.
            Event::Code(code) if links.0.iter().any(|(name, _)| code == *name) => {
                edits.push(InputEdit::new(range, literal(&code)));
                continue;
            }
            _ => continue,
        };
        let mut label = String::new();
        let mut depth = 1;
        for (event, _) in iter.by_ref() {
            match event {
                Event::Start(Tag::Image { .. } | Tag::Link { .. }) => depth += 1,
                Event::End(TagEnd::Image | TagEnd::Link) => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                Event::Text(s) | Event::Code(s) => label.push_str(&s),
                Event::SoftBreak | Event::HardBreak => label.push(' '),
                _ => {}
            }
        }
        if links
            .0
            .iter()
            .any(|(name, _)| filenames(&label, name).next().is_some())
        {
            // Remove the authored target before text_links binds the visible name.
            edits.push(InputEdit::new(range, literal(&label)));
        } else if let Some(url) = image
            && web(&url)
            && !url.contains(['<', '>', '|'])
        {
            if label.trim().is_empty() {
                label = t("assistant:message.imageReference");
            }
            let name = tr("assistant:message.openImage", &[("name", &label)]);
            let dest = url.replace('&', "&amp;");
            edits.push(InputEdit::new(
                range,
                format!("[{}](<{dest}>)", literal(&name)),
            ));
        }
    }
    edits
}

pub(super) fn configure(mut md: Markdown, content: &str, reports: &[&str]) -> Markdown {
    let reports = if content.contains("kassiber-") || content.contains('[') {
        reports
    } else {
        &[]
    };
    let links = Links::new(reports);
    if !reports.is_empty() {
        let plain = links.clone();
        md = md.text_links(&links.0, move |text| {
            let mut out = vec![];
            for (name, id) in plain.0.iter() {
                out.extend(filenames(text, name).map(|range| TextLink::new(range, id)));
            }
            out
        });
    }
    if !reports.is_empty() || content.contains("![") {
        let transform = links.clone();
        md = md.input_transform(
            InputTransform::new(move |src| edits(src, &transform))
                .key((reports, crate::i18n::lang())),
        );
    }
    let allowed = links.clone();
    let help = links.clone();
    let click = links.clone();
    md.missing_image(MissingImage::AltText)
        .link_menu(false)
        .link_targets(move |u| allowed.target(u).is_some())
        .link_help(move |u| help.target(u).map(|target| target.help()))
        .link_help_key((&links.0, crate::i18n::lang()))
        .on_link_key(&links.0)
        .on_link(move |app: &mut App, u| {
            if let Some(target) = click.target(u) {
                target.open(app);
            }
        })
        .on_link_secondary_key(&links.0)
        .on_link_secondary(move |app: &mut App, u, pos, tx| {
            if let Some(target) = links.target(u) {
                target.secondary(app, pos, tx);
            }
        })
}

pub(in crate::assistant::thread) fn report_link(tk: &Tk, name: &str) -> El {
    let target = Target::Report(name.to_owned());
    let open = target.clone();
    let shown = if name.starts_with("kassiber-workspace-") {
        format!(
            "{} · {}",
            t("assistant:workspace.openAnalysis"),
            name.rsplit('.').next().unwrap_or("").to_ascii_uppercase()
        )
    } else {
        name.to_owned()
    };
    let len = shown.len();
    rune::text(shown)
        .font(tk.tsm(400.))
        .color(tk.fg)
        .wrap_anywhere()
        .w_full()
        .selectable(true)
        .link(
            rune::Link::new(0..len, "report")
                .help(target.help())
                .label(target.help()),
        )
        .on_link(move |app: &mut App, _, _: &mut Tx| open.open(app))
        .on_link_secondary(move |app: &mut App, _, pos, tx| target.clone().secondary(app, pos, tx))
}

pub(in crate::assistant) struct LinkMenu {
    target: Target,
    pos: [f32; 2],
}

pub(in crate::assistant::thread) fn menu(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    let Some(LinkMenu {
        target,
        pos: [x, y],
    }) = &app.assistant.thread.link_menu
    else {
        return;
    };
    let close = |a: &mut App| a.assistant.thread.link_menu = None;
    let anchor = "asst-link-anchor";
    layer.push(el().key(anchor).absolute(*x, *y).size(1., 1.));
    let mut popup = crate::ui::popup::Popup::menu(anchor, close)
        .list_key("asst-link-menu")
        .max_h(tk.r(5.));
    let open = target.clone();
    let internal = matches!(target,Target::Report(name) if name.starts_with("kassiber-workspace-"));
    let label = t(if !internal && matches!(target, Target::Report(_)) {
        "assistant:pdf.external"
    } else {
        "common:actions.open"
    });
    popup.item(
        crate::shell::menu_row(tk, "asst-link-open", Some(&I::EXTERNAL_LINK), &label, None)
            .on_press(move |a: &mut App| {
                close(a);
                match &open {
                    Target::Report(name) if !internal => report::action(a, name, Act::Open),
                    _ => open.open(a),
                }
            }),
        "asst-link-open",
        label,
        true,
        false,
    );
    match target {
        Target::Report(_) if internal => {}
        Target::Report(name) => {
            let name = name.clone();
            let label = crate::toastopen::reveal_label(crate::persist::file::Os::current());
            popup.item(
                crate::shell::menu_row(tk, "asst-link-reveal", Some(&I::FOLDER_OPEN), &label, None)
                    .on_press(move |a: &mut App| {
                        close(a);
                        report::action(a, &name, Act::Reveal);
                    }),
                "asst-link-reveal",
                label,
                true,
                false,
            );
        }
        Target::Route(url) | Target::Web(url) => {
            let url = url.clone();
            let label = t("assistant:message.copyLink");
            popup.item(
                crate::shell::menu_row(tk, "asst-link-copy", Some(&I::COPY), &label, None)
                    .on_press(move |a: &mut App, tx: &mut Tx| {
                        close(a);
                        crate::osleaks::clipboard::copy(a, tx, url.clone());
                    }),
                "asst-link-copy",
                label,
                true,
                false,
            );
        }
    }
    popup.mount(
        tk,
        layer,
        col()
            .w(tk.r(13.))
            .padding(tk.r(0.25))
            .label(t("common:actions.open")),
        |l| crate::shell::glass(tk, l),
        rune_kit::Placement::BottomStart,
        2.,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    const FILE: &str = "kassiber-holdings-2026.pdf";

    #[test]
    fn only_visible_report_names_can_resolve_to_a_local_action() {
        let links = Links::new(&[FILE]);
        for url in [
            "file:///tmp/x",
            "kassiber-report:kassiber-holdings-2026.pdf",
            "https://a:b@example.org",
            "//example.org",
            "/settings",
        ] {
            assert!(links.target(url).is_none());
        }
        let src = format!("Keep [**{FILE}**](https://example.org) or [`{FILE}`](/reports).");
        let changes = edits(&src, &links);
        assert_eq!(changes.len(), 2);
        assert!(changes.iter().all(|edit| edit.replacement == literal(FILE)));
        assert_eq!(
            filenames(&format!("/tmp/{FILE}, {FILE}.exe, {FILE}."), FILE).count(),
            1
        );
    }

    #[test]
    fn images_become_click_only_links_and_code_examples_stay_literal() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let src = "`![code](https://example.org)` ![chart](https://example.org/a.png?x=1&y=2) ![local](file:///tmp/x)";
        let changes = edits(src, &Links::default());
        assert_eq!(changes.len(), 1);
        let rendered = rune_kit::markdown::parse(&changes[0].replacement);
        let [rune_kit::markdown::Block::Para(p)] = rendered.as_slice() else {
            panic!("{rendered:?}")
        };
        assert_eq!(p.text, "Open image: chart");
        assert_eq!(p.links[0].2, "https://example.org/a.png?x=1&y=2");
    }

    #[test]
    fn checklist_links_keep_their_own_menu_during_streaming() {
        let size = (580., 360.);
        let spec = rune::AppSpec::new(
            "Markdown",
            size,
            crate::app::tests::quiet_app,
            |a: &App, _| {
                let mut layer = vec![];
                menu(a, &a.tk(), &mut layer);
                let md = super::super::answer(
                    a,
                    &a.tk(),
                    "checklist",
                    &a.assistant.draft.text,
                    &[FILE],
                    true,
                );
                rune_kit::root(col().w_full().child(md), layer)
            },
        );
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        for chunk in [
            "- [",
            " ] Review [Transactions](/transactions).\n",
            "- [x] [Reports](/reports)\n\n",
            "[kassiber-holdings-2026.pdf](https://example.org)\n\n",
            "![chart](https://example.org/1.png)",
        ] {
            rt.update(|a, _| a.assistant.draft.text.push_str(chunk));
            rt.frame(0.);
        }
        rt.frame(0.);
        assert!(!rt.elements().iter().any(|e| e.role == "image"));
        for (text, report) in [
            ("Reports", false),
            (FILE, true),
            ("Open image: chart", false),
        ] {
            let [x, y, _, h] = rt
                .elements()
                .iter()
                .find(|e| e.text.as_deref() == Some(text))
                .unwrap_or_else(|| panic!("missing {text}"))
                .rect;
            rt.secondary_down(x + 5., y + h / 2.);
            rt.secondary_up(x + 5., y + h / 2.);
            rt.frame(0.01);
            rt.frame(0.25);
            assert!(rt.find("asst-link-open").is_some(), "{text}");
            assert_eq!(rt.find("asst-link-reveal").is_some(), report, "{text}");
            assert_eq!(rt.find("asst-link-copy").is_some(), !report, "{text}");
            rt.update(|a, _| a.assistant.thread.link_menu = None);
            rt.frame(0.25);
        }
    }
}
