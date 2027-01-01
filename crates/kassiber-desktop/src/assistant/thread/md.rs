//! Rune owns the Markdown document, incremental parsing, selection and layout.
//! Kassiber supplies the theme, code actions and the policy for untrusted links.

mod links;
use crate::app::App;
use crate::i18n::t;
use crate::icons as I;
use crate::theme::Tk;
pub(in crate::assistant) use links::LinkMenu;
pub(super) use links::{links_report, menu, report_link};
use rune::{El, TextStyle, Tx, col, row, text};
use rune_kit::{Markdown, MarkdownStyle};
use rune_markdown::{CodeBlockKind, Event, Options, Parser, Tag};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Look {
    Answer,
    Reasoning,
}

fn events(src: &str) -> impl Iterator<Item = (Event<'_>, std::ops::Range<usize>)> {
    // Match rune-kit's event stream, including its limit on sparse table expansion.
    let opts = Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::NO_TABLE_CELL_PADDING
        | Options::TABLES_INTERRUPT_PARAGRAPH;
    Parser::new_ext_with_max_block_depth(src, opts, 1024).into_offset_iter()
}

/// A work event inside a fenced block must not split the answer. Rune emits
/// an end event even at EOF. Check whether the final fence has a closing line.
pub(super) fn inside_fence(text: &str) -> bool {
    if !text.contains("```") && !text.contains("~~~") {
        return false;
    }
    let mut quotes = 0usize;
    events(text).any(|(event, range)| {
        match &event {
            Event::Start(Tag::BlockQuote(_)) => quotes += 1,
            Event::End(rune_markdown::TagEnd::BlockQuote(_)) => quotes -= 1,
            _ => {}
        }
        if range.end != text.len()
            || !matches!(
                event,
                Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_)))
            )
        {
            return false;
        }
        let block = &text[range];
        let marker = block.as_bytes()[0] as char;
        let width = block.chars().take_while(|&c| c == marker).count();
        let mut lines = block.lines();
        lines.next();
        !lines.next_back().is_some_and(|last| {
            let mut last = last.trim();
            for _ in 0..quotes {
                let Some(rest) = last.strip_prefix('>') else {
                    return false;
                };
                last = rest.trim_start();
            }
            last.len() >= width && last.chars().all(|c| c == marker)
        })
    })
}

pub fn reasoning_line(tk: &Tk) -> f32 {
    tk.r(1.125)
}

fn style(tk: &Tk, look: Look) -> MarkdownStyle {
    let (body, ink, headings) = match look {
        Look::Answer => (
            tk.tsm(400.).lh(tk.r(0.875) * 1.625),
            tk.fg.alpha(0.85),
            [1.125, 1., 0.875],
        ),
        Look::Reasoning => (
            tk.txs(400.).lh(reasoning_line(tk)),
            tk.muted_fg,
            [0.875, 0.875, 0.75],
        ),
    };
    let mut style = MarkdownStyle::neutral(tk.dark)
        .body_font(body)
        .text(ink)
        .muted(tk.muted_fg)
        .strong_color(ink)
        .strong_weight(600.)
        .heading_color(ink)
        .link(ink)
        .link_underline(ink)
        .link_hover(tk.fg)
        .paragraph_margin(tk.r(0.75), tk.r(0.75))
        .list(tk.r(1.5), tk.r(0.375))
        .task_checkbox(
            tk.r(1.),
            tk.r(0.25),
            0.,
            None,
            tk.fg,
            tk.background,
            tk.muted,
            tk.border,
        )
        .quote(tk.border, 2., tk.r(0.75), tk.muted_fg)
        .rule(tk.border)
        .inline_code_bg(tk.muted)
        .inline_code_pad(0.)
        .code_block_font(tk.txs(400.).mono().lh(tk.r(0.75) * 1.625))
        .code_block(tk.muted.alpha(0.7), tk.border)
        .code_block_padding(tk.r(0.75), tk.r(0.75))
        .code_block_radius(tk.r(0.5))
        .code_margin(tk.r(0.75), tk.r(0.75))
        .table(tk.border, tk.muted)
        .table_font(body)
        .table_tabular_figures(true)
        .table_cell_padding(tk.r(0.75), tk.r(0.5))
        .table_radius(tk.r(0.5))
        .table_margin(tk.r(0.75), tk.r(0.75))
        .table_full_width(true)
        .table_column_align(true)
        .table_shrink(rune_kit::TableShrink::WidestFirst)
        .table_scroll_bar(tk.muted_fg.alpha(0.4), tk.muted_fg);
    for (i, rem) in headings.into_iter().enumerate() {
        let level = i as u8 + 1;
        style = style
            .heading_font(level, TextStyle::new(tk.r(rem), 600.).lh(tk.r(rem) * 1.375))
            .heading_margin(level, tk.r(1.), tk.r(0.5));
    }
    style
}

