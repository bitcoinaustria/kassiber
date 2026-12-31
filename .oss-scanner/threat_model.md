# Kassiber threat model

Guidance for automated and human security audits of this repository. The
published policy is [SECURITY.md](../SECURITY.md); the full behavior, every
outbound request and the known caveats are in
[privacy and security](../docs/reference/privacy-and-security.md). If this file
disagrees with those, they win.

## What Kassiber does

Kassiber is local-first Bitcoin accounting: wallets, transaction history, tax
and source-of-funds reports. One Rust binary, `kassiber`, serves the command
line, the desktop daemon (JSON lines over stdio), an MCP server for external
agents (stdio) and a per-user operator broker (Unix socket or Windows named
pipe). A native desktop app drives the daemon.

It is watch-only. It holds no spending keys and never signs or broadcasts a
payment. What an attacker wants is therefore the owner's **financial history
and credentials**: descriptors and xpubs, addresses and balances, exchange and
node API keys, AI provider keys, the database passphrase, and the documents
attached to a book. Leaking these cannot be undone.

## Security goals, in priority order

1. **No code execution from data.** Imported files, server responses, model
   output, extensions, backups and project folders are data.
2. **Secrets stay put.** Passphrases, credentials, descriptors, xpubs, blinding
   and Silent Payments scan keys never reach a log, error text, diagnostics
   report, AI provider, MCP client, argument list, or a server they were not
   meant for.
3. **Encryption at rest holds.** With SQLCipher on, book contents are not
   readable without the passphrase, and nothing quietly downgrades or copies
   them to plaintext outside the documented exceptions.
4. **No network without consent.** Nothing contacts any host, loopback
   included, unless the user triggered it or enabled that feature. Offline mode
   and `KASSIBER_NO_EGRESS` block it. Configured proxies are never bypassed,
   including for name resolution.
5. **Agents stay inside their grant.** The in-app assistant and MCP clients
   cannot exceed the user's grant, skip a consent prompt, reach another book,
   or obtain a shell, file path or arbitrary command.
6. **Hostile input cannot silently change the books.** It is refused or
   quarantined, not turned into a plausible wrong record.

## Where untrusted input enters

| Input | Start here |
| --- | --- |
| Wallet and exchange exports: CSV, JSON, XLSX, PDF | `crates/wallets/src/file_import/`, `crates/wallets/src/smart_import.rs` |
| Bank statements: camt XML, CSV | `crates/transactions/src/bank_statements/` |
| Documents and photos read by Poppler and Tesseract in a sandbox | `crates/paths/src/document.rs`, `crates/wallets/src/file_import/document.rs` |
| Files pasted or dropped into chat | `crates/daemon/src/chat_uploads.rs`, `crates/ai/src/workbook.rs` |
| Descriptors, xpubs, PSBTs, raw transactions | `crates/wallets/src/{descriptors,psbt,transaction_bytes}*` |
| Backup archives: age, tar, SQLCipher | `crates/backup/src/` |
| Chain servers: Electrum, Esplora, Bitcoin Core, Liquid, Lightning nodes | `crates/chain/src/`, `crates/wallets/src/{fetch,sync,bdk,lwk}*` |
| BTCPay, exchange, rate and update responses | `crates/chain/src/btcpay*`, `crates/wallets/src/file_import/exchange_api*`, `crates/rates/src/`, `crates/release/src/` |
| TLS, proxy and redirect handling for all of these | `crates/net/src/` |
| AI provider streams and tool calls the model chooses | `crates/ai/src/`, `crates/provider-broker/src/` |
| MCP client messages | `crates/mcp/src/`, `crates/daemon/src/mcp.rs` |
| Local clients of the operator broker | `crates/operator/src/`, `crates/ipc/src/` |
| WebAssembly extensions (assume the module is hostile) | `crates/extensions/src/`, `crates/ipc/src/sandbox*` |
| A project folder from someone else: database, config, symlinks | `crates/store/src/`, `crates/paths/src/`, `crates/ownership/src/` |

