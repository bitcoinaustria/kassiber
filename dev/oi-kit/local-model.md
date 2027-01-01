# Can a small local model handle Kassiber book questions?

Use this benchmark to compare candidate models on the same Kassiber build.
Start with the 30-case pilot. Look first at the tasks you actually need,
especially wrong answers with valid formatting. Check whether results hold up
across the other books before recommending a model for those tasks.

The [runner](../../crates/net/examples/local_model/main.rs) is a developer
example. The product CLI and desktop have no new commands or settings.

## Scope

Version 1 has **30 question families across 10 synthetic books**, giving 300
single-turn cases. The pilot uses each family once, three cases per book.
Each skill has five families.

| Skill | Examples |
| --- | --- |
| Inventory | Count inactive wallets and distinguish BTC from LBTC |
| Filtering | Restrict by wallet, description and inclusive UTC year boundaries |
| Cash flow | Split principal and fees, keep fractional sats, compute signed movements |
| Ranking | Handle tied peaks, lower medians and concentration in basis points |
| Reconciliation | Check a worksheet, compare debits and measure budget differences |
| Evidence | Reject unsupported claims, recognize missing prices and distinguish receipts from legal origin |

The [generator](../../crates/net/examples/local_model/cases.rs) varies wallet
labels, idle wallet counts, dates, fees, matching records, asset mix, amounts
and ties. The books contain 7–13 observations each. The questions share
templates and some answers repeat. Treat repeated cases as checks of
consistency. A score of 300/300 would still leave open-ended explanations,
large histories, follow-ups, signing rules, writes and tax advice untested.

## Prepare and check without a model

Run from the repository root with the pinned Rust toolchain. The following
commands assume dependencies are cached. Use a matching native Kassiber CLI
and worker. On this Mac the dev pair is under `target/oi-dev-cli`.

```sh
export KASSIBER_PACKAGED_CLI="$PWD/target/oi-dev-cli/kassiber"
cargo build --frozen -p kassiber-net --example local_model
bench="$PWD/target/debug/examples/local_model"
"$bench" list pilot
"$bench" list b2-fractional
"$bench" check "$KASSIBER_PACKAGED_CLI"
cargo test --frozen -p kassiber-net --example local_model --features test-support -- --include-ignored
```

With no arguments or with `list all`, the runner prints all 300 prompts and
keys as JSON Lines. Listing requires no CLI, book or server. The keys are
for scoring and never appended to prompts.

`check` creates disposable books from generated CSVs, processes journals
without fetching prices, and compares every imported wallet and observation
to the source facts. It checks quarantine counts and reasons, then compares
the monthly keys to the CLI's grouped BTC wallet deltas. The other keys use
integer arithmetic over those verified facts. Unit tests check selected known
answers, scoring, loopback arguments and coverage.

The opt-in ignored test starts a scripted loopback fixture. It checks for zero
requests during setup, runs a sandboxed withdrawal count and sends three
scripted text answers through the same CLI and scorer. It needs no model.

## Later, with an explicitly chosen model

Only `run` contacts a model server. Use a trusted, already running service
with streaming OpenAI-compatible Chat Completions and tool calls. The runner
accepts a numeric port on `127.0.0.1` and an explicit model ID. It uses
`http://127.0.0.1:PORT/v1` without credentials. A local proxy can forward
requests elsewhere. Check the service's routing, logging and model download
settings before starting. The server can receive prompts and synthetic facts.

Set `PORT` and `MODEL_ID` for that service and reuse the variables above.
Omitting the suite selects the pilot. An individual case ID also works.

```sh
"$bench" run "$KASSIBER_PACKAGED_CLI" "$PORT" "$MODEL_ID" pilot
"$bench" run "$KASSIBER_PACKAGED_CLI" "$PORT" "$MODEL_ID" all
```

Each case starts with a fresh copy of the closed synthetic database in an
isolated temporary home. The runner clears inherited credentials, sets
`KASSIBER_NO_EGRESS=1` and disables update checks. The explicitly selected
local provider remains reachable. The CLI uses incognito chat, scoped tools,
full provider agent access and noninteractive Approval mode with no grants.
It allows 12 tool iterations, 2,048 output tokens and 120 seconds of inactivity.
The runner makes one chat attempt per case and writes no transcripts.

## Reading the results

The JSON Lines output identifies the CLI version, requested model and suite,
then records each case and summarizes counts by skill and overall. Keep the
exact model revision, quantization, serving software, context size, sampling
settings and hardware alongside results. Server aliases can change. Run the
same suite under the same conditions for each candidate. Keep the pilot
separate from the full run because those 30 cases overlap.

- **Exact** requires the expected JSON array, including order and types, in
  assistant text or a single local calculation. **Format only** allows one
  Markdown fence or canonical integer strings in place of integers. Add
  these counts for a secondary measure of value agreement. No rounding.
- **Wrong** means a parsed value differed. **Shape** independently counts
  unfenced answers matching the key's array lengths and JSON types. A model
  can produce a well-formed answer with the wrong amount.
- **Unparsed** includes prose. **Mixed or unsupported** includes text
  alongside a calculation, multiple cards or an unsupported local display.
  **Errors** include incomplete turns and CLI failures. These stay in the
  denominator. Setup failures stop the run.
- **Attempted**, **book tool**, **denied** and **calculation** count cases
  with corresponding tool provenance. **Exact with book tool** requires
  a successful transaction, wallet, journal, rate, report or overview tool.
  It flags possible guesses for review by comparison with the exact count.
  A recorded tool alone cannot establish that the model used the right data.
- **p50 and p95** are nearest-rank elapsed milliseconds for the whole chat
  attempt, including the CLI and worker. Book and provider setup are excluded.
  Errors can return quickly, so read timings alongside completion counts.

These results describe a model using Kassiber's current tools and permission
settings. Tool availability, permissions, server compatibility and model
behavior all influence them. Use [scripted integration checks](../../docs/reference/assistant-benchmark.md)
to investigate orchestration or disclosure regressions separately.
