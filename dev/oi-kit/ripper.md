# OI Kit in the Kassiber assistant

The [Mac trial](README.md) measured several prototypes. This checkout uses
the native OI Kit alpha.17 state machine in the ordinary tool-enabled CLI and
desktop chat path. The earlier scheduler shim is absent.

## What changed

OI Kit drives the current turn, inference requests, tool dispatch and round
budget. Kassiber supplies the provider transport, checks every original call,
and owns permissions, disclosure, persistence, wire replay and accounting. Keeping
the worker in its own Cargo graph isolates its JSON ordering requirements.
This adds a build step, a worker executable and a protocol to maintain.

The worker uses `StateMachine::run` with an in-memory session. The host
responds to inference, tool and completion events. A turn-local ID binds
each native request to its original arguments, even for repeated provider
IDs or integers outside serde_json's range. The host validates each event
and enforces the maximum number of requests. The built-in HTTP prompt gets
the native turn budget reminder. Loading a catalog area cannot expand a
batch already in progress.

The previous integration passed success markers through a second Responses
formatter. Now `ToolOperation` records real success and failure results.
The native conversation holds call references and outcomes. One reference
stands for the entire immutable input transcript. The agent gets the offered
names and dispatches rejected calls under a fixed name. Schemas, provider
settings, assistant text and original call IDs stay on the host side of
this pipe. A text-only answer ends the native turn with an empty call list.
The host appends authorized outputs directly to its provider transcript.
This keeps original reasoning items and image data intact. The worker
needs neither the full transcript nor a copy of every financial result.

The upstream `ToolApprovalOperation` checks the pending batch together.
In a financial workflow a write can invalidate the next plan. Kassiber
checks permissions and book state at dispatch, even if an earlier call
in the same response had permission. The old approval pass repeated a
catalog lookup and has been removed.

Two boundaries are deliberate. OI Kit's compaction produces a model
summary. Instead the OI Kit provider adapter computes a cutoff from
the native conversation using the actual sizes after sharing decisions.
The host validates the cutoff against its eligible reads, keeping the
last two rounds and every write receipt. OI Kit's network providers would
also need to implement Kassiber's consent, cancellation, redaction and
network ledger contracts. The OI Kit Provider implementation therefore
uses the existing gated HTTP or broker transport. The host retains the
original provider items for both, including opaque reasoning.

