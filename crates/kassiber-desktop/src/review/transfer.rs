//! One view of a matcher candidate in Review and Transfers. Selection and
//! confirmation stay with the host so the two workflows keep their gates.
use super::{
    batch,
    model::{self, s},
};
use crate::{
    app::App,
    custody::{kit, model as custody},
    i18n::{t, tc, tr},
    icons as I,
    theme::Tk,
    ui::{
        dot,
        pairing::{self, Size},
        reveal::Reveal,
        sensitive, tag,
    },
};
use rune::{Cx, El, col, row, text};
use serde_json::Value;

pub fn route(c: &Value, hidden: bool) -> String {
    kit::route_label(&s(c, "out_wallet_label"), &s(c, "in_wallet_label"), hidden)
}

pub fn flow(app: &App, cx: &Cx<App>, tk: &Tk, c: &Value, size: Size, horizontal: bool) -> El {
    let hidden = app.prefs.hide_sensitive();
    let leg = |side: &str| {
        let asset = s(c, &format!("{side}_asset"));
        let rail = custody::rail_for_leg(Some(&asset), c[format!("{side}_wallet_kind")].as_str());
        let wallet = s(c, &format!("{side}_wallet_label"));
        let style = match size {
            Size::Detail => tk.tsm(500.),
            Size::List => tk.txs(400.),
        };
        let mut name = sensitive(wallet.clone(), style, tk.muted_fg, hidden)
            .min_w(0.)
            .truncate_middle();
        if !hidden {
            name = name.group_color(tk.sky.text).help_when_truncated(wallet);
        }
        let qty = batch::quantity(&c[format!("{side}_amount_msat")])
            .map(|n| batch::figure(n, &asset))
            .unwrap_or_else(|| "—".into());
        size.leg(
            tk,
            kit::rail_icon(app, cx, tk, rail),
            Some(name),
            qty,
            hidden,
            None,
        )
    };
    size.flow(tk, leg("out"), leg("in"), horizontal)
}

pub fn evidence(tk: &Tk, c: &Value, hidden: bool, size: Size) -> El {
    let ty = model::move_type(c);
    let mut hints = row()
        .min_w(0.)
        .center_y()
        .flex_wrap()
        .gaps(tk.r(0.125), tk.r(0.5));
    let conflict = c["conflict_size"].as_u64().unwrap_or(1);
    let (evidence, ink) = if c["method"] == "ownership_graph" {
        ("ownership", tk.sky.solid)
    } else if c["confidence"] == "exact" {
        ("exact", tk.good.solid)
    } else {
        ("likely", tk.warn.solid)
    };
    if conflict <= 1 || evidence != "exact" {
        hints = hints.child(
            row()
                .gap(tk.r(0.25))
                .center_y()
                .child(dot(tk.r(0.375), ink).a11y_hidden())
                .child(
                    text(t(&format!(
                        "review:inbox.transfers.evidenceShort.{evidence}"
                    )))
                    .font(tk.txs(500.))
                    .color(tk.fg),
                ),
        );
    }
    if conflict > 1 {
        hints = hints.child(
            text(tc(
                "review:inbox.transfers.competing",
                (conflict - 1) as usize,
                &[],
            ))
            .font(tk.txs(500.))
            .color(tk.warn.text)
            .wrap(),
        );
    }
    if ty != "transfer" {
        let (glyph, ink) = if ty == "bitcoinSwap" {
            (&I::REPEAT, tk.sky.text)
        } else {
            (&I::SHUFFLE, tk.warn.text)
        };
        hints = hints.child(tag(
            tk,
            ink,
            Some(glyph),
            t(&format!("review:inbox.transfers.type.{ty}")),
        ));
        let policy = model::candidate_terms(c).1;
        if matches!(policy.as_str(), "carrying-value" | "taxable") {
            let (id, ink) = if policy == "taxable" {
                ("taxable", tk.alert.text)
            } else {
                ("carrying", tk.good.text)
            };
            let key = format!("review:inbox.transfers.policy.{id}");
            hints = hints.child(tag(tk, ink, None, t(&key)).help(t(&format!("{key}Hint"))));
        }
    }
    if c["rule_match"].is_object() {
        let name = model::opt(&c["rule_match"], "rule_name")
            .unwrap_or_else(|| t("review:swap.rules.unnamed"));
        hints = hints.child(
            sensitive(
                tr("review:swap.table.ruleBadge", &[("name", &name)]),
                tk.txs(400.),
                tk.muted_fg,
                hidden,
            )
            .wrap(),
        );
    }
    // Keep competing matches, policy, amounts and fees in view. Only the
    // explanation for an unambiguous row yields to the condensed list.
    let reason = (!hidden).then(|| {
        let text = text(model::suggestion_reason(c))
            .font(tk.txs(400.))
            .color(tk.muted_fg)
            .wrap()
            .min_w(0.)
            .shrink();
        if matches!(size, Size::List) && model::exact_candidate(c) {
            text.on_reveal()
        } else {
            text.group_color(tk.fg)
        }
    });
    let mut note = row()
        .min_w(0.)
        .flex_wrap()
        .gaps(tk.r(0.125), tk.r(0.5))
        .children(reason);
    if let Some(fee) = batch::quantity(&c["swap_fee_msat"]).filter(|n| *n > 0) {
        let asset = s(c, "out_asset");
        let incoming = s(c, "in_asset");
        if asset.eq_ignore_ascii_case(&incoming)
            || (custody::is_bitcoin(&asset) && custody::is_bitcoin(&incoming))
        {
            let f = if custody::is_bitcoin(&asset) {
                custody::msat_sats(fee)
            } else {
                batch::figure(fee, &asset)
            };
            note = note.child(
                sensitive(
                    tr("review:inbox.transfers.fee", &[("amount", &f)]),
                    tk.txs(400.),
                    tk.muted_fg,
                    hidden,
                )
                .wrap(),
            );
        }
    }
    col().min_w(0.).gap(tk.r(0.125)).child(hints).child(note)
}

pub struct Row {
    pub date: El,
    pub actions: El,
    pub wide: bool,
    pub uniform: bool,
}
impl Row {
    pub fn render(self, app: &App, cx: &Cx<App>, tk: &Tk, c: &Value) -> El {
        let flow = flow(app, cx, tk, c, Size::List, true);
        let base = row()
            .w_full()
            .py(tk.r(0.625))
            .reveal_group()
            .hover(tk.row_hover)
            .role("listitem");
        if self.uniform {
            return base.child(pairing::line(tk, self.date, flow, self.actions, self.wide));
        }
        let info = evidence(tk, c, app.prefs.hide_sensitive(), Size::List);
        if self.wide {
            let tail = row()
                .center_y()
                .gap(tk.r(0.5))
                .child(info.w(tk.r(15.)))
                .child(self.actions);
            base.child(pairing::line(tk, self.date, flow, tail, true))
        } else {
            base.child(
                col()
                    .grow(1.)
                    .w(0.)
                    .gap(tk.r(0.375))
                    .child(row().w_full().child(pairing::line(
                        tk,
                        self.date,
                        flow,
                        self.actions,
                        false,
                    )))
                    .child(info),
            )
        }
    }
}
