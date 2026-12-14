use kassiber_commerce::{invoice::Invoice, *};

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// All user text appears in escaped text nodes. No links, scripts, fonts,
/// remote resources or embedded payment handlers.
pub(super) fn html(invoice: &Invoice, sale: &Sale) -> Check<String> {
    let paid = sale.validate()?;
    let currency = &sale.currency;
    let money = |n: u64| display(n.into(), currency);
    let mut lines = String::new();
    for item in &invoice.lines {
        let (subtotal, vat) = item.totals(currency)?;
        lines.push_str(&format!(
            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}.{:02}%</td><td>{}</td><td>{}</td></tr>",
            escape(&item.description),
            item.quantity,
            money(amount(&item.unit_price, currency)?)?,
            item.vat_bps / 100,
            item.vat_bps % 100,
            money(vat)?,
            money(subtotal)?
        ));
    }
    let status = if let Some(date) = &sale.voided {
        format!("Voided on {date}")
    } else if paid == sale.due_msat {
        format!("Paid in full · {} BTC", display(paid.into(), "BTC")?)
    } else {
        format!(
            "Received {} BTC<br><strong>Due {} BTC</strong><p>{}</p>",
            display(paid.into(), "BTC")?,
            display((sale.due_msat - paid).into(), "BTC")?,
            escape(&invoice.payment_instructions)
        )
    };
    Ok(format!(
        r#"<!doctype html><html lang="en"><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<title>Invoice {number}</title>
<style>
body{{font:16px/1.5 system-ui;color:#172c35;max-width:48rem;margin:5% auto;padding:2rem;overflow-wrap:anywhere}}
header,section{{display:flex;justify-content:space-between;gap:2rem}}h1{{letter-spacing:-.04em;margin:0}}
small{{display:block;letter-spacing:.1em;color:#356268}}table{{width:100%;border-collapse:collapse;font-variant-numeric:tabular-nums;margin:2.5rem 0}}
td,th{{text-align:right;padding:.7rem .35rem;border-bottom:1px solid #ccd5d6}}td:first-child,th:first-child{{text-align:left}}
aside{{text-align:right}}footer{{border-top:3px solid #b76221;padding-top:1rem;margin-top:2rem;break-inside:avoid}}strong{{font-size:1.25rem}}
</style><header><h1>Invoice {number}</h1><aside>Issued {issued}<br>Due {due}</aside></header>
<section><p><small>FROM</small>{seller}</p><p><small>BILL TO</small>{customer}</p></section>
<table><thead><tr><th>Item · {currency}</th><th>Qty</th><th>Unit</th><th>Rate</th><th>VAT</th><th>Net</th></tr></thead><tbody>{lines}</tbody></table>
<aside>Net {subtotal}<br>VAT {vat}<br><strong>Total {gross} {currency}</strong><br>Agreed total {btc} BTC</aside>
<footer>{status}</footer></html>"#,
        number = escape(&invoice.number),
        issued = sale.issued,
        due = invoice.due,
        seller = escape(&invoice.seller),
        customer = escape(&invoice.customer),
        subtotal = money(sale.net_units)?,
        vat = money(sale.vat_units)?,
        gross = money(sale.gross()?)?,
        btc = display(sale.due_msat.into(), "BTC")?
    ))
}
