# Chain observers

This document is the migration map for Kassiber's Bitcoin and Liquid chain
observers. `TODO.md` remains the executable checklist. This file defines the
supported capability boundary, the code that was replaced, and the
persistence and privacy contracts that the replacement must preserve.

> **Python removed.** The observers were first built in the Python backend on
> the `bdkpython` 3.0.0 and `lwk` 0.18.0 bindings. The Rust backend
> (`crates/wallets`) now runs them on the Rust crates (`bdk_wallet` 4.0.0-alpha.0 in
> `bdk.rs` and `bdk_state.rs`, `lwk_wollet` 0.20.0 in `lwk.rs`) over Kassiber's
> own transports (`kassiber-net`), with the named compatibility fetchers in
> `fetch/`. It keeps the Python binding's stored values, so older books
> restore. Python was removed under
> [plan 22](../plan/22-python-removal.md): the `kassiber/*.py` paths, the
> binding platform notes and the Python test inventory below are historical
> and exist only at the `archive/python-backend` tag. The capability
> boundary, route reasons, persistence representation and privacy contracts
> are current.

### Optional desktop Electrum subscription

The [desktop wallet controls](desktop.md#wallet-icons-and-automatic-updates)
can start a separate read-only listener for a previously synced Bitcoin
descriptor wallet. The listener checks the network genesis before sending
script hashes. It derives both BDK branches through the used range plus
the discovery gap, including already revealed addresses, with a ceiling
of 250,000 scripts per branch. It checks the tip every 30 seconds. A
60-second renewable lease limits sessions if the desktop goes away.

Hints can schedule an ordinary wallet sync at most once every ten seconds.
Only that sync updates the book. Notification contents never establish
balances, confirmation or signature evidence. A failed subscription stops
and requires a new user action.

### Migration history

The migration started from commit
`5d232097506c6cab904bd02c5b5e2e94404c5ed4` on
`codex/dependency-chain-observers`. It is one deliberately broad change set with
phase checkpoint commits; it is not a shadow-observer rollout.

This implemented decision supersedes earlier planning guidance that avoided
BDK/LWK adoption. The replacement is accepted because dependency state now
stays inside SQLCipher through custom persistence callbacks, supported routes
have live restart/reorg/replacement parity oracles, and Core RPC plus Silent
Payments remain separate first-class observers rather than being forced
through descriptor discovery.

## Target boundary

Pinned `bdkpython` 3.0.0 (`bdk_wallet`) owns supported Bitcoin
descriptor-wallet chain state for Electrum on CPython 3.10–3.13
macOS, Linux x86-64, and Windows AMD64, where the release ships native wheels.
Other runtimes use the named Bitcoin compatibility observer. Pinned `lwk` 0.18.0
(`lwk_wollet`) owns supported Liquid descriptor-wallet chain state for
Electrum on macOS arm64, Linux x86-64, and Windows AMD64, matching
the published wheel set. Other runtimes use the named Liquid compatibility
observer.

Bitcoin and Liquid Esplora use the existing named compatibility observer and
Kassiber's explicit HTTP transport. The installed BDK 3.0.0 and LWK 0.18.0
clients follow cross-origin HTTP redirects, while their Python bindings expose
no control that enforces the approved endpoint and proxy route. Otherwise
supported Esplora descriptors therefore select `observer_route=compatibility`
with `observer_compatibility_reason=http_route_policy` before any connection.
Existing more specific reasons retain precedence. Direct SDK client creation
also rejects Esplora, including aliases, rather than bypassing this decision.

Re-enabling an SDK Esplora route requires a packaged binding that exposes and
passes executable no-redirect and no-ambient-proxy tests, alongside the existing
authentication, TLS, timeout and parity gates. Updating or rebuilding the SDK
alone is not evidence that these controls exist. Earlier native Esplora
restart/authentication results remain historical migration evidence; the
current integration oracle compares native Electrum with compatibility Esplora.

The compatibility Esplora observer retains versioned, source-bound transaction
membership locally. Complete histories with matching before/after counters can
withdraw replaced or dropped transactions through the canonical retraction
service. Page limits, missing counters, visible races, unrelated scripts and
uncovered earlier scope withhold absence authority; incomplete rounds retain
earlier positive observations for later verification. A full scan clears fetch
caches while preserving these observation candidates. The configured backend
remains the source of this evidence; counter checks are not a cryptographic or
atomic snapshot guarantee against a malicious server. A replaced transaction
that no retraction withdrew (the compatibility Electrum observer keeps no
history membership to retract from) stays stored as observed; once a
conflicting spend of the same prevout confirms, journal processing derives it
as replaced instead of holding it (see [tax quarantines](tax.md#quarantines)).
The compatibility Electrum observer stores no block height, so it records a
transaction as confirmed only when its history height is positive; a server's
own time on a mempool row dates the row but confirms nothing.

Cancellation fences native observer connection creation, each exposed SDK
network step, repeated incremental BDK scans, and transitions between source
identities. The pinned bindings cannot interrupt one BDK `full_scan`/`sync` or
LWK `full_scan_to_index`; its internal requests may finish before cancellation
is observed. The next SDK step is refused and no observer result is applied.
Esplora remains on the compatibility route with per-request cancellation checks.

Compatibility Esplora and Electrum history caches are bound to the observed
highest observed history/header block, including block identity rather than
height alone. A history read that races above the initial tip advances the
anchor to that exact block (and the exact timestamp-supplying Electrum header).
Advancement also requires a post-read proof that the initial tip still belongs
to the chain. Esplora verifies every history block above that initial tip;
Electrum re-reads every timestamp-supplying header above it, including heights
below the highest one. A failed, missing or malformed proof clears the anchor
so the next sync refreshes instead of reusing mixed-fork entries. Esplora
version-2 anchors and Electrum version-3 anchors rebuild older checkpoints
once. Earlier Electrum anchors could accept a mixed-fork header batch even
when the highest block and initial tip remained unchanged. An identical tip
permits the existing counter/status cache checks. On a taller tip, the observer
checks that the previously saved tip block still belongs to the current chain;
Esplora also binds its new tip height to the observed hash. When unchanged histories
allow UTXO membership reuse, sync derives current confirmation counts from
the proven height locally, scoped to that wallet/backend/chain/network. This
does not refresh output observation timestamps or create network traffic. Proven extensions
reuse unchanged history and confirmation timestamps on Bitcoin and Liquid.
A changed, missing or invalid anchor (including legacy checkpoints without a
height) refreshes histories and Electrum confirmation timestamps, so unchanged
statistics cannot hide a reorg from transaction evidence or saved-report
impacts. Validated Bitcoin Electrum transaction graphs remain reusable during
that refresh. Tip and ancestry reads occur only within the requested wallet sync.

Widened discovery runs only for a provable inventory deficit. Missing occurrence
times and equal-time movements cannot acquire an order from row IDs or import
timing. The shared rescan check preserves their uncertainty and still detects
genuine quantity shortages without granting accounting authority.

Kassiber continues to own:

- wallet/source configuration and the SQLCipher security boundary;
- normalized accounting transactions, graph evidence, retractions and review;
- custody components and legal or beneficial ownership;
- UTXO presentation, source-overlap policy and derivation ownership;
- transfer, swap, loan, quarantine and tax projection;
- freshness scheduling, progress envelopes and backend privacy policy.

The wrappers are observation-only. They do not expose address issuance,
transaction construction, coin selection, PSBT/PSET creation, signing or
broadcasting. Dependency state is serialized into the Kassiber SQLCipher
database. No dependency-created wallet file, side database, cache or state
directory is permitted.

Authority is scoped by connection model, not by chain alone:

| Configuration | Authoritative observer |
| --- | --- |
| Bitcoin descriptor + Electrum | BDK where the pinned binding ships and transport capabilities permit; named compatibility observer elsewhere |
| Liquid descriptor + Electrum | LWK on macOS arm64, Linux x86-64, and Windows AMD64 where transport capabilities permit; named compatibility observer elsewhere |
| Bitcoin/Liquid descriptor + Esplora | Named compatibility observer with explicit HTTP endpoint/proxy policy |
| Bitcoin Core backend | Bitcoin Core RPC adapter |
| Silent Payments wallet | BIP352/BIP392 Silent Payments scanner |

Core RPC and Silent Payments are independent first-class observers. They are
not compatibility fallbacks, and ordinary BDK descriptor discovery must not be
used as a substitute for Core-specific import/rescan behavior or BIP352 chain
scanning.

Core retains sanitized HTLC claim/refund evidence from decoded incoming and
outgoing transactions. Its graph-normalization checkpoint is independent of
descriptor-rescan coverage: a new version replays existing Core wallet history
once without forcing descriptor reimport or a blockchain rescan. Unavailable
graphs keep the old cursor/version so the next refresh retries them.

Fetch and scanning finish before a SQLite write transaction begins. Applying a
successful refresh is one transaction containing observer state, normalized
transactions, retractions/replacements, output inventory, derivation coverage,
and the freshness checkpoint. A failed or cancelled apply rolls back all of
them.

## Transactional observer contract

`kassiber/core/chain_observer/` is the dependency boundary below the CLI and
daemon layers. A request-scoped observer loads prior state and performs backend
preparation only while SQLite has no active transaction. It returns an explicit
JSON-safe `PreparedObserverUpdate`; dependency wallet, builder, signer, PSBT or
PSET objects never cross the boundary. Application is accepted only inside the
coordinator-owned wallet savepoint. It persists the new state and returns
normalized transaction, retraction, output, coverage and freshness facts for
Kassiber's existing projection stages.

Observer JSON state uses two private main-database tables:

- `chain_observer_instances` stores representation-versioned JSON state for a
  stable logical-wallet/source identity;
- `chain_observer_coverage` stores versioned per-branch scan coverage.

Every coverage row uses one exact convention: `scanned_to` is an exclusive
derivation-index boundary. For example, `scanned_to = 20` means indices 0
through 19 were included in the successful observation. BDK projects this
from the last revealed script included in its completed request. LWK uses the
requested inclusive `full_scan_to_index` bound plus one, widened only when the
dependency returns a discovered index beyond that documented minimum.
Coverage is never inferred by adding a gap to `highest_used`, because a newly
discovered output at the edge of a request does not prove that the following
gap was scanned in that same refresh. `highest_used`, when present, must
therefore be strictly less than `scanned_to`.

This semantic correction is coverage representation version 2. Version-1
rows fail closed with `observer_state_rebuild_required` and are replaced by a
successful full wallet refresh; an old overestimated boundary is never read as
version-2 evidence.

Coverage describes only one imported observer source. It does not assert that
the profile contains every wallet or historical policy, and it cannot by
itself prove that an unmatched output left the legal or beneficial owner.

LWK additionally uses `chain_observer_values`, a versioned string-keyed byte
store implementing its `ForeignStore` callback. Values are opaque to Kassiber,
loaded only for the matching observer identity, and replaced only inside the
coordinator-owned apply savepoint. LWK never receives a filesystem path. A
rollback discards the request-local wollet and its buffered values.

Identities are derived from structural, non-secret source keys. A multi-script
xpub gets one instance per script family; receive/change branches remain
distinct within the instance. Samourai child sources retain their concrete
source-wallet identity while all map to the parent logical wallet. Descriptor
or xpub text is never hashed into the identity.

The store accepts JSON primitives only: no pickle, Python object serialization,
or dependency sidecar database. Unknown or mismatched state/coverage versions
raise `observer_state_rebuild_required` without returning the stored payload on
an ordinary refresh. A forced refresh treats incompatible state as absent in
memory, retains canonical txids from the freshness checkpoint for retractions,
and replaces encrypted observer rows only inside the successful wallet
savepoint. Fetch or apply failure leaves the old rows intact. Writes never
commit independently. A failed apply discards its request-local dependency
object. Wallet material changes,
wallet deletion and confirmed book reset remove observer rows; clearing this
derived state does not touch transactions, notes, attachments, edit history or
custody components.

These tables are absent from every public snapshot, AI, diagnostics and audit
query. Backup includes them only as
pages in the encrypted main SQLCipher database. Dependency and compatibility
facts cannot be applied together: the coordinator raises
`observer_projection_conflict` instead of running a shadow observer or falling
back after dependency application begins.

Authoritative Bitcoin-family transaction identity is (wallet, canonical txid,
asset) and is case-insensitive. Direction is a projection of the wallet's
currently watched scripts, not part of that identity: when the watched set
expands, the same transaction can stop being a receipt and become a spend.
Refresh reinterprets the existing row in place and passes that exact row id into
provenance, so reviewed references, authored metadata and edit history survive.
A supporting (non-observer) import can no longer replace the observed payload of
a row under a closed observation commitment, so an ordinary price or metadata
enrichment cannot leave that provenance in a silent graph-hash mismatch.

A row of the other direction is eligible for reinterpretation only when it still
carries this observer channel's own graph- and quantity-bound provenance. A
Lightning event, an exchange record, another wallet's leg or a hand-authored row
therefore never qualifies. When a book already holds two active projections of
one transaction (left behind by the earlier direction-qualified matcher), the
next refresh retires the obsolete one by excluding it -- never deleting it --
and reports it as `observer_superseded`. Widening and narrowing a watched set
keeps converging because reinterpretation happens in place; no exclusion is
created along the way.

Refresh still never merges or deletes transaction rows, and never re-includes an
excluded one: `excluded` is outside the observation commitment, so a row the user
excluded deliberately is indistinguishable from one the observer retired, and
guessing either way would silently overturn a decision. It also stops rather than
deciding for the user when authored meaning is at stake. It fails closed with
`observer_projection_conflict` when a row it would retire carries a note, review
status, tags or overrides (`authored_superseded_transaction_row`), when an
authored `kind_override` would contradict the observed direction
(`authored_kind_contradicts_direction`), when a row the user excluded
deliberately owns the observed direction (`excluded_direction_owns_observation`),
and for the pre-existing ambiguity cases
(`multiple_active_transaction_rows`, `multiple_excluded_transaction_rows`,
`excluded_exact_transaction_row`). One refresh producing opposite directions for
the same transaction is `conflicting_observer_projection_records`.

The retirement sets `excluded`, a high-stakes column, deterministically from the
observed rows.

## Capability matrix

Capability selection occurs before network access; a dependency failure is
never retried silently through compatibility code.

The "Observer" column names which client speaks the protocol. In recorded
metadata, every row below that is not the pinned dependency reports
`observer_route: compatibility` — including the script-protocol rows, where the
compatibility adapter *is* the explicit Electrum client — except address-list
Bitcoin wallets, which report `bitcoin_script`, and Silent Payments, which
report `silent_payments`. `observer_compatibility_reason` is what distinguishes
them (`http_route_policy`, `custom_ca`, `insecure_tls`, `proxy_transport`,
`custom_timeout`, ...). More specific configuration limitations take precedence
over the general Esplora `http_route_policy` reason.

| Chain/source | Configuration | Observer | Status |
| --- | --- | --- | --- |
| Bitcoin Esplora | supported watch-only descriptor, normal platform trust | named compatibility observer | `http_route_policy`; redirects and ambient proxy routing are disabled by the explicit HTTP client |
| Bitcoin Electrum | supported watch-only descriptor over TCP or normal TLS | BDK | enabled; live descriptor restart/no-op coverage runs in the regtest observer lane |
| Bitcoin Esplora/Electrum | SOCKS proxy configured or `.onion` endpoint | named compatibility observer | BDK accepts only `socks5://`; Kassiber does not downgrade `socks5h://` and leak DNS outside Tor |
| Bitcoin Electrum | custom CA unsupported by BDK | Bitcoin script-protocol observer | the explicit Electrum client loads the configured CA; selected before connect |
| Bitcoin Esplora | custom CA or explicit insecure TLS opt-in unsupported by BDK | named compatibility observer | the explicit HTTP client applies the per-backend SSL context before connect; custom CA keeps verification enabled while insecure mode is restricted to an explicit unsafe opt-in |
| Bitcoin Esplora | operator-pinned `SSL_CERT_FILE` with an HTTPS endpoint | named compatibility observer | retains `system_ca_trust` precedence because BDK's Rustls/WebPKI client does not consume `SSL_CERT_FILE`; an auto-discovered host bundle does not select this reason; per-backend CA scopes trust to one backend |
| Bitcoin Esplora | custom HTTP authorization unsupported by the binding | named compatibility observer | selected before connect; never a runtime fallback |
| Bitcoin Esplora | non-default caller timeout unsupported by the binding | named compatibility observer | selected before connect so the configured timeout remains enforceable |
| Bitcoin Esplora/Electrum | finite source-overlap exclusion would require a partial descriptor scan | named compatibility observer | selected after local overlap policy and before connect |
| Bitcoin Esplora/Electrum | address-list source | Bitcoin script observer | BDK cannot reconstruct key semantics from an address; prefer descriptor migration when more wallet material exists |
| Bitcoin Core RPC | descriptor, xpub or address watch source | Bitcoin Core RPC observer | first-class Core route; BDK Python has no Bitcoin RPC chain source |
| Bitcoin Silent Payments | BIP352/BIP392 material | Silent Payments observer | first-class BIP352/BIP392 discovery route |
| Bitcoin `mempool` backend alias | supported descriptor | named compatibility observer | normalized to Esplora before capability selection; the same `http_route_policy` restriction applies |
| Bitcoin | spending-private descriptor/key material | none | always rejected before network access |
| Liquid Electrum | watch-only confidential SegWit v0 (including nested `elsh(wpkh(...))`), Taproot, executable legacy P2SH, fixed or canonical `<0;1>` ranged descriptor; private view/blinding material with public spend keys | LWK 0.18.0 | enabled; only the outer Elements script wrapper is translated, while nested miniscript keeps Bitcoin spelling |
| Liquid Esplora | otherwise supported watch-only descriptor | named compatibility observer | `http_route_policy`; the native builder cannot enforce endpoint and proxy-route restrictions |
| Liquid Electrum/Esplora | platform without an LWK 0.18.0 wheel | named compatibility observer | the dependency marker is limited to macOS arm64, Linux x86-64, and Windows AMD64; other architectures retain the existing observer |
| Liquid address-list source | any | none | rejected locally because confidential outputs require descriptor-backed private view/blinding material |
| Liquid | unsupported general pre-SegWit descriptor | named compatibility observer | selected when executable LWK descriptor construction rejects the form; remove as upstream support becomes executable |
| Liquid Electrum | structurally equivalent separate `/0/*` receive + `/1/*` change descriptors | LWK 0.18.0 | canonicalized to `<0;1>` only when every ranged key has the same blinding policy, script, origins, keys, order and wildcard geometry |
| Liquid | genuinely different change policy or noncanonical multipath | named compatibility observer | retained because accepting a constructed descriptor is not proof of equivalent ownership |
| Liquid Esplora/Electrum | SOCKS proxy configured or `.onion` endpoint | named compatibility observer | LWK 0.18.0 Python transport cannot carry Kassiber's proxy policy; compatibility preserves it until the binding exposes proxy configuration |
| Liquid Electrum | custom CA unsupported by LWK | named script-protocol observer | the explicit Electrum client loads the configured CA; selected before connect |
| Liquid Esplora | custom CA or explicit insecure TLS opt-in unsupported by LWK | named compatibility observer | the explicit HTTP client applies the per-backend SSL context before connect; custom CA keeps verification enabled while insecure mode is restricted to an explicit unsafe opt-in |
| Liquid Esplora | operator-pinned `SSL_CERT_FILE` with an HTTPS endpoint | named compatibility observer | retains `system_ca_trust` precedence because LWK's Rustls/WebPKI client does not consume `SSL_CERT_FILE`; an auto-discovered host bundle does not select this reason; per-backend CA scopes trust to one backend |
| Liquid Esplora | bearer header or static token | named compatibility observer | `_esplora_auth_headers` applies the explicit authorization header, otherwise the bearer token; the native builder is disabled by `http_route_policy` |
| Liquid Electrum | platform-trusted TLS | LWK 0.18.0 | uses the explicit TLS/domain-validation constructor with validation enabled |
| Liquid Electrum | explicit `insecure` TLS opt-in | named script-protocol observer | retained because LWK 0.18.0 pins rust-electrum-client 0.21.0, whose Rustls no-verification implementation advertises no signature schemes and fails a real TLS handshake; remove after the packaged binding includes the upstream verifier fix and the local dependency-direct probe passes |
| Liquid Electrum | non-default timeout | named compatibility observer | selected before connect so the configured bound remains enforceable; remove when the binding exposes a timeout |
| Liquid Esplora/Electrum | finite source-overlap exclusion would require a partial descriptor scan | named compatibility observer | selected after local overlap policy and before connect; remove when partial descriptor ownership can be represented safely |
| Liquid | backend other than Esplora/Electrum | none | rejected by wallet/backend validation |
| Liquid | spending-private descriptor/key material | none | always rejected; private blinding/view material remains allowed and sensitive |

`embit` remains available for compatibility parsing, intentionally unsupported
descriptor forms, Liquid transaction decoding, HTLC parsing and specialized
primitives not replaced by BDK/LWK.

### BDK persistence representation

`crates/wallets/src/bdk_state.rs` converts between this representation and
BDK without giving BDK a database path (the Python backend's
`bdk_persistence.py` callback wrote the same format). Schema version 1
serializes every aggregate `ChangeSet` component explicitly: public
descriptors, network, local-chain changes, full transactions, floating txouts,
anchors, first/last-seen and eviction times, descriptor-index state, and locked
outpoints. Transaction and identifier bytes are hex; values and timestamps are
integers. Root, component and item fields are exact, so missing or future
fields require an explicit rebuild/migration rather than being silently
dropped. Pickle and opaque native blobs are prohibited.

The request-local callback merges staged BDK changes in memory. Only the
coordinator's apply savepoint writes its JSON payload to
`chain_observer_instances`, alongside normalized facts and branch coverage.
An immediate no-op therefore reloads the same aggregate from SQLCipher and
persists byte-for-byte equivalent canonical JSON without a BDK sidecar.

Initial import, forced rebuild and a disconnected-chain rebuild use BDK full
scan. Ordinary refreshes reveal a complete unused gap beyond every known used
index and use `start_sync_with_revealed_spks`; discovery widens and repeats the
incremental request only when a newly revealed address is used. This prevents
full descriptor rescans on every refresh without reintroducing a manual gap
engine. Within one refresh, widening at the same tip queries newly revealed
scripts. A tip change also rechecks earlier scripts. A mempool transaction
arriving after its script was read is picked up on the next sync even if the
block tip stays the same.

The exact 3.0.0 Python binding bundles an Electrum client from before the
upstream stale-anchor rollback fix. Before an incremental Electrum sync,
Kassiber compares the persisted BDK tip with the remote header through BDK's
client API. A height rollback or disconnected tip rebuilds a fresh watch-only
BDK wallet from the same public descriptors and replaces the derived aggregate
atomically. It does not invoke the compatibility protocol client, retain a
second graph, or alter authored accounting evidence.

An incremental refresh re-emits only the transactions whose record could have
changed. BDK state keeps one fingerprint per canonical transaction. It covers
everything the record is built from except the fee and depth: inputs with
resolved previous outputs, outputs, chain position, first-seen time, the
transaction's owned scripts, and the backend name. A confirmed transaction is
reused only when all of these hold:

- its fingerprint is unchanged;
- the state came from the same Kassiber release;
- every active row for it in the wallet was written by this observer alone
  and still matches the graph and quantity hashes it persisted. A row once
  normalized from several script families stays stale after one of them is
  gone.

Mempool transactions, forced and reorg rebuilds, and wallets with several
script families always emit every record. Retractions still come from the
complete canonical set, and outputs remain a complete snapshot.

Every observer record attests which of its own graph's scripts the wallet
owns in `observer_owned_scripts`. A graph with an unresolved input keeps every
tracked script, because that input could spend one of them. Rows written
before this scoping carried the wallet's whole script set. The next
authoritative re-observation that attests exactly the stored graph's owned
scripts narrows that list in place. Nothing else in the stored evidence
changes, the row counts as unchanged, and its provenance is persisted again in
the same savepoint.

The live oracle waits for Electrum Merkle state before comparing transport
projections so backend indexing races are not mistaken for observer state.
The incremental request proves mempool-to-confirmed transitions without the
former second full scan.

### LWK persistence representation

`crates/wallets/src/lwk.rs` serves LWK's store without a side database
or data directory, with the values the Python backend's `lwk_persistence.py`
wrote. Because this store is not persisted from LWK's point of view, LWK
neither encrypts it nor upgrades updates to its version 5 (LWK 0.20 does so
only for a persisted transaction store): values stay the plain version-4
updates LWK 0.18 wrote, pinned by
`lwk_store_values_stay_plain_version_four_updates`. The callback buffers
opaque string-keyed byte values in a request-local map during fetch and scan.
Only a successful observer apply copies that map into version-1
`chain_observer_values` rows under the same wallet savepoint as normalized
transactions, retractions, inventory, coverage and freshness. `put` and
`remove` never commit independently.

The public JSON observer state stores only Kassiber's representation version
and canonical txids used for retraction. LWK's own bytes are not JSON-decoded,
logged, exported, exposed over desktop IPC, or returned to AI
tools. Unknown namespace versions fail with
`observer_state_rebuild_required`; clearing and rebuilding this derived state
does not alter authored transaction metadata.

LWK exposes one explicit fee output for the whole Elements transaction. When
every input belongs to the observed wollet, Kassiber can assign that fee to the
wallet row. For mixed-input transactions it instead records the exact wallet
delta with `amount_includes_fee=true`, keeps the whole transaction fee only as
graph evidence, and lets transfer/custody conservation require an explicit
component rather than charging the entire fee to one participant.

An explicit (unblinded) output paid to a wallet script has a public amount
and asset. LWK (0.18 through 0.20) lists it among the transaction's owned
outputs, and its later spend among the owned inputs, but leaves it out of
`WalletTx.balance()` and `Wollet.utxos()`. Kassiber adds those explicit owned amounts back into the
per-asset wallet delta and publishes an unspent explicit output in the
inventory with `raw.confidential=false`, so it is booked like a confidential
receipt or spend. A book synced before this correction is repaired by the next
ordinary sync, which re-projects every wollet transaction.

Elements consensus values are stored as integer 1e-8 base units for every
asset; Kassiber preserves that canonical unit even when an issued asset has
separate display metadata. The pinned binding declares
`WalletTxOut.wildcard_index() -> int`, so fixed-descriptor outputs do not expose
an optional-index state in this version. Forced rebuilds compare the backend
tip height with the persisted checkpoint before scanning, preventing a lagging
backend from retracting newer facts. `full_scan_checkpoint` keeps each observer
instance's `tip_height` and `canonical_txids` for this guard and the retraction
baseline while discarding scan caches such as `highest_used`.

## Manual observer inventory

### Descriptor parsing, derivation and branch management

- `kassiber/wallet_setup.py`: `normalize_wallet_material`,
  `parse_bsms_descriptor_record`, `_descriptors_from_json`,
  `_descriptors_from_text`, `_descriptors_from_slip132`, and bare-xpub
  rendering normalize ingress material.
- `kassiber/wallet_descriptors.py`: `load_descriptor_plan`,
  `enabled_script_branches`, `_promote_receive_only_to_multipath`,
  `branch_limits`, `derive_descriptor_target`, `derive_descriptor_targets`,
  `liquid_plan_can_unblind` and `liquid_blinding_secret` implement the current
  descriptor model and derivation geometry.
- `kassiber/core/sync_backends.py`: `sync_target_from_derived`,
  `resolve_wallet_sync_targets` and `detect_active_script_types` turn that
  geometry into backend scan targets.

Compatibility parsing may remain, but descriptors using supported BDK/LWK
routes must be validated as watch-only and converted once at the wrapper boundary. Kassiber's
manual derived-target list must not remain the production state engine for
those routes.

### Gap discovery and derivation coverage

- The former `scan_descriptor_targets` network gap walker and the
  Esplora/Electrum branches of `discover_descriptor_targets` are deleted.
  Supported BDK/LWK Electrum observers own gap discovery and chain position;
  Esplora uses `scan_compatibility_descriptor_targets` on its named route.
- `discover_bitcoinrpc_descriptor_targets` remains a local range calculation
  for the explicitly separate Bitcoin Core adapter; it performs no RPC call.
- `_highest_used_branch_index`, `_merge_highest_used`,
  `_bitcoinrpc_descriptor_end`,
  `_bitcoinrpc_descriptor_targets_for_checkpoint`, and
  `_bitcoinrpc_highest_used_from_details` maintain manual coverage state.
- `core.sync._negative_balance_rescan_gap_limit` and
  `_wallet_with_temporary_gap_limit` implement a second repair scan policy.

BDK/LWK replace this machinery for supported routes. Kassiber persists a
redacted coverage projection for inventory/ownership UI, not a competing scan
checkpoint.

The manual history/UTXO helpers are reachable through the named capability
routes in the matrix above: all Bitcoin/Liquid Esplora, Bitcoin address scripts,
Electrum custom CA, proxy, finite source-overlap filtering and the remaining
binding-specific timeout, TLS and descriptor-policy limitations. Esplora
authorization, custom CA and explicit insecure TLS settings are applied by
Kassiber's HTTP transport before connection on both chains.
Dependency-contract tests fail if an ordinary supported BDK route calls one of
those adapters or retries through one after a BDK error.

Multiple wallets can fetch in waves during an authorized sync: up to 21 at
once, and per backend host no more than its
[parallel-wallet limit](backends.md#parallel-wallet-syncs), one by default on
a public Electrum server. Each wallet keeps its own backend scope and
consent. Freshness workers check live job authority with the database owner
before continuing network work.
Publication still runs in wallet order inside the caller's write transactions.

### Esplora and Electrum history checkpoints

Esplora and its mempool alias send the SHA-256 digest of the script in
digest order, for Bitcoin and Liquid. Electrum reverses those bytes. The
first Esplora sync after upgrading fetches fresh histories before it can reuse
script statistics or use memberships as an absence baseline.

- Compatibility Esplora uses `esplora_scripthash_stats`,
  `esplora_stats_fingerprint`, `fetch_esplora_history`,
  `compatibility_esplora_records_for_wallet` and the
  `esplora_scripthashes` checkpoint map.
- Compatibility Electrum uses the local `ElectrumClient`, `electrum_call_many`,
  subscription statuses, history/header caches,
  `compatibility_electrum_records_for_wallet`, and the
  `electrum_scripthash_statuses` checkpoint map.
- `core.freshness` stores those backend-specific maps in
  `freshness_source_states.checkpoint_json`.

The dependency observer blob becomes the authoritative supported-route chain
state. The freshness checkpoint may retain scheduling metadata, but not a
parallel transaction/UTXO state machine.

### Transaction graph, confirmation and replacement state

- Bitcoin Esplora normalization lives in `record_from_bitcoin_esplora_tx`.
- Bitcoin Core replacement/retraction handling spans
  `fetch_bitcoinrpc_wallet_transactions`, `_bitcoinrpc_retracted_txids`,
  `_bitcoinrpc_normalized_graph`, `bitcoinrpc_records_for_wallet` and
  `bitcoinrpc_sync_adapter`.
- Electrum graph reconstruction spans `decode_raw_transaction`,
  `_normalize_electrum_bitcoin_graph_for_storage`,
  `record_from_electrum_tx` and
  `compatibility_electrum_records_for_wallet`.
- `transaction_graph_cache`, `core.imports.retract_wallet_records`, and
  transaction upserts persist the accounting projection.

For supported BDK/LWK routes, dependency canonical transactions and chain
positions drive confirmation, reorg and replacement deltas. Kassiber still
normalizes the resulting accounting rows and graph evidence.

Since `bdk_wallet` 3.2.1, BDK verifies the wallet-owned inputs of every
unconfirmed transaction in an update and drops one whose signatures do not
verify, together with the evictions it would cause, so a server cannot forge
a mempool spend of the wallet's coins. Taproot spends need every prevout;
Kassiber's Electrum translation already supplies the prevout of each input
(the equivalent of `bdk_electrum`'s `fetch_prev_txouts`), so only invalid
spends are dropped. A dropped spend produces no record until it confirms
(`bdk_drops_an_unconfirmed_spend_with_an_unverified_owned_input`).

`core.transaction_verify` reads that stored graph back (the row's own raw
graph, else a stored or cached reference; never a network lookup) and checks
it against the accounting rows: inputs minus outputs against the fee the
importer recorded, and each wallet's owned inputs and outputs, from the
ownership index, against that wallet's imported row of the txid. Its keychain
comes from the owning match's branch label (`receive`/`change` for derived or
inventory evidence, `unknown` for address lists).

### UTXO lifecycle

- `compatibility_esplora_utxos_for_wallet`,
  `compatibility_electrum_utxos_for_wallet` and
  `bitcoinrpc_utxos_for_wallet_name` construct current-output snapshots.
- `core.output_inventory.update_wallet_output_inventory` normalizes them,
  upserts `wallet_utxos`, marks missing outputs spent per source, and updates
  `wallet_utxo_refreshes`.
- `clear_wallet_output_inventory` and `clear_backend_output_inventory` remove
  derived state after material/backend changes.

The tables and safe presentation remain Kassiber-owned. Supported observers
must provide one complete output projection inside the atomic refresh result.

### Several keys in one wallet

A wallet can hold the public keys of several accounts (`config_json`
`more_keys`, up to 7 beside its first key). Wasabi, for one, keeps a SegWit and
a Taproot account. All keys join the wallet's one descriptor plan as further
branches (eight indexes per key), so a transaction that touches two accounts is
one movement of one wallet. There is no second or hidden wallet.

`wallets add-key`, `wallets keys` and `wallets remove-key` (daemon:
`ui.wallets.add_key`, `ui.wallets.keys`, `ui.wallets.remove_key`) work on
on-chain Bitcoin wallets that fill from files or keys. A wallet filled from a
file keeps its transactions, labels and tags when it gets its first key. From
then on the chain states amounts, fees and dates, and a file only adds what the
chain does not know. An export that states a send with the fee inside matches
the observed send with the fee apart.

**A missing key never changes a history.** Wasabi knows every account of its
wallet. With only its SegWit key, a round into the Taproot account would look
like money leaving. So where a Wasabi history states another net change than
the chain shows for the wallet's keys, the history's row stands, without a
chain observation. The sync counts such rows in `history_unexplained` and
`wallets keys` in `unexplained`. Adding the missing key resolves them on the
next sync. In the other order, importing the history into a wallet that lacks a
key is refused (`wallet_key_missing`) and nothing is written.

A bare extended public key does not say its address type. Without
`--script-type` the wallet watches all four instead of asking.

`wallets keys` lists `keys` (id, address types, whether the chain used it and
whether it is `removable`, never the key), the formats of imported `histories`,
`unexplained`, whether the wallet `takes_keys`, and the entry of the book that
is this wallet too (`twice`). The app shows them as **Sources** in the wallet's
Details tab.
`remove-key --all` leaves the imported history. If keys are the wallet's only
source, the command refuses and points to deleting the wallet. A single key can
go unless the wallet's history uses it, because the rest would misstate
payments between the accounts. Deleting a wallet removes its keys, histories,
coins and transactions.

### One wallet that arrived twice

A history imported beside the same wallet's keys, or two exports of one wallet,
start as two wallets: before the transactions are there, nobody can tell.
Processing the journals compares on-chain wallets that fill from files or keys
(`wasabi`, `custom`, `ledgerlive`, `descriptor`, `xpub`), in either order.

**What proves it.** A script or an output both show as their own. Or the same
net change in at least two transactions and half of the shorter history, with
at least one of them a spend; the fee counts however a source states it. The
other side of a payment between two own wallets has the opposite sign. Wasabi
states one change for all its accounts, so wallets of its accounts belong to it
when their changes in one transaction add up to it exactly, one of them spends
there, and it knows all they did until then. A copy an earlier run left out
names the row it repeats, which keeps a proof that has gone since.
Receipts alone prove nothing, because two wallets can be paid by
the same payouts. If all of them agree, `wallet_twice` only mentions it.

**An untouched entry dissolves.** It holds nothing but what its source brought:
no edit, exclusion, review, loan, pair or dismissed pair, attachment,
checkpoint, filed report, setting or account of its own, journal entry, or tax
fact the other entry lacks. Any table that refers to it and is not known to
come from a source counts as touched. The other entry keeps its rows as they
are and gains the source. A transaction both have stays as that entry states
it; the others move over, and the next sync attests them. `journals process`
lists it in `wallets_joined`. The youngest entry goes first. Archived entries
do not join, nor does one that states a transaction differently, has rows
without a transaction id, or has a source the other cannot take. One difference
is known and stands: Wasabi's own figure against keys that miss an account.

**Coins never count twice.** Entries that stay apart are still one wallet, and
one of them speaks for it: its row counts, and the other copy is left out with
an audited edit (`counted_once` in the result). The journals keep lots per
entry, so a receipt in one and its spend in the other would not meet.

- The keys speak first, all accounts together. A Wasabi history speaks before
  keys that miss an account, a complete history with reviews before keys
  without any. Then comes the longest history.
- A row without a transaction id is the one with the same time, direction,
  amount and fee, one for one.
- A classification, price or tax treatment the owner stated on the copy goes
  into the blank field of the counted row as an audited edit, and follows when
  the owner changes it there. The owner's own later word on the counted row
  stands. A price from a file fills a blank as well, and so does a kind
  that decides the tax, such as `income` or `gift`. A contradiction, or a loan mark or custody review that only the copy has,
  blocks the reports (`wallet_twice_conflict`) until the owner states both
  alike or clears one.
- Excluding the copy that counts excludes the transaction.
- The choice is made again at every run, so a copy counts again when its
  counterpart goes away. Archiving an entry changes nothing.
- Transactions only one entry has count there. A spend among them can miss the
  lots of a receipt that counts in the other entry; it then waits in review
  (`insufficient_lots`). Importing the newer file into the entry that counts
  settles it.
- An address the keys watch leaves the file's coin list. An entry with copies
  shows its book balance: what only it has.

Reports note the pair (`wallet_twice`, a warning). `wallets merge --wallet W
--into W2` (`ui.wallets.merge`) joins them on request. It also accepts an entry
the journals booked, because its journal entries are derived again. Otherwise
it answers `wallet_in_review`: add the key or import the file of one to the
other, then delete the first.

Books processed before this rule are marked stale once when a file wallet
shares a movement with another on-chain wallet (`same-wallet-history-v1`).

Exchange accounts are matched when they are imported
([imports](imports.md#import-runs-and-rolling-one-back)). Two wallets that both have keys are told
apart by their scripts, and BTCPay wallets by
[their own rules](custody-resolution.md#btcpay-on-chain-wallet-history).
Address lists, Samourai, Silent Payments and Liquid wallets are not compared.

### Derivation ownership and source overlap

- `core.ownership.build_owned_index`, `_seed_from_inventory`,
  `_seed_transaction_outpoints`, `_derive_wallet_into_index`, `classify_txid`
  and `identify` build the local ownership graph from current/spent inventory,
  exact stored receive observations, local transaction graphs, address lists,
  and active/retired policy derivation.
- `core.source_overlap._descriptor_config_scripts`,
  `scripts_from_sync_state`, `detect_profile_source_overlaps`,
  `filter_sync_state_for_canonical_owner` and
  `apply_address_list_overlap_repairs` decide canonical source ownership.
- Durable wallet-policy epochs retain new rollover material and its observed
  scan coverage. Legacy inline `ownership_history` remains read-only compatible.

When two wallets watch the same finite script, one canonical wallet owns it:
non-deprecated first, then descriptor/xpub/silent-payment kinds, then the
strongest evidence (output inventory or stored descriptor horizon, address
list, sync target), then a wallet with active transactions, then label and id.
`_overlap_payload` aggregates each wallet's flags across all its sources, so
the indexed prefetch, Esplora's online re-filter and the publish re-check name
the same owner whatever order they read the sources in. With a duplicated
descriptor the owner syncs the shared scripts and imports each payment once;
the other wallet reports `skipped` ("all sync targets are already covered by
canonical wallet sources") or syncs only its own scripts. Ownership that
changes between prefetch and publication within one operation (an earlier
wallet's import gives it activity) refuses `source_overlap_retry`, and the
retry converges. Books synced before this rule, where Esplora imported a
shared payment into neither wallet or Electrum refused on every retry, are
repaired by the next ordinary sync: the owner's never-fetched shared scripts
have no stored history, so they are fetched in full
(`tests/test_source_overlap_owner_order.py`).

Kassiber keeps ownership policy. BDK/LWK replace manual supported-route
derivation and supply coverage/output facts; they do not decide beneficial
ownership or source precedence.

The dependency observers intentionally do not scan a complete descriptor and
then filter accounting rows after the fact. A mixed-input transaction can span
allowed and excluded scripts while carrying one indivisible network fee;
dependency-wide canonical txids also cannot directly drive filtered
retractions, and branch coverage cannot describe arbitrary excluded scripts.
Until those accounting-ownership semantics are explicit and adversarially
tested, finite overlap keeps the pre-connect compatibility route. Consolidating
duplicate wallet sources into one canonical wallet is preferable where
possible.

### Liquid decoding, unblinding and state

- `wallet_descriptors.normalize_descriptor_text`, `liquid_plan_can_unblind`,
  `liquid_blinding_secret` and `decode_liquid_transaction` provide current
  parsing and secrets.
- `_liquid_utxo_record_from_output`, `liquid_output_amount_asset_id`,
  `record_components_from_liquid_tx`,
  `compatibility_esplora_records_for_wallet` and
  `compatibility_electrum_records_for_wallet` manually fetch, decode, unblind
  and correlate Liquid inputs/outputs only on named compatibility routes.
- `wallet_policy_asset_id`, `liquid_asset_code`, and the DB compatibility
  backfills map policy-asset identifiers to `LBTC`.

`liquid_blinding_secret` derives the branch exactly as
`derive_descriptor_target` does, so the unblinding key always belongs to the
address the wallet hands out. Until round 14 a fixed (non-ranged) branch such
as `elwpkh(xpub/0/7)` or a view key `xprv/0/7` skipped `derive(0)` and was
tweaked with the account key's script, so every confidential output to it
failed the compatibility sync (`Failed to decode Liquid output`), for SLIP-77
and `ct(<key>, ...)` alike. That failure rolled the whole sync back, so an
affected book holds no partial state: its next ordinary sync fetches and
unblinds the history (`LiquidBlindingSecretTests`).

LWK is the authoritative supported Electrum-route wollet state and unblinding
engine. Private view/blinding material stays inside SQLCipher and must never
enter logs, diagnostics, audit packages, AI tools or daemon/event payloads.

## Descriptor ingress inventory

All ingress paths must pass one watch-only capability validator before storage
or network access:

- CLI `wallets create` and `wallets update` via
  `core.wallets.parse_wallet_config`, including `--descriptor-file`,
  `--change-descriptor-file`, stdin/fd material and config JSON/files.
- Desktop/daemon `ui.wallets.create`, `ui.wallets.update` and
  `ui.wallets.preview_descriptor` share validation with the local
  `ui.wallets.read_public_export` review. The latter runs a bounded reader
  before returning a canonical policy and derived addresses to the desktop.
- Core/Sparrow descriptor exports, supported coordinator policies and
  plaintext BSMS descriptor records use `kassiber_wallets::material`.
  BSMS requires a matching first address and respects path restrictions.
  BSMS and the isolated public reader are Bitcoin-only. Generic descriptor
  preview and save also support Liquid. JSON chain and network declarations
  must match the selected wallet, including when a network name such as
  `main` is shared. Only Bitcoin accepts `bitcoin_network`. A Liquid
  descriptor can contain a private view key in its blinding slot.
- [Smart Import](smart-import.md#wallets-with-a-password-or-passphrase)
  reconstructs a public policy from a plain export or, in the isolated
  reader, from a mixed JSON wallet. Desktop setup reviews it again.
- `ui.wallets.configuration` previews public accounts, including those an
  explicit USB or QR read supplied, and rechecks the reviewed branches before
  it creates a descriptor wallet.
- Bare xpub/tpub plus explicit script types and SLIP-132 ypub/zpub/upub/vpub
  compatibility input. Desktop Bitcoin import requires an address type for a
  bare key. It never triggers `ui.wallets.detect_script_types`. Where detection
  is explicitly requested, Esplora probes one script type at a time. A failed
  probe stops detection and returns the manual fallback with its reason.
- Samourai/Whirlpool public source sets via
  `core.samourai.import_samourai_wallet_group`, explicit descriptor sources,
  and account-xpub rendering.
- Bull Bitcoin wallet CSV connections are file import/enrichment routes; any
  descriptor material added by a future Bull Bitcoin export must use the same
  validator rather than bypassing wallet setup.
- Legacy/custom importers that populate `wallets.config_json` or call
  `create_wallet`/`update_wallet`, including compatibility source files.

Spending-private Bitcoin or Liquid descriptor material is rejected. Liquid
private blinding/view keys are allowed but classified as sensitive.

### Repair an older raw BSMS record

Older CLI configuration files and direct descriptor writes could store a
coordinator record verbatim. The loader used its policy without checking the
first address. Wallets already stored as expanded descriptors with
`descriptor_source` set to `bsms` have no coordinator address to recheck and
need no conversion.

If `wallets get` shows an invalid descriptor after the upgrade, verify the
original policy and first address independently with the coordinator. Keep
the existing wallet ID. Prepare a private local JSON file with `descriptor`
set to the corrected four-line BSMS record, using JSON newline escapes.
For an older record with a separate change override, preserve that effective
branch. You can instead supply the exact expanded `descriptor` and
`change_descriptor` with `synthesize_change` set to `false`. For a receive-only
policy use `null` for `change_descriptor`. Keep the file out of logs and
shared folders.

Run `kassiber wallets update --wallet <id> --config-file <private-file>`.
The update validates the replacement normally and compares it with the
stored policy under the write lock. Chain, network, gap limit, branch
numbers, selectors and canonical descriptors must match. A failed comparison
leaves the record untouched. The previous record remains in local policy
history. As with other configuration changes, check the wallet again and
explicitly resync when ready to refresh its observation state.

## Watch-only enforcement

Phase 2 centralized the spending-key boundary, which the Rust backend keeps in
`crates/wallets/src/descriptors.rs` (plans) and `material.rs` (wallet-export
intake); the description below names the Python functions it ported. Wallet-export normalization performs a
best-effort parsed-key preflight without breaking placeholder-only legacy
exports; `load_descriptor_plan` performs the authoritative strict parse and
checks every spending key before derivation or network access. The check covers
primary and separate change descriptors, nested descriptors, multisig,
multipath, WIF and extended private keys. A value in the nominal `xpub` field
is parsed as untrusted key material even when the rest of that config is too
incomplete to form a plan.

Rejected material raises the stable
`wallet_spending_private_material` error with a secret-free remediation hint.
The error never includes the submitted value in its message, hint or details;
CLI and daemon envelopes preserve that code. Stored unsafe configurations are
not neutered or migrated: descriptor preview, wallet update and backend sync
fail closed. Liquid descriptor spending keys must be public, while private
SLIP-77 blinding/view material remains accepted inside SQLCipher. Silent
Payments retains its narrower exception for private scan material and rejects
private spend leaves, including leaves nested in spend-key expressions.

## Atomic chain refresh boundary

Every Electrum raw transaction is checked against its requested txid before
use, including wallet histories, batched and lazy parent fetches, Liquid output
inventory, and on-chain ownership verification. Bitcoin txids exclude witness
data; Liquid uses its native transaction identity. A mismatch refuses with
`invalid_observation`. Bitcoin stored graph version 2 rebuilds earlier graphs
on the next explicitly requested sync, so an unverified old cache cannot bypass
this check. Opening a book or reading status does not initiate that refresh.
Malformed, truncated, or trailing transaction bytes and parser failures also
refuse with `invalid_observation`; complete serialization must match the bytes
received before their transaction identity is used.

Bitcoin compatibility Electrum treats the coinbase null outpoint (all-zero txid
and output index `0xffffffff`) as issuance, with no previous transaction to
fetch or attach. It still imports the observed receipt; this adds no custody or
tax classification. `tests/test_electrum_coinbase.py` pins both prefetch and
graph normalization, including an ordinary output index on a zero txid.

Phase 3 routes single-wallet refresh, `--all`, and daemon freshness through the
same `_apply_wallet_sync_atomically` primitive. Chain discovery, source-overlap
preflight, backend fetching, retry/backoff and any widened negative-balance
repair scan finish before the coordinator opens its per-wallet savepoint. The
coordinator supplies only `commit=False` hooks; it alone releases, rolls back
and commits the local application.

Within that savepoint the ordered apply stages are observer persistence,
authoritative retractions, normalized transaction insertion (including the
stored graph evidence), output inventory, derivation coverage, wallet sync
metadata and the freshness checkpoint. The observer and coverage hooks are
explicit seams for the Phase 4 store and do not expose dependency objects to
CLI or daemon layers. If any stage or cancellation check fails, every local
write rolls back and the request-scoped observer discard hook runs. `--all`
then records a redacted error for that wallet and continues without disturbing
already committed wallets.

Freshness progress callbacks use the same SQLite connection and historically
committed their progress rows. Network workers synchronously route progress and
cancellation checks to the thread owning that connection, including isolated
single-wallet jobs and widened repair fetches. The BDK and LWK Electrum
transports run those checks around each request and batch chunk, and the
compatibility observers at their protocol stages and per fetched record, so
they stay cheap: cancellation, consent, the job, the book context, the wallet
row, its backend and the book's network scope. The full observer revalidation
(descriptor plan, checkpoint and observer state) runs once per job before
publication, which refuses stale inputs without writing. A negative-balance
rescan inside the publication savepoint checks consent, cancellation and the
book before it starts, and only cancellation between its requests.
Network progress is emitted during preparation;
commit-capable progress callbacks are suppressed during local apply so they
cannot invalidate the wallet savepoint. Deterministic fault injection covers
all six state boundaries and compares the exact before/after database state.

The boundary in this phase is the on-chain backend refresh path that the
BDK/LWK migration will consume. File, BTCPay, Core Lightning and LND ingestion
retain their existing source-specific orchestration; they use `commit=False`
when invoked by the shared wallet coordinator, but their transport-specific
fetch/apply decomposition is outside the chain-observer contract. Core
Lightning sync runs only over local `lightning-rpc` access: a commando
backend (rune, commando peer, or `cln://commando` URL) is refused before
`lightning-cli` starts, because `lightning-cli` takes the rune only in argv
([details](backends.md#core-lightning-read-only-sync)).

## Cross-platform packaging checkpoint

Phase 1 retained `macos-15-intel`, both Apple sidecars, and the universal
Tauri target, with the Intel sidecar platform-marked out of LWK 0.18.0 (no
macOS x86_64 wheel) and routed through the named Liquid compatibility
observer. That asymmetry is why Intel macOS packaging was dropped in 2026-07:
macOS builds are now arm64-only, and every packaged platform (macOS arm64,
Linux x86_64, Windows x86_64) bundles both BDK and LWK. The compatibility
observer remains for configurations the lwk binding cannot represent and for
source installs without the wheel.

## Production cleanup inventory

The migration removed the former `scan_descriptor_targets` gap engine and the
network branches of `discover_descriptor_targets`, together with their test-only checkpoint/gap
fixtures. The surviving manual fetchers are named `compatibility_*` and can be
reached only after a capability reason is selected before connection. All
Esplora descriptor routes now use these helpers because the pinned SDK HTTP
clients cannot enforce the approved endpoint and proxy route. Address
lists report `observer_route=bitcoin_script`, Core reports
`observer_route=bitcoin_core_rpc`, and Silent Payments reports
`observer_route=silent_payments`; these are first-class responsibilities rather
than failed BDK attempts. Bitcoin Core range/import logic, Silent Payments,
protocol decoding, HTLC evidence,
normalization, and Kassiber's ownership/tax domain logic remain intentionally
separate.

A Silent Payments scan publishes with observer authority only when the
scanner reports it complete (`silent_payment_scan_complete`) and every record
carries its confirmation time, whichever backend served it
(`core.sync.silent_payment_scan_authoritative`). Bitcoin Core RPC reaches the
scanner through the ordinary adapter path, which granted authority to every
Core scan until round 14; an incomplete scan there now publishes without it,
like the compatibility route's (`test_core_rpc_scans_are_authoritative_only_when_complete`).

Descriptor configurations that BDK/LWK cannot faithfully express, including
all Esplora HTTP routes, remote-DNS Tor, custom CA/auth and binding-specific
custom timeouts, use
`observer_route=compatibility` with an explicit
`observer_compatibility_reason`. CLI/daemon payloads retain both fields and the
desktop refresh summary displays the reason.

The required Linux `chain-observers` CI job is path-aware for observer,
descriptor, sync, persistence, dependency, and regtest changes. The Rust
sidecar links both pinned crates statically on every packaged platform.

## Existing test inventory

The Rust observers are tested in `crates/wallets`: `bdk/tests.rs`,
`lwk/tests.rs` and `fetch/tests.rs` (route reasons, the compatibility
fetchers, Core and Silent Payments), and the observer-state and publication
tests. The regtest lanes ([testing](testing.md)) keep the live
restart, reorg and replacement checks. The list below is the Python
inventory at the time of the migration (historical; see the note at the
top):

- Descriptor parsing/derivation: `tests/test_wallet_setup.py`,
  `tests/test_wallet_descriptors.py`, `tests/test_wallet_config_multi_script.py`,
  `tests/test_daemon_descriptor_preview.py`, and daemon smoke descriptor flows.
- Sync/discovery/checkpoints: `tests/test_sync_backends.py`,
  `tests/test_sync_backends_legs.py`, `tests/test_daemon_detect_script_types.py`,
  and `tests/test_source_overlap.py`.
- HTTP route policy: `tests/test_bdk_observer.py` and `tests/test_lwk_observer.py`
  reject SDK Esplora before client construction; `tests/test_proxy.py` exercises routing,
  redirects and TLS with fake transports. The live observer oracle retains
  semantic restart/reorg/replacement comparisons with compatibility Esplora
  and native Electrum; it does not assert native Esplora usage.
- RBF, reorg and replacement: Bitcoin Core conflicted/retracted/checkpoint
  cases in `tests/test_sync_backends.py`, live RBF/reorg assertions in
  `tests/integration/test_live_bitcoin_core_regtest.py`, regtest tapes, and the
  `spending_rbf_replaced_payment` full-demo operation.
- Output lifecycle: `tests/test_output_inventory.py`, Esplora/Electrum/Core
  UTXO cases in `tests/test_sync_backends.py`, and live Core/demo assertions.
- Ownership and overlap: `tests/test_ownership.py`,
  `tests/test_ownership_transfers.py`, `tests/test_rp2_ownership_transfers.py`
  (ownership-derived moves through the tax engine, named before it replaced
  RP2), and `tests/test_source_overlap.py`.
- Liquid: `tests/test_liquid_electrum_sync.py`, Liquid cases in
  `tests/test_wallet_descriptors.py`, `tests/integration/boltz_liquid_regtest.py`,
  and the Elements-backed `demo-full` lane.
- Persistence/atomicity: importer `commit=False` tests, freshness tests,
  output-inventory refresh tests, sync prefetch/savepoint tests, observer-blob
  rollback/restart reconstruction, and forced rebuild of unknown versions.
- Packaging: `.github/workflows/prerelease-binaries.yml` packaged descriptor
  smokes, the RP2-free journal run in `tests/test_tax_engine_backend.py` and
  the product import guard in `tests/test_tax_oracle_imports.py`, Homebrew
  cask rendering tests, Tauri supervisor sidecar tests, and the quality-gate
  workflow validation.

## Required migration proof

Each new route needs dependency API contract tests, privacy/egress routing
tests, deterministic normalization fixtures, old-versus-new comparison only in
tests, regtest confirmation/RBF/reorg/restart coverage, fault injection around
every apply stage, and packaged-binary smoke on each supported release target.
Compatibility routes remain narrow, named and tested; unsupported
configurations are never described as migrated.

The plan-21 Rust port's native fetch assembler for the single-wallet Bitcoin
descriptor scope runs native BDK on ordinary Electrum and the named
compatibility route on Esplora. Its preparation and publication matched
Python across the fixture/restart/reviewed corpus; see the historical
[native fetch handoff](rust-shell.md#bitcoin-native-fetch-assembly-r5).

### Rust compatibility cache anchors

The native compatibility adapters also apply the tip-identity rule above.
Esplora reads `/blocks/tip/hash` before history statistics and persists its
canonical hash in the private checkpoint. Electrum subscribes to the current
header before script statuses and persists SHA-256 of the full header.
Changed, unavailable or malformed anchors disable reuse of nonempty histories;
Electrum additionally clears header timestamps and republishes unchanged
history rows while retaining validated transaction graphs. Empty Electrum
histories remain reusable under the reference's null-status rule. Reused graph
normalization retains integral sat fields and existing inline previous outputs,
including when decoder fields were serialized as JSON floats.

These reads use only the existing `kassiber-net` HTTP/Electrum routes after the
acquisition action's consent, scope, cancellation and offline checks. A tip
failure grants no absence authority. No product route or background feature is
enabled by the cache change. The live compatibility sequence oracle covers
same-height reorgs, unchanged tips and missing legacy anchors on both protocols.

### Rust wallet-sync service boundary

`kassiber-wallets::sync` now selects wallets and joins native preparation to
atomic publication. It preserves explicit versus `--all` selection, label
ordering, deprecated-wallet filtering, force-full scans, per-wallet error
isolation and successful freshness/journal-staleness publication. The supported
backend path still requires a profile with one Bitcoin descriptor wallet; other
backend/source shapes refuse during inert construction. Local no-source wallets
retain their skip result and book-network guards.

The service has request-bound consent and revalidates book, wallet, backend,
network and observer inputs before preparation and publication. Cancellation,
revocation and offline changes roll back every publication stage. The CLI
`wallets sync` does not refresh journals after sync, as Python's did not; it
writes the journal-staleness marks. The daemon's `ui.wallets.sync` runs
through the freshness queue (`crates/daemon/src/freshness/product.rs`). At
the port, a live oracle compared complete Python and Rust CLI envelopes and
every normalized table, with zero supported-shape fallbacks.

### Rust Liquid observer

The plan-21 Rust port runs Liquid descriptor wallets on `lwk_wollet` 0.20.0
over Kassiber's own Electrum client, with the Python binding's store values,
so books the Python backend wrote restore. Every compatibility reason above
refuses natively before connecting. See [Rust Liquid sync](rust-liquid-sync.md) for the step
inventory, egress sequence, refusals and the Python reference fixes it
prompted.
