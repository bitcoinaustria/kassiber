# 27. Historical multi-asset accounting

**Proposed plan C.** Extend [plan 24](24-crypto-assets.md) for static
history. The asset owner can start C0 and C1 now. B consumes the asset
identity and comparison rules, A consumes preview counts, and F uses the
same exact quantities and price provenance.

## Product boundary

The [mixed history test](../../crates/kassiber/tests/smart_import.rs)
exercises automatic CoinTracking scope detection, both swap pairs, a BNB fee, missing
prices and a repeat. Balance history reports unknown values for nonzero
holdings of other assets without a quote. Additional wallet adapters and
offline price sources remain open.

A former altcoin user should be able to explain a path from a fiat purchase
through ETH and USDT into BTC using local records. Preserve existing exchange
sync support. Additional chains enter through files only. No new node,
explorer, signing, wallet discovery, DeFi connection or remote price service.
A historical account represents reported activity over a known interval.
An address in a file cannot establish ownership or today's on-chain balance.

## Work packages

- **C0 — Prove current behavior.** Exercise the [importer contract](24-crypto-assets.md#contract-for-importers)
  for both scopes, skipped, excluded and unread rows, same-asset and third-asset
  fees, complete swap legs and repeat imports. Test Ledger Live's ambiguous
  token fee refusal. Show the user which trade requires other assets before
  choosing scope. Preserve the per-wallet decision and existing Bitcoin flows.
- **C1 — Amounts and identity.** Keep integer msat for BTC and the current
  exact 10^-11 unit for other crypto. Refuse finer or overflowing amounts
  without rounding, truncating, splitting to fit or importing half a trade.
  Exercise the [per-asset scale design](24-crypto-assets.md#per-asset-scale-design-not-implemented)
  against storage, arithmetic, journal, tax, CLI, export, UI and AI callers.
  Document the separate owner decision and compatibility proof required
  before any representation change. Static history does not depend on it.
  Carry provider asset IDs, network and token contract when available.
  Resolve aliases only with documented evidence. Refuse ambiguous collisions.
  Preserve migrations as dated events with explicit ratios and evidence.
- **C2 — Static accounts.** Start with a mapped multi-asset history using
  the existing generic CSV/JSON ingestion and provider readers. The generic
  ledger template remains Bitcoin-scoped until separately extended. Support
  a dated self-custody export with verifiable field semantics before adding
  further explorer, hardware wallet or mobile formats. Distinguish transfers,
  rewards and fees. Use reviewed retained custody for a withdrawal into a
  missing wallet only after the owner confirms the facts. Use A's inbox for
  target selection and B's conflict review for overlap with exchange records.
- **C3 — Valuation.** Preserve exact execution values and the existing
  [swap counter-leg rule](../reference/tax.md). For missing prices, evaluate
  documented provider values and explicit offline rate files carrying pair,
  currency, time, source and quality. Recheck when evidence or pairing changes.
  Never assume a stablecoin equals fiat. Keep missing and coarse prices in
  review under current rules. Leave country treatment to the
  [tax engine](../reference/tax-engine.md). Do not calculate gains in importers.
- **C4 — Views.** Reuse the overview and extend transaction and wallet views
  with Bitcoin, all assets and historical filters. Label last observed activity,
  user-declared coverage, as-of balances, missing prices and partial basis.
  Hiding inactive assets is presentation only. Historical balances with
  unknown valuations must not show zero. Use actual asset units in every
  projection and keep Bitcoin-only metrics isolated.

## Proof

Run a synthetic EUR → ETH → USDT → BTC history with a third-asset fee, an
unpriced swap, a duplicate year and incomplete self-custody history. Check
that an unsupported precision, ambiguous ticker or missing fee asset cannot
change holdings. A priced BTC leg can value its counterpart under the existing
rule. Removing the pair must remove that derived value. An unpriced non-BTC
swap remains unresolved. Test the applicable Austrian carry and German
disposal paths separately. Verify UI filters leave report inputs unchanged,
and the last historical balance never appears as a fresh node observation.
Follow [plan 25 delivery checks](25-smart-import.md#delivery-checks-for-all-eight-plans).
