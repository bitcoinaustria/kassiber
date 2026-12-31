# Verification

Use this reference to quickly confirm that Kassiber is ready before a larger workflow.

## Quick state check

```bash
kassiber status
kassiber workspaces list
kassiber profiles list
kassiber accounts list
kassiber wallets list
```

Use `--machine` when another tool needs the output.

## Desktop release verification

Users can check a local installer with `kassiber verify-download FILE` and
the signed manifest and signature beside it. From Alpha.9 the manifest also
covers the notes, source JSON and archived SSH-signed Git tag. Compare both
signing fingerprints against independently obtained release keys and require
the same authorized key. The command checks only the selected installer. It does
not check a local source JSON or tag file, or whether the signed tag names that
commit. Before relying on those, the user runs "Verify the source independently"
from a trusted checkout (`docs/reference/release-signing.md` in the Kassiber
repository). This skill cannot run it.
Neither check establishes reproducibility or verifies the installed system.

Only quote authenticated release text. Older releases may have verified
packages without authenticated notes. Respect signed upgrade instructions.
Before a database migration Kassiber saves a local restore point with all
books, managed attachments, backend configuration and settings. It excludes
exports, keychain entries, earlier points and external originals. The last
three are in Settings → Data & storage. Encrypted
copies use the password from capture time. Plaintext copies remain readable.
Never request a password or restore on the user's behalf.
The user decides separately whether to download and whether to open the installer.
An AI check grants no authority to install, sign, publish or access an agent.

## Helper script

This skill bundles a verification helper:

```bash
<skill-dir>/scripts/verify-state.sh
<skill-dir>/scripts/verify-state.sh --section context
<skill-dir>/scripts/verify-state.sh --section wallets
```

Requirements:

- `jq` must be installed
- if `kassiber` is not on `PATH`, set `KASSIBER_BIN` to the binary, or run the
  helper from a Kassiber checkout with `cargo` installed; it then runs
  `cargo run -p kassiber --` from the checkout

It checks:

- runtime and path resolution
- current books set / book (`workspace` and `profile` in CLI output)
- wallet count
- journal entry count
- quarantine count

The helper emits a machine-readable envelope with a `summary` section. Hard failures land in `summary.issues`; softer prompts like zero wallets on a fresh install or non-zero quarantine land in `summary.attention`.

## Useful smoke commands

```bash
kassiber backends list
kassiber wallets kinds
kassiber journals list
kassiber journals quarantined
kassiber --format plain reports balance-sheet
```

For fresh installs, a zero-wallet or zero-journal result is expected. For established books, treat those as investigation prompts rather than silent success.

## Are the journals reproducible?

`ui.journals.verify` (CLI `kassiber journals verify`) recomputes the journals
from the book's current inputs in a private in-memory copy and compares them
with the stored ones. It writes nothing and contacts nothing.

- `identical`: the stored journals are exactly what the inputs produce.
- `different`: name the tables, wallets and years it lists. With
  `deterministic: false` two recomputations disagreed, which points at a
  Kassiber bug rather than the user's data.
- `stale` / `not_processed`: inputs changed since processing; process the
  journals first. This is not a sign of wrong numbers.
- `refused`: processing itself would refuse; follow its error.

For identical journals, also read `inventory.status`. The assistant receives
counts and the result only. A reconciled difference reflects loan or channel
principal. Incomplete comparisons need review of pending confirmations,
quarantine, custody or collateral. For unexplained differences, inspect
the affected wallet’s running balance in **Journals → Check journals and balances**.
This check alone cannot establish report readiness.

For a reproducible bug report the user can export an encrypted replay bundle
(`kassiber diagnostics replay-bundle export`, or Logs → Export → Replay
bundle in the desktop). Only the user can export it; never ask for its
passphrase in chat.
