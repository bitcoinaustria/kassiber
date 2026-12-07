# coinos v3

coinos v3 is a self-custodial browser wallet with two balances:

- **Savings**, an on-chain BIP84 wallet (`m/84'/0'/0'`);
- **Spending**, an Ark wallet (bark/captaind protocol) that also pays and
  receives Lightning through the Ark server.

It has no API. Kassiber reads the history export the app writes for both
balances and books **Spending** only; **Savings** is an ordinary descriptor
wallet that Kassiber observes itself. The intake spec is
[docs/exchanges/coinosv3.md](../exchanges/coinosv3.md); the importer is
`crates/wallets/src/file_import/coinosv3.rs`, pinned to the app's source at
git.coinos.io (`coinos/v3` `8249966`, `src/app.js` `historyCsv`,
`src/features/ark.js` `arkCsvRow`).

## Setting it up

In the desktop, Add connection → **Coinos** sets up both balances at once:
pick the export, paste the Savings zpub, and the setup creates the two
wallets below ([desktop setup](coinos.md#desktop-setup)). On the command
line:

1. **Savings.** In the app open Savings → Show public key and copy the zpub.
   Add it as a descriptor wallet. The desktop reads a pasted zpub directly
   (Add connection → Wallet export; SLIP-132: it becomes `wpkh(xpub…/0/*)`
   and `wpkh(xpub…/1/*)`, the addresses of
   `wpkh([fp/84'/0'/0']xpub…/<0;1>/*)` without the origin, which a zpub does
   not carry). On the command line a bare zpub is no descriptor; wrap it,
   and the zpub inside is read as its xpub:

   ```bash
   kassiber wallets create --label "coinos Savings" --kind descriptor \
     --descriptor 'wpkh(zpub6r…/0/*)' --change-descriptor 'wpkh(zpub6r…/1/*)'
   kassiber wallets sync --wallet "coinos Savings"
   ```

2. **Spending.** In the app open Settings → Wallet and export the history
   (`coinos-history-YYYY-MM-DD.csv`). Import it into a `coinosv3` wallet:

   ```bash
   kassiber wallets create --label "coinos Spending" --kind coinosv3
   kassiber wallets import-coinosv3 --wallet "coinos Spending" \
     --file coinos-history-2026-01-15.csv
   ```

   Another wallet kind is refused (`wallet_kind_mismatch`), so the export
   never lands in the Savings wallet. Re-import a newer export at any time:
   rows already in the book are matched by id and not duplicated
   ([re-importing](imports.md#re-importing-a-newer-export)).

## Mapping

The `Account` column is translated; Kassiber knows the Savings and Spending
labels of every language the app ships and checks them against the row's
shape (Savings rows are on-chain `send`/`receive` only). Rows are refused,
never guessed, when the label, type, rail or status is unknown.

| Type | Rail | Kassiber | Reference kept |
|---|---|---|---|
| Savings `send`, `receive` | `onchain` | not booked (`coinosv3_skipped.savings`) | — |
| `receive` | `ark`, `lightning` | `receive`, inbound | VTXO id (`raw_json.vtxo_id`) |
| `ln-receive` | `lightning` | `receive`, inbound; **held** when it may tell a stored receive again | payment hash, decoded from the invoice |
| `board` | `onchain` | `deposit`, inbound | txid (`raw_json.txid`) |
| `send` | `ark` | `send`, outbound | VTXO id |
| `ln-send` | `lightning` | `send`, outbound | payment hash |
| `offboard`, `exit` | `onchain` | `withdrawal`, outbound | txid, and `To` when it is an on-chain address |
| `refresh` | `ark` | `fee`: amount 0, the renewal fee | Ark round txid (`raw_json.ark_round_txid`, never a pairing txid); one row per paid renewal |
| `spent-elsewhere` | `ark` | `send`, outbound, **held** | VTXO id |

- Amounts are integer sats. Incoming rows must state no fee and
  `Net = Amount`; outgoing rows `Amount ≤ 0`, `Fee ≥ 0` and
  `Net = Amount − Fee`, booked as the amount with the fee apart. Anything
  else, a non-integer, or a row that moves nothing refuses the file.
- `pending` rows are skipped and counted (`coinosv3_skipped.pending`); a free
  renewal the user asked for (fee 0) is counted as `free_renewal`.
- Ids: `coinosv3:<type>:<reference>`; a row without one (a receive the app
  folded from several coins) uses `coinosv3:<type>:<date>:<net sats>`. The
  same id twice in one file is one row when the rows are identical and have
  a reference, and refuses the file otherwise.
- Renewals: one Ark round can hold several paid renewals (the app schedules
  one per coin), each its own row naming the same round txid. A renewal's id
  is `coinosv3:refresh:<round txid>:<date>:<fee sats>:<n>`, where `n` numbers
  the rows identical in all of these, in file order: every paid renewal is
  booked, none refuses the file, and the same or a newer export numbers them
  alike again.
- Networks: an invoice (decoded, then dropped) and an on-chain `To` must
  belong to the book's network (mainnet in a book without a network
  binding). A signet `lntbs` invoice in a mainnet book, or a `tb1` address,
  refuses the file naming the row (`book_network_mismatch`).
- **Held for review:** `spent-elsewhere` is a coin the Ark server reported
  spent with no movement in the export explaining it ("details not synced",
  for example a payment made on another device). It is stored excluded from
  accounting, tagged `coinosv3-review` and `coinosv3-spent-elsewhere`, and
  counted in `coinosv3_held`; include it (`metadata include`) or pair it once
  the payment is found. It never becomes a guessed disposal.
- **Held as a possible duplicate:** once the device syncs, the app folds an
  Ark `receive` into the `ln-receive` that delivered that coin, so a newer
  export lists only the Lightning receipt (by payment hash, maybe at another
  time). On re-import, a new `ln-receive` is stored excluded, tagged
  `coinosv3-review` and `coinosv3-possible-duplicate`, and counted in
  `coinosv3_possible_duplicates` (and `coinosv3_held`) when a stored,
  included Ark-rail `receive` of this wallet has the same amount, lies inside
  the new file's dates and is absent from it. Its description names that
  receive. Nothing is merged or deleted: compare the two, exclude one and
  include the other.
- **Dropped:** the `Invoice` column (a full BOLT11, read only for its payment
  hash), the fiat column, the `Note` column, and every `To` that is not an
  on-chain address (Ark addresses, Lightning addresses, LNURLs, npubs).

The result adds `coinosv3_skipped`, `coinosv3_held` and
`coinosv3_possible_duplicates` when non-zero, counts the skipped rows in
`skipped`, and a `next_step` when Savings rows were left out.

## Links to other wallets

- **Board, offboard, exit** store the on-chain txid where custody reads a
  self-custodial row's txid, so they meet the Savings descriptor wallet's
  observed send or receipt as one event. A file row is not an observation,
  so both legs are held for review, as BTCPay Bark's are: the coinos row as
  `recorded_transfer_authority_conflict`, the Savings row as
  `transfer_pair_dependency_blocked`. Neither books a disposal or an
  acquisition until a custody review pairs them (the board's Ark service fee
  is not in the export: the board row states what arrived, the Savings send
  what left). The observed leg is held only for a row this importer stored:
  it marks its rows with the reserved raw key `_kassiber_coinosv3`, which
  every other input has stripped, and the row's raw type must be `board`,
  `offboard` or `exit`. A generic file's row in a `coinosv3` wallet naming
  the same txid is held alone.
- **Lightning rows** carry a typed `payment_hash` with the importer's
  provenance (`coinosv3_csv` is trusted like `phoenix_csv`), so a platform's
  Lightning withdrawal or deposit naming the same hash links as an
  own-account transfer ([exchange Lightning payments](custody-resolution.md#exchange-lightning-payments)).
  A coinos.io Lightning send links to the `ln-receive` it paid the same way
  ([Coinos](coinos.md#lightning-payment-hashes)). A `receive` the coinos
  registrar forwarded from Lightning names only its VTXO and stays
  unlinked; `transfers suggest` offers it with a payment of the same amount
  by amount and time.
- Ark `send` and `receive` rows (VTXO ids) stay unlinked movements.

The `coinosv3` wallet kind is not a Lightning wallet kind: its on-chain rows
keep their chain scope, and pairing never labels a board as a submarine swap.
