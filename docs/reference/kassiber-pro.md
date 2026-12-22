# Kassiber Pro

Pro is an **experimental Bitcoin wallet for external signers**. It can submit
a real mainnet payment. Use a disposable test book and test funds while
physical device and firmware testing is outstanding. Spending keys stay on external signers.

## Enable Pro

One desktop app starts in watch-only mode. Open **Settings → Experimental** and
turn on **Kassiber Pro**. The full wordmark changes to **KASSIBER PRO**.
The collapsed sidebar shows the same **K** in both modes.
The setting applies immediately to every book on this device. It does not
connect to a peer, start a sync, access a signer or submit a transaction.

Finish or close the current wallet action before switching back. Save any
proposal you want to keep. Switching off hides payment actions and the queue.
Re-enable Pro to resume saved proposals in the same book. Wallets, public
account setup and signature history remain available in watch-only mode.

## Run locally

Follow the [desktop prerequisites](../../crates/kassiber-desktop/README.md#run-it).

### Try the offline demos

On macOS, install the Xcode Command Line Tools and [rustup](https://rustup.rs/).
Run either command at the root of a source checkout. The first build needs
internet access for the pinned Rust toolchain, crates and Rune. Neither demo
needs a node, a device or a download of the repository's test data.

```bash
bash crates/kassiber-desktop/scripts/run.sh --demo-signet --lang de
```

Turn on Pro in Settings to try the payment tools. The demo opens **Firmenkasse**, a synthetic 2-of-2 Signet wallet. Open **Atelier · Design**
to see its verified witness and transaction graph. Select the speedometer
to check RBF options. To spend unconfirmed change, open **UTXOs**. Use
the wallet list to switch to **Betriebsausgaben**, a single-signature wallet.
To test a new transaction, copy an address from the second wallet and create
a draft in the first. You can review or export the unsigned PSBT. The example
uses public test keys, fictitious coins and local EUR and USD prices. You
cannot sign a new transaction with those keys in Kassiber. Never fund these
addresses or use this configuration for a real wallet.

```bash
bash crates/kassiber-desktop/scripts/run.sh --demo --lang de
```

This opens **Wallets & sources** in the [bundled demo book](demo.md). Its
address-based Bitcoin wallets are useful for inspecting a long history.
Use the Signet demo above to create a transaction.

Both commands start with a fresh private directory under `/tmp` and isolated
preferences, including a fresh watch-only default. They set `KASSIBER_NO_EGRESS=1` for the running app and daemon.
Both demos build the desktop in release mode so you can evaluate scrolling,
hover and animations. The first optimized build takes longer. Each run prints
the demo directory and desktop executable path in the terminal. The directory can be removed
after closing the app. Use `--lang en` for English.

### Use an existing test book

To inspect a disposable book offline, run the following from the repository root.

```bash
KASSIBER_NO_EGRESS=1 crates/kassiber-desktop/scripts/run.sh --data-root /path/to/copy/data
```

The example blocks sync and broadcast. USB and local file actions work
offline. To test sync, use a test book with your own Electrum backend and
start the launcher without the override. Offline mode must also be off.
There is no hosted signing service, device bridge, Python or Java runtime.

## Add a wallet

Public setup and configuration exchange work in **both modes**. Selecting a source does not open USB,
start a camera or sync. Pick a category on the left and a method on the right,
or search across all categories by source or format.
In narrow windows the category menu sits next to search.

An older book can have synced wallets without a network set for the book.
If its records agree on one network, setup uses that network and shows it in
the header. A book without any record starts on mainnet. The review step says
that **Create wallet** also sets this network for the book, permanently, and
how many connections without a record of their own it includes. Nothing is
stored before that. **Use another network**, and a book whose records
disagree or show a local regtest chain, lead to **Settings → Bitcoin → Book
network** instead. If the local network read fails, **Retry** keeps the selected device and repeats only
that read. In a demo book without a network binding, **Back** returns to the
catalog and **Leave demo** returns to your own books or Welcome. Setup does
not use a sample wallet’s network to configure the book.

1. Open **Wallets & sources → + Add**.
   In **Wallets**, choose **Import wallet** for an existing descriptor or
   plaintext BSMS configuration. Choose **Set up with account keys (xpub)**
   to use one extended public key for a single signer or combine several
   for multisig. Under **Connect hardware wallet**, filter by
   name and select a device logo, or choose the offline QR or file option.
   **Find USB devices** searches once, locally. It also asks a Ledger,
   Trezor or Jade whether it is ready, so a locked device or a closed
   Bitcoin app shows up before you read a key. This opens a short session,
   needs no approval on the device and keeps no result. The other models
   are only listed as connected. If several devices of one type appear,
   disconnect the others and search again.
   Close other wallet apps first. Only one app can use a device at a time.
   The standard account needs no input. **Edit** beside its path selects
   another account or path. Reading a device and
   starting the camera each require a separate action. Ledger Live CSV
   import has its own entry.
   **Address list** watches individual addresses.
2. Under **Policy type**, choose **Single signature** or **Multisig**, then select the **Script type**.
   Expand the **Script type** label to preview the script with local names
   or slot numbers in place of public keys.
   Native SegWit is the default in both cases. Single signature also
   supports Taproot, nested SegWit and legacy. Multisig uses sorted keys
   and also supports nested SegWit and legacy. Legacy and nested SegWit
   wallets are watch-only even when Pro is enabled.
   The multisig preset is 2 of 3. Drag the left handle to set the required
   signatures and the right handle to set the total number of signers.
   **M of N** shows the count as you drag. Release to apply or press Escape to cancel.
   The scale starts at 1–9 and grows by one when you reach its right edge.
   You can also Tab to either handle and use the arrow keys.
   Native and nested SegWit allow 2 to 16 signers. Legacy P2SH
   allows 2 to 15. Individual devices may support fewer keys.
   Pick a signer tab above the editor. Scroll the tabs horizontally, or
   for more than five signers search by number, name or fingerprint.
   Each signer accepts one
   public account and an optional local name, such as “Finance” or “Backup”. If you picked
   USB in the catalog, the first slot opens with that device selected.
   For another slot, choose **USB device** to use USB.
   Check the device's account path. The default is account 0
   with coin type 0 on mainnet and 1 on test networks. Set **Account index**
   to read another account. The standard path for a single key is
   `m/purpose'/coin'/account'` with purpose 84 (P2WPKH), 86 (P2TR),
   49 (P2SH-P2WPKH) or 44 (P2PKH). For multisig, native P2WSH uses
   `m/48'/coin'/account'/2'` and P2SH-P2WSH ends in `/1'` instead.
   Legacy P2SH uses `m/45'` with no index. Use the pencil beside the
   account path (**Advanced · Edit path**) for a custom hardened origin,
   then check it with the signer. Reset restores the standard path.
   A device may decline an unsupported path. Each account is a
   separate wallet record. A public account key cannot derive a hardened
   sibling account. For single-signature USB wallets with a standard path
   outside regtest, **Find accounts** reads accounts 0–9 from the device.
   Choose an Electrum server for the book network. **Check accounts**
   checks the first 20 receive and 20 change addresses of each account for
   the selected script type. The server can link these addresses. A miss
   says nothing about later addresses. Choose one account for review and
   compare its addresses before saving. No accounts are merged automatically.
   Connect one unlocked
   device of the selected type and choose its USB button. Compare pairing
   codes if prompted. Never enter private keys, PINs, seed words or wallet
   passphrases in Kassiber.
3. Alternatively, choose **QR code or file** to scan a QR or open a file, or
   **Public account key** to paste a key (xpub/tpub and matching
   zpub/vpub or Zpub/Vpub for native SegWit, ypub/upub or Ypub/Upub for nested SegWit).
   Pasting a bare key reveals the master fingerprint and account path fields.
   An origin such as `[12345678/84'/1'/0']` before the key supplies both values.
   Supported public JSON
   forms include Coldcard generic and multisig exports and records with
   `masterFingerprint`, `derivation` and `xpub`. Account text is limited to 32 KiB.
   For multisig, choose **Load BSMS key** for each signer’s signed plaintext
   BIP129 round-one record. Kassiber checks the `00` token, the account
   origin and the legacy Bitcoin message signature against the public key
   during review. A failed signature blocks creation. For a complete
   coordinator file use **Import wallet → Open wallet file or BSMS**.
   Encrypted BSMS files and BIP322 signatures on BSMS key records are unsupported.
4. Check the source, master fingerprint, account path and shortened public
   key in the summary. For pasted text, choose **Show key summary**.
   **Show full key** reveals the account key until you hide it or change
   signers. The coloured LifeHash image is generated locally from the
   four fingerprint bytes. It helps you recognise a signer but cannot
   authenticate a key. Confirm the full details on a trusted device.
   In multisig, import one public key per signer. **Next signer**
   advances to the next empty slot. Changing the threshold keeps your keys.
   Switching between single signature and multisig or changing the script
   type clears them. Reducing the signer count removes slots from the end.
   Kassiber asks before discarding entered keys. Choose **Review wallet** to check all
   the keys together. Name the wallet here. Check the threshold, every fingerprint and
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
several script types, Kassiber requires exactly one account matching the
selected script and standard derivation. A public `crypto-hdkey` needs the origin,
chain code and parent fingerprint. Verify each origin independently. QR
support depends on the device's encoding and firmware.

For existing wallets choose **Import wallet**. Public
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
the transaction. **Cancel** or Escape drops the result of a read and keeps the
form. A blocking device operation can outlive its page, so also reject
unwanted device prompts. A failed action names the cause where the device
reports one: not found, locked, Bitcoin app closed, in use, declined, wrong
network or no answer. Raw device messages are never shown.
KeepKey and OneKey have no dedicated USB driver here. Other devices can
participate through compatible public exports and binary PSBT files.

## Group accounts under a wallet

In either mode, open a Bitcoin account and choose **… → Group accounts**.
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
- In the wallet sidebar, select a group to expand or collapse its accounts.
  Choose **All accounts** in the group to see its shared transaction history and each
  account's share of a known positive total. **All wallets** covers the entire
  book. Scrolling loads older entries while the group and its journal version
  match. Choose **Manage accounts** to change membership, rename the wallet
  or dissolve the group. Dissolving keeps every underlying account and its history.
- Choose **Add account** to read another public account. When the selected
  account has an unambiguous standard path with an account index, Kassiber
  suggests the next index for that script type in the group. Review the
  path with each signer. An empty shared index allows individual origins.
  Read or import each account key again. A new account, signer names and
  group membership are saved together after review.

Key-only Taproot, nested SegWit and legacy public accounts can also be
grouped when their receive and change branches match. Grouping never
extends a script type's payment capabilities. Open one eligible account to
receive, spend or inspect its signatures.

## Wallet details

Opening a wallet shows its name in the app toolbar and a list of wallets
in the sidebar. **All wallets** returns to the full list and main navigation.
Choose a wallet in place. Its tabs appear above the balance. Switching wallets
keeps the sidebar filter, expanded groups and compatible view. In larger lists,
type to filter and press Enter to open the first matching wallet. When the
sidebar is folded, select the wallet icon to switch wallets.

Switching views within one wallet keeps the reading position and the last
valid address search index. Leaving **UTXOs** clears the coin selection.
Privacy modes hide the list and keep the view selector available.
Expand a BTCPay store or an account group to choose a wallet. A wallet that
receives payments from several stores appears under each one. All entries for that wallet share the same history.
The count beside a store or an account group shows how many wallets or
accounts it contains. Hover over a wallet to see its type and read-only
status. Invoice-only methods stay in **All wallets**. Search by name, type
or network, or choose **All wallets** for the full list, including backends.

Open **More actions → Refresh** in the title bar to choose **Just this wallet**
or **Entire book**. The latter refreshes the active book, including its
configured exchange APIs, as does Cmd/Ctrl+R. A Lightning node with an
existing snapshot offers **Just this node**. Opening the menu starts no
requests. For optional Electrum updates, see
[wallet icons and automatic updates](desktop.md#wallet-icons-and-automatic-updates).

Select the balance to switch units. The overview shows the booked balance,
its history from the first available observation and up to four recent
transactions. A single balance appears as a point. Short histories use
hourly or daily buckets. Longer histories open on the past year if the monthly
balance changed during that year. Otherwise they open on **All**. The chart uses local book data.
The bell collects issues for the open wallet. **Details** holds sync
coverage, recovery actions, balance comparisons and any legacy holdings
hint. A small warning beside the balance opens the comparison. A scope
limitation stays beside the last sync time. Archived wallets show a flag
by the wallet name. Choose **More → Restore wallet** to restore one.

On supported Bitcoin descriptors, both modes show **Addresses** and
**Signers**. The overview shows the threshold and key count. **Details**
shows the signing rule and script type with local signer names and master
fingerprints. Select a key to expand its entry in **Signers**. Compare the
fingerprint with the device independently. A label does not prove who holds
a key. The saved
draft and transaction rows show counts without names or fingerprints.
Open an individual transaction to see the key labels recorded at each
local check. **Signers** shows the current rule and key list alongside
the payment signature history. Expand a key to see its short book ID,
saved details and verification method, or choose **Edit** to change its
name and optional details. A green check marks a current saved check.
An amber warning marks an outdated one. Masking sensitive data hides these details.
Both modes can export the public configuration. Pro adds payment actions
on eligible accounts.
Liquid stays watch-only. Lightning and exchange connections keep their
source-specific pages.

The wallet loads transactions as you scroll, in groups of up to 100. It
keeps up to three groups in memory and reads older or newer rows locally
when needed. **UTXOs** loads up to 500 outputs at a time and sorts the
loaded outputs together. Totals cover the whole inventory. Select coins
as you scroll before choosing **Send**. Pro checks the selected
outpoints and amounts again at review. **Signature history** loads ten
payments at a time, ordered by the most recent local check. Open one for
its individual checks, also ten per page. When exactly one active outgoing
record in this account matches, select its transaction ID to open that
payment beside the history. Unmatched proposals retain their local checks.

For Austrian books with current journals, the wallet details can flag
possible tax-free legacy holdings. Only the book has a calculated tax-free
amount. The flag does not assign a tax regime to individual coins.

## Test one signer

In **Signers**, choose the shield beside a key. Each test generates a
fresh message for this wallet policy and fingerprint. Compare the message
and path on your device. For BIP84 accounts you can select BitBox02 or
Trezor over USB. For external checks, sign the exact text with **Bitcoin
Signed Message** at the displayed path and paste the Base64 signature.
Some devices cannot sign messages at multisig paths. Keep the keys on
the signer even if the device declines the request.

The test verifies just that key at the first receiving path. It creates
no payment, PSBT or signature history entry. Verify backups, other keys
and the full wallet policy separately.

The optional reminder appears in the wallet after 90 days. A successful
test starts the interval again. A clock marks the due signer in **Signers**.
Clear the checkbox on the same device to stop reminders.

After a successful check, **Save check in book** records the UTC
time, BIP137 method (USB or external), account, key and policy version.
The daemon verifies the signature again before saving the result. Closing
the result skips this step. Reminders work independently.

## Receive and verify an address

Both modes display Bitcoin addresses in groups of four characters from
the start, keeping the final shorter group. Check the whole address, including
the last group. Address copy actions, QR codes, CSV exports and PSBTs keep
the original bytes. You can paste a continuous address or its grouped form
into the payment and comparison fields. For grouped addresses in an address
list, paste one per line.

Choose **Receive** beside the wallet tabs to open a page with the wallet name, QR code, address grouped
in fours, network and receive index. A common BIP84 or BIP48 origin also
shows the full path. Select the QR code to enlarge it in place. Select it
again to restore its size. Select the address or **Copy address** to copy
the original address without spaces. After copying, compare the entire
pasted address with the one displayed by your signer. The prompt stays
in the receive view. USB access requires a separate device selection.
BDK uses the last local sync. **Next address** previews another unused
address within the configured gap after the last observed deposit. To
mark an address as assigned, enter an optional **Address note** (up to 120
characters) and press Enter or **Save**. This saves the address label in the
book. The QR code and clipboard contain only the address. Close the page
to return to the same wallet.
Receive skips labelled addresses, including after reopening. Clearing
the label makes an unused address eligible again. Previewing and copying
alone do not mark it as assigned. If all addresses in the gap have labels,
check usage and sync before sharing another address. An address row shows
pending activity or the last locally observed confirmed deposit when known.
Labels live in this book and do not change tax or ownership records.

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
can use the manual comparison. After a full match, you can save the
comparison in the book. After USB display, save only if you personally checked
the whole address. A display request alone records nothing. The saved
result identifies the receive or change branch, index, method and UTC time.

## Checks and exports

After you save a file, expand or collapse its confirmation to see the file
name and folder. Choose **Show in Finder** on macOS or the corresponding
file manager action on Linux or Windows. CSV lists and PDF receipts also
offer **Open**. Signing material and public wallet configurations only
offer the folder action. The path stays in the current wallet session and
is never included in the book's export history.

Open **Signers → Checks and exports** for a supported Bitcoin account.
The history starts empty. Saving a check or enabling export history also
tracks policy changes that this desktop observes. When the rule or keys
change, previous checks show **Outdated**, even if the previous policy
later returns. Changes between visits that the desktop never sees cannot
be detected. Renaming a signer leaves checks intact.

Turn on export history here to record the format, method, time and policy
version of subsequent configuration exports. The history distinguishes
a saved file, a generated QR code and a clipboard request. It cannot
confirm that another application received a copy. Setup previews and
exports before account creation have no account history. An export alone
cannot establish that you have a usable backup.

Edit a signer to optionally select a device model, role and label. The
book stores these choices, the checks and the export preference. They
are encrypted only if the book is encrypted. Full backups include them.
**Delete history and details from book** clears these records and stops
export tracking for this account after confirmation. It leaves signer
names and transaction signature history intact. Deleting the wallet also
removes its checks. Existing backups retain their copies.

If an earlier desktop saved [a device history](privacy-and-security.md#local-wallet-checks)
and this account has no records in the book, choose **Move history into book**
before saving new checks. This includes signer attributes and the export
preference. Imported checks are labelled and have no signatures to recheck.
The desktop removes the original only after confirming the transfer and
checking that the source has not changed.

## Explore wallet addresses

Open **Addresses** on a synced, supported Bitcoin descriptor wallet.
Scroll **Receive** and **Change** independently, 50 rows at a time.
Each header shows the loaded range, observed and funded counts and block height.
Expand either list with the diagonal arrows and press Escape to see both again.
Hover over a shortened address to see it in full.
Type an unhardened index (0 through 2,147,483,647) into the shared search.
Typing `42` or `#42` starts both lists there after a short pause.
Clearing the search returns to index 0.
The table uses the last local BDK observation. It distinguishes spent
outputs from addresses with no observed activity. The latter may have been
used outside the scan range. Browsing does not reserve addresses, extend
the gap limit or request a sync. Use **Receive** for a new deposit.

In either edition, turn on [Key exposure](key-exposure.md) to inspect
the outputs and any recorded public key. Select the key icon for evidence.
Filter by exposure or choose **Reused** for addresses with multiple
receipts, including those later spent. Filters cover the loaded range of
each list. With a filter active, choose **Load 50 more** on either list
to extend that range. The header counts still describe the entire loaded
range. The filter and column leave CSV contents unchanged.

In either mode, **Export CSV** offers 250 addresses starting at the search
index, capped at the last unhardened index. Choose receive or change and set inclusive
endpoints for 1 to 1,000 addresses. The new unencrypted file
contains network, branch, index, address, observed and unspent output counts
and balance in sats from one local snapshot. The confirmation on **Addresses**
lets you open the CSV or reveal it in the file manager.

In Pro, **Sign CSV** uses the first P2WPKH address in the selected range.
The message binds the network, branch, inclusive indices and SHA-256 digest
of the exact CSV bytes including CRLF line endings. Sign externally as
described below. Only after local verification can you save the CSV with
its detached Bitcoin signed message in `<filename>.sig`. To verify, compare
the file digest, check the range and verify the message against the expected
first address. This proves control of that key alone. It does not certify
other addresses, current balances or account ownership.

In Pro, open a row to compare the address,
copy it or see its QR and derivation. The same dialog opens on that specific
address, which may be used or internal. Only **Receive** offers **Next address**.
**Select coins** opens a payment
with no preselected inputs, restricted to that address. The picker offers
up to 500 confirmed, mature, unlocked outputs. The normal 128-input limit,
review and external signing flow apply to both single-sig and multisig.
**Freeze coins** and **Unfreeze coins** apply to the listed confirmed
outputs at that address, up to 128 together. The action is unavailable
for a partial list, mixed lock states, reserved outputs or collection
locks. Future deposits are unaffected.

For native SegWit single-sig (P2WPKH), **Sign or verify a message** accepts
1–240 printable ASCII characters without leading or trailing spaces.
Check the exact text before choosing BitBox02 or Trezor. USB requires a
known account origin and a supported network outside regtest. Alternatively,
paste a BIP137 Base64 signature from another wallet. The daemon checks the
signature against the selected address and exact message locally before
offering a copy.

P2WPKH and single-key Taproot also accept BIP322 Simple proofs for the
same message format. With a known account origin, copy the Base64 PSBT
or save the binary PSBT for an external signer. You can also show it
as BBQr or BC-UR. The PSBT contains the full message. Verify the
message and address on the signer. Scan, open or paste the signed
PSBT or the Simple proof to verify it locally.
Kassiber rebuilds the virtual transaction, verifies the signature and
offers the Simple proof for copying. For either proof type, **Save signed
message** writes the reviewed text, address and verified Base64 proof in
a Bitcoin signed message envelope (`.sig`). To verify it here, enter the
message and paste the Base64 proof separately. There is no broadcast step. Direct
USB message signing and CSV signing still use BIP137. Multisig message
proofs and BIP322 Full are unsupported.
Physical device and firmware compatibility still needs testing.

## Send

Choose **Send** beside the wallet tabs or select BTC outputs in **UTXOs** first.
Automatic selection uses confirmed coins only. To spend an unconfirmed
output, [select it on its own](#speed-up-an-unconfirmed-transaction).
The account and network stay visible through the four steps.
You can finish in any compatible wallet from the review step.

The wallet list and tabs remain available on **Receive** and while editing an unsigned payment.
The assistant panel stays hidden until you leave the page. Switching views or
wallets discards unsaved edits. Review, signing and submission
hide the sidebars and keep the account and network in view.
On wide windows the editor scrolls independently of the preview on the
right. The preview shows the recipient total, fee, total debit and review
action. Narrow windows put the preview below the form and keep the total
debit and review action in the bottom bar. Editing a transaction hides its
previous total and graph until a matching local preview is available.
Expand **Network fee** for fee options and mempool estimates. Open
**Coin control and options** to inspect inputs and spending rules.
For a single external payment at a fee rate, the preview flags the link
created by spending several inputs together. If one selected input covers
the payment and current fee, **Compare with one input** asks the local builder
for a second quote using the smallest qualifying input. The preview compares
fees and change for the same recipient and amount. The current selection and
total stay in place until you choose **Use input** with the proposed number.
**Keep selection** dismisses the comparison. Applying it switches to manual
selection and rebuilds the preview. Neither action approves a payment.

During signing, wide windows show keys, USB devices and PSBT exchange
beside the transaction details. Narrow windows show signing options first.
The bottom action bar stays in view while you scroll.

### Create Transaction

- **Recipients.** Enter a Bitcoin address and whole sats or BTC with up
  to eight decimals. Changing the unit preserves the exact value. Addresses
  appear in groups of four. Copy, QR codes, files and PSBTs use the original
  strings. Use the scan icon in the address field for a QR code.
  The wallet icon (**My wallets**) fills the unused receive
  address of another configured Bitcoin descriptor on the same network
  from its local sync. The field shows the destination wallet and shared
  derivation path, or branch and index when origins differ. The shield
  offers a separate address display on supported devices. Compare the
  full address before signing. After wallet sync, the existing
  [custody rules](custody-resolution.md#automatic-evidence-and-remaining-boundaries)
  recognize exact observations of the same transfer in both wallets.
  Selecting a destination or submitting a payment alone cannot establish
  a transfer.
  **Add recipient** creates another recipient. **Import** opens the batch importer.
  **Max** selects all available confirmed coins across the picker pages
  and displays the net payment after the local fee calculation. It preserves
  a manual selection. Locked and reserved coins stay unavailable. If the
  loaded inventory is incomplete or exceeds 128 inputs, select coins manually.
- **Efficiency** pays the recipient and returns change. **Privacy** adds
  an equal payment to a fresh internal address of the same script type.
  Both internal addresses are reserved while queued. The preview separates
  the payment, self-payment, change and fee. Only the payment and fee count
  toward the displayed debit. This costs more and does not guarantee
  anonymity. Use it for one fixed payment with fees paid on top. Coin
  selection remains independently adjustable.
- By default the sender pays the fee on top of the entered amount.
  Under **Network fee**, choose **Subtract network fee from amount**
  to deduct it from the recipient's payout. With multiple recipients the
  checkbox appears on each row. Selecting another row moves the deduction to
  that row. The preview shows the net payment and total debit. An exact
  match can have zero change. Dust change or a dust payout blocks review.
- **Fiat.** The unit menu inside the amount field offers **sat**, **BTC**
  and the open book’s currency if it is **EUR** or **USD**. Other books
  offer the two Bitcoin units. Enter up to two fiat decimals. Spot uses
  the latest locally stored rate. The amount field stays in place. Its
  readout shows the adjusted rate and equivalent in the last selected
  Bitcoin unit. **Refresh spot** requests a live rate
  only when online and with market-rate access enabled. Open **Adjust rate**
  for a historical quote or expand **Premium or discount** to adjust the
  price. **Historical** offers whole hours in UTC and uses the last stored
  sample at or before that hour. The displayed price is a single sample. Existing quotes retain their original time until edited.
  Compare its actual timestamp and source. No interpolation or automatic
  historical download occurs. Premium and discount adjust the price of
  one BTC. A higher price yields fewer sats for the same invoice. **Apply amount**
  rounds once to the nearest sat, with halves rounded up, and fixes the
  amount. **Back** discards the pending conversion. Both actions sit under
  the exchange rate. Reviewing the transaction
  is a separate action. Later rate changes leave the amount untouched. The conversion note stays
  in this editor and review. The PSBT and queue use sats.
- **Inputs.** With no preselected coins, **Largest first** asks BDK to use
  the largest confirmed coins first. **One address** restricts the proposal to
  the address with the highest combined candidate balance. If it cannot
  fund the transaction, the editor never adds coins from another address.
  This limits address linkage but provides no anonymity guarantee.
  Both modes work within the loaded pool of up to 500 coins. Choose
  **Manual** to select confirmed coins across pages, up to 128 inputs
  in a transaction. The editor and review show five at a time. Changing
  pages preserves the full selection. With no selection, **Largest first** or **Oldest first**
  asks BDK to suggest coins only from the displayed candidate pool of up to
  500 coins. Check and adjust the selection. Combining inputs publicly links
  their histories. Held drafts reserve inputs and newly allocated change
  in this account. The editor excludes reserved and locked coins.
- **Network fee.** Expand the row to enter 1–100 sat/vB to one decimal
  place, initially 2 sat/vB. Alternatively enter a fixed total in sats.
  **Fetch fees & mempool** asks the wallet's named Electrum server for
  estimates and a fee histogram. Select a target to apply its rate.
  Expand **Mempool** to inspect the available block estimates.
  Kassiber checks the exact fee locally. For a batch above 10,000 sats,
  use the review button showing the exact fee. The absolute limits are 10,000
  sats for one recipient or a CPFP child and 10,000,000 sats for a batch.
  The fee must also stay within 10% of the amount sent and 100 sat/vB
  using the conservative signed size. A device may have stricter rules.
  Each signature commits to one transaction. New payments signal RBF
  automatically. Previously reviewed transactions keep their sequence.
- **Preview.** With valid fields and selected inputs, BDK calculates the
  transaction locally. Expand **Transaction graph** below the total to see
  inputs, change and the same flow as in transaction detail. The graph
  opens automatically at review for ordinary sends.
  Selecting an individual
  input reveals its page. No graph lookup runs. Large sides are grouped
  visually, keeping change and fee separate. Each recipient and input
  remains inspectable.

### Confirmation estimates

The six targets range from one block to 144 blocks. Time assumes ten
minutes per block. The mempool diagram groups the server's descending
fee histogram into up to six 1,000,000 vB windows. Each shows its lower
fee bound. An arrow marks the first window containing a band with a lower
bound at or below your rate. A band can span multiple blocks. These are estimates. Miners may
choose different transactions, packages compete as a group and the
mempool can change before the next block. Neither the diagram nor the
target automatically changes a fee. The data expire after ten minutes
and are unavailable offline. Editing the transaction makes no requests.

### Speed up an unconfirmed transaction

For an unconfirmed outgoing Bitcoin transaction, open **Transactions**
and select the speedometer in the transaction details. Pro checks local
replacement options when you click. If eligible, the sending wallet opens
a new draft with the original inputs, recipients and amounts. Verify the
original transaction ID, the new fee and the additional cost. Review the
replacement, collect fresh signatures and confirm the broadcast separately.
A cancellation always requires an explicit choice.

- **Replace · RBF** uses BDK to rebuild an explicitly replaceable outgoing
  transaction. The recipients and their amounts remain unchanged. The
  difference comes from change. If needed, choose one additional confirmed
  coin. This links that coin to the original inputs. A replacement needs
  a fresh quorum, including when the original was fully signed.
- **Attempt cancellation** builds a higher-fee replacement that returns
  the value to a new internal address, less the fee. It requires a fresh
  quorum. The original can still confirm first.

For **child pays for parent (CPFP)**, open the wallet's **UTXOs**, select
one eligible unconfirmed output and choose **Send**. This can be an
incoming payment or your own change. Enter one recipient and an amount,
deduct the fee from that amount, or use **Max**. Any change goes back to
the wallet. The editor keeps that input fixed and excludes batch payments.
The child spends the selected output and has its own signatures and ID.
A rate target applies to the combined size of both transactions. A fixed
fee applies only to the child. Either way the combined rate must improve.

All three use **Review Transaction**, PSBT export, external signing and the
separate broadcast slider. A competing saved proposal must be resolved
first. An unknown fee, an unconfirmed ancestor, an existing descendant
or an ambiguous change output can make an action unavailable. Sync and
check the original again if it was confirmed, replaced or spent elsewhere.
Relay and confirmation are never guaranteed.

### Recipients and spending rules

Open **Choose recipient** in a recipient row to scan an address or choose
another local wallet on the same network. Paste or scan a Bitcoin URI to review its
address, optional amount, label and message. Only **Apply** fills the row.
Kassiber rejects unsupported required parameters, ambiguous amounts and
network mismatches. It never follows links from an invoice.

Check the full destination independently. Labels from invoices and batch
files apply to the current transaction and do not verify a recipient.

In **UTXOs**, select coins to lock them, assign a colored collection or
consolidate multiple coins into a new self-transfer proposal. A collection
can automatically lock every member, including future change assigned to
it during review. A blank collection name targets untagged coins.
Use **Block height and spending limit** to set a per-transaction debit limit including the
fee. A recipient restriction enabled in an earlier preview stays in force
until you select **Remove previous recipient restriction** and save.
The core rechecks these settings on each rebuild. Anyone who can edit this book can
also change these preferences. Other coordinators cannot see or enforce them.

The optional transaction block height in this section sets Bitcoin
`nLockTime`. Height H allows confirmation from block H+1. A blank field
leaves the choice to BDK. A future transaction can be signed and exported.
Keep the signed PSBT, sync once the chain reaches H, then open the PSBT
again. Submission requires an explicit confirmation. This setting neither
locks a coin against other transactions nor creates a spending policy.

The preview flags links across named coin collections, multiple external
recipients, repeated destinations and mixed address types. With one
external output and one wallet output, a recipient amount divisible by
100,000 sat can make an uneven change amount easier to recognize.
These are hints. They never alter the amounts or coin selection.

Opening review automatically checks the local book for possible input
links, reused addresses and missing history. Expand a warning to see
additional findings. The input details include the counts. If the check
fails, retry it from the review. The check marks recipient scripts seen
in this account's other transactions, excluding the original being replaced.
Absence of a match cannot establish an address is new. Review also
accepts a private note and a collection for change. Notes follow the
transaction ID. A replacement has a new ID.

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
For three or more recipients, review shows the total including fees,
change, inputs and last sync beside the scrollable list on wide screens.
On narrow screens and during signing these appear above the list. Searching
the list leaves the entire transaction and its totals intact.
CSV export includes the entire list, with
entered amounts in sats before any deduction. CSV does not store fee settings.
Labels are local to the editor and CSV.

The editor accepts up to 3,225 recipients. Script sizes, input count,
the 400,000 weight-unit standard transaction limit and the 128 KiB PSBT
limit including signature headroom can require smaller batches. Signers
and QR formats may have lower limits. Split the list if needed.

### Review, sign and broadcast

Saved drafts in wallet activity show the next signing step and the
signature count. Opening one always starts with review. A transaction in
the mempool already has its signatures and is waiting for a block.
The wallet separates this wait from manual review tasks. Its journal
hold remains until confirmation and sync.

1. **Review Transaction** rebuilds the exact draft. Check all addresses,
   including change, amounts, fee, network, sync time and server. Expand
   **Inputs** to inspect outpoints, amounts and locktime. Test networks
   share some address prefixes.
2. **Export** works directly from review. To finish in another wallet,
   verify and sign there and sync Kassiber after external broadcast.
   To coordinate here, choose **Continue to signing**. **Sign Transaction**
   shows a progress ring beside the wallet policy. Each segment represents
   one required signature. Choose **USB** beside a pending signer, or use **Sign externally** to exchange a PSBT by file,
   QR or clipboard. A key counts only after verification on every input.
   Check all outputs independently on the signer.
3. Save partial signatures with **Hold for later**. Editing or discarding
   unsaved signatures requires a separate confirmation button. Exported
   copies stay valid.
4. **Broadcast Transaction** shows the final transaction ID and the keys
   that signed. The network and server stay beside the confirmation slider.
   Drag the **Slide to Broadcast** handle to the right end and release, or use the
   right arrow to step to the end and press Enter. No signature triggers
   broadcast. Closing the window cannot cancel a submitted transaction.
   A matching server reply acknowledges submission only. Sync to check
   inclusion and check the transaction ID before retrying a lost reply.

## Waiting for signatures

Saved proposals appear as **Draft** rows above observed transactions in
the wallet's **Transactions** table. Expand a row to inspect, resume or
remove it. The overview previews up to two drafts. Drafts never increase
the transaction count or affect the balance.

Open the bell for saved proposals across the active book. Choose an entry
to expand its revision in the wallet, then **Resume** to review it.
The bell shows approval counts and local conflict warnings. Signer names
stay in the wallet's signer and transaction views. When another transaction
spends a reserved input, the proposal stays available for inspection and
removal. The wallet shows the draft ID and any valid local spending
transaction IDs. The clock on a reserved UTXO identifies its draft when
available. A fee replacement or cancellation can still reference its own
original spend.

While the editor is open the desktop defers automatic refresh work and
keeps pending display updates until the editor closes. A live subscription
can still receive hints. Signing and broadcasting still require current
inputs. Use **Hold for later** before leaving the wallet or locking.

After server acknowledgement the desktop tracks up to 32 recent submissions
in memory for the current book session. A subsequent sync can show an
unconfirmed observation or report confirmation. A reorganization can
return an entry to pending. The bell does no polling of external services.

Select **Hold for later** at review or after importing partial signatures.
The wallet shows the saved amount, destination and signature count, including
payments from an unconfirmed output. For replacements and cancellations
it shows the original transaction ID and additional cost.
Choose **Resume** to rebuild the payment and recheck all saved signatures.
This returns to review. It never prompts a device or broadcasts automatically.
Share the PSBT by file, clipboard, animated QR or a [one-time local
connection](#send-a-psbt-to-another-device). Choose **Hold for later**
again to save new partial signatures. To exchange saved proposals for the
active book, [sync the signing queue](#sync-the-signing-queue).
Closing or masking can lose unsaved progress. The queue never saves a fully
signed payment. Protect [book backups](privacy-and-security.md) like PSBTs.

An account can hold up to 64 disjoint proposals, subject to the change
discovery window. Each reserves its inputs and fresh internal address.
Removing another draft leaves the original change address pinned. Older
entries without reservation metadata remain exclusive. A sync, a change
to book inputs or a signer rename can invalidate the saved review. Check
any shared copies before choosing **Remove from queue** and reviewing a
new payment. Removing a proposal cannot revoke exported copies or erase
signature history. Pro requests removal after an acknowledged broadcast.
If the same transaction ID is already in the book, the queue flags the
match without changing the saved approvals. A transaction ID alone does
not identify the witness. Check the transaction before removing the draft.

There are no input or change reservations across wallets or external tools.
Avoid competing transactions. Pro accepts imported key-only Taproot
descriptors with matching public branches for external PSBT signing.
USB operations for these accounts, Taproot script paths, MuSig2,
general Miniscript spending and Liquid PSET signing remain unavailable.

## Transfer a book set

Use **Settings → Experimental → Device sync** on the sender. This works
in watch-only mode. Opening **Sync & devices** makes no network requests.
Each transfer is manual and goes in one direction. Use it only with trusted
devices. Agree which device holds the version to keep before updating.

### Set up another device

1. On the first device open **Sync & devices → Invite device**. The encrypted
   database must contain exactly one set. All books in it travel together,
   including public wallet configurations, transactions, PSBTs, notes,
   document references and version history. Under **Additional data** choose
   whether to include attachment files, cached market prices, transaction
   graph data and blockchain scan state. All four start selected. Recorded
   prices remain part of the book. Configure backends and AI providers
   separately on each device.
2. Select a route below and choose **Create invitation**. Keep the QR and
   invitation private. They expire after five minutes.
3. On the new device choose **Open → Connect a device** in Welcome. Scan or paste
   the invitation and review the route. **Connect** enables experimental
   device sync locally and initiates the connection. No account is needed.
4. Compare all three groups on a trusted channel and confirm on both devices.
   Disconnect on any difference. Explicitly send the books on the first device.
5. Check the set and count. Choose a new local database password with at
   least 12 characters. An optional device name enrolls this device in the
   version history of every incoming book. Choose a local parent folder
   within ten minutes. Kassiber creates a fresh project subfolder and opens
   the normal encrypted book picker. Unlock it with the new password.

The original database password stays on the first device. Existing books
remain untouched. Repeating Welcome setup creates another independent copy.

### Update an existing copy

1. On the device with the desired version choose **Invite device** again.
   Select the data and connection route. Create a fresh invitation.
2. On the other device unlock the corresponding encrypted project and
   choose **Sync & devices → Start sync**. Both the database instance and
   book set must match. Connect, compare the code, confirm on both devices
   and choose **Send books** on the source.
3. Check how much data was transferred and reused. Choose **Review update**.
   Compare the histories and check for local work, including pending PSBTs
   and attachments. Only some types of changes appear in the history.
4. **Applying replaces the entire set.** Cancel to keep working on the
   local copy. To proceed, acknowledge any local history warning and
   confirm with `RESTORE`. The previous local state goes to recovery.
   Kassiber keeps the local database password, backend and AI settings,
   chats and local device keys. Excluding attachments keeps local files.
   Excluded caches and scan state will need rebuilding. There is no
   automatic merge, background access or permanent pairing.

Kassiber compares blocks over the encrypted connection and requests only
missing content. A change can affect several blocks. Both devices still
read local data and need temporary disk space for encrypted block storage.
Allow additional space for the staged copy and recovery. Setup and updates
allow up to 8 GiB of encoded data, 65,536 blocks of at most 256 KiB and
128 MiB per field, with additional row and file-count limits. A transfer
can run for up to two hours from session start. Keep both views open.

After an interrupted transfer choose **New invitation** on the receiver.
Reinvite within ten minutes from the unchanged source with the same data
selection and confirm the new code on both devices. The receiver can reuse
verified blocks in the current session. A changed snapshot requires a fresh
start. Closing the view or restarting discards the partial transfer.

### Connection options for books

- **Local network** is the default. Both peers need the same private IPv4
  subnet and UDP connectivity. No external service participates.
- **Internet · automatic** uses n0's public Iroh relays to connect and can
  switch to a direct path. Iroh [advises against public relays for confidential
  data](https://docs.iroh.computer/iroh-services/relays/public#privacy-and-security).
  Prefer LAN, a direct connection or a relay you control for sensitive books.
- **Internet · direct only** needs a public IPv4 address and reachable UDP
  port from 1024 through 65535 on the sender. Enter them as `IPv4:port`.
  Forward the same port if needed. No discovery, relay or automatic mapping.
- **Custom relay** requires a working Iroh relay with trusted HTTPS.
  Enter the same HTTPS origin on both devices. The operator controls the
  service and sees connection metadata. No public relay fallback.

### What a relay can see

The [Iroh privacy guide](https://docs.iroh.computer/concepts/security-privacy#what-can-a-relay-see)
describes what both public and custom relay operators can observe. They can
associate IP addresses and temporary endpoint IDs, see which endpoints
exchange traffic, and measure when and how many bytes they forward. Kassiber
creates a fresh endpoint key for each session. IP addresses and timing can
still link separate sessions. A relay cannot read book names, wallet data,
device nicknames or attachments inside the end-to-end encrypted transfer.

After a direct connection succeeds, the relay no longer sees traffic on that
path. It cannot reliably determine the total transfer size or duration.
Direct peers can see each other's IP addresses. The documentation link in
Kassiber opens in the system browser only when clicked.

### Transfer a backup to an existing installation

Enable device sync on the receiver too. This full backup can include
credentials stored in the database. Only send it to a device you control.
Both devices need an open book and exactly one book set in the active
database. The sender needs an encrypted database. The copy contains the
database, including wallet and proposal data, and the entire attachments
directory. It excludes the separate backend and settings files. The
encrypted archive must fit in 64 MiB. For larger transfers use a backup file.

1. Choose **Sync & devices → Prepare**. Check the set and book count.
   Enter a separate backup password twice. Choose a connection route
   and select **Create invitation**. This prepares the snapshot and opens
   a five-minute session. Keep the invitation private.
2. On the other device choose **Enter invitation**. Paste the invitation
   and select **Connect**. Compare the three groups of characters in
   person and confirm on both devices. Disconnect if any character differs.
3. Choose **Send backup** on the sender. The connection closes after
   transfer. There is no account, permanent device access or background sync.
4. Choose **Save and preview** and a new `.kassiber` file outside the active
   container. Enter the backup password and the sender's database password
   to preview the copy. Neither password travels with the invitation.

**Restoring replaces the whole target database and attachments.** Existing
backend and settings files move into the recovery copy. Check the source
and destination in the preview before confirming with `RESTORE`. Cancel to
keep the saved archive without applying it.

### Find a completed transfer

During code comparison you can give the other device a local name for
this transfer. **Sync & devices** shows the last three transfers for
the open book session. Expand the list to see earlier ones. With developer
tools enabled, **Open activity** shows the same transfers alongside
saved book edits. Choose **Device transfers** to see just the session's
transfers. Edit filters and Undo apply only to saved edits.

A receipt records a send, receive or two-way queue exchange. Saving and restoring a book, checking
a PSBT and signing a transaction are separate actions. The name is your
own label and cannot identify who edited the book or signed a transaction.

### Follow changes across devices

Open **Settings → Sync & devices → Book versions** for the selected book.
Enter a device name you are comfortable sharing with everyone who receives
the book. Enabling history starts with this device registration. Earlier
edits stay in Activity without a retroactive device attribution. Repeat on
each device after receiving the book. Renaming a device affects future
entries. The history continues locally when device sync is switched off.

Choose **Devices** to search the latest registered name or key fingerprint
and open that key's history, including entries under older names. These are
historical registrations. They convey no access or online status. Filter
by UTC year to find older changes. Both lists show 25 items per page.
The list groups changes by local day and preserves their recorded order
even when device clocks differ. Expand a change and choose **Device
signature verified** to see its key fingerprint and SHA-256 digest.
The history records transaction metadata edits and reversals, wallet connection
changes such as adding a BTCPay store, and supported file imports and their
rollbacks. An imported exchange CSV produces one entry for the batch.
Automatic BTCPay, exchange and chain observations produce no authored
versions. A device name identifies the key used to record a change.
It cannot establish which person performed it. Changes made to a tracked
book before this device is enrolled are marked as unattributed.

- Expand an edit to open the transaction history. With developer tools
  enabled, **Activity → Book versions** also shows the edit and its source
  inline. Undo records a new change. If a selected field has since changed,
  review the latest edit first.
- For an import with remaining rows, review the rollback plan and confirm
  deletion separately. A rollback can remove related records. Entries
  remain in the history after the underlying data is gone, without a
  link to deleted details. Connections have no direct undo here.
- Book transfer and backup restore carry these versions with the book.
  The desktop preview compares common history and versions unique to
  each copy. Local-only versions or an unverifiable local history require
  separate acknowledgement before replacement. The previous database
  is saved for recovery. Diverging copies are never merged automatically.

These versions cover selected actions. Identical histories can still have
different balances, sync results or other book data. Individual versions
are not restorable snapshots. See [key handling and limitations](privacy-and-security.md#book-history-keys).

## Sync the signing queue

Enable **Pro** and **Share transactions** under **Settings → Experimental**
on both devices. Open the same book on each. A [setup copy](#set-up-another-device)
preserves its identity. Two separately created books with matching names
or descriptors cannot exchange queues. Both copies need the wallet and
current local Bitcoin observations. Device sync is a separate permission.

1. Choose **Settings → Sync & devices → Signing queue**. With pending drafts
   you can also use the two arrows in the notification bell. One side can
   start with an empty queue.
2. On one device choose **Prepare**, select the local network, automatic
   route, direct Internet or your own relay and create an invitation.
   On the other choose **Enter invitation**, scan or paste it, check the
   route and connect. Compare all three groups of the code over a trusted
   channel and confirm on each screen. Disconnect if any character differs.
3. Review the outgoing list on each device. **Exchange** releases all
   listed drafts for this book, including amounts, addresses, input
   details and any partial signatures. Both devices must release their
   lists. The invitation and session expire after five minutes.
4. Review the incoming list. Each device chooses **Apply changes**
   independently. This adds new drafts and verified approvals locally.
   The activity receipt records the exchange even if you decline to save.
   An invalid, stale, already observed or conflicting entry is skipped.
   No existing draft is deleted. A draft removed on one device can
   reappear in a later preview if the other still has a copy.
5. Open a draft from the bell and choose **Resume**. When the combined
   signatures reach the threshold, the additional partial stays in memory
   for the open book only. Choose **Check signatures** after reviewing the
   transaction. Export the result or explicitly confirm broadcast before
   locking or quitting, or repeat the exchange later. The stored partial
   on each device stays intact.

This is a manual two-way exchange. Unlocking a book, updating wallet
observations and opening the bell never contact another device.
Each exchange accepts up to 256 queue entries and 16 MiB per side.
Each encoded entry is limited to 1 MiB and each partial PSBT to 128 KiB.
For an individual proposal, use the separate transfer below.

## Send a PSBT to another device

Enable **Settings → Experimental → Share transactions** on both devices.
File and QR exchange work with this switch off. Device sync is independent.


Both people need Kassiber Pro with the corresponding Bitcoin wallet already
set up. Use two devices on the same private IPv4 subnet. Each side chooses
its own local book. The session covers one PSBT in that book and wallet.
Other books in the set, queue entries, signer names and history stay local.
No account, device directory or persistent pairing is required.

The local connection requires hybrid key exchange (X25519 and ML-KEM-768).
Comparing the code verifies the connection. Only signatures from keys in
the wallet's signing policy count toward the threshold.

1. On the sending device, review the transaction. Choose **Request signature**
   in the signing step or **Export PSBT → Invite device** and create an
   invitation on the local IP address you want to use.
   The invitation expires after five minutes. Share it privately.
2. On the second device, select the matching wallet. Choose **Create
   transaction → Open PSBT → Receive from device**. For a returning signature,
   choose **Receive from device** on the existing signing page instead.
   Scan the invitation or paste it. Check the local destination and choose
   **Connect**. Scanning the invitation alone makes no connection.
3. Compare all three groups on both screens in person or over a trusted call.
   Each side independently derives the same code from this encrypted
   connection. If anything differs, disconnect. Confirm on both devices.
4. Review the transaction again and choose **Send PSBT now**. Delivery
   acknowledges receipt of bytes only. The receiver chooses **Review PSBT**
   or **Check signatures** to run the usual wallet checks. Neither device
   signs or broadcasts automatically.

To send a partial signature back, start a new invitation in the other
direction. To keep the progress, save the proposal locally. Switching books,
locking or leaving the exchange ends the session. A lost connection can
leave delivery uncertain. Check the other device before trying again.
Offline mode, a blocked UDP port or Wi-Fi client isolation may prevent
pairing. File and QR exchange remain available.

## Exchange with another wallet

In a blank transaction choose **Open PSBT** to review another coordinator's
proposal by file, QR, clipboard or a local Pro connection. Every input must belong to this wallet.
Kassiber re-derives previous outputs, fee and change, and requires BDK to
reproduce the unsigned transaction byte for byte. Supported layouts are
a single drain output or recipients followed by fresh local change, with
supported sequences, block-height locktime and fee limits. Mixed-wallet
inputs, other change positions and time-based locks are rejected. Only
verified signatures are merged. Opening a PSBT grants no broadcast authority.

**Export** is available before signing, between signatures and after quorum.
Choose **More PSBT formats** for v2, Base64 and hex files.
Every option revalidates the transaction. Files are created at new paths only.

| Format | Use |
| --- | --- |
| Save PSBT file | Standard BIP174 PSBT v0 file (`.psbt`). Use this unless the receiving wallet specifies another encoding. |
| PSBT v2 | Binary BIP370 file. Export checks a round trip back to the reviewed v0 PSBT. |
| PSBT · Base64 | Standard padded Base64 text (`.psbt.txt`). |
| Copy PSBT | Copy Base64 to the system clipboard. Other apps may read it. |
| PSBT · Hex | Hex text encoding of the same PSBT (`.psbt.hex`). |
| Animated QR | Scan the [BBQr](https://github.com/coinkite/BBQr/blob/master/BBQr.md) sequence with a compatible reader. Frames use hex encoding and PSBT type. BC-UR uses CBOR-wrapped `crypto-psbt`. |
| Transaction record · PDF | A review copy with destinations, amounts, fee, network and transaction ID. It provides no evidence of submission or confirmation. |
| Signed transaction · Hex | After quorum only. The finalized transaction including witnesses (`transaction.hex`) can be broadcast by another wallet or node. |

For manual broadcast, expand **Signed transaction · Hex** below the transaction ID
on the broadcast screen. Hover over the coloured fields to see their meaning,
decoded values and byte positions counted from zero. Click a field to keep its
details visible and highlight related bytes, including an input's witness.
Click it again to clear the selection. **Copy hex** copies the entire signed transaction, even
when the preview spans several pages. **Save .hex** writes the same format to
a new file. Both work offline. Neither action submits the transaction.
Use **PSBT · Hex** only for exchanging a PSBT.

In either desktop edition, open a Bitcoin transaction and expand
**Transaction · Hex** at the bottom of the **Details** fields to inspect,
copy or save the transaction bytes. The same field highlighting works
for incoming and outgoing transactions, including legacy transactions.
Kassiber checks local data first. When bytes are missing, expanding the
section can retrieve them by transaction ID from the wallet's synced
Electrum server if you selected **Me** under **Who runs it** and enabled
**Settings → Privacy → Fill in transaction details from the wallet's backend**.
The panel identifies data retrieved from Electrum. Offline mode keeps
this lookup local. The signed transaction on the broadcast screen always
comes from the local signing workflow.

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

In either mode, open **Signature history** on a Bitcoin descriptor
wallet with matching P2WPKH, P2WSH sortedmulti or key-only Taproot branches. Choose
**Signers → Edit** beside a fingerprint to name a key, rename it or clear its label.
Names must be distinct when present, with a maximum of 40 characters. A
rename invalidates the open payment review. Earlier entries retain the names
in use when checked. A blank label leaves the fingerprint as the identifier.

Open an outgoing payment under **Transactions**. A shield indicates a local
witness check and a document indicates a PSBT check. Hover over the icon for
the source and counts. Select the icon beside the network in the transaction
header to see this payment's local checks. A key icon offers a first check
when none is saved. Each check counts the keys verified on every input.
Warnings about different sets of keys remain visible with the history closed.
A 2-of-3 wallet might show the following sequence of local observations.

1. Pro verified Alice’s key on every input of a partially signed PSBT.
2. After sync, someone chose **Verify locally and save**. Kassiber verified
   Alice’s and Finance’s keys against the witness stored in this account.

These are two checks of one transaction. If a team exchanged every PSBT
elsewhere, the second check can stand on its own. Opening the detail reads
saved records only. In either mode, verification uses local BDK data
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

Both modes use `bdk_wallet` to **4.0.0-alpha.0**. This prerelease keeps
public descriptors in the wallet and removes the built-in signer. The
watch-only mode uses BDK for observation, local address inspection and
checking the signatures of observed spends. Pro uses the same wallet
state for PSBT construction. Kassiber checks previous outputs, sighash
types and signatures independently. Recheck these boundaries and existing
book restoration before moving to another BDK release.

The Rust core restores an in-memory BDK wallet from a current native
Electrum observation. It checks matching receive and change policies, book
network and regtest instance, checkpoint, inventory, maturity, lock
state, scripts and exact values. Only a child transaction can spend a
single explicitly selected unconfirmed output after checking its parent.
BDK builds the transaction using the selected
coins. A digest covers the PSBT, review, profile, instance, journal version,
observer epoch and tip. Every round reproduces that proposal.

The core checks ECDSA SIGHASH_ALL for native SegWit v0 and Schnorr
SIGHASH_DEFAULT for key-only Taproot. The latter requires a single
64-byte key-path signature per input and rejects annexes or script paths. Every input needs the same signing quorum. rust-bitcoin computes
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