pub fn view(app: &App, tk: &Tk, key: &str, content: &str, look: Look) -> El {
    render(app, tk, key, content, look, &[], app.assistant.streaming)
}

pub(super) fn answer(
    app: &App,
    tk: &Tk,
    key: &str,
    content: &str,
    reports: &[&str],
    streaming: bool,
) -> El {
    render(app, tk, key, content, Look::Answer, reports, streaming)
}

fn render(
    app: &App,
    tk: &Tk,
    key: &str,
    content: &str,
    look: Look,
    reports: &[&str],
    streaming: bool,
) -> El {
    let copied = app
        .assistant
        .thread
        .copied
        .as_ref()
        .filter(|(k, until)| *until > app.clock && k.starts_with(key))
        .map(|(k, _)| k.as_str());
    let lang = crate::i18n::lang();
    // Rune needs the actual column width to wrap prose cells before scrolling
    // a wide table. Reflow when the side panel or the window is resized.
    let doc_key = format!("asst-md-{key}");
    let width = crate::ui::table::viewport_w(&doc_key);
    let version = (
        content,
        look,
        tk.dark,
        tk.rem.to_bits(),
        lang,
        copied,
        reports,
        streaming,
        width.map(f32::to_bits),
    );
    rune::memo(doc_key.clone(), version, || {
        let md = Markdown::borrowed()
            .key(doc_key)
            .streaming(streaming)
            .streaming_motion(false)
            .selectable(true)
            .copy_html(false)
            .tasks_read_only()
            .html_as_text(true)
            .wrap_anywhere(true)
            .scroll_wide(true)
            .code_wrap(|_, lang| terminal(lang))
            .code_wrap_key("shell")
            .diff_frame({
                let tk = tk.clone();
                let key = key.to_owned();
                let copied = copied.map(str::to_owned);
                move |body, frame| {
                    let id = format!("{key}-diff-{}", frame.index);
                    code_block(
                        &tk,
                        &id,
                        Some("diff"),
                        frame.source,
                        body,
                        copied.as_ref() == Some(&id),
                    )
                }
            })
            .code_frame_key((key, copied, lang, tk.rem.to_bits(), tk.dark))
            .code_frame({
                let tk = tk.clone();
                let key = key.to_owned();
                let copied = copied.map(str::to_owned);
                move |body, frame| {
                    if frame.language.is_some_and(terminal) {
                        return body;
                    }
                    let id = format!("{key}-code-{}", frame.index);
                    code_block(
                        &tk,
                        &id,
                        frame.language,
                        frame.source,
                        body,
                        copied.as_ref() == Some(&id),
                    )
                }
            });
        let style = style(tk, look).text_width(width.unwrap_or_else(|| super::width(app)));
        links::configure(md, content, reports)
            .render_str(&style, content)
            .w_full()
            .min_w(0.)
    })
}

fn terminal(lang: &str) -> bool {
    matches!(
        lang.to_ascii_lowercase().as_str(),
        "sh" | "shell"
            | "bash"
            | "zsh"
            | "fish"
            | "console"
            | "terminal"
            | "powershell"
            | "pwsh"
            | "cmd"
    )
}

