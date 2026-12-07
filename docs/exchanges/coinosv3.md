# Exchange spec: coinos v3

- **Display name:** coinos v3
- **Slug:** `coinosv3` (`coinosv3_csv`, wallet kind `coinosv3`,
  `wallets import-coinosv3`). No pricing provider: the export's fiat column is
  dropped.
- **Logo:** the Coinos mark, `assets/logos/integrations/coinos.svg` (shared
  with coinos.io: one Coinos setup in the desktop), identifying the import
  source only.
- **Spec status:** implemented from the v3 app's source
  (git.coinos.io `coinos/v3` at `8249966`, 2026-12-03); no real export seen
  yet. Synthetic sample: [`samples/coinosv3/`](samples/coinosv3/).
- **Date / author:** 2026-12-05, Kassiber maintainers.

## 1. Custodial model

- **Custodial / non-custodial / both:** non-custodial. coinos v3 is a
  self-custodial browser wallet with two balances: **Savings**, a BIP84
  on-chain wallet (`m/84'/0'/0'`), and **Spending**, an Ark wallet
  (bark/captaind protocol) that pays and receives Lightning through the Ark
  server.
- **Integration shape:** a self-custody wallet export, like Phoenix: every
  completed Spending row becomes a transaction of a `coinosv3` wallet
  (another wallet kind is refused). Savings rows are never booked; Savings is
  a plain descriptor wallet the user adds from the zpub the app shows
  (owner decision 2026-12-05).
- **Mirror importer:** Phoenix (`phoenix_csv`) for the wallet kind, the
  payment-hash provenance and the file-wallet wiring; Bull Bitcoin's wallet
  export for the review hold.
- **What the export adds over a plain descriptor wallet:** the Ark balance,
  which no chain observer sees, and its boundary moves (board, offboard,
  exit) by txid.
- **Assets:** BTC only.
- **No-code alternative considered?** The generic ledger cannot tell Savings
  from Spending rows (localized labels) or drop the invoice column.

## 2. Austrian tax notes

- **Exact execution price + cost basis + fees per trade?** No trades. The
  fiat column is the app's own estimate at the time and is not stored; rows
  are priced like any wallet row.
- **Withheld / reported Austrian KESt?** No.
- **Row types with under-specified tax semantics:** `spent-elsewhere` (the
  Ark server reported a coin spent that no movement explains): held for
  review, never a disposal. A newer export's `ln-receive` that may be an
  earlier export's Ark `receive` told again: held for review as a possible
  duplicate, never merged.

## 3. Row types

`historyCsv` (`src/app.js`) writes the Savings rows; `arkCsvRow`
(`src/features/ark.js`) writes the Spending rows from the movements the Ark
manager records (`src/ark/manager.js` `_movement`). Rail is `lightning` for
`ln-*` rows and receives the coinos name registrar forwarded from Lightning
(`viaLn`), `onchain` for `ONCHAIN_ARK` (`board`, `offboard`, `exit`), else
`ark`. Failed moves are omitted by the app; pending rows carry status
`pending`.

| Account | Type | Rail | Meaning | Kassiber `kind` | `direction` | Action | Source |
|---|---|---|---|---|---|---|---|
| Savings | `send`, `receive` | `onchain` | Savings on-chain transaction | — | — | skip (`savings`) | docs |
| Spending | `receive` | `ark` | Ark payment received (several coins of one payment fold into one row without a reference) | `receive` | inbound | import | docs |
| Spending | `receive` | `lightning` | payment to `name@coinos.io` the registrar forwarded | `receive` | inbound | import | docs |
| Spending | `ln-receive` | `lightning` | Lightning invoice paid to the wallet | `receive` | inbound | import | docs |
| Spending | `board` | `onchain` | coins moved in from chain (Savings) | `deposit` | inbound | import | docs |
| Spending | `send` | `ark` | Ark payment (also an Ark gift) | `send` | outbound | import | docs |
| Spending | `ln-send` | `lightning` | Lightning payment | `send` | outbound | import | docs |
| Spending | `offboard` | `onchain` | coins moved out to an on-chain address | `withdrawal` | outbound | import | docs |
| Spending | `exit` | `onchain` | unilateral exit claimed to a Savings address | `withdrawal` | outbound | import | docs |
| Spending | `refresh` | `ark` | VTXO renewal: only its fee | `fee` | outbound | import (fee only); free renewal: skip (`free_renewal`) | docs |
| Spending | `spent-elsewhere` | `ark` | coins the server reports spent with no movement (`reconcile`, note "details not synced") | `send` | outbound | **hold** (excluded, tagged) | docs |
| any | any | any | status `pending` | — | — | skip (`pending`) | docs |

