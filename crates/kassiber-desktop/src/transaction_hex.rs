//! Interactive local Bitcoin wire view for both observed and finalized transactions.
//! The caller owns the bytes and checks the active book and panel on every action.
use crate::{
    app::{App, ToastTone},
    i18n::t,
    icons as I,
    theme::Tk,
    ui::button::{Size, Variant, button},
    wallets::detail::sats,
};
use rune::{El, Tx, col, row, text};
use serde_json::Value;
use zeroize::Zeroizing;
mod fields;

type Current = fn(&mut App, u64) -> Option<&mut Preview>;

// Bound shaping and scrolling even for a transaction with thousands of outputs.
// Copy and save always use the complete transaction, independent of this page.
const PAGE: usize = 2048;

pub(crate) struct Preview {
    pub(crate) hex: Zeroizing<String>,
    pub(crate) page: usize,
    fields: Vec<fields::Field>,
    pub(crate) selected: Option<usize>,
}

pub(crate) fn decode(review: &Value) -> Option<(&str, bitcoin::Transaction)> {
    use bitcoin::hex::FromHex;
    let hex = review["transaction_hex"].as_str()?;
    if hex.len() > 2 * bitcoin::Weight::MAX_BLOCK.to_wu() as usize {
        return None;
    }
    let bytes = Zeroizing::new(Vec::from_hex(hex).ok()?);
    let tx: bitcoin::Transaction = bitcoin::consensus::deserialize(&bytes).ok()?;
    if tx.input.is_empty()
        || tx.weight() > bitcoin::Weight::MAX_BLOCK
        || tx.output.is_empty()
        || review["txid"] != tx.compute_txid().to_string()
    {
        return None;
    }
    Some((hex, tx))
}

impl Preview {
    pub(crate) fn new(hex: &str, tx: &bitcoin::Transaction, network: &Value) -> Option<Self> {
        let network = bitcoin::Network::from_core_arg(network.as_str()?).ok()?;
        let fields = fields::annotate(tx, Some(network), hex.len() / 2)?;
        Some(Self {
            hex: Zeroizing::new(hex.to_owned()),
            page: 0,
            fields,
            selected: None,
        })
    }

    fn body(&self, tk: &Tk, serial: u64, current: Current) -> El {
        let page = self.page;
        let start = page * PAGE;
        let end = (start + PAGE).min(self.hex.len());
        let first = self
            .fields
            .partition_point(|field| field.bytes.end * 2 <= start);
        let selected = self.selected.and_then(|i| self.fields.get(i));
        let mut spans = Vec::new();
        let mut helps = Vec::new();
        let mut bytes = text(self.hex[start..end].to_owned())
            .font(tk.txs(400.).mono())
            .color(tk.fg)
            .wrap_anywhere()
            .w_full()
            .key("wd-hex-bytes")
            .a11y_exclude(0..end - start)
            .no_wrap_ranges((0..end - start).step_by(2).map(|pos| pos..pos + 2));
        for (i, field) in self.fields.iter().enumerate().skip(first) {
            if field.bytes.start * 2 >= end {
                break;
            }
            // Clip only the glyphs. A split field retains its complete value
            // and its absolute byte range on both pages.
            let range =
                (field.bytes.start * 2).max(start) - start..(field.bytes.end * 2).min(end) - start;
            let color = field.color(tk);
            let mut span = rune::Span::new(range.start, range.end).color(color);
            if self.selected == Some(i) {
                span = span.color(tk.primary_fg).bg(tk.primary, 0.);
            } else if selected.is_some_and(|s| s.related(field)) {
                span = span.bg(color.alpha(0.13), 0.);
            }
            spans.push(span);
            let label = field.description();
            helps.push(rune::TextHelp::new(range.clone(), &label).delay(0.15));
            bytes = bytes.link(
                rune::Link::new(range, format!("wd-hex-field-{i}"))
                    .role("button")
                    .label(label)
                    .hover(rune::LinkPaint::new().color(tk.primary_fg).bg(tk.primary)),
            );
        }
        bytes
            .spans(spans)
            .text_helps(helps)
            .on_link(move |a: &mut App, id, _| {
                if let Some(i) = id
                    .strip_prefix("wd-hex-field-")
                    .and_then(|i| i.parse::<usize>().ok())
                    && let Some(p) = current(a, serial)
                    && p.page == page
                    && i < p.fields.len()
                {
                    p.selected = (p.selected != Some(i)).then_some(i);
                }
            })
    }
}

pub(crate) fn view(
    tk: &Tk,
    preview: &Preview,
    serial: u64,
    current: Current,
    save: fn(&mut App, &mut Tx),
    warning: Option<El>,
) -> El {
    let mut actions = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.45))
        .flex_wrap()
        .child(
            button(
                tk,
                "wd-copy-hex",
                Variant::Outline,
                Size::Sm,
                Some(&I::COPY),
                &t("connections:draft.copyRaw"),
                true,
            )
            .on_press(move |a: &mut App, tx: &mut Tx| {
                if let Some(value) = current(a, serial) {
                    let hex = value.hex.to_string();
                    crate::osleaks::clipboard::copy(a, tx, hex);
                    a.toast(
                        ToastTone::Success,
                        &t("connections:draft.rawCopied"),
                        None,
                        None,
                    );
                }
            }),
        )
        .child(
            button(
                tk,
                "wd-save-hex",
                Variant::Ghost,
                Size::Sm,
                Some(&I::FILE_DOWN),
                &t("connections:draft.saveRaw"),
                true,
            )
            .on_press(move |a: &mut App, tx: &mut Tx| {
                if current(a, serial).is_some() {
                    save(a, tx);
                }
            }),
        );
    let page = preview.page;
    let count = preview.hex.len().div_ceil(PAGE);
    if count > 1 {
        let arrow = |next: bool| {
            let target = if next {
                page + 1
            } else {
                page.saturating_sub(1)
            };
            crate::ui::icon_button(
                tk,
                if next { "wd-hex-next" } else { "wd-hex-prev" },
                if next {
                    &I::CHEVRON_RIGHT
                } else {
                    &I::CHEVRON_LEFT
                },
                &t(if next {
                    "common:actions.next"
                } else {
                    "common:actions.back"
                }),
            )
            .disabled(target == page || target >= count)
            .on_press(move |a: &mut App| {
                if let Some(p) = current(a, serial)
                    && p.page == page
                    && target < p.hex.len().div_ceil(PAGE)
                {
                    p.page = target;
                    p.selected = None;
                }
            })
        };
        actions = actions.child(
            row()
                .center_y()
                .child(arrow(false))
                .child(
                    text(format!("{} / {count}", page + 1))
                        .font(tk.txs(500.))
                        .color(tk.muted_fg),
                )
                .child(arrow(true)),
        );
    }
    let detail = preview
        .selected
        .and_then(|i| preview.fields.get(i))
        .map_or_else(|| t("connections:txHex.hint"), fields::Field::description);
    col()
        .w_full()
        .gap(tk.r(0.5))
        .child(
            col()
                .key(format!("wd-hex-view-{page}"))
                .w_full()
                .max_h(tk.r(9.))
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(preview.body(tk, serial, current)),
        )
        .child(
            text(detail)
                .key("wd-hex-detail")
                .font(tk.txs(500.))
                .color(tk.muted_fg)
                .w_full()
                .wrap_anywhere(),
        )
        .children(warning)
        .child(actions)
}
