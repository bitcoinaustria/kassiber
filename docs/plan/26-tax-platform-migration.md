# 26. Tax platform migration and reconciliation

**Proposed plan B.** The migration owner owns tax-platform readers,
cross-check results, ImportConflict and EvidenceReference in
[plan 25](25-smart-import.md#proposed-shared-contracts). Start with B0 on
main. A owns the shared inbox, C the asset representation and D the agent
projection of comparisons.

## What users can bring

[CoinTracking and Blockpit](../reference/imports.md#moving-from-cointracking-or-blockpit)
already import transaction CSVs into historical wallets, retain provider rows,
support other assets by choice and reconcile some overlap with observed
Bitcoin wallets. Smart Import can also read a simple single-sheet XLSX
table with the same transaction columns. A prior tax report is managed evidence. The existing
[cross-check](../reference/imports.md#checking-cointracking-or-blockpit-against-the-book)
compares BTC and L-BTC by default. The opt-in multi-asset mode compares
supported trade legs and separate fees. Each export row contributes at most
one observation to the clock offset estimate. Reuse
`wallets/src/file_import/tax_platform.rs` and `reports/src/cross_check.rs`
under `crates/`. Keep the inbound formats distinct from Kassiber's outbound
templates. Do not equate transaction exports, remaining inventory reports,
gains summaries and filed returns.

## Proposed user choices

| Mode | Effect |
| --- | --- |
| Migrate | Use a supported history on its own. Preserve transaction references, notes, manual entries and the source of each classification. |
| Compare | Read the supplied file against existing records, list discrepancies and coverage, and leave the book unchanged. |
| Combine | When several sources overlap, preview which observations contribute each fact. Apply only confirmed groups. |

Offer source-specific export guidance and show date bounds, filters and missing
years. Distinguish an unavailable field from a zero. Do not assume a file is
complete because its name says so. Treat declared lots, prior manual values
and historical links as attributable claims. Preserve the prior document
separately. Only the existing explicit filing workflow marks a year as filed.

## Work packages

1. **B0 — Evidence and fees.** First hand A, D and E synthetic examples
   of a staged source row, a durable reference and an invalidated revision.
   This handoff is independent of provider research. Resolve the fee task for
   each platform with documented formats and sanitized real-format examples.
   Cover same-asset buys and sells, third-asset fees, the gross/net convention,
   time zones, localized labels and ID-less repetitions. Record which cases
   remain source-derived. Hold unclear fees out of automated combination.
   Handle any correction to existing books under the established repair and
   [golden review](22-python-removal.md#generators-become-frozen-goldens) flows.
2. **B1 — Compare.** Return row references, account suggestions, amount, fee,
   type, price, currency, time and tax-year differences. Include both sides
   of a trade. With C's asset identity rules extend comparisons beyond BTC and
   L-BTC. Until then, explicitly count unchecked assets. Show unreadable,
   excluded and unpaired rows. A migration account can contain many venues.
   Never bind it to a platform based on an Exchange or Integration Name cell.
3. **B2 — Combine with A3.** Keep format-specific identities and source
   multiplicity. A file digest identifies matching bytes within a chosen
   context. A chain transaction can have multiple outputs and an exchange
   reference can identify a multi-leg trade. Require compatible asset, network,
   direction, leg, quantity and account context before applying an existing
   exact rule. Amount/time similarity supports comparison only. Surface
   ambiguous groups, show competing facts and allow defer, keep distinct or
   reconcile with evidence. Preserve unmatched entries. If a reader cannot
   safely separate a contested group, defer that group or file as a whole.
   Do not silently drop a fee, overwrite reviewed facts or suppress both copies.
4. **B3 — Extend in small steps.** Investigate Koinly first. Verify which
   export contains full transactions, its fee semantics and permitted sample
   coverage before promising support. Then evaluate CoinTracker, CoinLedger
   and historical Accointing exports, followed by CryptoTaxCalculator, rotki
   and other formats with user demand. Each reader needs independent fixtures,
   preview, repeat import, supported rollback, instructions and refusal cases.
   Reimplement from specifications and permitted samples. No credentials or
   live integrations are necessary.
5. **B4 — Previous years.** Compare explicitly supplied summaries and inventory
   against locally computed years. Name currency, jurisdiction, method, period,
   fee conventions and gaps on both sides. Show differences without changing
   lots, tax inputs or prior snapshots. Withhold comparisons across incompatible
   definitions. Defer complex loans, derivatives and liquidity pools to review.

## Proof

Exercise all six orders of the three overlapping economic sources in
[the shared example](25-smart-import.md#first-shared-example). Test the full
folder in forward and reverse order, a repeat, a later wallet sync and a
subsequent changed export.
Reversing one source must leave surviving evidence and owner decisions intact
or give a specific dependency refusal. Verify effects after reopen. Compare
mode must still return useful rows beside one malformed row. Assert CLI,
daemon and desktop totals agree. Expose bounded difference summaries and
references for investigation, with no agent control of paths, wallet binding
or asset scope. Apply [the common checks](25-smart-import.md#delivery-checks-for-all-eight-plans).
