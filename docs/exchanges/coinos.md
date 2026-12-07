# Exchange spec: Coinos

Intake decisions for the custodial coinos.io account; the contract lives in
[the reference](../reference/coinos.md), open questions in TODO.md.

- **Display name:** Coinos
- **Slug:** `coinos` (wallet and backend kind `coinos`, `wallets sync-coinos`,
  provider `Coinos`). No file format and no `import-coinos`: the web app's
  CSV export is not usable (see 5).
- **Logo:** the Coinos ring mark from the official web app
  (`static/images/icon.svg` of the coinos-ui repository on git.coinos.io,
  commit 374afce1), set on a white disc so it reads on light and dark tiles.
  The mark is Coinos's trademark; the repository is AGPL-3.0.
- **Spec status:** implemented (API sync), 2026-12-05. Row types are
  `sample` where the regtest recording (official coinos-server d1db874a)
  confirmed them, `docs` (read from the server source) otherwise.

## 1. Custodial model

- **Custodial:** yes. coinos.io (v2) keeps one sats balance per account,
  filled and emptied over Lightning (BOLT11 and BOLT12), on-chain Bitcoin,
  Liquid, transfers to other Coinos users, Cashu ecash and funds (pots).
- **Integration shape:** active custodial ledger (`full`), API only.
- **Mirror importer:** Bitpanda (key-only API) for the transport,
  Bitfinex and Bitcoin.de (BTC-only readers) for the mapping.
- **What it adds over a descriptor wallet:** the custodial balance has no
  descriptor; every payment in and out is only in Coinos's ledger.
- **Assets:** BTC only (sats). Liquid payments move the same sats balance
  over the Liquid network: they book as BTC with the `liquid` rail marker,
  never as a held `LBTC` balance (owner, 2026-12-05).
- **Savings:** Coinos v2 and v3 Savings are plain BIP84 on-chain wallets;
  add them as descriptor wallets. This importer never books them.
- **No-code alternative considered?** The web CSV lacks txids, payment
  hashes and the account's network split, and writes local `Date.toString()`
  times; the API is the only exact source.

## 2. Austrian tax notes

- **Exact execution price?** None. Coinos never trades: its `rate` is the
  display rate of the user's fiat currency at payment time, not an
  execution price. Rows are unpriced; journals price them from the rates
  cache like any movement.
- **KESt:** not applicable (no trades, not an Austrian provider).
- **Under-specified rows:** every row is a movement. Receipts and payments
  to other people (Lightning, internal, ecash) book as deposits and
  withdrawals: a receipt is a conservative acquisition, a payment a presumed
  disposal, unless the owner's own wallet pairs with it or the owner
  reviews it. Merchant income is not guessed (merchant evidence is a
  separate follow-up).

## 3. Row types

`type` of a `/payments` record; direction by the sign of `amount`
(negative on sends). Every row also needs `confirmed: true`; an unconfirmed
row (a pending on-chain or Liquid receipt, an in-flight Lightning send) is
counted in `skipped.unconfirmed_payments` and read again by a later sync.

