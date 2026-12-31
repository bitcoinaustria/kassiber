# How we would like reports written

One maintainer reads every report, so the shortest one that proves the point is
the best one.

## Layout

About one page, one root cause per report, in this order:

1. **Title:** the crate, then what goes wrong, for example
   "wallets: a crafted XLSX makes the importer write outside its temp folder".
2. **Summary:** two or three sentences. What the attacker controls, what they
   gain, and which security goal in `threat_model.md` it breaks.
3. **Severity:** the rating under our rubric, and the reason for it.
4. **Starting position:** what must already be true, such as "the user imports
   the file" or "the configured Electrum server is hostile", and any setting
   that is not the default.
5. **Cause:** `path:line` in the scanned commit, and the call path from the
   untrusted input.
6. **Reproduction:** see below.
7. **Suggested fix.**

State the commit you tested, whether you used the release binary or the
test-harness build, and what you could not confirm.

## Reproduction

- Prefer a failing Rust test in the affected crate. Otherwise give a short
  script against `target/release/kassiber` with a throwaway `--data-root`.
- Attach crafted files as base64, or as the script that generates them.
- Show the actual output, trimmed to the lines that matter.
- Use synthetic data only: regtest or testnet addresses, invented keys and
  names. Bitcoin only, no other coins.

## Style

Plain sentences and short code blocks. No general background on the class of
bug, no scoring vectors, no executive summary.
