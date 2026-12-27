use super::*;

pub(super) const PROVIDER: Provider = Provider {
    exclude_column: Some("chainid"),
    owns_status: |_| true,
    ..Provider::new(
        "Etherscan",
        &[&[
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
        ]],
        decode,
    )
};

fn decode(r: &Input<'_>) -> Checked<Event> {
    legacy::scan("ETH", r)
}