fn code_block(
    tk: &Tk,
    copy_key: &str,
    lang: Option<&str>,
    code: &str,
    body: El,
    is_copied: bool,
) -> El {
    let label = if is_copied {
        t("assistant:message.copied")
    } else {
        t("assistant:message.copy")
    };
    let source = code.to_owned();
    let ck = copy_key.to_owned();
    let header = row()
        .w_full()
        .gap(tk.r(0.5))
        .center_y()
        .pl(tk.r(0.75))
        .pr(tk.r(0.375))
        .py(tk.r(0.25))
        .fill(tk.muted.alpha(0.5))
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border.alpha(tk.border.a * 0.6))
        .child(
            text(
                lang.map(str::to_owned)
                    .unwrap_or_else(|| t("assistant:message.code"))
                    .to_uppercase(),
            )
            .font(tk.t2xs(400.0).mono().tracking(0.025 * tk.r(0.694)))
            .color(tk.muted_fg)
            .grow(1.0),
        )
        .child(
            crate::ui::button::button(
                tk,
                format!("{copy_key}-btn"),
                crate::ui::button::Variant::Ghost,
                crate::ui::button::Size::Xs,
                Some(if is_copied { &I::CHECK } else { &I::COPY }),
                &label,
                true,
            )
            .help(label.clone())
            .on_press(move |a: &mut App, tx: &mut Tx| {
                crate::osleaks::clipboard::copy(a, tx, source.clone());
                super::mark_copied(a, tx, &ck);
            }),
        );
    col()
        .key(copy_key.to_owned())
        .w_full()
        .radius(tk.r(0.5))
        .border(1.0, tk.border)
        .border_layout()
        .fill(tk.muted.alpha(0.7))
        .clip_rounded(tk.r(0.5))
        .child(header)
        .child(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_trailing_open_fence_joins_work_events() {
        assert!(inside_fence("```md\n> ```"));
        assert!(inside_fence("> ~~~\n> > ~~~"));
        assert!(!inside_fence("> > ~~~\n> > ~~~"));
        assert!(inside_fence("> ```rust\n> let x = "));
        assert!(inside_fence("- ~~~~\n  ~~~"));
        assert!(!inside_fence("> ```rust\n> example\n> ```"));
        assert!(!inside_fence("~~~\nexample\n~~~\n\nAfter."));
        assert!(!inside_fence("Use `~~~` here."));
    }

    /// An answer's blocks are one selection: Cmd+A takes all of it, and the copy keeps its
    /// paragraphs apart and its list markers.
    #[test]
    fn an_answer_selects_and_copies_as_a_whole() {
        fn answer(app: &App, _cx: &mut rune::Cx<App>) -> El {
            let tk = app.tk();
            rune::col().size(600.0, 400.0).child(view(
                app,
                &tk,
                "m",
                "First paragraph.\n\nSecond **one**.\n\n- alpha\n- beta\n- [ ] See [Reports](/reports)\n- [x] Done\n\n1. one\n2. two\n\nLast.",
                Look::Answer,
            ))
        }
        let mut rt = rune::App::new(rune::AppSpec::new(
            "answer",
            (600.0, 400.0),
            crate::app::tests::quiet_app,
            answer,
        ))
        .headless_runtime((600.0, 400.0), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        rt.key(rune::KeyEvent {
            key: rune::Key::Command('a'),
            mods: rune::Mods {
                cmd: true,
                ..rune::Mods::default()
            },
        });
        rt.frame(0.0);
        assert_eq!(
            rt.selected_text().as_deref(),
            Some(
                "First paragraph.\n\nSecond one.\n\n- alpha\n- beta\n- [ ] See Reports\n- [x] Done\n\n1. one\n2. two\n\nLast."
            )
        );
    }

    #[test]
    fn terminal_examples_remain_readable_without_a_copy_button() {
        fn answer(app: &App, _: &mut rune::Cx<App>) -> El {
            view(
                app,
                &app.tk(),
                "cmd",
                "```sh\nkassiber journals process\n```",
                Look::Answer,
            )
        }
        let size = (360.0, 180.0);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "answer",
            size,
            crate::app::tests::quiet_app,
            answer,
        ))
        .headless_runtime(size, rune::Env::new(true, 1.0));
        rt.frame(0.);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("kassiber journals process"))
        );
        assert!(rt.find("cmd-code-0-btn").is_none());
    }

    #[test]
    fn cached_answer_tracks_streamed_text_and_copy_expiry() {
        fn answer(app: &App, _: &mut rune::Cx<App>) -> El {
            let content = if app.clock == 0.0 { "first" } else { "updated" };
            view(
                app,
                &app.tk(),
                "m",
                &format!("{content}\n\n```\nsample\n```"),
                Look::Answer,
            )
        }
        let size = (600.0, 400.0);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "answer",
            size,
            crate::app::tests::quiet_app,
            answer,
        ))
        .headless_runtime(size, rune::Env::new(true, 1.0));
        let shows = |rt: &rune::Runtime<App>, label: &str| {
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some(label))
        };
        rt.update(|a, _| a.clock = 0.0);
        rt.frame(0.0);
        assert!(shows(&rt, "first"));
        rt.update(|a, _| a.clock = 1.0);
        rt.frame(0.0);
        assert!(shows(&rt, "updated"));
        assert!(!shows(&rt, "first"));
        rt.update(|a, _| a.assistant.thread.copied = Some(("m-code-0".into(), 2.0)));
        rt.frame(0.0);
        assert!(shows(&rt, &t("assistant:message.copied")));
        rt.update(|a, _| a.clock = 2.0);
        rt.frame(0.0);
        assert!(shows(&rt, &t("assistant:message.copy")));
    }
    const TABLES: &str = "| # | Date | Description | Amount |\n| ---: | --- | --- | ---: |\n| 1 | 2025-03-11 | Kraken withdrawal to cold storage, most likely the 0.2499 BTC that arrived two hours later after the exchange batched it with other withdrawals | 0.25 BTC |\n| 2 | 2025-04-02 | Peg-in to Liquid | 0.1 BTC |\n\n| Date | Wallet | Type | Amount (BTC) | Price (EUR) | Value (EUR) | Cost basis (EUR) | Gain (EUR) | Holding period | Notes |\n| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | --- | --- |\n| 2025-01-04 | Cold storage | Buy | 0.12000000 | 92,410.11 | 11,089.21 | 11,089.21 | 0.00 | Neu | DCA |\n| 2025-03-11 | Kraken | Withdrawal | 0.25000000 | 78,002.50 | 19,500.63 | 17,850.00 | 1,650.63 | Neu | matched to cold storage |\n\n| Txid | Vout | Amount |\n| --- | ---: | ---: |\n| `3f9a1c0b7e2d4a6f8b1c3e5d7f9a0b2c4d6e8f0a1b3c5d7e9f1a2b4c6d8e0f1a` | 0 | 0.01 BTC |";

    /// Lays out [`TABLES`] in a column `w` points wide: per table, its viewport's width, its own
    /// width, and per row the cells' rects with the rect of the text inside each.
    #[allow(clippy::type_complexity)]
    fn lay_out(w: f32) -> Vec<(f32, f32, Vec<Vec<([f32; 4], [f32; 4], String)>>)> {
        thread_local!(static W: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) });
        W.with(|c| c.set(w));
        fn answer(app: &App, _cx: &mut rune::Cx<App>) -> El {
            let tk = app.tk();
            col()
                .size(W.with(|c| c.get()), 1600.0)
                .child(view(app, &tk, "t", TABLES, Look::Answer))
        }
        let mut rt = rune::App::new(rune::AppSpec::new(
            "tables",
            (w, 1600.0),
            crate::app::tests::quiet_app,
            answer,
        ))
        .headless_runtime((w, 1600.0), rune::Env::new(true, 1.0));
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
        let els = rt.elements();
        let kids = |i: usize| -> Vec<usize> {
            (0..els.len())
                .filter(|&j| els[j].parent == Some(i))
                .collect()
        };
        (0..els.len())
            .filter(|&i| els[i].role == "table")
            .map(|t| {
                // Rune places the row group inside a horizontal viewport.
                let viewport = els[t].rect[2];
                let row_ids: Vec<_> = (t + 1..els.len())
                    .take_while(|&i| els[i].role != "table")
                    .filter(|&i| els[i].role == "row")
                    .collect();
                let table_w = els[row_ids[0]].rect[2];
                let rows = row_ids
                    .into_iter()
                    .map(|r| {
                        kids(r)
                            .into_iter()
                            .map(|c| {
                                let text = kids(c)[0];
                                (
                                    els[c].rect,
                                    els[text].rect,
                                    els[text].text.clone().unwrap_or_default(),
                                )
                            })
                            .collect()
                    })
                    .collect();
                (viewport, table_w, rows)
            })
            .collect()
    }

    /// Cell text wraps inside its column instead of drawing over the next one, columns follow
    /// their content, and only a table wider than the message scrolls.
    #[test]
    fn table_cells_wrap_inside_columns_sized_to_their_content() {
        for w in [1100.0, 720.0, 340.0] {
            let tables = lay_out(w);
            assert_eq!(tables.len(), 3, "{w}");
            for (n, (_, _, rows)) in tables.iter().enumerate() {
                for cells in rows {
                    for (k, (cell, text, s)) in cells.iter().enumerate() {
                        assert!(
                            text[0] >= cell[0] - 0.5
                                && text[0] + text[2] <= cell[0] + cell[2] + 0.5,
                            "{w}: table {n}: {s:?} draws outside its cell: {text:?} in {cell:?}"
                        );
                        if let Some((next, _, _)) = cells.get(k + 1) {
                            assert!(cell[0] + cell[2] <= next[0] + 0.5, "{w}: cells overlap");
                        }
                    }
                }
            }
            // The long-description table: `#` stays tight and the description wraps.
            let (viewport, table_w, rows) = &tables[0];
            let [num, _, desc, _] = [0, 1, 2, 3].map(|k| rows[1][k].0[2]);
            assert!(num * 3.0 < desc, "{w}: # {num} vs description {desc}");
            let one_line = rows[2][0].1[3];
            assert!(
                rows[1][2].1[3] > one_line * 1.5,
                "{w}: the description wraps"
            );
            assert!(
                (viewport - table_w).abs() <= 2.,
                "{w}: {table_w} in {viewport}"
            );
            // The ten-column table fits a wide message and scrolls in a narrower one.
            let (viewport, table_w, rows) = &tables[1];
            assert_eq!(
                table_w > viewport,
                w < 1000.0,
                "{w}: {table_w} in {viewport}"
            );
            // Rune can wrap dates and multi-word notes in a scrolling table.
            // Each amount must stay together, even in the narrow panel.
            for cells in &rows[1..] {
                for (_, text, s) in &cells[3..8] {
                    assert!(text[3] < one_line * 1.5, "{w}: {s:?} wraps");
                }
            }
            // Rune keeps an inline-code txid together. The table scrolls within
            // the message, with all 64 characters available for selection.
            let (viewport, table_w, rows) = &tables[2];
            assert!(*viewport <= w, "{w}: viewport {viewport}");
            assert_eq!(table_w > viewport, w < 500., "{w}: {table_w} in {viewport}");
            let txid = TABLES.split('`').nth(1).unwrap();
            assert!(rows[1][0].2.contains(txid));
        }
    }

    #[test]
    fn growing_answer_keeps_links_and_selection() {
        let size = (720.0, 1200.0);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "stream-md",
            size,
            crate::app::tests::quiet_app,
            |app: &App, _| {
                col().w_full().child(view(
                    app,
                    &app.tk(),
                    "stream",
                    &app.assistant.draft.text,
                    Look::Answer,
                ))
            },
        ))
        .headless_runtime(size, rune::Env::new(true, 1.0));
        rt.update(|a, _| {
            a.onboarding.identity = Some(crate::onboarding::model::Identity {
                name: "Test".into(),
                ..Default::default()
            });
        });
        rt.update(|a, _| a.assistant.streaming = true);
        for chunk in [
            "## Portfolio\n\n| Date | Wallet | Amount |\n| --- | --- | ---: |\n| 2025-01-01 | Cold | 0.5 BTC |\n",
            "| 2025-02-01 | Hot wallet with a long description that must wrap when the panel shrinks | 0.2 BTC |\n",
            "\n[Reports](/reports)\n\n",
            "```rust\nlet a = 1;\n```\n\n```rust\nlet b = 2;\n```\n",
        ] {
            rt.update(|a, _| a.assistant.draft.text.push_str(chunk));
            rt.frame(0.);
            rt.frame(0.);
        }
        rt.update(|a, _| a.assistant.streaming = false);
        rt.frame(0.);
        let width = |rt: &rune::Runtime<App>| {
            rt.elements()
                .iter()
                .find(|e| e.role == "table")
                .unwrap()
                .rect[2]
        };
        assert!(width(&rt) > 420.);
        rt.set_viewport((420., 1200.), 1.);
        rt.frame(0.);
        rt.frame(0.);
        assert!(width(&rt) <= 420.);

        let [x, y, _, h] = rt
            .elements()
            .iter()
            .find(|e| e.text.as_deref() == Some("Reports"))
            .unwrap()
            .rect;
        rt.pointer_move(x + 5., y + h / 2.);
        rt.pointer_down(x + 5., y + h / 2.);
        rt.pointer_up(x + 5., y + h / 2.);
        rt.frame(0.);
        assert_eq!(rt.state.route.path(), "/reports");

        rt.update(|a, _| {
            a.assistant.thread.copied = Some(("stream-code-1".into(), a.clock + 5.));
        });
        rt.frame(0.);
        for label in ["assistant:message.copy", "assistant:message.copied"] {
            let text = t(label);
            assert_eq!(
                rt.elements()
                    .iter()
                    .filter(|e| e.text.as_deref() == Some(&text))
                    .count(),
                1
            );
        }
        rt.update(|a, _| a.prefs.scale = 1.25);
        rt.frame(0.);
        rt.key(rune::KeyEvent {
            key: rune::Key::Command('a'),
            mods: rune::Mods {
                cmd: true,
                ..Default::default()
            },
        });
        rt.frame(0.);
        let selected = rt.selected_text().unwrap();
        for part in ["Portfolio", "Reports", "let a = 1;", "let b = 2;"] {
            assert!(selected.contains(part));
        }

        // A retry can replace a settled response at the same message key.
        rt.update(|a, _| a.assistant.draft.text = "| A |\n\nb".into());
        rt.frame(0.);
        assert!(!rt.elements().iter().any(|e| e.role == "table"));
        rt.update(|a, _| a.assistant.draft.text = "| A |\n| --- |\n| 1 |\n".into());
        rt.frame(0.);
        assert_eq!(
            rt.elements().iter().filter(|e| e.role == "table").count(),
            1
        );
    }
}
