use super::*;

pub(super) const PROVIDER: Provider = Provider {
    sender_pays: true,
    ..Provider::new(
        "FatStx",
        &[&[
            "burndate",
            "insymbol",
            "inamount",
            "outsymbol",
            "outamount",
            "xactnfee",
            "xactntype",
            "xactnid",
        ]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    let action = match r.key("xactntype").as_str() {
        "receive" => "deposit",
        "send" => "withdrawal",
        "trade coin" => "trade",
        _ => return Err(KIND),
    };
    let event = Event::new(
        action,
        r.get("burndate"),
        leg(unsigned(r.get("inamount"))?, r.get("insymbol"))?,
        r.leg("outamount", "outsymbol")?,
        cost(r.get("xactnfee"), "STX")?,
    )?;
    Ok(event.reference(r.get("xactnid")))
}
