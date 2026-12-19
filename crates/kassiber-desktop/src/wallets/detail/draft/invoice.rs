//! An invoice is untrusted text. Nothing is fetched and amounts are never
//! submitted or applied just because a URI was pasted or scanned.
use super::*;
#[derive(Default, Debug)]
struct Invoice {
    address: String,
    amount: Option<u64>,
    label: String,
    message: String,
}
fn decode(raw: &str) -> Option<String> {
    let mut bytes = raw.bytes();
    let mut out = vec![];
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hi = (bytes.next()? as char).to_digit(16)?;
            let lo = (bytes.next()? as char).to_digit(16)?;
            out.push((hi * 16 + lo) as u8);
        } else {
            out.push(b);
        }
    }
    let text = String::from_utf8(out).ok()?;
    (!text
        .chars()
        .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')))
    .then_some(text)
}
fn address(raw: &str, network: &str) -> Option<String> {
    use bitcoin::Network;
    let chain = match network {
        "main" => Network::Bitcoin,
        "test" => Network::Testnet,
        "testnet4" => Network::Testnet4,
        "signet" => Network::Signet,
        "regtest" => Network::Regtest,
        _ => return None,
    };
    Some(
        raw.parse::<bitcoin::Address<bitcoin::address::NetworkUnchecked>>()
            .ok()?
            .require_network(chain)
            .ok()?
            .to_string(),
    )
}
fn parse(raw: &str, network: &str) -> Option<Invoice> {
    if raw.len() > 4096
        || !raw.is_ascii()
        || raw.contains('#')
        || raw
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
    {
        return None;
    }
    let (scheme, rest) = raw.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("bitcoin") {
        return None;
    }
    let (addr, params) = rest.split_once('?').unwrap_or((rest, ""));
    let mut invoice = Invoice {
        address: address(addr, network)?,
        ..Default::default()
    };
    let mut seen = std::collections::BTreeSet::new();
    for pair in params.split_terminator('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = decode(key)?;
        let value = decode(value)?;
        if key.is_empty()
            || key.to_ascii_lowercase().starts_with("req-")
            || !seen.insert(key.to_ascii_lowercase())
        {
            return None;
        }
        match key.as_str() {
            "amount" if !value.contains(',') && value.trim() == value => {
                invoice.amount = Some(intent::amount(&value, true)?)
            }
            "label" if value.chars().count() <= 80 => invoice.label = value,
            "message" if value.chars().count() <= 240 => invoice.message = value,
            _ if matches!(
                key.to_ascii_lowercase().as_str(),
                "amount" | "label" | "message"
            ) =>
            {
                return None;
            }
            _ => {}
        }
    }
    Some(invoice)
}
pub(super) fn panel(tk: &Tk, f: &Form, id: u64, raw: &str, network: &str) -> Option<El> {
    if !raw.get(..8)?.eq_ignore_ascii_case("bitcoin:") {
        return None;
    }
    let Some(inv) = parse(raw, network) else {
        return Some(crate::ui::error_line(tk, t("connections:advanced.invalid")));
    };
    let mut panel = ui::card(tk)
        .padding(tk.r(0.9))
        .gap(tk.r(0.45))
        .child(ui::card_title(tk, &t("connections:advanced.invoice")))
        .child(
            crate::ui::address::text(&inv.address)
                .font(tk.tsm(500.).mono())
                .color(tk.fg)
                .wrap()
                .w_full(),
        );
    for line in [&inv.label, &inv.message] {
        if !line.is_empty() {
            panel = panel.child(ui::helper(tk, line));
        }
    }
    let raw = raw.to_owned();
    let caption = match inv.amount {
        Some(s) => format!("{} · {}", t("connections:advanced.apply"), sats(s)),
        None => t("connections:advanced.apply"),
    };
    Some(
        panel.child(
            button(
                tk,
                format!("wd-bip21-{id}"),
                Variant::Outline,
                Size::Sm,
                None,
                &caption,
                f.fiat.is_none(),
            )
            .on_press(move |a: &mut App| {
                if !quote::composing(a) {
                    return;
                }
                let Some(f) = &mut a.wallets.detail.draft else {
                    return;
                };
                if f.fiat.is_some()
                    || !f
                        .payment
                        .payees
                        .iter()
                        .any(|p| p.id == id && p.address.text.trim() == raw)
                {
                    return;
                }
                if inv.amount.is_some() {
                    f.payment.max = false;
                    if f.payment.deduct == Some(id) {
                        f.payment.deduct = None;
                    }
                }
                let btc = f.payment.btc;
                if let Some(p) = f.payment.row(id) {
                    p.address = TextEdit::new(&inv.address);
                    p.validated.clear();
                    if let Some(s) = inv.amount {
                        p.amount = TextEdit::new(if btc { intent::btc(s) } else { s.to_string() });
                        p.conversion = None;
                    }
                    if p.label.text.is_empty() {
                        p.label = TextEdit::new(&inv.label);
                    }
                    f.own = Default::default();
                }
            }),
        ),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_bip21_and_untrusted_fields() {
        let addr = "tb1qru0378clru0378clru0378clru0378clnfp0rf";
        let uri = format!(
            "BITCOIN:{addr}?amount=0.00000001&label=Caf%C3%A9%20A&message=one+two&lightning=ignored"
        );
        let p = parse(&uri, "signet").unwrap();
        assert_eq!(p.amount, Some(1));
        assert_eq!(p.label, "Café A");
        assert_eq!(p.message, "one+two");
        assert!(parse(&uri, "main").is_none());
        for v in [
            "amount=1.000000001",
            "amount=1,5",
            "amount=1&%61mount=2",
            "amount=0",
            "req-pj=a",
            "%72eq-test=x",
            "label=%ff",
            "message=%0A",
            "label=%E2%80%AE",
            "amount=1e2",
            "amount=21000001",
            "amount=1#test",
        ] {
            assert!(
                parse(&format!("bitcoin:{addr}?{v}"), "signet").is_none(),
                "{v}"
            );
        }
    }
}