There is one chat interface. The model can answer directly, use the existing
book tools, or write a short calculation. Kassiber runs the program locally
with Boa. OI Kit continues with the permitted result and handles corrections
within the normal round budget. The host applies the chat's sharing rules
before running the program. Private answers, signing analysis, charts and
documents finish locally. See the input and result limits in the
[assistant reference](../../docs/reference/ai.md#local-calculations).

## What worked and what failed

On a disposable signet fixture, the question asked for wallet pairs and
average transaction observations per wallet. Four wallets give six unordered
pairs. Seven observations give an average of 1.75.

* With CLI Proxy, `gpt-6.2-sol` selected both local reads in a single request
  under both scoped and full catalogs. It returned both expected figures.
  The relay saw no fixture markers and database dumps stayed unchanged.
* `gpt-6-luna` sometimes chose ordinary reads. A relay that blocked numeric
  counts stopped one Private run. After changing tool order and guidance,
  Luna selected local reads in both Private trials. The scoped run produced
  both figures after discovering tools. The full catalog run ended with a
  local error. No local error or result went back to the model.

The relay was a test instrument. **Private sharing still permits summaries,
including counts.** A prompt cannot enforce stricter disclosure. The trials
are examples of tool choice and failure handling, not a reliability estimate.
The [real-book regression](../../crates/kassiber/tests/black_box/ai_chat_boundaries.rs)
uses a scripted provider and a fresh ledger to check the local path without
external inference.

Three additional CLI Proxy trials with `gpt-6.2-sol` used disposable books
and a two-request limit. Each second request had one matching status
result and the halfway reminder. A conditional prompt asking for a
calculation if the demo book was open produced no exact answer in plain
output. That trial did not capture enough information to determine why.
Two independent tasks worked when stated separately in the same prompt.
Both an explicit JavaScript request and an ordinary request to calculate
on this device returned the exact local result `63050394783186962` for
`9007199254740993 × 7 + 11`. Neither required a third provider request.

The scripted tests also cover filtered and truncated answers with no
text, rejected out-of-range arguments followed by a valid read, mixed
worker events and stale results when a CLI broker reuses a tool call ID.

## Testing the deeper port

I tested the native alpha.17 Responses conversion directly with synthetic
function calls. I ran `responses_api_to_message` followed by
`create_responses_request` without Kassiber's argument parser.

| Input | Result of the native round trip |
| --- | --- |
| Object containing the integer 12 | Preserved |
| Unfinished JSON object | Empty object |
| Object containing a 400-digit integer | Empty object |
| Integer 18446744073709551617 | Rounded to 1.8446744073709552e+19 |
| Two calls with the same ID | Rejected the response |

An empty object can be a valid request with defaults. A provider adapter
that loses an invalid argument before validation could run the wrong action.
This is why the host binds requests to the original input. OI Kit can
schedule a call but cannot repair its arguments or reinterpret a quantity.
The host gives repeated IDs distinct local approval cards. The provider
still receives its own IDs in order.

After the port, the synthetic status and arithmetic task passed once with
explicit tool instructions on `gpt-6.2-sol`. I also asked `gpt-6.2-sol`
and `gpt-6-luna` in ordinary language to check the active book and calculate
on this device. Both chose local execution and returned the exact result
twice, including a repeat after review fixes. All five runs used CLI Proxy,
disposable books and a two-request limit.
Each follow-up had one matching status result and the budget reminder.
The relay rejected any request containing the expected answer.

### Combining book reads

I also asked for the number of unordered wallet pairs and the mean number
of transaction observations per wallet. A disposable book contained five
wallets and thirteen observations, all in one wallet. The expected answers
were 10 and 2.6. A test relay allowed schema discovery and refused any
follow-up containing an ordinary book tool reply.

With the earlier interface, Sol succeeded. Luna attempted to call tools
inside the program with no declared inputs. The sandbox refused the call.
The interface now supplies one detached `reads` array for all calculations.
There is no JavaScript tool API. Both models completed the local calculation
in both catalogs after that change. Sol returned the expected pair twice.
The initial test recorded only the digits of Luna's unexpected answers
(10, 13 and 5), which could represent a fraction. Their exact form is
unknown. One repeat returned the correct decimal. Another spent three
rounds loading tools and exhausted its budget. The calculation schema now
enumerates eligible reads from the current catalog so the model can tell
which names it already has.

With the updated schema, the relay verified that both required reads
were advertised and that wallet sync was excluded. All four final trials
used the two local reads. No book result went back to the provider.

| Model | Catalog | Local answer | Provider requests |
| --- | --- | --- | --- |
| gpt-6.2-sol | Full | `[10,2.6]` | 1 |
| gpt-6.2-sol | Scoped | `[10,2.6]` | 1 |
| gpt-6-luna | Full | `["10","13/5"]` | 1 |
| gpt-6-luna | Scoped | `[10,2.6]` | 2 |

Luna's fraction is exact. Its scoped run still made one unnecessary
discovery request. These are individual runs of a single problem.

### Signing rules and amount precision

I ran a second set of CLI Proxy trials against the Linux CLI, using
`gpt-6.2-sol` and `gpt-6-luna` with both Full and Scoped catalogs. A test
relay forwarded one synthetic request per trial and only accepted a single
calculation call. It rebuilt the streaming envelope with the model's original
function arguments. This tests program generation and execution. The relay
itself prevented follow-ups, so these trials cannot prove what a model
would share in an unrestricted conversation.

* A disposable signet book held a 1-of-2 wallet, a 2-of-2 wallet and a
  custom wallet. All four runs correctly reported one spare slot, zero
  spare slots and an unknown rule respectively. The alias legend matched
  the local wallets. The same descriptors without a book network binding
  produced unknown rules in a scripted test.
* Three BTC deposits totaled 20,200,002 sats. Sol succeeded twice and
  Luna failed twice. Diagnostic repeats showed Luna passing a decimal
  amount to BigInt or treating the excluded-row count as a boolean.
  The local transaction summary now includes exact integer strings in
  10⁻¹¹ asset units. Both models then returned the right total in both
  catalogs.
* Adding one msat to the fixture tested the remainder. Three of four
  initial runs succeeded. Scoped Luna rejected the eleventh decimal
  place. After clarifying units in the tool descriptions, all four runs
  against the extracted CLI returned 20,200,002.001 sats. A generated
  program can still round or discard a remainder.

The Linux archive used a development build without test hooks. Its
extracted CLI passed the packaged assistant test. That test uses the
native CLI with a scripted Responses provider and checks the raw slot
counts, aliases and absence of signer metadata. It also runs in the
existing release build jobs. Cross-checks of the package test and
assistant chat covered Apple Silicon and Windows GNU. The Apple chat
type-check used cross-built OpenSSL on Linux. Native macOS uses
CommonCrypto.

### Monthly net movement

The next question asked for signed BTC wallet movements by UTC month,
including withdrawals and fees, excluding other assets and preserving
fractional sats. Seven synthetic rows included one LBTC deposit and six
BTC observations. There was no separate nonzero fee in this fixture.
January's BTC amounts were 20,200,002.001 sats in and 10,001 out.
February's were 1,000,000 in and 1,000,001.009 out. A scripted run
confirmed the two expected totals before the live tests.

The same restricted CLI Proxy relay allowed one calculation and no
follow-up. Each set covered Luna and Sol with both Full and Scoped.
Initially Luna returned four rows, keeping the directions separate on
both runs. Sol returned the correct two rows. Describing direction
grouping in prose helped once, but scoped Luna still returned four
rows. In a repeat of that set, full Luna rendered the negative amount
as `-1.0-9`. Sol passed all six of those runs.

The tool description now shows how to accumulate signed integer deltas by
asset and group. Both models gave 20,190,001.001 and −1.009 sats in
both catalogs in two successive sets of trials. A second fixture added a
123 sat fee to the January withdrawal. After a scripted check, all four
live runs returned 20,189,878.001 and −1.009 sats. These trials cover
one question with a single calculation per answer. The sandbox bounds
what a program can do but cannot verify that it answers the question.

### Local signing rules without prompts

I repeated the inheritance question with Luna and Sol through CLI Proxy.
Each model used Approval with the scoped catalog and Auto with the full
catalog. The prompt asked for an on-device calculation without specifying
the answer format. All four trials made one provider request, showed no
consent prompts and returned three comparison rows in wallet order. The
rows matched the local fixture for one spare key slot, zero spare slots
and an unknown signing rule. The relay rejected follow-up requests and
checked for fixture markers before forwarding the prompt. These trials
tested one question and three synthetic wallets.

### Synthetic question matrix on Linux

The guarded CLI Proxy relay ran 14 cases per model twice on disposable
data. Strict JSON matching counted differences in output types as misses.
The first set had 14 exact answers for Sol and 6 for Luna. After the tool
guidance changed, Sol matched 13 and Luna matched 8. Both models matched
every inheritance and cash-flow case in the second set.

Of the seven second-set misses, the relay stopped three unexpected tool
sequences. Four answers differed from the expected output, including one
formatting-only mismatch. No permission prompts appeared in that set.
These are results from a constrained harness. They measure neither the
likelihood of disclosure in unrestricted chat nor a general accuracy gain.

### Review checks

An exited CLI broker could leave an action without a recipient for its
receipt. The host now ends the turn instead of launching a new broker
with the same prompt. Desktop consent decisions belong to an answer and
call together. The final implementation reads local thresholds after
disconnecting the provider and asks no permission for this calculation.
Direct signer disclosures still require a decision in Approval and Auto.
The desktop can resolve the aliases in a complete comparison to wallet
names locally. A stale desktop control cannot approve or stop another
answer with the same call ID.
Each turn resets approval announcements and focus tracking. Cancellation
at the running event or while a tool waits in the daemon queue stops
dispatch. A cancelled custody proposal retains its consent audit, and
existing jobs can still be stopped.

### Native Apple Silicon checks

The local macOS arm64 Dev build used Rust 1.99.1 and ad hoc signatures.
The bundle passed strict code-signature verification. Both CLI entry
points reported the dev build. The hardened worker returned 42 for the
packaging fixture and preserved the exact BigInt result 63050394783186962.
It returned no partial output for an infinite loop, a caught 512 MiB
allocation, an unsafe boxed number, a nonfinite number or oversized text.

The packaged assistant test used the CLI inside the app with a disposable
signet fixture. It checked the unknown rule before binding and the 1-of-2
and unsupported rules after binding, including Approval, Auto and Full
access. Each calculation made one scripted request without wallet labels
or the fixture key on the wire. The 68 chat tests passed with both the
embedded development worker and the separately signed worker.

All 15 targeted mutations were detected. The checks covered cross-book
consent, tool availability, cancellation, private answers, write execution
and approval cards. The 12 baseline tests passed before mutation.

Four CLI integration tests and eight AI tests exercised CLI Proxy against
scripted loopback endpoints. They covered discovery, per-model request
formats, cancellation before sending and redaction of authentication
errors. No live proxy credentials or personal books were used on this Mac.

The [saved chat regression](../../crates/kassiber/tests/black_box/ai_chat_boundaries.rs)
used fixed provider replies. It verified that the saved local calculation
contained the synthetic wallet label and exact withdrawal total. It then
cancelled a deposit disclosure at the preview, reopened the chat, changed
providers and retried after an authentication error. The test inspected
all seven HTTP requests (including two model listings) and the fake CLI
broker input. Ordinary chat text crossed providers. None of the selected
book markers appeared. Temporarily adding the wallet label to the failed
request made the test fail at that request.

The [desktop retry test](../../crates/kassiber-desktop/src/assistant/chat.rs)
also checked that a model switch waited for confirmation while the result
and wallet legend stayed on the local card. These tests cover the selected
paths and literal markers. They cannot rule out indirect disclosure or tell
us which tool a live model will choose.

The packaged MCP server answered a legacy handshake and modern requests
over stdio. Restricted read access listed 96 tools. A wallet read returned
one synthetic wallet without its extended key. Sync was refused. Full
access with the accounting grant listed 180 tools, including signer reads
but no JavaScript execution. A signer read without book IDs was refused.
Revoking access blocked the next read in the same process. Separate
integration tests exercised desktop pairing, revocation on book switch
and a simulated Claude Code call through the temporary MCP bridge.

The desktop accessibility and translation checks passed for 40 renders
in English and German, including external agent setup, consent and local
calculation errors. The test used a disposable demo copy with `launchBook`
set in tooling preferences. An empty book drew Welcome instead.

The Windows MSVC target type-checked the IPC and network tests on this Mac.
This did not link or run a Windows binary.

These are local development checks. Developer ID signing, notarization,
quarantined installation and native Windows execution remain separate
release checks.

## Assessment

Keep OI Kit as the turn engine on this branch. Local composition lets
stronger models answer new questions with the same reviewed data sources.
Keep the accounting API and provider transport in Kassiber. A future OI
operation needing raw arguments, full historical messages or tool payloads
would require an explicit projection and a reason for that extra access.
The agent cannot currently reason over that data independently of the model.
The isolation boundary, grant validation and separate build are substantial
maintenance costs. These trials establish feasibility. They cannot establish
an improvement in accuracy or lower maintenance cost.
The same calculation tool and tests target macOS, Linux and Windows.
The interpreter has a cumulative Rust heap budget even where the OS sandbox
does not impose a process memory cap. On Linux a 96 MiB process limit
allowed ordinary arithmetic and rejected a caught 128 MiB allocation
without returning a partial answer. Ripper cross-checked the chat tests
and linked workers for Apple Silicon and Windows x64 (GNU). These builds
did not exercise Seatbelt, AppContainer or Windows MSVC. The later Mac run
exercised Seatbelt. Packaged macOS
builds keep the worker visible to the Developer ID signer.
Before shipping, check worker startup in signed packages on each platform and evaluate more
generated programs against known answers. A quorum calculation cannot
verify that a person controls a signer or can recover a wallet.