| Provider type value | Meaning | Kassiber `kind` | `direction` | Action | Source | Notes |
|---|---|---|---|---|---|---|
| `lightning`, amount > 0 | Lightning invoice paid to the account | `deposit` | inbound | import | sample | `normalized_network: "lightning"`; a 64-hex `payment_hash` kept in raw_json and as the typed payment hash; preimage (`ref`) and invoice (`hash`) dropped |
| `lightning`, amount < 0 | Lightning payment | `withdrawal` | outbound | import | sample | fee = `fee` + `ourfee` (`ourfee` as charged, net of Coinos's free-tier credit); typed payment hash from the bolt11 in `hash` (a BOLT12 invoice `lni1…` or keysend label: from the preimage); invoice (`hash`) and preimage dropped; listed `confirmed: false` while in flight and deleted if it fails |
| `bolt12`, amount > 0 / < 0 | BOLT12 offer receipt / payment | `deposit` / `withdrawal` | in / out | import | sample (receipt), docs (payment) | as `lightning`; a receipt's `hash` is the BOLT12 invoice (`lni1…`) |
| `bitcoin`, amount > 0 | On-chain deposit | `deposit` | inbound | import | sample | `txid` and `vout` from `ref` (`txid:vout`), receiving address (`hash`) as `_kassiber_address`; `confirmed: false` until one confirmation |
| `bitcoin`, amount < 0 | On-chain withdrawal | `withdrawal` | outbound | import | sample | `txid` = `hash`; fee = `fee` + `ourfee`; `confirmed: true` already in the mempool; the raw transaction (`hex`) is dropped |
| `liquid`, amount > 0 / < 0 | Liquid deposit / withdrawal of the sats balance | `deposit` / `withdrawal` | in / out | import | sample | asset `BTC`, `normalized_network: "liquid"`, Liquid txid as `liquid_txid` (never `txid`), a receipt's unconfidential address as `liquid_address`; `hex` dropped |
| `internal`, amount > 0 / < 0 | Payment from / to another Coinos user | `deposit` / `withdrawal` | in / out | import | sample | `normalized_network: "internal"`; a send's `tip` joins its fee; counterparty (`ref`, `with`) and the invoice Coinos made for it (`hash`, a BOLT11) dropped |
| `fund`, amount > 0 / < 0 | Withdrawal from / payment into a fund (pot) | `deposit` / `withdrawal` | in / out | import | docs | `normalized_network: "internal"` |
| `ecash`, amount > 0 / < 0 | Cashu token redeemed / minted | `deposit` / `withdrawal` | in / out | import | docs | `normalized_network: "ecash"` |
| `reconcile`, amount > 0 / < 0 | Admin balance correction | `deposit` / `withdrawal` | in / out | import | docs | `normalized_network: "internal"` |

- **Amounts:** integer sats. A receipt stores `amount + tip` (Coinos keeps
  the tip apart) with no fee; a send stores `-amount` with `fee + ourfee`
  (plus `tip` for an internal send) as its fee. A receipt naming a fee, an
  amount of zero without a tip, or any non-integer amount, fee or tip refuses
  the sync, naming the payment.
- **Fallback for unrecognized types:** none: an unknown `type` refuses the
  sync by payment id; no sign-based guess.
- **Types still unverified (`docs`-only):** `ecash` (needs a Cashu mint),
  `fund` (discontinued upstream, "Funds have been discontinued"; its
  history stays listed), `reconcile`, BOLT12 payments.
- **Types whose meaning is unknown:** none known.

## 4. Sample exports

- **Files / location:** [samples/coinos/](samples/coinos/): `payments.json`,
  the read-only `GET /payments` answer of one regtest account after every
  scenario (17 payments; regtest values only), and `payments-inflight.json`,
  the same account while a failing Lightning payment was in flight, and
  `invoices.json`, its `GET /invoices` answer (11 invoices, read as
  [merchant evidence](../reference/coinos.md#merchant-invoices)). The
  loopback tests read both and also build synthetic records for the types
  regtest did not reach.
- **Row types covered:** Lightning receipts and payments, a BOLT12 receipt,
  on-chain and Liquid receipts and payments, internal receipts (with a tip)
  and payments.
- **Row types NOT yet covered by real data:** ecash, fund, reconcile,
  BOLT12 payments.

## 5. Export format details

- **Format:** JSON from the REST API. The web "export CSV" (coinos-ui)
  writes local `Date.toString()` times, the preimage as `ref`, no txid or
  payment hash and blank zeros: not supported.
- **Documentation URL:** the signed-in `https://coinos.io/docs` page; the
  server source on git.coinos.io (`routes/payments.ts`, `lib/payments.ts`,
  `lib/types.ts`, `lib/auth.ts`).
- **Timezone:** `created` is Unix **milliseconds** (UTC).
- **Number locale:** JSON integers (sats); `rate` a float.
- **Signed amounts:** yes, `amount` is negative on sends.
- **Stable row id:** `id` (UUID v4) → `coinos:<id>`.
- **On-chain txid:** a send's `hash`; a receipt's `ref` (`…:txid:vout`).
  **Lightning hash:** `payment_hash` on receipts; a send's `hash` is the
  full BOLT11 (dropped; decoding it is follow-up A2).
- **Fees:** `fee` (network or routing, sats) and `ourfee` (Coinos, sats) on
  sends.

## 6. API connection

- **Has an API?** yes, `https://coinos.io/api` (self-hosted instances keep
  the URL configurable).
- **Auth model:** `Authorization: Bearer <JWT>`. The read-only token (payload
  `{"id": "<uid>-ro"}`, no expiry, not revocable on its own) is shown on the
  signed-in `coinos.io/docs` page; the server accepts it only for GET
  `/invoice…`, GET `/payments…` and POST `/invoice…`. The main token (id
  without `-ro`) can spend: Kassiber refuses it locally, before any request,
  by decoding the JWT payload.
- **Endpoints:** `GET /payments` (no `limit`: the whole list plus the
  archive, newest first, `{payments, count, incoming, outgoing}`; paging
  with `limit`/`offset` is broken upstream, later pages come back empty and
  `count` is the page size, so the sync never pages); the key
  check adds `GET /payments?limit=1` and `GET /me`, which the read-only token
  must be refused.
- **Balance:** none; the read-only token cannot read `/me`.

## 7. Open questions / follow-ups

- A2: Lightning payment-hash linking (typed `payment_hash`, BOLT11 decoding
  for sends, adapter provenance in custody).
- B: Coinos v3 history CSV (Ark spending account).
- C: merchant evidence (invoices, items, fiat price) in a source-neutral
  provenance table.
- D: BTCPay-style Coinos onboarding replacing the plain key dialog.
- Confirm ecash, fund, reconcile and BOLT12 payments with real records.
