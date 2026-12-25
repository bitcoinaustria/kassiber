# Kassiber Proof

A Kassiber Proof travels with an exported report. It shows the recipient that
a program Kassiber approved computed certain figures of it, without showing the
data behind them. Making and checking one happens on
the user's and the recipient's own computer. There is no server, account or
registry.

## What each proof shows

| Report | The recipient learns | It stays private |
| --- | --- | --- |
| Tax reports (PDF, XLSX, CSV ZIP) | With the rules of the report's country and its method, Kassiber's tax engine calculates these three totals from the holder's entries: proceeds, cost basis and gain, for every tax year | Every entry, wallet and price |
| Austria's E 1kv (PDF) | With Austria's rules and the report's method, Kassiber's tax engine calculates these figures of the form for this one year: KZ 172, 174 and 176, and 801 of the E 1 | Every entry, wallet and price, and every other year |
| [Source of funds](source-of-funds-review.md) PDF | The named deposit is a confirmed transaction of this amount, and confirmed transactions lead to it: how many, from how many starting points, since which year | Every other transaction ID, address and amount on the path |
| The same, [signed by the wallets](#coins-held-since-before-a-day) | All coins of the deposit were in wallets of whoever signed, before a day the tax rules ask about | The above, the wallets' keys, addresses and signatures, and the real dates |

"Private" is about the proof. The report around it still shows what it shows,
for example a list of sales.

Germany hands in Anlage SO, which is part of its full report. The proof of that
report returns the form's figures too: for each year the sales within the
one-year period with their costs, income from services, and block rewards.

A proof returns what its document prints and no more. The one of an E 1kv says
nothing about another year, and Austria's full report returns no form.

A tax proof needs a book without open reviews, like every tax export, and at
least one disposal or income entry. One proof holds about 350 entries, and
about 230 where paying a fee counts as a sale. The exact limit is the number of
steps the calculation takes. A larger book is refused after some seconds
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

### Coins held since before a day

In Austria bitcoin bought before 1 March 2021 is free of tax, in Germany after
a year. An exchange or a bank asks for evidence of that when coins arrive. A
source-of-funds proof can show it, if the wallets on the path sign a message.

The day alone would prove nothing. Every coin has a history that is old enough,
and a buyer of 2025 could present the seller's old transactions as their own.
So the program derives the address of every coin on the path from the extended
public keys of the wallets that signed. Whoever can sign for one address of a
wallet and knows that key has the keys of all its other addresses. The keys and
signatures stay private, and one signature covers a whole wallet.

Kassiber only offers this when it would hold:

- every input on the path is explained, and no link is only stated;
- each coin from someone else came in before the day. That is 1 March 2021 for
  an Austrian book. Where the rules ask for a holding period, it is that long
  before the deposit. A country where the time held does not matter has none;
- every wallet on the path is a synced wallet with one key and a native,
  nested or legacy address. Multisig and Taproot wallets cannot sign yet.

The day counts from its first time zone on, less two hours for slow block
clocks, so coins of the last 16 hours before it are left out.

The message is `Kassiber Proof 2026-12-25, deposit 1a2b3c4d5e6f`: a day and the
first digits of the deposit's transaction ID. The app takes the day it asks on,
but it is the sender's word. The proof shows that a wallet signed this text, not
when. A checker builds
this text itself, so a sender cannot add words of their own. The wallet signs
with its first receive address in the format most wallets call *Standard* or
*Electrum* (BIP 137), not BIP 322.

With the day the proof no longer names the year of the oldest coin.

### What no proof can show

- Whether the entries are true or complete. A missing wallet or an invented
  private trade is invisible to any calculation.
- Who made the report, or that an unmodified app did. Anyone can run the
  approved program on their own data and put the proof into a report of their
  own making. The signature approves the program.
- That any other figure or text in the report is right.
- Who owned the coins on a path, unless its wallets signed. A signature shows
  that whoever made it has the keys, not who had them years ago: a wallet can
  change hands together with its keys.
- When coins were bought, for how much, or what they are in tax law. Which
  coins a sale uses up is a rule of each country.
- That coins are unspent today. Offline, nobody can know that.
- That a chosen policy fits the taxpayer.

So no checker calls a report genuine or unchanged. It says which totals are
right and what they were calculated from, and refuses a proof made for another
file.

## Checking one

- **Kassiber:** Reports → Verify report, or File → Verify Report… in the menu.
  The menu works without a book and while Kassiber is locked.
- **Browser:** <https://kassiber.app/verify/>. The page works offline once it
  has loaded, and it offers a copy to keep.
- **Command line:** `kassiber-proof verify < Report.pdf` prints the claims as
  JSON. Each package carries the program beside `kassiber`.

A PDF carries its proof. For a workbook or a ZIP the proof is in the QR image
saved beside it, so choose that image first and the file second. A photo or
screenshot of a QR code has no proof in it.

The result is one of these:

| Result | Meaning |
| --- | --- |
| Valid, program approved | The mathematics hold and the release key signed the program |
| Valid, program not approved | The mathematics hold. Nobody has signed this build's programs yet |
| Not valid | The file differs from the one the proof was made for, or shows other totals, another country or another method, or the program is unknown |
| Not finished | This computer had no memory or no temporary folder for the check. It says nothing about the file |
| Newer | The proof has a higher version. Update Kassiber or use the page |

Kassiber compares proceeds, cost basis, gain and method in a tax report (PDF,
XLSX and CSV ZIP, with or without names) with the proven ones, and refuses a
file that shows others in its summary or on its proof page. In a PDF it also
compares the year and every figure of a form, in the table to copy from too. A
workbook or a ZIP is compared by its three totals only, and the app names no
form for it. A report from another version may be laid out
differently. When Kassiber cannot read the totals in a file, it shows the
proven ones and asks the reader to compare them. The browser shows the proven
totals and leaves that comparison to the reader. Both refuse a proof made with
another country's rules than the report's. For a source of funds both show the
proven deposit, for the reader to compare with the one in the report.

## Making one

Tick **Include Kassiber Proof** in the export, or pass `--proof` to `reports
export-pdf`, `export-xlsx`, `export-csv`, `export-austrian-e1kv-pdf` or
`export-source-funds-pdf`. An ordinary export makes no proof.

If the path of a source of funds [qualifies](#coins-held-since-before-a-day),
the app offers **All coins in own wallets before …** below that. It names an
address and a message for each wallet, to sign in the wallet's own program, and
takes the signatures. They stay in memory for a second export. On the command
line, `--signed-on 2026-12-25` without a signature prints the same (in
`error.details`), and `--signature WALLET_ID=SIGNATURE`, once for each wallet,
gives them back:

```bash
kassiber reports export-source-funds-pdf --case ID --file Deposit.pdf --proof \
  --signed-on 2026-12-25 --signature "WALLET_ID=SIGNATURE"
```

On a 24-core desktop a tax report with 19 rows takes about 5 seconds, 95 rows
11 seconds (4 GB of memory) and 380 rows 33 seconds (14 GB). A source of funds
with ten transactions takes 5 seconds, about 9 on 8 cores. The proof adds
about 1.4 MB to a tax report, most of it the program itself, and 0.2 MB to a
source of funds. Checking takes under a second natively and two to three in a
browser.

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

The desktop makes a proof beside everything else it does, one at a time.
Locking or quitting stops it, and then no file is saved. The chat's "allow for
this chat" on an ordinary export does not cover one with a proof that asks a
server.

## How it works

Two small programs ([`crates/kassiber-proof/guests`](../../crates/kassiber-proof/guests))
run inside a virtual machine whose every step is proven with zero knowledge:

- `report` runs Kassiber's own tax engine, the same crate the app uses, over
  the private ledger and returns the yearly totals, or the form of one year.
  The app adds them up with the same functions
  (`tax-engine/core/src/ledger/{realized,form}.rs`) and compares them with the
  report before it starts a proof.
- `funds` recomputes the ID of every transaction on the path, checks that each
  spends an output of the one before, and that each, the deposit included, is
  in a block of the [known list](#known-blocks) or in a later one with enough
  work. With a signature it also checks that every coin was paid to a wallet
  that signed, and when the last one came.

The proof system is [Jolt](https://github.com/a16z/jolt) with lattice
commitments, which need no trusted setup and resist quantum computers. It is
young, pinned to one revision and **not audited**. For that reason it never
links into `kassiber`: the separate program `kassiber-proof` makes and checks
proofs in its own process, and private data reaches it only over a pipe.
Without that program an export still works, and the proof option is hidden.

### Known blocks

`crates/kassiber-verify/data/mainnet-blocks.bin` holds the Merkle roots over
every 2,048 block hashes of the main network up to block 980,991. A
transaction in one of them is proven by its Merkle branch. A later block must
show at least half the work of the last listed one. Making such a block costs
as much as mining. Test networks are possible and the result names them.

### Format

A proof starts with `KASSIBER PROOF 1` and a line feed. Six fields follow,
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
a private PNG chunk. Reading rejects any second encoding of the same proof.
The output and the padded length of the run are public. The length is a power
of two, so it shows the rough size of a ledger or a path.

### Version

The number in the first line of a proof is the version of Kassiber Proof. It
rises when a proof covers something new or its mathematics change, not with
every release. Users never see it. The link has no version either: the page and
the app read it from the file and take the checker that fits, so they must keep
the checker of every released version. An older checker answers that the proof
is newer than itself.

## Who approved it

A program is named by the SHA-256 of its file. `programs-v1.txt` in
`crates/kassiber-verify/data` lists the two programs and the known blocks. The
release key signs that list for the purpose `kassiber-proof`, and
`programs-v1.txt.sig` beside it is built into every package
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
path from `KASSIBER_PROOF_BIN`. The browser module, which only checks:

```bash
crates/kassiber-proof/browser/build.sh /tmp/browser
node crates/kassiber-proof/browser/check.mjs /tmp/browser
```

Its build widens two lengths in the proof library that overflow 32 bits, and
turns on overflow checks, so a length that still does not fit fails the check.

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
a pin, tag the new commit in the fork.

[One archive](https://github.com/bitcoinaustria/jolt/releases/tag/kassiber-proof-sources-2026-12-25)
holds every source and tool of the build, Rust and the musl toolchain included.
Its README has the commands. On a fresh system without a network it gave the
signed programs. Make a new one before a release with other pins or programs
built by another Rust version.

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
