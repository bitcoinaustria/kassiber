<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/kassiber-wordmark-on-dark.svg">
    <img alt="Kassiber" src="docs/assets/kassiber-wordmark-on-light.svg" width="400" height="90">
  </picture>
</h1>

Local-first Bitcoin accounting for individuals, businesses, and associations.
Kassiber imports or syncs wallet transactions, supports review of transfers and
missing evidence, and produces portfolio, tax, and source-of-funds reports.
It has a native desktop app and a CLI, peers backed by the same Rust core: one
`kassiber` binary serves the command line, the desktop daemon and the MCP
server. The desktop app is written in Rust with the
[Rune](https://github.com/anomalyco/rune) UI framework
([`crates/kassiber-desktop`](crates/kassiber-desktop/README.md)).

**Alpha:** expect breaking changes and incorrect accounting or tax output.
Do not use Kassiber as the sole basis for filings or financial decisions.

## What it covers

- Watch-only Bitcoin, Lightning, and Liquid sources, plus exchange and wallet
  file imports. BTCPay Server stores sync with a read-only key, including
  BTCPay 2.4 wallets and Bark (Ark) wallets run through BTCPay. Set up and
  sync [read-only API connections](docs/reference/exchange-desktop.md) for
  Kraken, Coinbase, Binance, Bitpanda, Bitvavo, Bitstamp, Bitfinex,
  Bitcoin.de and Coinos from the desktop.
- Transaction notes, attachments, transfer review, quarantine, and audit history.
- Encrypted backup and restore of a book container, from the desktop or the CLI.
- Local tax calculations in Kassiber's own tax engine, including Austrian
  Alt/Neu rules and E 1kv exports, plus preview rules for the United States,
  Germany, Switzerland, Spain, Ireland, the United Kingdom and Japan, labelled
  preview until a tax professional reviews each.
- A local [WebAssembly extension SDK](docs/reference/extensions.md) for native
  desktop forms, portfolio previews, CLI import drafts, reports and encrypted apps.
  Drop a local `.wasm` file into **Settings → Extensions** to inspect its permissions.
  To [build your own](docs/reference/extensions.md#ask-an-agent-to-build-an-extension),
  type `/extension` followed by your idea in the Assistant.
- An optional AI assistant using local or explicitly authorized remote providers.

### Kassiber Proof (experimental, unaudited)

When an exchange asks where one deposit came from, you shouldn’t have to hand
over years of Bitcoin history.

Kassiber uses [zero-knowledge proofs](docs/reference/kassiber-proof.md) to make
financial claims independently verifiable while revealing as little as possible.

Proofs use the [Jolt](https://github.com/a16z/jolt) zkVM with lattice-based
commitments from [Akita](https://github.com/LayerZero-Labs/akita). You can
generate proofs locally and verify them offline, with no trusted setup.

**The goal is to make minimal disclosure the default for Bitcoin.**

## Install

Download desktop or CLI packages from
[GitHub Releases](https://github.com/bitcoinaustria/kassiber/releases).
Packaged targets are macOS 13 or later on Apple Silicon, Linux x86_64, and Windows x86_64.
The desktop includes the CLI runtime, the same Rust `kassiber` binary. Neither
needs Python; books made by earlier Python-based releases open as before. See
[installation and first launch](docs/reference/prerelease-binaries.md)
and [release verification](docs/reference/release-signing.md).

With Homebrew, choose the desktop cask or the CLI formula. Both provide the
`kassiber` command, so install only one:

```sh
brew install --cask bitcoinaustria/kassiber/kassiber
# Or, for CLI only:
brew install bitcoinaustria/kassiber/kassiber-cli
```

See [Homebrew details](docs/reference/homebrew.md) for platform and tap handling.
For source setup and development, see [Contributing](CONTRIBUTING.md).

## Get started

Open the desktop app and follow setup to create a book and connect or import a
wallet. Review transfers and unresolved inputs, process journals, then inspect
reports. The [quick start](docs/quickstart.md) covers the equivalent CLI workflow.

For scripts, `kassiber --machine commands describe` exposes the command contract.
Machine mode returns structured JSON and requests interaction instead of prompting.

## Privacy

Accounting state is stored locally. Wallet sync, release checks, and remote AI
can contact external services when authorized. Kassiber is watch-only and does
not sign or broadcast payments. To use a book on another device, move an
encrypted backup archive; a file-sync tool can carry the archive, but never
file-sync a live project directory while it is open.

Optional SQLCipher encryption protects the project database. On Linux, macOS
and supported Windows installations, an encrypted set can require a
[FIDO2 USB security key](docs/reference/privacy-and-security.md#fido2-security-keys)
alongside the passphrase. You can register a spare and replace a lost key
while keeping protection enabled. Attachments,
exports, and some configuration remain outside that boundary. Read the
[privacy and security reference](docs/reference/privacy-and-security.md) before
using real wallet data, and [SECURITY.md](SECURITY.md) to report a vulnerability.

## Documentation

- [Imports](docs/reference/imports.md) and [backends](docs/reference/backends.md)
- [Local document extraction](docs/reference/privacy-and-security.md#isolated-document-readers)
  requires Poppler for PDFs, Tesseract for scanned evidence and Bubblewrap
  on Linux. Saved PDF tabs use the same Poppler sandbox on macOS and Linux.
  Live report previews work without these tools.
- [Tax and journals](docs/reference/tax.md), [report explanations](docs/reference/report-explanations.md), and [source-of-funds review](docs/reference/source-of-funds-review.md)
- [Desktop](docs/reference/desktop.md) and [AI assistant](docs/reference/ai.md)
- [Product and architecture](docs/plan/00-overview.md) and [backlog](TODO.md)
- [Contributor guide](CONTRIBUTING.md) and [agent instructions](AGENTS.md)

Licensed under the [MIT License](LICENSE). See
[third-party licenses](THIRD_PARTY_LICENSES.md) for dependency notices.
