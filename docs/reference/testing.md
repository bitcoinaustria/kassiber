# Testing

Kassiber's default gate stays fast and hermetic, while issue #312 adds opt-in
real-node lanes for proving wallet sync and demo books against disposable
regtest infrastructure.

## Dev Environment

The repository root is one Cargo workspace: the backend crates under
`crates/` and the tax engine under `tax-engine/core`, with one `Cargo.lock`
and one `target/`. The desktop app (`crates/kassiber-desktop`) and assistant
worker (`crates/oi-worker`) each have a separate workspace and lockfile.
The AI crate builds the worker offline. Fetch its locked dependencies on
first setup and after its lockfile changes. `rust-toolchain.toml` pins one Rust release
for every crate, the desktop app's included. rustup selects it inside the
checkout; with mise, run cargo as `mise exec rust@<pinned release> -- cargo …`.
`./scripts/bootstrap-dev-env.sh` installs that release through rustup, checks
the C toolchain, and reports whether a `python3` 3.11 or newer is there for the regtest harness (standard
library only); it sets up no Python environment.
The quality gate refuses any other `rustc`, and CI and release workflows
install the pin through `.github/actions/setup-rust`. The storage crate builds
SQLCipher from source (with a vendored OpenSSL outside macOS), so no SQLite,
SQLCipher, or OpenSSL system package is needed, only a C compiler.

```bash
scripts/fetch-test-data.sh
cargo fetch --locked --target host-tuple --manifest-path crates/oi-worker/Cargo.toml
cargo test --locked --manifest-path crates/oi-worker/Cargo.toml
cargo test --workspace --features kassiber-journals/test-harness --locked
cargo test -p kassiber --features test-harness --locked
cargo test -p kassiber-wallets --features test-harness --locked --test freshness
```

