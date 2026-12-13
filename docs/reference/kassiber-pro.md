# Kassiber Pro

Pro is an **experimental Bitcoin wallet for external signers**. It can submit
a real mainnet payment. Use a disposable test book and test funds while
physical device and firmware testing is outstanding. The default build stays
watch-only. Neither build has a software spending key store.

## Run locally

Follow the [desktop prerequisites](../../crates/kassiber-desktop/README.md#run-it).
Pass `--pro` first. The launcher builds the paired debug binaries in `target/pro`.
The full wordmark reads **KASSIBER PRO** beside the **ALPHA** banner. There is no edition switch
in the standard app.

### Try the offline demos

On macOS, install the Xcode Command Line Tools and [rustup](https://rustup.rs/).
Run either command at the root of a source checkout. The first build needs
internet access for the pinned Rust toolchain, crates and Rune. Neither demo
needs a node, a device or a download of the repository's test data.

```bash
bash crates/kassiber-desktop/scripts/run.sh --pro --demo-signet --lang de
```

This opens **Firmenkasse**, a synthetic 2-of-2 Signet wallet. Open **Atelier · Design**
to see its verified witness, transaction graph and RBF and CPFP options. Use
**All wallets** to switch to **Betriebsausgaben**, a single-signature wallet.
To test a new transaction, copy an address from the second wallet and create
a draft in the first. You can review or export the unsigned PSBT. The example
uses public test keys, fictitious coins and local EUR and USD prices. You
cannot sign a new transaction with those keys in Kassiber. Never fund these
addresses or use this configuration for a real wallet.

```bash
bash crates/kassiber-desktop/scripts/run.sh --pro --demo --lang de
```

This opens **Wallets & sources** in the [bundled demo book](demo.md). Its
address-based Bitcoin wallets are useful for inspecting a long history.
Use the Signet demo above to create a transaction.

Both commands start with a fresh private directory under `/tmp` and isolated
preferences. They set `KASSIBER_NO_EGRESS=1` for the running app and daemon.
Each run prints its directory in the terminal. The directory can be removed
after closing the app. Use `--lang en` for English.

### Use an existing test book

To inspect a disposable book offline, run the following from the repository root.

```bash
KASSIBER_NO_EGRESS=1 crates/kassiber-desktop/scripts/run.sh --pro --data-root /path/to/copy/data
```

The example blocks sync and broadcast. USB and local file actions work
offline. To test sync, use a test book with your own Electrum backend and
start the launcher without the override. Offline mode must also be off.
There is no hosted signing service, device bridge, Python or Java runtime.

## Add a wallet

Public setup and configuration exchange work in **both desktop editions**.
The regular build remains watch-only. Selecting a source does not open USB,
start a camera or sync. The category menu sits next to search.

1. Open a book bound to a Bitcoin network. Select **Wallets & sources → Add wallet**.
   In **Add connection**, select a hardware wallet under **Wallets**, then
   choose USB or a QR code or file where supported. **Continue** carries
   the selection to the first signer. Reading a device or scanning a code
   requires a separate action. To assemble multisig from individual keys,
   choose **Wallet export → Set up multisig**. These options are hidden
   while amounts are masked and when importing history.
   For an existing descriptor or plaintext BSMS configuration, choose
   **Wallet export → Import wallet**. The Ledger entry also offers Ledger
   Live CSV import. **Address list** watches individual addresses.
   For external signers, name the wallet and choose single signature
   (native SegWit P2WPKH, BIP84) or multisig
   (P2WSH sortedmulti, BIP48 script type 2). The multisig preset is 2 of 3.
   Choose a threshold from 1 through the signer count, with 2 to 15 signers.
2. The setup page fills the window below the title bar. Select **Add signers**.
   Each slot accepts one public account and
   an optional local name, such as “Finance” or “Backup”. If you picked
   USB in the catalog, the first slot opens with that device selected.
   For another slot, choose **Connected hardware wallet** to use USB.
   Check the device's account path. The default is account 0
   with coin type 0 on mainnet and 1 on test networks. Set **Account index**
   to read another account. The displayed path updates to
   `m/84'/coin'/account'` or `m/48'/coin'/account'/2'`. Each account is a
   separate wallet record. A public account key cannot derive a hardened
   sibling account. Kassiber does not scan or merge sibling accounts.
   Connect one unlocked
   device of the selected type and choose its USB button. Compare pairing
   codes if prompted. Never enter private keys, PINs, seed words or wallet
   passphrases in Kassiber.
3. Alternatively, choose **Air-gapped hardware wallet** to scan a QR or open a file, or
   **Paste an extended public key** to enter a public account key (xpub/tpub and matching
   zpub/vpub or Zpub/Vpub), its master fingerprint and path. An origin such
   as `[12345678/84'/1'/0']` may precede the key. Supported public JSON
   forms include Coldcard generic and multisig exports and records with
   `masterFingerprint`, `derivation` and `xpub`. Account text is limited to 32 KiB.
   For multisig, choose **Load BSMS key** for each signer’s signed plaintext
   BIP129 round-one record. Kassiber checks the `00` token, the account
   origin and the legacy Bitcoin message signature against the public key
   during review. A failed signature blocks creation. For a complete
   coordinator file use **Import wallet → Open wallet file or BSMS**.
   Encrypted BSMS files and BIP322 signatures are unsupported.
4. In multisig, enter a name and import a public key. **Next signer**
   advances to the next empty slot. Select any signer in the list to edit
   that slot. Changing
   wallet type clears the keys and reducing the count removes trailing
   slots. Choose **Review wallet** to check all
   the keys together. Check the threshold, every fingerprint and
   derivation, and compare the first receive and change addresses independently
   on trusted devices. **Compare address** accepts either address as
   shown on the corresponding device. A partial entry or a mismatch blocks
   creation even when folded. Clear the entry to skip that optional check.
   Text equality alone cannot authenticate cosigners. For multisig,
   **Export BSMS for signers** saves the round-two coordinator file from
   this review, before you create the wallet. It contains the public
   descriptor and first receive address. Exchange it privately and have
   each signer check the policy, all origins and the first address.
   Save an independent backup of the complete public descriptor, including
   every cosigner and origin, for multisig recovery.
5. Choose a server or configure one later and press **Create wallet**. The
   ordinary descriptor wallet stores both branches. Sync explicitly before
   using Coins. Pro actions are hidden while sensitive data is masked.

## Offline devices and recovery

For devices such as Passport or COLDCARD, use the public account export
appropriate to the chosen script. In a BC-UR `crypto-account` containing
several script types, Kassiber requires one matching native SegWit account
(BIP84 or BIP48 P2WSH cosigner). A public `crypto-hdkey` needs the origin,
chain code and parent fingerprint. Verify each origin independently. QR
support depends on the device's encoding and firmware.

For existing wallets choose **Wallet export → Import wallet**. Public
descriptor text can contain a multipath policy, both branches or Sparrow's
matching combined and separate descriptors. For Bitcoin Core
`listdescriptors` JSON or `importdescriptors` arrays, choose the account
explicitly when there are several. Only active pairs or complete multipath
policies are offered from multi-row exports. Matching uses the full policy
and both branches. An individual BIP84 account key with a complete origin
can also be imported directly. BIP48 keys belong in the multisig setup.

Under **Signers → Share wallet configuration**, choose a destination,
then a format and delivery method. The default saves a checksummed
multipath descriptor. Expand the address check to compare receive and
change at index zero. A Core export is an `importdescriptors` request
array with timestamp zero for historical scanning. The app does not send
it to Core. Use a separate watch-only wallet and review before importing.

Other supported public formats include plaintext BSMS coordinator records,
COLDCARD and BlueWallet Vault native SegWit multisig text, Specter Desktop
descriptor JSON, Specter DIY multisig text, Caravan P2WSH and Electrum
watch-only native SegWit BIP32 keystores. Each device and format is offered
only for compatible configurations. Cross-wallet exchange covers keys and
policy. Local signer names, transactions and labels stay in the book.
Use the separate BIP329 flow to share labels. Private and encrypted wallet
backups are unsupported.

Available transports include files, clipboard, single QR, BBQr and BC-UR
`bytes`. Eligible native SegWit policies with complete origins also offer
BC-UR `crypto-output`. Transferring a file or code does not register a
policy over USB. Follow the device's setup instructions and compare
addresses independently. BSMS coordinator imports verify the first
address. Sharing a backup may disclose the wallet's full transaction
history. Retain independent signer backups.

## USB coverage

These are implemented Rust driver paths. Model, app version, firmware,
network support and registration requirements vary. Physical interoperability
has not been verified.

| Device | Account import | USB signing | Conditions |
| --- | --- | --- | --- |
| Ledger | Yes | Single and multisig | Open the matching Bitcoin app. Approve multisig policy registration when prompted. |
| BitBox02 | Yes | Single and multisig | Check pairing on the device. Pairing is ephemeral. Policy registration may be required. |
| COLDCARD | Yes | Single and multisig | Enable USB. Set up the multisig policy on the device first. |
| Jade | Yes | Single and multisig | Unlock independently. Use a supported registered wallet. No online PIN unlock in Kassiber. |
| Specter DIY | Yes | Single and multisig | Use the USB serial interface and configure the wallet on the device. |
| Trezor | Yes | Single and multisig | WebUSB, BIP84 and BIP48 native P2WSH sortedmulti. Verify every output, including change, as an explicit address. No host PIN entry. |

USB signing requires the account origin. The desktop checks that the
device's account derives the expected key for every input before sharing
the transaction. A cancelled action drops the result. A blocking device
operation can outlive its page, so also reject unwanted device prompts.
KeepKey and OneKey have no dedicated USB driver here. Other devices can
participate through compatible public exports and binary PSBT files.

## Group accounts under a wallet

In either edition, open a Bitcoin account and choose **… → Group accounts**.
Name the wallet and select the other accounts that belong under it. A group
can contain 2 to 256 active accounts in the same book and Bitcoin network.
Kassiber never assumes two accounts belong together from a name, device or
master fingerprint. Each account keeps its own sync, addresses, coins,
signers, verification records and any Pro draft.

- In **All wallets**, expand or collapse the account list. Select the wallet
  name to see the last local balance and transactions across its accounts.
  A stale sync shows a warning. A missing inventory or repeated outpoint
  hides the total. The parent contributes no additional balance.
- A transaction seen by several accounts appears once when they share a
  Bitcoin transaction ID. Expand the row to open the individual records.
  The net change is blank when it cannot be computed reliably. Grouping
  does not decide whether a transfer is internal.
- To switch accounts, select the current account name. Choose
  **Manage accounts** to change membership, rename the wallet or dissolve
  the group. Dissolving keeps every underlying account and its history.
- Choose **Add account** to read another public account. When the selected
  account has a standard, unambiguous BIP84 or BIP48 origin, Kassiber
  suggests the next index for that script type in the group. Review the
  path with each signer. An empty shared index allows individual origins.
  Read or import each account key again. A new account, signer names and
  group membership are saved together after review.

Key-only Taproot, nested SegWit and legacy public accounts can also be
grouped when their receive and change branches match. Grouping never
extends a script type's payment capabilities. Open one eligible account to
receive, spend or inspect its signatures.

## Wallet details

In both editions, opening an on-chain wallet replaces the main sidebar
with wallet navigation. Select the wallet name to switch wallets, or
**All wallets** to return to the full list of wallets and sources.
Select the balance to switch units. The overview shows the booked balance,
its history from the first available observation and up to four recent
transactions. A single balance appears as a point. Short histories use
hourly or daily buckets. Longer histories open on the past year, with
shorter ranges and **All** available. The chart uses local book data.
**Details** holds sync coverage and its controls. Errors, checks and
warnings about missing history stay visible on the wallet.

On supported Bitcoin descriptors, both editions show **Addresses** and
**Signers**. The overview shows the threshold and key count. The saved
draft and transaction rows show counts without names or fingerprints.
Open an individual transaction to see the key labels recorded at each
local check. Open **Signers** to manage the current names and see recent
evidence. Masking sensitive data hides these details.
Both editions can export the public configuration. Pro adds payment actions
on eligible accounts.
Liquid stays watch-only. Lightning and exchange connections keep their
source-specific pages.

The wallet loads 100 transactions per page. **UTXOs** shows up to 500
outputs per page, sorted within the page. Totals cover the whole inventory.
Select coins across pages before choosing **Send**. Pro checks the selected
outpoints and amounts again at review. **Signature history** loads ten
payments at a time, ordered by the most recent local check. Open one for
its individual checks, also ten per page. When exactly one active outgoing
record in this account matches, select its transaction ID to open that
payment beside the history. Unmatched proposals retain their local checks.

## Receive and verify an address

Both editions display Bitcoin addresses in groups of four characters from
the start, keeping the final shorter group. Check the whole address, including
the last group. Address copy actions, QR codes, CSV exports and PSBTs keep
the original bytes. You can paste a continuous address or its grouped form
into the payment and comparison fields. For grouped addresses in an address
list, paste one per line.

Choose **Receive** to see a QR code, the whole address grouped in fours,
the network and the receive index. A common BIP84 or BIP48 origin also
shows the full path. The QR and **Copy address** use the original address
without spaces. BDK derives the unused address from the last local sync.
It can repeat until a payment is seen. It is not reserved.

Choose **Verify address** before sharing. Check the same wallet, network
and index on a trusted device. For a manual comparison, enter its address
in **Address from device**. Matching groups highlight as you type. Only
the entire address, including its checksum, produces a match. This compares
text and cannot authenticate the device. Never enter a seed or private key.

**Show on device** supports Ledger, BitBox02 and Trezor for BIP84 single-sig
and BIP48 native SegWit multisig. USB display
requires known account origins and is unavailable on regtest. Firmware and
network support vary. Multisig can prompt for policy registration. Compare
all characters yourself, even after a successful USB request. Other devices
can use the manual comparison. No verification status persists.

## Explore wallet addresses

Open **Addresses** on a synced, supported Bitcoin descriptor wallet.
Switch between **Receive · 0** and **Change · 1**, scroll through 50 rows
at a time or jump to an unhardened index (0 through 2,147,483,647).
The table uses the last local BDK observation. It distinguishes spent
outputs from addresses with no observed activity. The latter may have been
used outside the scan range. Browsing does not reserve addresses, extend
the gap limit or request a sync. Use **Receive** for a new deposit.

In either edition, **Page as CSV** saves just the current page to a new unencrypted file,
with network, branch, index, address, observed and unspent output counts
and balance in sats. Keep it private. In Pro, open a row to compare the address,
copy it or see its QR and derivation. **Select coins** opens a payment
with no preselected inputs, restricted to that address. The picker offers
up to 500 confirmed, mature, unlocked outputs. The normal 128-input limit,
review and external signing flow apply to both single-sig and multisig.

For native SegWit single-sig (P2WPKH), **Sign or verify a message** accepts
1–240 printable ASCII characters without leading or trailing spaces.
Check the exact text before choosing BitBox02 or Trezor. USB requires a
known account origin and a supported network outside regtest. Alternatively,
paste a BIP137 Base64 signature from another wallet. The daemon checks the
signature against the selected address and exact message locally before
offering a copy. BIP322 and multisig message proofs are unsupported.
Physical device and firmware compatibility still needs testing.

## Send

Select **Send** on the wallet or start with confirmed BTC outputs in
**UTXOs**. The account and network stay visible through the four steps.
You can finish in any compatible wallet from the review step.

On a wide window the amount, destinations and total are on the left.
The right side starts with coin selection and fees. During signing it
shows the keys, USB devices and external PSBT exchange beside the same
transaction details. On a narrow window these sections stack, with the
signing options first. The bottom action bar stays in view while you scroll.

### Create Transaction

- **Recipients.** Enter a Bitcoin address and whole sats or BTC with up
  to eight decimals. Changing the unit preserves the exact value. Addresses
  appear in groups of four. Copy, QR codes, files and PSBTs use the original
  strings. **Max** sends the selected inputs less the fee to one recipient,
  with no change. Fixed amounts require a separate non-dust change output.
- **Fiat.** Enter an EUR or USD amount with up to two decimals. Spot uses
  the latest locally stored rate. **Refresh spot** requests a live rate
  only when online and with market-rate access enabled. **Historical** uses
  a UTC date and time and the last stored sample at or before that instant.
  Compare its actual timestamp and source. No interpolation or automatic
  historical download occurs. Premium and discount adjust the price of
  one BTC. A higher price yields fewer sats for the same invoice. **Apply**
  rounds once to the nearest sat, with halves rounded up, and fixes the
  amount. Later rate changes leave it untouched. The conversion note stays
  in this editor and review. The PSBT and queue use sats.
- **Inputs.** Select confirmed coins manually across pages, up to 128 inputs
  in a transaction. The editor and review show five at a time. Changing
  pages preserves the full selection. With no selection, **Largest first** or **Oldest first**
  asks BDK to suggest coins only from the displayed candidate pool of up to
  500 coins. Check and adjust the selection. Combining inputs publicly links
  their histories. No draft reserves inputs or change.
- **Network fee.** Use the slider or enter 1–100 sat/vB to one decimal
  place, initially 2 sat/vB. Alternatively enter a fixed total in sats.
  **Fetch fees & mempool** asks the wallet's named Electrum server for
  estimates and a fee histogram. Select a target to apply its rate.
  Kassiber checks the exact fee locally. For a batch above 10,000 sats,
  slide to review the displayed amount. The absolute limits are 10,000
  sats for one recipient or a CPFP child and 10,000,000 sats for a batch.
  The fee must also stay within 10% of the amount sent and 100 sat/vB
  using the conservative signed size. A device may have stricter rules.
  Each signature commits to one transaction. RBF signalling
  is on by default. Turning it off cannot guarantee that an unconfirmed
  transaction will never be replaced.
- **Preview.** With valid fields and selected inputs, BDK calculates the
  transaction locally. Expand **Transaction graph** beneath the total to
  inspect the same graph as in transaction detail. Selecting an individual
  input reveals its page. No graph lookup runs. Large sides are grouped
  visually, keeping change and fee separate. Each recipient and input
  remains inspectable.

### Confirmation estimates

The six targets range from one block to 144 blocks. Time assumes ten
minutes per block. The mempool diagram groups the server's descending
fee histogram into up to six 1,000,000 vB windows. It shows where the
selected rate falls in that snapshot. These are estimates. Miners may
choose different transactions, packages compete as a group and the
mempool can change before the next block. Neither the diagram nor the
target automatically changes a fee. The data expire after ten minutes
and are unavailable offline. Editing the transaction makes no requests.

### Speed up an unconfirmed transaction

Open the transaction in **Transactions**. Pro checks the active account's
local Bitcoin observation and offers the available actions. Verify the
original transaction ID, the new fee and the additional cost.

- **Replace · RBF** uses BDK to rebuild an explicitly replaceable outgoing
  transaction. The recipients and their amounts remain unchanged. The
  difference comes from change. If needed, choose one additional confirmed
  coin. This links that coin to the original inputs. A replacement needs
  a fresh quorum, including when the original was fully signed.
- **Use output · CPFP** spends one of this wallet's unspent outputs back
  to a new internal address. This also works for an incoming transaction
  when the fee and previous outputs are known. With a rate target,
  Kassiber computes the child fee for the combined size of parent and
  child. A fixed amount sets the child's own fee. The original transaction
  is unchanged. The child has its own signatures and transaction ID.

Both use **Review Transaction**, PSBT export, external signing and the
separate broadcast slider. A competing saved proposal must be resolved
first. An unknown fee, an unconfirmed ancestor, an existing descendant
or an ambiguous change output can make an action unavailable. Sync and
check the original again if it was confirmed, replaced or spent elsewhere.
Neither method guarantees relay or confirmation.

### Batch transactions

Choose **Add recipient** or **Batch transaction**. Paste rows or open a
UTF-8 CSV or TSV file up to 1 MiB. Use a comma, semicolon or tab between
address, amount and optional label. Choose sat or BTC explicitly. Optional
headers include `address,amount_sat,label` and `address,amount_btc,label`.
Use a semicolon or tab with decimal commas. Ambiguous numeric third columns
in comma-separated data are rejected.

Check the preview, unit and total. **Append** checks against existing
addresses and preserves their amounts. **Replace** overwrites the list
on confirmation. A malformed record, duplicate destination, wrong network
or dust amount blocks the import. Search by label, address, amount or
`#128` for row 128. The list header shows the full recipient total even
before coin selection. An incomplete amount hides the subtotal. Filtering
and paging leave every recipient in the transaction in source order.
For three or more recipients the review and signing pages show the total
including fees, change, inputs and last sync above the list.
CSV export includes the entire list, with
amounts in sats. Labels are local to the editor and CSV.

The editor accepts up to 3,225 recipients. Script sizes, input count,
the 400,000 weight-unit standard transaction limit and the 128 KiB PSBT
limit including signature headroom can require smaller batches. Signers
and QR formats may have lower limits. Split the list if needed.

### Review, sign and broadcast

1. **Review Transaction** rebuilds the exact draft. Check all addresses,
   including change, amounts, fee, network, sync time and server. Expand
   **Inputs** to inspect outpoints, amounts and locktime. Test networks
   share some address prefixes.
2. **Export** works directly from review. To finish in another wallet,
   verify and sign there and sync Kassiber after external broadcast.
   To coordinate here, choose **Continue to signing**. **Sign Transaction**
   shows the named keys and verified progress. Choose **USB** beside a
   pending signer, or use **Sign externally** to exchange a PSBT by file,
   QR or clipboard. A key counts only after verification on every input.
   Check all outputs independently on the signer.
3. Save partial signatures with **Hold for later**. Editing or discarding
   unsaved signatures requires a separate slider confirmation. Exported
   copies stay valid.
4. **Broadcast Transaction** shows the final transaction ID and server.
   Drag the confirmation handle to the right end and release, or use the
   right arrow to step to the end and press Enter. No signature triggers
   broadcast. Closing the window cannot cancel a submitted transaction.
   A matching server reply acknowledges submission only. Sync to check
   inclusion and check the transaction ID before retrying a lost reply.

## Waiting for signatures

Select **Hold for later** at review or after importing partial signatures.
The wallet shows the saved amount, destination and signature count. For
acceleration it shows the original transaction ID and additional cost.
Choose **Resume** to rebuild the payment and recheck all saved signatures.
This returns to review. It never prompts a device or broadcasts automatically.
Share the PSBT by file, clipboard or animated QR. There is no network transport between
signers. Choose **Hold for later** again to save new partial signatures.
Closing or masking can lose unsaved progress. The queue never saves a fully
signed payment. Protect [book backups](privacy-and-security.md) like PSBTs.

One pending payment blocks other drafts in that wallet. A sync, a change
to book inputs or a signer rename can invalidate the saved review. Check
any shared copies before choosing **Remove from queue** and reviewing a
new payment. Removing a proposal cannot revoke exported copies or erase
signature history. Pro requests removal after an acknowledged broadcast.
If the same transaction ID is already in the book, the queue flags the
match without changing the saved approvals. A transaction ID alone does
not identify the witness. Check the transaction before removing the draft.

There are no input or change reservations across wallets or external tools.
Avoid competing transactions. Taproot spending and Liquid PSET signing
are unsupported.

## Exchange with another wallet

**Export** is available before signing, between signatures and after quorum.
Every option revalidates the transaction. Files are created at new paths only.

| Format | Use |
| --- | --- |
| PSBT · Binary | Standard BIP174 PSBT v0 file (`.psbt`). Use this unless the receiving wallet specifies another encoding. |
| PSBT v2 | Binary BIP370 file. Export checks a round trip back to the reviewed v0 PSBT. |
| PSBT · Base64 | Standard padded Base64 text (`.psbt.txt`). |
| Copy PSBT | Copy Base64 to the system clipboard. Other apps may read it. |
| PSBT · Hex | Hex text encoding of the same PSBT (`.psbt.hex`). |
| Animated QR | Scan the [BBQr](https://github.com/coinkite/BBQr/blob/master/BBQr.md) sequence with a compatible reader. Frames use hex encoding and PSBT type. BC-UR uses CBOR-wrapped `crypto-psbt`. |
| Signed transaction · Hex | After quorum only. The finalized transaction including witnesses (`transaction.hex`) can be broadcast by another wallet or node. |

**Load signed PSBT** recognizes binary, Base64 and hex files with a decoded
size up to 128 KiB. **Paste signed PSBT** reads Base64 or hex from the
clipboard on demand. Pro converts supported v2 files back to v0 for signature
verification. Use **Scan QR code** for animated BBQr or BC-UR, or load a single QR
as PNG/JPEG or a complete newline-separated frame sequence. Image files
are limited to 8 MiB and 4096 pixels per side. Camera capture requires a
compatible Linux V4L2 camera or a macOS build with camera permission.
Windows uses files. File and QR contents can reveal wallet data. Anyone with a complete signed transaction or sufficient
signatures can broadcast it.

## Signers and history

In either edition, open **Signature history** on a Bitcoin descriptor
wallet with matching native SegWit P2WPKH or P2WSH sortedmulti branches. Choose
**Signers → Edit** beside a fingerprint to name a key, rename it or clear its label.
Names must be distinct when present, with a maximum of 40 characters. A
rename invalidates the open payment review. Earlier entries retain the names
in use when checked. A blank label leaves the fingerprint as the identifier.

Open an outgoing payment under **Transactions**. A small count on a row
indicates saved evidence. The **Signatures** section under the amount
shows the account rule and the strongest local check. Each check counts
the keys verified on every input. Expand the check count to see the records
for this one payment. A 2-of-3 wallet might show the following sequence
of local observations.

1. Pro verified Alice’s key on every input of a partially signed PSBT.
2. After sync, someone chose **Verify locally and save**. Kassiber verified
   Alice’s and Finance’s keys against the witness stored in this account.

These are two checks of one transaction. If a team exchanged every PSBT
elsewhere, the second check can stand on its own. Opening the detail reads
saved records only. In either edition, verification uses local BDK data
and requires a current sync, all previous outputs in this account, complete
witnesses and the same valid signing quorum on every input. An incoming
payment, mixed-wallet transaction or missing witness cannot establish that
result. If different key sets signed different inputs, the app explains
why it cannot attribute the entire payment to one set of keys. You can
also paste a transaction ID under **Signers → Check transaction**. The
corresponding open transaction updates after a successful check.

Pro records a PSBT check when it accepts new signatures. Unsigned export
creates no record. A fully signed PSBT can remain unbroadcast. A checked
witness takes precedence over any PSBT in the summary, then the most
complete PSBT, then the latest check. The timestamp is the first local
verification in UTC for a distinct key set and source. A different witness
is recorded separately. Repeating the same check preserves its timestamp
and the names recorded then.

Two native SegWit transactions can have the same transaction ID and
different signatures. For example, Alice signs a proposal, then Finance
and Backup sign the version used for payment. The summary shows Finance
and Backup and flags the difference. Expanding the checks shows Alice
on the proposal. A change of local names alone never triggers this notice.
If the book contains verified transactions with different signing keys for
the same ID, the collapsed summary flags those versions and leaves the
signers unspecified. Expand the checks to compare them. **Verify again
locally** shows the result for the witness currently available in the
account, even when it was first checked before another version.
Reopening the payment shows the warning again. A check from **Signers**
shows the exact result first. Select **All checks for this payment** to
open its history.

In the expanded history, each verified transaction shows a short **wtxid**.
Hover to see the full ID or use the copy icon to compare it with another
wallet or node. The wtxid includes the signatures. A PSBT check has no
wtxid. A transaction ID (txid) alone cannot distinguish two witnesses.
An incremental sync can reuse a transaction that BDK already knows by txid.
Verification reads the local copy. It makes no request to a node and does
not prove which witness a miner included in a block.

The records establish which keys signed. Signing times, order, the person
at the device, broadcast and chain inclusion are separate questions.
There is no shared team log. Someone who sets up the same wallet in a new
book can check a synced payment, but earlier PSBT checks and names stay
in the original book. Anyone with write access to the book could alter
its history. Back up the book to retain the original checks.
See [database compatibility](database-compatibility.md#opt-in-schema-groups)
before opening the same book with an older release.

## Verification and trust

Both builds pin `bdk_wallet` to **4.0.0-alpha.0**. This prerelease keeps
public descriptors in the wallet and removes the built-in signer. The
standard build uses BDK for observation, local address inspection and
checking the signatures of observed spends. Pro uses the same wallet
state for PSBT construction. Kassiber checks previous outputs, sighash
types and signatures independently. Recheck these boundaries and existing
book restoration before moving to another BDK release.

The Rust core restores an in-memory BDK wallet from a current native
Electrum observation. It checks matching receive and change policies, book
network and regtest instance, checkpoint, confirmed inventory, maturity, lock
state, scripts and exact values. BDK builds the transaction using the selected
coins. A digest covers the PSBT, review, profile, instance, journal version,
observer epoch and tip. Every round reproduces that proposal.

The core imports only verified ECDSA SIGHASH_ALL signatures for the expected
keys. Every input needs the same signing quorum. rust-bitcoin computes
sighashes and Miniscript finalizes and checks the transaction. Signatures
prove authorization by keys. A file cannot prove that a particular physical
device produced them. Confirmation binds the signed bytes and resolved
backend. The daemon checks genesis, the observer's block anchor and each
unspent output through that server before one submission. This is not
independent chain validation. A malicious server can lie or withhold data.

See [privacy and security](privacy-and-security.md#experimental-pro-wallet)
and the [daemon contract](daemon.md#desktop-invoke-contract).

The standalone Signet demo test works in a fresh checkout before fetching
the test-data archive. Its BDK test hook is only enabled for the generator.

```bash
cargo test --locked -p kassiber-wallets --features pro,test-hooks --example pro_demo
```

For the full suite, follow the [test-data setup](../../CONTRIBUTING.md#setup).

```bash
cargo test --locked -p kassiber-wallets --features pro --lib draft::
cargo test --locked -p kassiber --features pro,test-harness --test pro_draft
cargo test --locked --manifest-path crates/kassiber-desktop/Cargo.toml --features pro
```
