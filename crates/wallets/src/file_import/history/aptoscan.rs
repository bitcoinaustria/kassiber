use super::*;

pub(super) const PROVIDER: Provider = Provider {
    prepare: Some(prepare),
    ..Provider::new(
        "Aptoscan",
        &[&[
            "version",
            "block",
            "time",
            "coin_type",
            "from",
            "to",
            "amount",
            "fee",
            "success",
        ]],
        decode,
    )
};

fn prepare(name: &str, table: &mut [Vec<String>]) -> Checked<()> {
    context::account_in_name(name, table, |s| {
        s.len() == 66 && s.starts_with("0x") && s[2..].bytes().all(|c| c.is_ascii_hexdigit())
    })
}

fn decode(r: &Input<'_>) -> Checked<Event> {
    let context = r.get(context::CONTEXT);
    let (at, kind, amount, charge, id) = {
        let kind = context::direction(context)?;
        r.check("success", &["true"])?;
        r.check("coin_type", &["0x1::aptos_coin::aptoscoin"])?;
        let time = r.get("time");
        if time.len() != 16 || !time.bytes().all(|b| b.is_ascii_digit()) {
            return Err(DATE);
        }
        let charge = if kind == "withdrawal" {
            cost(r.get("fee"), "APT")?
        } else {
            None
        };
        (
            epoch(&time[..10])?,
            kind,
            leg(unsigned(r.get("amount"))?, "APT")?,
            charge,
            "version",
        )
    };
    legacy::movement(&at, kind == "deposit", amount, charge).map(|event| event.reference(r.get(id)))
}
