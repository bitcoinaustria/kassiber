//! Only a verified, current journal carries an inventory comparison.
use super::*;
use crate::custody::components::model::format_custody_msat_v;

fn label(name: &str) -> String {
    t(&format!("journals:ledger.verify.inventory.{name}"))
}

fn line(tk: &Tk, name: &str, value: String) -> El {
    row()
        .w_full()
        .center_y()
        .gap(tk.r(0.5))
        .flex_wrap()
        .child(
            text(label(name))
                .font(tk.tsm(400.))
                .color(tk.muted_fg)
                .grow(1.)
                .wrap(),
        )
        .child(text(value).font(tk.tsm(500.)).color(tk.fg).wrap())
}

pub(super) fn view(app: &App, tk: &Tk, inventory: &Value) -> Option<El> {
    let status = inventory["status"].as_str()?;
    let rows = inventory["rows"].as_array()?;
    let mut body = col()
        .w_full()
        .gap(tk.r(0.5))
        .key("lg-inventory")
        .child(text(label("title")).font(tk.tsm(600.)).color(tk.fg).wrap())
        .child(muted(tk, label(status)));
    for name in ["quarantined", "pending", "custody"] {
        if let Some(n) = inventory[name].as_u64().filter(|n| *n > 0) {
            body = body.child(line(tk, name, n.to_string()));
        }
    }
    if inventory["loan_review"] == true {
        body = body.child(muted(tk, label("loans")));
    }
    if app.prefs.hide_sensitive() {
        return Some(body);
    }
    let limit = app.reports.ledger.journals.verify.shown;
    for (i, r) in rows.iter().take(limit).enumerate() {
        let asset = r["asset"].as_str()?;
        let wallet = r["wallet_id"].as_str()?.to_owned();
        let name = r["wallet"].as_str().unwrap_or(&wallet);
        let can_open = crate::wallets::conn::find(app, &wallet)
            .is_some_and(|c| crate::wallets::checks::checkpoint_asset(&c) == asset);
        let mut group = col().w_full().gap(tk.r(0.25)).pt(tk.r(0.5)).child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.5))
                .child(
                    text(name.to_owned())
                        .font(tk.tsm(600.))
                        .color(tk.fg)
                        .w(0.)
                        .grow(1.)
                        .wrap_anywhere(),
                )
                .children(can_open.then(|| {
                    button(
                        tk,
                        format!("lg-inventory-wallet-{i}"),
                        Variant::Ghost,
                        Size::Sm,
                        Some(&I::ARROW_UP_RIGHT),
                        &label("history"),
                        true,
                    )
                    .on_press(move |a: &mut App| {
                        close(a);
                        crate::wallets::detail::open_balance(a, &wallet);
                    })
                })),
        );
        for field in [
            "wallet",
            "collateral",
            "borrowed",
            "channels",
            "expected",
            "tax",
            "difference",
        ] {
            let value = &r[format!("{field}_msat")];
            let show = match field {
                "wallet" | "tax" => true,
                "expected" => r["wallet_msat"] != r["expected_msat"],
                "difference" if status == "incomplete" => false,
                _ => value != "0",
            };
            if show {
                group = group.child(line(tk, field, format_custody_msat_v(value, asset)));
            }
        }
        body = body.child(group);
    }
    if rows.len() > limit {
        body = body.child(
            button(
                tk,
                "lg-inventory-more",
                Variant::Outline,
                Size::Sm,
                None,
                &label("more"),
                true,
            )
            .on_press(|a: &mut App| a.reports.ledger.journals.verify.shown += 10),
        );
    }
    Some(body)
}