- **Fallback for unrecognized types:** none. An unknown Account label, type,
  status or rail refuses the whole file, naming the row (the playbook's
  sign-based fallback is not used: the type table above is the app's
  complete set at `8249966`).
- **Types still unverified (`docs`-only):** all.
- **Types whose meaning is unknown from sample + docs:** none.

## 4. Sample exports

- **Files / location:** [`samples/coinosv3/coinos-history-2026-01-15.csv`](samples/coinosv3/coinos-history-2026-01-15.csv),
  synthetic: written the way `historyCsv`/`arkCsvRow` write it (CRLF, the
  app's quoting), with made-up txids, VTXO ids and unsigned BOLT11 strings.
- **Row types covered by the samples:** every row above.
- **Row types NOT yet covered (need more samples):** a real export.

## 5. Export format details

- **Format:** CSV, `coinos-history-YYYY-MM-DD.csv`, Settings → Wallet →
  history export.
- **Documentation URL:** the source: `src/app.js` (`historyCsv`),
  `src/features/ark.js` (`arkCsvRow`, `ONCHAIN_ARK`, `lnPendingMove`),
  `src/ark/manager.js` (movement types), `src/i18n.js` and
  `src/locales/*.json` (`savingLabel`, `spendingLabel`) on git.coinos.io.
- **Delimiter / encoding:** comma, UTF-8, CRLF; header
  `Date (UTC),Account,Type,Rail,Amount (sats),Fee (sats),Net (sats),Net (<CUR> at the time),Status,Transaction / payment hash,To,Invoice,Note`.
- **Timezone of timestamps:** UTC, `YYYY-MM-DD HH:MM:SS`.
- **Number locale:** integer sats, no separators.
- **Are amounts signed?** Yes: Amount negative on outgoing rows; Fee only on
  outgoing rows; Net = Amount − Fee (outgoing), Net = Amount (incoming). The
  type decides the direction; a sign or sum that disagrees refuses the file.
- **Stable row id column:** none. Kassiber's id is
  `coinosv3:<type>:<reference>`; a row without a reference (a folded receive,
  a Lightning receive whose invoice is missing) uses
  `coinosv3:<type>:<date>:<net sats>`. A renewal uses
  `coinosv3:refresh:<round txid>:<date>:<fee sats>:<n>`: one round can hold
  several paid renewals (`src/ark/manager.js` schedules one per coin), all
  naming the same round txid, and `n` numbers those identical in round, date
  and fee in file order.
- **On-chain txid column / Lightning hash column:** `Transaction / payment
  hash`: txid (board, offboard, exit, refresh's Ark round), payment hash
  (`ln-send`; `ln-receive` names none, its hash is decoded from `Invoice`),
  or VTXO id (`txid:vout`, Ark rows).
- **Fee columns:** `Fee (sats)`. A board's Ark service fee is not exported
  (the board row states what arrived).

## 6. API connection

- **Has an API?** No: the app keeps its history in the browser.

## 7. Open questions / follow-ups

- A board, offboard or exit names the on-chain transaction the Savings
  descriptor wallet observes. Custody pairs them by txid as a same-event
  candidate and, without an exact rule for a file-imported self-custody
  wallet, holds both legs for review (the coinos row as
  `recorded_transfer_authority_conflict`, the Savings row as
  `transfer_pair_dependency_blocked`) instead of booking a disposal or
  acquisition. An exact rule (like BTCPay Bark's `bark_txid_exact`) needs the
  board service fee, which the export does not state.
- `lnFoldedIds` (`src/ark/manager.js`) hides a receive the app later learns
  was a Lightning receipt's coin: an export taken before that shows the
  receive, a later one only the `ln-receive` (by payment hash, maybe at
  another time). On re-import the receipt is held for review as a possible
  duplicate when a stored, included Ark-rail `receive` of the same amount is
  inside the new file's dates and absent from it. `tagLnReceives` may also
  relabel an Ark receive as Lightning (rail `lightning`), which changes no
  id. A real export would show how often either happens.
