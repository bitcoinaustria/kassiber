# Understanding movements and resolving quarantine

Kassiber should follow the owner's Bitcoin across every connected watch-only
wallet. A verified movement is a custody fact; a missing price or earlier cost
basis is a separate accounting problem. Connecting all relevant wallets gives
the interpreter more evidence, but never proves that the owner has no other
wallets.

## One path from observation to report

1. Wallet adapters observe transactions and outputs. Native chain sync records
   closed provenance bound to the normalized graph and exact wallet quantity.
2. `CustodyJournalBuilder` combines the current observations, ownership index,
   channel lifecycle and reviewed custody components.
3. The custody interpreter proposes exact quantity claims. The arbitrator
   checks ownership, scope, conservation and competing claims once.
4. The finalized projection supplies selected movements and external events to
   the [tax engine](tax-engine.md). Reports, graphs and AI read the resulting
   stored projection.

When an explicit blocker holds a connected selected custody path, every
dependent quarantine names the complete set of explicit roots in that path
in sorted `blocked_by_transaction_ids`. An explicit root can itself connect
another root to a dependent; propagation continues through it until no origin
set grows. Unconnected blockers are excluded.

When an explicit blocker holds a connected selected custody path, every
dependent quarantine names the complete set of explicit roots in that path
in sorted `blocked_by_transaction_ids`. An explicit root can itself connect
another root to a dependent; propagation continues through it until no origin
set grows. Unconnected blockers are excluded.

An export's transaction hash can identify an event, but graph-shaped imported
JSON cannot impersonate a native observer, and a supporting import cannot erase
one either: enrichment updates prices and still-empty metadata columns while an
observation under a closed provenance commitment stays intact. Provider IDs, matching amounts and
nearby timestamps remain candidate evidence. A reviewed component can supply
missing historical meaning with explicit quantities and durable provenance.

Swap and refund candidates cannot connect known different Bitcoin network
domains. Provider-ID and refund-funding uniqueness is checked within compatible
networks; unknown-network duplicates remain competing evidence rather than
promoting a candidate to exact. Payment-hash cardinality uses the same compatible
population before occupancy and pair dismissals. A native HTLC route that still
has several possible payment records receives `native_transition_ambiguous`;
it cannot fall through to an arbitrary disposal and fresh acquisition.
This also applies to time/amount suggestions
used by report-readiness checks. A pair dismissal with an expiry stops
vetoing a native route from that instant on. Each journal build reads the
clock once, at its start, and judges every dismissal against that one
instant, so unchanged inputs at the same instant give the same projection.

Missing-wallet discovery uses the same explicit inbound classification and
user override precedence as the accounting adapter. A classified purchase or
income receipt is not an unexplained custody return merely because its wallet
is a postmix wallet. Search-capacity limits cannot turn already-disqualified
external sources back into custody holds; genuine unresolved sources remain
held when their search is incomplete. Notes and taxability flags do not
establish an external origin.

## Automatic evidence and remaining boundaries

