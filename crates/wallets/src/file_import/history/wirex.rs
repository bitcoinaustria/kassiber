use super::*;

pub(super) const PROVIDER: Provider = Provider {
    normalize_unnamed: Some(normalize_header),
    ..Provider::new(
        "Wirex",
        &[&["#", "", "time", "amount", "available"]],
        decode,
    )
};

fn normalize_header(header: &mut [String]) -> Checked<()> {
    let expected = ["#", "", "time", "amount", "available"];
    if !header.iter().map(|s| river::column(s)).eq(expected) {
        return Err("columns");
    }
    header[1] = "transfer direction".into();
    Ok(())
}

fn decode(r: &Input<'_>) -> Checked<Event> {
    let (at, kind, amount, charge, id) = {
        let kind = match r.key("transfer direction").as_str() {
            "in" => "deposit",
            "out" => "withdrawal",
            _ => return Err(KIND),
        };
        let (amount, asset) = r.get("amount").split_once(' ').ok_or(AMOUNT)?;
        (
            date(r.get("time"))?,
            kind,
            leg(unsigned(amount)?, asset)?,
            None,
            "#",
        )
    };
    legacy::movement(&at, kind == "deposit", amount, charge).map(|event| event.reference(r.get(id)))
}
