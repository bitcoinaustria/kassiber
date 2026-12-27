use super::*;

pub(super) const PROVIDER: Provider = Provider {
    owns_status: |_| true,
    ..Provider::new(
        "Snowtrace",
        &[&[
            "transaction hash",
            "blockno",
            "unixtimestamp",
            "from",
            "to",
            "contractaddress",
            "value_in(eth)",
            "value_out(eth)",
            "txnfee(eth)",
            "status",
            "errcode",
            "chainid",
            "chain",
            "value(eth)",
        ]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    r.check("chainid", &["43114"])?;
    legacy::scan("AVAX", r)
}