| Situation | Result |
| --- | --- |
| Same scoped transaction observed by both own wallets, exact quantities | Automatic MOVE; no manual pairing required. |
| A custodial platform's movement row (21bitcoin, Binance, Bitcoin.de, Bitfinex, Bitpanda, Bitstamp, Bitvavo, Bull Bitcoin, Coinbase, Coinfinity, Coinos, Kraken, Pocket Bitcoin, River or Strike; never a trade or a row its typed data marks off chain) names the txid of owned wallets' observed receipts, and its amount is exactly their owned outputs (one or several, in one wallet or split across several) | Automatic MOVE per receiving wallet with the `exchange_txid_exact` evidence; see [exchange withdrawals](#exchange-withdrawals-that-name-their-txid). Anything less exact keeps today's hold or candidate. |
| An owned wallet's observed send names the txid of one such platform's deposit row, and the deposit credits exactly everything the send moved out of the book | Automatic MOVE with the `exchange_txid_exact` evidence; see [exchange deposits](#exchange-deposits). Anything less exact keeps today's hold. |
| A custodial platform's withdrawal or deposit row names no usable txid, and exactly one owned observed row matches it by exact amount and time (and that row matches no other platform row) | Automatic MOVE with the `exchange_amount_time_unique` evidence; several candidates hold the platform row as `exchange_transfer_ambiguous`; none leaves today's presumed disposal or acquisition. See [exchange movements without a txid](#exchange-movements-without-a-txid). |
| A platform row's counterpart is a record, not an observation: an own wallet's file-imported row (Ledger Live, Wasabi, BTCPay export, Bull wallet, generic import) naming a valid txid, or another platform wallet's movement row; both name the same txid and the exact principal, or the platform row names none and the record is its only exact amount-and-time candidate | Automatic MOVE with the `exchange_recorded_counterpart` evidence, after the observer-backed rules and only among the rows they left free; several candidates hold as `exchange_transfer_ambiguous`. See [recorded counterparts](#recorded-counterparts). |
| A custodial platform's Lightning withdrawal or deposit row and one of the owner's Lightning wallet rows (LND, Core Lightning, Phoenix, NWC, BTCPay Lightning ledger, Bark), or two of the owner's Lightning wallet rows in different wallets, name the same settled payment hash, in opposite directions, for exactly the same principal (the receipt without a fee of its own unless a platform paid it), and at least one hash comes from an adapter | Automatic MOVE with the `exchange_lightning_hash` evidence; a hash naming more rows holds them as `exchange_lightning_hash_ambiguous`. See [exchange Lightning payments](#exchange-lightning-payments). |
| A BTCPay Bark on-chain send (`send-onchain`, `offboard`, or `onchain-send`) names the txid of owned receipts whose owned outputs, in one wallet or split across several, add up to exactly its principal; or an owned wallet's observed send pays exactly a Bark `onchain-receive` | Automatic MOVE with the `bark_txid_exact` evidence; see [exchange withdrawals and Bark sends](#exchange-withdrawals-that-name-their-txid) and [Bark deposits](#exchange-deposits). A Bark row against a platform or file-imported row of the same txid is a [recorded counterpart](#recorded-counterparts). Anything less exact keeps today's hold or candidate. |
| A BTCPay on-chain wallet source's row the sync wrote (row-bound provenance) and owned observed rows of the same transaction prove it exactly: a send whose net debit is the owned outputs (one or several wallets) plus the graph's miner fee, or a receipt that is everything an owned send moved out of the book | Automatic MOVE with the `btcpay_txid_exact` evidence, split across the receiving wallets, the miner fee booked once. See [BTCPay on-chain wallet history](#btcpay-on-chain-wallet-history). |
| A BTCPay on-chain wallet source's send (BTCPay states only its net debit, usually with the fee inside) names a transaction another wallet of the book names (an observed receipt, an exchange deposit, a file record), and no rule links it | Held as `btcpay_send_unproven`, the other rows as `transfer_pair_dependency_blocked`; never a disposal beside new acquisitions. A send naming a transaction no other wallet names stays a payment. See [BTCPay on-chain wallet history](#btcpay-on-chain-wallet-history). |
| The recipient synced first and its native inputs imply a missing debit from another connected wallet | `ownership_transfer_source_missing` holds the receipt until the sender's history is available. It does not invent a new acquisition or an absent debit. |
| A collaborative transaction returns a wallet's entire contribution while another participant funds the recipient or pays the fee | Complete native wallet-net evidence rules out a missing debit. A proven zero-movement observer row is non-economic; foreign-paid fees are not attributed to the owner. |
| An address list and a later descriptor overlap on some receipt outputs | Complete current native evidence and canonical script ownership apportion the receipt once per output. Imported rows remain unchanged. Incomplete or conflicting evidence produces a targeted quantity hold. |
| Wallets disagree on confirmation | The newest closed observation determines the physical transaction's state. Equal-time disagreement remains pending; an older confirmed row cannot override a newer unconfirmed observation. |
| Known owned scripts/outpoints explain a fan-out or consolidation | Automatic conserving allocations where the complete native proof is available. |
| Multiple own source and destination wallets in one fully owned transaction | Automatic N:M allocations, with one network fee, when all inputs/sinks and amounts reconcile. The FIFO cells are accounting allocations, not physical tracing of individual satoshis. |
| Collaborative transaction with foreign participants and a complete, exactly conserving set of own wallet movements | Automatic own-wallet allocations when current native graphs prove every own contribution and receipt. Foreign participants' fees do not become the owner's fees. |
| A same-block `A → B → A → C` sequence | Native input references establish order before wallet-based hints; a wallet round trip is not a blockchain cycle. |
| Rows that share a timestamp (exchange fills in one second, one block) | Composition and the tax projection keep the data's [same-time order](tax.md#same-time-order): block height, file position, external id, then content. A random row id never decides which lot a disposal consumes. |
| Zero-value inbound placeholder beside a real receipt | Does not compete with the positive receipt. |
| Unrelated export receipt with a different canonical stored txid | Does not make an owned receipt ambiguous merely because its provider ID differs. |
| Complete, conflict-free native HTLC claim or refund linking two own endpoints | Automatically interpreted during journal processing when its fee timing is representable. No authored review is created; the existing book policy determines the tax projection after matching. |
| Proven HTLC route with a principal shortfall across different dates | Targeted fee-timing quarantine. Assigning every later refund/claim fee to the funding date could put it in the wrong reporting period. The candidate remains visible. |
| Provider-only swap evidence, ambiguous HTLC route or incomplete funding amount | Remains a review candidate. A link alone does not prove that it covers both complete wallet rows. |
| Only some N:M destination receipts have synced | Remains unresolved until the destination population is complete; recorded and synthesized receipt paths must not overlap source allocations. |
| Incomplete input ownership, unknown Liquid amounts, duplicate receipts, unexplained own residual | Review remains necessary. Connecting a missing wallet or completing sync may provide the missing facts. |
| Proven custody movement with missing acquisition basis or required fee price | Custody remains understood; tax reporting can still be blocked until the accounting evidence is supplied. |
| A Bisq escrow leg whose Funds > Transactions row names the txid of exactly one owned observed row, with the observed debit equal to Bisq's net amount | The Bisq import authors the pair (`provider_txid`, authored source `import`) and allocates the stated miner fee as a reviewed network fee; an edge the owner unpaired or dismissed is never paired again. See [Bisq](../exchanges/bisq.md). |
| A Bisq trade the import cannot shape (mediated, arbitrated, or inconsistent) | `bisq_trade_review_required` holds every transaction its exports name until a custody review covers it or it is excluded; no deposit books as a disposal. |

For HTLC claim/refund observations, LWK and Bitcoin Core RPC retain a small
non-secret attestation after inspecting the witness. The matcher requires
current closed provenance from the matching observer, one canonical funding
input and the existing whole-row coverage checks. Merely copying the
attestation into an import does not establish proof.
It does not add witnesses or preimages to normalized transaction `raw_json`.
LWK's existing opaque dependency state is a separate storage boundary.

An unchanged sync still invalidates journals if its newly published observer
authority or effective confirmation changes the accounting inputs. Refreshes
with the same facts keep journals current; timestamp updates alone do not
trigger a rebuild.

## Exchange withdrawals that name their txid

A custodial platform's withdrawal row is the platform's statement, not an
observation, so on its own it never carries basis: a same-txid pair of that
row and an observed receipt is held as `recorded_transfer_authority_conflict`.
A board, offboard or exit the coinos v3 import stored (a file row naming the
Savings wallet's txid, carrying the importer's reserved raw mark) is held
the same way, and the observed leg with it as
`transfer_pair_dependency_blocked`, so neither books alone until a review
pairs them ([coinos v3](coinosv3.md#links-to-other-wallets)).
The owner decided (D2, 2026-11-09) that one statement is exact enough to
book without review, and (2026-11-30) that one payout paying two or more of
the owner's wallets books as one transfer split across them when the owned
outputs add up exactly to the platform row. The journal books a transfer
between the owner's own accounts when all of these hold:

- the platform wallet is a custodial platform or broker wallet, the same
  kinds [without a txid](#exchange-movements-without-a-txid) links (`KINDS`
  in `crates/custody/src/interpretation/platforms.rs`, one registry for both
  rules since 2026-12-01, so a Bitstamp or Bitvavo row naming a valid txid,
  such as a generic import's, books like a Strike row instead of being held),
  whose row is a movement (the amount-and-time rule's kinds below, never a
  trade or fee) and whose typed data does not mark it off chain (the same
  Lightning, internal-transfer and rail markers as below),
  or a BTCPay Bark wallet sync (`custom` wallet configured with
  `sync_source = btcpay`, `payment_method_id = BTC-ARK`, and matching
  `store_id`, outside file import batches, carrying row-bound Bark sync
  provenance and `raw_json.source = btcpay_bark_wallet`, `part = principal`,
  `kind` in `send-onchain`, `offboard`, `onchain-send`, with
  `amount_includes_fee = false`, and no decision of the owner's on either
  row (the amount-and-time rule's: a kind, taxability, Austrian regime or
  category of their own, or an applied commercial document); generic file
  imports cannot claim Bark authority);
- its outbound row names a typed txid (or, for Bark on-chain sends, a valid
  64-hex `transaction_hash`), and it is the only outbound row and the only
  platform row in the book with that canonical `(chain, network, txid,
  asset)` scope; every other row with that scope is an inbound receipt with
  current observer authority, each in a different wallet other than the
  platform's;
- every receipt has a complete, fully valued graph (non-empty inputs with
  previous output scripts, every output with its script and satoshi value,
  and no evidence conflicts) with that txid, no input owned by the book, and
  no output owned by two wallets; the receipts show the same owned outputs.
  A graph stored without its own txid (compatibility Electrum verifies the
  fetched bytes against the txid it asked for) is bound by the row's typed
  txid, and a float `value_sats` counts only as an exact copy of the
  output's integer `value`, so every backend books alike;
  a Bitcoin Core receipt gets its input values from Core's block undo data
  when such a send names it ([Core RPC](backends.md#bitcoin-core-rpc));
- the wallets owning those outputs are exactly the receiving wallets, each
  receipt equals the sum of its own wallet's owned outputs in msat, and all
  owned outputs together equal the platform or Bark row's principal, by the
  source's convention below (outputs the book does not own, such as other
  customers' payouts in the platform's batch, are not counted);
- when the platform row names the address it paid (the importers' shared
  `_kassiber_address` marker, or a provider column holding a Bitcoin
  address: Binance and Bitvavo `address`, Bitcoin.de `BTC-Adresse`, Strike
  and River `Destination`, Coinbase `to.address`), one of the matched owned
  outputs pays that address's script on the book's network (they add up to
  exactly the row, so the row's whole amount still reached the owner). A marker that is
  no address, an address of another network, or two different addresses
  contradict every output, so the pair keeps its hold; a row naming no
  address is matched as before (2026-12-01). When a foreign output of that
  transaction pays the named address exactly the row's amount, the payout
  provably went to someone else: the row is a plain presumed disposal and
  the owned receipt its own, with no hold;
- a Bark send is held to the same outputs as a platform row: one or more
  owned outputs in one receiving wallet, or one send split across several
  (2026-12-05; earlier builds took exactly one output in one wallet and held
  a split as `owned_fanout_unresolved`);
- no row is anchored by an authored custody component, and no leg has an
  active "not one movement" dismissal.

The decision is `internal_verified` with the reason `exchange_txid_exact` (for
the exchanges) or `bark_txid_exact` (for BTCPay Bark); it
is never presented as a reviewed (`internal_reviewed`) transfer. Each
receiving wallet gets one move: its transient pair id
`exchange-txid:<txid>:<vout>[,<vout>…]` or `bark-txid:<txid>:<vout>[,<vout>…]`
names its matched outputs, the decision names the platform or Bark row and that
receipt, and the moves of a split payout share one atomic group
(`pair-group:exchange-txid:<txid>`, or `pair-group:bark-txid:<txid>`), so a later hold on one leg leaves the
platform row short and held rather than half booked. The withdrawal or Bark
fee books once, as the transfer fee of one of the moves. Nothing is stored
beyond the journal's own decision, so the next rebuild re-derives it from the
rows. Dismissing the pair (`transfers
dismiss --tx-out <withdrawal> --tx-in <receipt>`, or `ui.transfers.dismiss`;
for a split payout, dismissing any one leg undoes every leg)
undoes it like a native HTLC transition: the rows return to today's hold
(`recorded_transfer_authority_conflict`, and for Bark the paired authoritative
on-chain leg is also held as `transfer_pair_dependency_blocked` so neither leg
books standalone; unresolved multi-leg Bark groups hold all legs as
`owned_fanout_unresolved`) until the dismissal expires or is
deleted. The held row's quarantine actions then lead with `restore_pairing`,
which names that dismissal (see [why a transaction is
quarantined](#why-a-transaction-is-quarantined)). On the desktop, the move's row under
**Transfers → Paired moves** offers "Undo pairing" to every user (developer
tools are not needed): after a confirmation that lists both legs and the
effects, it sends that dismissal for the longest allowed expiry (3650 days)
and recalculates the journals. The undone pairing stays listed under
Paired moves → Undone, read back from `ui.transfers.dismissals.list`, and
while its rows are held it is listed first as a held move. Restore pairing
deletes the dismissal (`ui.transfers.dismissals.delete`) and recalculates.
`transfers dismissals delete` and the assistant restore it as well.

| Source | Withdrawal txid | Amount and fee convention |
| --- | --- | --- |
| Strike CSV | `Transaction Hash` | `Amount BTC` is the whole debit with `Fee BTC` in it (stored fee-inclusive since 2026-12-05); its principal, `Amount BTC` less `Fee BTC`, is what leaves on chain ([Strike](imports.md#strike)). |
| River CSV | `Transaction ID` (Account Activity) | `Sent Amount` is what leaves on chain; `Fee Amount` is River's charge, and `Total Amount` is their sum. |
| Bitfinex API and Reports CSV | movement `TRANSACTION ID`, lowercased into `raw_json.txid` | `AMOUNT` is what leaves on chain; `FEES` is Bitfinex's charge apart, cross-checked against the ledger's withdrawal and fee entries ([Bitfinex](bitfinex.md#mapping)). Deposit fees are refused at import. |
| Bitcoin.de API and statement CSV | 64-hex payout or deposit reference, lowercased into `raw_json.txid` | The payout booking is what leaves on chain; the network-fee booking next to it becomes the fee ([Bitcoin.de](bitcoinde.md#mapping)). |
| Coinos API | an on-chain payment's 64-hex txid (a send's `hash`, a receipt's `ref`), lowercased into `raw_json.txid` (2026-12-05) | `-amount` is what leaves on chain; `fee` (network) plus `ourfee` (Coinos) is the fee apart. Lightning, Liquid, internal, fund, ecash and balance-correction payments carry `normalized_network` and never get a chain identity; a Liquid txid is kept as `liquid_txid` ([Coinos](coinos.md#mapping)). |
| BTCPay Bark (`BTC-ARK`) | `transactionHash` (`send-onchain`, `offboard`, `onchain-send` principal rows, and `onchain-receive` for [deposits](#exchange-deposits); never `ark-receive` VTXOs) | Principal (`-amount - fee`) is what leaves on chain; `fee` is the Ark server and miner fee on top. An `onchain-receive` credits its `amount` and links only without a fee. Ark-to-Ark payments between two of the owner's Bark stores (`ark-send` to `ark-receive`) carry no outpoint, txid or payment hash on the sending side, so no exact key exists and they are never linked. |
| Kraken API | `WithdrawStatus`/`DepositStatus` `txid` by the ledger row's `refid`, lowercased into `raw_json.txid` (2026-11-30) | The ledger row's `amount` with its `fee` apart, as rotki's importer reads it. The txid comes from the one settled on-chain entry with the row's `refid` listed by the endpoint of the row's direction; its amounts are not compared, so a row that is not exactly the owned outputs keeps the hold. A row whose status was not read or is older than Kraken lists has no txid and [links by amount and time](#exchange-movements-without-a-txid); one the status lists as `Bitcoin Lightning` is marked `normalized_network: "lightning"` and never matches ([Kraken API](imports.md#kraken-api)). |
| Binance API | `txId`, also stored as `raw_json.txid` beside Binance's movement id since 2026-12-01 (rail `network` `"BTC"` or `"SEGWITBTC"`, `transferType` 0; 2026-11-30) | `amount` with `transactionFee` apart. Binance does not document whether `amount` is net of the fee; rotki's importer reads it the same way (amount moved, fee apart), and a gross row does not equal the owned outputs and keeps the hold. Every row on a bitcoin rail (`BTC`, `SEGWITBTC`, `LIGHTNING`) books on mainnet, a `LIGHTNING` row, or a row naming no rail, never with a chain identity; two Binance movements paid out in one transaction are not split between its outputs: both payouts and the owned receipt are held for review (`two_binance_withdrawals_sharing_a_txid_are_held`); transfers between Binance accounts (`transferType` other than 0, or a `txId` "Off-chain transfer ...") never get a chain identity, whatever their `network` (absent, `main`) or id says, and a row without a txid [links by amount and time](#exchange-movements-without-a-txid) ([Binance API](imports.md#binance-api-and-supplemental-csv)). |
| Coinbase API | `network.hash` of a row whose `network` names `bitcoin` and that did not stay inside Coinbase (sends and receives; 2026-12-01) | Since 2026-12-01 a send stores what was sent with `network.transaction_fee` apart (its `amount` includes the fee); earlier syncs stored the whole debit with no fee: such a row, or one stored though Coinbase had not completed it, is held as `coinbase_movement_repair_required`: a re-sync reading it completed clears a status hold (a reviewed row keeps its evidence and stays held), an exclusion clears either hold. Every row naming `bitcoin` books on mainnet; an object naming another network, none, or empty stays unscoped; a move inside Coinbase (`network.status` `off_blockchain`, a `user`, `account` or `email` counterparty) never gets a chain identity, whatever txid it names. A row with a hash links by it under the exact rule above (every platform kind is admitted since 2026-12-01), except one held for repair ([Coinbase](../exchanges/coinbase.md#custody-scope)). |
| Bitstamp API | crypto transactions `txid` when exactly one settled Bitcoin entry fits the row and no other, lowercased into `raw_json.txid`; a withdrawal's `destinationAddress` in `raw_json._kassiber_address` (2026-12-01) | The user transaction's amount with its fee apart, as rotki reads it; the crypto transaction states a withdrawal's amount plus fee ([Bitstamp](bitstamp.md#crypto-transactions)). A row with a txid links by it under the exact rule above (every platform kind is admitted), never by amount and time; the CSV and rows the crypto transactions do not name carry no txid and link by amount and time. |
| Bitvavo API | `/depositHistory` or `/withdrawalHistory` `txId`, lowercased into `raw_json.txid`, only from the one `completed` BTC entry that fits a BTC ledger row and no other (2026-12-01) | `sentAmount` with `feesAmount` apart (rotki's reading); the entry's amount may state it with or without the fee, its fee must be the row's. A row with a txid links by it under the exact rule above (every platform kind is admitted since 2026-12-01), never by amount and time; the CSV and rows without a fitting entry carry no txid and [link by amount and time](#exchange-movements-without-a-txid). A deposit's fee is the sender's network fee and is not stored ([Bitvavo](bitvavo.md#api-sync)). |
| Bitpanda API, Bitvavo CSV | none | The ledger exports carry no txid. |
| 21bitcoin, Pocket Bitcoin | none | Provider references only. |
| Any other platform kind (Bitpanda, Bitvavo, Coinfinity, ...) | a typed txid, as a generic import into that platform's wallet stores it (2026-12-01) | Exact only when the row's amount is what left on chain; a gross row keeps the hold. |
| Bull Bitcoin, Coinfinity orders | order payout txid | Order evidence that enriches the owned receipt; full-mode rows are excluded from accounting. |

A gross amount (the platform's debit including its fee), a missing txid, a
receipt whose output another wallet owns or that has an owned input, owned
outputs that do not add up exactly to the platform row (or a receipt that is
not exactly its own outputs), a receiving wallet without its own observed
receipt, and two platform rows for one txid all keep their previous
treatment. A single platform withdrawal whose observed receipts in two or
more wallets do not add up to it never books as a disposal: its row is held
as `recorded_transfer_authority_conflict`, like a one-receipt mismatch. For
example, a 1 BTC purchase paid out as 0.5 BTC to wallet A and
0.25 BTC to wallet B in one platform withdrawal of 0.75 BTC books two
transfers; a separate 0.25 BTC withdrawal to someone else's address stays a
disposal of that 0.25 BTC only.

### Exchange deposits

A deposit row is the platform's statement that it credited coins; the send
is the owner's observed wallet row. They book as a transfer with the same
`exchange_txid_exact` evidence when:

- the deposit row is the only inbound row with the send's canonical scope,
  from one of the platforms above, names that txid (Bitfinex, Bitcoin.de and
  Kraken through `raw_json.txid`, Binance through `txId`, Strike and River
  through their txid columns, other platforms through a typed txid), and
  carries no fee of its own; an address it names (as above, River's
  `Source` for a deposit) is one the send paid or spent;
- the send has current observer authority and a complete, fully valued graph
  in which every input is the sending wallet's alone and every owned output
  is the sending wallet's change;
- the outputs the book does not own add up exactly to the send's principal,
  and the deposit row credits exactly that principal: everything that left
  the book in that transaction went to the platform;
- neither row is anchored by an authored custody component, and the pair has
  no active dismissal.

A BTCPay Bark `onchain-receive` the Bark sync wrote is such a deposit too
(2026-12-05, `bark_txid_exact`): its row carries row-bound Bark sync
provenance (`kind = onchain-receive`, `part = principal`, no fee, the
fallback identity `btcpay-bark:<store>:<row>`), and the send must pay it
exactly as above. Rows a Bark sync stored before carry no provenance on the
receive and stay held (`recorded_transfer_authority_conflict` on the Bark
row, `transfer_pair_dependency_blocked` on the send) until the next Bark
sync adds it in place: that sync reads the wallet's whole history once
when an on-chain row lacks the stamp (its outcome reports
`provenance_reread: true`).

The send's network fee books as the transfer fee. A send that also paid
someone else, a deposit credited short (a platform deposit charge), a send
funded by a second wallet, and one send credited by two deposit rows keep
their previous treatment: the authority-conflict hold or a review. Two or
more deposit rows for one send that do not form an exact fan-out (both in
one platform wallet, or not adding up) are each held the same way rather
than booked as receipts beside a disposal.

Books processed before these rules keep their journals until the next rebuild
(`journals process`, or any change that marks them stale).

## Exchange movements without a txid

Bitstamp rows its crypto transactions do not name, Bitpanda, Bitvavo,
21bitcoin, Pocket Bitcoin, Kraken rows older
than its status window, and CSV imports without a txid column name no
transaction, so the rules above cannot scope them. The owner decided
(2026-11-30) that such a row links to the owner's own wallet when exactly
one observed row fits it, is held when several do, and stays as before when
none does (`crates/custody/src/interpretation/amount_time.rs`). A row is a
candidate pair when all of these hold:

- the platform row is a BTC row of a custodial platform or broker wallet
  (`21bitcoin`, `binance`, `bitcoinde`, `bitfinex`, `bitpanda`, `bitstamp`,
  `bitvavo`, `bullbitcoin`, `coinbase`, `coinfinity`, `coinos`, `kraken`,
  `pocketbitcoin`, `river`, `strike`), or of a generic or migration wallet
  [bound to one](#platform-bindings), that names no txid at all (no typed
  or txid-shaped external id, no `txid` or `txId` in its raw row, no
  Coinbase `network.hash`: a
  malformed or internal id such as Binance's "Off-chain transfer ..." keeps
  the row as before), whose kind is a movement (empty, `deposit`, `receive`,
  `received`, `send`, `sent`, `transfer`, `transfer_in`, `transfer_out`,
  `withdraw`, `withdrawal`; never a trade, fee or reward), and a deposit row
  carries no fee of its own;
- the platform row's typed data does not say it stayed off chain: no
  payment hash, Strike `_strike_lightning`, Lightning invoice, LNURL or
  `lightning:` URI in a destination field (`_kassiber_address`,
  `Destination`, `Source`, `address`, Coinbase `to`/`from.address`), River
  `Method` naming Lightning, the importers' shared `normalized_network`
  marker other than `bitcoin` (`lightning`, `internal`, `liquid`, a token
  network; a Binance statement row whose remark names an off-chain rail
  carries it, see [imports](imports.md#binance-transaction-history-csv)),
  Bitstamp sub-account or inter-account transfer (types 14 and 35), Binance
  `transferType` other than 0 or a rail other than `BTC` or `SEGWITBTC`, or
  Coinbase move other than a send or receive or inside Coinbase
  (`network.status` `off_blockchain`, or a `user`, `account` or `email`
  counterparty), or a Coinos row whose `type` is not `bitcoin` (a wallet
  bound to Coinos too: a row without a `type` never pairs). A Coinbase deposit or withdrawal an earlier build stored
  unsettled or with its network fee inside its amount is held as
  `coinbase_movement_repair_required` instead
  ([Coinbase custody scope](../exchanges/coinbase.md#custody-scope)). A
  free-text note or description never decides (2026-12-01): "fund
  Lightning node" on an on-chain send does not drop its match. A Kraken row
  whose funding status lists it as `Bitcoin Lightning` is marked
  `normalized_network: "lightning"` (2026-12-01); one whose status was not
  read carries no rail and can still match;
- the counterpart is a BTC row of another wallet on the same network with
  current observer authority, not a transaction a confirmed
  conflicting spend replaced (a fee bump's original; its replacement is the
  candidate). A replaced transaction is removed before candidates are
  counted, even when it is the only one: the platform row then has no
  candidate and stays as before instead of pairing with it and being held
  for it;
- neither row carries a decision of the owner's: a kind of their own
  (`kind_override`, such as income), a taxability, Austrian regime or
  category override, or an applied commercial document;
- **withdrawal:** the receipt equals the platform row's principal exactly in
  msat (the amount, or the amount less the fee when the row says
  `amount_includes_fee`; the platform's fee is apart), and its complete,
  fully valued graph has no input owned by the book and owned outputs only
  of the receiving wallet, adding up to the receipt (a Bitcoin Core receipt
  gets its input values from Core's block undo data when such a withdrawal
  is in the book, [Core RPC](backends.md#bitcoin-core-rpc));
- **fee-inclusive withdrawal** (2026-12-01): a row whose importer marks its
  amount as the gross debit including a fee the source does not state
  (`"_kassiber_fee_included": true`, fee stored as 0) also matches a receipt
  of principal `p` with `0 < amount - p <= min(amount / 100, 100,000 sat)`;
  the move claims the whole amount, so `amount - p` books as the
  withdrawal's transfer fee, exact because both amounts are. An exact
  receipt is a candidate too, and two candidates hold the row as below;
- **split withdrawal** (2026-12-01): one observed transaction whose
  receipts, two or more in different owned wallets, are all free and
  observed, has no input owned by the book, each receipt exactly its own
  wallet's owned outputs (one owner each), and those outputs add up to
  exactly the row's principal. It is one candidate whose receipts each book
  one leg of the move, in one atomic group
  (`pair-group:exchange-amount-time:<platform row>:<txid>`); the platform
  fee books once. Independent transactions are never combined;
- **deposit:** the platform row credits exactly the send's principal, and
  the send's graph has every input the sending wallet's, every owned output
  its change, and other outputs adding up exactly to the send: everything
  that left the book went to the platform;
- the credited side (the receipt, or the platform's deposit row) is dated
  from 2 hours before (`BEFORE_SECONDS`, clock and time-zone differences of
  imported files) to 72 hours after (`AFTER_SECONDS`) the sending side. A
  platform row whose importer marks its time as known only to the day
  (`"_kassiber_time_precision": "day"`, stored at midnight UTC) is taken
  anywhere in that UTC day: a withdrawal's receipt may come from 2 hours
  before the day to 72 hours after its end, a deposit's send from 72 hours
  before the day to 2 hours after its end;
- when the platform row names an address (the shared `_kassiber_address`
  marker or a provider column, as [above](#exchange-withdrawals-that-name-their-txid)),
  one of a withdrawal's matched owned outputs pays it and a deposit's send
  paid or spent it; a contradiction removes that candidate (an equal
  receipt in another wallet is then not counted against the named one);
- neither row is paired by another rule (same-txid moves and holds,
  recorded fan-outs, Bark, Samourai, channels, loans, native HTLC claims
  and refunds and their ambiguity holds), anchored by an authored custody
  component, or excluded, and this pair has no active dismissal. Native
  HTLC proofs bind a payment hash to both legs, so they reserve their rows
  first: a reverse swap's claim that happens to equal a txid-less
  withdrawal in the window stays the swap's leg, and the withdrawal stays
  as before.

A pair books only when the platform row has exactly one candidate and that
counterpart has exactly one candidate platform row. The decision is
`internal_verified` with the reason `exchange_amount_time_unique` (pair id
`exchange-amount-time:<platform row>:<txid>:<vouts>`), never a reviewed
transfer; the platform fee books as the transfer fee, a deposit's network
fee likewise. Its proof binds both quantities, the counterpart's outputs and
the window, and the pair compiler revalidates it. Dismissing the pair (the
desktop's "Undo pairing", or `transfers dismiss`) undoes it: the withdrawal
books as a presumed disposal again and the receipt as an acquisition, and
the move is not re-created while the dismissal is active.

A platform row with several candidates, or whose candidate also fits
another platform row (two withdrawals of one amount within the window), is
held as `exchange_transfer_ambiguous` (report-blocking). Its detail names
`candidate_transaction_ids`, the `direction` and the window. Every candidate
is held too, as `transfer_pair_dependency_blocked` naming the platform rows
it could settle (`blocked_by_transaction_ids`, `blocked_by_reason`
`exchange_transfer_ambiguous`), so neither a send dated before the deposit
(a December send for a January credit) nor a receipt books a disposal,
acquisition or report figure before the owner picks. The quarantine action is
`pair_transfer`: pairing the right one (`transfers pair --tx-out … --tx-in …`)
or dismissing the wrong candidates resolves the hold; once one candidate is
left, it links automatically. A split candidate counts once, but each of
its receipts is held and named; dismissing any one leg removes the whole
split candidate. A deposit funded by sends from several owned wallets in
one transaction is not matched (each send must have moved everything out
of the book), and a fee-inclusive row naming a txid keeps the exact-txid
rule's hold.

### Recorded counterparts

Both rules above need a counterpart its wallet's own backend observed. A
wallet whose history came only from a file (Ledger Live, Wasabi
`gethistory`, a BTCPay CSV/JSON export or Greenfield wallet-history
fallback, a Bull wallet CSV, a generic CSV/JSON/ledger import) has no
observer provenance, and neither has a second exchange account. The owner
decided (2026-12-01) that such a record is the counterpart of a platform row
too (`crates/custody/src/interpretation/counterpart.rs`):

- a **recorded counterpart** is a BTC movement row on Bitcoin without
  observer authority, of positive principal, carrying no decision of the
  owner's, that is either an own wallet's row that never had observer
  provenance (`provenance_missing`) and names a valid txid (typed, or
  txid-shaped as above), or another platform wallet's movement row (two of
  the owner's exchange accounts: a Kraken withdrawal to Binance) that its
  typed data does not mark off chain, or (2026-12-05) a BTCPay Bark
  on-chain send or `onchain-receive` the Bark sync wrote (row-bound sync
  provenance, the shape [above](#exchange-withdrawals-that-name-their-txid))
  against a platform row or a file-imported own-wallet row; a row claiming
  the Bark payload without that provenance (a file import) is no side, two
  Bark rows never link each other, and a Bark row links only by the txid it
  names, never by amount and time. A file
  row without a txid never counts, and neither does a CoinTracking or
  Blockpit migration row (one export mixes every account the user had, and
  a counterparty label proves nothing);
- **same txid:** a platform row and one recorded counterpart of the other
  direction in another wallet both name one transaction, and nothing else in
  the book names it, with exactly the same principal (the withdrawal's
  principal is what the receipt or the other platform's deposit credits; a
  platform deposit carries no fee of its own);
- **amount and time:** a platform row naming no txid (as in [exchange
  movements without a txid](#exchange-movements-without-a-txid)) and a
  recorded counterpart of the other direction in another wallet, of exactly
  its principal, within the same window (the whole UTC day for a row known
  only to the day). A file row or a platform row naming a txid counts only
  when no other row of the book names that txid; two platform rows naming
  none find each other once. The pair books only when both of its sides
  have exactly one candidate;
- **addresses:** a recorded side has no outputs, so the rows' own words
  decide. A platform row whose named address is a contradiction (a
  malformed marker, an address of another network) is no side; when both
  rows name an address (the platform row's, and the file row's or the other
  platform row's shared `_kassiber_address` marker or provider column), they
  must be the same. An exchange batch pays many customers in one
  transaction, so two platform rows naming one txid link only when both
  name the same address; a withdrawal to someone else's address stays a
  disposal beside an equal deposit of the owner's in the same batch. A
  well-formed address only one side names does not veto a file receipt;
- **reserved rows:** a loan leg, a channel, Samourai or other rule's row,
  and a row an amount-and-time hold keeps are never a recorded side.

The rule runs after the observer-backed rules and only over the rows they
left free: an observed counterpart always wins, and a platform row with an
observed candidate is never paired with a record. A file row naming the
transaction of an observed split payout neither joins nor breaks that
split. The decision is
`internal_verified` with the reason `exchange_recorded_counterpart` (pair id
`exchange-recorded:<out row>:<in row>`), so reports and the desktop tell it
from an observer-proven link; the withdrawal fee books as the transfer fee.
Its proof binds both quantities and the txid, and the pair compiler
revalidates the sides, the principal and the txid or window. The record
proves only that the coins arrived in a wallet the user added; it grants no
ownership beyond that wallet's own. Dismissing the pair undoes it like the
other exchange moves.

Several candidates hold the platform row as `exchange_transfer_ambiguous`
(its detail adds `"counterpart_evidence": "recorded"`), every other
platform row among them likewise, and each file row as
`transfer_pair_dependency_blocked`: two receipts of the amount in the
window, two deposits in other exchange accounts, or, on one txid, two file
receipts of the whole amount or file receipts in different wallets that
together add up to it exactly (a split this rule does not book). A
same-txid group whose receipts add up to no candidate is not held by this
rule, and dismissing the pairings releases the hold.
A withdrawal and a deposit of the same platform wallet never link, and a
payment to someone else (no exact record of the owner's) stays a disposal.

### Platform bindings

The rules above recognize a platform by its wallet kind. A platform
account's rows imported through a generic import (a `custom` wallet: generic
CSV/JSON or the generic ledger's `Platform` column) keep that wallet's kind,
so none of them would ever count. The owner binds such a wallet to the
platform its rows come from (2026-12-01) with the dedicated wallet config
key `exchange_platform_binding`:

```bash
kassiber wallets update --wallet "Kraken (generic)" --config '{"exchange_platform_binding": "kraken"}'
kassiber wallets update --wallet "Kraken (generic)" --clear exchange_platform_binding
```

The desktop daemon's `ui.wallets.update` takes the same key. The value is
one of the platform kinds above, stored trimmed and lowercased; only
`custom` wallets take one (the update refuses any other kind: a platform's
own wallet kind already is one). CoinTracking and Blockpit migration wallets
are never bindable: one export mixes every account the user had, so a
binding would turn unrelated withdrawals into that platform's rows. A
counterparty, `Exchange` or `Integration Name` column naming a platform
never binds anything, and neither does the free-form `platform` key earlier
builds let `--config` store: only the canonical value of the dedicated key
reaches custody (the journal loader and the custody snapshot drop or refuse
anything else, and `wallets get` shows only the validated key). A platform
file import into a `custom` wallet is refused only when that wallet is bound
to another platform ([imports](imports.md#provider-wallet-kind)).

Every row of a bound wallet then counts as that platform's for the txid,
amount-and-time and recorded-counterpart rules, and goes through that
platform's safeguards: its rail and off-chain fields (River `Method`,
Binance `transferType` and `network`, Bitstamp types, Coinbase moves) and
the address columns the platform names (River `Destination`/`Source`,
Binance `address`, ...) are read as the bound platform's, so a bound
River row marked Lightning or naming another `Destination` never links.
A file import into a bound wallet also stores the shared row markers a
platform wallet's rows get (`_kassiber_time_precision` and the others,
[imports](imports.md#transfer-markers)), so a date-only row links the same
way in either; rows imported before the binding take them on a re-import
of the same file. Setting or clearing the binding marks the book's journals stale, like any
wallet update, and leaves the wallet's sync state (observers, cached
outputs, freshness) as it was; the binding is configuration the user sets,
never inferred from rows. No stored book carries the key before this
build, so no upgrade invalidation is needed.


## BTCPay on-chain wallet history

A classic BTCPay on-chain wallet (`BTC-CHAIN`) synced as a wallet source
(`btcpay setup --route STORE=wallet_source`: a `custom` wallet with
`sync_source = btcpay`, neither the Bark wallet nor a payment ledger) reads
Greenfield's wallet history, which states only the net amount that left the
wallet: no fee, outputs or addresses. A send that completed payouts explain
stores its fee apart ([imports](imports.md#btcpay)); any other send (a sweep
from BTCPay's wallet send page) is stored with the fee inside its amount
and fee 0, so its amount alone never says what part reached whom. Custody
never reads the wallet configuration: the journal loader passes it only the
derived fact `btcpay_wallet_source: true` beside the chain and network (the
snapshot refuses any other value), as it passes a platform binding.

A send (either kind) whose transaction another wallet of the book names
(an own wallet's observed receipt, an exchange deposit row naming the txid,
a file-imported row), left free by every other rule, is held as
`btcpay_send_unproven` (report-blocking; detail `txid` and
`counterpart_transaction_ids`), and each of those rows as
`transfer_pair_dependency_blocked`, instead of booking a disposal beside new
acquisitions (`crates/custody/src/interpretation/btcpay_chain.rs`). Earlier
builds booked a batch sweep to two own wallets as a disposal and two
acquisitions, and a sweep to a Kraken deposit (BTCPay's gross 500,418,000
msat against the deposit's 500,000,000) as a disposal. A sweep to one own
wallet already formed a same-txid pair and keeps its
`recorded_transfer_authority_conflict` hold. A send naming a transaction no
other wallet of the book names stays a presumed disposal, and a send the
owner classified (a kind, taxability or Austrian override, or an applied
commercial document) is not held. Linking it by hand (`transfers pair`),
classifying it, or excluding it resolves the hold; the rows it held follow.

### Exact BTCPay moves

A row with that provenance books as a transfer between the owner's own
wallets without review (`internal_verified`, reason `btcpay_txid_exact`)
when every other row naming its transaction is an owned wallet's observed
row in another wallet, none excluded, dismissed against it or anchored, the
owner decided nothing about the BTCPay row, and:

- **a send** (a manual sweep stored with fee 0, or a payout whose fee
  BTCPay's payouts told it): every other row is an observed receipt, each
  in its own wallet; the receipts' complete, fully valued graph has no
  input the book owns and owned outputs of one owner each, the owners are
  exactly the receiving wallets and each receipt is exactly its wallet's
  outputs (the exchange split rule's checks); and BTCPay's net debit equals
  those owned outputs plus the graph's miner fee (`sum(vin) - sum(vout)`),
  a stated fee being that fee. Change back to BTCPay's own wallet is
  allowed (the debit is net of it); any other output the book does not own
  breaks the equality. One move per receiving wallet, the moves of a split
  sharing one atomic group (`pair-group:btcpay-txid:<txid>`); a send of
  unknown fee books the graph's miner fee once, as the transfer fee of one
  move, a payout its stated fee;
- **a receipt**: the one other row is an owned observed send whose inputs
  are its wallet's alone, whose owned outputs are its change and whose
  other outputs add up to exactly the receipt (the exchange deposit rule);
  the send's network fee books as the transfer fee.

Each move's proof binds both quantities, the txid and its outputs (pair id
`btcpay-txid:<txid>:<vout>[,<vout>…]`), and the pair compiler revalidates
it; one failing leg drops the whole send. Anything less exact keeps its
hold: a single receipt the `recorded_transfer_authority_conflict`, several
`btcpay_send_unproven`. A sweep to an exchange deposit stays held, since no
observed graph proves its fee. Dismissing a leg (`transfers dismiss`, or
"Undo pairing" under **Transfers → Paired moves**) undoes the whole move
and returns the rows to those holds.

Since 2026-12-05 the BTCPay sync stamps each wallet-history row it writes
with `_kassiber_provenance: {"import_source": "btcpay"}` (file imports
always strip the marker, so a file cannot claim it). The journal loader
passes custody row-bound provenance for such a row (its quantity and raw
hashes, in the list it keeps for Bark sends) only when the row sits in a
`BTC-CHAIN` wallet source with a store, outside every file import batch,
names its typed txid, and its raw object holds nothing but the
wallet-history fields and the marker. Rows a sync stored before then take
the marker when the sync reads them again: the first sync with this build
reads the wallet's whole history once (unchanged pages otherwise return no
rows).

## Exchange Lightning payments

A platform's Lightning payout or deposit (today Strike's and River's CSV
imports and the Coinos API sync, which keep the payment hash) names no txid, and its payment hash
alone never linked to the owner's wallet: the recorded hash rule needs two
stamped LND or Core Lightning records. The owner decided (2026-12-01) that
a payment between a platform and the owner's own Lightning wallet links by
its settled payment hash, and (2026-12-05) that a payment between two of
the owner's own Lightning wallets links the same way: a Bark Lightning
send paying the owner's Core Lightning node, LND paying the owner's
BTCPay store invoice, NWC paying Phoenix
(`crates/custody/src/interpretation/exchange_lightning.rs`; one rule, one
evidence reason). A pair links when all of these hold:

- each row is either a movement row of a custodial platform (the
  [platform kinds and movement kinds](#exchange-movements-without-a-txid)
  of the amount-and-time rule) naming a payment hash, or a row of the
  owner's Lightning wallet naming a payment hash: a row of a Lightning
  wallet kind (`phoenix`, `nwc`, `lnd`, `coreln`), a stamped LND or Core
  Lightning record, or a BTCPay Lightning ledger row or Bark Lightning send
  or receipt the BTCPay sync provably wrote, never a chain record (a chain
  kind such as a node's `chain_receipt`, or a hash a chain source wrote such
  as `chain_script_unique_outpoint`); two platform rows never link here;
- between two of the owner's own wallets, each row resolves its network
  (its scope, raw object or wallet config, else the network the book is
  bound to) and both are the same: an unknown network never matches a
  default, so in an unbound book two wallets that name no network stay as
  before;
- both name the same canonical hash on the same network, in opposite
  directions, in different wallets, with no on-chain scope, without the
  owner's own decision on either row (the overrides of the amount-and-time
  rule), and the pair has no active dismissal;
- the recipient's principal equals the payer's exactly in msat. The payer's
  fee (Strike's withdrawal fee, the wallet's routing fee) stays the payer's
  fee and books as the transfer fee; the receiving row carries no fee of
  its own (a platform deposit, or an own wallet paid by another own
  wallet), except the owner's wallet receiving a platform withdrawal, which
  keeps the rule's original reading;
- the hash names only these two rows among the active rows with a positive
  principal on that network;
- at least one side's hash comes from one of Kassiber's own adapters.

A row's `payment_hash_source` is never authority by itself: a generic
ledger, CSV or JSON file may write any label. The journal loader reads each
hashed row's provenance (`payment_hash_provenance`): the format of every
file import that created it, or `btcpay_sync` for a row no file import
created that the loader binds to the BTCPay sync itself
(`kassiber_wallets::btcpay::synced`). The wallet's `sync_source` alone is
configuration, not provenance: a payment-ledger row counts only when its
wallet is the store's payment ledger, its raw payload names that store and
its own stable key, and the stored BTCPay provenance record of that key
(which only the sync writes) has its record type and names the same
payment hash; a Bark Lightning row only when its wallet is the store's
`BTC-ARK` wallet and its raw payload is the Bark sync's principal row of
that store, a `lightning-send` or `lightning-receive` naming the same hash,
carrying the sync's `_kassiber_bark_sync` stamp (which only the Bark sync
writes and every file import strips), under the sync's identity for that
Bark row (or a stored BTCPay record's key a migrated row kept). The shape
and identity alone prove nothing: a file import may copy both. A Bark
Lightning row stored before the sync stamped these rows has no stamp and
counts as self-reported until the next Bark sync of its wallet stamps it
(that sync reads the wallet's whole history once, see
[imports](imports.md)). A row no file import created in a
`coinos` wallet counts as `coinos_api` when its raw object carries the Coinos
sync's own mark (`_kassiber_payment_hash_by`; every input has it stripped,
and no file imports into a `coinos` wallet). An `importer` hash is an
adapter's only when every import of its row was Strike's, River's,
Phoenix's, the Bull Bitcoin wallet's or coinos v3's own CSV format; an LND
or Core Lightning record by the provenance its adapter stamps (which file
imports strip). Every other hash, including a generic file claiming
`importer` or `btcpay`, a `btcpay` row a pre-batch file import wrote into a
BTCPay-synced wallet, rows imported before import batches were recorded,
and Kraken or Binance rows (whose importers write no hash today), counts as
self-reported: on one side only, so two such rows never link. A file import of any other format stores an `importer`,
`btcpay` or `btcpay_bark` label as `generic_ledger`, so a hash a generic
file fills onto an existing adapter row (one it matches by id, direction,
asset and amount) stays the file's own report. A hash a generic import of
an earlier build already filled onto an adapter row keeps the label it was
stored with.

The decision is `internal_verified` with the reason `exchange_lightning_hash`
(pair id `exchange-lightning:<platform row>:<wallet row>`, or
`exchange-lightning:<payer row>:<recipient row>` between two own wallets;
no pair id, journal row, lineage entry or AI projection carries the
payment hash), booked at carrying value: a platform row reads as Bitcoin
and a Lightning row as Lightning, so the move may cross rails like a
native HTLC transition. The pair compiler rechecks both rows, their hash provenance,
the shared hash, the principals, the network and the pair id. Dismissing
the pair undoes it, like an amount-and-time link.

Such a platform row never takes a chain identity, so its txid-shaped
column (Strike's `Transaction Hash`, River's `Transaction ID`, which River
also stores as the row's id) cannot pose as an on-chain txid: neither the
physical scope nor the event key reads a Strike row marked
`_strike_lightning`, a River row (also of a wallet bound to River) whose
`Method` is Lightning or that names a payment hash, or a row whose
`normalized_network` is `lightning` or `internal` and that has no typed
`txid` (a typed txid keeps naming its transaction, so a row marked off chain
that names an owned receipt stays in conflict). Strike's importer marks a
send to a Lightning address or LNURL that names a `Transaction Hash` as
Lightning, keeping the hash as its payment hash.

When the hash names more rows (one payout recorded by two of the owner's
wallets, a duplicate platform row, or any third row naming the hash),
every platform row with a candidate (between two own wallets, every payer
with a candidate) is held as `exchange_lightning_hash_ambiguous`
(report-blocking; "several rows share this payment hash") with
`matched_by` `payment_hash` and its `candidate_transaction_ids`, and every
other candidate as `transfer_pair_dependency_blocked`. A principal that differs by any amount,
a payment to someone else, or a hash only on one side leaves the rows as
before: a presumed disposal or acquisition. Phoenix's outgoing payments
link only once its importer stores the amount without the fees (the
recipient's principal; PR #894); earlier imports refresh on re-import.

This rule runs before native HTLC production and amount-and-time links,
in every book naming a payment hash (with or without a platform wallet);
rows another rule already pairs or holds (the recorded LND/Core Lightning
hash rule, same-txid moves, Samourai, channel and loan rows) or a custody
review covers are not candidates. A candidate left here that is exactly
one payment with a row the recorded node rule already paired (the hash's
third row) is held as `exchange_lightning_hash_ambiguous` with that pair's
rows as its candidates, never booked as a separate disposal or
acquisition; the recorded pair stays.

## CoinJoin, Payjoin and intermediate wallets

Kassiber can follow proven own-wallet movements inside collaborative Bitcoin
transactions. It does not need to identify a particular CoinJoin coordinator or
declare every mixed-input transaction a Payjoin. A generic `collaborative`
boundary preserves uncertainty about the protocol. In particular,
[BIP 78 Payjoin](https://github.com/bitcoin/bips/blob/master/bip-0078.mediawiki)
allows the receiver to contribute inputs: sharing a transaction does not prove
that all inputs belong to the sender.

Connecting intermediate wallets supplies their owned scripts, spent outpoints
and receipts. Complete native observations can explain conserving 1:1, 1:N and
N:M own-wallet flows even when other participants appear in the same transaction.
Allocation cells carry accounting basis; they do not assert a physical mapping
from a particular input's satoshis to a particular output.

When a reviewed shortcut is later explained by complete native intermediate
history, the journal uses that native route only when it reproduces every
reviewed source-to-return allocation and accounts for each fee. Exact native
fees may resolve a previously unexplained reviewed remainder. Missing steps,
competing wallet activity or different allocations retain the reviewed
interpretation and its remaining holds. This changes the effective projection,
never the immutable authored review.

### Shared transactions across the whole book

Kassiber checks the owner's share of a CoinJoin, JoinMarket join or Payjoin
across every connected wallet. A wallet adapter's `privacy_boundary` marks
a candidate. Electrum can record a free remix as an outbound zero amount
with zero fee and `implicit_wallet_delta` attribution, even without that
marker. The protocol name and the shape of the outputs cannot prove ownership.

- At least one input must belong to the book and at least one must fall
  outside its ownership index. An owned script identifies a wallet's input
  or output. A known owned outpoint can also identify an input.
- Every owned input needs a value. Bitcoin Core may supply previous outputs
  only for a wallet's own inputs. Kassiber also checks observations from other
  wallets and current parent transactions on the same network. Conflicting
  values, scripts or sets of inputs keep the transaction on hold, even if an
  earlier answer matched. Unknown outside values leave the total fee unknown.
- Each wallet's rows must state its exact net change under a current chain
  observation of the same event. A loss needs one outbound row with the fee
  included in the net debit. A gain needs one inbound row. A wallet whose
  inputs and outputs cancel can have a zero row or no row. Ambiguous owners,
  rows without owned legs and excluded rows prevent automatic resolution.
  Exclusions match both provider identifiers and the physical Bitcoin txid.
  Existing reviewed custody components retain their own allocation rules.
- For other Bitcoin wallets on that network, the recorded scan must cover
  the event if an input could belong to them. An absent sync, a partial or
  blocking checkpoint, or a later scan start keeps the movement on hold.
  A fixed address list can rule out earlier inputs when every outside script
  is known. A descriptor scan cannot make that inference. Scanning silent
  payments from height zero covers the chain from genesis. A missing row
  for a known nonzero wallet change
  also blocks classification, even if every input is known. Sync the missing
  history and rebuild the journals. Logical Samourai containers are separate
  from their observed child wallets.

| Owner's net change | What happens in the journal |
| --- | --- |
| Zero | A move across wallets carries basis and acquisition dates under the book's lot method. A free remix within a wallet has no journal entry. |
| Loss | The retained amount carries across wallets. One question covers the remaining debit across the entire transaction. Each affected row stays under `shared_transaction_residual_unclassified` until the owner answers. |
| Gain | The owner classifies the additional receipt with an acquisition kind, as for [a received Payjoin](#a-payjoin-you-received). If the transaction also moved funds across wallets, the move carries basis. Only the excess on each receiving row needs classification. The hold names that amount in `receipt_msat`. |

A loss question names the transaction (`txid`), its owned inputs and outputs
(`own_inputs`, `own_outputs`), the wallet labels (`wallets`), the two owned
totals (`own_in_msat`, `own_out_msat`) and their difference (`residual_msat`).
The `group_key` groups similar questions by sending and receiving wallets
and by `between_wallets`, `same_wallet` or `no_own_output`. The detail omits
other participants' outpoints.

When all input and output values are known, `total_fee_msat` is the mining
fee for the entire transaction. Kassiber suggests `network_fee` only if that
fee covers the residual. A payment can hide inside a round, so use settled
wallet records or supporting documents to choose the answer.

| Answer | How Kassiber books the residual |
| --- | --- |
| `network_fee` | All of it as the owner's share of the mining fee. |
| `service_fee` | The stated coordinator or maker payment as a disposal and the remainder as a mining fee. |
| `external_payment` | The stated payment as a disposal and the remainder as a mining fee. |
| `external_loss` | All of it as a reviewed custody loss. The tax journal keeps a `non_sale_disposal_kind` hold. Review the tax treatment outside Kassiber. |

A payment or service fee must be positive and at most the residual. The
other two answers take no amount. The owner's mining fee share cannot
exceed a known total fee. Kassiber checks the split again on every rebuild.

**A loss still blocks tax reports.** A loss answer settles the custody
question and sends the lost amount to the [tax engine](tax-engine.md#rules-countries)
as `lost`. Tax treatment remains unresolved. The hold can also affect later
disposals. The answer grants no deduction and cannot establish sale proceeds.

Each answer or undo appends a revision to the opt-in
[`shared_transaction_answers` table](database-compatibility.md#opt-in-schema-groups).
Only the latest revision can apply. An undo reopens the question. So does
adding a wallet that changes the owned outpoints or residual while a loss
remains. The question then identifies the earlier answer in `stale_answer_id`.
“Reset book data” keeps answers for resync. “Wipe everything” deletes them.
A book with answer history cannot be partitioned by network.

A Samourai mix keeps its lifecycle movement and asks the same question about
its residual. A Tx0 with an exact coordinator fee keeps that fee.

### A Payjoin you received

In a received Payjoin the wallet adds an input of its own, an outside party
adds another, and the wallet ends up richer. Native sync stores one inbound
row for the wallet's net delta (`implicit_wallet_delta`) and marks it
`collaborative`; it is held as `privacy_hop_unresolved` because the chain
proves how much the wallet gained but not what the outside party's
contribution was, and later spends of that wallet wait behind
`custody_basis_barrier`. Do not exclude it: that drops a real receipt.

Classify the net receipt instead. The owner's acquisition kind (`income`,
`buy`, `interest`, `lending_interest`, `mining`, `staking`, `wages`,
`airdrop`, `hardfork`) supplies the commercial meaning the graph cannot,
and the next journal run books the net amount as that acquisition at market
value. The wallet's own input never left the wallet, so its lots stay where
they were. If another input belongs to one of your wallets, connect that
wallet before classifying. The [shared transaction rule](#shared-transactions-across-the-whole-book)
separates any verified movement from the gain. Use a custody component for
remaining gaps.

A single receiving wallet needs a current authoritative observation and
an acquisition kind. `deposit` alone leaves the hold in place. There are two
ways to establish the amount.

- A standalone receipt has a privacy boundary and a net wallet delta
  (`implicit_wallet_delta`). Every input must have a complete previous output
  with value and script. No other wallet, import, component anchor or
  excluded observation may name the same transaction.
- A [book-wide judgement](#shared-transactions-across-the-whole-book) can
  prove the gain on a plain receiving row beside another wallet's free
  remix. That row needs no local marker. Bitcoin Core may omit outside
  previous outputs. Excluded observations still prevent automatic resolution.

When everything but the classification holds, the hold's detail says
`classifiable_receipt: true`, `review cases` lists `kind_override` first in
its `supported_operations`, and the quarantine page leads with `classify`;
the desktop opens the transaction's classification. Other inbound privacy
holds are not offered it. For example, a wallet put in
0.50568205 BTC and received 0.60568205 BTC while the counterparty paid the
fee; its row is an inbound 0.1 BTC:

```json
[
  {
    "type": "kind_override",
    "transaction_id": "transaction-from-review-cases",
    "kind": "income",
    "reason": "Payjoin receive: the counterparty paid invoice 2025-014"
  }
]
```

`review plan` shows the receipt and the rows behind the barrier leave the
quarantine and adds the 0.1 BTC to that year's income; `review apply` books
it. Setting the kind with `metadata records kind set` has the same effect,
since both write the same authored classification with its history.
Previously processed books with active observed shared transactions are
[marked for a rebuild once](database-compatibility.md).

Outbound collaborative rows (a payment whose fee the outside party paid, a
CoinJoin fee share) are [shared transactions](#shared-transactions-across-the-whole-book)
when the book proves every own input: their loss is the owner's one question.
A row whose own inputs the book cannot value stays `privacy_hop_unresolved`.

Wasabi `paymentsInCoinJoin` metadata is retained in wallet import metadata, but a
scheduled or running round does not prove a settled transaction payment and is
not automatically used as one. Samourai's public Deposit/Badbank/Premix/Postmix/
Ricochet sources help organize the ownership history; native observations and
the same quantity checks still establish movements.

## Why a transaction is quarantined

A quarantine holds a transaction out of the tax journals because the evidence
is not enough to book it; it never guesses a taxable event. Every journal
rebuild recomputes all rows, so a quarantine clears by itself once the missing
evidence arrives. Desktop syncs, imports and "Process journals" end with that
rebuild (see [daemon](daemon.md)); the quarantine snapshot reports
`summary.freshness` so a list older than the book's transactions is marked.

The catalog in `crates/journals/src/quarantine.rs` is the single vocabulary
for reading a stored reason. It never decides whether something is
quarantined:

| Category | Meaning | Typical next step |
| --- | --- | --- |
| `missing_wallet_history` | Part of the movement happened in a wallet whose history is not in the book (sending wallet not synced, intermediate wallet missing, channel sweep wallet). | Sync or connect that wallet; import its history. |
| `missing_chain_evidence` | The stored graph cannot prove amounts (no input values, confidential outputs, file-only side, pending, or a conflicting spend no confirmation has settled). A transaction a confirmed spend replaced is not held; see [tax](tax.md#quarantines). | Sync again from the chain; wait for confirmation. |
| `missing_price` | No usable price for the valuation date. | Refresh rates or enter the price. |
| `missing_acquisition_history` | A disposal needs earlier acquisitions Kassiber has not seen or priced. | Import purchase history or connect the source wallet. |
| `needs_decision` | The evidence has more than one valid reading. | Pair, classify or review the component. |
| `unsupported` | Kassiber cannot book the shape yet. | Stays visible until supported. |
| `downstream` | A consequence of another transaction's problem (basis barrier, blocked transfer chain, contaminated lots, carried basis). | Resolve the root; the row follows. |

When a transaction has several reasons, the stored `reason` is the root cause
and the rest are kept in `detail.additional_reasons`: a custody gap hold is
not labelled with the basis barrier it raises. `custody_basis_barrier` rows
name the transactions that set their pool's barrier in
`detail.root_transaction_ids`; a receipt behind the barrier that books nothing
at all is listed as such a downstream row instead of disappearing.
`custody_quantity_unresolved` keeps a deterministic primary `blocker_code` and,
when several issues apply, every `blocker_codes`/`issue_ids` plus `gap_ids`.
A component the quantity compiler refuses (`blocker_code`
`custody_component_claim_compile`, a gap hold's `custody_gap_hold_compile`,
or evidence drift) holds every outbound anchor it names as custody suspense.
The stored quarantine names only the issue; the quarantine reader indexes the
compile-failure issues of the last processing once per read and adds
`evidence.compile_failure` to each row whose issue is one of them:

- `rule`: a stable code for the compiler's rule (for example `fee_mismatch`,
  `source_principal_exceeded`, `route_unterminated`, `gap_hold_invalid`), and
  `message`, the compiler's fixed text for that code. A message the rule table
  does not know reads as `rule: "unlisted"` without text;
- `code` (the issue reason), and `component_id` for an authored component or
  `gap_id` for a gap hold Kassiber proposed, carried as stored at any length;
- the ids the rule names (`transaction_id`, `allocation_id`,
  `source_leg_id`, `sink_leg_id`, `leg_id`, `payout_id`) and checked
  enumerations (`role`, `drift_kind`, `effective_state`, `evidence_status`);
- the exact integer amounts it compared (`claimed_msat`/`principal_msat`,
  `claimed_fee_msat`/`observed_fee_msat`, of any size) with `asset`, the
  compared transaction's own asset (the receiving leg's, in a conversion; a
  ticker or a Liquid asset id). Without a known transaction asset no `asset`
  is named rather than guessed;
- for a stranded route, `stranded`: one exact total per asset and unit
  (`asset`, `unit`, `amount`), never summed across assets and without the
  custody locations the compiler keys them by.

It is an allowlist (`kassiber_custody::quantity::compile_failure`): a detail
a later compiler rule adds reaches no reader until it is reviewed there, and it
never carries descriptors, xpubs or wallet configuration (see
[privacy](privacy-and-security.md#ai-provider-configuration)). Each refused
component is its own cause group, so two components that fail differently
never share one explanation.

The desktop's Review card reads **A reviewed custody route does not add up**
for an authored component and names the rule in the UI language from its
code, with exact amounts (sats and msat for Bitcoin, the asset's unit
otherwise, base units when no asset is named; large figures arrive from the
daemon as decimal strings and stay exact) that Hide amounts masks. A gap hold
Kassiber proposed (issue code `custody_gap_hold_compile`) reads as a custody
gap it found and cannot hold, never as a route the owner reviewed.
For example, a fee leg of 359,000 msat on a Lightning channel close whose CSV
row records no fee: a plain `fee` leg must equal the source row's recorded
fee, and a difference the row does not record is a reviewed residual fee leg
with `notes: "reviewed_residual:network_fee"` once the owner confirms it was a
network fee. Review cases and review-plan effects do not repeat
`compile_failure` yet: their outputs are pinned by frozen Python goldens (see
TODO.md).

Rows behind an invalid-price basis barrier retain their own missing-price or
price-review cause as the primary reason, with the barrier as an additional
reason. They remain excluded from booking until the relevant causes clear.

`ui.journals.quarantine` and `journals quarantined` add per row `category`,
`blocks_reports` (the row is named by a persisted custody quantity issue, which
blocks every report), `is_downstream`, `root`, `reasons`, normalized
`evidence` (wallet labels instead of ids, required/available msat, gap id) and
ordered `actions`, plus the `group_key` of the cause it belongs to. The
snapshot also groups rows by root cause (each group names up to 25 of its
`root_transaction_ids` and its `root_count`), orders roots before their
consequences and oldest first, pages with `offset`, and lists
`assumptions`: outflows booked as disposals only because no owned destination
is known, and kind-less receipts booked as purchases at market value. Neither
assumption is a quarantine, but both change results when the owner has an
unconnected wallet. An optional `scope` picks which rows a page lists:
`attention` (root causes, plus downstream rows whose root cannot be named),
`waiting` (rows that only follow a named root) or `all` (the default); the
summary always covers the whole book and reports `attention_count`,
`waiting_count` and the listed scope's `scope_count`. The AI tool accepts the
same `scope` and `offset`. `ui.review.badges` reports `quarantine_attention`
beside the row count, split exactly like the `attention` scope, so the
Review count (`review`: `quarantine_attention` plus transfer candidates)
counts what needs the user. An ownership-graph candidate is proposed for a
held transaction that already counts as a root, so it counts once, there.

One missing acquisition price can explain many later sales. Review asks
for that price once when a single unpriced receipt covers **all** held
sales in the same wallet and asset, including fees. This uses exact
wallet movements in msat. The receipt must be a buy, deposit or receive.
Each later disposal needs an explicit `sell` classification and only an
`insufficient_lots` hold. Unclassified movements and withdrawals stay
open for review. Competing receipts, other holds in the
same wallet and asset, custody links, ambiguous timing or even a one-msat
shortfall keep the sales in attention. Live cases and AI investigations
use a fresh build. Stored pages, groups and badges apply the rule only
to current journals. The sales remain visible under `waiting` with their
original reasons. Entering a price and processing again determines what
actually clears. Grouping alone changes no booking or report gate.

A `reviewed_residual_suspense` hold most often comes from a pair whose legs
are not one movement: a pair review splits whatever the source sent beyond
the destination and fee into a suspense leg. When the held transaction is one
leg of a current pair, the evidence names the `pair_id` and the other leg,
both legs as `pair_legs` (wallet, amount, time, txid), and whether the legs
carry different same-asset txids or the receipt predates the spend; the first
action is `review_pair`, which opens that pair where it can be unpaired.
Either signal is a hint, not proof: a hop through a wallet the book does not
track also has two txids, and unpairing it books a disposal plus a
market-value acquisition. Only the owner decides, pair by pair. Unpairing
removes the suspense on the next journal run, and journal auto-pairing never
recreates a pair the owner removed. When the pair is one movement and the
owner knows the shortfall was fees (a Lightning channel close swept to an
own wallet), `classify_pair_residual` books it as an attested network fee
instead; see [a channel close to your own wallet](custody-components.md#a-channel-close-to-your-own-wallet).

A `recorded_transfer_authority_conflict` hold (a platform or Bark statement
and an owned wallet's chain observation of one transaction) is a
`needs_decision` row: syncing cannot turn a statement into an observation, so
its actions are `pair_transfer` and then `sync_wallet`, which helps only when
the held row is a stale chain observation. When an active (unexpired)
dismissal names exactly the held row's pair, the row's outbound and inbound
legs taken from the row's direction and `detail.authoritative_transaction_id`,
the first action is `restore_pairing` with that `dismissal_id` and both
`out_transaction_id` and `in_transaction_id`. That is an undone automatic
pairing: restoring it deletes the dismissal (`ui.transfers.dismissals.delete`
with the id, or `transfers dismissals delete --id <id>`), and the next
journal rebuild books the move again if it is still exact. Several or no
matching dismissals, or a row whose counterpart or direction is unclear, get
no `restore_pairing`. `ownership_transfer_amount_mismatch` and
`ownership_transfer_conservation_mismatch` (the row's amounts contradict a
valued graph) are `needs_decision` too, with `pair_transfer` before
`sync_wallet`; `ownership_transfer_fee_evidence_incomplete` and
`ownership_transfer_asset_evidence_incomplete` (a missing input, output or fee
value) stay `missing_chain_evidence` with `sync_wallet`. The category and
actions are hints only: the hold, its reason and `blocks_reports` do not
change.

The desktop's Review screen lists these first, under **Can't be booked yet**.
The section leads with how many rows need the
user, how many only wait on a cause (listed on request, one line each with the
cause it waits on), whether reports are blocked, and **Fix with assistant**,
which hands the causes to the assistant. Below, one card per cause says what
was seen and what to do and lists its own transactions. A suspense left by
pairs lists each pair side by side, each with its own Unpair; several go in
one step only as the owner ticks them, and different txids show as a hint
that never picks a pair. Either way the change is previewed through
`ui.review.plan` and applied, journals included, on one confirmation, every
request bound to the book the pairs were picked in (`expected_scope`) and
each unpair to the pair's `pair_fingerprint` as picked. A tick belongs to
that pair and reading: a pair revised or replaced on the same row since
loses its tick, and the card says so. Every check first reads the book
again: a picked pair that cleared is left out, and one that was revised or
re-pointed stops the step until the owner has looked at it again. The
transaction sheet opened from this section unpairs only a listed pair case,
through the same step; it never removes a pair directly. It confirms the review it
displays: `ui.transactions.resolve` names the review behind the sheet's pair
(`reviewPairId`), its `pairFingerprint` as read and the book, and when the
section reads that pair differently nothing is planned. The confirmation lists
each pair's review (kind, amounts sent and received). An apply that fails without an answer is retried with the same
proposal and idempotency key. Long lists fold (three rows, four causes). A
cause with rows past the loaded page says how many and offers **Load more**,
which reads the next page of what needs the user, so later rows can be opened
without resolving earlier ones. The section offers the same below the causes
whenever more is not loaded (also when the loaded page ends exactly at a
cause's end) and retries a page that failed. The summary names at most 50
causes; a cause beyond those gets its card from its loaded rows. "Save & next" walks the loaded rows of the
cause it was opened from. The sidebar's Review badge counts the rows that need the user (`quarantine_attention`) plus the open transfer candidates. The gap editor stays behind developer tools, and the section
offers exclusion only for price and decision questions.

### Explaining one quarantined row

`kassiber journals quarantine explain --transaction <id>` and the assistant's
`ui_journals_quarantine_explain` explain one quarantined row. They read the
stored journals in one read snapshot, so the explanation and the input
version come from the same book state. The result has:

- the quarantine reason, evidence and category.
- the row's balance effect:
  - `wallet_msat`: its signed wallet movement, from the shared
    `boundary_amounts` arithmetic;
  - `posted_msat`: what the book actually posted to the row's own wallet
    and asset. A custody hold posts nothing, while a price or tax hold can
    keep the quantity. Another wallet's posting anchored on the same row (a
    channel close's synthetic leg) is not counted;
  - `left_out_msat`: the part of the movement the wallet's book balance
    lacks.
- `principal_msat` from the same arithmetic. An outbound amount that includes
  its fee has that fee deducted. An included fee larger than the amount is an
  invalid leg: the amounts are null and `amounts_invalid` is true.
- every effective transfer pair the row is a leg of, from the current pair
  reviews selected through effective component membership.
- the authored components with a leg on the row (drafts and the effective
  revision), with their legs, their authored `allocations` as stored, and
  whether each is `effective` (named by the book's effective membership; a
  conflicting authored-active revision is not). The
  compiler may infer further edges, so what stays unclaimed is the issues'
  unresolved quantity, not a sum the explanation computes.
- the custody issues that name the row. `unresolved.total_msat` sums the
  issues in `custody_suspense` or `conflicting`; a legacy `custody_candidate`
  issue is listed but not counted. `compile_failure` names the component, the
  compiler rule (the issue reason), the message and the compiler's details.
- every held row it waits on (`roots`: the earliest root and every other
  held row its detail names), and the rows waiting on it. Only this row and
  its dependents are explained; the book's other held rows are not.
- `next_steps`: existing workflows, each with its tool, the arguments already
  known and the fields still required:
  - stale journals put `ui_journals_process` first;
  - a waiting row points at each held row it waits on, and nothing else;
  - a compile failure leads with revising the component, with
    `activate: true` (a revision otherwise stays a draft) and `spec`
    required;
  - a new component needs only `components`;
  - a request for input needs no explanation (an explanation is optional);
  - each missing or unconfirmed wallet gets one sync, naming that wallet;
  - a custody-gap decision names `classification` as required for
    `classify_residual`;
  - a kind override is offered only for inbound rows;
  - the list otherwise ends with `ui_review_cases`, to confirm the case's
    supported operations.
- `journals.input_version` and `journals.freshness`.

The assistant's copy follows the quarantine reads:
- a stale explanation carries their `projection` marker;
- for a book whose journals were never processed, it gets their
  `unavailable` marker, the row's id and only the step that processes the
  journals.

A restricted provider gets custody-gap issues without their details, since
those link a source and its returns. Over MCP, `next_steps` name MCP tools
and list only those the agent's grant and access offer.

Every list is bounded and gives its full count and an `_omitted` count:
dependents, pairs, components, legs, allocations, unresolved slices, issues
and next steps.

It writes nothing and contacts nothing. Another book's rows and issues are
never read.

## Desktop review

The **Review** screen holds the everyday decisions: the quarantine causes
above, and the transfer and swap candidates to pair or set aside, one at a
time or the exact ones together (see [desktop](desktop.md)). The
**Matches → Transfers** screen leads with whether every move between the owner's
wallets is accounted for, lists held moves and the same suggestions, and
lists every paired move, automatic or reviewed, where automatic pairings are
undone and restored, and the pairs the owner unlinked whose legs are free
again, to link again. Link manually links a move the matcher missed; rules and
saved views open in a sheet; its advanced tools hold missing wallets,
components and scan coverage. Missing wallets and components retain their developer-mode gate;
the list of paired moves and its undo do not need it.
Existing gap links open the selected case, including a case outside the first
page. Component creation and revision use structured legs and allocations rather
than a JSON text editor. Unsupported existing shapes are rejected explicitly.

The editor first previews the resolved server plan, quantities and validation.
Saving a draft or activating it requires a separate confirmation against that
preview's book version. Editing the form or changing books invalidates the
preview. Revisions retain original timestamps and separate source/destination
conversion amounts unless the user edits them.

## Resolve with the CLI or chat

The agent investigates through typed tools; Kassiber computes and validates the
accounting consequences. On Quarantine, unpairing the pairs the owner picked
is previewed and applied as one reviewed proposal; Kassiber picks none by
itself. **Fix with assistant** hands the causes to the same workflow
available to external agents through the CLI. Either way the UI displays the proposed changes and their computed effects,
then asks for one approval of that exact proposal. Manual component editing
remains available.

Terminal chat waits for the daemon's revalidated `review_preview` and prints
the complete proposal or historical retry receipt before asking for approval.
`ui.review.apply` cannot be pre-approved with `--yes`, `--allow-tool`, `/allow`,
or a previous session answer. Every proposal needs a new terminal answer;
non-interactive chat denies it. The explicit `review plan/apply` CLI remains
available for externally reviewed, portable artifacts.

The shared Rust review workflow exposes the following operations:

| Operation | Contract |
| --- | --- |
| `review cases` / `ui.review.cases` | Current canonical quarantine cases, paginated with a book/version-bound cursor; rows that only wait on a case are counted in `waiting_count` instead of listed; recent execution receipts support continuation. |
| `review plan` / `ui.review.plan` | Apply typed operations to an isolated in-memory book snapshot and rebuild with the canonical custody journal. Return a portable artifact containing scope, input version, operations, before/after effects (including per-year tax figures), the tax `delta` and a digest. No live-book writes or network calls. The book is copied twice; the effects before and after are rebuilt on the two copies at once, and the operations wait for the cases before only when they read them. The desktop's `preview: true` runs a plan on a daemon worker that a newer preview cancels ([daemon](daemon.md)). |
| `review apply` / `ui.review.apply` | Revalidate scope, version and effects under one writer transaction, apply the exact operations, rebuild/store journals and append a durable receipt. Any failure rolls back the whole batch. |
| `review receipt` / `ui.review.receipt` | Retrieve the historical execution and verification result by receipt ID or idempotency key in the active book. |

### Investigate current review cases

To see which unresolved cases might share a question, use the manual read
with AI disabled or pass the same JSON as `investigation` to `ui.review.cases`.

```sh
kassiber --machine review cases --investigate '{}' --limit 10
kassiber --machine review cases --investigate '{"asset":"BTC","direction":"inbound","from_date":"2025-01-01"}'
```

The filters `asset`, `direction` and `reason` match exactly. `from_date` and
`through_date` are inclusive YYYY-MM-DD bounds on the date as recorded.
Findings count current review roots only, grouped by wallet, asset,
direction and reason, largest first. The exact integer strings sum stored
amounts and fees separately in units of 10⁻¹¹ of the asset. Do not treat
these as a balance or sum fees into the amount. Coverage reports excluded
waiting rows separately, including coalesced shared cases.

Repeat the filters with a returned `finding_id` inside the JSON to page
through its cases. For either list pass `--cursor` the unchanged
`next_cursor` until null. The default limit is 20 and the maximum is 100.
Changing book, input version, filters or matching membership invalidates
the references. Reread from the first page. Findings remain unresolved
and grant no authority to make decisions.

### Review operations

One batch carries every write that changes journal meaning, so a single
approval covers a whole repair and applies atomically. Each operation runs
against the book as the previous ones left it, including expansion and validation
of coarse-price acceptance targets after an earlier repair; any failure rolls back all of
them. Applying a pair, unpair, dismissal or undismissal through the CLI,
desktop or AI also refreshes the shared transfer-candidate count used by Review.

The normal limit is 50 operations. For a separate batch of up to 250 exact
transfers, send `[{"type":"pair_exact","limit":120}]` as the plan's operations
with the current input version. The planner selects up to that many eligible
pairs ordered by outbound ID, inbound ID and kind. It returns explicit
`pair` operations. The selector cannot appear in an apply artifact.

For [P2P reconstruction](bank-statements.md#confirm-estimate-or-undo),
use a dedicated plan with up to 250 eligible `p2p_trade` operations, one
`p2p_batch` selector or a single `p2p_retract`. Payment confirmation prices
the principal and sets the trade kind. Saving or retracting a market
estimate leaves all journal inputs and readiness criteria unchanged.

To narrow a batch to one investigation finding, copy the exact filters and
the returned `finding_id` into `investigation` on a single `pair_exact` or
`accept_coarse_prices` operation. Use the same input version. The planner
resolves the whole group across pages on the private snapshot. For example,
replace the placeholders below with the current finding and an exception
from its members.

```json
[{
  "type": "pair_exact",
  "limit": 120,
  "investigation": {"asset": "BTC", "direction": "outbound", "finding_id": "<finding_id>"},
  "except_transaction_ids": ["<transaction_id>"]
}]
```

Omit `except_transaction_ids` to keep every member eligible. Otherwise
supply 1 to 250 distinct member IDs. A stale finding, a foreign exception
or an empty selection fails. Exceptions leave rows untouched by this batch.
For transfers, either leg must belong to the remaining group. The opposite
leg can be in another wallet or outside the date range. The matcher checks
the entire book for competitors before filtering and applying the limit.
For prices, supply a reason in place of the limit and omit `transaction_ids`.
Every remaining member must qualify for coarse-price acceptance. Only use
this after reviewing and accepting the approximate prices. Both selectors
expand to ordinary explicit operations before simulation and approval.

To select a subset directly, supply `exact_match: true`, both IDs, an explicit
`pair_kind`, `policy: "carrying-value"` and a reason on every pair. Each leg
can appear only once. The matcher must still find each whole pair with exact
confidence, no competitors and the same terms when the writer rechecks it.
Partial amounts, residuals, ownership graph matches and taxable policies are
ineligible. A changed pair invalidates the batch.

#### Supported operations

| Type | Fields | Core service |
| --- | --- | --- |
| `price_override`, `exclude` | `transaction_id`, a price (exactly one of `fiat_rate`/`fiat_value`, in the book's fiat currency, which `review cases` reports as `fiat_currency`) for the former, `reason` | quarantine resolution, current cases only |
| `unpair` | `pair_id`, `expected_fingerprint`, `reason` | pair-review removal (below) |
| `pair` | `out_transaction_id`, `in_transaction_id`, optional `pair_kind`, `policy`, `out_amount_msat`, `residual` (`network_fee`), `reason` (stored as the pair's note) | `transfers pair` |
| `channel_close` | `out_transaction_id` (the Lightning wallet's closing row), `in_transaction_id` (the owned on-chain receipt), optional `close_fee_msat`, `reason` | a carrying-value `pair` with `residual` `network_fee`, refusing rows that do not fit ([channel close](custody-components.md#a-channel-close-to-your-own-wallet)) |
| `classify_pair_residual` | `pair_id`, `expected_fingerprint`, `residual` (`network_fee`), `reason` | `transfers update --residual`, for a pair that still holds its suspense |
| `dismiss_pair` | both legs, `reason`, `expires_in_days` 1 to 3650 (default 90) | `transfers dismiss`; journals are invalidated because dismissals also stop native transitions |
| `undismiss_pair` | both legs, `reason` | `transfers dismissals delete`; removes that dismissal and invalidates journals; a missing dismissal fails with `not_found` |
| `custody_component` | `request` with `action` `create`, `revise`, `undo`, `activate` or `supersede` | `transfers components plan/apply` |
| `custody_gap` | `action` (`create`, `dismiss`, `revise`, `reopen`, `classify_residual` with `classification`, `network_fee` included), `gap_id`, `reason` | `custody review` |
| `kind_override` | `transaction_id`, `kind` (inbound kind or null), optional `valuation_mode`, `reason` | acquisition review (below) |
| `accept_coarse_prices` | `reason`, optional `transaction_ids` (1 to 5000) | coarse-price acceptance (below) |
| `repair_legacy_pair` | `pair_id`, `expected_fingerprint`, `reason` | legacy fee-pair revision (below) |
| `confirm_distinct_import_rows` | `transaction_id`, `expected_fingerprint`, `reason` | held ID-less import rows confirmed as distinct trades, see [identity compatibility](database-compatibility.md#id-less-csv-identity-compatibility) |

When a component's interpretation was wrong, supersede it and create the
corrected component on the same anchors in one batch, or revise it. Leg and
allocation ids are unique across the book and stay with the superseded
revision, so the new component needs fresh ids (or none: Kassiber derives
them); reusing one is refused while planning with `conflict` and a hint
naming the id. A permanent dismissal is not available in a batch; it stays an
explicit `transfers dismiss --expires-in-days 0`.

An activating `transfers components plan` (`ui.transfers.components.plan`:
`create` with activation, `revise` with `activate`, or `activate`) also
applies the plan to a private in-memory copy of the book, builds the journal
state there and lists every planned component the compiler would refuse as
`compile_failures`, in the `compile_failure` shape above. A batch holds at
most 50 components, and the list is never cut. When the check itself cannot
run, the plan says so with `compile_check_incomplete` (the error's own `code`,
for example `review_transaction_active` while another write is open, a typed
journal-build code, or `journal_build_failed`, and a hint) instead of looking
clean. Both keys are absent when every planned
component compiles. Drafts are not compiled and not checked, and `undo` only
restores a draft (`--activate` is refused); activate the restored revision in
a second step, which is checked. The desktop shows the findings beside each
planned component in the guided preview and in the activation confirmation,
headed differently for a refusal and for a check that could not run. The copy
is dropped. Confirming re-checks the input version and the structural plan
(conservation, anchors, membership, ids), not the compile: an applied
component the compiler refuses still activates and holds its rows as
`custody_quantity_unresolved` at the next journal processing, where
`evidence.compile_failure` names why. The check runs on the daemon's request
loop and costs one journal build of the copy (see TODO.md).

A review or custody plan/apply failure the domain did not code (a database
constraint its checks did not anticipate, an engine or journal-build error)
is returned as `review_operation_failed` with its message and a hint to plan
each operation on its own, never as `internal_error`, which the assistant
would only see as a bare `tool_error`. A busy or locked database keeps its
code.

The AI may batch every type except `repair_legacy_pair` and
`confirm_distinct_import_rows`, which stay local CLI reviews and are refused
with `interaction_required`, when its provider has full agent access. A
restricted provider keeps price overrides, exclusions, unpairs and component
creation, and is refused anything else with `agent_access_restricted`. The AI
never activates a conversion component or attests its review: creating or
revising one keeps it a draft with `conversion_reviewed` false until the owner
reviews it in Custody Review.

Every artifact's `before` and `after` carry `tax`: per tax year (latest 10;
`years_omitted` counts the rest) the realized gain/loss and income in the
profile currency as exact cent strings, read from the stored journal the way
the tax summary reads it. Austrian EUR books add non-zero Kennzahlen in EUR
cents and the indicative tax from `core/tax_estimate.py`. That figure follows
the reports' rule: any report blocker of the previewed book withholds it, a
year before 2022 has none (`not_applicable`, no crypto Kennzahlen yet), and
previewing a book that is not the active one withholds it with
`report_scope_not_active`. `delta` lists the years that change, after minus
before; its `estimated_tax_eur_cents` is null when either side is withheld.
A change in an omitted year is not in `delta`, so the desktop preview says how
many older years it did not compare instead of reporting no change.
The preview stores the computed journal inside a savepoint that is always
rolled back, so it never persists. Apply recomputes both sides and refuses an
artifact whose `delta` does not match them.

Coarse-price acceptance answers `pricing_review_required`, the hold a book
with `require_coarse_review` puts on a price from a daily or coarser source.
It records that the owner accepts the price as it stands. The price keeps its
source and its `coarse_fallback` quality, so reports still mark it as
estimated. The acceptance is bound to that exact price
(`pricing_review_accepted_price`, `rate:<exact>` or `value:<exact>`, rate
first like the journals, taken from the transaction's own stored price before
the custody projection re-slices it): a rate rebuild or new sample that changes
the price holds the transaction again. Only a transaction with a coarse price
of its own is accepted; a transfer's other leg held for the same reason clears
with it. Each transaction gets an append-only history event that
can be reverted on its own. Without `transaction_ids`, the plan names every
current `pricing_review_required` case, so the artifact and receipt list each
one. Naming a transaction that no longer waits on that review fails with
`review_case_changed`. A chat plan holds about 1000 ids; the CLI takes up to
5000 per operation. Cases with that reason whose transaction has a coarse
price of its own list `accept_coarse_prices` first in `supported_operations`;
a leg that clears with it does not. The accepted price is compared by value,
so a rebuild that writes `3197.60` for `3197.6` does not hold it again. In the desktop, the cause's card offers it
as **Accept these prices**, previewed and confirmed once.

Acquisition review is available in the desktop Tax tab, the CLI and chat. It
accepts an inbound transaction, using existing authored metadata
and append-only history; clearing `kind` restores the importer's classification.
It does not rewrite import evidence or use loan markers. A kind does not clear
a quarantine by itself; the one exception is a
[received Payjoin](#a-payjoin-you-received). Active custody legs must
be reviewed through their custody workflow. Desktop classification applies
separately from the ordinary Save action; other dirty fields must be saved or
discarded first.

For example, use this operation with the same `review plan/apply` commands:
`{"type":"kind_override","transaction_id":"…","kind":"income","reason":"Source reviewed"}`.
Set `kind` to null to clear it. The optional `valuation_mode` currently accepts
only `market_value`; `zero_cost` produces `acquisition_valuation_unsupported`.
The canonical Austrian gate also rejects airdrop/hardfork FMV interpretation,
including existing imports; see [Austrian support](../austrian-handoff.md).
Existing `metadata records kind set/clear` remains available for direct authored
metadata editing; use review plan/apply when approving an exact economic effect.

Acquisition artifacts bind the database instance, profile policy, input version
and canonical economic output, with exact before/after whole-book acquisition
basis, recognized income, disposal basis/proceeds and realized gain/loss by asset
in the profile currency. These are accounting amounts, not estimated tax due;
quarantine means the shown totals are incomplete. They are read-only until the
explicit atomic apply, which rechecks the same evidence and appends a receipt.
The assistant can propose it when its provider has full agent access.

An external agent can save and inspect the same portable proposal:

```bash
kassiber --machine review cases --limit 100
# Follow next_cursor until null. Use the returned input_version below.
kassiber --machine --output proposal.json review plan \
  --operations-file corrections.json --expected-input-version 7
# After reviewing proposal.json:
kassiber --machine review apply \
  --artifact-file proposal.json --idempotency-key review-2026-09-05-1
kassiber --machine review receipt --idempotency-key review-2026-09-05-1
```

`corrections.json` contains an ordered operations array, for example:

```json
[
  {
    "type": "price_override",
    "transaction_id": "transaction-from-review-cases",
    "fiat_rate": "20000",
    "reason": "Acquisition rate verified against the supplied invoice"
  }
]
```

An `unpair` operation (`pair_id`, `expected_fingerprint`, `reason`) removes a
pair review; a case whose suspense came from a pair lists `unpair` in
`supported_operations` and names the pair with its legs and
`pair_fingerprint`, a digest of the review (kind, policy, reviewed amount,
swap fee), both legs, the pair's allocated amounts and its component's
allocations by what they move. Plan and apply refuse an unpair
(`review_case_changed`) whose pair no longer has that fingerprint (revised,
including an allocation-only revision, or replaced under another id), or no
longer leaves its own suspense: the canonical decisions must still hold an
open `reviewed_residual_suspense` slice from the pair's component. Both are
judged against the book before the batch, or as the last other operation of
the batch left it, so a revision that books the residual elsewhere first is
not followed by removing the corrected pair; the batch's own earlier unpairs
of sibling pairs in a group re-slice the rest without counting as a change.
Different txids are a hint, not
proof: a hop through an untracked wallet has two, so an unpair needs the
owner's explicit choice for that pair, and its reason records that choice.
The Review screen uses it for the pairs the owner picked, one or several,
so the recalculated journals are stored in the same transaction.

A `classify_pair_residual` operation is checked like an unpair: the pair
must still have the confirmed fingerprint and still leave its own
`reviewed_residual_suspense` after the batch's earlier operations, or plan
and apply refuse it with `review_case_changed`. Cases do not list it among
`supported_operations` (the frozen case shape); a case whose suspense came
from a pair accepts it.

For a simple legacy pair blocked by
`legacy_pair_fee_allocation_review_required`, cases offer `repair_legacy_pair`
with the same `pair_id`, `expected_fingerprint`, and `reason` fields. Preview
rebuilds the pair through the current authoring service in memory. Its
`before` and `after` effects list the pair's legs and allocations in msat under
`legacy_pairs`, so the changed source debit and residual are visible before
consent; explicit
apply appends the corrected component revision and the reason to its note.
The fingerprint and input version must still match and the legacy hold must
still exist. This revision operation is local CLI only; the AI boundary refuses
it with `interaction_required`. Grouped pairs keep the CLI update or
unpair-and-pair guidance.

Prices are decimal strings. Payouts, overrides, imports, manual/cached rates,
commercial/document prices and source-of-funds values share finite decimal
validation. NaN, infinity, malformed decimals, float overflow, exponents outside
-308…308, nonzero magnitudes below 1e-13, or magnitudes at or above 1e19
(including numeric mirrors rounded across that upper bound) return typed `validation` errors
before storage or fixed-point formatting. The lower bound prevents prices
comparing as zero in the tax engine. Negative zero normalizes to zero.
Finalized custody projection names the transaction when refusing invalid stored
pricing. Raw transaction exports leave invalid legacy prices blank. Invalid
legacy payout rows remain listed with `invalid=true` and can be deleted and
recreated. Split payout allocations fail closed until reviewed. A price
assertion still needs evidence: the module
checks arithmetic and records the reviewed assertion, rather than proving an
invoice's contents. An exclusion is never a substitute for explaining an owned
movement or missing acquisition basis. Native chain authority, component anchor
coverage and conservation retain their existing checks.

A partial direct swap payout applies its reviewed fiat value and carrying-value
policy only to the selected reviewed source allocation. An unmatched external
residual uses normal transaction pricing; without an admissible price it is
quarantined. The existing basis-provenance barrier can also hold subsequent
allocations of the same source. Payout terms never price that residual.
New payout reviews retain the exact decimal value without conversion through
a float; its text form may normalize (for example `0.0000001` may be stored as `1E-7`).
Historical float-derived terms retain their stored value; correcting
one requires an explicit replacement review, not an inferred rounding repair.

The chat's bounded review capability pack is selected by English/German review
requests or the Review screen. It includes case pagination, transaction and
transfer context, evidence reads and the shared plan/apply tools. A review turn
defaults to 16 model rounds (ordinary turns remain 8; explicit limits win).
At budget exhaustion the answer retains a bounded continuation packet with
case cursor/version and applied receipt IDs. A resumed agent inspects current
cases and retrieves receipts; unapplied plans must be reconstructed unless the
external CLI agent saved their artifact. Kassiber does not persist model
reasoning or create a separate background agent scheduler.

When a case needs input, the assistant can call `ui.review.request_input` with
canonical case IDs and their input version. Its read-only response offers one
of three actions: connect a wallet, import transaction history, or attach a
document to a single case. The chat renders that request as an action card and
opens the existing connection/import flow. History can be imported into the
case's existing connection. A document selected for a case is copied into its
managed attachments; analysis reads that same saved copy through an opaque
token. Supplying a file or creating a connection does not resolve a quarantine.

Successful input continues the same conversation with fresh cases. If another
turn or draft intervened, the card offers an explicit continuation instead.
Closing a dialog is not success; failed synchronization after connection setup
is shown as partial completion. Book and conversation changes invalidate old
cards. Dialog requests carry `expected_scope`, checked by the daemon before
dispatch, including network probes and explicit target profiles. Choosing
“I don't have this” asks the assistant to explain the remaining gap; it never
excludes a transaction or invents acquisition basis.

Before showing consent, the daemon recomputes the proposal's effects. Apply is
always once-only consent and stays pinned to the chat's original book. A digest
binds the content being reviewed; it never grants accounting authority. An AI
proposal that would change under privacy redaction or exceed the tool argument
limit is rejected with instructions to use local evidence identifiers or a
smaller batch. Network evidence gathering keeps its separate existing consent.

A receipt's `verified` status means the canonical rebuild completed and matched
the preview. Check `verification.report_ready` and remaining quarantines; verified
does not mean every case was resolved. Receipts are historical, not a promise
about a subsequently changed book. Retrying the same key and artifact returns
the original receipt even after the book changes; reusing the key for another
artifact fails. Preview and apply use recorded observations and prices with
identical semantics, without an extra sync/repricing pass only at application.

Applied receipts reference the existing transaction/component audit history;
they are included as bounded audit summaries, not as authored accounting
decisions. SQLCipher snapshots use the same binding and an ephemeral
in-memory encryption key; decrypted book pages are never exported to disk for
planning. Detailed component and guided-review contracts remain documented in
[custody-components.md](custody-components.md).

## Regression evidence

The audit is covered by ownership and tax-engine adapter tests, same-block
chronology tests, actual LWK/Core-record-to-matcher tests, database-backed
matcher loader tests, and scoped/core AI tool tests. The ordinary fast regtest lane follows recorded
node activity through sync, journal, report and XLSX export; the independent
chain-observer lane compares Bitcoin/Liquid adapters against local node truth.
These fixtures prove the specified cases, not the completeness of any user's
private book.

Exact exchange withdrawals are pinned by 26 Strike and River books:
`crates/custody/tests/exchange_txid.rs` compares the engine with the
finalized projections the Python reference produced for them, now frozen
goldens ([plan 22](../plan/22-python-removal.md#generators-become-frozen-goldens));
the four split payouts (`*_two_outputs`, `*_two_wallets`) were rewritten
when they began to book. `crates/custody/tests/exchange_txid_rules.rs`
covers Bitfinex, Bitcoin.de, Kraken and Binance rows (Binance's internal
transfers too), split payouts and deposits, and
`crates/journals/tests/exchange_split_payout.rs` books the split-payout
example above, and a Kraken and a Binance payout to an owned wallet, through
journal processing. The Docker
`demo-full` exchange book asserts the automatic `exchange_txid_exact` move;
its fast CSV replay, whose imported rows prove no owned output, still reviews
the withdrawal.

The remaining architecture boundary is explicit fee timing for multi-date HTLC
routes with a shortfall. A native link proves the movement but does not justify
booking every residual fee at the source timestamp. Do not bypass this with an
exclusion or price override. A complete automatic solution needs separately
timed fee evidence and in-transit custody in the custody-to-tax projection.
Period-boundary tests must verify both fee dates and the wallet/in-transit
balances between funding and return; moving the fee date alone is insufficient.
