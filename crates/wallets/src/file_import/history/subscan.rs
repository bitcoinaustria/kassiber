use super::*;

pub(super) const PROVIDER: Provider = Provider {
    prepare: Some(prepare),
    ..Provider::new(
        "Subscan",
        &[&[
            "extrinsic id",
            "date",
            "block",
            "hash",
            "symbol",
            "from",
            "to",
            "value",
            "result",
        ]],
        decode,
    )
};

fn prepare(name: &str, table: &mut [Vec<String>]) -> Checked<()> {
    context::account_in_name(name, table, |s| (46..=49).contains(&s.len()))
}

fn decode(r: &Input<'_>) -> Checked<Event> {
    let context = r.get(context::CONTEXT);
    let (at, kind, amount, charge, id) = {
        let kind = context::direction(context)?;
        r.check("result", &["true", "success"])?;
        (
            date(r.get("date"))?,
            kind,
            leg(unsigned(r.get("value"))?, r.get("symbol"))?,
            None,
            "hash",
        )
    };
    legacy::movement(&at, kind == "deposit", amount, charge).map(|event| event.reference(r.get(id)))
}
