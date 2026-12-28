//! Catch accidentally installing the lab helper beside a real CLI. The lab
//! runner always creates its own book. This check is not access control.
pub fn require_fixture(name: &str, private: &[u8]) -> kassiber_proof::Result<()> {
    let (book, display) = kassiber_tax_core::ledger::advice::decode(private)?;
    let mut amounts: Vec<_> = book.rows.iter().map(|row| row.amount_msat).collect();
    amounts.sort_unstable();
    let demo = [5, 8, 10, 12, 20, 25, 50].map(|n| n * 1_000_000_000u64);
    if name != "report" || amounts != demo || book.wallets.len() != 1 || display.is_none() {
        return Err("benchmark requires the synthetic PDF fixture".into());
    }
    Ok(())
}