**Who is trusted.** The logged-in operating-system user. A chain server is
trusted for the *truth* of history, confirmations and fees (there is no SPV
check) but not to run code, exhaust memory, write outside the book, or receive
credentials meant for someone else. Text inside imported files, transaction
notes and server errors is untrusted, also when a model reads it: assume prompt
injection and judge whether the grant and consent gates still hold.

## Components that matter most and least

- **Most:** `net`, `secrets`, `store`, `credentials`, `envelope` (redaction),
  `ipc`, `operator`, `mcp`, `ai`, `provider-broker`, `extensions`, `backup`,
  `wallets` (parsers), `release`.
- **Also in scope:** `daemon`, `cli`, `chain`, `node`, `transactions`, `xlsx`
  and `pdf` (for example formula or markup injection into a report the user
  shares), and `crates/kassiber-desktop`.
- **Least:** `crates/tax-countries`, `tax-engine`, `journals`, `custody`,
  `reports` calculations. Wrong numbers there are ordinary bugs.
- **Out of scope:** `crates/test-support`, `crates/mutation-check`,
  `crates/repo-checks`, `tests/`, `dev/`, `examples/`, and code behind the
  `test-harness`, `test-observer` and similar test features, which release
  builds do not contain. A way to reach such code in a release build is in
  scope.

## How to exercise it offline

The image built from `.oss-scanner/Dockerfile` has the checkout at `/src`, the
shipped binary at `target/release/kassiber`, and a build with test hooks at
`target/debug/kassiber`. Demonstrate impact on the release binary where
possible.

```sh
export HOME="$(mktemp -d)"            # keep all state in a throwaway home
export CARGO_HOME=/usr/local/cargo RUSTUP_HOME=/usr/local/rustup
target/release/kassiber --data-root "$HOME/book" init
target/release/kassiber --help

cargo test --locked -p kassiber-wallets          # one crate while working
cargo test --locked -p kassiber --features test-harness --test binary
```

- `KASSIBER_NO_EGRESS=1` is set in the image. To test how Kassiber handles a
  hostile server, unset it and run a fake server on loopback.
- Debug info is off to keep the build small. For gdb or line numbers in a
  sanitizer trace, rebuild the crate with `CARGO_PROFILE_DEV_DEBUG=2`.
- The document readers and the extension worker need user namespaces, seccomp
  and procfs. If the container forbids those, they refuse to run. That is the
  intended behavior, not a finding.

## How we rate severity

Rate what the attacker gains from a realistic starting point, with default
settings unless the report says otherwise.

- **Critical:** code execution or an arbitrary file write from a file the user
  imports or opens, a server response, model output or an extension; recovering
  the passphrase, or reading an encrypted book without it; accepting a forged
  release or update signature.
- **High:** sending credentials, descriptors or xpubs to a party that should not
  get them; an AI or MCP caller exceeding its grant, skipping consent or
  reaching another book; escaping the document or extension sandbox; another
  operating-system user reaching the broker; reading arbitrary local files;
  bypassing TLS verification or a configured proxy.
- **Medium:** any other network request without consent; a secret in a log,
  error or exported diagnostics report; sensitive book data left in plaintext
  outside the documented places; hostile input that silently alters or removes
  records; a crash or hang that stops a book from opening again.
- **Low:** a crash, hang or memory exhaustion that ends with the command or
  request; a missing hardening step without a demonstrated consequence.

Memory-safety bugs in `unsafe` blocks that untrusted input can reach are at
least High. A panic that only ends the command is Low.

## Please do not report

- Anything that needs a compromised OS, root, a debugger, or code already
  running as the same user, including reading Kassiber's memory or the pipes of
  an allowed MCP process. This is documented.
- A chain server lying about history or fees, or learning the addresses it is
  asked about. Also documented.
- The effects of options the user must set and that warn about themselves:
  `INSECURE=1`, secrets passed as arguments, `--debug` output.
- Files documented as plaintext next to an encrypted database, such as
  `projects.json`, `config/`, `attachments/` and `exports/`.
- Wrong tax, custody or report figures without an attacker. Report those as
  normal public issues.
- Vulnerabilities in dependencies, unless Kassiber's use makes them reachable
  or worse. Name the call path.

Findings with the same root cause are one report. List the affected call sites.
