use super::*;

pub(super) const PROVIDER: Provider = Provider {
    owns_status: |_| true,
    ..Provider::new(
        "Blockscout",
        &[&[
            "txhash",
            "blocknumber",
            "unixtimestamp",
            "fromaddress",
            "toaddress",
            "tokencontractaddress",
            "type",
            "tokensymbol",
            "tokenstransferred",
            "transactionfee",
            "status",
            "errcode",
        ]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    r.check("status", &["ok"])?;
    r.check("errcode", &["", "0"])?;
    // This layout gives atomic units but omits decimals. Restrict
    // conversion to the two identified contracts with 18 decimals.
    let symbol = r.get("tokensymbol");
    match (symbol, r.key("tokencontractaddress").as_str()) {
        ("DAI", "0x6b175474e89094c44da98b954eedeac495271d0f")
        | ("WETH", "0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2") => {}
        _ => return Err(AMOUNT),
    }
    r.check("type", &["in"])?;
    let units = r.get("tokenstransferred");
    if !units.bytes().all(|c| c.is_ascii_digit()) {
        return Err(AMOUNT);
    }
    let scaled = format!("{units}e-18");
    let event = legacy::movement(
        &epoch(r.get("unixtimestamp"))?,
        true,
        leg(&scaled, symbol)?,
        None,
    )?;
    Ok(event.reference(r.get("txhash")))
}
