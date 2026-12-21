# 25. Smart Import and universal onboarding

**Proposed delivery plan A.** Start here for plans 25–32. Use the
[parallel backlog](../../TODO.md#smart-import-and-history) to pick up work.
These plans describe intended behavior. The [Smart Import reference](../reference/smart-import.md)
lists the supported routes. Eight provider formats have direct handoffs.
The inbox suggests covering files and groups overlapping versions of the
same export. It can identify a returning account from complete prior records.
The desktop simulates the selection in order and imports it atomically with
one confirmation. Expanding a Bitcoin-only wallet to accept a mixed history
takes its own confirmation. Explicit row selection and grouped recovery
remain open.

A new user should be able to drop a folder, recognize their accounts, answer
a few meaningful questions and understand what is missing. A returning user
should be able to drop a newer export into the same inbox. Starting from a
tax tool, mixing files and adding a wallet manually must work in any order.
Keep the existing individual import routes available. AI is optional throughout.

## First shared example

Use synthetic files in disposable books. Keep an independent expected result
for each input, plus the active movements, evidence and unresolved questions
after each step. Use the actual provider schemas, starting with the
[Bitstamp CSV sample layout](../exchanges/samples/bitstamp/example.csv).

| Input | Expected result |
| --- | --- |
| Bitstamp CSV and a byte-identical renamed copy | One purchase of 0.02 BTC for EUR 600, no fee. Identify both files and import the selected account's history once. |
| Blockpit CSV | Contains that purchase and an older manual cash purchase of 0.01 BTC for EUR 200. Show a possible overlap. Keep the older purchase. |
| CoinTracking CSV | A second export of the same manual purchase. Show the competing records and retain both references. |
| Public Sparrow descriptor and BIP-329 labels | Offer a watch-only setup and separate label matches. No sync. Unmatched labels can wait. |
| Synthetic opaque wallet backup and a secret-bearing test input | Skip safely, give public-export guidance and keep both out of evidence, chat and diagnostics. |
| Bank statement | Check payments directly in Review without attaching the file. A possible match leaves accounting unchanged. |
| Earlier tax report | Offer evidence review. A report alone cannot establish filed totals. |
| Unfamiliar spreadsheet | Offer local mapping review if safe, otherwise leave unresolved. |

The [synthetic exports](../../crates/kassiber/tests/fixtures/smart_import) and
[binary tests](../../crates/kassiber/tests/smart_import.rs) exercise offline
preview, stale files, conflicting records, mixed assets and a repeat import
with Blockpit chosen as the only complete source in all six input orders.

For the first read-only demo use just the Bitstamp file, renamed copy,
Blockpit file and opaque backup. Include the other inputs for the first
migration demo.
After the owner confirms the two overlaps in the complete example, expect
two active buys totaling 3,000,000,000 msat and EUR 800 of execution values,
even on repeat or reversed input order. A deliberately different amount or
fee must reopen review. In a separate case add distinct equal ID-less buys
to prove neither is lost. Keep another variant with ETH → USDT → BTC, fees,
an unpriced leg and a missing wallet for [C](27-historical-assets.md) and
[D](28-ai-investigation.md).

## Parallel ownership

Start the six rows independently from main. Each owner supplies examples and
tests for their interface. Use fixtures while producers are still in flight.
Integration order governs production wiring. Design and tests can start now.

| Owner | First independent output | Handoff |
| --- | --- | --- |
| A core | Inventory the format readers and define one read-only preview in the wallet import coordinator | Own the shared registry, wire envelopes and integration fixture. Accept format adapters from B and asset rules from C. |
| B migration | Publish reference examples for A, D and E first. Verify tax export fees and model conflicting rows in the tax-platform importer and cross-checker. | Give A a comparison result with reasons and reversible decisions. |
| C assets | Test exact amounts, ambiguous assets and missing values in the existing plan 24 pipeline | Give A and B per-asset totals, refusals and coverage. |
| D investigation | Evaluate existing tools against a synthetic book with known answers | Own query, finding and checkpoint contracts. Take only safe projections from other owners. |
| A desktop | Build new and returning user scenes from the example response | Own inbox views, localization, cancellation and connections to existing forms. |
| E provenance | Specify and test private source claims against a synthetic graph | Give F, G and H a versioned read with explicit coverage. |

F can test bank candidates now, G can prototype on synthetic events and H can
specify read-only scenarios. Their integrations follow below. Keep one editor
per shared registry, schema migration or desktop entry point in a given change.
Coordinate touching the same file with its owner. The experimental
[Pro draft](https://github.com/bitcoinaustria/kassiber/pull/1038) also changes
onboarding, wallet setup and AI. Use main's interfaces and recheck overlap when
individual changes land. No plan here requires merging that draft.

For the first changes, A core coordinates `crates/wallets/src/file_import.rs`
and registration in the CLI and daemon. B works in the tax-platform reader
and report comparison modules, C in the asset and valuation modules. Desktop
keeps inbox scenes separate from live onboarding until A2. D starts with
tests against the existing tool catalog. E starts with domain examples
without changing shared storage. Agree on any durable schema changes before
two packages depend on them.

## Proposed shared contracts

These are roles for shared Rust types. Reuse existing previews, import runs,
evidence IDs, plans and receipts before adding storage or public API names.
Agree on examples for success, partial coverage, refusal and stale input before
wiring clients. Keep sensitive input handles in the trusted local intake path.

| Owner | Contract | Minimum meaning |
| --- | --- | --- |
| A | ImportCandidate | Book-scoped opaque handle, proposed format and role, recognition reasons, alternatives and safe refusal code. |
| A | ImportPreview | Candidate, target options, date and asset coverage, exact counts, exclusions, warnings, questions and preview token. |
| B | ImportConflict | Source row references, competing values, match basis, uncertainty, permitted choices and dependent groups. |
| A | ImportPlan | Ordered independent groups, targets, scope, user answers, action and expected effect per group, versions and digest. |
| A | ImportReceipt | Per-group disposition, run or evidence references, actual effects, pending questions and available recovery. |
| B | EvidenceReference | Book-scoped typed pointer to an existing observation, reviewed record or source row with revision. Staged references expire with the session. |
| D | InvestigationFinding | Hypothesis, supporting and conflicting references, open question, state and snapshot. |
| E | ProvenanceClaim | Subject, origin and identity assertions, author, evidence references, review state and revision. |

## From selection to receipt

1. **A0 — Inventory and examples.** Trace each file reader through preview,
   validation, create, import and rollback. Record supported variants, companion
   files, fee and time conventions, currencies, asset scope, authority and safe
   error shapes. Reuse the [exchange contract](../reference/exchange-contract.md)
   and [asset preview](../reference/imports.md#choosing-the-assets-before-the-first-import).
2. **A1 — Inspect locally.** Enumerate only selected regular files within the
   chosen roots. Bound file count, size, depth, time and decompression. Skip
   links, special files and unsupported archives. Never execute embedded content.
   Route by content before generic parsing. Refuse ambiguous or opaque wallet
   backups. Only the [isolated JSON reader](../reference/smart-import.md#wallets-with-a-password-or-passphrase)
   may recover an existing public policy from supported mixed wallet JSON.
   Never request wallet passwords or BIP39 passphrases. Route supported
   public exports through the [watch-only validator](../reference/chain-observers.md#descriptor-ingress-inventory)
   and check [book networks](../reference/book-networks.md). Use the existing
   [isolated readers](../reference/privacy-and-security.md#isolated-document-readers)
   for explicitly selected document extraction. Drop alone starts no OCR,
   inference, DNS, backend probe, wallet sync or rate fetch, including loopback.
3. **A2 — Preview.** Run native parsers without creating wallets or storing
   files. Show each result as ready, needs input, duplicate, unsupported or
   blocked. Offer companion grouping, account selection and explicit choices
   for timezone, units, fees and other assets. A filename, column guess or
   shared ticker cannot resolve ambiguity. Show retention before attachment.
   A rejected file never falls through to generic mapping or chat.
4. **A3 — Review and apply.** The current desktop plan covers independent
   whole exports, including new wallet creation, with a receipt per file.
   Extend this to B's row-level overlap decisions. Bind the plan to
   the book, source bytes, parser versions, existing wallet state, decisions
   and input revision. Recheck against the bytes actually parsed and reject
   stale choices before writing. Confirm the selected groups and effects.
   Commit each independent group atomically, including new wallet creation
   with its first import where supported. Keep complementary legs together.
   Isolate non-atomic operations behind separate explicit steps. On interruption
   show committed groups, failed groups and blocked dependents. Revalidate
   remaining work against expected prior commits and stop on unrelated changes.
   Retry idempotently and offer only recovery supported by the underlying run.
5. **A4 — Return.** Reuse the inbox for newer exports. Preserve correction
   choices, labels and review history. Show skipped rows, incomplete periods,
   missing sources and report blockers, then offer a separate investigation.

## Integration milestones

| Wave | Demonstration |
| --- | --- |
| 0 | A0 publishes the example and contract. B, C, D and E can run independent tests and desktop can render the same response. |
| 1 | A1–A2 and desktop preview the small folder offline, with zero book writes and no model. |
| 2 | A3–A4, [B migration](26-tax-platform-migration.md) and [C assets](27-historical-assets.md) pass the full repeat, conflict and interrupted-import cases. |
| 3 | [D investigation](28-ai-investigation.md) and [F reconstruction](30-history-reconstruction.md) group the remaining gaps into questions with evidence. |
| 4 | [E provenance](29-private-provenance.md) traces reviewed sources, first linkage and unknowns. |
| 5 | [G timeline](31-history-timeline.md) and [H coin control](32-privacy-coin-control.md) explain the same history and a proposed combination. |

## Delivery checks for all eight plans

- Keep decisions in the Rust core. Test CLI and [daemon](../reference/daemon.md)
  parity, desktop scenes in English and German, keyboard and privacy modes,
  and applicable [AI](../reference/ai.md) and [MCP](../reference/mcp.md)
  projections. Desktop owns local file selection. No agent filesystem access.
- Follow [privacy and security](../reference/privacy-and-security.md). Use
  disposable data and socket guards. Check that secret markers, files, paths
  and private claims stay out of disallowed results and diagnostics. Revoke
  temporary handles on cancellation, lock, book switch and expiry.
- For durable changes cover [compatibility](../reference/database-compatibility.md),
  encrypted and plain reopen, rollback, reset, partitions, stale input and
  prior filed results. Preserve report blockers and exact quantities.
- Each focused PR updates owning references, agent guidance when affected,
  and the backlog. Follow [verification and review](../../CONTRIBUTING.md#verification-and-review)
  including mutation coverage and the gate before push.
