# Key exposure

Key exposure is an optional check for the extra careful: preparation for
Q-day, the day a quantum computer might work out a private key from its public
key. Nobody can do that today, so nothing it finds needs action for everyday
use; the desktop says so. It checks the book's own Bitcoin addresses for
public keys that are already on chain and for address reuse (which also links
payments, a privacy issue today). It follows the model of
[Keyhole](https://github.com/callebtc/keyhole), but instead of deriving
addresses from a pasted xpub and querying a server for each one, it reads the
history that wallet sync already stored. It makes no network request.

## Why it matters

Most output types commit to a hash of a public key; the key itself appears on
chain only when the output is spent. Bare pay-to-pubkey (P2PK) and Taproot
(P2TR) outputs carry the key (for Taproot, the tweaked output key) from the
moment they are funded.

| Key on chain | Script types |
| --- | --- |
| As soon as coins arrive | P2PK, P2TR |
| Once the address is spent from | P2PKH, P2SH (including P2SH-P2WPKH), P2WPKH, P2WSH |

Receiving to one address more than once links those payments. Spending from an
address and receiving to it again leaves coins behind a key that is already
public. No address type is quantum-safe yet: moving coins to a type that hides
its key only shortens how long the key is public, and sweeping many addresses
into one links them on chain and costs fees, so the desktop suggests moving in
batches, if at all.

## Counting Taproot

Like Keyhole's "Count Taproot keys as exposed" setting, Taproot counting is an
option, on by default: a Taproot output's tweaked key counts as public from the
first receive (the quantum threat model). With it off (`--taproot-hidden`,
daemon `taproot_hidden: true`) a Taproot address counts like a hashed type:
exposed (`spent`) only once it is spent from, otherwise `hidden` with no
`public_key`. Bare P2PK always counts from the receive. The report echoes the
choice as `options.taproot_exposed`.

## Statuses

Every address that has held funds gets one status, the first that applies:

| Status | Meaning |
| --- | --- |
| `in_danger` (“Revealed by spending” or “Public on receipt” in the desktop app) | Still funded, and its public key is already on chain (spent from, P2PK, or Taproot) |
| `reused_funded` | Received several times and still funded; the next spend reveals the key for what is left |
| `reused` | Received more than once, now empty |
| `clean` | Received once |

An address that received once and was spent out is `clean`: its key is public,
but nothing is left behind it. `exposure` says separately when the key became
public (`on_receive`, `spent`, or `hidden`). When a spend revealed exactly one
key (P2PKH, P2WPKH, P2SH-P2WPKH) and the stored input or raw transaction carries
it, or the script
carries it (P2PK, P2TR), `public_key` holds it with its encoding
(`compressed`, `uncompressed`, `x_only`). Multisig and other script spends are
marked exposed without listing keys.

The summary also splits the funded coins by how their key got out:
`in_danger_spent_*` (a spend revealed it; moving the coins to fresh addresses
fixes it), `in_danger_on_receive_*` (P2TR or P2PK show it by type; only leaving
that script type changes it), `reused_funded_*`, and `clean_funded_*` (funded,
key not on chain). Each has a `_count` of addresses and a `_msat` total.

## Surfaces

- CLI: `kassiber reports key-exposure [--wallet W] [--taproot-hidden]`. JSON
  returns the full report; `--format table|csv` lists one row per address.
- Desktop: `ui.reports.key_exposure` with optional `wallet` (id or label) and
  `taproot_hidden` (boolean). The page's **Count Taproot from** choice sets it
  to false for **First receipt** and true for **First spend**. The key is
  public from the first receipt in either case.
- **Wallets → Addresses** shares that Taproot setting. When enabled, the
  optional **Key exposure** column uses one report for the selected wallet.
  The desktop matches both branches by network and full address, including
  spent addresses. A missing match is unassessed. Incomplete history still
  shows observed exposure but cannot establish that a key is hidden.
  Under **First spend**, a Taproot key that has yet to be spent from appears
  as **Not counted**.
- The report is a read with capability `read`, beside Privacy Mirror.
- Assistant and MCP: `ui_reports_key_exposure` (MCP `reports_key_exposure`),
  redacted; see [below](#assistant-and-mcp).

## What it reads

The report reads, inside one read-only savepoint:

- every stored Bitcoin transaction of the book: its outputs paying to a script
  in the sync's `observer_owned_scripts` are the wallet's receives, and every
  stored input (whichever wallet stored it) marks the outpoint it spends;
- the wallet output inventory (`wallet_utxos`): outputs the graphs did not show
  (file imports such as Wasabi), and outpoints the inventory saw spent or
  still unspent.

Outpoints are kept apart per network (`main` and `mainnet` are one network),
and receives are grouped by network and locking script, so one address watched
by two wallets counts once and names both. The script decides the address
shown (a script without an address form, bare P2PK, shows none), and an
inventory row with an address but no script is read by that address. An
outpoint the inventory reports as no longer unspent counts as spent even
without a stored spending input; it is then exposed without a key to show.
The exception is an unconfirmed output that left the inventory without a
spender while its wallet keeps transaction history and no longer stores the
funding transaction (retracted after a replacement): that transaction counts
as replaced and its output as never received. An
input whose `prevout` names one of the book's scripts counts as a spend from
that address even when the funding output is not stored, and when the input is
the wallet's own (its script is in the sync's owned list) it also counts as a
receive of that outpoint, with the prevout's amount. A spend's key is read from
the stored input or, when the graph left the unlocking data out, from the raw
transaction. When two observations name different amounts for one output, the
amount stays unknown (`coverage.amount_conflicts`) instead of keeping the
first. Removed or conflicted transactions are skipped. When two stored
transactions spend the same output, a confirmed one (by its graph or the
row's stored confirmation time, which Bitcoin Core graphs leave out) wins over
an unconfirmed one, which counts as replaced (`coverage.transactions_replaced`, with its
unconfirmed descendants): its outputs
never existed (unless the inventory still reports one unspent), and its other
inputs stay unspent but count as exposed, since its broadcast put their
unlocking data out. A key one of its never-existing outputs carried (bare
P2PK) or a spend of one revealed still exposes that key's other scripts, as
does a key any stored input revealed for a script the book does not watch. A zero-value output counts as received but never as
funded. A key one script put on chain also exposes
the other single-key scripts of that key (P2PKH, P2WPKH, P2SH-P2WPKH), as a
multi-script xpub watch wraps one key in each, whichever encoding of the key
was revealed (SegWit scripts use the compressed one); Taproot output keys are
tweaked and never match. `--wallet` restricts the receives to that wallet; spends,
other wallets' inventory spent state of a shared outpoint, and keys another
wallet put on chain are still read book-wide.

The report covers only what sync has found: addresses beyond the gap limit or
of script types the wallet's descriptors do not watch are not checked. Keyhole
derives every script type from the same xpub to find coins sent to another
format; Kassiber does not, because that needs new lookups for addresses the
wallet does not watch.

## Coverage

`coverage` counts the examined transactions and what could not be assessed:
rows without a transaction graph (CSV imports, custodial records), graphs
without the sync's owned-script list, removed transactions, other chains
(Liquid is not assessed), unreadable rows, and inventory outputs with neither a
script nor an address that yields one (`inventory_unreadable`), outputs whose
observations disagree on the amount (`amount_conflicts`), and replaced
transactions (`transactions_replaced`, informational). `complete` is false
when any Bitcoin row lacked a graph or ownership, any of these was unreadable,
or an amount conflicted, so a `clean` summary over incomplete
coverage is not a guarantee. Amounts are integer msat strings; an output
without a known amount leaves the totals `null`.

## Privacy

The report runs locally and contacts nothing (`coverage.egress` is `none`). Its
desktop and CLI payloads carry addresses, scripts, outpoints and public keys
already visible on chain so the owner can act on them; they never carry
descriptors, xpubs, derivation paths, or wallet configuration.
The address browser keeps just the classification and counts indexed by
network and address. Its evidence dialog shows no keys or outpoints.

## Assistant and MCP

The assistant and MCP read the report through `ui_reports_key_exposure`
(MCP `reports_key_exposure`, at every grant), with the same `wallet` and
`taproot_hidden` arguments. It gets the counts, not the chain identities:
`options`, the scope wallet's id and label, every `summary` field, every
`coverage` field, and `wallets`, one entry per wallet with its address counts
by status (`in_danger_count`, `reused_funded_count`, `reused_count`,
`clean_count`), `exposed_key_count`, `funded_msat`, `in_danger_msat`,
`reused_funded_msat` and `script_type_counts`. An address two wallets watch
counts for both. Fields are kept by name, so a field the report gains later
stays out of the assistant's view until it is added to the projection
(`crates/ai/src/key_exposure.rs`). Addresses, scripts, outpoints, transaction
ids, public keys and timestamps are left out; the page shows them to the
user. The desktop page asks the assistant under its own screen route,
`/key-exposure`, with the `privacy` pack.