Many tests read [locked test data](#generated-test-data); fetch it once after
checkout and again when `tests/test-data.lock` changes. Run single crates with
`cargo test -p <crate>` while developing. The `kassiber` crate's
`test-harness` feature builds the binary with the test-only hooks its
integration tests need (see [test builds](#test-builds)); a release build
never has them.

Daemon-backed desktop development runs the same binary. Build it with
`cargo build -p kassiber --release`; the desktop's `scripts/run.sh` starts
`KASSIBER_BIN` when it is set, else the checkout's `target/release/kassiber`
(see the [desktop README](../../crates/kassiber-desktop/README.md#run-it)).
Keep tests and exploratory commands on disposable data roots.

## Local Verus proofs

[Verus](https://github.com/verus-lang/verus) checks selected calculations and
decisions for every input satisfying their stated preconditions. Run the proofs
alongside the ledger, custody and report tests. The proofs need no book or fixtures.

On Linux or macOS (x86_64 or arm64), install the pinned Rust toolchain with
rustup as above. The first command downloads the pinned Verus archive from
GitHub, checks its [SHA-256](../../dev/verus/releases.sha256), installs it
under `${XDG_DATA_HOME:-$HOME/.local/share}/kassiber-verus` and runs all suites.
It needs `curl`, `unzip` and either `sha256sum` or `shasum`. For offline setup
pass the downloaded ZIP path after `--install`. The installer extracts the
verified archive into a private staging directory on the destination
filesystem and publishes the complete directory in one rename. After an
interruption, rerun `--install`. Each version and archive digest has its
own installation, shared across worktrees.

```bash
./scripts/verify.sh --install
./scripts/verify.sh
./scripts/verify.sh tax
./scripts/verify.sh custody
./scripts/verify.sh reports
```

Verification runs offline. The local quality gate runs all suites once
Verus is installed for the current operating system and CPU architecture.
It skips proofs if the data directory contains only builds for other platforms.
Running the check directly requires the pinned tool. After a pin change,
rerun `--install`. [Accounting verification in CI](#accounting-verification-in-ci)
installs Verus separately. Packaging and release workflows do not run it.

| Suite | What the proof checks |
| --- | --- |
| [Tax](../../dev/verus/tax.rs) | The first Austrian disposal fee rounds down proportionally without overflow and both fees fit their slices, given positive gross and a first slice within it. The Austrian timestamp cutoff is strict and unreadable instants fail. Elapsed days round toward negative infinity. Gregorian month lengths and leap years agree for years 1–9999 and months 1–12. |
| [Tax lots](../../dev/verus/lots.rs) | Given positive original quantities and a valid time bound, FIFO finds the first available lot or exhausts the eligible prefix. Reservation, fragment consumption and write-back preserve prior consumption plus the next fragment plus the remainder, and leave other slots unchanged. A wallet portion keeps its lot id and total quantity when moved to the same lot at the destination. |
| [Cost basis](../../dev/verus/basis.rs) | Wallet debits, credits and disposed basis balance over arbitrary transfers when operations are exact. The invariant accounts separately for rounding and the write-off on emptying a wallet. Austrian routing rejects ambiguous unmarked disposals. Only Neu lots of the same pool qualify for sync. Proportional additions, average and disposal deductions use the specified order of decimal operations. A customer refund leaves the pool at its sale's unit value or, if the pool holds less, takes what is left. If the operations are exact and the fuzzy comparison agrees with exact order, this never makes the pool's cost negative. |
| [Custody](../../dev/verus/custody.rs) | The fee-inclusive withdrawal ceiling is the largest whole msat within 1% and 100,000 sat. Each step of a reviewed shared payment consumes as much payment as fits and emits contiguous ranges covering the sender's residual exactly once. The slice must be positive with nonnegative start, the remaining payment a nonnegative signed 64-bit amount and their start-plus-payment sum representable in `i128`. |
| [Custody FIFO](../../dev/verus/fifo.rs) | For finite lists of nonnegative capacities and a nonnegative request, both cursors advance over the same contiguous interval. Each nonempty step exhausts the request or a bucket. Skips, including zero buckets, preserve the position. Accepted requests terminate exactly at the requested amount. |
| [Tax eligibility](../../dev/verus/eligibility.rs) | Suspended residuals and tied claims stay ineligible. Direct holds, pool barriers, blocked source and target anchors, inbound receipts, fee-only rows and held transfer legs have separate guards. A distinct event at the barrier timestamp cannot use the same-event exception. An ordinary unmatched outbound can still be `external_presumed` under existing policy. |
| [Reports](../../dev/verus/reports.rs) | Strict admission requires a valid network and country, applicable Austrian checks, no component, quantity or collateral blockers, and current journals. The draft result cannot grant strict admission. Separate checks cover freshness including incomplete Silent Payments scans, the snapshot ready flag and the year handoff quarantine cutoff. |

The [assembler](../../dev/verus/assemble.rs) reads the current source on every
run and inserts selected bodies into a temporary crate. Review the
`*_assembly.rs` adapters as part of the proof boundary. They reduce lookups
to input values, map text states to enums and translate unsupported Rust
operations. The FIFO adapter compares both loops and represents BigInt
offsets as mathematical integers. The tax proof trusts Rust's documented
`div_ceil` and `div_euclid` semantics for positive divisors.

Lot quantities assume integer msat in the exact Decimal range, where the
13-place comparison distinguishes adjacent units. For fiat, arithmetic
operations are opaque functions. The proofs check their composition and
give conditional identities for exact arithmetic. They do not bound RP2
rounding drift. Callers establishing preconditions, classification of raw
evidence, SQL results, export routing, serialization and legal policy still
need review and tests. The snapshot and individual export guards have
different scopes.

Two additional checks can be run separately from the local gate.

- `./dev/verus/production.sh` compares the compiled Rust APIs with an
  independent calculation on synthetic books. It also checks FIFO interval
  intersections, quantities above `u128`, repeated transfers with fees,
  Austrian rounding and disputed claims. One scenario follows a change
  in reviewed custody through projection, request construction and the
  schema-2 ledger, then checks the result after undoing the change.
- `./dev/verus/test.sh` injects mistakes into disposable source copies and
  requires specific proof failures or source mismatch errors. Run it after
  changing the harness or proofs.

If a source boundary moves, review the extraction with the implementation.
For a failed proof, check the contract and the Rust change before changing
either. When updating Rust, choose a matching Verus release
and review the version in the script and the archive digests together.

### Generated accounting histories

The [local runner](../../dev/verus/production.sh) needs the pinned Rust
toolchain and the locked Cargo dependencies in the local cache. It builds
optimized libraries offline. It needs no Verus installation or stored book.

```bash
./dev/verus/production.sh                   # 100 seeds, 1,500 books
./dev/verus/production.sh 10000             # 150,000 books
./dev/verus/production.sh 1 437             # replay seed 437
./dev/verus/production.sh --extended 1 437  # replay the longer history
```

Each seed exercises FIFO, LIFO, HIFO and LOFO in three settings, with a
global pool, separate wallets and the US transition from global to wallet
accounting. Three more books cover global and per-wallet moving averages
and separate Austrian Neu pools. The [reference calculation](../../dev/verus/histories.rs)
sorts individual units carrying their acquisition ids. Each book uses one
unit size from 1 msat to 1 BTC. An exact rational share of pool basis moves
with the principal. Fees consume units first. The comparison checks the
sequence of fragments, acquisition and event ids, holding period classification,
quantities, proceeds, basis, gains and remaining wallet holdings. Global
and Austrian books sell all remaining units to expose their basis.

Quantities, proceeds and lot costs must match exactly. For these bounded
examples the comparison allows an absolute difference of at most 10⁻²²
fiat units in average costs and derived gains to accommodate RP2 rounding.
This is a test threshold, not a general error bound. Failures print a replay
command. Check the generated inputs, reference assumptions and engine
output before treating a difference as a product defect.

### Accounting verification in CI

The [accounting workflow](../../.github/workflows/accounting-verification.yml)
uses synthetic inputs and runs independently of packaging and releases.

- On a `ci-full` pull request, the required check runs the proofs and compares
  1,500 books using fixed seeds 0–99. Fast `ci` and pushes to `main` skip it.
- Every Sunday at 05:23 UTC on `main`, and when started manually from the
  Actions tab, the workflow runs the proofs, compares 1,500,000 books, adds
  15,000 extended books and runs the mutation checks. Extended books have
  110 generated operations instead of 22, before any closing sales.

Each long run starts at its GitHub run number multiplied by 100,000. It uses
100,000 consecutive seeds and extends the first 1,000. Re-running a failed
workflow keeps the same range. The run summary records the first seed and
any failing history's replay command. Run that command locally at the
tested commit to reproduce the comparison.

## Tax engine backends

There is one tax engine, `tax-engine/core` (see the [tax engine](tax-engine.md)).
Until [plan 22](../plan/22-python-removal.md) removed Python, tests could
rerun every tax calculation against a frozen RP2 oracle (`tests/tax_oracle/`
and the `KASSIBER_TEST_TAX_ENGINE` shadow and census modes). The oracle and
those modes are gone. What they certified stays as frozen goldens in
`tax-engine/core/tests/data/`, which the engine's tests read:

| Golden | Test | Holds |
| --- | --- | --- |
| `generic_fixtures.json`, `at_fixtures.json` | `engine_fixtures.rs` | engine requests and RP2's response for each, and Austrian adapter runs with RP2's result per step |
| `us_fixtures.json` | `us_fixtures.rs` | RP2's US plugin results under the universal and per-wallet scopes |
| `ledger_fixtures.json` | `ledger_fixtures.rs` | the projection goldens below |

Their generators were Python and went with it; a deliberate change follows
[changing a frozen golden](#changing-a-frozen-golden).

### Projection goldens

`tax-engine/core/tests/data/ledger_fixtures.json` stores one case per line:
a profile and finalized projection (`inputs`), the oracle's outcome on RP2
(`oracle`), the outcome production must give (`expected`), the engine
request production's builder made of the inputs (`request`, `null` when the
builder failed), and the engine's response to it (`response`, `null` only
where `request` is). `expected` equals `oracle` except where
`listed_difference` names one: `LD-4` (RP2 error classes), `LD-3` (RP2's
configuration prefix too), or `LD-5`: the case has the one shape `invariant`
names, which a finalized projection cannot have, and `expected` is the
builder's refusal. The cases are named shapes, one LD-5 case per such shape,
and seeded generic and Austrian books, some with non-default holding periods
or Austrian methods.

For wallet-local Austrian disposal regimes, the historical projection outcome
(`expected`) records the pre-change renderer. The current engine contract
is `response`, which the ledger replay test can rewrite with
`KASSIBER_GOLDEN_WRITE=1` outside CI.

The generator certified every case before writing it, at the last commit
with the Python reference (`archive/python-backend`). `ledger_fixtures.rs`
checks that every stored request deserializes into the typed request and
serializes back to the same document, that the ledger operation reproduces
every stored response, and that unknown or missing fields and other schema
versions are refused.

### Stage comparison

The field-by-field comparison of the engine's `prepare` stages with the
oracle's intermediates was a pytest module and went with Python. The
`prepare` operation has no production caller; `ledger_fixtures.rs` no longer
checks it.

### Mutation checks

A mutation catalog names, for each rule a test pins, one edit that breaks the
rule and the tests that must then fail. Catalogs are JSON lists beside the
code they edit (`crates/*/scripts/*mutations*.json`,
`tax-engine/scripts/mutations.json`); every entry has exactly `id`, `file`,
`find` (which must occur once in `file`), `replace`, `expect_failing` (cargo
test filters) and `rule`. Every catalog belongs to a suite in
`crates/mutation-check/catalogs.json`, which says how its cargo tests run:
packages, features, targets and environment. The runner validates or runs
them:

```bash
cargo run -p kassiber-mutation-check -- check            # every entry applies, every catalog has a suite
cargo run -p kassiber-mutation-check -- list             # suites and entry counts
cargo run -p kassiber-mutation-check -- run SUITE [--only ID ...] [--keep]
```

`run` copies the working tree, plus the fetched test data the lock pins, to
`target/mutation-scratch/<suite>`, runs each named test there once
unmutated, then applies one edit at a time and fails if the mutated tree does
not build, a named test still passes, or a filter selects no test. Every
suite builds into the one shared `target/scratch-build`. The worktree is never
written. Full runs are too slow for CI; run a suite when its catalog or the
code it edits changes, and after regenerating a golden its tests read. CI and
the quality gate run `check`.

Every killer must name a Rust test. When a test is deleted, the entries it
was the only killer of go with it; a test that moves keeps its entries by
renaming the filter.

## Product subprocesses

The nightly replay of the roughly 24,000 sessions recorded where Rust and
Python agreed ([plan 22](../plan/22-python-removal.md#session-replay)) was
retired in December 2026: it had been red for weeks without anyone acting on
it, and every intended change to a read or envelope broke it. The money
figures it pinned stay covered by the frozen tax, ledger and report goldens
and the in-tree routing-port and black-box goldens below. New coverage goes
into focused Rust tests.

The in-tree goldens carry the current version. A version bump rewrites the
black-box transcripts (`KASSIBER_BLESS=1`) and the routing-port goldens
(`KASSIBER_GOLDEN_WRITE=1`), but first replace the stored BDK record
fingerprints (`record_fingerprints`, which hash `1:<version>`) in the
routing-port goldens with the new version's values. Between sessions the
routing-port replay restores generated identities to their recorded values,
so a stale fingerprint turns the next sync's record reuse into a refetch;
write mode would then bless that wrong behavior. Check that the rewritten
goldens differ only in the version and those fingerprints.

The dataset job fixture (`analysis_ops_fixture`) cancels a job before its
worker begins: under `test-harness` the job runtime holds workers until the
fixture's cancel is in (`Runtime::hold_workers`), instead of racing the
worker thread.

### Test builds

Test-only behaviour is compiled in only behind features: `kassiber`'s
`test-harness`, and the `test-hooks`, `test-harness`, `test-observer`,
`test-kinds` and `test-version` features of the crates it enables. A release build reads none
of the switches below except `KASSIBER_TEST_NO_EGRESS`, which it refuses. `scripts/check-no-test-tape.sh`
checks that a product build of the binary carries none of the tape, SQLite
seed, test clock and reported-version hooks.

- `KASSIBER_TEST_NO_EGRESS` arms the egress observer, which refuses
  non-loopback connections (`strict` also refuses loopback). A build without
  the observer exits 78 when the variable is set instead of running
  unguarded, so a test must leave it unset when it starts a release binary.
- `KASSIBER_TEST_NET_TAPE=record:<file>`, `replay:<file>` or
  `replay-strict:<file>` records a process's connections as a plaintext tape
  or serves them from one without opening a socket (`crates/net/src/tape.rs`).
  New recordings carry a wire-version header. Recording and replay both use
  separate HTTP connections and serial wallet waves so the recorded request
  order is reproducible. Unversioned tapes retain their historical wire format.
  A strict replay notes every request the recording never answered in
  `<file>.misses`.
- `KASSIBER_TEST_SQLITE_SEED` seeds SQLite's id generator, so random row ids
  are reproducible. Nothing sets it since the session replay was retired.
- `KASSIBER_RUST_TEST_VERSION` (a release version such as `0.22.78`) is the
  version the binary reports in place of its package version, so recorded
  goldens replay unchanged across version bumps; a
  malformed value exits 78 before any work. It is `kassiber-store`'s
  `test-version` feature (`crates/store/src/version.rs`, the one accessor
  for the version), which `kassiber`'s and `kassiber-reports`' `test-harness`
  enable; a release build reports its package version only.
- `KASSIBER_RUST_TEST_UNSTAMPED_REPORTS=1` replays the AI export recordings
  made before reports carried version and commit labels or a check code. Their file sizes and snapshot
  digests stay reproducible. Only `kassiber-reports/test-harness` reads it.
- `KASSIBER_RUST_TEST_OWNER_ROOT` gives book ownership an isolated namespace
  in an existing disposable directory, for tests that migrate or encrypt
  books. Production ownership uses the stable account-home namespace,
  independently of `HOME` and XDG settings.
- `KASSIBER_RUST_TEST_FAKE_STORE` selects the in-memory store, and
  `KASSIBER_RUST_TEST_PROBE=1` prints the parsed command path and exits 0
  when the binary implements the command or 3 when it does not.

The guarded wallet fixtures (`cargo build -p kassiber-wallets --example
sync_fixture --features test-harness --offline --locked`, and
`freshness_fixture`, `freshness_sync_fixture`, `graph_fixture` and the
others the quality gate builds) drive services directly.

### Black-box goldens

`crates/kassiber/tests/black_box.rs` (feature `test-harness`) drives the
harness binary on Rust-seeded disposable books and compares each test's
transcript (argv, exit, stdout/stderr, daemon replies, changed book rows,
exported files) with its golden under `tests/black_box/golden/`. These tests
hold the mutation kills the Python parity modules used to hold, and keep
those modules' test names. Generated uuid4s, wall-clock readings and
per-process handles are masked. Large outputs keep their head and a digest
of every byte, and the whole transcript is written beside the test binary
when a comparison fails. `KASSIBER_BLESS=1` rewrites the goldens; review the
diff. Children get their XDG roots, offline/agent/update files, owner
namespace and state root inside the sandbox, never `HOME`. Test builds accept
`KASSIBER_RUST_TEST_ENTROPY_CLOCK=frozen`, which stops the Privacy Mirror's
entropy time budget from depending on machine load.

### Frozen routing replays

`cargo test -p kassiber --features test-harness --test routing_ports` holds
the Rust replacements for the pytest parity modules whose tests were the only
killers of `crates/wallets/scripts/routing_mutations.json` entries (plan 22,
D1 option 3). Each test is named after the pytest test it replaces and
replays the `kassiber` processes that test started, from a golden under
`crates/kassiber/tests/routing_ports/goldens/` recorded once where Rust and
the Python reference agreed. A session lists:

- `setup`: what brings the state from the previous session's end to this
  one's start (books as row patches against the current-schema manifest or
  the last state, other files whole);
- `args`, `env`, `cwd`, `stdin` and `tape`: the inputs; the tape is
  `kassiber-net`'s test-observer tape of the fake servers' replies (stdin
  chunks also wait for the reply to the previous request);
- `expect`: exit status, stdout, stderr, and every row and file the process
  changed under its roots.

Paths are templated (`{tmp}`, `{repo}`). Generated uuids and 32-digit hex
ids compare by order of first appearance and are restored to the recorded
values after each session, so later sessions and orderings by id see the
recorded state; ISO timestamps inside the run's window compare as `<now>`;
wall-clock `elapsed_ms` is 0. Values over 16 KiB, and table changes of more
than 2,000 rows, compare by length or count and an FNV-1a 64 digest. A test
may mask further clock-derived numbers (`age_seconds`). Output keyed by the
calendar day is pinned instead: `replay_pinned` sets a test-build clock seam
to the recorded day (`KASSIBER_RUST_TEST_CLN_SNAPSHOT_TIME` for Core
Lightning balance snapshots), which product builds never read, so the day
and the hashes over it compare exactly. A client whose request order varies
between runs is answered by a loopback JSON-RPC server built from the tape
(`replay_served`, `kassiber-net`'s `FakeJsonRpc`) instead of the byte tape.
That server binds a free port; the session's inputs name it in place of the
recorded `127.0.0.1:<port>`, and its outputs are mapped back before they are
compared.

The replays run on strict tapes (`KASSIBER_TEST_NET_TAPE=replay-strict:`):
a request no recording began with, a connect with no recording left, or a
connection writing past its recording's bytes is noted in
`<tape>.misses`, and any note fails the replay even when the product
swallows the failed request. A daemon session sends each stdin chunk once
the output reached what the recording had seen, or once every earlier
request has its final reply.

After a reviewed behaviour change, `KASSIBER_GOLDEN_WRITE=1` rewrites what
differs in the `expect` blocks from the current binary instead of comparing;
it refuses to run under `CI`. Values that compare equal, unchanged output
lines, recorded identities, `recorded_us` and every other byte of the file
stay as recorded, and a value it cannot rewrite in the file's layout is
refused. Diff the goldens and explain every change; tax numbers,
stored data and exports need the owner's sign-off.

## Tiers

| Tier | Command | Docker | Purpose |
| --- | --- | --- | --- |
| FAST | `./scripts/integration-harness.sh fast` | no | Serves recorded regtest tapes (a baseline watch-only tape and an edge-case tape: multi-address wallet, immature vs. mature coinbase, dust, RBF-replaced conflict pair, same-wallet self-spend, mempool-pending receipt) from a strict loopback Core RPC fake to the Rust binary's CLI (`tests/integration/test_regtest_tape_cli.py`), through sync, journals, reports and the CSV/XLSX/PDF exports, and compares them, the exchange lifecycle and the same-time lot order with [frozen goldens](#frozen-goldens). It also checks the signed, paginated Coinbase import against a loopback fixture, the harness's own helpers, and that every harness module imports with the standard library alone (`tests/integration/test_product_free.py`). |
| SLOW | `./scripts/integration-harness.sh bitcoin-core` | yes, unless reusing a node | Starts or reuses the regtest Compose stack (Bitcoin Core, Elements, Bitcoin Fulcrum, plus local mempool/esplora-compatible loopback endpoints), creates real wallets and transactions (including coinbase maturity and a watched receive), drives the Core RPC sync/pricing/journal/report/export smoke, and compares a real Fulcrum/Electrum address-wallet sync against Core RPC for receipt, spend, incremental, and no-op sync parity. |
| CHAIN OBSERVERS | `./scripts/integration-harness.sh chain-observers [all\|bitcoin\|liquid]` | yes, unless reusing nodes | Extends the same disposable Compose stack with an independent Core/Elements truth oracle. It records bounded mode-0600 manifests for descriptor/address families, receive/change and gap ownership, mempool/confirmation/RBF/reorg/restart transitions, Bitcoin and Liquid UTXOs, policy/issued-asset values, and protocol endpoint heights, then holds the Rust binary's BDK and LWK observers to the nodes' own unspent outputs. |
| DEMO | `./scripts/integration-harness.sh demo-full` | yes, unless reusing a node | Builds the checked-in `full-accounting-v1` scenario: thirteen Kassiber wallets of an organization (the `Regtest Demo` book) including 24–72-address Bitcoin wallets, legacy/nested-SegWit/bech32/taproot rotation targets, a Silent Payments wallet, a mining wallet, and descriptor-backed Liquid wallets synced from real `elementsd` transactions through the local Liquid Electrum endpoint; 111 calendar-month cycles from September 2017 through November 2026 (every month of 2025 and 2026 has confirmed activity), each month's events spread over its days in working hours and mined one per block, of EUR-denominated receipts (each wallet's from its own payer: exchange purchases into treasury, customers into merchant and spending; cold storage takes none), payments, payroll, rent, cloud, and other expenses converted through the bundled Kraken BTC/EUR rate for each cycle, or its labelled synthetic continuation after the bundled history ends; a deterministic jittered clock with quiet and doubled activity months; era-sensitive fees, rare heavy-tail receipts, 2–3 outbound payments in busy regimes, five external counterparty clusters, recurring threshold-driven working-capital refills, merchant and spending sweeps to treasury and cold-reserve allocations that keep the hot wallets small, near-full Bitcoin rotations with an explicit bounded legacy reserve where required, a real Liquid treasury migration with a delayed-receipt catch-up sweep, four policy-selected UTXO consolidation windows, a 2026 cold-storage purchase, treasury exchange sale (so 2024–2026 each report realized gains), cold-to-treasury top-up and second BTC-to-L-BTC chain swap, and assertions that deprecated wallets retain at most one fee-reserve UTXO; 2021–22 pool payouts that the retired mining rig consolidates and moves to cold storage in 2026, L-BTC customer receipts and supplier payments every other month from Liquid's 2018 launch on, payments to a fresh counterparty address each time, payers (customers, the exchange) holding many varied coins so receipts combine several inputs, exchange receipts batched with other customers' withdrawals, scheduled batched/dust/PayJoin/RBF edge cases, closed and still-open collateralized loans, ownership-derived fan-out self-transfer matching, a mempool-pending receipt, local Bitcoin/Liquid Electrum and mempool-compatible backend rows, swap/peg bridge pairs, journals, reports, and transaction exports. The persistent `demo-up` variant also starts the Core Lightning and BTCPay overlays by default, seeding merchant Lightning, BTCPay connections, paid BTCPay invoice/payment-request examples, and reviewed commercial reconciliation unless explicitly disabled. |
| SILENT PAYMENTS | `./scripts/integration-harness.sh silent-payments` | yes | Starts the regtest Compose stack with the `silent-payments` profile, which builds/runs Sparrow Frigate against Bitcoin Core v30 and Fulcrum, waits until Frigate advertises `silent_payments: [0]` through `server.features`, then runs `tests/integration/test_live_silent_payments.py`: a Frigate backend with Silent Payments, a watch-only silent-payment wallet whose sync must import a real Core transaction exactly as Core reports it, and the CLI's refusals of spending material, a plain Electrum backend and a world-readable scan file. Override the cold-start wait with `KASSIBER_REGTEST_FRIGATE_WAIT_SECONDS` if the local Frigate index is slow. |
| BOLTZ | `./scripts/integration-harness.sh boltz-liquid` | yes, upstream Boltz stack | Starts or reuses Boltz's official [`BoltzExchange/regtest`](https://github.com/BoltzExchange/regtest) Docker environment, probes the local Boltz API for Liquid-capable submarine, reverse, and BTC -> L-BTC chain-swap pairs, executes a Liquid on-chain payment plus an L-BTC -> BTC Lightning submarine swap, imports the paid invoice through the Rust binary's own LND adapter (a real `lnd` backend and wallet sync against a loopback LND REST fake that serves exactly that invoice and requires the macaroon header), records the Liquid policy-asset id and Elements regtest scope, and explicitly reviews the resulting strong provider-hash candidate while the plain Liquid payment stays unpaired. An outbound submarine lockup has no owned claim witness, so provider metadata plus a native invoice is intentionally not called exact. Optional `KASSIBER_BOLTZ_V2_EVIDENCE=/path/to/evidence.json` adds real Boltz wallet/client/provider v2 chain/reverse/refund evidence rows. Exact `provider_swap_id` assertions require a unique 1:1 provider key, canonical send/receive route txids, explicit chain/network scope and Liquid consensus asset id, plus integer-msat principals covering both complete rows; incomplete evidence must stay strong/manual. |
| BTCPAY | `./scripts/integration-harness.sh btcpay` | yes | Starts the standard Bitcoin regtest stack plus a BTCPay overlay (Postgres, NBXplorer, BTCPay Server) wired to the same disposable `bitcoind`, creates a first admin user, creates or reuses a test store, generates a BTC on-chain store wallet, creates and pays a realistic invoice mix from the regtest Core wallet, confirms it, syncs BTCPay wallet history into a temporary Kassiber book, syncs invoice provenance, and writes a local seed JSON containing the store id, disposable API key, invoice ids, scenarios, and payment txids. |
| COINJOIN STORY | `./scripts/integration-harness.sh coinjoin-story` | yes | Runs the [coinjoin proof-of-funds story](#coinjoin-proof-of-funds-story) on one regtest chain with a separate book for each scenario and backend. The owner answers through the review tools. All nine scenarios must meet their targets on both Core RPC and Fulcrum. |
| BTCPAY-BARK | `./scripts/integration-harness.sh btcpay-bark` | yes | Brings up a regtest Ark server and BTCPay with the Bark plugin in its own Compose project, drives every wallet-history row kind, records the Greenfield answers to a scratch directory, and tears the stack down. Needs the plugin package in `$KASSIBER_BARK_PLUGIN_CACHE`. |
| LIGHTNING | `./scripts/integration-harness.sh lightning-business` | yes, Kassiber stack + CLN/LND overlay | Starts the existing regtest Compose stack plus `dev/regtest/compose.lightning.yml` with four pinned Core Lightning nodes and one LND backup merchant node. A seeded sim-ln-inspired business plan drives mainchain top-ups/withdrawals, merchant invoices, supplier payments, routed forwarding activity, LND backup receipts/outbound payments, an expired quote, and an intentionally failed oversized payment, opens private CLN merchant -> LND backup and LND backup -> CLN router channels, then verifies Kassiber through `wallets sync`, `ui.connections.node.snapshot` for both node implementations, `reports lightning-profitability`, and `export-lightning-profitability-csv`. |

The slow lane is opt-in with `KASSIBER_INTEGRATION=1`; normal unit gates do not
start Docker. To reuse an existing regtest node instead of Compose, set an
explicit Core URL and matching disposable RPC credentials:

```bash
export KASSIBER_REGTEST_CORE_URL=http://127.0.0.1:18443
export KASSIBER_REGTEST_RPC_USER=kassiber
export KASSIBER_REGTEST_RPC_PASSWORD=...
./scripts/integration-harness.sh bitcoin-core
# Or run only the Fulcrum/Electrum parity slice:
./scripts/integration-harness.sh bitcoin-electrum
# Or the network questions and holdings checks against Core, Fulcrum and
# the Esplora shim (tests/integration/test_live_backend_checks.py):
./scripts/integration-harness.sh backend-checks
```

### Runtime selection

Every lane starts the product through `tests/integration/cli.py`, on the
Rust binary `KASSIBER_RUST_BIN` names (default `target/release/kassiber`):
the harness exports it as `KASSIBER_TEST_CLI` and refuses to start without
it. There is no Python runtime or shadow mode any more. The harness, its
scenario, seeding and probe helpers and every lane's `unittest` modules are
standard-library Python run with `python3 -I` (3.11 or newer), with no uv,
no virtual environment and no `import kassiber`
([plan 22](../plan/22-python-removal.md), D2); a lane runs its modules as
`py -m unittest tests.integration.<module>`, the harness's wrapper that puts
the checkout on `sys.path`. By hand, the same is

```bash
python3 -I -c 'import runpy, sys; sys.path.insert(0, sys.argv.pop(1)); runpy.run_module(sys.argv.pop(1), run_name="__main__", alter_sys=True)' \
  "$PWD" unittest tests.integration.test_regtest_tape_cli -v
```

with `KASSIBER_RUST_BIN` set. The helpers read the plaintext demo books with
`sqlite3` and edit them only where a fixture must (demo rate-cache cleanup,
Lightning backdating) through `tests/integration/book.py`; exchange fixture
pricing goes through the daemon's `ui.transactions.metadata.update`.
`tests/integration/test_product_free.py` fails on any harness module that
imports the product, a third-party package or a test module outside
`tests/integration/` and `dev/regtest/`.

```bash
cargo build -p kassiber --release
./scripts/integration-harness.sh demo-full
```

Every lane also points `KASSIBER_OFFLINE_PREFERENCE_FILE`, the agent-access
and update files at `target/integration-harness/preferences/` unless they are
already set: the product otherwise reads the account's default state root
even with `--data-root`.

### Frozen goldens

`tests/integration/test_regtest_tape_cli.py`,
`tests/integration/test_regtest_exchange_cases.py` and
`tests/integration/test_lot_order_determinism.py` once compared the Python
and the Rust runtime step by step. The Python half is frozen in
`tests/integration/goldens/` ([plan 22](../plan/22-python-removal.md), D5),
recorded from the Python reference before its removal, and the Rust binary
must match it: envelopes and every table of the store's schema manifest,
with fresh identities, clocks, scratch paths, the per-run fixture URL and
the product version masked, and export artifacts checked for validity only because they follow
the [shared report design](report-design.md). The tape test runs everything
after sync on a frozen Python-synced book, so it compares identities and
their order strictly; balance history gets a fixed `--end`, since a record
cannot follow a series that runs up to now. The exchange lifecycle creates
its rows in each run, so steps whose order or digests follow random row
identities are compared identity-blind. The lot-order test processes a
frozen Python-imported book and must book Python's journals byte for byte.

After a reviewed behaviour change, `KASSIBER_RECORD_GOLDENS=1` rewrites the
goldens from the binary under test instead of comparing. Diff them and
explain every change; tax numbers, stored data and exports need the owner's
sign-off.

The journal semantics version and the migration audit rows are compared on
purpose, so raising `JOURNAL_CALCULATION_SEMANTICS_VERSION` or adding a
migration marker changes these goldens too. Pull-request CI does not run
this lane; run `./scripts/integration-harness.sh fast` with such a change.

## Pull-request CI

Pull requests run CI only on request, not on every push, through one of two
labels on the pull request's head at that moment:

- `ci` is the fast lane: `ci.yml`'s Rust crates, tooling and Linux desktop
  jobs.
- `ci-full` adds [accounting verification](#accounting-verification-in-ci),
  the chain-observer harness, the macOS and
  Windows desktop builds, and `credential-platforms.yml`,
  `linux-packaging.yml` and `prerelease-binaries.yml` (each within its path
  filter). The Windows credential job also tests write-through file creation,
  collision handling, cleanup and replacement using the native filesystem.
  The macOS and Windows jobs run the local assistant calculation tests
  with a scripted loopback provider and each platform's worker sandbox.
  To check a built package locally, set `KASSIBER_PACKAGED_CLI` to the
  product executable (on macOS, the CLI beside `kassiber-oi` inside the app)
  and run `cargo test --locked -p kassiber-net --features test-support --test packaged_assistant -- --ignored`.
  This uses a temporary book and a loopback provider.

The run takes the label off again, so adding it once more requests the next
run, for example after new commits: `gh pr edit <number> --add-label ci` (or
`ci-full`). Request a run before merging; a pull request nobody labeled has
no checks for its head. Another label starts a run whose jobs skip and whose
`required` fails with "CI was not requested for this head" (a skipped
`required` would read as passing), even on a head an earlier requested run
passed; add a CI label again then. Pushes to `main` run the full lane of
`ci.yml` except the PR accounting job. `.github/workflows/integration.yml`
runs the fast replay lane nightly on `main` (or on demand for any branch with
`gh workflow run integration.yml --ref <branch> -f lane=fast`).
Every workflow runs on GitHub-hosted runners.

The required PR workflow (`.github/workflows/ci.yml`) runs independent jobs
that each fetch only the locked test data they read (`--only` / `--exclude`):

1. `Rust crates` fetches the locked data, checks
   formatting (`cargo fmt --all --check`) and clippy lints (warnings fail),
   runs fast structural checks first (`kassiber-mutation-check -- check`,
   `scripts/check-cli-archive.sh`, `scripts/check-ledger-features.sh`), runs
   the workspace tests with `kassiber-journals/test-harness`, checks that a
   product build of the binary carries no test tape
   (`scripts/check-no-test-tape.sh`), runs the `test-observer`-gated
   `kassiber-net` targets (`--lib --test startup`), and lints and tests the
   `kassiber` binary's `test-harness` build, which the
   [Rust shell](rust-shell.md#tests) supervisor-protocol tests need.
   It also builds and validates a fresh, empty [SDK project](extensions.md#write-an-extension)
   for `wasm32-unknown-unknown`. The default local gate needs only the native Rust target.
   The repository contracts (workflow pins, versions) are the
   `kassiber-repo-checks` tests inside the workspace run.
2. `Desktop app` fetches only `crates/envelope/tests/data` and runs the desktop
   crate's format, clippy and unit-test checks
   (`crates/kassiber-desktop/packaging/ci/rune-checks.sh --skip-scenes`) on
   macOS, Linux and Windows.
3. `Tooling scripts` runs the standard-library tests of the packaging,
   publishing and harness scripts (`tests/tooling/`, `python3 -I`) and the
   product-free check that keeps every Python module in the tree off the
   removed Python product. `linux-packaging.yml` runs the Debian, RPM and
   channel-renderer suites (`tests/test_linux_*.py`, `tests/test_rpm_packaging.py`)
   in their package-tool environments.
4. `Chain observers (Linux Docker)` detects observer-sensitive changes first
   and, when needed, fetches the test data and runs the
   [chain-observer](#dependency-chain-observer-oracle) and
   [chain-analysis](#local-chain-analysis-oracle) regtest lanes.
5. `Accounting verification` runs the short comparison and proofs only on
   `ci-full` pull requests.
6. The stable `required` aggregate succeeds only when every required job
   passes. Platform credential jobs keep their separate credential/packaging
   path filter. `prerelease-binaries.yml` builds the CLI and desktop packages
   (unpublished, `dev` channel) on pull requests that touch Rust, packaging or
   release paths.

The label determines the PR lane for every base branch, including stacked
pull requests.

Starting `ci` by hand (workflow_dispatch, on any branch) runs only the desktop
app checks on the chosen OS (`windows-latest` by default). Use it for the
Windows or macOS desktop checks of work that is tested locally and merged
without the full cloud lane:
`gh workflow run ci.yml --ref <branch> -f desktop_os=windows-latest`.

The macOS and Windows desktop jobs also open Welcome in a native window
at 120% zoom with disposable preferences and egress disabled. They check
the window's reported control insets and title-bar height against the
position of the alpha badge. This covers layout on the hosted desktop.
Button clicks and transitions into full screen still need hands-on testing.

Every job that compiles Rust first installs the toolchain `rust-toolchain.toml`
pins. The accounting job builds only the libraries its offline runner needs.
The other Rust checks restore a Cargo cache of the registry and dependency builds (the
workspace's own crates rebuild after every checkout). Each job keeps its own
key, and only pushes to `main` save, so pull requests restore `main`'s cache.
Release builds take no cache. PR pushes use a concurrency group and cancel
superseded CI; test failures are never broadly retried.

The local `./scripts/quality-gate.sh` first runs the
[Verus proofs](#local-verus-proofs) when installed. It runs the other checks serially: fmt,
clippy, the workspace tests, the mutation catalog `check`, the ledger-features
and CLI-archive checks, the tooling tests, the `test-observer`-gated
`kassiber-net` targets and `kassiber` harness tests, the no-test-tape check,
and the desktop app's checks. Set
`KASSIBER_CUSTODY_REPLAY_DIR` to also replay the
[custody recordings](#custody-recordings). Slow tests and timings are in
[test speed](test-speed.md).

## Dependency chain-observer oracle

Run both independent node scenarios before changing a dependency adapter:

```bash
./scripts/integration-harness.sh chain-observers
```

The optional selector narrows local debugging without changing the shared
Compose stack:

```bash
./scripts/integration-harness.sh chain-observers bitcoin
./scripts/integration-harness.sh chain-observers liquid
```

The lane creates a temporary output root and removes it together with the
per-worktree Compose volumes by default. A normal run also removes any stale
project/volumes left by an earlier keep-mode run before starting, so node truth
always begins on a clean chain. `KASSIBER_REGTEST_KEEP=1` preserves both for
debugging; `KASSIBER_REGTEST_REUSE_CORE=1` reuses already-running loopback
nodes and the existing port/credential environment. Generated
`bitcoin-truth.json` and `liquid-truth.json` files are private run artifacts,
not fixtures: Bitcoin Core and Elements RPC define expected txids, outpoints,
heights, confirmation/replacement relationships, ownership indices, UTXOs and
asset values. Fulcrum/Electrum and the local Esplora-compatible endpoints must
report the same tip, but never define truth themselves.

Bitcoin transitions are full scan, no-op, gap payment/discovery, unconfirmed
and confirmed receipt, unconfirmed spend, RBF replacement and confirmation,
block invalidation, mempool resurrection, reconsideration, process restart,
incremental refresh and final no-op. Wallet-form metadata covers BIP44/49/84/86,
fixed 2-of-2, receive/change, canonical multipath, multi-script logical xpub,
and representative Samourai Deposit/Badbank/Premix/Postmix/Ricochet sources.

Liquid transitions cover ranged confidential receive/change discovery, LBTC
receive/spend, a real issued asset receive/spend, confirmation, invalidation,
resurrection, reconsideration and restart. The manifest records the consensus
policy/issued asset ids, confidential unblinding success and the controlled
wrong-key failure expectation. Capability rows state whether the pinned local
Elements build exposes Taproot or executable ranged multisig rather than
pretending unsupported forms ran.

The oracle is standard-library Python against the nodes' RPC; the lane's
product checks run the Rust binary. For Bitcoin/all selections, the lane
creates a real Core descriptor wallet, funds both low and gap-edge receive
indices, and refreshes its public descriptor through Fulcrum using BDK and
through the local Esplora-compatible service using Kassiber's explicit HTTP
transport. It asserts native Electrum state and per-branch coverage, the HTTP
`http_route_policy` compatibility reason, transaction/UTXO parity, that both
books hold exactly the unspent outputs Core reports for the same descriptors
(after the initial sync and again after the reorg, evictions and
resurrection), no dependency sidecar files, process restart, and byte-stable
immediate no-op native state.
For Liquid/all selections, the lane creates a real Elements descriptor wallet
with private SLIP77 view material and public spending keys, then refreshes it
through local Electrum using LWK and the Esplora-compatible service using
Kassiber's explicit HTTP transport. It asserts opaque native `ForeignStore`
bytes only for Electrum, the HTTP compatibility reason, restart and immediate
no-op stability, confidential LBTC receive/spend and fee normalization,
issued-asset history, transport parity, unspent outputs equal to what Elements
reports for the same keys, confirmation, block invalidation and unconfirmed
resurrection.
Only loopback RPC, Electrum and HTTP targets are accepted. Routing metadata
pins pre-connect compatibility selection for this phase, forbids runtime
fallback, and records that `.onion` endpoints may not connect directly.
The oracle once also drove the Python product's observer store in a
temporary SQLCipher book and the bdkpython/lwk bindings through TLS, SOCKS5h
and authenticating forwarders; those checked the Python side and went with
it ([plan 22](../plan/22-python-removal.md)). The Rust transports' TLS, custom
CA, insecure and SOCKS routing are covered by the `kassiber-net` and
`kassiber-chain` crate tests. Production Esplora routing stays on the
explicit compatibility transport until the SDK exposes enforceable redirect
and proxy controls.

Pull requests and main-branch pushes expose a required
`Chain observers (Linux Docker)` job in `.github/workflows/ci.yml`. It runs the
lane when the observer, sync, store, network or CLI crates, the Cargo
manifests and lock, or the regtest harness change; unrelated changes retain
the same successful check name without starting the Docker stack. It builds
the release `kassiber` binary and runs the harness on the runner's `python3`,
with no uv or Python environment.

The Compose lane generates disposable RPC credentials per run unless you set
them explicitly, passes only the `rpcauth` hash to bitcoind, publishes RPC on
host loopback, and uses Bitcoin Core v30 by default. It also publishes Core's
ZMQ `sequence` feed inside the Compose network for Frigate. The lane uses a
per-worktree Compose project name so parallel runs do
not share containers or volumes. It uses regtest only, no mainnet funds, no user
wallet files, and no production descriptors. The Compose stack publishes only
loopback ports: Core RPC, Elements RPC, the optional Frigate Electrum endpoint,
and the four protocol endpoints used by the UI/backend health and graph paths:

- `core-regtest` -> Bitcoin Core RPC, assigned to the ordinary Bitcoin wallets
  that do not opt into the Fulcrum coverage slice
- Elements Core runs as `elementsd` on `elementsregtest` to provision a local
  Liquid daemon. The demo includes a descriptor-backed Liquid wallet with
  private blinding material stored inside the disposable test book; it receives
  and spends real elementsregtest LBTC, then syncs through the local Liquid
  Electrum service backed by `elementsd`.
- `bitcoin-electrum-regtest` -> the `fulcrum` container's Electrum TCP port
- `bitcoin-frigate-regtest` -> Sparrow Frigate's Electrum TCP port when
  `KASSIBER_REGTEST_COMPOSE_PROFILES=silent-payments` or the
  `silent-payments` lane is used; Frigate proxies ordinary Electrum calls to
  Fulcrum and handles Silent Payments discovery natively
- `bitcoin-mempool-regtest` -> local mempool/esplora-compatible HTTP API and
  the stored default backend, so transaction graph lookups and mempool-backed
  market-price probes use the local graph-capable endpoint instead of public
  infrastructure
- `liquid-electrum-regtest` -> local Liquid Electrum-compatible
  health/scripthash endpoint for the elementsregtest demo rail
- `liquid-mempool-regtest` -> local Liquid mempool/esplora-compatible HTTP
  API for graph lookups on deterministic LBTC demo txids

The HTTP explorer endpoints are host-loopback services and include regtest-only
CORS headers so a host browser can inspect them from a web explorer or local
tooling page. Use the manifest or `demo-up` output for the exact ports; by
default they are:

```text
Bitcoin explorer API: http://127.0.0.1:18544/api
Liquid explorer API:  http://127.0.0.1:18546/api
```

Set `KASSIBER_REGTEST_EXPLORER_CORS_ORIGIN` to a specific origin to narrow the
default `*`, or to an empty value to disable these CORS headers. The services
remain bound to host loopback and must stay regtest-only.

The Compose stack also maps `host.docker.internal` to the Docker host. A
containerized Kassiber process can use a host Ollama instance by seeding the
default local provider with:

```bash
KASSIBER_DEFAULT_AI_BASE_URL=http://host.docker.internal:11434/v1
```

This only affects first-time AI provider seeding; existing books should update
their `ollama` provider row to the host alias explicitly.

## BTCPay Regtest

The dedicated BTCPay proof lane pulls a full BTCPay Server/NBXplorer/Postgres
overlay in addition to the normal Bitcoin regtest stack:

```bash
./scripts/integration-harness.sh btcpay
```

The overlay is defined in `dev/regtest/compose.btcpay.yml`. It reuses the
managed regtest `bitcoind` and generated RPC credentials, runs NBXplorer against
that node, and publishes BTCPay on host loopback. By default the ports are
derived from the regtest base port:

```text
BTCPay Server: http://127.0.0.1:18549
BTCPay NBXplorer: http://127.0.0.1:18550
```

Override them with `KASSIBER_REGTEST_BTCPAY_PORT` and
`KASSIBER_REGTEST_BTCPAY_NBXPLORER_PORT`. The BTCPay image is pinned to the
published stable `btcpayserver/btcpayserver:2.3.9` tag because Docker Hub does
not publish a `latest` tag. Override images with `KASSIBER_REGTEST_BTCPAY_IMAGE`,
`KASSIBER_REGTEST_BTCPAY_NBXPLORER_IMAGE`, and
`KASSIBER_REGTEST_BTCPAY_POSTGRES_IMAGE`.

`dev/regtest/btcpay_permission_probe.py` checks Kassiber's key presets against
one BTCPay version (`up --btcpay 2.4.7`, `probe`, `down`) in its own Compose
project and ports: the server's permission tree, which wallet endpoints each
permission set can read, and what the browser authorize page grants. BTCPay
2.4 needs NBXplorer 2.6; the probe picks it.

`./scripts/integration-harness.sh btcpay-bark` runs the Bark (Ark) plugin
against a regtest Ark server (`dev/regtest/btcpay_bark_stack.py`,
`compose.bark.yml`): bitcoind, an Esplora electrs, captaind with its Core
Lightning, an external Core Lightning node, a counterparty `bark` wallet and
BTCPay 2.4.7 with the plugin mounted, on an internal Docker network with no
internet access. It drives every row kind the plugin's wallet history
produces (receives, board, Ark and Lightning sends, payouts, refresh,
offboards, on-chain sends, an emergency exit) and records the Greenfield
answers. It needs at least 40 GB of available memory and the plugin package
from the BTCPay plugin builder in
`$KASSIBER_BARK_PLUGIN_CACHE/<version>/BTCPayServer.Plugins.Bark.btcpay`
(nothing in the lane downloads it), and takes about 15 minutes.
`tests/fixtures/btcpay_bark/` holds the recordings for plugin 0.13.0, the
pre-0.10 plugin 0.9.6 and that store after upgrading; `tests/test_btcpay_bark.py`
replays them and checks that the booked balance equals the plugin's own.

The seed helper (`python -m dev.regtest.btcpay_seed`) uses the Greenfield API to
create a disposable admin user, store, BTC on-chain payment method, and scoped
API key. In the standalone `btcpay` lane it creates and pays a realistic
BTCPay-origin mix: a direct Greenfield invoice, a duplicate-order adjustment,
a point-of-sale sale, a two-transaction partial payment, a EUR-denominated
checkout invoice, a EUR-denominated payment-request invoice, and a crowdfund pledge. Each
invoice receives a fresh BTCPay on-chain address, is paid from the regtest Core
wallet, confirmed by a mined block, synced through BTCPay wallet history into a
temporary Kassiber book, and reconciled through invoice/payment provenance. The
standalone lane also creates a local commercial document keyed by the BTCPay
payment-request id, runs `btcpay provenance suggest`, reviews the combined
BTCPay-payment-to-wallet-transaction link as income, and checks that the
commercial subledger uses `btcpay_payment` pricing. The seed JSON records the
invoice ids, txids, scenarios, currencies, origin kinds, reviewed link id, and
applied pricing proof so failures can be replayed locally.

The same lane then runs the multi-store Greenfield scenario
(`python -m dev.regtest.btcpay_multistore`) in a second temporary book. It adds
a Pop-up store that shares the first store's wallet, a Café store with its own
hot wallet plus Lightning (an external node string) and LNURL, a real Point of
Sale sale and payment request created through BTCPay's public app routes, and a
Café sale refunded in EUR whose payout is paid on-chain. It issues a read-only
key for all stores and a wallet-history key scoped to the Café, then drives the
CLI: `btcpay key-url`, `btcpay inspect` for both keys, `btcpay setup
--recommended` (both shared stores map onto a watch-only descriptor wallet,
Lightning and LNURL share one Café payment ledger, and the read-only Café
wallet stays provenance-only), `btcpay setup --route …=wallet_source` for the
Café key, `wallets sync --all`, and a refund review against the outbound Café
transaction. It checks that the refund send books its miner fee separately and
that the synced Café store reports fresh data, and fails on any wrong
recommendation, missing payout txid, leaked key material, or unapplied review.
The persistent demo book starts the same BTCPay overlay by default:

```bash
./scripts/integration-harness.sh demo-up
```

That writes the BTCPay URL, store id, and disposable API key into
`demo-manifest.json` (mode `0600`) and configures the demo book with a
`btcpay-regtest` backend plus a `BTCPay Regtest Store` wallet using
`BTC-CHAIN` wallet-history sync. By default it also runs the paid invoice
exercise from the seed helper, so the long-lived demo book includes paid
direct invoices, a payment request, POS/crowdfund provenance, a multi-payment
invoice, duplicate commercial references, wallet-history import, a reviewed
commercial payment-request link, and visible transaction tags
(`btcpay`, `payment-request`, `commercial-income`) on the reconciled
membership-income transaction. Use the dedicated `btcpay` lane when the same
coverage should run in a temporary proof book instead of the persistent demo.
Disable the BTCPay overlay for a lighter persistent demo with:

```bash
KASSIBER_REGTEST_DEMO_BTCPAY=0 ./scripts/integration-harness.sh demo-up
```

Or keep the BTCPay store/UI in the persistent demo but skip paid invoice and
commercial-reconciliation seeding with:

```bash
KASSIBER_REGTEST_DEMO_BTCPAY_INVOICES=0 ./scripts/integration-harness.sh demo-up
```

Set `KASSIBER_REGTEST_KEEP=1` to keep the full Docker Compose project running
for debugging (containers, bound ports, and volumes); otherwise the stack is
removed on exit.
Fresh Compose runs use the scenario manifest's historical timestamp sequence,
starting in September 2017 and covering activity through early November 2026;
the mempool-pending receipt is the newest row. Reused Core
nodes can only move forward from their existing regtest chain tip, so their
calendar dates may drift while preserving the same relative spacing and row
shape.

## Coinjoin proof-of-funds story

The `coinjoin-story` lane is the acceptance test for proof of funds through
coinjoins: one wallet receives payouts from two exchanges, the coins go
through a collaborative transaction, on to a cold wallet, and the cold
wallet deposits everything at a third exchange. The owner needs a complete
source-of-funds report from the purchases to that deposit.

```bash
cargo build -p kassiber --release
./scripts/integration-harness.sh coinjoin-story
# keep the books (for UI work: open <dir>/<backend>/<lane>/data):
KASSIBER_COINJOIN_STORY_OUT=/path/to/books ./scripts/integration-harness.sh coinjoin-story
# fewer lanes:
KASSIBER_COINJOIN_STORY_LANES=whirlpool,gap ./scripts/integration-harness.sh coinjoin-story
```

The lane starts the regtest Compose stack under its own project
(`kassiber-coinjoin-story-<random suffix per run>` unless
`KASSIBER_REGTEST_COMPOSE_PROJECT` names one) and tears it down afterwards.
**Use only a disposable Compose project.** Startup removes existing
containers and volumes for that project with `down -v --remove-orphans`.
Never reuse the name of a running demo or a project with data you need.
`tests/integration/coinjoin_chain.py` builds one chain on Bitcoin Core with
the node's clock moved block by block (`setmocktime`, ten seconds apart).
The builder returns the node to wall time even on failure. Use a dedicated
regtest node. A supplied Core RPC URL requires HTTPS outside loopback.
Every owner transaction states its
outputs and fee, so every expected amount is arithmetic over that module's
constants; the other participants' coins come from the miner wallet, never
from a wallet of the book. Exchange A pays out 1,500,000 sats and exchange B
1,000,000 sats in every lane:

| Lane | Middle part | Owner's answer |
| --- | --- | --- |
| `plain` | pool to cold | none |
| `partial` | 2,000,000 to cold, change stays | none |
| `whirlpool` | Tx0 (50,000 coordinator fee, OP_RETURN, badbank), two mixes, a free remix, postmix and badbank to cold | both mixes' 302-sat residual is a mining-fee share, in one batch |
| `wasabi` | WabiSabi round inside one wallet, standard denominations | the 398-sat residual is a mining-fee share |
| `joinmarket_taker` | equal output to cold, three maker fees, change to cold | 1,500 sats of maker fees, the rest mining fee |
| `joinmarket_maker` | payout A's coin earns a 500-sat maker fee | the 500 is income |
| `payjoin_sent` | BIP 78 payment of 600,000 to a merchant who adds an input | 600,000 was a payment, the rest mining fee |
| `payjoin_received` | BIP 78 receipt of 300,000; the owner adds payout A's coin | the 300,000 is income |
| `gap` | two wallets the book lacks between main and cold | bridge main to cold, the residual is network fees |

`tests/integration/coinjoin_story.py` makes one book per lane and backend,
once on a Bitcoin Core RPC backend and once on the stack's Fulcrum, with
descriptor wallets (receive and change descriptors), through the public CLI
only. Exchanges A, B and C are Strike CSV imports whose withdrawals and
deposit name the on-chain txids, imported before the wallets sync so custody
links them (`exchange_txid_exact`). The owner answers through
`review plan` and `review apply` for shared residuals, the gap review for a
missing wallet and `metadata records kind set` for a receipt. The harness
never creates the purchases or their provenance links by hand.

Both backends must meet every target in every lane. Checks include exact
fees, disposals, income and wallet holdings, no remaining quarantine or
custody block, and exportable graded reports starting from both the cold
wallet withdrawal and the selling exchange credit. The report must reach
both imported purchases and explain the route fees. Amounts attributed to
each grade must sum to the deposit. The owner-declared gap stays visible.
The shared round list includes the balanced remix and reconciles every
owner input, output and classified difference. The disclosure checks cover
other participants’ identifiers, hidden parent outpoints and all four
reveal modes. `today.json` lists deviations, including a failed backend run
when the live test could not collect measurements. A passing run produces `{}`.
`tests/integration/test_coinjoin_story_table.py` checks the targets and
arithmetic without a node.

Use an empty output directory. The harness checks it before starting
Compose. Live runs and replays exclusively create a `.coinjoin-story`
marker in the empty directory before building a chain or copying a book.
If a run stops early, use a fresh directory for the next run.
Each book is kept right after its sync as `synced` beside `data`.
A replay preserves that snapshot so the output can serve as the next input. Later
work replays everything after the sync on copies of those, without Docker
and with `KASSIBER_NO_EGRESS=1`:

```bash
KASSIBER_RUST_BIN=target/release/kassiber python3 -I -c 'import runpy, sys; sys.path.insert(0, sys.argv.pop(1)); runpy.run_module(sys.argv.pop(1), run_name="__main__", alter_sys=True)' \
  "$PWD" tests.integration.coinjoin_story --replay-from /path/to/books --out /path/to/new-run
```

The same module builds and keeps the story against any regtest node named by
`KASSIBER_REGTEST_CORE_URL`, `KASSIBER_REGTEST_RPC_USER`,
`KASSIBER_REGTEST_RPC_PASSWORD` and `KASSIBER_REGTEST_ELECTRUM_URL` when
run with `--out` alone. The story is not on a recorded tape: the tape server
serves one Core wallet and has no recorder or Electrum half, and the books
name up to five wallets per backend.

## Silent Payments Regtest

The `silent-payments` lane exercises the infrastructure boundary for
Sparrow Frigate, not a generic HTTP scanner. Frigate speaks Electrum protocol
extensions (`blockchain.silentpayments.*`) and advertises support through
`server.features`, so the harness starts it in a dedicated Compose profile and
probes that Electrum capability before running Kassiber's SP sync coverage. On
a fresh regtest volume the lane mines a disposable readiness block first, because
the genesis-only tip still looks like initial block download to Fulcrum and keeps
Frigate waiting for sync.

The full demo book also includes a `silent-payment` wallet. Because Kassiber's
current server-assisted SP adapter expects HTTP JSON while Frigate exposes
Electrum JSON-RPC, the demo wallet syncs through the existing `local-index`
mode: the builder creates a real regtest Taproot output, writes a private
scanner JSON file bound to the wallet's descriptor fingerprint, and stores that
path on the Frigate-marked backend. This keeps the accounting fixture honest
without pretending the Frigate Electrum adapter exists yet.

## Boltz Liquid Regtest

The `boltz-liquid` lane is a narrow bridge between Kassiber's demo accounting
path and Boltz's upstream Docker development setup. Boltz documents normal
submarine swaps as chain -> Lightning, reverse swaps as Lightning -> chain,
and chain swaps as chain -> chain, with "chain" including Bitcoin mainchain
and Liquid. Their regtest repository publishes a local API on
`http://127.0.0.1:9001`, WebSocket on `ws://127.0.0.1:9004`, Bitcoin Esplora
on `http://127.0.0.1:4002`, and Elements/Liquid Esplora on
`http://127.0.0.1:4003`.

Run it with an existing checkout:

```bash
git clone https://github.com/BoltzExchange/regtest ~/.cache/kassiber/boltz-regtest
./scripts/integration-harness.sh boltz-liquid
```

Or let the lane clone the upstream repo into the same cache path:

```bash
KASSIBER_BOLTZ_REGTEST_AUTO_CLONE=1 ./scripts/integration-harness.sh boltz-liquid
```

Set `KASSIBER_BOLTZ_REGTEST_REUSE=1` when the Boltz stack is already running,
or `KASSIBER_BOLTZ_REGTEST_KEEP=1` to leave it running after the test. The
lane uses `docker` directly when available and falls back to passwordless
`sudo docker`, matching the other regtest lanes. It uses Boltz's documented v2
API for the low-signing happy path that Kassiber needs to account for today:

- `POST /v2/swap/submarine` with `from=L-BTC`, `to=BTC`, a real LND invoice,
  and a refund pubkey.
- `elements-cli-sim-client sendtoaddress` to fund the returned Liquid lockup
  address, then local Elements mining.
- a separate `elements-cli-sim-client sendtoaddress` payment to prove ordinary
  Liquid outflows stay payments and are not matched as swaps.
- a temporary Kassiber book with Liquid identity rows carrying the observed
  txids, Elements regtest network, and policy-asset id; the paid invoice is
  normalized through the native LND adapter/import boundary. The shared hash is
  therefore a strong review candidate (native node + Boltz provider evidence),
  and the lane explicitly confirms it through `transfers bulk-pair`.

The lane still only live-executes the L-BTC -> BTC submarine path because
reverse, BTC -> L-BTC chain, and refund execution require client-side
claim/refund transaction construction. The default lane therefore does not claim
reverse, chain, or cooperative refund v2 execution coverage. Those cases become
covered only when the harness is given real wallet/client/provider evidence from
an executed swap.

If those v2 flows have been executed by an official Boltz client/SDK or another
wallet has the relevant facts, pass that evidence through
`KASSIBER_BOLTZ_V2_EVIDENCE` or `--v2-evidence` when running the `boltz-liquid`
lane. The evidence must contain real route identifiers and observed
amounts/timestamps, physical chain/network scope, and the consensus asset id for
every Liquid leg; the harness rejects obvious placeholder ids instead of
recreating the old metadata-only fixture path. If the user only has the chain
rows and no provider/client facts, Kassiber should still surface heuristic
swap-pair suggestions for review rather than claiming exact provider evidence.
Minimal shape:

```json
{
  "swaps": [
    {
      "provider": "boltz",
      "id": "provider-swap-id",
      "flow": "chain",
      "status": "completed",
      "version": "2",
      "taproot": true,
      "cooperative": true,
      "spend_path": "key",
      "out": {
        "txid": "real-send-txid-or-external-id",
        "occurred_at": "2026-07-02T11:00:00Z",
        "asset": "BTC",
        "chain": "bitcoin",
        "network": "regtest",
        "amount": "0.01000000",
        "fee": "0.00000500"
      },
      "in": {
        "txid": "real-receive-txid-or-external-id",
        "occurred_at": "2026-07-02T11:04:00Z",
        "asset": "LBTC",
        "asset_id": "real-32-byte-elements-policy-asset-id",
        "chain": "liquid",
        "network": "elementsregtest",
        "amount": "0.00990000"
      }
    }
  ]
}
```

Boltz's upstream Compose file binds bitcoind RPC to host port `18443`, the same
default used by Kassiber's own regtest lane. If that port is already occupied,
the harness writes a temporary Compose file with the host-only binding changed
to `19443 -> 18443`; internal Boltz services still use `bitcoind:18443`, and
the upstream checkout stays untouched. Set `KASSIBER_BOLTZ_BITCOIN_RPC_PORT=<port>`
to choose a different host binding.

## Lightning Business Regtest

The `lightning-business` lane is Kassiber's live Lightning merchant-node test.
It layers `dev/regtest/compose.lightning.yml` onto the existing Bitcoin regtest
compose file and uses Bitcoin Core regtest as the funding/mining source. The
CLN overlay defaults to the pinned `elementsproject/lightningd:v25.05` image;
set `KASSIBER_REGTEST_CLN_IMAGE` to test a different CLN build intentionally.
The LND backup node defaults to `lightninglabs/lnd:v0.18.4-beta`; set
`KASSIBER_REGTEST_LND_IMAGE` to test a different LND build intentionally.

Run:

```bash
./scripts/integration-harness.sh lightning-business
```

The lane creates these Docker-only actors:

- `cln_merchant` — the operational Core Lightning merchant node Kassiber syncs
- `cln_customer` — pays merchant invoices and routed supplier invoices
- `cln_supplier` — receives merchant expense payments
- `cln_router` — provides the extra hop for routed payments and fee rows
- `lnd_merchant_backup` — a live LND backup merchant node connected to
  `cln_merchant` and `cln_router` through funded private channels

Kassiber stores two Lightning backend/wallet rows: the operational
`cln_merchant` Core Lightning source and the `lnd_merchant_backup` LND source.
The CLN backend's `lightning_cli` points at
`dev/regtest/lightning-cli-merchant.sh`; customer, supplier, and router are
never created as Kassiber wallets or connections. The LND backend stores the
loopback REST URL plus the node's disposable read-only macaroon from the
regtest volume.

The bootstrap script is idempotent: it waits for CLN and LND, creates/reuses the
Bitcoin faucet wallet, funds CLN/LND wallets only below the threshold, opens the
private `merchant -- lnd_merchant_backup` and `lnd_merchant_backup -- router`
backup channels plus the public `customer -- merchant -- router -- supplier`
channels if absent, mines confirmations, and waits for normal/active channels. The scenario then generates a
seeded business plan at `$KASSIBER_LIGHTNING_BUSINESS_PLAN` (default:
`$KASSIBER_LIGHTNING_BUSINESS_HOME/business-plan.json`) and executes the
stable-label activity from that plan:

- customer-paid merchant invoices (`merchant-pos-sale-*`) with varied amounts
- merchant-paid supplier invoices routed through the router
- customer/router third-party payments that cross the merchant as forwards
- LND backup receipts and outbound LND payments so the backup-node dashboard
  has real invoice/payment activity
- one expired/unpaid merchant quote
- one intentionally oversized failed payment to exercise failed-payment rows
- Bitcoin Core mainchain actor wallets that send top-ups into the merchant CLN
  wallet and receive merchant CLN withdrawals, with regtest blocks mined between
  batches so the merchant node's L1 balance and bookkeeper rows are non-trivial

The plan borrows sim-ln's useful modeling knobs without making sim-ln a hard
test dependency: defined activity remains deterministic for assertions, while
`KASSIBER_REGTEST_LIGHTNING_SEED`,
`KASSIBER_REGTEST_LIGHTNING_CAPACITY_MULTIPLIER`, and
`KASSIBER_REGTEST_LIGHTNING_EXPECTED_PAYMENT_MSAT` control variation; the
channel-capacity input comes from
`KASSIBER_REGTEST_LIGHTNING_CHANNEL_CAPACITY_SAT`. The default multiplier is
intentionally modest so the route directions stay liquid on the default
5,000,000 sat channels.

Assertions happen in `tests/integration/lightning_business_regtest.py` and are
against Kassiber output/state, not only `lightning-cli`: daemon snapshot,
profitability report, CSV export, synced DB records, and the one-merchant-only
wallet/backend invariant. The lane also checks that the merchant snapshot has
on-chain balance evidence plus paid, expired, failed, outgoing-payment, channel,
and forwarding activity, while the LND snapshot has two private channels plus
paid invoice and completed payment evidence. Persisted Lightning records do not store raw RPC JSON;
channel lifecycle rows retain only the node-observed Bitcoin chain/network
scope required for safe L1 identity matching. AI-safe Lightning payloads omit
sensitive route, peer, preimage, payment-secret, bolt11, funding-outpoint, and
failure-source fields.

Set `KASSIBER_REGTEST_KEEP=1` to leave the full Docker Compose project running
for inspection (containers, bound ports, and volumes), or
`KASSIBER_REGTEST_LIGHTNING_REUSE=1` to reuse an already-running project. The
book lives under
`${KASSIBER_LIGHTNING_BUSINESS_HOME:-/tmp/kassiber-lightning-business-<project>}`.
The assertion book is rebuilt by default so stale DB rows cannot satisfy a
fresh run; set `KASSIBER_LIGHTNING_BUSINESS_REUSE_BOOK=1` only when debugging a
preserved book intentionally. The scenario state records the generated plan
hash, so changing seed, multiplier, expected-payment, or channel-capacity knobs
while reusing preserved Lightning state requires a fresh
`KASSIBER_LIGHTNING_BUSINESS_HOME` or manual cleanup of the preserved state and
volumes.

## Full Accounting Demo

`demo-full` is the replacement substrate for fake one-click accounting data. It
does not inject synthetic transaction rows into SQLite. Instead, it creates real
Bitcoin Core regtest wallets, broadcasts real transactions, syncs Kassiber from
the Core RPC backend, then verifies Kassiber behavior through the public CLI:

- address-wallet creation and Bitcoin Core watch-only sync, with every
  operational wallet watching several rotating addresses (fresh receive and
  change addresses per payment, funding spread across the address set, and
  greedy multi-UTXO coin selection) so the book looks like real wallet usage
- descriptor-backed Liquid wallet creation on `elementsregtest`, with LBTC
  receipts/spends and BTC<->LBTC bridge legs mined on the local `elementsd`
  chain before import through the same `wallets sync --all` path
- acquisition and disposal rows across Treasury, Cold Storage, Spending, and
  Merchant wallets, plus empty Bitcoin and Liquid rotation-target wallets that
  become active after security upgrades
- large single-source custody receipt into cold storage
- batched treasury payout to multiple external recipients in one transaction
- same-block merchant point-of-sale receipt burst with sat-level ragged
  amounts, followed by a many-input consolidation that imports as a fee-only
  wallet row, and an unsolicited dust deposit that lingers in the UTXO
  inventory
- an RBF fee-bumped payment: the conflicted original must be skipped by sync
  while only the confirmed replacement is booked
- monthly mining-pool payouts into the mining rig's wallet during 2021–22;
  the retired rig consolidates them in 2026 and moves them to cold storage
- a customer payment that is still unconfirmed in the mempool when the book is
  synced, imported with an empty confirmed-at and a mempool UTXO state
- a deterministic historical stress lane: 111 calendar-month cycles, with
  inbound funding into operational wallets, rotating outbound payments,
  and regular fiat-expense disposals for payroll, rent, software, tax prep,
  contractors, and equipment, each paid at its day's rate to a fresh vendor
  address; `demo-up` then attaches a sample invoice or payslip PDF to every
  such expense, with a note and a category tag
  (`dev/regtest/expense_documents_seed.py`, vendors from the scenario); amounts and fees vary per cycle through a
  deterministic jitter (`stress.variation_bp`) so the ledger is volatile but
  reproducible; the demo still adds several hundred synced/imported wallet rows
  across seven years
- deterministic economic regimes (`stress.economic_regimes`) that scale
  inflows down and outflows up during downturns and vice-versa in booms, so
  operational balances genuinely rise **and** draw down (e.g. the treasury
  account falls through a 2020 shock and a 2022 bear market rather than
  climbing monotonically); regimes stay within each wallet's running balance
  so the tax engine's per-account balance gate never trips
- wallet key-rotation events for treasury, merchant, cold storage, and Liquid
  treasury, recognized from native ownership evidence after sync; the old source
  wallets are then marked deprecated so their history remains visible while
  refresh-all/background freshness skips them
- an ownership-derived Bitcoin fan-out transfer where one treasury transaction
  pays two owned operational wallets; before any manual `transaction_pairs`
  exist the demo runs `journals process` and `journals transfers list` to prove
  both MOVE legs are surfaced with `pairing_source=ownership_derived`
- Liquid/on-chain-style bridge events (`peg-in`, a Boltz-marked
  BTC -> L-BTC `chain-swap`, and `peg-out`) are backed by real Bitcoin Core
  and elementsregtest transactions so the generic-tax demo exercises taxable
  cross-asset swaps without synthetic transaction ids
- local backend rows for Bitcoin Core RPC, Bitcoin Electrum/Fulcrum-compatible
  TCP, Bitcoin mempool-compatible HTTP, Liquid Electrum-compatible TCP, and
  Liquid mempool-compatible HTTP; the demo deletes public/default backends and
  fails if any non-regtest backend remains
- automatic same-chain wallet-to-wallet movements, without preparing manual
  pairs to make the checks pass
- a signed CoinJoin-shaped PSBT with two owned participants and a separate
  foreign participant, equal owned outputs, and watched change. The foreign
  participant pays the network fee; the user's ledger must not charge it again
- a signed Payjoin-shaped PSBT with connected payer and merchant wallets;
  the receiving wallet's contributed input must be subtracted from its receipt.
  Collaborative rows remain included in accounting and exercise native matching
- Bitcoin-backed-loan marks for collateral lock/release and BTC principal
  receive/repay, linked under one loan id. The closed loan returns its full
  collateral principal, and a separate loan keeps an outstanding pledge.
- real historical BTC/EUR pricing from Kassiber's bundled Kraken daily cache,
  with LBTC rows priced through Kassiber's LBTC-to-BTC rate-pair alias. Days
  after the bundled history ends (it stops at its last quarterly archive) use
  the manifest's `pricing.synthetic_continuation`: deterministic daily closes
  interpolated through dated waypoints up to `latest_time`, stored with source
  `regtest-demo-synthetic` so they are never mistaken for market data. The default run
  fetches no external market rates. The docker preview also writes one current
  `mempool` latest-quote row from the local Bitcoin mempool-compatible
  endpoint, whose fixed regtest price equals the last synthetic close, so the
  overview's live BTC price continues the demo's price path. Set
  `KASSIBER_REGTEST_DEMO_LIVE_RATES=coinbase-exchange` or `coingecko` to
  override that provider, or `off` to keep only the historical cache.
- journal processing, summary reporting, PDF/CSV/XLSX report export, and
  CSV/XLSX transaction export
- a separate `Exchange Reconciliation` profile with a synthetic Strike export
  imported through the production importer and genuine Core withdrawal/deposit
  transactions. A deliberately missing purchase leaves an accounting case;
  importing the complete export and applying a portable reviewed custody plan
  for the deposit must restore report readiness without exclusions. The
  withdrawal needs no review: it books automatically as `exchange_txid_exact`
  because the export names its txid and exact amount. Independent quantities and
  FIFO basis distinguish the platform withdrawal charge from the foreign hot
  wallet's batch fee and the user's return fee. Repeated export import and native
  refresh must preserve the result. Prices are scoped to these transaction rows
- signed, paginated Coinbase API requests against a disposable loopback fixture,
  including a repeated import. This checks the production connection adapter's
  protocol behavior, not live Coinbase compatibility. Its temporary book and
  stopped service are not added as an unusable connection in the interactive demo
- `demo-cases.md` and `demo-cases.json` describe the successful assertions,
  evidence origins and exact native wallet deltas; exchange results and the
  review artifact are retained under the export directory's `exchange/` folder
- a generated oracle artifact at `generated-truth.json` in the demo export
  directory for the report/export build point (before the optional post-sync
  business tick). The demo records expected transaction row identities,
  reviewed transfer pairs, and active Bitcoin Core UTXOs/balances while it
  creates the chain activity, then verifies Kassiber's synced rows, report
  metrics, UTXO inventory, and transaction export contents against that
  generated truth. Exact checks are used for the Core-controlled row/UTXO
  surface; report file bytes remain intentionally unchecked because PDF/XLSX
  metadata and writer ordering are not stable enough to be the source of truth.

The scenario manifest lives at
`dev/regtest/scenarios/full_accounting.json`; the runner lives at
`tests/integration/regtest_demo.py`. The command prints a JSON summary with the
generated `data_root` and `export_dir`, for example:

```bash
./scripts/integration-harness.sh demo-full
```

## Developer Regtest Demo Environment

`demo-full` is a test lane: it builds a throwaway book and tears the node
down. For day-to-day development there is a persistent variant that gives the
desktop app a real, synced book — the same model as BTCPayServer's
`docker-compose up dev` + launch-profile workflow:

```bash
./scripts/integration-harness.sh demo-up   # node + demo book, kept running
crates/kassiber-desktop/scripts/run.sh --data-root ~/.kassiber/regtest-demo/data
```

Prerequisites on any machine: Docker (Desktop or engine), the Rust toolchain,
and `python3` 3.11 or newer (standard library only, for the harness). From a
fresh clone, run `./scripts/bootstrap-dev-env.sh` once.

After that, the two commands above open the desktop app with the
`kassiber daemon` reading a multi-year regtest book. The demo book is
disposable regtest data, so the app may act on it in place; `run.sh` keeps the
app's preference files in a scratch directory. The harness checks for
the Rust binary and `python3` and fails with a setup hint otherwise.

What `demo-up` does:

- starts (or reuses) the regtest Compose stack under the fixed Compose project
  `kassiber-regtest-demo`, separate from the per-worktree test projects, enables
  the `silent-payments` profile, and leaves Bitcoin Core, Elements, Fulcrum,
  Frigate, the Core Lightning overlay, and the local protocol API services
  running;
- builds the `full-accounting-v1` book once into
  `~/.kassiber/regtest-demo/data` (override with
  `KASSIBER_REGTEST_DEMO_HOME`) and reuses it on later runs while the
  scenario and generator are unchanged. The manifest fingerprint includes the
  selected scenario, integration helpers, local service configuration and
  harness, so fixing a generated case also rebuilds an existing demo book;
  set `KASSIBER_REGTEST_DEMO_REBUILD=1` to force a rebuild;
- seeds the Lightning business topology into that same demo book by default:
  `cln_merchant` appears as a `coreln` wallet/backend in
  `Regtest Demo`, while `cln_customer`, `cln_supplier`, and
  `cln_router` remain Docker-only actors. Set
  `KASSIBER_REGTEST_DEMO_LIGHTNING=0` to opt out of the CLN overlay and
  Lightning seed when you need a lighter Bitcoin/Liquid-only demo;
- persists the generated regtest RPC credentials in
  `~/.kassiber/regtest-demo/demo-manifest.json` (mode 600, regtest-only
  throwaway secrets) so restarts keep matching the book's stored backend and
  refresh/sync from the GUI keeps working;
- keeps the demo Core wallets loaded (`--keep-core-wallets`) so incremental
  syncs from the app keep seeing new activity.

The embedded Lightning bootstrap funds its faucet from this demo's generated
external actor when mature funds are low. This avoids relying on regtest block
subsidies after the historical scenario has crossed many halvings. Standalone
Lightning runs mine their own faucet funds; an explicit
`KASSIBER_REGTEST_LIGHTNING_FUNDING_WALLET` selects a known regtest funding
wallet for an older chain. Failed funding aborts immediately.

Persistent demos also seed two explicitly synthetic source-of-funds cases:
a reviewed Strike CSV purchase through its exchange withdrawal into the observed
regtest wallet receipt, and a separate receipt whose origin evidence remains
missing. The attached CSV and `exports/source-funds-synthetic.pdf` are generated
test artifacts, not proof of a real exchange purchase. `source-funds-seed.json`
records the case IDs; restarts reuse them and preserve manual demo edits.

The `fulcrum` container is provisioned and exposed as the
`bitcoin-electrum-regtest` backend row. The full-accounting demo assigns the
active `treasury_2020`, `merchant_2022`, and `cold_2024` wallets to Fulcrum while
the remaining ordinary Bitcoin wallets stay on Core RPC. The slow Bitcoin lane
also includes a dedicated Fulcrum/Electrum parity slice that syncs the same real
address wallet
through Core RPC and Electrum, then compares the persisted transaction and UTXO
views after receipts, a spend, an incremental receipt, and a no-op sync. The
Liquid Electrum and Liquid mempool rows are local services
backed by `elementsd`; every Liquid wallet in the demo is descriptor-backed and
syncs real elementsregtest LBTC transactions. The preview stays repeatable
without inventing Liquid transaction ids or contacting public mainnet explorers.
The stored default backend is `bitcoin-mempool-regtest`: wallet configs still
pin their sync source (`core-regtest` or `bitcoin-electrum-regtest` for ordinary
Bitcoin, `bitcoin-frigate-regtest` for the Silent Payments wallet), while
graph-capable UI paths prefer the local
HTTP mempool/esplora endpoint.
Remaining backend-parity work is demo-wallet sync through Bitcoin explorer HTTP,
plus broader Liquid Electrum/explorer/Elements comparisons across the historical
fixture set.

The desktop's headless tooling (snapshots, scenes, scripts) runs against the
same book; see the [desktop README](../../crates/kassiber-desktop/README.md#headless-tooling).
`run.sh` refuses to start without `--data-root`, so a preview never falls back
to the account's default book.

### Making resync do something (`demo-tick`)

A freshly built book sits at the chain tip, so an in-app refresh imports
nothing. To simulate ongoing business so the incremental sync path has real
work:

```bash
./scripts/integration-harness.sh demo-tick        # one batch of fresh activity
./scripts/integration-harness.sh demo-tick 5      # five batches, five blocks
```

Each tick broadcasts a randomized batch of receipts (external → wallet),
payments (wallet → external), and self-transfers across the active
(non-deprecated) wallets, then mines a block so it confirms. Refresh in the
app (or `wallets sync --all`) and the new rows import. Activity is
random by default (that is the point); pass `--tick-seed` to
`tests.integration.regtest_demo --tick` for a reproducible batch. `demo-full`
itself always ends with one built-in tick + resync and fails if that resync
imports nothing — a standing guard that "refresh" is never a dead button.

### Large-book sync benchmark

The July 2026 performance slice used the checked-in full-accounting scenario on
the same local Docker stack before and after the changes. The resulting book
contained 998 transaction rows across 13 wallets after the built-in activity
tick and final indexer catch-up. Three active Bitcoin wallets used Fulcrum, the remaining ordinary Bitcoin
wallets used Core RPC, and Liquid wallets continued to use their Electrum
backend. Each reported resync figure is the median of repeated runs against the
same chain and SQLite book:

| Path | Before | After | Change |
| --- | ---: | ---: | ---: |
| CLI `wallets sync --all`, unchanged chain (5 runs) | 12.156 s | 2.461 s | 79.8% faster |
| Desktop freshness sync, unchanged chain (5 runs) | 2.966 s | 1.878 s | 36.7% faster |
| Desktop forced full replay, 594 Fulcrum transaction fetches / 642 records (3 runs) | — | 5.265 s | reference point |

The unchanged-chain runs imported zero rows, wrote zero false updates, and
fetched zero Fulcrum transaction bodies. The forced replay also wrote zero
false updates. End-to-end `demo-full` setup remains roughly 16 minutes on the
benchmark host because broadcasting and mining about 1,000 real operations over
the historical 50-block workload dominates that lane. Treat setup generation
and wallet resync as separate measurements when investigating regressions.

For one large wallet, `./scripts/integration-harness.sh sync-benchmark` runs
`scripts/benchmark-wallet-sync.py` against the lane's bitcoind and Fulcrum.
It builds one descriptor wallet from `--txs` payments over `--addresses`
receive addresses, plus a tenth as many spends. Then it times each step a user
waits for as its own child process:

- the first sync;
- `--noop-runs` unchanged resyncs;
- an `--increment` sync;
- a forced full replay;
- after each of these, `journals process`, the journal step the desktop runs
  after a user-triggered sync.

The wallet uses the default route for an Electrum backend, BDK. Every backend
in the disposable book is a loopback regtest backend, child processes run under
the test socket guard, and the book is removed at the end. Each step emits a
JSON line with its seconds, peak RSS and the sync counters. The book events
also report how much of the stored `raw_json` is the per-row owned-script
attestation. `--runtimes rust,rust` syncs two books from the same chain as a
control and compares them table by table. `--smoke` checks the lane in about
a minute.
Keep the stack between runs with `KASSIBER_REGTEST_KEEP=1`, then
`KASSIBER_REGTEST_REUSE_CORE=1` with the same `KASSIBER_REGTEST_RPC_PORT` and
password.

September 2026 reference, measured on the benchmark host without profiling.
The runs used 2,000 payments over 400 addresses (2,200 rows) and 5,000 over
1,000 (5,500 rows), each with a tenth as many spends. Cells give sync +
journal step, before and after BDK stopped re-emitting unchanged
transactions and the owned-script attestation was scoped to each graph:

| Step | 2,200 rows before | after | 5,500 rows before | after |
| --- | ---: | ---: | ---: | ---: |
| First sync | 14.3 s + 17.9 s | 10.6 s + 6.6 s | 83.1 s + 93.2 s | 59.9 s + 18.4 s |
| Unchanged resync (median of 3) | 18.1 s + 5.1 s | 4.4 s + 1.8 s | 99.2 s + 26.9 s | 9.6 s + 6.6 s |
| 25 new payments | 15.3 s + 18.9 s | 4.4 s + 6.4 s | 86.8 s + 92.9 s | 10.2 s + 18.6 s |
| Forced full replay | 18.4 s + 5.1 s | 11.7 s + 1.9 s | 100.6 s + 27.0 s | 61.9 s + 6.8 s |

Before, an unchanged resync cost more than the first sync: the BDK route
re-emitted every wallet transaction, and every row repeated the wallet's whole
owned-script set, so storage grew as rows × scripts:

| | 2,200 rows before | after | 5,500 rows before | after |
| --- | ---: | ---: | ---: | ---: |
| Stored `raw_json` | 65.6 MB | 2.4 MB | 401.6 MB | 5.9 MB |
| Database size | 84.8 MB | 22.0 MB | 444.4 MB | 50.4 MB |
| Peak memory, first journal step | 612 MB | 144 MB | 2,615 MB | 267 MB |

The first sync still grows faster than the row count, and an unchanged
journal step still runs every automatic-pairing pass.

Poke the node like BTCPayServer's `docker-bitcoin-cli.sh`:

```bash
./dev/regtest/bitcoin-cli.sh getblockchaininfo
./dev/regtest/bitcoin-cli.sh -generate 1
target/release/kassiber --data-root ~/.kassiber/regtest-demo/data reports summary
```

Tear-down is explicit: `demo-down` stops the node but keeps the chain volume
and book (a later `demo-up` resumes both); `demo-down --purge` removes the
node, volume, and demo book.

Because the book is backdated with `setmocktime`, a resumed node mints new
blocks at wall-clock time — new activity lands "now", after the historical
span, which is exactly what a long-lived real book looks like.

Fixture transport remains useful for component tests, but it should not be
treated as an accounting or sync proof and is not exposed as an interactive data
mode.

## Custody oracle

Custody evidence commitments, decision, issue and relation ids, gap
fingerprints and uuid5 component ids are stored and later compared with
recomputed values, so their bytes may not drift. Seeded golden vectors for
them live in `tests/fixtures/custody_hash_vectors/`, one JSON Lines file per
family, partly in the tree and partly as locked test data. Every vector names
the product function, the serialization it hashes and the hashed text.
They were generated by the Python reference and are now frozen;
`crates/custody/tests/hash_vectors.rs` recomputes the families it covers in
Rust. Change a vector only together with a migration for books that stored
the old values.

The Python-side recorder (`KASSIBER_TEST_CUSTODY_SNAPSHOT_DIR` and
`tests.custody_snapshot`) went with Python. Its recordings survive as the
frozen [custody recordings](#custody-recordings).

## Guardrails

- `KASSIBER_TEST_NO_EGRESS` arms the test egress observer in test builds
  (see [test builds](#test-builds)): non-loopback connections are refused,
  and `strict` refuses loopback too. A build without the observer exits 78
  instead of running unguarded. The separate product override
  `KASSIBER_NO_EGRESS=1` blocks wallet observers, shared backend HTTP/SOCKS
  and Electrum connections, and chain-analysis acquisition, including
  loopback. It is not used suite-wide and is not an OS-wide network firewall.
- The binary's test supports point `KASSIBER_OFFLINE_PREFERENCE_FILE` (and the
  agent-access and update files) at disposable files, so the user's real
  [offline mode](privacy-and-security.md#offline-mode) choice cannot make
  transport tests fail and no test can change it. Exploratory
  `kassiber offline on|off` runs change the machine-wide switch unless that
  variable points elsewhere.
- Stand-in scripts a test runs (fake CLIs, helpers, daemons) are written with
  `kassiber_test_support::write_executable`, never written and made
  executable in-process: a child that another test thread forks meanwhile
  holds the write descriptor, and exec then fails with `ETXTBSY`.
  `crates/repo-checks/tests/executable_scripts.rs` refuses the in-process
  form and local `ETXTBSY` retries.
- Tapes must include provenance (`backend_kind`, network, regtest anchor, and
  issue number) and fail closed: an adapter request absent from the tape raises
  `TapeMiss`, while unused recorded interactions fail the replay test.
- Export assertions are content-level. XLSX files are inspected for expected
  sheets and self-verification content rather than byte-compared.
- The full demo's generated truth is the oracle for controlled regtest facts:
  transaction row identities, transfer pair identities, Core wallet UTXOs, and
  Core wallet balances must match exactly. Broader report/export checks stay
  targeted where formatting, cached market data, or third-party writers make
  byte-for-byte comparison noisy.
- Docker infrastructure is contributor test tooling only. It must not add an
  app-facing shell/filesystem escape hatch or relax desktop daemon allowlists.
- The demo runner prints regtest addresses and txids, but never prints RPC
  passwords. CLI backend credentials are passed through file descriptors.

## Growth Path

The current checked-in slow lanes exercise Bitcoin Core RPC end to end (sync,
pricing, journal, report, export), a Core-vs-Fulcrum/Electrum parity slice, and
a full accounting demo on Bitcoin regtest. They also provision Elements Core,
Bitcoin Fulcrum, and local mempool/esplora-compatible endpoints, then sync
descriptor-backed elementsregtest/LBTC demo wallets through the local Liquid
Electrum-compatible service. Remaining parity targets are broader cross-backend
comparisons: Bitcoin Core vs Fulcrum vs explorer HTTP, and Liquid Electrum vs
explorer HTTP/`elementsd` views across the larger historical fixture set. Those
can be added without changing the contributor entrypoint.

Lightning now has an opt-in live merchant lane through
`./scripts/integration-harness.sh lightning-business`. Remaining parity work is
to add a fast recorded `lightning-cli` tape lane, broaden backend parity beyond
Core Lightning/LND as new adapters land, and eventually compare live
Lightning-derived accounting across multiple node implementations without
changing the contributor entrypoint.

## Local chain-analysis oracle

`./scripts/integration-harness.sh chain-analysis` runs the dedicated disposable
Core31 consensus/index oracle. It uses an ephemeral loopback RPC port, generated
credentials, its own container with `txindex` and `txospenderindex`, and temporary
Kassiber books. P2P networking is disabled; the node is limited to two CPUs and
1 GiB RAM. Cleanup removes only that container, including when a test fails or
the script is interrupted. It needs Docker and may pull `bitcoin/bitcoin:31.0`.

`tests.integration.test_live_chain_analysis` covers:

| Real Core fixture | Required result |
| --- | --- |
| Transfers through three intermediate wallets; only endpoints initially acquired | No invented path, explicit acquisition frontier, then exact create/spend path after acquiring the missing transaction; saved-case difference preserves the original incomplete evidence. |
| Another confirmed spend after saving a complete local trace | Current case comparison includes the new transaction; the saved snapshot remains unchanged. |
| Four independently funded legacy, nested SegWit, native SegWit and Taproot inputs | Empty PSBT amounts remain unknown; wallet-filled/signed PSBT fee and final vsize match Core; acquired transaction features match PSBT structure and signature categories after raw witness discard. |
| Two independent wallet signers with equal inputs and equal outputs | One signer cannot finalize; both can produce a mined transaction; the financial-flow model retains three possible partitions and grants no ownership authority. This exercises collaborative transaction structure, not a CoinJoin coordinator. |
| Original payment and receiver-signed Payjoin proposal | Added receiver contribution, fee delta, preserved output order and actual receiver signature commitments pass; reordered outputs fail; sender completion produces a Core-accepted mined transaction. The fixture constructs proposals locally and does not exercise HTTP negotiation. |
| Reviewed, encrypted block-range acquisition and actual Core reorg | Batches resume from the durable cursor, withhold the disconnected branch, recover the canonical range and keep accounting transactions empty. |
| Relative block lock and absolute height lock | Core rejects each transaction before its prerequisite height and accepts it afterward; structural locktime and RBF-signalling features agree. |

Every scenario also checks that acquisition creates no accounting transactions,
watch-only wallets, custody components or ownership provenance. Public observation
payloads retain categorical features while discarding raw witnesses, scriptSig,
derivations and credentials. The lane waits for confirmed outpoints and both
indexes at the exact mined tip rather than using fixed startup sleeps. Normal
quality-gate runs skip these live tests; the dedicated lane additionally sets
`KASSIBER_DISPOSABLE_CHAIN_ANALYSIS=1` to avoid running them against another test
stack. Unit tests cover official BIP174/370 vectors, BIP78 hostile proposals,
observer views, acquisition budgets, conditional entropy scenarios, labels,
case revisions, CLI/daemon and AI projection without network.

`tests/test_chain_analysis_consent.py` runs the actual assistant tool loop and
consent broker with synthetic provider turns and node responses. It checks
approval, denial, cancellation, timeout, once-only scope and stale plans while
forbidding even loopback DNS/socket attempts. Transport tests in
`tests/test_proxy.py`, `tests/test_ai_core.py`, `tests/test_lnd_adapter.py` and
`tests/test_update_check.py` separately exercise real urllib handler chains,
including vulnerable redirect controls, explicit proxy routing and TLS checks.

[Cashu-regtest](https://github.com/callebtc/cashu-regtest) is a useful reference
for later cross-rail fixtures: its
[startup checks](https://github.com/callebtc/cashu-regtest/blob/main/start.sh)
exercise channel readiness and settled payments, and its optional stacks cover
Arkade, Bark and Spark alongside LND, CLN and LDK. Reuse the evidence/readiness
pattern: bind a funding outpoint to confirmation, compare both payment endpoints
by payment hash, and check principal plus fees at each custody boundary. Starting
that entire environment is not part of this lane; its reset behavior and large
optional builds require a separately isolated project.

This Bitcoin-only lane does not validate exchange export reconciliation, Liquid
confidential amounts, live Lightning routing, Cashu proofs or Ark/Spark exits.
Existing accounting/Lightning/Elements lanes cover their stated adapters. LDK,
Ark and Spark still need Kassiber observation adapters and real protocol evidence
before a cross-rail edge can claim more than a reviewed custody relation. A
successful payment in an external demo alone does not establish that integration.

## Custody checks

Until Python was removed, `KASSIBER_TEST_CUSTODY_ENGINE=census|shadow`
compared the Rust custody stages with the Python reference on every journal
build of the pytest suite. That comparison is gone; the
[custody engine reference](custody-engine.md) records it. The custody crate's
own tests, the [custody recordings](#custody-recordings) and the recorded
sessions cover the stages now.

Every custody rule a test pins needs killed entries in the
[custody mutation catalog](../../crates/custody/scripts/mutations.json). Run
`cargo run -p kassiber-mutation-check -- run custody` after changing custody
behaviour or entries; `check` only validates applicability. Mutation runs
build only `kassiber-custody` in a disposable scratch tree.
`scripts/check-ledger-features.sh` also proves byte equality of the ledger with
and without custody's unified JSON features; the Rust CI job and the local
gate run it.

The test-only native loader, `cargo build --release --offline --locked -p
kassiber-journals --example custody-load --features test-harness`, loads a
book's raw custody request in Rust. No production command reaches it.

### Custody recordings

The local custody recordings (whole raw-fact requests recorded from test
runs; they stay on the machine that recorded them) are replayed by Rust from
frozen goldens. Each `*.replay.json` holds the exact requests one recording
sends to the engine, the recorded request and its permutation, and the
response Rust gave while the Python reference compared every stage with it
and found no difference. They were frozen once, at the last commit with the
Python reference, from a clean `check-rust --permuted` pass.

```bash
cargo run --release -p kassiber-custody --example custody-replay -- [--self-test] DIR
KASSIBER_CUSTODY_REPLAY_DIR=DIR ./scripts/quality-gate.sh
```

The replay requires every response byte for byte; `--self-test` first proves
a changed golden is reported. After a reviewed custody change,
`KASSIBER_GOLDEN_WRITE=1` rewrites the responses instead of comparing (it is
refused under `CI`); diff the goldens, explain every change, and keep them
only with the owner's sign-off when tax or stored results move.

## Generated test data

Generated and recorded fixtures (vectors the Python reference produced,
oracle outputs, recorded server replies, recorded sessions) are not in this
tree. They live on the orphan branch `t3code/test-data`, and
`tests/test-data.lock` pins the commit and the git blob id of every file this
tree's tests read. Small fixtures people write and read stay next to their
tests.

- `scripts/fetch-test-data.sh` fetches the pinned commit from the same
  repository with git, writes each locked file at its path (the `.gitignore`
  block lists them all) via `git archive`, and verifies every hash. Pass
  `--only PREFIX` or `--exclude PREFIX` (repeatable) to fetch or check a subset
  such as `--only crates/envelope/tests/data`.
  In a shallow clone (CI's checkout) it fetches only the pinned commit, not the
  data branch's history. CI runs it before any test;
  `scripts/quality-gate.sh` refuses to start without it.
- Without the data, a Rust test build names the missing file; nothing is
  skipped silently. `scripts/fetch-test-data.sh --check` verifies without
  fetching and fails on a missing file or a hash mismatch.
- A new data file needs its path on the `--publish` line once.

### Changing a frozen golden

The Python generators that made most goldens were removed under
[plan 22](../plan/22-python-removal.md#generators-become-frozen-goldens);
nothing regenerates them from a reference any more. The last commit that
could is tagged `archive/python-backend`. For a deliberate change:

1. Make the change and run the failing tests.
2. Rewrite the affected goldens from the current code. Tests with a write
   mode take `KASSIBER_GOLDEN_WRITE=1` (the custody recordings, the routing
   replays, the `kassiber` crate's golden helper, the report vectors in
   `crates/reports/tests/vectors.rs`, the wallet analysis recovery goldens,
   the freshness daemon replays' recorded rows, the exchange normalizer vectors'
   departures); black-box transcripts take `KASSIBER_BLESS=1`. Both refuse
   to run under `CI`. A golden without a write mode is edited by hand. A golden that
   needs new network traffic is re-taped against a regtest stack with
   `KASSIBER_TEST_NET_TAPE=record:<file>`.
   The Python exchange normalizer vectors
   (`crates/wallets/tests/vectors/python_exchange_api.json`) stay as Python
   wrote them: a vector whose output changes on purpose is listed in
   `python_exchange_api_departures.json` next to it, with its reason
   (`KASSIBER_GOLDEN_REASON` for new entries) and the output it gives now.
3. Review the diff. Every changed golden must be explained by the change;
   tax and journal numbers, stored data and exports need the owner's
   sign-off.
4. Run `scripts/fetch-test-data.sh --publish [new paths]`. It commits the
   files to the data branch locally and rewrites the lock and the
   `.gitignore` block. Push `t3code/test-data`, and commit the lock in the
   same PR as the code change.
5. Rerun the mutation suites of the touched crates.
