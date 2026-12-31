# Kassiber Proof

A Kassiber Proof travels with an exported report. It lets the recipient check
calculations without receiving the private ledger. The checker separately
reports whether the release key approved the program. Both parties work on
their own computers. Verification requires no server, account or registry.

You shouldn't have to prove anything to use Bitcoin. When you need to answer
a question, choose the proof that reveals the least about you.

Proofs are optional. Each report stands on its own. The checker evaluates
only the selected export. It does not track filings or enforce tax compliance.

## What each proof shows

| Report | The recipient learns | It stays private |
| --- | --- | --- |
| Full tax PDF, proof version 2 | Annual realized totals and a check of the financial rows described below | Private ledger, original prices and names removed by privacy mode |
| XLSX, CSV ZIP and version 1 tax reports | Annual proceeds, cost basis and gain under the stated method and country rules | Every entry, wallet and price |
| Austria's E 1kv (PDF) | With Austria's rules and the report's method, Kassiber's tax engine calculates these figures of the form for this one year: KZ 172, 174 and 176, and 801 of the E 1 | Every entry, wallet and price, and every other year |
| [Source of funds](source-of-funds-review.md) PDF | The named deposit is a confirmed transaction of this amount, and confirmed transactions lead to it: how many, from how many starting points, since which year | Every other transaction ID, address and amount on the path |
| [Wallet history](#wallet-history-with-optional-signatures) | Which kinds of wallet evidence support the deposit and where gaps remain | Wallet names, keys, individual addresses and signature bytes |
| [All wallets signed](#coins-held-since-before-a-day) | All starting outputs used in the path predate the cutoff and the wallet messages verify | The wallets' keys, addresses, signatures and individual block dates |

The privacy column describes the proof alone. The PDF can still disclose
individual sales, prices and other details. Share it only with people who
should see those details.

Germany hands in Anlage SO, which is part of its full report. The proof of that
report returns the form's figures too: for each year the sales within the
one-year period with their costs, income from services, and block rewards.

### Financial rows in a full PDF

Open the original PDF in Kassiber for the row comparison. The app reproduces
the PDF with its own template, reads the printed headings and cells, and checks
the following against the calculation in Jolt.

- All six headline amounts, each disposal and income receipt, wallet and
  asset subtotals and table totals.
- Holdings by account and wallet, quantities, average costs, cost basis,
  market values and unrealized gains. The monthly balance table is derived
  from journal movements. The app redraws its chart from the displayed values.
- Transaction dates, directions, quantities and fees, and the flows by asset
  and wallet. These use observed transactions before custody adjustments.
  An inbound fee can appear here even if the recipient incurred no tax cost.
- In Germany, the Anlage SO amounts including thresholds and results,
  gains outside the holding period, each lot used, fees, income by section
  and year-end holdings.
- In the United States, each Form 8949 sale, the Schedule D amounts and
  boxes, ordinary income and network fee basis.
- In the UK, SA108 boxes, yearly amounts and reporting tests, the rate
  split, daily computations, matches, section 104 pools and income.
- In Ireland, CG1 lines, rates, payment periods, losses, exemptions, tax
  payments, disposals and income.
- In Spain, disposals, consideration, income boxes, savings calculations
  and loss carryforwards.
- In Japan, annual calculation sheets, average costs, disposals, income
  receipts and whole-yen return amounts. Withheld amounts stay blank.
- In Switzerland, year-end quantities and tax values, income, outside
  receipts, KS 36 indicators and disposal fragments. Missing quotes leave
  the wealth total incomplete. The sender supplies the quotes, net income
  and financing and hedging declarations.

Prices, account assignments, recorded transactions and the finalized tax
inputs are supplied by the sender. The proof checks calculations on those
inputs. It cannot establish that the quotes are genuine, that every payment
was recorded or that observations were correctly assigned to the tax ledger.
Free text, transaction identifiers and operational counts are outside this
comparison. Country review notes and the legal applicability of a schedule
are also outside the calculation.

Jolt derives a sorted multiset of rows for each table, with separate totals.
It returns a SHA-256 digest of the domain, country, currency, disclosure mode and rows,
using the printed precision and replacing hidden labels before hashing. The
checker builds the same representation from the rendered cells. Reordering
whole rows leaves the multiset unchanged. The history table also has to be in
chronological order through the report month. Replacing a row, changing
a heading or offsetting two amounts fails the check. A full version 2 PDF
that cannot be read back never falls back to a totals-only result.

For a version 2 PDF, income and disposal rows retain up to eleven decimal
places for non-Bitcoin quantities. They use the journal's exact decimal
proceeds, cost basis and gain or loss when available. For holdings, Kassiber
uses the cost basis calculated for each wallet and asset before storage
rounds it. Monthly balances use the journal's decimal amounts and the
available decimal transaction or cached prices. Kassiber sums amounts before
rounding the displayed totals to cents. At a half-cent boundary this can differ by one
cent from an ordinary export that sums floating-point values. The checker
also requires one printed country and currency matching the calculation.

A proof returns what its document prints and no more. The one of an E 1kv says
nothing about another year, and Austria's full report returns no form.

A tax proof needs a book without open reviews, like every tax export, and at
least one disposal or income entry. The limit depends on the size of the
private inputs and the steps the calculation takes, including the number
of months and assets in the PDF. A larger book is refused
(`proof_too_large`) and nothing is saved. The proof counts what the full report
counts: taxable sales and income. Where paying a network fee is itself a sale,
as in Germany and Britain, the report leaves its gain out of the three totals.
The proof returns that gain apart, and every checker shows it.

A source of funds starts from journals that are up to date. The path goes back
only through payments the user made: what someone else paid them is a starting
point, even if the book knows an earlier part of those coins' history. An
input nothing on the path explains is counted, and the page says how many
there are.

Links the blockchain does not show count as **stated by the holder**, and the
page says how many there are. They come from pairings the user made or
reviewed, for example a payment through a mixer or an exchange. When a wallet
is missing from the book, the exporter looks for its transactions in the
blockchain first and only counts the link as stated if it finds none.

### Wallet history with optional signatures

You can check a deposit against imported watch-only wallets without signing
anything or reconnecting old devices. For example, a payment may have passed
through a retired wallet on its way to a multisig vault. Kassiber can check
the spent outputs against both descriptors without giving either descriptor
to the recipient. A match alone says nothing about who held the keys.

The checker reports each finding separately. It leaves out empty rows.

| Finding | What it means |
| --- | --- |
| **Verified** | The program checked the transactions, block evidence and deposit output. Where enough distinct keys signed the message, it also checked those signatures against the wallet policy. |
| **Corroborated** | A spent output matches supplied wallet keys without a signature, or a multisig wallet has some valid signatures below its threshold. Someone else could have a copy of the public keys. |
| **Declared** | The sender explains how they acquired the funds. Any links supplied by the sender that the chain does not establish are counted separately. |
| **Unknown** | The checker identifies missing matches or untraced inputs. It cannot determine signing time, who held the keys, or whether control continued uninterrupted. |

For the **both ends** finding, signatures must meet the wallet policy for
every starting output used on the path and every deposit input. Each
intermediate output must match a wallet, but you can leave those wallets
unsigned. A stated link or unexplained input rules out this finding.
The proof covers the path presented. It cannot establish that the sender
included every earlier transaction.

Wallet history supports Bitcoin P2PKH, P2WPKH, P2SH-P2WPKH and
`sortedmulti` in P2SH (2 to 15 keys), P2SH-P2WSH and P2WSH (2 to 16 keys).
It uses the book's receive and change branches, including retired descriptors
that are still available. A missing or unsupported wallet can leave a gap.
At least one spent output must match. The stricter
[cutoff claim](#coins-held-since-before-a-day) has separate requirements.

If you want to include a signature, sign the displayed **message** in your
own wallet and paste the signature into Kassiber. No payment is created.
The text includes the purpose, day,
Bitcoin network, full deposit transaction ID and output index. The sender
chooses the day. It becomes public if any key signs. For multisig, each
cosigner uses the individual key's P2WPKH address at `/0/0` below the account.
The program checks each matched output's multisig script. Some devices
cannot sign an individual message. You can leave those keys blank.
Use Standard (Electrum) compact message signatures. This flow does not
support Taproot or BIP 322.

The proof discloses the deposit outpoint and amount, network, oldest block
year, transaction, origin and gap counts, and the kinds of wallet evidence
present. Someone who knows the deposit ID can look up its public inputs
and outputs. Check the rest of the PDF separately for details you included.

### Coins held since before a day

The stricter **All wallets signed** option checks whether every starting
output used in the path was confirmed before a cutoff date. It checks a
message signature for every wallet and derives the relevant output scripts
from the same account keys. A wallet signature today cannot date a purchase
or establish who held the keys when the transaction was mined.

Kassiber offers this when the book can trace the entire path, with no stated
links or unexplained inputs. Every wallet must be an active, synced single-key
wallet with native, nested or legacy addresses. The cutoff comes from the
book's country rules. For Austria it is 1 March 2021. Where a holding period
applies, the cutoff precedes the deposit by that period. Some countries
have no cutoff. The check allows for the earliest time zone and two hours
of block clock uncertainty, leaving out the last 16 hours before the day.

The message is `Kassiber Proof 2026-12-25, deposit 1a2b3c4d5e6f`. It includes
the day and the first digits of the deposit's transaction ID. The checker
reconstructs that exact text. The wallet signs with its first receive address
in the Standard (Electrum) format. This proof shows the cutoff and the day
in the message in place of the oldest block year.

### What no proof can show

- Whether the entries are true or complete. A missing wallet or an invented
  private trade is invisible to any calculation.
- Who made the report, or that an unmodified app did. Anyone can run the
  approved program on their own data and put the proof into a report of their
  own making. The signature approves the program.
- That any other figure or text in the report is right.
- Who owned the coins, even when every key signed. Keys can change hands,
  and multiple people can cooperate to sign a message.
- When coins were bought, for how much, or what they are in tax law. Which
  coins a sale uses up is a rule of each country.
- That coins are unspent today. Offline, nobody can know that.
- That a chosen policy fits the taxpayer.

The checker verifies specific calculations and refuses a proof made for
another file. It cannot certify the sender or the origin of the entries.

## Checking one

- Choose **Verify report offline** on Welcome or in the Reports toolbar.
  **File → Verify Report…** also works while Kassiber is locked. Choose
  the original PDF. No book, account or network connection is needed.
  For a version 2 tax PDF the result confirms the financial rows separately.
- At <https://kassiber.app/verify/>, **Download offline verifier** saves
  a single HTML file. Disconnect, open that file in a browser and select
  the report. The file embeds the verifier and blocks network connections.
  The web page also checks files locally. Both browser options check the
  proof and file binding. Use Kassiber for the printed row comparison.
- **Command line:** `kassiber-proof verify < Report.pdf` prints the claims as
  JSON. Each package carries the program beside `kassiber`.

The original PDF contains the proof. You can drop the PDF directly into the
verifier or open it in Kassiber. Scanning the QR code opens the verifier with
the file’s fingerprint. You still need to select the original PDF. A printout
or a screenshot of the code alone cannot supply the proof.

For a workbook or a ZIP, the proof is embedded in the original PNG saved
beside it. Choose that image first and the file second.

The result is one of these:

| Result | Meaning |
| --- | --- |
| Valid, program approved | The mathematics hold and the release key signed the program |
| Valid, program not approved | The mathematics hold. Nobody has signed this build's programs yet |
| Not valid | The file differs from the one the proof covers, a checked figure, country or method differs, or the program is unknown |
| Not finished | This computer lacked resources, or Kassiber could not check the printed rows in this PDF layout. The report remains unverified |
| Newer | The proof has a higher version. Update Kassiber or use the page |

Kassiber compares proceeds, cost basis, gain and method in a tax report (PDF,
XLSX and CSV ZIP, with or without names) with the proven ones, and refuses a
file that shows others in its summary or on its proof page. For a version 2
full PDF it also checks the [financial rows](#financial-rows-in-a-full-pdf).
For the Austrian E 1kv it compares the year and the four form amounts in
the summary and the table used for filing. Workbooks and ZIPs have no
row comparison. A report from another version may be laid out
differently. When Kassiber cannot read the totals in a file, it shows the
proven ones and asks the reader to compare them for older proofs and archives.
The browser checks the proof and file and shows the proven totals. Only the
native app re-renders the PDF and compares its rows. Both refuse a proof made with
another country's rules than the report's. For a source of funds both show the
proven deposit, for the reader to compare with the one in the report.

## Making one

Tick **Include Kassiber Proof** in the export, or pass `--proof` to `reports
export-pdf`, `export-xlsx`, `export-csv`, `export-austrian-e1kv-pdf` or
`export-source-funds-pdf`. An ordinary export makes no proof.

For a source-of-funds PDF, **Payment path only** is the default when you
enable the proof. Review the disclosure beside the switch and the PDF details
below it. The proof names the full deposit output even if the report explains
only part of it. Selecting more transaction IDs for the PDF can reveal links
the proof omits. The preview stays local. Save can ask your wallet server for
transactions and blocks, which lets the server link those requests.

To add [wallet history](#wallet-history-with-optional-signatures),
choose **Wallet matches** under **Wallet evidence**. You can save immediately.
Turning off the proof or finishing the export clears that choice and any
pasted signatures. Each new proof starts with the payment path alone.

To include signatures for this deposit, expand **Optional signatures**.
You choose which keys to sign with. Below a multisig threshold, even one signature
reveals that multisig was involved. The desktop flags this before you save.
An invalid, duplicate or unrecognized entry stops the export. If the
wallet list or message changes, review the new request
before signing. Save is the first step that can contact a wallet server.

For the same export with matches alone on the command line, run

```bash
kassiber reports export-source-funds-pdf --case ID --file Deposit.pdf --proof \
  --wallet-history
```

Only if you want to sign, add `--signed-on 2026-12-29` to request the message, addresses and
local key IDs. This stops locally with `proof_signature_missing` and the
instructions in `error.details`. Repeat the command with the same day and
one `--signature "KEY_ID=SIGNATURE"` for each available signature. Use the
IDs as returned, including any `#` suffix. Prefer the desktop if process
arguments or shell history could expose signatures.

For the [strict cutoff](#coins-held-since-before-a-day), select **All wallets
signed** when available. On the CLI omit `--wallet-history` and supply
`--signed-on` and `--signature "WALLET_ID=SIGNATURE"` for every required wallet.
The two signing requests use different messages.

The version 2 proof added about 1.8 MB to each of five small sample tax
PDFs. Most of that space holds the program. Time and memory depend on the
ledger, the number of months and the country schedules. The earlier timing
measurements for totals alone do not predict the cost of a full PDF.

A proof of a source of funds names the deposit's transaction ID. A case that
leaves that ID out gets no proof: the app hides the option, and the export
refuses with `proof_names_deposit`.

For a source of funds the exporter asks Electrum servers for transactions,
headers and Merkle branches the book does not hold. See
[external requests](privacy-and-security.md#external-requests-complete-list).
Each server is asked only about the wallet that last synced with it, and only
about that wallet's transactions and the coins the path takes. A path through a
wallet that has never synced gets no proof, because no other server may learn of
it. Everything else is offline.

For a full report or an Austrian E 1kv PDF, ticking **Include Kassiber
Proof** starts the calculation on this device while you review the report.
The desktop keeps one result in memory. **Proof ready** means you can
save it. If you save sooner, Kassiber waits for that same calculation.
Only Save writes files. Untick the option or dismiss the dialog to
discard the work before saving. Changing which names appear requires a
fresh proof. Select the option again after changing the form year.

If you see **Retry on save**, choose **Save** to try generating the proof
again. This can happen if another proof export interrupts the background
calculation. If you already chose **Save** while the proof was running
and it then fails, Kassiber shows the error and saves no file. To retry, open
the export dialog again, select **Include Kassiber Proof** and save.

If the book or its readiness changes during review, the dialog closes
so you can start again.
If another process updates the book before Save, you may need to reopen
the report and prepare it again, even if the totals stayed the same.

Kassiber checks the book again before writing. If you replace the journals,
export again, even if the totals look unchanged. Locking the book, switching
books or quitting stops pending work. A source-of-funds proof starts on
export because it can involve a wallet server. The chat's "allow for this
chat" on an ordinary export does not cover one that asks a server.

## How it works

Two small programs ([`crates/kassiber-proof/guests`](../../crates/kassiber-proof/guests))
run inside a virtual machine whose every step is proven with zero knowledge:

- `report` runs Kassiber's tax engine over the private ledger and returns
  the yearly totals or the form for one year. For a full PDF it also returns
  the digest of the financial rows. The app uses the same calculations in
  `tax-engine/core/src/ledger/` to check the report before starting a proof.
- `funds` recomputes the ID of every transaction on the path, checks that each
  spends an output of the one before, and that each, the deposit included, is
  in a block of the [known list](#known-blocks) or in a later one with enough
  work. For wallet history it checks the supplied wallet policies, matching
  scripts and available signatures. For the strict cutoff it requires full
  coverage and checks the latest starting block time.

The proof system is [Jolt](https://github.com/a16z/jolt) with lattice
commitments, which need no trusted setup and resist quantum computers. It is
young, pinned to one revision and **not audited**. For that reason it never
links into `kassiber`: the separate program `kassiber-proof` makes and checks
proofs in its own process, and private data reaches it only over a pipe.
Without that program an export still works, and the proof option is hidden.

### Private ledger input

The app and the report program share a versioned binary encoding over the
private pipe. Version 1 of this encoding uses postcard for ledger rows,
wallets, transfer pairs and the optional full PDF display inputs. It keeps
decimal text exact and stores the country policy once as JSON. The program
rejects unknown versions, incomplete fields and trailing bytes. This encoding
stays on the sender's computer. The public proof format remains version 2.

For a requested report proof, the app sends the first pipe field, the
public program name `report`, before rendering. The CPU helper can load and
preprocess the built-in program in parallel with rendering. The app checks
the rendered file against its local calculation before sending the public
statement and private ledger. All three fields share the same 128 MiB
payload limit. Cancelling or dropping the export stops its helpers.
Source-of-funds proofs still start the helper only when the inputs are ready.

Once a report passes those checks, a second process (`check-report`) loads
the public program while the first makes the proof. It keeps only the facts
needed for verification. The checker receives the same five fields as a
normal check, after validating the returned program list and claims. It
requires the program name and the entire executable to match its own copy.
When opening a received proof, `check` still loads the program carried in
the file, including supported programs from earlier releases.

Both helpers convert each instruction expansion directly to Jolt's rows.
One allocator and one provider cover the whole program in the original
order. The checker hands off the decoded rows and initialized memory.
Only the prover keeps the unpadded image for the emulator. Tests compare
the rows and preprocessing with the original code for both programs.

After proving, Kassiber verifies the proof, checks the file binding and requires the
entire public result to match that calculation, including the engine version,
country policy, method, pool scope, yearly figures and any financial row digest.
For a source of funds it checks the deposit, amount and counts, the oldest
year when disclosed, any message and cutoff dates, and all wallet evidence
flags against the page inputs.
Both exports recheck the book and cancellation before saving.

On the 74 stored ledger fixtures with successful engine responses and no
quarantines, the JSON and binary programs returned byte-identical public
output for 73 and both refused the remaining case. Across those 73 totals-only
runs, private input fell from 446,612 to 199,806 bytes and VM steps from
123,644,471 to 104,165,941. Jolt pads each run to a power of two, with a
minimum of 1,048,576 steps for reports. Seven runs moved down one size and
the other 66 stayed in the same size. Full PDF costs also depend on the
display inputs. These measurements do not predict elapsed proving time.

### Known blocks

`crates/kassiber-verify/data/mainnet-blocks.bin` holds the Merkle roots over
every 2,048 block hashes of the main network up to block 980,991. A
transaction in one of them is proven by its Merkle branch. A later block must
show at least half the work of the last listed one. Making such a block costs
as much as mining. Test networks are possible and the result names them.

### Format

A new proof starts with `KASSIBER PROOF 2` and a line feed. The reader keeps
the original `KASSIBER PROOF 1` statement binding for existing proofs. The
header must agree with the program list. Six fields follow,
each after its length as four little-endian bytes:

1. the statement: kind, file code and, for a source of funds, the deposit, as
   JSON
2. the program, compressed. It travels along so a checker needs no download
3. the list of approved programs and known blocks
4. its signature, empty while nobody has signed it
5. the program's output
6. the proof

The hash of the statement is a public input, so no word of it can change. A
PDF carries the proof in comments before its last `startxref`, a QR image in
a private PNG chunk. In both versions the compressed program must be one
complete raw DEFLATE stream occupying the entire field. The reader rejects
truncation, trailing bytes and programs larger than 16 MiB after expansion.
The output and the padded length of the run are public. The length is a power
of two, so it shows the rough size of a ledger or a path.

### Wallet history result

Version 2's `continuity` statement binds the file code, chain, deposit,
`vout` and optional message day `on`. The masked `funds` program returns
the path facts and a bit mask. The checker exposes `result.wallet_evidence`
with `signed` (1), `derived_only` (2), `partial_multisig` (4) and `unmatched`
(8). Each flag means at least one spent output has that evidence. The
`endpoints_signed` flag (16) carries the stronger finding described above.
These are aggregate facts. They reveal neither how many wallets matched
nor which keys signed. A partial multisig flag does reveal that a multisig
policy was involved. The checker computes `result.assessment` from these
facts and the stated and open counts. The sender supplies no ratings.

### Version

The first line identifies the proof version. It changes when a proof covers
something new or its mathematics change. The link stays the same. The page
and app read the version from the file and must keep support for previously
released proofs. An older checker may ask the reader to update.

## Who approved it

A program is named by the SHA-256 of its file. `programs-v2.txt` in
`crates/kassiber-verify/data` lists the two programs and the known blocks. The
release key signs that list for the purpose `kassiber-proof`, and
`programs-v2.txt.sig` beside it is built into every package
([release signing](release-signing.md#approving-the-proof-programs)). Each
proof carries both, so a checker needs only the Ed25519 key it has built in:

    SHA256:UzYeHzOEIbanmYDAylIaGhI6dGFvhNOkszPXwUgzo9M

A proof stays approved when a later release lists other programs. While the
list is unsigned, a build makes proofs that only it and its equals accept, and
every checker says that nobody approved the program.

## Building

The two programs, on Linux x86-64. This is what the release does. The build
works in `/tmp/kassiber-proof` with a Rust installation of its own, because the
compiler derives names from paths. With that, different systems give the same
bytes:

```bash
crates/kassiber-proof/install-toolchain.sh > /tmp/proof-env
source /tmp/proof-env
crates/kassiber-proof/guests/build.sh /tmp/proof-programs
crates/kassiber-proof/guests/check.sh /tmp/proof-programs
```

`kassiber-proof` for one platform, with those programs inside:

```bash
scripts/build-proof.sh --target x86_64-unknown-linux-gnu \
  --programs /tmp/proof-programs --output /tmp/proof
```

Put the result beside `kassiber`. The debug build of `kassiber` also takes its
path from `KASSIBER_PROOF_BIN`. The [native build](rust-packaging.md#the-proof-program)
optimizes two CPU operations in the pinned Jolt sources. A regular Cargo
build uses upstream Jolt and can check the same files independently. To
compare both decoded programs and run the affected Jolt tests offline,
with the upstream test dependencies cached, run

```bash
crates/kassiber-proof/host/check.sh /tmp/proof-programs
```

The browser module only checks proofs. Build and test it with

```bash
crates/kassiber-proof/browser/build.sh /tmp/browser
node crates/kassiber-proof/browser/check.mjs /tmp/browser
```

Its build uses the same pinned ELF reader as the native helper. It checks
that Cargo selected the reader in a temporary directory, then builds offline.
It also widens two lengths that overflow 32 bits and turns on overflow checks,
so a length that still does not fit fails the check. The module needs no
prover or GPU.

Jolt and Akita are pinned to commits of unmerged drafts. Bitcoin Austria keeps
forks of both, with a tag on each pinned commit (`kassiber-proof-<commit>`). If
a commit disappears upstream, Git can take it from there. The URLs in
`Cargo.toml` stay as they are:

```bash
export CARGO_NET_GIT_FETCH_WITH_CLI=true
git config --global url."https://github.com/bitcoinaustria/jolt".insteadOf \
  "https://www.github.com/a16z/jolt"
git config --global url."https://github.com/bitcoinaustria/akita".insteadOf \
  "https://github.com/LayerZero-Labs/akita"
```

A build from these forks gave the same two programs (2026-12-25). After moving
a pin, tag the new commit in the fork. The other sources have no copy yet:
a16z's arkworks fork, ZeroOS with its musl archive, `reth`, which Jolt names,
and the submodules.

### Changing a program

A changed tax engine or guest changes the program's hash, and the packaging
workflow then stops at its job `proof-programs`. Rebuild the programs as above
and pin them:

```bash
crates/kassiber-proof/guests/check.sh /tmp/proof-programs --write
```

That empties the signature, because it covers another list. Someone with the
release key has to sign the new one before the next release. Proofs already made
keep their own program and signature.

Until the first release signs a list, a proof only passes with the very list it
was made with. So renew the stored one too, then test the browser module:

```bash
KASSIBER_PROOF_PROGRAMS=/tmp/proof-programs \
  KASSIBER_PROOF_SAMPLE=$PWD/crates/kassiber-proof/tests/data/funds-2026-12-25.proof \
  cargo test --release --manifest-path crates/kassiber-proof/Cargo.toml
```

After that release the stored proof is never replaced, only joined by others.

The tables in `schedules/v1` depend on the size of the programs only. If a
program outgrows its size, generate them again with `kassiber-proof tables`
and raise the version, because existing checkers do not know the new sizes.
`kassiber-proof blocks < headers` rebuilds the list of known blocks from raw
80-byte headers, checks their links and work, and prints the last block.
Compare that one with a source you trust.
