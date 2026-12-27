//! Shared, read-only window onto a verified import. Only transaction views have a focus.
use crate::{
    app::App,
    i18n::t,
    icons as I,
    theme::Tk,
    ui::{
        self,
        button::{Size, Variant, button, icon_button},
        table as tb,
    },
};
use rune::{El, col, row, text};
use serde_json::Value;
pub(crate) fn table(
    tk: &Tk,
    p: &Value,
    transaction: bool,
    show: impl Fn(&mut App, usize) + Copy + 'static,
) -> Option<El> {
    let headers = p["header"].as_array()?;
    let rows = p["rows"].as_array()?;
    let start = p["start"].as_u64()? as usize;
    let end = p["end"].as_u64()? as usize;
    let total = p["total"].as_u64()? as usize;
    let matched = p["matched"].as_u64()? as usize;
    let num = if total >= 1000 { tk.r(5.) } else { tk.r(3.25) };
    let mut head = tb::head(tk).child(tb::th(tk, Some(num), true, tb::th_text_compact(tk, "#")));
    let mut widths = Vec::new();
    for (j, h) in headers.iter().enumerate() {
        let label = h.as_str().unwrap_or_default();
        let width = (rows
            .iter()
            .map(|r| r["cells"][j].as_str().unwrap_or_default())
            .chain([label])
            .map(|s| tb::text_width(s, tk.txs(500.)))
            .fold(0., f32::max)
            + tk.r(2.))
        .clamp(tk.r(5.), tk.r(17.));
        widths.push(width);
        head = head.child(tb::th(
            tk,
            Some(width),
            false,
            tb::th_text_compact(tk, label),
        ));
    }
    let width = num + widths.iter().sum::<f32>();
    let mut grid = col().w(width).child(head);
    for (k, line) in rows.iter().enumerate() {
        let hit = line["hit"] == true;
        let mut r = tb::tr(tk, k + 1 == rows.len());
        let (bg, fg, _) = tb::tone(tk, tb::Tone::Info);
        if hit {
            r = r.fill(bg).key(format!("txd-evidence-hit-{k}"));
        }
        let index = if hit {
            format!("▶ {}", line["number"])
        } else {
            line["number"].to_string()
        };
        r = r.child(tb::td(
            tk,
            Some(num),
            true,
            tb::PY_COMPACT,
            tb::cell_text(index, tk.txs(600.), if hit { fg } else { tk.muted_fg }),
        ));
        for (j, w) in widths.iter().enumerate() {
            let val = line["cells"][j].as_str().unwrap_or_default();
            r = r.child(tb::td(
                tk,
                Some(*w),
                false,
                tb::PY_COMPACT,
                tb::cell_text(
                    val,
                    tk.txs(if hit { 600. } else { 400. }).features("'tnum' 1"),
                    tk.fg,
                )
                .help_when_truncated(val.to_owned()),
            ));
        }
        grid = grid.child(r);
    }
    let nav = |next: bool| {
        icon_button(
            tk,
            match (transaction, next) {
                (true, true) => "txd-src-next",
                (true, false) => "txd-src-back",
                (false, true) => "wd-src-next",
                (false, false) => "wd-src-back",
            },
            Variant::Ghost,
            tk.r(1.75),
            if next {
                &I::CHEVRON_RIGHT
            } else {
                &I::CHEVRON_LEFT
            },
            tk.r(1.),
            t(if next {
                "common:actions.next"
            } else {
                "common:actions.back"
            }),
        )
        .disabled(if next { end == total } else { start == 1 })
        .on_press(move |a: &mut App| {
            show(
                a,
                if next {
                    end + 1
                } else {
                    start.saturating_sub(9).max(1)
                },
            )
        })
    };
    let mut footer = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.5))
        .child(ui::ic(&I::SHIELD_CHECK, tk.r(1.), tk.muted_fg))
        .child(
            text(t("transactions:original.verified"))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .grow(1.)
                .min_w(0.)
                .truncate(),
        );
    if matched > 0
        && !rows.iter().any(|r| r["hit"] == true)
        && let Some(focus) = p["focus"].as_u64()
    {
        footer = footer.child(
            button(
                tk,
                "txd-src-focus",
                Variant::Ghost,
                Size::Xs,
                None,
                &t("transactions:original.focus"),
                true,
            )
            .on_press(move |a: &mut App| show(a, (focus as usize).saturating_sub(3).max(1))),
        );
    }
    if total > rows.len() {
        footer = footer
            .child(nav(false))
            .child(
                text(format!("{start}–{end} / {total}"))
                    .font(tk.txs(500.))
                    .color(tk.muted_fg),
            )
            .child(nav(true));
    }
    let mut section = col().w_full().min_w(0.).gap(tk.r(0.5));
    if transaction && matched == 0 {
        section = section.child(
            text(t("transactions:original.unmatched"))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap(),
        );
    }
    Some(
        section
            .child(tb::hscroll(
                if transaction {
                    "txd-original-table"
                } else {
                    "wd-original-table"
                },
                t("transactions:original.title"),
                width,
                grid,
            ))
            .child(footer),
    )
}
