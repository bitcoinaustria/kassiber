# AI Reference

The desktop Assistant and `kassiber chat` use the same provider configuration,
tool loop, and daemon authority. External coding/terminal assistants can use
the [checked-in CLI skill](../../skills/kassiber/SKILL.md).
The [assistant benchmark](assistant-benchmark.md) describes how to compare
the two workflows on the same disposable book.

Accounting, imports, matching, and reports remain deterministic and work without
AI. Models can propose classifications, extract document fields, and help resolve
missing evidence; those outputs require the same validation and review as other
inputs.

## Extension authoring

Use `/extension <idea>` in the Assistant to prepare a
[coding prompt](extensions.md#ask-an-agent-to-build-an-extension) locally.
Direct requests such as “Make me an extension for invoice aging” and
“Bau mir eine Erweiterung für Rechnungen” take the same route. Include
the requirements in that message. The Kassiber chat worker answers before
connecting to a model or planning tool reads. It marks the response
`local_response: extension_authoring` in provenance. Normal chat setup and
history preferences still apply. Later turns can send saved conversation
content to the provider. Other phrasings and custom system prompts may go
to the configured provider as usual.

The interactive CLI handles `/extension` locally outside its conversation.
Use `kassiber ext prompt --request -` to skip chat setup entirely. The
allowlisted `extension-authoring` reference also supplies the SDK guide to
agents through `read_skill_reference`. There is no tool to execute extensions.

## HTTP transport

HTTP providers speak one of two OpenAI wire formats, the Responses API
(`POST /v1/responses`) or Chat Completions (`POST /v1/chat/completions`), with
streaming and typed function calls, and list models with `GET /v1/models`.
Kassiber's daemon runs the tool loop either way: it offers the allowlisted tool
menu, validates each requested call, asks for consent where needed, runs it and
returns the redacted result. Inside Kassiber the conversation is a list of
typed Responses Items. The client translates it to the provider's format at
the transport boundary and turns both streams into the same events, so the
tool loop never sees which format a provider speaks.

### Choosing the format

For an OpenAI-compatible provider, paste the API root ending in `/v1`
or the full URL ending in `/v1/responses` or `/v1/chat/completions`.
With a full URL, Auto uses the specified route directly and lists models
at the corresponding `/v1/models`. An explicit format still takes priority.

Each HTTP provider has an `api_format` setting, `auto` by default, and a
separately stored `detected_api_format`:

- `responses` or `chat_completions` pins the format, and Kassiber never
  switches away from it.
- With an API root, `auto` speaks the detected format, else the Responses API (Ollama, oMLX and
  OpenAI serve it). When an `auto` provider with nothing detected gets HTTP
  404, 405 or 501 (Not Implemented) from `/responses`, or a 400 whose body says
  the endpoint itself is unknown (such as LM Studio's "Unexpected endpoint or
  method"), the same turn
  goes once to `/chat/completions` at the same base URL, the endpoint the user
  already chose, and an answer there is stored as `detected_api_format`. A 400
  matches only on explicit endpoint or route wording, never on a bare "not
  found", which usually describes the request's content. A response that names
  a model or tools, any other error, and a pinned format never fall back.
- A CLI proxy (`kind: "cli_proxy"`) has no format of its own: each chat
  speaks the model's format from the proxy's saved model list (Responses for
  Codex models, Chat Completions for the rest) and never falls back; see
  [CLI proxy providers](ai-cli-proxy.md).
- Changing the base URL clears the detection. CLI agents (`*-cli://`) have
  their own protocol and take only `auto`: a provider moved to a CLI locator
  without a format of its own goes back to `auto` (the desktop form sends
  `api_format: "auto"` and clears the detection), and an explicit HTTP format
  for a CLI locator is refused.

Provider envelopes (`ai.providers.*`, `kassiber ai providers ...`) carry
`api_format`, `detected_api_format`, and `effective_api_format`, the format the
next chat speaks (`null` for a CLI agent). The CLI sets the format with
`kassiber ai providers create|update NAME --api-format
auto|responses|chat-completions`; `--clear detected_api_format` forgets a
detection.

### Connection test

Settings **Test connection** (`ai.test_connection`) and `kassiber ai providers
test NAME` list the endpoint's models and then send one fixed request in the
provider's format: the prompt `Reply with OK`, at most 16 output tokens
(OpenAI's Responses API refuses fewer), no book data, `store: false` on
Responses, and one trivial tool, `connection_check`, that the model is not
asked to call. `auto` tries the Responses API and then Chat Completions when
the endpoint does not speak it; an endpoint that refuses the tool is asked once
more without it, whether it refuses the request or reports the refusal as an
error inside its stream, as OpenRouter can. A Chat Completions endpoint that
refuses `store: false` is asked once more without it, to tell an endpoint that
works but refuses the field from a broken one; that is safe only because the
test sends nothing but its fixed prompt, and the result says so with
`store_accepted: false`. The test changes no setting: chats keep sending
`store: false` and fail with `ai_store_refused` until the user chooses
`omit_store_field`. Each retry happens at most once, so a format takes at most
three test requests. An error inside an accepted stream keeps its numeric code
as `details.status` (with `details.in_stream: true`), but it never counts as a
missing format or route. The request needs a model: the one given (the desktop form
sends its default model field), else the saved default model, else the only
model the endpoint lists. With none, nothing guesses (an embedding model would
fail the test), and a model listing alone is not reported as success: the
result says `probe.reason: "no_model"`, the desktop form says that no reply
was checked and asks for a model (never success), and `kassiber ai providers
test` fails with `ai_model_required`. Listing waits at most 10 seconds; the
test request waits up to 30 so a local model can load.

The `ai.test_connection` result keeps `base_url`, `model_count`, `models`, and
`check_kind`, and adds `api_format` (the setting tested, `null` for a CLI
agent), `detected_api_format` (the format that answered, or `null`),
`tools_accepted` (`true`, `false`, or `null` when nothing was sent),
`store_accepted` (`true`, `false` when a Chat Completions endpoint refused
`store: false` and answered the fixed test prompt without it, or `null` when
not asked: no reply test, or a provider that already omits the field),
`detection_saved`, and `probe: {status: "ok"|"skipped", reason:
null|"no_model"|"cli_provider", model, finish_reason}`. Testing a saved
provider's own base URL stores the detection. Testing unsaved form values
returns it, and the form saves it with the row through `detected_api_format`
on `ai.providers.create` or `ai.providers.update`. The arguments are
`base_url`, optional `api_key`, `kind`, `provider`, `api_format`, `model`,
`omit_store_field` (the form's choice, else the saved provider's, but only
for the saved address: a test of another address, like saving it, starts
without the exemption, and a CLI target ignores the saved provider's
HTTP-only settings), and `acknowledged`. A failed test request fails the
test with its error, like a failed model listing.

Because the test sends a prompt, an off-device target needs the same
acknowledgement as chat before anything is requested, model listing
included. Only a `local` target whose URL is loopback HTTP is on this device;
a `local` claim for another URL, a remote or TEE kind, a CLI agent, and
unsaved values without a kind at an address off this device are off-device.
Such a test runs with `acknowledged: true` (the provider form's checkbox), or
when the named saved provider is itself acknowledged as remote or TEE. A local
row's implicit acknowledgement does not count, as when a local provider
becomes remote. Otherwise the daemon refuses with `ai_remote_ack_required`
and sends nothing. A switched-off saved provider is refused as before, and
`kassiber ai providers test` requires the saved provider's acknowledgement.

Unlike **Check**, the test is not refused with `ai_provider_changed` when a
named provider's row has moved: its `base_url` is the endpoint to test, not an
expectation about the row, and it contacts only that URL. What it takes from a
named row cannot follow the row elsewhere. A stored API key belongs to its
origin (scheme, host and port, lowercased, default ports dropped): it is used
only when the tested URL is on the row's origin, a path change included, and a
row with a key on another origin refuses the test before anything is
contacted. The provider store keeps the same rule: an update that moves
`base_url` to another origin without a new key drops the stored key, and one
that changes only the path keeps it. The saved model and format are
only fallbacks for arguments the caller left out, and a detection is written
only for the saved kind and credentials. The database update checks that the
row still points at the tested URL.

### Reasoning effort over HTTP

HTTP endpoints broadly take `low`, `medium`, or `high`. Kassiber's `xhigh`,
`max`, and `ultra`, which exist for the CLI agents, go out as `high`, and
`auto` sends nothing. The Responses API gets `reasoning: {effort}`. Kassiber
does not ask for reasoning summaries: no model listing says which models
produce one, and OpenAI refuses them for an unverified organization, which
would fail the turn. Endpoints that stream reasoning on their own, such as
Ollama and oMLX, still show it. Chat Completions gets the standard
`reasoning_effort`, except on `openrouter.ai`, which documents a
`reasoning: {effort}` object for it.

When an endpoint refuses the effort (a 400 or 422 that names reasoning,
effort, summary, or thinking), Kassiber sends the request once more without it
and leaves it out for the rest of the turn. Reasoning replayed from earlier
rounds is a separate part and stays: DeepSeek refuses an effort but needs its
`reasoning_content` back in the next tool round. Only a refusal that names
the replayed reasoning (`reasoning_content`, `reasoning_details`, a reasoning
Item), or a reasoning refusal of a request that carried no effort, leaves the
replay out, once; a refusal naming neither drops the effort first. The answer then carries the
`reasoning_effort_unavailable` notice through the same allowlist as
`fast_mode_unavailable`: an `ai.chat.status` record, the terminal provenance
`notices` (and so `kassiber chat --machine`), stored history, and the
desktop's notice under the answer for reasoning effort. Fast mode falls back silently in the interface.

Model listings feed the picker's reasoning column. A model whose `supported_parameters`
include `reasoning`, `include_reasoning`, or `reasoning_effort` (OpenRouter
lists them) reports `supports_reasoning_effort: true` and `reasoning_efforts`
with the HTTP levels it takes, narrowed by OpenRouter's
`reasoning.supported_efforts`. `supports_tools` is `true` or `false` from the
same list, or `null` when a listing says nothing, as OpenAI's does.
`input_modalities` and `output_modalities` come from OpenRouter's
`architecture`, as bounded lowercase lists.

The desktop's reasoning column offers an HTTP model only the levels in its
`reasoning_efforts`, all three when it takes an effort without naming any, and
none when its listing does not say it takes one (as OpenAI's never does) or
before **Check models** has listed it. Levels a listing names elsewhere, such
as `capabilities.reasoning_efforts: ["xhigh"]`, are not offered, and an HTTP
provider's default effort in its Settings row is bounded to low, medium and
high the same way. A stored default the model does not offer moves to the
nearest offered level, as for CLI agents.

### Stateless requests

Kassiber deliberately does **not** enable provider-managed conversation state.
Responses requests set `store: false`; system guidance is sent through
`instructions`, and the bounded tool loop replays the round's typed output
Items in memory. With nothing stored, a reasoning Item can only be replayed
through its encrypted content: a request that offers tools, or sets an
effort, asks for `include: ["reasoning.encrypted_content"]`. A reasoning model
reasons whatever the effort, and with OpenAI the effort is usually auto, since
its listing names none, so the effort alone would leave a tool round's
follow-up without the reasoning it needs. A reasoning Item without encrypted
content is left out instead of being sent as an id the provider never stored.
An endpoint that refuses `include` gets the request once more without it, and
later rounds leave it out.

Chat Completions requests stay minimal for broad compatibility: `model`,
`messages`, `stream`, `store: false`, `tools` and `tool_choice: "auto"` when
there are tools, the generation options the caller set (such as `temperature`
or `max_tokens`), and the effort. OpenAI stores Chat Completions by default for
new accounts, so `store: false` is sent like on the Responses API.

Kassiber never resends a request without `store: false` because of an error
message: what an error means cannot be trusted to keep the user's prompt and
tool results out of a provider's default retention. A 400 or 422 to a request
that carried `store: false`, whose structured field (`error.param`, or a
validation error's `loc`) names `store`, or whose message names it when there
is no structured field, fails the turn with `ai_store_refused` ("This endpoint
refused Kassiber's no-retention request (store: false)") and a hint to run the
connection test. That holds for both formats and whatever the error says,
including an error that also names other fields; request input an error
echoes back is never read. Other refusals are handled as before: the
`include`, effort, reasoning-replay and `max_tokens` retries each happen at
most once. Each reads what the error blames the same way as the store
refusal: from its structured field path when it has one, else from its
message, never from request data it echoes back, so a validation error about
`temperature` that echoes `include` or `reasoning` drops nothing. The
connection test's retry without its tool follows the same rule.

Leaving `store` out is only ever an explicit, visible choice. A provider's
`omit_store_field` setting (off by default; `--omit-store-field` on `kassiber
ai providers create|update`, `--send-store-field` to undo it, and the
**Advanced** checkbox in the desktop provider form) sends its Chat Completions
requests without the field, and the provider's own retention then applies to
prompts and tool results. The Responses API always sends `store: false`. CLI
agents take no such setting. The choice belongs to the endpoint it was made
for: an update that changes `base_url` without restating it goes back to the
default, as a detection is cleared, and so does the desktop form, which also
puts the format back to auto and drops the last test result when the address
changes ("No-retention exemption reset for the new address."); a test or save
straight after such a change stops so the user can review it.
Instructions become a system message, a round's function calls one assistant
message with `tool_calls`, and each result a `tool` message. Streamed tool
calls are put together strictly by `index`; two indices that share a call id
make the stream malformed, and the turn fails closed before anything runs.
Streamed calls run only after an explicit finish reason other than `length`
or `content_filter`. `stop` counts, since some servers (Ollama, llama.cpp) end
a complete tool-call answer that way and it means the model ended the answer
itself. A stream that sends call fragments and then `[DONE]` without any
finish reason runs none of them and fails the turn (`ai_unavailable`, reason
`no_finish_reason`); a text answer without one still stands, as `stop`. A bare
end of the connection never marks an answer complete: a Chat Completions
stream that ends with neither `[DONE]` nor a finish reason, or a Responses
stream that ends without `response.completed` or `response.incomplete`, fails
the turn (`ai_unavailable`, reason `stream_incomplete`, retryable), so no
partial text is shown or stored as a finished answer. A normal completion needs nonblank text, a refusal or a tool call.
An empty stop or reasoning alone fails with retryable `ai_request_invalid`,
reason `no_answer`. Explicit length and content-filter cutoffs keep their own
finish reasons. If a Chat Completions proxy returns only a final
`message`, Kassiber reads its text or refusal once. Tool calls still require
the streamed call protocol. The connection test reads that as no
answer in this format, so it detects nothing from an endpoint that never
replied. A stream that drops before finishing counts as an unserved format
only if none of its events had that format's shape; once the endpoint has
spoken Responses (or Chat Completions), a drop fails the test as retryable
`stream_incomplete` instead of resending the prompt in the other format and
recording the wrong one.
Reasoning that arrives in the non-standard `reasoning_content` (DeepSeek,
vLLM, llama.cpp) or `reasoning` (OpenRouter, Ollama) fields is shown as
reasoning, never as the answer, and is replayed to the next tool round under
the same field, since DeepSeek refuses a tool round without it. OpenRouter's
`reasoning_details` are merged and replayed whole. A model that refuses
`max_tokens` and names `max_completion_tokens`, as OpenAI's reasoning models
do, gets the request again with the latter.

Neither format sends OpenRouter's app attribution headers (`HTTP-Referer`,
`X-OpenRouter-Title`), which exist to list an app's usage in its public
rankings.

An answer cut off by the token limit or a content filter ends with
`finish_reason` `length` or `content_filter` in both formats (on the Responses
API that is the `response.incomplete` event), and the daemon runs no tool call
from it, whatever the provider: the turn ends there. Under
`response.incomplete` only a function call marked `completed` counts as
finished; one without a `status`, as some endpoints send, may be the one cut
off and is neither kept nor replayed.

Persisted chat history remains a Kassiber/SQLCipher concern and is sent again
as input only when the user resumes a session. This keeps the local-first
storage boundary and also works with providers that implement only stateless
APIs, such as OpenRouter's Responses API.

The implementation keeps those invariants in one client. Prepared tool-loop
context is an explicit typed input and cannot be combined with the legacy
message input accidentally. HTTP transport lives in
[`crates/ai/src/transport`](../../crates/ai/src/transport/mod.rs).
Fixed external CLI locators route through the provider broker, which the
`kassiber` binary itself serves as `kassiber --provider-broker`
([`crates/provider-broker`](../../crates/provider-broker/src/lib.rs),
[plan 23](../plan/23-rust-provider-broker.md)); the backend starts one broker
process per request and supervises that JSONL process through
[`crates/ai/src/broker`](../../crates/ai/src/broker/mod.rs). Nothing extra is
built or installed for it, and no Node.js runtime is involved. Tests point
`KASSIBER_AI_PROVIDER_BROKER` at a fake broker executable, which is then run
without arguments.

## Privacy warning

The read-only `ui.profiles.settings` tool in the reports area reads
the active book's allowed tax choices and can compare a method and
pool. It returns [planning totals](tax-variants.md) without wallet or
row IDs, saved rules, revision history or transaction details. It runs
locally with the existing book scope and never triggers refresh.

Treat AI prompts as sensitive accounting data.

Depending on what you send, prompts may contain:

- wallet labels
- addresses
- transaction notes
- imported document contents
- backend hostnames
- reconciliation context
- accounting or tax annotations

Normal Kassiber `backends ...` and `wallets ...` output is intentionally
narrowed for secret-bearing config values, but that is not a general privacy
guarantee. Do not paste raw credentials, raw private descriptors, Silent
Payments `sp()` / `spscan` scan material, wallet exports, or other sensitive
material into a remote model unless that is acceptable for your threat model.

If in doubt, keep inference local, or restrict the provider's agent access.

### Sharing in desktop chat

Select text in a message and choose **Cite** to attach it at the cursor.
Add an optional comment and press Enter to save it in the draft. Click a
quote to review or edit the comment. Backspace removes the quote as a unit.
**Send** submits the whole draft, including the selected text and comments,
as ordinary message text to the chosen model. This also applies in Approval.
The selection action is available on message text only. Local result cards
and approval previews stay separate.

Open the model picker beside Send and choose one [permission mode](#permission-modes)
in its footer for both data sharing and actions. **Auto** is the default for new desktop chats.
Choose **Approval** for more review or **Full access** to trust the
selected agent with sensitive data and all available actions. Saved Private
settings migrate to Approval.

**Auto** allows the selected unrestricted model to use financial information
from the current book without another prompt. This includes remote models,
LAN servers and CLI agents. They can receive wallet and transaction IDs,
dates, amounts, fees, balances, rates, reports, transfers and journal entries.
Review starts with counts and a book revision. A detailed request can return
individual cases, worklist items, reason codes and supported operations.
Page counts cover that page only.

A text search can reveal which transactions match a note, description or
counterparty and their totals. Ordinary financial rows omit the underlying
free text. The model can also request evidence summaries, document records,
commercial links and source-of-funds details. These can identify people and
payments even after redaction. Select **Approval** to review disclosures.
Transaction reviews skip evidence, graph and privacy lookups by default.
Address ranges, signer details and graph or privacy drill-downs still require
a decision on minimized routes. Provider restrictions, file-only checks and
explicit private requests retain their limits.

**Private** below describes minimized results. It applies in Approval,
with restricted providers, and in Auto for remote endpoints, LAN servers
and CLI agents, subject to the financial fields above. Auto permits
detailed results for a configured loopback local provider or an acknowledged
confidential provider (`tee`). Ollama model IDs ending in `:cloud` or
`-cloud` use the remote sharing rules even with an empty model cache or a
trailing `:latest`. Offline mode blocks chats and connection test prompts
for these models. If a cached model listing identifies an untagged cloud
route, desktop chat also applies the remote rules and blocks it offline.
A local server can still forward requests under other
names. Kassiber does not independently verify enclave attestation.

Private withholds ordinary page context and media and disables native
session reuse. A paused task shares a short list of tool names and
outcomes only when you choose **Keep going**. The model may see readiness
flags, counts, current quarantine reasons, chart counts, table issue
codes and row numbers, import counts, temporary plan references and names
of fields verified or reverted. In Approval and Auto, other details require
permission. Pinned context and a separate local vision reader also require
confirmation. Detailed access can include the current page, attachments
and full results within provider limits.

The assistant can also display results locally. For local totals and
rankings, the model receives a count and display status, plus tie
information for rankings. Where a preview is required, choose **Keep local**
to decline or **Share once** for the displayed set. Expand **Technical
details** to inspect exact fields. The info button on a finished reply
shows its privacy receipt.

Every mode normally sends your messages and conversation text to the
chosen provider. Pasted text and details repeated in an answer can travel
again. A provider can retain them. Start a new chat to leave them behind.
**Send** and Enter submit the draft directly to the selected model, including
after reopening a chat or switching models. Check the model and sharing mode
before sending. Saved chats keep their mode. A follow-up can include earlier
messages and previously withheld attachments under the current permissions.
Use **… → Clear chat** to leave the previous conversation behind.
Previously queued questions stay on hold when the recipient changes.
When page sharing is available, **More actions → Include [page name]**
controls it for the next question. Changing mode alone sends nothing and
holds queued work.
Saving evidence with a file waits for an explicit continuation. In Private,
the continuation reports the outcome, including when you mark evidence
unavailable, without adding case IDs to the message. If you change models while
evidence is pending, **Continue review** and **I don't have this** ask you to
confirm the new recipient. Cancelling leaves the outcome ready to continue later.

When the model asks to analyze the largest withdrawal in Private,
Kassiber can ask to share one result with its ID, timestamp, direction, asset and
exact principal. The wallet name and memo stay out of this preview. An
ordered list of the largest or smallest entries shares the same fields
for each result, the number of matches and whether the first amount is tied.
An identical compact result can be used again in that answer without another
prompt. Resolving the same approved ID can repeat its unchanged identity
fields. A different result needs its own decision. Declining a transaction
result withholds further transaction and transfer details for that answer,
including individual rows in missing-price lists and reports. The same
decision covers unsent rows in the current batch. It cannot retract data
already sent to the model.
If the model requests transaction lists, searches, rankings or transfer
comparisons together in a round of up to eight read calls, compact
results can share one preview. Help lookups can accompany them. The desktop
shows the number of included rows and totals, which can include repeated
entries across lookups. Longer lists scroll within the card, in pages of
up to 50. The date range covers all included rows when their dates are known.
Use **Technical details** for the complete payload. Unrecognized results
show the full payload directly. Browsing pages stays local. **Share all**
applies to the entire preview, including other pages, once.
Separate rounds can still need separate reviews. Changes and network
requests keep their own authorization rules.

For a table it cannot map, the assistant can ask to share just the proposed
column names. Check the list on the card. The first line of some exports
contains personal details, and the automatic checks cannot catch every
case. Declining keeps the names local and stops further table disclosure
requests for that answer. You can still discuss row counts and issue codes.

An observation page requested in Private offers a compact preview with
transaction IDs, dates, types, assets, amounts and fees. It can include
wallet labels when the lookup spans wallets. For transaction lists and
searches, Private replaces the page cursor with a short reference for
that tool and answer. The cursor encodes book identifiers and filters
and stays on this device.
Memos, counterparties and pricing history stay out of this preview. A
separate review read can offer more detail. A count alone returns no IDs.

The model interprets your instructions in any language. Phrases such as
“read only”, “only counts” and “stay offline” do not switch permissions,
isolate the conversation or disable tools. A model can misunderstand an
instruction. Choose **Approval** to review changes and detailed disclosures.
Start a new chat to leave earlier conversation behind. The provider receives
your question even when the book checks run locally.

For a preview of the latest import, the assistant can ask directly for the
effect on this book without listing wallets. The model receives counts
and flags, including whether reviewed work would be lost. To actually
undo an import it needs a separate plan for the exact run.

For transaction counts, the model can request `view=count` without receiving
rows. A summary includes amounts, even for groups of one. In minimized
chat you can review these figures before sharing them. Counts and
overlapping filters can reveal activity in a small book. In Full access a
model can request detailed records directly within provider limits.

In every chat mode, the readiness tool asks the model to choose a view.
`price_count` returns the unpriced count and the current missing-price
reason when available. `summary` includes readiness flags, counts and current
reason codes. The result tells the model which summary it received.
The desktop receipt below the answer indicates when a follow-up model
request included a report or quarantine summary. This is a positive
indicator for those summaries. Other tools, messages and history can also
share information. Both readiness and quarantine checks accept `details`
within the usual sharing limits. Calls that omit a view get a summary.
A price count alone cannot establish report readiness. Chat reads skip
automatic maintenance, so stored journals can be stale.

### Agent access

Each provider has an `agent_access` setting, `full` by default. With full
access and detailed results the assistant can use the full catalog, including custody-gap,
coverage and lineage reads and `ui.custody.review.apply`; review batches
with pairs, dismissals, component revisions, custody-gap actions,
acquisition kinds, shared transaction answers and coarse-price acceptance; chain-analysis
sources, acquisition and dataset tools; chain-analysis results with their
txids, outpoints and labels instead of opaque references; and an attached
file's cell values and name. For a `restricted` provider, the daemon
denies those tools with `agent_access_restricted`,
chain-analysis results are projected, and an attachment is reduced to headers,
counts and the column plan (its import plan likewise drops dates, amounts and
the filename, and a changed-rows refusal keeps its code but not the example
row's id and amounts). Attached images and PDFs are not shown to a restricted
chat provider at all. This restriction also applies on loopback and in
Full access mode.

An [import original](imports.md#import-originals) saved with a transaction
is separate from a file attached to chat. Neither access level gives the
assistant or MCP the desktop's original-file listing, preview, export or
recovery operations. To discuss an export with a provider, explicitly
attach the file to the conversation.

Set it in the provider form (**Restrict what the assistant can use**) or with
`kassiber ai providers create|update --agent-access full|restricted`. The
daemon resolves the stored grant before each turn. A direct
caller without that decision is restricted, and external agents over MCP use
the access mode the user chose for them (see [MCP](mcp.md)). Neither mode sends
descriptors, xpubs, wallet configuration, secrets, local paths or URLs, or
offers raw shell, filesystem or CLI dispatch. The chat's permission mode
determines which available actions require confirmation.

The [private Bitcoin origins panel](private-origins.md) is local even with
full access. Its selections and identity answers have no assistant or MCP
tool. The public Privacy Mirror tool receives none of that session state.

For a shared transaction, a full-access assistant uses `ui.review.cases`
to ask about the difference between the user's inputs and outputs. A
suggested mining fee needs owner confirmation. The assistant can plan
`shared_residual_classification` for explicitly selected transactions with
the same wallet group and answer. Payment and service fee amounts are exact
millisatoshi strings. Each plan shows the split between those amounts and
the mining fee. An `external_loss` settles custody and leaves the tax report
blocked by `non_sale_disposal_kind`. The owner must review the tax
treatment outside Kassiber. The first page
also shows the 100 most recent active answers
for `undo_shared_residual`. Both operations use the existing version-bound
`ui.review.plan` and consented `ui.review.apply` workflow. The stored
outpoint lists stay outside the review artifact. Restricted providers
cannot plan or apply either operation or read the answers.

The first page of `ui.review.cases` also shows a full-access assistant
effective bridges among the 100 most recently resolved gaps. A bridge
can leave discovery while its residual still needs a decision. A positive
`residual_msat` is historical. Check `residual_classification` before
asking the user to account for it. A missing classification or
`suspense_continuation` leaves the balance open. Where a live custody hold
names `gap_ids`, the assistant can inspect each in
`ui.custody.gaps.review_context`.

Exchange API syncs are not tools in either mode: the assistant's wallet sync
treats exchange wallets as sourceless, and the desktop's exchange connection
kinds ([exchange connections in the desktop](exchange-desktop.md)) are
renderer-only, so only the user's own Sync now contacts an exchange.

### Permission modes

The model chooses tools. The daemon checks the actual call, its arguments,
the recipient and the book before releasing data or applying a change.

- `approval` minimizes results on every route and asks about changes and
  network calls. Where offered, allow once, allow for this chat or deny.
  A metadata edit cannot give later edits a standing grant.
- `auto` uses the [recipient rules](#sharing-in-desktop-chat) above. It can
  approve local note and tag edits, creating a saved view, saving a chain
  analysis case, processing journals and simple additive attachment imports.
  These actions must be reversible and local. An unrestricted provider can
  also save ordinary reports in the book without a prompt. Proofs, explicit
  verification, audit packages, transaction confirmations and source-of-funds
  exports need a separate decision for each call. Success or failure of a
  previous export gives no authority for another. A general refresh can also
  use the book's existing report refresh permission as described below.
  With book sharing and an unrestricted provider, Auto can also save
  local analysis files, update classifications and tax fields, and apply
  exact bulk matches. Assistant bulk matching skips conflicts and transfers
  the owner previously unpaired. Individual pairing, strong matches,
  exclusions, rollbacks, custody decisions and settings still need review.
  Auto omits attachment filenames and both attachment labels from evidence
  reads because either label can repeat the filename.
  Auto can read filtered cells from a spreadsheet attached to a question
  and apply up to 50 price or transaction kind overrides together, including
  replacing existing prices. The book checks the input version and records the changes in
  transaction history. Choose Approval to review a batch before it runs. The verified reply shares the operation
  count and status. Check report readiness separately.
- `full_access` authorizes every available tool without approval prompts.
  Choose it only for an agent you trust with sensitive data, changes and
  network calls. It can read address ranges, signers and summaries of
  other books in this workspace. It can also edit account groups, apply
  a custom import or store a private link. This applies to saved chats
  that already use Full access.

For a requested refresh, Auto can run `ui.maintenance.run` locally
(`sync=never`) or under the book's report refresh settings
(`sync=if_enabled`, the default). The latter checks the current book
policy and enabled source classes at execution. With report sync off,
it can still rebuild stale journals and check blockers. It cannot
force a connection. A saved node by itself grants no permission.
Forced refresh (`sync=always`), direct wallet sync and live Lightning
node queries still need a grant. A normal report question does not
trigger maintenance. Approval continues to ask before maintenance.

On minimized routes the model gets a short result for journal processing,
wallet sync or maintenance. It can include counts, readiness, whether sync
ran, cached or skipped status and failures. Wallet names, server errors
and individual rows stay out of these receipts. The app can show a more
detailed local result.

Approval asks before a ranked edit. Auto can apply a reversible note or
tag edit using a single-use reference to a unique local ranking. Other
ranked edits still require review. For a follow-up such as “tag the third
one”, check the selected wallet, date and amount. A previous answer's
ordering cannot establish a current edit target. Kassiber checks the exact
ID and book revision again before writing. Auto with unrestricted book sharing can use custom column, fee and sheet
choices for a ready, warning-free additive attachment import. Changes to
existing records and custom mappings with warnings still require review. In Full access these tools
still validate their selections and plans. Missing facts and ties can
require clarification. A stale plan cannot run in any mode.

The [provider access limit](#agent-access) applies in every mode. A
restricted provider or the daemon option `sharing=private` gets summaries in
Full access. Withheld details stay local without an offer to widen access.
Submitting a draft does not approve any tool calls that require review.

The CLI option `--permission-mode approval|auto|full_access` and daemon
`permission_mode` argument on a new chat default to `approval`.
Changing mode during an answer stops it, holds queued questions and never
releases waiting calls. Already committed changes remain. Send again under
the new mode. See the [daemon protocol](daemon.md) for the legacy control
request. Mode approvals are audited as `mode_auto` or `mode_full_access`.

A reversible tool's successful result carries
`undo: {"tool": <wire name>, "arguments": {...}}`, the call that takes the
change back: unpair a pair, delete a dismissal, revert a metadata or
quarantine edit through `ui_transactions_history_revert`, plan a component's
supersede or undo, plan an import rollback, and so on. A plan-bound inverse
names its plan tool. In Private a note edit or saved view can instead return
a single-use undo reference. Copy the exact arguments within this answer.
Kassiber resolves them locally before checking consent. No hint means nothing to undo (an edit that changed
nothing) or no single call (several components created at once).

Codex, Claude, OpenCode, and GitHub Copilot CLI providers are
supported for convenience, but they are not a local-privacy guarantee. The
broker denies provider-native tools in layers — Claude loads no
user/project/local settings, empties its built-in tool set, disables slash
commands, and accepts only its temporary Kassiber MCP server; OpenCode 1 serves
with `--pure`, while OpenCode 2 receives isolated provider-only configuration.
Both use deny-all permissions plus exact Kassiber MCP allows;
Codex runs a read-only sandbox with network access off; the
[Agent Client Protocol agent](#agent-client-protocol-agents) starts with its
built-in tools removed — and any tool outside the advertised Kassiber catalog
aborts the turn.

Kassiber's own capability-scoped schemas do cross into these providers, through
their native typed-tool protocols: Codex `dynamicTools`, and an ephemeral MCP
server for Claude, OpenCode, and Copilot. Only the schemas and already-redacted results
traverse that bridge, over a unix socket inside a private 0700 directory; the
Kassiber daemon stays the authority for capability selection, argument
validation, consent, execution, and the privacy receipt. Provider-native coding
tools remain disabled throughout. Because these providers route to their own
models, that is the point at which accounting data can leave the device —
choose them deliberately.

Codex exposes no tool-free profile, so a local read there can begin before the
abort lands; with its network disabled that content can only surface through
assistant text on a turn Kassiber is already failing. Kassiber reuses their normal local
authentication/config, telemetry, and model-provider routing. OpenCode 2 reads
provider configuration into RAM; private turns also transfer only the selected
integration's active key credential between authenticated local servers in RAM.
These values never enter Kassiber's database, diagnostics, or renderer. Other
CLI adapters do not read or copy provider credentials. Treat CLI providers as
off-device unless the underlying configuration proves local or confidential
inference.

## Provider setup

Local inference is the recommended default.

Kassiber seeds first-class local provider rows for:

- [Ollama](https://ollama.com/) at `http://localhost:11434/v1`
- [oMLX](https://omlx.ai/) at `http://127.0.0.1:8000/v1`

Ollama remains the default provider for compatibility, but oMLX appears as a
built-in local provider and Settings preset. Run the server (`ollama serve`, or
`omlx start` / the oMLX menu-bar app) and use **Test connection** in Settings
before saving a provider change.

For an HTTP provider, Settings **Test connection** lists its models and sends
one fixed test request to learn which API format answers and whether tools are
accepted (see [Connection test](#connection-test)); for a CLI agent it checks
the binary and its models. It does not run Kassiber's own tools, so an
explicitly started chat remains the final check. Endpoints that speak only Chat
Completions work through the detected or chosen format.

### Setting up the assistant in the desktop

One setup, **Set up the assistant**, chooses how Kassiber reaches a model. It
appears in the Assistant panel while no model is
chosen, in place of the composer. Settings → Assistant → **Add provider**
uses the same form with Cancel and Add or Save in the page footer.
First-run book setup leaves provider configuration to these screens.
Drawing it contacts nothing.

It offers three ways, each a card with its posture badge (Local or Remote),
which opens in place when chosen:

- **On this computer**: Ollama, LM Studio, vLLM, llama.cpp, oMLX, or
  **Other compatible server**. Each local server shows the command that
  starts it the way the assistant needs, to copy; Kassiber never runs it.
  vLLM and llama.cpp refuse tools unless started with a tool parser
  (`--enable-auto-tool-choice --tool-call-parser …`) or `--jinja`. A known
  server keeps its address, name and optional key under **Advanced**; only
  **Other compatible server** shows the address field directly.
- **Through your subscription**: the saved Claude, Codex, GitHub Copilot and
  OpenCode CLI agents as rows, each with **Use** (below), and **CLI proxy**, a
  CLIProxyAPI server serving the subscriptions signed in to it as one API:
  its address, an optional client key, then **Test & discover** (see
  [CLI proxy providers](ai-cli-proxy.md)).
  **Maple** is listed here too, since a Maple plan is a subscription: its
  **Set up** opens the same Maple preset as under **With an API key**, in place.
- **With an API key**: a list, each with its mark: Maple (below), OpenAI
  (`https://api.openai.com/v1`), OpenRouter (`https://openrouter.ai/api/v1`),
  or **Other OpenAI-compatible API**, with the API key field (kept in the
  system keychain).

**Maple** reaches [Maple AI](https://maple.ai)'s models through the Maple app
on this computer: Maple Work's **Settings → API → Local API** (or the older
Maple app's **Local Proxy**) serves `http://127.0.0.1:8080/v1` and forwards
each request over Maple's attested, encrypted transport to its enclave. The
preset is a `tee` provider at that loopback address: prompts leave this
device, so it needs the off-device acknowledgement, offline mode refuses it,
and the Maple API key made on that page is required, on another port too (the
Local API saves no fallback key). It speaks Chat Completions only, so the preset saves that API
format, kept when the port changes. A different port goes under **Advanced**. Maple's ACP agent
(`maple-agent acp`) is not offered as a provider: it runs Maple's own agent
with full shell and file access, outside Kassiber's tool allowlist.

"OpenAI-compatible" covers any server that speaks the OpenAI API; the two
"other" entries differ only in posture: the server on this computer starts
local and follows its address, the hosted API starts remote. A preset fills
the name, base URL, posture and notes, and says in one line what it is for;
none brings a model list. A preset that stands for a provider the book
already has (the seeded Ollama and oMLX rows, or an OpenAI row added earlier)
edits that row instead of adding a second one. **Advanced** also holds the
posture, API format, store choice, notes and a model typed by hand. A new
Maple, OpenAI or OpenRouter provider is not saved without an API key. For a provider
whose prompts leave this device the way says so and what does not leave
(descriptors, xpubs, secrets and wallet files), holds the acknowledgement,
which test and save require, and **Restrict what the assistant can use**,
unticked, which sets the provider's [agent access](#agent-access) to
restricted. After **Test connection** or **Test & discover**, **Add provider**
saves the connection and makes it the default in the Assistant panel.
The default model under **Advanced** is optional. Without one, the composer
uses the first usable model from the checked list when available. Choose
another in the model picker. Settings also allows saving without a test.
Saving a new CLI proxy or changing its address or credentials refreshes its
model list using the saved connection. Editing a saved provider opens
its fields in one column (name, address, key, privacy, model and test).
Restricting access is optional. Off-device providers still require
acknowledgement. The desktop test
`assistant::setup::tests::showing_and_choosing_contacts_no_provider` draws the
setup in every host, opens each way and chooses a preset, and fails on any
request that would reach a provider.

The posture follows the URL one way only. When the form is tested or
saved, a local provider
whose address is not on this device, or a CLI agent, moves to remote with a
note saying why ("This address isn't on this device, so it's treated as
remote."), and the acknowledgement is asked for again before a test or save. On this device means `localhost`, `127.0.0.0/8`
or an IPv6 loopback, read as written like the daemon's own check, so `127.1`
is not loopback. The form never moves a provider to local and never changes a
remote or TEE choice.

To use an OpenRouter key, choose **With an API key** → **OpenRouter**, paste
the key, acknowledge, and press **Test connection**.
OpenRouter lists hundreds of models, so without a default model the test lists
them without sending a test prompt. To check a reply, the format and tools,
enter a default model under **Advanced** and test again. OpenAI works the same way.

**Advanced** holds the API format: **Auto (recommended)**, **Responses API** or
**Chat Completions** (see [Choosing the format](#choosing-the-format)). It is
sent as `api_format` with the test and the saved row, opens on its own when a
provider has a format other than auto, and shows an edited provider's last
detection while the URL is the saved one; CLI agents have no format, so for
them Advanced holds only the posture and notes. It also holds the one explicit way to leave out
`store: false`: an unchecked-by-default box, "Send requests without
Kassiber's no-retention flag", whose hint says the provider's own retention
then applies to prompts and tool results. It is saved as `omit_store_field`,
opens Advanced on its own when saved, and is never ticked by the form. When a
test reports `store_accepted: false`, the form says the endpoint refuses the
flag and that chats with it will fail, and opens Advanced to show the box
without ticking it. After a test the form shows the model that answered, the format
that answered (detected under auto, as set otherwise), and whether tools were
accepted. An endpoint that answered only without tools gets a warning that the
assistant cannot read the book through it. A failed test shows the daemon's
error. Each test belongs to the values it was started with: editing the URL,
key, model or format hides its result, an answer that arrives after such an
edit, or after a newer test started (even for the same values, as on a
double click), is dropped, and only a detection for the
values being saved is saved with the row (`detected_api_format`). A newly
typed API key goes with the test for that one request and is stored only when
the provider is saved. A typed key belongs to the origin (scheme, host and
port) it was typed for: choosing another preset clears it, together with the
format choice, the store choice and the last test result, and moving the
address to another origin clears it with a note ("API key cleared because the
address changed."), checked when the field is left and before every test or
save, so it is never sent to the new origin. A path change on the same origin
keeps it. A saved key follows the same origin rule in the daemon. An off-device test waits for the acknowledgement
checkbox ("Testing sends a short prompt to this provider. Acknowledge that
prompts may leave this device first.") unless the saved provider is already
acknowledged as off-device, and sends `acknowledged: true` once it is ticked.

### Settings → Assistant

The page has three lists built from the same few controls (a switch for
on/off, one dropdown for a choice, plain buttons for actions). The first holds
the **Use the assistant** switch (AI features), the permission mode new chats start
in, whether chats are kept, and deleting saved ones; then come **Models** and
**External agents** (see [MCP](mcp.md)).

Each provider in Models is one row: its brand mark, name, "Default" on the
default, where it runs (on this computer, a subscription app, a remote or
confidential server), its default model, the last check's status and its
on/off switch. Opening the row shows the rest and the actions (**Check**,
**Set as default**, **Edit**, moving the key, **Remove**).
CLI agents sign in through their own CLI, so their rows show a runtime status
instead of key storage: installed version and signed in, not installed,
sign-in needed, or an error, with the broker's sanitized hint (for example
``Run `copilot login` outside Kassiber.``) and when it was checked. HTTP rows
show the base URL with the API format the next chat speaks (the pinned
format, the detected one, or that auto has detected nothing yet), key
storage, and whether the last check reached the endpoint and how many models
it listed. A provider set to `omit_store_field` says in its details that it
sends requests without Kassiber's no-retention flag and that the provider's
own retention applies.

Opening the page contacts no provider. Cards read the daemon's last result
with `cached_only: true`, which never starts a probe, even on a cold cache:
`ai.provider_runtime.status` for a CLI agent, `ai.list_models` for an HTTP
provider. The daemon keeps each provider's last check in the book
(`ai_provider_checks`), so after a restart a row still shows what it found
and when ("checked 3 days ago") instead of "Not checked yet". Only a check the
user started writes it: **Check**, **Check all**, **Set up**, or the picker's
**Check models**. It is read back only while the provider has the base URL it
was made at, and a new key or any edit that clears the discovery cache
deletes it; a later check that fails reports it marked stale. `cached_only`
with `refresh` is refused. `ai.providers.list` also reports each provider's
`last_checked_at` and `set_up`.

The chosen model is one desktop preference, but provider rows belong to each
book. The preference names the row it was made on by its name, kind and
endpoint (base URL or `*-cli://` locator), and a choice holds only on a row
that is still that one. When a book's rows arrive (after a launch, a book
switch or leaving the demo) the choice stays on that book's row of the same
name, kind and endpoint, once it is switched on and acknowledged there, since
the off-device acknowledgement is per book. A row that only shares the
choice's name but runs something else, or at another endpoint (a server named
like the app, an app row named like a server), never takes it. A subscription
app's choice otherwise moves to that book's acknowledged row for the same app
(the same `*-cli://` locator, which uses this computer's own sign-in). Any
other choice does not carry over: the other book's provider is never named
here. The book's own default provider and its default model take over, and a
book without a default (cleared, or its row deleted) starts without a model,
with the assistant showing its setup. A choice saved by an earlier build, which
kept only the row's name, is treated as made on no row: the names Kassiber
gives the apps (`codex`, `codex-cli`, …) still stand for that app, and any
other name falls back to the default. From then on the choice is that book's: a
pick stays while its row is switched on and unchanged, and the default takes
over when the row is switched off, removed, or edited to another kind or
endpoint. It never moves to another row of the same app inside the book. Until
the book's rows are read and the choice is checked against them, the chat
sends nothing; if the rows cannot be read, the composer says so and waits.

The model picker restores these saved checks too, including local HTTP model
lists and CLI runtime inventories. When both kinds exist, the newer check
wins; a newer not-ready runtime clears an older model list. The picker keeps
its checked inventory in memory for the app session and restores it from the
book after a restart, scoped to the provider and checked endpoint. Restoring
uses only `cached_only` reads; it never launches a CLI or contacts a provider.
Fresh discovery still requires an explicit check.

Built-in providers the user has not used yet are folded into a collapsed
**N more providers** line at the end of the list: a built-in row still at its built-in address and name
that is not the default, was never checked, and (off-device) was never
acknowledged. Each row has **Set up**, which switches it on if needed and runs
its check at the endpoint it was pressed for (each row's press waits for its
own row, so pressing several at once checks each), asking for the
acknowledgement first as any check does, and a
remove button that shows on hover or keyboard focus. The group is display only; it never decides whether a provider
may be contacted, and the model picker still lists every enabled provider.
A subscription app (Claude, Codex, GitHub Copilot, OpenCode) whose row the
book no longer has, because it was removed, stays in the group without a
remove button (also when the book has no provider rows left), and in the
assistant's setup: **Set up** or **Use** writes its row again as Kassiber seeds
it, unacknowledged, then checks it at the locator it wrote, asking first; a row
changed meanwhile is not contacted.
A successful check from Settings also fills the assistant's picker, and when
the book has no usable model the chat takes this provider's, as **Use** in the
assistant's setup does, bound to the row as it was checked: a row replaced
meanwhile (another endpoint or kind under the name) does not take it.
Providers the user added are always shown as rows. CLI rows
also show a **Check models** result from the picker: when it is newer than
the last runtime check, the row lists its models (and fast mode where one
offers it) as "Models listed", keeping a ready runtime's version line. A
newer runtime check that is not ready shows no models. Results
belong to the base URL that was checked (for a CLI agent, the runtime its
locator names), in the desktop and in the daemon's discovery cache, so after
the URL is edited the row reads "not checked", or shows the new runtime's
last cached result, until the user checks it again; nothing probes the new
endpoint on its own. A check is bound to the endpoint the user chose: the
desktop sends that `base_url` with `ai.list_models` and the scoped
`ai.provider_runtime.status`, and if the row now names a different one
(edited in Settings or from the CLI while the check waited for the
acknowledgement), the daemon refuses with `ai_provider_changed` instead of
contacting the new endpoint. The desktop keeps the endpoint with a check that
waits (for the acknowledgement, or for a restored row to be listed) and, when
the row it then reads names another one, sends nothing and says the provider
changed. **Use** on a switched-off row and **Set up** keep the row as it was
pressed while it is switched on and listed again, and refuse the same way when
it changed. The acknowledgement is bound the same way: the desktop sends the
endpoint its confirmation named with `ai.providers.acknowledge`, and a row
that names another one by then is refused with `ai_provider_changed` and
stays unacknowledged, so the replacement still needs its own confirmation.
Callers that omit `base_url` check, or acknowledge, whatever the row holds. **Test connection** in the provider form needs no such binding,
since it names the endpoint it tests (see [Connection test](#connection-test)). **Check** asks one provider now:
`ai.provider_runtime.status` scoped with `provider` for a CLI agent, which
starts only that CLI, or the picker's `ai.list_models` refresh for an HTTP
provider, so either check also fills the picker. A CLI check that finds the
agent not installed, signed out, or failing clears the picker's model list
for it, so models and capabilities such as fast mode are no longer offered
from an earlier check. **Check all** does the same
for every enabled provider, one request per provider. Off-device providers
need the acknowledgement first (one confirmation for all of them); if it
cannot be recorded, each of those rows shows why and none of them is
checked, while the other providers still are. Offline
mode refuses them before anything is asked, and the checks are unavailable
while AI features are off. A failed check is reported once rather than
retried, and its error belongs to that book and endpoint like the results
do. A check sends no prompt.

Each row also carries:

- **An enable switch.** A disabled provider is hidden from the model picker
  (a remembered selection on it falls back to the default provider) and is
  never contacted: `ai.chat`, model listing (`ai.list_models` and
  `kassiber ai models`), its runtime check, `ai.test_connection` for that
  saved provider, and the photo/PDF importer refuse it with
  `ai_provider_disabled` before anything is sent, and its **Check** button is
  unavailable. The unscoped `ai.provider_runtime.status` form starts only a
  CLI that has at least one provider row that is enabled and acknowledged
  for off-device use, the same gate as the per-provider check, so a seeded
  or switched-off CLI is never started by it, not even on a cold cache. It
  sends the broker one status request naming just those runtimes, which are
  probed in parallel under the same single 35-second timeout; when none
  qualify it starts nothing. The stored default provider cannot
  be disabled, and a disabled provider cannot become the default. Earlier
  check results stay visible across switch and default-effort edits.
- **A default reasoning effort** (`low`, `medium`, `high`, `xhigh`, `max`, or
  `ultra`; empty means auto; an HTTP provider offers only the first three). It
  seeds a session's effort when that provider
  becomes selected in the desktop or `kassiber chat` starts with it, but only
  an effort the user left open: auto, or one that came from the previous
  provider's default. A level the user picked in the desktop, or
  `--reasoning-effort`, survives provider switches; in the desktop, if the
  new provider's model does not offer it, that provider's default applies,
  else the nearest offered level. The same fallback runs when **Check
  models** later reveals that the selected model does not offer the current
  level, rather than the picker dropping it to auto; a level the model offers
  is left alone. Provider settings belong to a book, so
  opening another book seeds the effort again from that book's provider row,
  even for a provider of the same name, and a level chosen in the previous
  book does not carry over. Until the open book's provider list has loaded
  and seeded the effort (at launch, or briefly after a book switch), the
  composer holds sending and its send button says why, and a prompt sent
  meanwhile, including the regeneration of an edited message, waits in the
  queue, so none goes out with the previous book's effort or with auto in
  place of a default.
  If that list fails to load, sending resumes with auto (or a level the
  user picked in the new book), never the previous book's level.
  The provider still decides whether it honours
  the level, as with a per-turn choice. Over HTTP, `xhigh`, `max`, and
  `ultra` are sent as `high` (see [Reasoning effort over
  HTTP](#reasoning-effort-over-http)).
- **A fast mode note** where one of the provider's models offers fast mode.
  Fast mode has no stored default: it is billed at a higher rate, so it stays
  a per-session choice in the model picker's speed toggle.

If Kassiber itself is running inside a container and Ollama is running on the
host, seed the provider with the Docker host alias instead:

```bash
KASSIBER_DEFAULT_AI_BASE_URL=http://host.docker.internal:11434/v1
```

This only affects first-time provider seeding. For an existing book, update the
`ollama` provider's `base_url` instead.

To make oMLX the default for a brand-new book, set:

```bash
KASSIBER_DEFAULT_AI_PROVIDER=omlx
KASSIBER_DEFAULT_AI_BASE_URL=http://127.0.0.1:8000/v1
```

Per-provider seed overrides are also supported:

```bash
KASSIBER_OMLX_AI_BASE_URL=http://127.0.0.1:8000/v1
KASSIBER_OLLAMA_AI_BASE_URL=http://host.docker.internal:11434/v1
```

Choose a model that supports the required tool or image input contract and
verify it against the intended workflow. The photo/PDF transaction importer
requires a local loopback provider and an installed vision/OCR model. Remote,
TEE, and CLI providers are hard-disabled for that path.

The CLI providers appear automatically through fixed provider locators:

```bash
codex-cli://default
claude-cli://default
opencode-cli://default
copilot-cli://default
```

No Settings row or API-token entry is required. The broker discovers installed
executables, reports `ready`, `missing executable`, or `authentication
required`, and tells the user to run the provider's normal login command
outside Kassiber when necessary. It uses Codex `app-server`, the Claude
executable's `--output-format stream-json` event stream with strict MCP config,
the OpenCode 1 or OpenCode 2 HTTP API against a temporary loopback server, and the
Agent Client Protocol for GitHub Copilot. Only the provider's own CLI has to
be installed.

Claude's sign-in check and chat both exclude user, project and local settings.
A regular `claude auth status` can therefore show a login that Kassiber cannot
use, for example when it depends on an `apiKeyHelper` in a settings file.
Use `claude --setting-sources "" auth status --json` to check a direct login.

OpenCode discovery and chat support the 1.x CLI (tested with 1.18.10) and stable
2.x (tested with 2.2.0). Version 2 uses its current model/provider HTTP endpoints
and a random-password-authenticated loopback server. Its provider settings are
read into RAM from the user's JSON/JSONC configuration; user plugins, MCP
servers, instructions, and project configuration are excluded. Native tools
are denied, and only the advertised `kassiber_<tool>` MCP names are allowed,
with MCP Code Mode disabled. The broker waits for its own MCP handshake and
tool listing before prompting, then allows 250 ms for v2.2's 100 ms debounced
tool-catalog reconciliation. That delay is a compatibility workaround: the
API does not expose a registry-readiness barrier, so severe child-process
event-loop delays can still postpone tool availability.

Every OpenCode 2 turn starts a new native session from the visible transcript,
with Kassiber's system instructions; no native session cursor is resumed or
returned. Ordinary sessions remain in OpenCode's own database. Private turns
use an in-memory database and transfer only the chosen integration's active
key credential into it over authenticated loopback APIs, without sending a
prompt to the persistent database. OAuth-backed private turns are refused:
refreshing a copied OAuth token could invalidate the persistent login.
Ordinary OAuth chats continue to use the native credential store.

All OpenCode 2 process logs are redirected to a preinstalled null-device sink.
Version 2 is refused on Windows, with system-managed configuration that cannot
be isolated, and on prerelease/custom-channel builds whose log destination is
not audited. Unknown future major versions are refused. A failed model-list
command is a check error, not evidence that the user needs to log in. None of
these processes starts merely by opening the picker or restoring cached models.

Codex error notifications with `willRetry: true` leave the turn running so
its own connection retries can complete. Terminal failures report only known
protocol categories (such as authentication, usage limit, model or context)
and bounded HTTP status codes; provider error text and additional details
stay out of the response. `AI_REQUEST_INVALID` alone is the broker's fallback
error code and does not establish that the user's prompt was invalid.

### Agent Client Protocol agents

[ACP](https://agentclientprotocol.com) is JSON-RPC over an agent CLI's stdio.
One generic adapter (`crates/provider-broker/src/acp.rs`) carries the
conversation, permission requests, and the Kassiber MCP server for every agent
in its table, so adding an agent is a table entry rather than a new protocol
client. ACP has no portable way to switch off an agent's own shell, file, and
web tools, and agents run some tools without asking. An agent is therefore
listed only when its CLI can be started with all of them removed and with none
of the user's MCP servers, plugins, hooks, memory, or settings loaded; that
launch is the boundary.

**GitHub Copilot** (`copilot --acp`) is the one agent that meets it today:

- `--available-tools` lists only the advertised `kassiber-<tool>` names, or a
  name that matches nothing, so the model sees no shell, file, web, task, or
  skill tool. Copilot applies that list in ACP mode from 1.0.60 on, so status
  and chat refuse an older CLI, or one whose version cannot be read, before
  starting it. `--disable-builtin-mcps` and `--no-custom-instructions` drop
  GitHub's servers and repository instructions.
- `COPILOT_HOME` points at an empty 0700 directory inside the turn's working
  directory. The user's `mcp-config.json`, plugins, settings (including a
  persisted allow-all), and saved sessions therefore never load. Copilot
  cannot be told not to save the session, so it writes this turn's
  conversation and tool results to a plaintext session file in that
  directory; Kassiber waits for Copilot to exit and deletes the directory when
  the turn ends, but a crash mid-turn leaves it behind. On Linux the turn's
  directory is under `$XDG_RUNTIME_DIR` when that is a tmpfs owned by the user
  and writable by no one else, so the file stays in RAM; otherwise, and on
  macOS and Windows, it is in the disk-backed system temporary directory.
  Sign-in still comes from the system keyring or `COPILOT_GITHUB_TOKEN` /
  `GH_TOKEN`; a login kept only in the user's own Copilot config is not
  found, and status reports a sign-in problem.
- Copilot ignores MCP servers sent in `session/new`, so Kassiber's server goes
  through `--additional-mcp-config`. `COPILOT_ALLOW_ALL` and
  `COPILOT_PROVIDER_API_KEY_COMMAND` (a shell command Copilot would run on
  every request) never reach the CLI; the other bring-your-own-model settings
  are passed by name.
- Because the session lives in that per-turn home, each turn starts a new
  Copilot session from the visible transcript; there is no resume cursor.

Each ACP session also fails closed behind that launch. Kassiber advertises no
client file system or terminal. A tool call or permission request is accepted
only when its title is exactly the agent's form for an advertised Kassiber tool
and it is not an `execute` call, and a later update to that call may not
change it into another tool or into execution; anything else is rejected and
stops the agent. A shell tool's title can be its model-chosen command line, so the title
check is a tripwire rather than the boundary. Selected-data (sensitive context)
requests are refused. Startup notices an agent sends as message text are
dropped. The handshake must finish within 25 seconds so the broker can still
stop the agent before the daemon's 35-second status deadline, and a probe that
overruns is ended with its whole process group.

Agents that speak ACP but are not listed:

- **Gemini CLI** (0.63.0): its system settings file is the only layer that
  outranks user settings, and Gemini ignores one that is not owned by root, so
  Kassiber cannot apply it. User `tools.discoveryCommand` /
  `tools.callCommand` entries would also run regardless of `tools.core`, and
  `~/.gemini/GEMINI.md` memory is sent to the model.
- **Cursor** and **Grok**: neither can remove its built-in tools in ACP mode.

Model and reasoning-effort selection are forwarded through each provider's
native protocol.

**Fast mode** is a faster serving mode billed at a higher rate. Codex models
offer it on Codex 0.151.0 and later (read from the `initialize` user agent)
when their `model/list` entry carries the Fast service tier. A fast turn
resolves the model the thread actually runs (including Kassiber's `default`),
checks that tier on the chat's own app-server connection, and only then sends
the tier id the catalog advertises (usually `priority`, or the legacy `fast`
when an entry lists only `additionalSpeedTiers`) as `serviceTierForTurn`;
every other turn asks for `"default"` explicitly, so a saved
`service_tier = "fast"` in the user's Codex config or an earlier fast turn on a
resumed thread cannot keep billing fast. `serviceTierForTurn` leaves the
thread's saved tier alone, so a Kassiber thread continued in Codex itself never
inherits fast. Older app-servers ignore that field, and their only tier field,
`serviceTier`, would also become the thread's tier, so there fast mode fails
closed: it is not offered, a fast request is declined with the notice below,
and the turn sends `serviceTier: "default"`. App-servers from before the
`"default"` id took `null` for standard speed and reject `"default"` while
deserializing, so a rejected `"default"` is retried once as `null` and ordinary
chat keeps working. Claude offers it on the `opus` alias only, through the
inline `--settings '{"fastMode":true}'`, and only when status reads Claude Code
2.1.205 or later, the first CLI that honours that setting under `-p`; other
aliases accept the setting but ignore it. Every other Claude turn passes
`{"fastMode":false}`, so a resumed native session that an earlier turn ran fast
(or a `default` alias resolving to Opus) does not stay fast once Fast is off.
With fast mode on, Claude Code also checks its availability directly with
`api.anthropic.com`, outside `ANTHROPIC_BASE_URL`; Kassiber turns fast mode on
only for a turn the user sent with Fast on (see
[privacy and security](privacy-and-security.md#external-requests-complete-list)).
When fast mode cannot apply (an
unsupported Codex model or version, or Claude's last reported
`fast_mode_state` before its result being other than `on`, as after a
rate-limit `cooldown` partway through, or missing, as from a CLI older than
fast mode; or Claude's `system`/`notification` that it retried the request at
standard speed after usage credits ran out, which leaves the state `on` and is
recognised by its fixed key or its leading "Fast mode disabled", never
forwarded), the turn continues at
standard speed and the daemon emits an `ai.chat.status` with phase
`fast_mode_unavailable`. The desktop and rendered CLI quietly continue.
The phase stays available in machine provenance and saved history.
The desktop only shows the separate notice for
`reasoning_effort_unavailable` (see [Reasoning effort over
HTTP](#reasoning-effort-over-http)). Copilot and OpenCode have no fast mode.
The [CLI proxy](ai-cli-proxy.md) also offers **Fast** for checked Codex
chat rows on the Responses route. It sends the priority service tier when
requested. Other HTTP connections ignore the internal fast-mode flag.
The picker shows **Standard** and **Fast** only for eligible checked models.
Changing models resets the choice to **Standard**. No provider stores Fast
as a default. The CLI can request it with `kassiber chat --fast`.

Model discovery follows each provider's protocol. Where discovery supplies
aliases, forward those aliases rather than maintaining versioned model IDs in
this document. The provider's configured default applies when no model is sent.
The daemon keeps provider session cursors in memory. Only one turn can resume
a cursor, and only for the same visible transcript. Editing, branching or
starting a concurrent turn opens a fresh native session. After approving
other books, the next answer starts from the visible conversation. Hidden
tool results from the broader read cannot be resumed through a cursor.

## In-app surface

The desktop assistant is a tab of the right panel beside every
authenticated screen, next to an open transaction's details, with a composer
or launcher below the page while it is not in the panel (see
[the desktop reference](desktop.md)). Its provider/model picker is fed by
`ai.providers.list` and `ai.list_models` over the daemon protocol; chat
streams its progress records to the running request so the UI can render
loading status, reasoning (`<think>`), and the answer in real time without
blocking navigation.

Rune renders Markdown as replies stream and when reopening saved chats.
Right-click a web link or in-app link to open it or copy its destination.
Markdown task lists show read-only checkboxes. A checkmark reflects
what the model wrote and has no effect on the book or report readiness.
Copying the list preserves the `[ ]` and `[x]` markers.

The picker uses a provider rail plus a searchable model list. **Check models**
discovers only the selected provider through `ai.list_models`; checking one
native CLI must not refresh global runtime status or start other providers.
Stored configuration and cached models remain visible without discovery.
First use still requires Kassiber's off-device acknowledgement.

Until a model is chosen, the empty chat in either panel size
shows **Set up the assistant** (see
[Setting up the assistant](#setting-up-the-assistant-in-the-desktop)) in place
of the composer. Showing it reads only the provider list and cached check
results. In its subscription way, the coding agents (Claude, Codex, GitHub
Copilot, OpenCode) are rows with **Use**. **Use** switches the agent on if needed and runs the
same check as Settings, after the off-device confirmation and refused in
offline mode; a ready agent becomes the default provider and the chat's
model, and one that is not ready says why in its row (not installed,
sign-in needed with the CLI's hint).

Typing in the picker ranks every provider's already-known models (configured
defaults and earlier check results) at once; it never contacts a provider.
Starred models collect under **Favorites** at the top of the rail. Favorites
are stored with the UI preferences as bare provider/model identifiers, like
the current selection. The picker is keyboard-driven: Mod+Shift+M opens it
from the composer, the arrow keys and Enter pick a row, Mod+1…9 pick the nth
row, Mod+D stars or unstars the highlighted row, and Mod+Shift+Up/Down switch
provider. Keys that confirm an input-method composition never pick or star a
model. The composer shows the provider mark, model name, chosen reasoning
level (none for Auto) and a bolt while fast mode is on. Hover or use a
screen reader for the provider name, full model name and where prompts go.
The Claude CLI picker shows built-in aliases. **Check models** checks
Claude Code's sign-in and version. It cannot confirm which models your
account can use. **Claude default** leaves the choice of model to the installed Claude agent.
Choosing a family such as **Claude Sonnet** passes its alias to Claude,
which resolves the version at runtime. The list shows the full name and
the composer omits the repeated Claude prefix. The destination
below the list follows the highlighted model, including Ollama cloud routes.
Searching hides the provider rail until the search is cleared.

If Claude Code supplies the answer only in its successful final result,
Kassiber displays that text once. A result flagged as an error never
supplies fallback text. An empty result without a tool call reports a
failure. The desktop also labels blank replies in older chats locally.
For failed turns, Kassiber uses Claude's structured error category and
terminal status to distinguish sign-in, access, usage limits, model,
context size and availability errors. It discards the raw failure text.
An explicit Claude retry notice with HTTP 401 or 403 ends the turn before
a timeout can mask the login or access issue. Other CLI retries continue.
The desktop shows the failure once in the conversation. **Details** exposes
the error code. **Switch model** opens the picker. **Retry** is available for
an unanswered question with its original files still present and no tool
activity or recovery receipt. Retrying preserves a separate draft and keeps
queued questions on hold. Changing the recipient still requires review.

- **Reasoning column.** Beside the list, under the selected model's name:
  **Auto** (the default, which sends no level) and only the levels the
  model advertises in its capability data (Kassiber's known levels low through
  ultra, nothing made up). For models without effort levels, a stored
  choice drops back to Auto. Wide pickers show **No effort levels** in
  place of controls. Narrow pickers omit the empty column. A native agent
  whose model is not checked yet lists only Auto and a stored choice,
  with a hint that Check models names
  the rest; Claude and Copilot list their published fixed levels. While an
  answer streams the column is shown locked.
- **Footer.** A **Standard | Fast** toggle, only for a model whose checked
  row offers fast mode, with the higher-rate billing note shown beside it
  while Fast is on, and the chat's permission mode. The lightning bolt next
  to the selected model in the list and composer appears only when Fast is
  on. Hover over a mode icon
  or use the arrow keys to preview its effects. Click or press Enter to
  choose it. Changing the mode there behaves as
  described under [Permission modes](#permission-modes).

Picking a model with reasoning levels keeps the picker open and moves focus to
those levels; picking one without levels closes it. Escape or a click outside
closes it too. ArrowRight at the end of the search text picks a model the
arrow keys highlighted and moves to its levels; when the highlight was left by
the pointer or a provider switch, ArrowRight moves to the selected model's
levels instead and Enter picks the highlighted one. In the column the arrow
keys, Home and End move between levels and choose the one they land on, and
ArrowLeft goes back to the search field; the arrow keys also switch the speed
toggle. Mod+Shift+K opens the picker on the levels, or the search field when
the model takes no effort, and moves there when it is open. Opening the picker or
any of its sections reads only the provider list and cached check results; it
never contacts a provider.

Model rows show both their source namespace and privacy posture.
OpenCode model IDs identify their source provider (`omlx/...`, `ollama/...`,
`opencode/...`). For OpenCode 1, the route is judged by that source provider's
resolved endpoint from `opencode debug config`, reading
`provider.<id>.options.baseURL`. OpenCode 2 uses the selected model's or
provider's `settings.baseURL` from its HTTP API. Only the resulting posture
leaves the broker; the same settings can hold an `apiKey` that is never exposed.
A loopback endpoint (`127.0.0.0/8` matched as a literal IPv4
address, `localhost`, `::1`) is labelled local, because the model cannot leave
the machine. A loopback address that fronts a reverse proxy is the known
limit of this check: it reports local while the proxy may forward inference
off-machine. Everything else stays remote, including LAN addresses and
any provider for which OpenCode reports no endpoint. The posture is proven from
configuration, never guessed from a provider's name.

An HTTP provider's models that cannot run the assistant are hidden by default.
That is a model whose cached listing says it takes no tools
(`supports_tools: false`) or lists output modalities without `text`, and, where
a listing says neither (as OpenAI's never does), only a model whose id carries
a clear non-chat mark: `embed`, `whisper`, `dall-e`, `gpt-image`, `moderation`,
`transcribe` or `realtime` anywhere, or `tts` or `audio` as a separate word
(`tts-1`, `gpt-4o-mini-tts`, `gpt-audio`). A bar under the list counts what is
hidden, including in search results, and offers **Show all models**. The
selected, default and favorite models always stay listed, CLI agents' models
are not filtered, and a provider without a default model starts on its first
usable one. If none of its listed models is usable, nothing is selected and
the picker says so ("No model from this provider can run the assistant."), and
**Show all models** still lets the user pick one deliberately. The filter reads only the cached listing and never asks a
provider.

Provider and model discovery uses a daemon-owned, in-memory last-good cache.
Snapshots include `checked_at`, `stale`, and sanitized `error` metadata, and
concurrent refreshes for the same provider share one probe. Failed refreshes
keep the last successful inventory visible. Opening an AI surface or its model
picker does not contact any provider, including loopback HTTP services and
native CLIs. Refresh requires **Check models** for that provider; testing a
provider in Settings is also an explicit action. Provider configuration changes
invalidate the daemon cache but do not authorize a probe.

Assistant answers, reasoning and restored transcripts render Markdown image
references as inert buttons, with no image or preload resource. Opening an image
requires an explicit click and uses the existing external-browser action; only
absolute HTTP(S) URLs without embedded credentials are accepted. Unsupported
image references remain text. This applies in the native app and the supported
browser development UI, independently of the native Content Security Policy.

Kassiber's HTTP AI client ignores operating-system and environment proxy
settings and rejects redirects outside the configured provider origin. Route a
remote HTTP provider through its explicitly configured base URL. Native CLI
providers retain their own executable transport settings, as described below.

Each broker probe or chat runs from a fresh Kassiber-owned empty temporary
directory that is removed afterward. The daemon gives each broker a temporary
root of its own and holds those working directories there, so it can remove
them once the broker has exited, however it exited. A broker ended with SIGTERM
also stops its provider processes and removes its tool bridge first; a probe
that overruns its deadline gets SIGTERM, then SIGKILL for its whole process
group. Windows starts the broker inside a private Job Object that includes
its descendants. Cancellation terminates the job. A terminal local calculation
checks that the job is empty before reading any inputs and stops if that
cannot be confirmed. The separate tool-free sensitive CLI context remains
disabled on Windows. Provider subprocesses receive only their
own authentication/configuration environment plus the shared network/runtime
minimum; unrelated provider and Kassiber secrets are excluded. Claude gets an
empty built-in tool set, no filesystem setting sources, the file/exec/network
tools named in `--disallowed-tools`, strict MCP config, and an allow-list of
only the advertised `mcp__kassiber__*` names; OpenCode gets a deny-all
permission ruleset with exact allows for the temporary Kassiber MCP tools,
and sharing switched off on every turn (a share uploads the session to a
public link). Kassiber's inline config sets `share: "disabled"` over the
user's, `OPENCODE_DISABLE_SHARE=1` turns the share service off,
`OPENCODE_AUTO_SHARE` never reaches the CLI, and a turn whose effective
config still enables sharing (a managed or organisation layer merged later)
stops before any session is opened. A user `OPENCODE_CONFIG_CONTENT` must be
plain JSON so Kassiber can merge into it. Codex runs read-only and untrusted with network access disabled and
capability-scoped `dynamicTools`. A tool request outside the advertised
Kassiber catalog aborts the turn for Claude, OpenCode, and Copilot;
Codex returns a
failed tool result instead, so its turn continues without the tool. The broker receives no repository, database, attachment, wallet,
browser, terminal, or source-control capability, and no ability to widen its
own catalog. It forwards one tool call to the daemon and waits. The daemon
answers with the result for that step only. A CLI provider can reuse a
call ID without receiving an earlier read or write receipt.

Claude, OpenCode, and Copilot reach Kassiber through a child MCP
process, and the bridge
carrying its calls is a unix socket inside a private 0700 directory removed
with the turn. A loopback TCP port would be reachable by every local process
and would need a shared secret; the only place to hand one to the child is
`argv`, which is world-readable on Linux, so filesystem permissions replace the
secret. Codex needs no child process — its adapter answers `item/tool/call`
in-process and never touches the socket. On Windows the bridge is a named pipe
with an unguessable name in the global pipe namespace rather than a file in the
private directory, so it is protected by the default per-logon pipe security
descriptor, not by directory permissions. In every case the boundary is other
operating-system accounts; a process already running as the desktop user can
reach Kassiber's data by many other routes and is not defended against here.

Prompts, answers, and the tool results that reach these providers also land in
their own plaintext session stores — Codex threads, Claude sessions, OpenCode
sessions — which Kassiber neither encrypts nor prunes. Resuming a chat depends
on those stores, so the accounting context of a turn persists outside
SQLCipher until the provider's own retention removes it, whatever Kassiber's
history setting says. Copilot's store lives in the turn's working directory
and is deleted with it, so only an interrupted turn leaves one behind.
Selected-data turns run Codex, Claude, and OpenCode without session
persistence, and Copilot refuses them.

Incognito turns do the same for those three while keeping their tools. The
daemon turns `persist: false` into the broker option `stateless_session:
true`. The broker starts an ephemeral Codex thread (also with history
persistence off), runs Claude with `--no-session-persistence`, and points
OpenCode's database at memory and its data and state homes at the turn's
directory. Legacy OpenCode selected-data isolation requires the audited 1.18.4
runtime; version 2 uses the isolated configuration described above and refuses
OAuth-backed private turns. If the CLI cannot comply (Codex does not report the thread as
ephemeral, Claude's help lacks the flag, or OpenCode reports a database on
disk), the turn fails before the prompt is sent. On Windows, OpenCode
Incognito turns are refused before OpenCode starts. Keeping OpenCode's log
file off disk needs a file symlink to the null device, which a normal
Windows account cannot create, and OpenCode cannot switch the file off; the
desktop's Incognito tooltip says so on Windows. A stateless turn neither
sends nor returns a provider session cursor. The next turn starts a new
native session from the visible transcript. Copilot is not refused. Its
session file still exists for the turn in the per-turn directory, and the
desktop's Incognito tooltip and `kassiber chat --incognito` say so. HTTP
providers ignore the option: their requests already send `store: false`, over
the Responses API and Chat Completions alike, and the option never reaches
their request body.
Local HTTP providers avoid the provider-side session stores, but Kassiber
cannot control what a local server logs itself, so the tooltip promises only
what Kassiber keeps. See
[privacy and security](privacy-and-security.md#local-storage).

Provider configuration is mirrored in the CLI:

```bash
kassiber ai providers list
printf '%s\n' "$OPENAI_API_KEY" | kassiber ai providers create openai --base-url https://api.openai.com/v1 --acknowledge --api-key-stdin --default-model gpt-4o-mini
printf '%s\n' "$OPENROUTER_API_KEY" | kassiber ai providers create openrouter --base-url https://openrouter.ai/api/v1 --api-format chat-completions --acknowledge --api-key-stdin --default-model openrouter/auto
kassiber ai providers create lmstudio --base-url http://localhost:1234/v1 --default-model local-model
kassiber ai providers test lmstudio
kassiber ai providers create claude-cli --base-url claude-cli://default --acknowledge --default-model default
kassiber ai providers set-default openai
kassiber ai providers update codex --disable
kassiber ai providers update claude --enable --default-effort high
kassiber ai models
kassiber chat "Summarise the last week of imports."
git log --oneline -20 | kassiber chat -
kassiber chat
```

Without `--kind`, `ai providers create` makes a loopback URL `local` and
anything else, CLI agents included, `remote`; `tee` is never inferred, and a
remote provider still needs `--acknowledge` before anything is sent to it. An
update changes the kind only when asked, except that a local provider given a
non-loopback `--base-url` becomes remote; leaving local, either way, needs
`--acknowledge` again, since a local provider's implicit acknowledgement never
covered sending prompts off the device. A remote or TEE provider moved to a
loopback URL stays off-device, because a loopback gateway can still forward
prompts. OpenRouter's main API is Chat Completions (its Responses API is
stateless and newer), hence the pinned format above; with `auto`, the first
chat or `ai providers test` finds a format by itself.

`kassiber chat` is the CLI client for the same daemon-backed assistant used by
the desktop UI — there is exactly one chat surface and one protocol. It starts
a local daemon transport, sends `ai.chat` requests with `tools_enabled=true`,
renders streaming deltas in the terminal, and sends `ai.tool_call.consent`
decisions when mutating tools ask for approval. Pass a prompt positionally or
with `--prompt` for one turn; `kassiber chat -` reads the one-shot prompt from
stdin for pipelines and heredocs. After each rendered turn a dim provenance
footer shows provider/model, the tools that actually ran, and whether journals
were auto-refreshed — the same provenance the desktop Assistant records.
`--fast` asks for the model's fast serving mode where it has one (see above).
`--no-tools` disables the tool loop for a provider-only exchange, and
`--system "..."` replaces the built-in Kassiber system prompt with a raw one
(`system_prompt_kind="raw"`).

Use `--tool-profile` to select the exposed catalog; defaults and scope behavior
are documented under [Tool use](#tool-use).

Use `--timeout SECONDS` for harnesses or local models that need a shorter or
longer wait. It caps daemon startup and provider stream inactivity (default
120 seconds). The value is local transport control only: Kassiber does not put
it in system prompts, user messages, tool schemas, tool results, or transcripts.

Omit the prompt for REPL mode, which has line editing and in-session history
on real terminals, and these commands:

- `/help` — command help; `/exit`, `/quit`, or Ctrl-D leaves.
- `/tools` — the daemon tool catalog with consent classes.
- `/model [id]`, `/provider [name]` — show or switch mid-session; a provider
  switch re-resolves that provider's default model and rolls back on error.
- `/allow <tool>`, `/allowed` — manage which mutating tools are pre-approved
  for this session.
- `/continue` — resume a tool turn paused at its round limit in this chat.
- `/new` — start a fresh conversation without restarting the daemon.

Ctrl-C during a reply cancels that turn cooperatively and keeps the session.
The REPL remembers `/allow` and interactive "[s] session" answers for
the current conversation and recipient. Changing the model or provider
clears those local grants, as does `/new`. If the configured endpoint
or access changes, reselect the provider with `/provider <name>` before
continuing. Explicit launch flags such as `--yes` and `--allow-tool`
apply for the whole invocation.
Allowing a local refresh for the session does not allow network sync.

Output modes cover scripting:

- default rendered text for humans. On a TTY, the model's markdown is
  rendered with ANSI styling — bold, inline code, headers, bullets, fenced
  code, and pipe tables re-drawn as box-aligned tables — while preserving
  token streaming, and successful tool results draw a compact deterministic
  table straight from the daemon envelope, so tabular numbers on screen never
  depend on the model retyping them correctly. `--plain` turns both off.
  With piped stdout, the raw answer text is followed by any local results.
  These may include exact amounts, wallet labels and dates. Progress labels,
  tool announcements, consent UI and the provenance footer go to stderr.
  Interactive tool tables are omitted when redirected.
- `--machine` / `--format json` (one-shot only) emits a single `chat` envelope
  with the final message, `finish_reason`, provenance, and tool-call summary;
- `--stream-json` (one-shot only, mutually exclusive with `--machine`) emits
  the raw daemon stream records — `ai.chat.status`, `ai.chat.delta`,
  `ai.chat.tool_call`, `ai.chat.tool_consent_required`, `ai.chat.tool_result`,
  then the terminal `ai.chat` — as NDJSON, mirroring what the desktop bridge
  streams;
- `--transcript PATH` (any mode, REPL included) appends every daemon request
  and stream record for the session to PATH as NDJSON — a local audit trail
  for debugging model answers and tool behavior. The file is plaintext and
  contains prompts and redacted tool results; treat it like notes, not like
  the encrypted database.

For automation in Approval and Auto, `kassiber chat --yes "..."` approves ordinary changes for
that chat session without prompting. Custody review, sharing an address range or signers,
saving or dissolving an account group, workbook wallet ownership and saving
a private workbook link each require a fresh interactive answer to the
daemon-validated preview. The same applies to proofs, whole-book workbook
verification, audit packages, transaction confirmations, source-of-funds
exports, ranked edits requiring review and
interpreted or repricing imports in [permission modes](#permission-modes).
In Approval and Auto, sharing the book list and summaries needs an interactive
decision for that answer, even with `--yes`. Declining lets the assistant continue with
the current book. Cancelling stops the turn.
Neither `--allow-tool`, `/allow`, nor prior session consent bypasses that
requirement, and non-interactive chat denies these tools. Use the explicit
`review plan/apply` CLI for externally reviewed artifacts. Prefer the narrower
`--allow-tool ui.journals.process` form when a script should approve only one
tool. Machine and `--stream-json` runs never prompt interactively even on a
TTY; there, and without a TTY in rendered mode, unapproved mutating tools are
denied and the denial is fed back to the model as `user_denied`.

If the local database is SQLCipher-encrypted and the CLI cannot unlock it,
`kassiber chat` fails with `passphrase_required` before contacting the model.
Headless scripts should pass the global `--db-passphrase-fd <FD>` flag from a
parent process. The passphrase is consumed by the local daemon only; it is not
embedded in prompts or tool output.

Test the assistant/tool path through the CLI, not only through the desktop GUI:
`crates/ai/tests/chat.rs` pins the chat turn's record order, consent,
cancellation and persistence against a scripted loopback provider, and
`crates/kassiber/tests/black_box/ai_chat.rs` runs whole `ai.chat` streams
through the daemon.

Tool-profile selection is described under [Tool use](#tool-use).
Live backend checks should also be CLI-first, with explicit user-approved
endpoints and a fresh temporary data root.

## Chat history

Chat sessions can persist — inside the SQLite/SQLCipher database, next to the
data the answers were derived from, never as separate plaintext files. The
policy setting `ai_chat_history` has three values, managed via
`kassiber chats config [--history auto|on|off]`:

- `auto` (default) — persist only when the database file is
  SQLCipher-encrypted. A plaintext database stays ephemeral; running
  `kassiber secrets init` is what unlocks history.
- `on` — persist regardless of encryption (an explicit user choice).
- `off` — never persist.

`kassiber chat --incognito` skips persistence for one session regardless of
the setting. History `off` governs Kassiber's own history only: a CLI agent
provider still keeps the conversation in its own session store. Incognito
also asks Codex, Claude, and OpenCode not to save it, and states what GitHub
Copilot still keeps for the turn (see [In-app surface](#in-app-surface)).
`kassiber chat --continue` resumes the most recently updated
session (the stored messages are replayed to the model as context);
`--session <id>` resumes a specific one. In the REPL, `/new` starts a fresh
session. Stored exchanges keep the user prompt, the assistant answer, the
`finish_reason`, and the answer provenance — not full tool result envelopes,
which remain reproducible from the database (use `--transcript` for
full-fidelity capture).

Auto can include `provenance.local_results` containing exact amounts,
wallet labels, filter values and dates in the local book. The desktop
shows these cards separately, and rendered CLI output includes the
figures even when redirected. Machine clients should read this field
alongside the text answer. These results follow the usual chat history
policy. They are never appended to conversation text for the next turn.

Answer provenance includes a UI-only `privacy_receipt`: provider kind,
the resolved model's local/remote classification, screen route, number of advertised schemas and
executed tools, plus outbound event/endpoint/byte counts recorded during that
turn. The receipt is computed after the provider call and is never fed back to
the model. Exact hosts remain available only on the dedicated local Egress
screen; the AI-facing egress tool receives aggregate subsystem counts.

Manage stored sessions with `kassiber chats list`, `chats show <id>`,
`chats delete <id>`, and `chats clear`. Machine chat envelopes and the
terminal `ai.chat` record carry `session_id` (null when nothing persisted).
When history is off, the desktop and CLI keep the existing session ID
for continuation notes without saving the new exchange.

On the wire, persistence is per request: `ai.chat` accepts
`persist: true | false | "auto"` plus `session_id` to append to an existing
session. A session id that is not a saved chat of the open book fails with
`not_found` before the provider is resolved, whether or not the turn is
stored. `persist: false` is Incognito: it also sets `options.stateless_session`
for a CLI provider (see [In-app surface](#in-app-surface)). A request opts in
by sending `persist` true/`"auto"` or a `session_id`; with neither, nothing
persists, so existing clients are unchanged. The stored policy stays
authoritative over every write — `off` never persists and `auto` persists
only on encrypted databases, even for continuations of an existing session.
A branch or edit sends `seed_history: true` until the daemon returns a
saved session ID. The desktop fixes `seed_count` at the number of messages
copied into the branch. A cancelled or Incognito turn can therefore leave
the branch pending without adding its messages to a later saved prefix.
The new session stores that prefix plus `seed_notices`
(`[{index, notices}]`, by `messages` index) for the copied answers that carried
a notice. The daemon accepts only assistant messages before the current prompt
and keeps only recognised notice phases, stores them as those messages'
provenance, and never adds them to the model's messages. When the original
chat was saved, the desktop also sends its local `seed_session_id`. The
daemon copies local results, privacy receipts, restore links and write actions from that chat only within
the same workspace and profile, stopping at the first difference in role
or text. A deleted source leaves the new chat without those saved links.
Neither the source ID nor the recovery fields enter the model's messages.
Session management is exposed as the daemon
kinds `ui.chat.sessions.list`, `ui.chat.sessions.get`,
`ui.chat.sessions.delete`, and `ui.chat.sessions.clear`, profile-scoped like
the rest of the UI surface, plus `ui.chat.history.configure` for reading or
setting the policy (the desktop Settings control). The desktop Assistant
sends `persist: "auto"`, round-trips `session_id`, and surfaces history in
its toolbar; these kinds stay usable while the AI runtime toggle is off,
because seeing and deleting stored history is a privacy control, not an AI
feature. Chat history is intentionally **not** an AI tool:
the model cannot browse or search prior sessions on its own. Only a session
the user explicitly resumes is replayed as normal chat context, so
prompt-injection risk stays scoped to the resumed conversation. Diagnostics
reports and audit packages do not include chat content.

Provider API-key entry supports `--api-key-stdin` and `--api-key-fd FD`. The
legacy `--api-key <value>` form still works as a warning-on-use compatibility
shim, but docs and tests avoid it because argv can land in shell history and
process listings. Desktop Settings uses the narrow `ai.providers.set_api_key`
daemon kind to rotate/re-enter a key and `ai.providers.move_api_key` to move a
stored key between `sqlcipher_inline` and the selected native store. The daemon
rejects `api_key` on `ai.providers.create` and `ai.providers.update`.
`ai.test_connection` accepts a key typed into the form for that one test and
never stores it. A typed key also leaves the saved format and model list
alone. Without one the test can reuse the saved key on the same origin.

Provider envelopes expose only `has_api_key` plus
`secret_ref.{store_id,state}`. `sqlcipher_inline` keeps the key in the
SQLCipher database. Native desktop storage records only non-secret
`ai_provider_secret_refs` metadata and stores the value in macOS Keychain,
Windows user-scope Credential Manager/DPAPI, or Linux Secret Service when
platform policy selects that store. On macOS the policy's default for a new key
is the Keychain only in the signed release, which the app recognises at runtime
by its own Keychain-group entitlement (only a build signed with the Developer
ID provisioning profile carries it, and its Keychain items survive updates
without access prompts); other builds default to `sqlcipher_inline`. Keys
already stored stay where they are; a key whose reference names another
platform's store (a book restored from another machine) is re-entered where a
new key would go. Backup export records only ref metadata for
non-inline AI keys and refuses inconsistent rows where a non-inline ref still
has an inline `api_key`; backup import surfaces a non-fatal
`secret_ref_unavailable` warning so Settings can prompt for re-entry. If a
desktop credential read failed, the next explicit use can retry the read
only when the stored service and account still match this book and provider.
A successful retry restores the reference to `ok`. A provider list or
detail read can also rediscover a missing key by checking existence alone.
It never reads the value. A move into the book commits only after the OS
confirms deletion of the original. If confirmation or the book commit fails,
Kassiber checks whether the key survived and tries to restore the original
in the OS store if needed. If that store remains unavailable, you may need
to re-enter the key. Backend
tokens, descriptors, xpubs, and blinding keys stay SQLCipher-protected. See
[`../plan/10-secret-management.md`](../plan/10-secret-management.md).

Reasoning-capable models surface provider-exposed reasoning summaries or
model-authored thinking text through one of two channels, and both are split
into collapsible reasoning pane(s) above the answer:

- Inline `<think>...</think>` tags inside the content stream — emitted by
  DeepSeek-R1 and QwQ.
- Structured reasoning: Responses reasoning text or summary events, which
  Ollama/oMLX thinking models stream without being asked (Kassiber does not
  request OpenAI's summaries, see [Reasoning effort over
  HTTP](#reasoning-effort-over-http)), and the Chat Completions
  `reasoning_content` or `reasoning` fields.

The daemon separates inline reasoning before saving or streaming the answer.
A partial tag can span chunks within one provider round. The daemon flushes
any unmatched prefix before the next tool call. Desktop and CLI use the
same visible answer for follow-ups.

Each user turn gets its own assistant message. Inside a tool-using turn,
each provider completion round (`waiting_for_model` before the next model
call) opens a fresh reasoning segment, so Ollama/oMLX traces stay
per-round instead of one continuous blob. Models that don't emit either
channel pass through unchanged.

Settings → Assistant exposes a **Test connection** action. It calls the
daemon's `ai.test_connection` kind with the *currently entered* base URL and
API key (or, when editing without changing the API-key field, the saved key)
and reports the model count. It also passes the form's privacy kind (`kind`),
since in [offline mode](privacy-and-security.md#offline-mode) only a provider
marked local may be tested; without it the saved provider's kind applies. For
built-in CLI locators, model discovery and authentication readiness come from
the broker's native runtime probes. For HTTP providers the test also sends the
fixed request described under [Connection test](#connection-test), which spends
a few tokens and detects the API format and whether tools are accepted.
For saved settings it keeps the detected format, or the model list for a
[CLI proxy](ai-cli-proxy.md).

Remote, TEE, and CLI providers require explicit
acknowledgement before chat. The CLI uses
`kassiber ai providers update <name> --acknowledge` (or `--acknowledge` during
`create`), and the desktop Settings form prompts before saving an off-device
provider. Without that acknowledgement, `ai.chat` returns
`ai_remote_ack_required` before sending any prompt content. A provider switched
off with `--disable` (or in Settings) returns `ai_provider_disabled` the same
way.

Streaming is demuxed by `request_id`: the desktop's supervisor keeps one daemon
process and one stdout reader, but routes each JSON envelope to the matching
request. While a chat is streaming, unrelated daemon calls can complete
independently.

Before the first token arrives, `ai.chat` may emit `ai.chat.status` records
with phases such as `reading_credential`, `preparing`, `connecting`, and
`waiting_for_model`. The desktop shows when it is waiting for the OS
credential store. Chat and Settings allow up to 60 seconds for an interactive key operation. If you press
**Stop** while the system dialog is open, it may stay open, but the
cancelled turn will not send the question when the key arrives. These
records are UI progress hints only; model-authored thinking is shown only when
the provider emits inline `<think>` content or structured reasoning-summary
deltas.

Pressing **Stop** in the desktop UI, choosing cancel at a terminal consent
prompt, or interrupting `kassiber chat` sends `ai.chat.cancel` with
`args.target_request_id = <active ai.chat request_id>`. Cancellation is
best-effort and cooperative: Kassiber stops forwarding deltas once the chat
worker returns between provider chunks, then emits the terminal `ai.chat`
envelope with `finish_reason: "cancelled"`. For metered remote providers, any
tokens already generated or in flight may still be billed.

The daemon checks for cancellation when it takes queued tool work. Once
it acknowledges Stop, queued book operations cannot start. A custody
proposal approved before Stop still records its approval and cancelled
execution in the book. Jobs already underway can still be stopped and
cleaned up. Stop does not undo a completed change.

## Tool use

On this branch a fresh [OI Kit](https://github.com/aaif-goose/goose/tree/1e8021b9d08d997240476e260dbf1ffa71e63626/crates/oi-kit-agent)
state machine drives each tool-enabled turn. Its inference runner, catalog
checks, tool operation and round budget run in a separate process. Tools
loaded in one batch first become callable on the next model request.
For HTTP providers using the built-in prompt, OI Kit adds the current
round count to the instructions once half the budget has been used.
The reminder expires with the request. Raw prompts and provider brokers
keep their original instructions.

Kassiber supplies the provider transport, checks permissions and validates
the original calls in order, even when the provider reuses a call ID. The
worker has no provider key, database handle or direct network route.
If a CLI provider broker exits while a tool is running, the turn stops.
Kassiber never starts a replacement broker to replay the prompt. Check the
book before asking again because a write may already have completed.
Each OI Kit tool request refers to one original provider call. The host
checks the reference and appends the approved output under the original
ID. This preserves opaque reasoning items, images and receipts. The agent
records success or failure for each tool. After grouped disclosures, it
also records the sizes of eligible HTTP read results over 1 KiB.
When these exceed 96 KiB, the agent requests omission of the oldest reads
while retaining at least the two most recent rounds. The host replaces
only eligible outputs with a notice to read again if needed. No model
summary or extra provider request is involved. A worker failure ends the turn. There is no
second agent that could replay a completed action. Text-only requests
still stream directly.

### Local calculations

On macOS, Linux and Windows, Assistant and `kassiber chat` can run
`execute_javascript` in a local sandbox during tool-enabled chat with
the built-in prompt. In the live desktop conversation, expand **Work steps**
and select **Local calculation** to inspect the redacted code and result of
a calculation returned to the model. Privacy mode hides these details.
Kassiber omits the underlying read payloads and keeps local-only programs
out of the work log.

In the desktop Assistant, **More actions → Export trace (JSONL)** writes
one record per message. Export before closing the conversation for the most
detail. Restored chats can lack live tool events and approval choices.
The export includes the available tool arguments and results without the
Markdown export's 4,000-character limit. It preserves the limits and
redactions applied before the desktop received them. A user choice records
the button pressed. Check the call status and result to see what ran.
Timeline text offsets count UTF-8 bytes within the message. No reasoning
segments or attachment files are included. Treat the file as sensitive
and review the examples before using them for training.

**Who receives the result depends on the chat's permissions.**

- Arithmetic on values the model supplied or the previous read it already
  received returns a normal tool result. The model can correct a mistake,
  explain the result or continue to a book tool in the same turn.
- **Auto** uses the same financial fields and disclosure previews as direct
  reads. For example, an unrestricted remote provider can calculate with
  wallet names, balances and filtered worksheet cells when sharing this book. In **Full access**, an unrestricted provider can use redacted
  book and worksheet data directly. Both modes can use cached rates.
  **The result can include any of the permitted input values.**
- With Approval, a restricted provider or explicit private sharing, new
  book, worksheet and price inputs produce a local answer that ends the turn.
  Signing-rule analysis, custom charts and document output always finish
  locally. Kassiber closes the connection before collecting these inputs.
  Neither results nor failures from this step return to the provider.
  A local answer and any wallet legend follow the chat history setting.
  Incognito avoids saving them.

The calculation must be the only call in its batch. A mixed batch runs
nothing. Invalid calls and correctable errors use the usual tool round
limit. The model receives fixed guidance without interpreter messages.
A local-only failure after reading inputs ends the turn. Attachment-only
checks do not offer the calculator. Calculations cannot edit the book.
Any follow-up action uses the ordinary book tools and their permissions.

**Local execution does not make chat private.** The provider receives
the conversation and other context allowed by your settings. Even private
sharing can send counts through direct reads. Choose an on-device provider
if counts must stay on the device. Check calculated labels and results
against the source before relying on them.

The model declares its inputs before the program runs. The JavaScript
function receives `reads`, `quotes` and `decimal`. The `reads` array is empty for arithmetic
on known values. When reusing the last read delivered to the model in this
turn (up to 24 KB), `reads[0]` contains the exact text after redaction and
sharing decisions. Programs have no tool callbacks.

For a question such as “How many transaction observations do I have per
wallet on average?”, the model can request up to four local reads together.
It can combine selected wallet, transaction, transfer, loan, rate, journal
and report data. Each read must already be available to the assistant.
The calculation schema lists the eligible read names for the current
request. Loading a new tool area updates that list on the next request.
Kassiber checks the entire list before running the first read. The program
receives the normal redacted book projections in order, with integers as
decimal strings so it can calculate exact amounts using BigInt. It cannot
request more data while it runs. Page limits still apply. Each invocation's
program and input must fit in 256 KiB. No wallet sync or journal refresh runs for
these reads. For new and reused reads, Kassiber checks the active book and
its database revision before calculation and again before showing the answer.
Any intervening database write can cause it to discard the result.

For exact arithmetic on plain decimal strings, `decimal.add(x,y)`,
`decimal.sub(x,y)` and `decimal.mul(x,y)` return decimal strings.
`decimal.div(x,y,places)` rounds ties to even at the requested precision
(0–64 decimal places).

For local transaction list and search summaries, each group also has
`principalMsat`, `feeMsat` and `walletDeltaMsat` as exact integer strings.
These represent 10⁻¹¹ of the group's asset. For BTC, 1,000 msat make one
satoshi. A summary includes excluded observations, and `excluded` counts
them. Each asset and direction has its own row for every requested month,
year or wallet. For net movement, add the signed wallet deltas across
directions for each asset and period or wallet. Outbound deltas already
include fees.

The model writes the calculation. BigInt results are displayed as decimal
text. Nonfinite numeric results and integers outside JavaScript's safe
Number range are rejected, including inside arrays and objects. A program
can still round an intermediate value or return an inaccurate string.
Check the assumptions and use Kassiber's reports for accounting figures.

With full provider agent access and the scoped or full tool profile the
assistant can calculate with signing rules for up to 64 wallets. The
provider connection closes first. The calculation itself needs no approval
in any mode. It grants no permission to share signer details. In
Approval and Auto, a direct request to share those details still asks
and names the provider.
The program receives opaque wallet references, signing thresholds and
wallet-local key slots in `reads[0].wallets`. Names, payment history, descriptors and keys are
excluded from the snapshot. Matching labels cannot establish shared
signers. An unbound book or unsupported policy yields unknown counts.
Check results against the wallet's Signers card. A simulation proves
neither ownership nor recovery.

The desktop shows short comparisons as rows when the calculation returns
one `label | value` pair per line. For signing rules it matches aliases to
the local inventory in order and displays the wallet names. Incomplete
matches, duplicate names, references to key slots and free-form answers
keep the original text and wallet legend. The app never treats the result
as a command or a link.

#### Working with tables and cached prices

For example, attach a CSV and ask “Convert each BTC amount to EUR at its
timestamp using cached prices. Include the price source and time, flag
gaps and save an Excel file.” The rows can be unrelated to your book.
You can also ask for a different calculation, such as grouping expenses
by supplier, or paste a few dates and ask for a comparison in chat.

With full provider agent access and the scoped or full tool profile,
`execute_javascript` can combine these options independently.

- A `book_reads` entry for `ui_chat_files_inspect` takes the attachment
  reference and sheet, for example `{"file":"file-1","sheet":1}`.
  `reads[0].rows` for the first input holds nonempty rows including headings,
  with cells as strings. The read can specify `ranges` alongside `arguments`,
  for example `["B4:D80","F4:F80"]`. Ranges must cover the same rows.
  The program receives only the selected columns in the requested order.
  This lets it work with a table below a summary or omit an unrelated
  formula column without a saved value. Dates can use ISO text. Selected
  formulas must have cached values and never run. Tables can have up to
  64 columns.
  Kassiber rejects unreadable sheets, wallet material, protected links
  and cells that would be clipped or changed by privacy filters. It imports
  no transactions.
- `prices` declares a pair such as `BTC-EUR` and a separate `timestamps`
  function body, for example `return reads[0].rows.slice(1).map(r => r[0])`.
  The first sandbox returns ISO timestamps with explicit UTC
  offsets. Kassiber reads the active book's [price cache](price-history.md)
  without downloading data. The main program receives `quotes` in input
  order, including duplicates. Each has a status, rate, observation time
  (`timestamp`), source and granularity. Only `ok` has a usable decimal rate.
  `missing`, `stale` and `precision_unavailable` have a null rate. The last
  means a recent quote has only a legacy numeric value without an exact
  decimal. Each program and its inputs, including quotes when supplied,
  must fit in 256 KiB.
- `document` requests one CSV, XLSX or PDF. The program returns a table
  with headings and at least one data row, up to 32 columns (8 for PDF),
  512 bytes per cell and 256 KiB per invocation. Excel cells use literal text
  to preserve precision. CSV cells that could run as formulas are escaped.
  Signing-rule calculations cannot request prices or a document.
- For independent row conversions from one attached sheet to a document,
  the model can set `row_wise: true`. Kassiber splits the input by size,
  repeats the heading for each batch and joins the results in batch order.
  If the input or generated table exceeds the per-call size limit, Kassiber
  retries with fewer rows. Every batch must return the same heading and
  one result per input row.
  Price lookups need one timestamp per data row. A failed batch, changed
  book or cancelled calculation stops the export before saving. Totals,
  sorting and other whole-table operations run in one invocation.

The input and output tables each have a 24 MiB working budget that counts
text, rows and cells. PDF output also reserves space for layout. Batching
stops starting new work after two minutes. These limits depend on the
contents and format of the table.

Kassiber instructs the model to request a document only when you ask for
one. The host cannot verify that you asked. Full access and Auto with
unrestricted book sharing save the resulting table directly. Approval
asks before saving. Separate provider reads still follow the usual sharing rules.
An encrypted book keeps the resulting CSV, XLSX or PDF in **Assistant → Files**.
An unencrypted book writes a plaintext export to its reports folder. Both
destinations persist even in Incognito. Click the analysis link to preview it.

**Keep in this book** saves a copy of a selected live chat upload in the
encrypted book. These copies survive clearing chat history. Delete them
separately in Files. A later conversation can use a copy when you attach it
to the draft. Browsing alone grants the model no access. Files has no
general filesystem or shell access and does not change import evidence.
See [working copy storage](database-compatibility.md#assistant-working-copies)
before opening the same project in an older version.
An assistant analysis never completes a tax report or changes readiness.

### Tool-enabled turns

External agents reach this catalog through `kassiber mcp serve`, within the
grant the user chose for them (`read`, `operator`, or `accounting_decisions`,
classified by the operator broker's registry; never admin) and their access
mode. Reads stay read-only and local at every grant; mutating tools run
through the same executor and plan checks as here, with the MCP host's tool
approval as the consent. Chat-only tools (attachments, handoff cards, visuals,
cross-book views) are not exposed. The grants, read maintenance, annotations,
audit, and book pinning are documented in [MCP](mcp.md).

The desktop assistant and `kassiber chat` opt into a bounded tool loop with
`ai.chat` top-level args:

```json
{
  "tools_enabled": true,
  "tool_loop_max_iterations": 24,
  "system_prompt_kind": "kassiber"
}
```

The default is 24 model rounds, or 48 when the chat has attachments or the
question selects review or source-of-funds tools. An explicit limit overrides
this default (1–100). A calculation on the final round displays its result
locally when no model round remains to explain it. If an ordinary calculation
needs correction on that round, the turn ends at its round limit so the user
can continue. Local-only calculations still report their errors directly.
When a turn runs out of rounds, **Keep going** sends a
follow-up in the interface language using only files already sent to the
chat. The draft keeps its text, files and page selection. Reopening a saved
chat restores the action even if the last answer was empty. The daemon
keeps a bounded list of tool names and outcome codes in memory for the same
book, saved or temporary chat ID and exact conversation history.
If two turns have identical visible histories in that chat but different
tool outcomes, the daemon omits the ambiguous note.
In Private the desktop requests the note with **Keep going** and the
interactive CLI requests it with `/continue`. Typing “Keep going” in the CLI
sends an ordinary message.
The note contains neither arguments nor results and grants no permissions.
Attachment-only checks skip it.
After a restart the assistant relies on the visible conversation and the book.

The timeline counts completed tool steps while the assistant works.
Stop cancels pending work. A completed change still needs an undo.
For HTTP providers, when tracked read results exceed 96 KiB, Kassiber
can replace older large transaction, review and file inspection results
with a notice to read again if needed. It keeps the last two rounds,
call IDs, errors and write receipts. This bounds replay of selected
reads only. Native agents manage their own context. A request for a
known but unavailable tool can suggest a loadable area. The model
chooses whether to load it and what to call next. Tool schemas describe
the available operations. Kassiber enforces disclosure, consent and
accounting checks independently of the model's choice of steps.
Import and review plans use single-use references. Only the matching
apply tool can redeem one in a later round of the same answer.

Tool control stays top-level; generation options still live under `options`.
When enabled, Kassiber prepends a compact Kassiber skill-aware system prompt,
sends the function definitions in the provider's format (flat Responses
functions, or nested Chat Completions functions), emits `ai.chat.tool_call`,
`ai.chat.tool_consent_required`, and
`ai.chat.tool_result` stream records as needed, feeds tool results back as
typed `function_call_output` Items with matching `call_id` values (`tool`
messages with `tool_call_id` over Chat Completions), and finishes with the
normal terminal `ai.chat` envelope. The provider's output is replayed between
tool rounds so its reasoning is kept where the endpoint allows (see
[Stateless requests](#stateless-requests)).

A failed call also gets a `trace_id`, on its `ai.chat.tool_result` record and
in the model's copy of the result. Planned auto-reads get one too. The same id
names the call's structured record in the daemon's log ring, next to the
turn's `request_id` (see [AI tool failures](logging.md#ai-tool-failures)). The
record keeps the tool, its argument key paths, the error code, the hint and
redacted details. It never keeps the prompt or an argument value.

Ordinary conversation starts without speculative book reads. The model
chooses whether and how to inspect the book. Explicit table checks and
pinned item requests can prepare the requested local evidence first.
Chat reads never run automatic journal maintenance or wallet sync.
Current quarantine reasons come from the same book's
grouped quarantine review, checked against the journal snapshot. In Private
an unknown reason contributes to `other`. A stale count describes the
previous run and cannot establish why current entries would be quarantined.

Detailed access can include typed page context. In Private the page
stays local unless you explicitly pin an item and approve the disclosure.
With detailed access, when the desktop sends
`read_pinned_entity: true` with a `screen_context` whose entity the daemon kept
(a `transaction` of the open book, or a `custody_gap` the open book's gap
search finds; a gap is checked only for such a request, because the check is a
gap search, so a gap named without the flag stays in the context as before), the router runs that
item's own review read first: `ui.transactions.review_context` or
`ui.custody.gaps.review_context`, both local, read-only and non-egressing,
through the same advertised-tool gate as every other auto-read, and streamed to
the UI as an ordinary tool card. Its entry gets most of the message budget
(`PINNED_CONTEXT_ENTRY_MAX_CHARS`, 16,000 of 24,000 characters); an oversized
packet drops its largest review sections first (never the row, next actions,
local reference or safety note) and names them in `omitted_sections`, so the
model can read one with the tool's own flags. The flag is opt-in: a request
without it, a request that is not for Kassiber's own system prompt, or a pin the
daemon unbound because the item is not in the open book reads exactly as before.
The desktop sends it only when that item is the turn's context, not when a page
request or evidence continuation brings its own, and not after the user removed
the item from the tray.

Other clients may enable maintenance when requesting report data. This
includes direct desktop reads and MCP calls with appropriate grants.
A chat report read leaves the stored journals alone. Treat stale
quarantine counts as historical and check for source failures even if a
later report has no current blockers.

`ui_journals_verify` is a read tool over the [reproducibility check](replay-bundle.md):
it recomputes the journals in a private in-memory copy and returns statuses,
the inventory verdict and issue counts without individual balances, counts
per table, wallet and year, and each listed difference as its table,
change kind and changed column names (`journal_verify_for_ai`): no cell values,
amounts, row keys, transaction ids, labels or refusal messages. Lists and the
wallet and year count maps are capped at 50 entries (the largest counts, keys
cut to 64 characters, at most 20 column names per difference); the rest is
summarized as `by_wallet_omitted` / `by_year_omitted` with its entry and row
counts, and a cut table or difference list as `tables_omitted` /
`differences_omitted` with `truncated` set. When the check fails before producing a report, the assistant gets the
error code and a fixed message, never the error text, which can quote book
values. It does not refresh journals first, since a stale book is one of
the answers it gives, and it is not an automatic context read. Replay bundle
export is not an assistant tool: it needs the user's confirmation and a
passphrase the assistant must never see.

The model can request `ui.transactions.search`. With detailed access,
matching notes,
descriptions, counterparties, tags and values may be included in the
provider context. In chat the model must choose a search field. It can select
`description`, `counterparty`, `note` or `any`. A description search excludes
matches found only in notes. A missing field returns a validation error
before the lookup. The model still decides which field you meant. Choose Approval to review
the details that leave the device.

External agents can use `transactions list --view count` or `--view summary`
to keep matching rows out of tool output. Both cover all matches without
a cursor. Summary separates assets and directions and can group by wallet,
month or year with `--group-by`. Filter with `--kind` or `--description`.
All words in the latter must match the stored description. A note alone
cannot match. For quarantine checks, `journals quarantine groups --counts-only`
returns whole-book counts and known current reason codes. Omit `--group-id`,
`--cursor` and `--limit`. Stale counts describe the previous run.
External agents choose which command to run and control what they send on.

Change-audit reads require an explicit previous-answer timestamp. Without a
baseline, `ui.audit.changes_since_last_answer` returns
`status: "baseline_required"` rather than claiming that nothing changed.
When a baseline is provided, the answer includes transaction metadata edit
events alongside transaction, wallet, journal, quarantine, and rate changes.
Bounded edit-history reads are available only through the safe
`ui.transactions.history` and `ui.activity.history` daemon tools; the assistant
does not get raw SQLite or CLI access.

The in-app prompt is a digest, not a full Agent Skill dump. It teaches the model the local-first accounting
role, the normal workflow order, the journal reprocessing rule, and the
boundary between read-only information and mutating actions. It also carries
one hard figure rule: when an overview's `fiat.completeness.costBasisComplete`
is false, the model must call cost basis and unrealized/realized gains
incomplete and name the blockers, never state them as exact (see
[the daemon overview contract](daemon.md)). For `bookedBasisOnly`, the
dashboard visual flags `booked_basis_excludes_unconfirmed`. Its figures
cover booked holdings while the observed balance may include unconfirmed
payments. Another crypto asset's basis
that covers only part of its quantity (`otherAssets[].basisComplete` false)
reaches the model as `partialCostBasis`, with `costBasis` null, so it cannot
be read as the full basis. Its evidence rules answer failure
modes seen in a real repair session: name only ids a tool returned in the
chat, take totals from tools rather than summing sampled pages, check value
against the wallets' own rows or `ui.transactions.verify` instead of the
component being audited, mark outside facts recalled from memory as
unverified, read counter `definitions` before reconciling counts, follow an
error's `remediation`, and use `ui.review.plan` for what-if questions. The assistant is
skill-aware, but it is not shell-powered or CLI-powered: there is no raw command
execution, raw filesystem access, arbitrary daemon dispatch, or generic
Kassiber CLI tool.

Clients should upsert tool cards by turn and `call_id`. Each call in a turn has
its own local ID, including when a provider repeats an ID. The daemon
keeps the original ID for provider replies. Clients must answer the ID
on the consent card. When a decision is needed,
the daemon emits an initial
`ai.chat.tool_call` with `needs_consent: true`, followed by
`ai.chat.tool_consent_required`. If the user approves the call, the daemon emits
another `ai.chat.tool_call` for the same `call_id` with `needs_consent: false`
before `ai.chat.tool_result`; that second record marks the approved call as
running and must not create a duplicate card. Every `ai.chat.tool_call`
carries `approval`: `required` (asked, or approved by a click), `auto` or
`full_access` (approved by the chat's permission mode), `session` (an earlier allow for
this chat) or `not_needed` (no consent applies). `ai.chat.tool_consent_required`
also carries `reversible`, `egresses` and `can_allow_session`, so the card can
say "can't be undone" or "contacts the network" and hide the chat-wide allow
for once-only tools. Wait for this event before answering, including when
checking whether an earlier grant covers a network call.
Terminal local signing-rule reads emit `not_needed` and an empty argument
object. They never emit a consent request. Tool arguments, labels and
call IDs cannot select that permission for an ordinary signer disclosure.
Cancellation while announcing approval stops dispatch. A private result
on the last allowed round has no further provider request, so the daemon
skips the disclosure prompt. Once a request times out or is cancelled, the
desktop shows its outcome in the work history. Expand that step to inspect
the tool name and, when sensitive details are visible, its arguments. If
the turn ends there, the collapsed history shows why it stopped. Completed
steps open directly to their details. Failures stay visible outside the
collapsed history. Privacy mode hides the arguments, results and error
text in these details while keeping the status visible. A late
acknowledgement cannot turn a failed or interrupted action into an approval.

When a tool requests the book list or book-set overview in Approval or Auto,
the desktop names the provider and offers **Include all books** or
**Current book only**. When sensitive details
are visible, the card lists the books in this set from the desktop's local
snapshot. The choice lasts for the current answer. A timeout keeps the
assistant in the current book.

Pending approvals appear in the work log. The card shows what will happen
and flags network access and changes that cannot be undone. For a standard
refresh, the title states which sources and journals may be updated.
**Technical details** shows the command and arguments. Requests with a
specific wallet or additional options keep the full preview. For review
and plan-bound actions the card shows the recomputed plan or proposal,
including any tax impact by year. **More** offers **Stop the answer** and,
where the daemon permits it, **Allow for this chat**. Review and plan-bound approvals stay
disabled until the daemon's preview is current. A new approval opens the
assistant panel once; if the panel is closed again, a notice under the page
keeps it one click away. A call that ran without a prompt carries a badge
naming the mode or chat allowance that approved it, and a result that names an
`undo` says the change can be undone by asking the assistant.

Three common changes show as the app's own card instead of raw arguments:
linking two transactions as a transfer (`ui.transfers.pair`), no longer
suggesting a link (`ui.transfers.dismiss`) and editing a transaction
(`ui.transactions.metadata.update`). The card names the transactions as the
open book has them (read with `ui.transactions.resolve`, a local read), the
kind and tax treatment of a link or each field an edit sets with its current
value, and the assistant's reason; **Apply** and **Decline** are the same
consent answer as **Approve** and **Decline**. App-defined values (review
status, the Austrian tax classification, the recorded kind) read in the
interface's language; `at_regime` and `at_category` are one tax-classification
row. Arguments outside the tool's schema keep the generic row, and so does any
edit the card cannot state field by field: one that sets a pricing field (the
core replaces the whole pricing group and clears the fields omitted), half a tax
classification, or a value the app has no label for. None of the three is
plan-bound: the daemon validates and computes when the approved call runs. Once
applied, the card says **Applied with the assistant**, keeps the permission-mode
badge when the change ran without asking, and every completed change makes the
cards read their transactions again, so a later card shows current values. When a result's `undo` names a book mutation
the desktop may send itself (its `ALLOWED_DAEMON_KINDS`, such as
`ui.transfers.unpair`, `ui.transfers.dismissals.delete` or
`ui.transactions.history.revert`), that card, or the generic tool card, offers
**Undo**: the desktop sends the hinted kind with the hint's arguments and the
open book's `expected_scope`, as the user's own action, shows the outcome and
re-reads the screen. Undo state belongs to the card (its message and call id, as
providers may reuse a call id across turns), and nothing is undone into another
book than the conversation's. A hint that names a plan tool (component, custody gap and
import rollback inverses), carries its own `expected_scope`, or names a kind
outside the allowlist gets no button; the assistant can still take it back.

An explicit agent `status` read on an open project can include
`upgrade_restore_points`. This advisory list gives times, encryption,
capture and recorded versions, reason, scope and presence flags for
attachments and configuration. It excludes paths, IDs, hashes, names,
contents and credentials. It grants no ability to open, restore or delete
copies. Guide the owner through [recovery](privacy-and-security.md#upgrade-restore-points).
If the live database is unavailable, the owner can still inspect the
local recovery metadata offline.

A saved answer keeps an ordered list of successful mutating tool calls,
including repeats, even if a later step fails. This also applies to
unencrypted projects with history enabled. On encrypted projects the answer
also keeps the local snapshot ID. **Review restore point** opens the
pre-write snapshot for this turn. The list counts calls, not changed rows. Transaction edit references open that event in History
for a field or event revert, even when it predates the latest 25 edits.
If the edit is unavailable, History says so. Review links never replay stored arguments. Other
changes use the live card or their normal review plan. If a conversation
has several points, its latest such answer also links to the first recorded
one. A deleted or expired point cannot be used. When a provider fails after
a successful write, the failed answer retains its recovery link and follows
the usual history policy. A process interruption can leave a point only in
**Settings → Data & storage**.

**Restore replaces the whole project**, including manual changes and other
books since capture. Chats and MCP calls share five points per project.
If cleanup fails, one extra copy can remain until the next successful
rotation. See [retention, passwords and recovery](privacy-and-security.md#automatic-ai-restore-points).

Two review decisions get the same treatment. Resolving a held transaction
(`ui.journals.quarantine.resolve`) names the transaction (the group's root when
the call names a `root:` group), why it is held when the review page knows the
reason, the decision (leave it out of the books, or the reviewed price or value
in the book's currency) and what that means for reports; a call that skips
reprocessing says reports stay out of date. Applied, it adds what the result
measured: whether the transaction cleared, how many waiting rows were released,
and any newly held. Its Undo is `ui.transactions.history.revert`. A custody-gap
decision (`ui.custody.review.apply`) names the gap as the custody page reads it
(`ui.custody.gaps.review_context`, a local read: wallets, dates, the amount that
left and the unexplained rest), the decision in the custody page's words and
its effect on the books. When the conversation holds the
`ui.custody.review.plan` result for the same gap, action, classification and
input version, the card shows that plan's exact amounts and filed-report
warning; the apply still runs only that plan and fails closed when the book
moved on. `ui.custody.review.plan` itself is a read and asks nothing. Its
inverse is a reopen plan, so the applied card has no Undo button. A resolution
the core would refuse (both or neither target, a price with an exclusion, rate
and value together, a non-decimal price) and a classification outside the
custody page's options keep the generic row.

Each desktop chat sends its [permission mode](#permission-modes) with every
`ai.chat`. Settings → Assistant → **New chats start in** controls the default.
The model picker's footer always shows the current mode. When it differs
from the default, a shortcut also appears beside the model, with just the
mode icon in a narrow composer. A saved chat remembers its mode by session ID.

Scoped HTTP chats start with a common catalog and can request specialist
tools with `load_tools`. Native agents receive a fixed catalog. The core
profile limits the initial selection to common tools. The full profile
skips capability scoping. Omitted `tool_profile` defaults to `full` at the daemon and
in `kassiber chat`. Profile selection limits
exposure and context size, not the validation or consent required to execute a
tool. The exact schema count depends on staged files and provider access. CLI agents get
the catalog through the broker's 0600 manifest file or Codex's JSON-RPC, well under the
2 MB tool-bridge message cap.

The desktop sends `tool_profile` with every turn: the provider's tool set
from Settings → Assistant, **All tools** (`full`), **Focused** (`scoped`)
or **Minimal** (`core`), kept with the UI preferences by provider name.
HTTP providers start with **Focused**. Common transaction, transfer and
table questions start with a small set of relevant tools and can load
other areas. Native CLI providers start with **All tools** because their
catalog is fixed for the turn. An existing explicit choice takes precedence.
The tool set follows the provider. The chat's permission mode governs both
sharing and actions within that tool set.

Small local models are the reason `scoped` and `core` exist: every schema
together is about 36k tokens, more than many local context windows. Instead,
the Kassiber system prompt ends with a static area index (`tool_area_index`,
about 300 tokens), one line per area, so the model knows what exists without
the schemas. The index is identical on every turn, which keeps provider prompt
caches valid. A capability question such as "what can you do?" is answered from
that index and no longer advertises the full catalog.

When routing missed an area, an HTTP provider's model can call `load_tools`
with up to four area names. The daemon adds those schemas, under the same
`tool_profile`, turn and on-device restrictions, to both the advertised set
(which authorizes calls and feeds the privacy receipt) and the next round's
tool list. CLI agents behind the broker fix their catalog when a turn starts
and abort on unknown tools, so they never get `load_tools`; their next
question is routed again. `full` has nothing to load.

### Transaction questions and ranked edits

The [observation views](daemon.md#transaction-observations) answer filtered
counts, totals and ranking questions without paging through display rows.
For AI and MCP, sorting a list or search by amount selects individual
observations. `ui.transactions.extremes` uses that same principal ordering.
Specify an asset. Comparing numeric BTC and ETH quantities does not give a
fiat ranking. The largest-payment visual and `flow=payments` exclude
transfers and swaps. They require current journals. If the journals are
stale, process them first or request raw observations without that filter.

In chat, a single ranked lookup with `limit=1` and a direction of ranking
binds a subsequent edit to that unique result. A tie requires the user
to choose. The assistant can offer up to three tied choices and indicates
when there are more. Sharing the choices does not authorize an edit.
If you pick a date in the next message, the assistant can repeat the ranking
for that day. Verify the date and filters. The model interprets your words.
Ordinary date searches can select several independent edits.
In Auto, a unique local result can provide an opaque edit reference
for one use in this answer. For a reversible note or tag change made
through that reference, check the wallet and date shown with the result.
A direct ID following a ranking still requires confirmation. Approval
shows the selected row and proposed change. Full access skips the prompt.
When the edit is bound to a ranked result, Kassiber checks the version,
selection and tie again under the write lock. It refuses a changed target.
The local receipt checks the saved fields. Private can report verified
field names without sharing the full edited transaction.

Chat uses `fiatValue` and `fiatCurrency` together for the signed recorded
value. An unavailable value is `null`. For grouped entries, `amountRole`
identifies what the displayed amount measures. A transfer may display
only the fee, even when it moved a large principal. Read `pair.outAmountSat`
and `pair.inAmountSat` with their respective assets for the two legs.
Looking up a paired transaction by its exact internal ID returns that leg's
signed principal (`amountRole: principal`) and its own fee separately.
An external transaction ID keeps the grouped amount.
Overview results distinguish a missing quote, incomplete basis and
booked-only basis. Without a current quote, market value and unrealized
gains are `null`. Current journals can still supply cost basis and realized
year-to-date gains. The quote time belongs to `marketRate`.

The core supplies the tax figures.

- `ui.reports.capital_gains` takes `tax_year`, `asset`, and `limit` (default
  50, at most 200). Use the official `kennzahlRows[].amountEurCents` for
  Austrian form fields. Rounding and tax-free entries can make the year's
  overall gain and the category breakdown differ from the filing figure.
  The result includes the year's totals, the Austrian Kennzahl rows,
  and the newest disposal and income rows. Each row carries its transaction id,
  asset, exact msat, Austrian category, and Kennzahl. The rows are journal
  entries, not acquisition lots: Austrian Neubestand uses one moving-average
  pool, and the payload says so. Its `breakdown` sums the year by Austrian
  field (with tax-free Altbestand and tax-neutral swaps beside them) or, for a
  generic book, by holding period and income; the desktop's transaction id
  lists for those groups are dropped. With `asset`, the totals, breakdown and
  rows cover that asset while the Kennzahl rows stay book-wide. Book-wide
  reads also include the selected year's `countryFigures` for DE, US, CH,
  IE, GB, ES and JP. This is a fixed selection of annual amounts and form
  metadata without holdings, wallet names or transaction IDs. Asset filters
  omit it. Only use amounts with status `ok` and check report readiness.
  The UK figures carry `provisional: true` while a purchase could still
  change the matches. Journal event reads likewise drop the explanation
  references that open the desktop's calculation view.
- For an Austrian EUR book, `ui.reports.tax_summary` adds `indicative_tax` for
  the requested year, or the latest year. It is 27.5% of KZ 172 + KZ 174 −
  KZ 176 as reported, from `crates/reports/src/tax_estimate.rs`, and is zero when
  that base is negative. Outstanding report blockers, including a failed
  refresh earlier in this answer, withhold the figure
  (`status: "withheld"`, `estimated_tax_eur_cents: null`). A year before 2022
  has no crypto Kennzahlen: `status: "not_applicable"` with no rate, basis or
  base, and a note that a Steuerberater states that year. 2022 is estimated
  whole, as if the taxpayer opted for the new rules from January (§ 124b
  Z 384 lit. c EStG), and its notes say so. KZ 801 Altbestand
  speculation is listed as an amount and never estimated, because it is taxed
  at the progressive rate. The notes say the figure covers this book only and
  does not deduct KESt an Austrian provider withheld. The desktop's own tax
  summary read skips this check. The Reports screen reads the same core figure
  as `indicativeTax` from `ui.reports.capital_gains`, computed without the
  blocker check. Reports marks it Provisional only for stale journals,
  quarantines, custody gaps, missing prices, and rows in no field, fewer causes
  than withhold it here, so the assistant's projection of that read drops it.

The authoritative tool names, schemas, effects, and daemon mappings live in
[`TOOL_CATALOG`](../../crates/ai/src/catalog.rs) (embedded from
`crates/ai/src/data/catalog.json`), with capability selection in
`select_tool_capabilities` in [`crates/ai/src/select.rs`](../../crates/ai/src/select.rs). These are distinct from
CLI `commands describe` and the renderer allowlist. Do not reconstruct a tool
schema or assume that a daemon kind is available to the model.

Desktop chat builds an ephemeral `screen_context` from a positive registry of
canonical routes and capability packs. It contains only a route and,
when available, a typed entity id, bounded filters, explicit capability
hints, or page `metrics`. Sensitive keys and oversized filters are rejected.
`metrics` are bare counts the page is showing, keyed by the allowlist
`SCREEN_CONTEXT_METRIC_DEFINITIONS` in
[`crates/ai/src/chat/args.rs`](../../crates/ai/src/chat/args.rs); the daemon rejects other
names and non-count values. Metrics travel with the `metrics_scope` the page's
snapshot was computed on (workspace, profile, journal input version, whether
reviewed pairs were counted as one item, and the id of the one wallet the
page's wallet filter selects; never a descriptor, xpub or wallet
configuration). The metric definitions the model reads say how pairs were
counted, and counts made under another journal state are dropped. The Transactions list, its dashboard, the
review-queue counts and this binding resolve the wallet filter through one
function, `resolve_ui_wallet_filter`: a filter matching several wallets, by id
or label in any combination, is ambiguous, so the page counts all of them and
sends no metrics scope. When the chat starts, the daemon drops the metrics
unless that scope still matches the active book and its current input version
and the wallet id still resolves to that wallet alone. The model sees the
wallet as the id and label `ui.wallets.list` already exposes (`null` for every
wallet), never the binding ids; the whole context, label included, goes through
the same secret, path and URL redaction as AI tool results. The model gets each metric's definition and is
told the counts are what the screen showed, not a tool result: a mismatch with
a tool read may come from scope (period, wallet), definition, or a screen that
is older than the read, and the model names a cause only when the tool results
show it. The desktop publishes no metrics while the Transactions dashboard
still shows placeholder data kept from a previous query, such as the previous
book's snapshot right after a book switch. The Transactions
Review queue card, its `quick=review_queue` filter, and `ui.workspace.health`
`review_queue` share one status definition there and count the same items
through `transaction_review_queue_counts`: while journals are current, the two
legs of a reviewed transfer or swap are one item, which takes its most urgent
leg's status; with stale journals each leg counts separately, and health's
`review_queue` says which (`pairs_grouped` and its `scope` text). A status the
user set wins over the chain, so "pending" means marked pending or, with no
status set, no confirmation timestamp; it is not a quarantine. The rule is
`transaction_status_sql` in the core, which the CLI's status filters use too,
and each Transactions row carries its result as `queueStatus`: for a reviewed
pair, the most urgent status of its legs inside the page's wallet and date
filter, the same population the counts use (`_review_queue_legs_sql`). The
list's status filter and its Review queue and Failed import filters select on
that status, and the transaction detail, the overview's rows and its chart
events show it. The CLI's `transactions list` lists legs, so its status filter
stays per leg. The desktop
shows that value but never saves it: the edit form changes the authored
`reviewStatus`, and a save sends `review_status` only when the user changed
it.
The context is
inserted as untrusted navigation state immediately before the current user
turn; it never grants filesystem access and is not a replacement for a typed
read tool. When detailed access includes the current page, the assistant's
**More actions** menu shows a checked **Include [page name]** option.
Clear it to omit the route, filters, counts and chart selection from the
next question. A pinned or open item then travels as its typed entity and
capability packs alone. With no item, the turn carries no `screen_context`.
If a question from a page waits for a model, the menu refers to the page
where the question originated.

The composer shows removable cards for specific items and chart selections.
`tray::build` in `crates/kassiber-desktop/src/assistant/tray.rs` builds
them from the same typed state as the request.
In order it lists the item (a transaction, or a custody gap from its review on
the Transfers page, pinned with "Ask about this" for the following turns until
the user removes it; with nothing pinned, the transaction open in the detail
panel on any page, else the custody gap under review once its review packet
has named it in the open book; the user can remove that open item until another
one opens, and removing it also stops the page's address from naming it), the Transactions chart selection (as the
bounded filters `chart_flows`, `chart_segment` and `chart_bucket`, removable
until the selection changes). The item adds its
typed entity and capability pack to the page's route and filters; a pinned
item is also read for the model each turn (see the pinned read above). Card
labels name the item by date and kind and stay on the device; the item's
identity travels only as that typed entity, never interpolated into the prompt
text, and nothing is sent before the user presses Send. The
transaction panel's Assistant surface pins the transaction on screen the same
way as "Ask about this" without replacing the user's draft. A question queued
while an answer streams, or held until the open book's provider settings have
seeded the reasoning effort, keeps the item and chart selection the cards showed
when it was submitted and the page it was asked on (route, capability hints, and counts
with the book state they were counted on, which the daemon still checks);
navigating, or pinning or clearing another item, before it runs does not
retarget it.

Everything the assistant sends belongs to a book, and one rule binds it
(`crates/kassiber-desktop/src/assistant/chat.rs`). A stamp is the book's
workspace and profile ids. It is captured at the user's action that creates
the content, before anything it waits for: the submit for a typed question or held edit (and for the open
transaction the tray shows with it), the click for a pin, a
page's handoff or a reopened chat, the click before the picker for an
attached file. A page's handoff takes the book of the page's scope boundary
(the book its data came from) when it has one, otherwise the open book. The
stamp travels with the content, and a request is sent with its content's
stamp, never the one current when it is sent. When the open book's ids are
not known yet, the action is refused with a notice, and nothing is stamped
later. Page handoffs capture it before they wait for anything (a graph
projection, a preview); a handoff cannot be sent without a stamp. Creating a
book opens it without a new daemon session, so the ids are compared, not a
session. Every send checks the stamp, so nothing from a book the user left
(by a switch or by creating a book) is sent, and the daemon refuses a request whose `expected_scope` names a
book that is no longer open. Nothing made in one book is
sent in another: a queued question or edit is not sent, its pin is dropped
and its text goes back to the composer (once: a prompt already there as a
whole entry, not merely inside the user's own text, is not added again); a
queued
or parked handoff is dropped with its text, because a page wrote that text
from the old book's data (transactions, recipes, grants, snapshot ids). A
parked handoff is cleared from the composer on the switch, and the send path
rejects one that races it. A notice says what happened. A page's own
request to the assistant (the quarantine fix, Source of Funds, chain analysis,
PSBT and dataset handoffs) runs with the screen context of the page that made
it, captured when it is made. It ignores the pin and clears it unless a
separate draft still needs it. Made before a model is chosen, it waits in the
composer or, if a draft is already there, on hold above it. Its context
survives the user's own edits of its text
and is dropped when the draft is cleared or any text is put in its place (Ask
about this, a starter question or suggestion on any composer, a recalled or
rewound prompt) or the book changes. An evidence continuation likewise uses its own
request's context for that turn but leaves the pin for the user's next
question, since it continues the same conversation. As a second check, when the chat starts the daemon drops a `transaction` entity
whose id or txid is not a transaction of the active book, so the model is never
told about an item from another book.

Only schemas advertised for that turn may be requested by the provider. The
explicitly requested local checks remain bounded and read-only.
The daemon validates tool
arguments against the catalog again at execution time, including required
fields, types, enums, numeric and exclusive bounds, string lengths, patterns,
item counts, and `additionalProperties`; provider output cannot
smuggle a hidden network or mutation argument into a narrower tool.

Read tools return bounded, redacted projections. The following boundaries
matter across tool additions:

- Only the dedicated `ui.wallets.addresses` read shares indexed receive or
  change addresses from the active book's local Bitcoin checkpoint. It needs
  full agent access. Approval and Auto ask you to check the wallet, branch,
  start and count (1–20) on every call. The provider can link each address to the
  wallet, observed output and unspent coin counts, and `balance_msat`.
  Unobserved addresses may already have been used. This read never reserves
  an address, starts a sync or exports a file.
- `ui.transactions.signatures` and `ui.wallets.signers` share saved
  [signature checks](daemon.md#signature-checks) under the same rules: full
  agent access and a prompt for each call in Approval and Auto. The provider gets the names the
  user gave a wallet's keys, the required signature count, total key count
  and which keys signed each checked payment. Saved checks can include
  payment references, source, time and counts. For a transaction the
  provider can also see whether different sets of keys signed it and
  whether the version in the book is still unchecked.
  A key without a name is told apart by its `number`, its
  place on the wallet's **Signers** card. Fingerprints, the policy hash and
  the `wtxid` are left out. A payment without a check is not evidence of a
  missing signature. Only the user can run a check or name a key.
- UTXO/privacy projections omit addresses, scripts, derivation details, wallet
  material and backend endpoints. Privacy Mirror and chain analysis share the
  same snapshot and opaque provider references; use `ui.chain_analysis.ai_context`
  for handoffs. Dataset import requires a validated source/recipe/hash-bound
  preview, full agent access and once-only consent. See
  [chain analysis](local-chain-analysis.md) and [Privacy Mirror](privacy-mirror.md).
- Chat starts in the active book. The first request for `ui.profiles.snapshot`
  or `ui.workspace.overview.snapshot` pauses in Approval and Auto. Full
  access grants the read automatically. The grant covers
  both reads for this answer in the original workspace. Declining keeps the
  answer in the active book. Prompt text never grants access. The assistant's
  `status` omits database-wide counts. Use `ui.workspace.health` for the
  active book. Keep each book's tax, lot and fiat figures separate.
- Report tools return processed journal facts. Rates remain local unless live
  access is enabled; a rate rebuild can complete while journal processing fails,
  and must report those outcomes separately. [Tax and journals](tax.md) owns
  report semantics and readiness.
- `ui.audit.changes_since_last_answer` counts journal entries rewritten since
  the supplied time. A no-op journal rebuild preserves entry creation times
  and contributes no entry change; counts for other rewritten tables, such as
  quarantines, still apply. `latest.journals_processed_at` identifies the
  rebuild. Stable entry ids and storage comparisons add no fields or authority
  to AI projections.
- Transaction review combines independently degradable evidence sections.
  Attachment lists omit paths and URL targets, merchant reads omit raw provider
  payloads/document bytes, and egress summaries omit destination identities and
  request contents. [Source-of-funds review](source-of-funds-review.md) owns the
  provenance workflow; evidence never acquires custody or tax authority.
- Transfer suggestions do not write decisions. Ownership intent remains
  necessary for Bitcoin rail changes; an external payment is not a self-transfer.
  `ownership_graph` candidates require individual review and cannot enter bulk
  or rule pairing. A bounded review packet may omit competing rows: use
  `conflict_set_id` and the full cluster before approving a choice. Candidate
  evidence retains contradictions and exact declared amounts so a `strong`
  result is explainable. [Swap matching](../../crates/ai/skill_references/swap-matching.md)
  owns the review procedure and filter semantics.
- Loan open locks use explicit links and matching assets. For linked locks,
  `group_remaining_msat` is the same group total on each row. Count it once
  per loan and asset. A difference cannot establish liquidation. Bounded
  lists must disclose full counts and truncation.

`ui.workspace.health` summarizes the active books set and book
(`workspace`/`profile` internally), wallet and transaction counts,
journal freshness, quarantine count,
and report-readiness hints from the current database. `ui.next_actions` returns structured
recommendations such as create a wallet, sync/import, process journals, review
quarantine, or run reports. It only advises; it does not execute those actions.

Counters carry their meaning. `ui.workspace.health`, `ui.review.badges`,
`ui.journals.quarantine` (in `summary`) and `ui.journals.quarantine.groups`
include `definitions`, one sentence per counter, so the model can say why the
review badge, the review queue and the quarantine total differ instead of
guessing.

Journal-derived figures that are stale reach the model as an explicit state,
never as zeros. After the read's own journal refresh (or on an MCP read, which
never refreshes), `ui.journals.transfers.list`, `ui.reports.capital_gains`,
`ui.journals.events.list` and `ui.journals.snapshot` replace their figures
with `null` plus `status: "unavailable"`, a `reason` (`journals_stale` or
`journals_never_processed`) and a `remediation` naming `ui.journals.process`;
the overview nulls its basis, unrealized and realized figures when its
completeness is `stale`. Quarantine reads keep the last processing's rows
with `projection.status: "stale"`, or are unavailable if journals never ran.
The desktop pages show their own stale state and are unchanged; this lives in
`_project_stale_journal_figures_for_ai`.

Quarantine can be read and acted on by root cause. In chat, request
`view=details` for the detailed result described here.
`ui.journals.quarantine.groups` returns whole-book counts and per-asset msat
totals by reason and by root group (a root transaction plus every downstream
row, such as `custody_basis_barrier`, that waits on it), largest first; with a
`group_id` (`root:`, `unrooted:` or `reason:`) it pages that group's members
in a stable order behind a cursor bound to the journal state, which fails with
`quarantine_cursor_stale` once the quarantine changed.
`ui.journals.quarantine.resolve` accepts a `root:` `group_id` instead of a
transaction and acts on that root. After its reprocess it reports
`dependents_cleared` (count and up to 50 ids of rows that waited on the root
and are no longer held) and a `quarantine_delta` that also lists rows that
cleared outside the group or newly appeared; without a reprocess the effect is
`not_measured`, not zero. The CLI has the same reads and effect
(`journals quarantine groups`, `journals quarantine resolve ... --group-id
--reprocess`).

`ui.transactions.verify` (CLI `transactions verify`) checks one transaction
against the raw graph stored with it, locally and without addresses: inputs
minus outputs against the recorded fee, and every wallet of the book owning an
input or output against its imported row's wallet delta, and the reverse. It
returns `ok`, `mismatch`, `partial` or `unverifiable` (no stored graph) with
expected and recorded msat, and per input/output `owned`, the wallet and a
`keychain` of `receive`, `change` or `unknown` taken from the owning wallet's
derivation branch. Ownership comes from the book's local index, so an
unmatched output is "not matched", never "external".

`read_skill_reference` is a virtual tool. `read_skill_reference("index")`
returns a compact routing document derived from the Kassiber skill concepts and
points the model to deeper allowlisted references. The deeper references are
restricted to packaged files under `crates/ai/skill_references/`:
`command-templates`,
`journal-processing`, `metadata`, `onboarding`, `reports`,
`secrets-and-backup`, `swap-matching`, `troubleshooting`, `verification`, and
`wallets-backends`.

The [permission mode](#permission-modes) governs authorization for writes,
network requests, managed document inspection and cross-book reads.
Catalog metadata determines the execution path. Reviewed same-asset
pairing can express one-to-many or many-to-one ownership hops; cross-asset and
layer-transition links remain one-to-one on that pairing surface.

Natural-language pairing ("pair the Phoenix payment with the Liquid receipt") is
supported on the `core` tool profile through `ui_transfers_pair`, with
`ui_transfers_unpair` as its undo (the pair result's `undo` names that call).
`ui_transfers_bulk_pair` is excluded so a single consent can never sweep a whole
review queue. Every reversible tool on the `core` profile keeps its inverse
there too, including `ui_transactions_history_revert` for quarantine
resolutions.

`ui_transfers_dismiss` is on the `core` profile too, behind per-call consent.
`ui_transfers_dismissals_delete` (`transfers dismissals delete --id ...` or
`--tx-out/--tx-in`) undoes one and invalidates journals, and a review batch can
carry the same undo as `undismiss_pair`. A quarantined row held because its
automatic pairing was undone carries a `restore_pairing` action with the
`dismissal_id` to pass (see [custody resolution](custody-resolution.md#why-a-transaction-is-quarantined)).
A dismissal can be read back:
`ui_transfers_dismissals_list` (`transfers dismissals list`) returns each
dismissed pair with both legs' full ids, wallet, direction, amount and
`expires_at` (null means never). `ui_transfers_suggest` and
`ui_transfers_review_context` return profile-wide `exclusions`, counted before
filters: `excluded_by_active_pair` and `excluded_already_journaled` count legs,
`excluded_by_dismissal` counts pairs. Zero candidates is therefore never
silent.
A full-access provider can also propose a bounded dismissal (1 to 3650 days)
inside a review batch, where the consent preview shows it and the receipt
records it.

The desktop's pair list (`ui.transfers.list` with `priced`) carries `unlinked_msat` on each leg (how
much of that transaction's principal no active pair allocates) and
`shares_legs` on each pair (whether its transactions may take a further pair:
only same-asset manual, coinjoin or whirlpool pairs at carrying value). They
describe pair coverage only: an uncovered amount is not a sale, a fee or
income, and what the journals do with it is read from the quarantine. Each leg
also has a `fiat_value` at its own transaction's price and each pair a
`swap_fee_fiat_value` at the sending price (null when unpriced). The
desktop's custody lineage read asks for `priced`, which adds each row's fiat
value and the sending transaction's network fee (covering the whole
transaction rather than one edge) at that price; the assistant's lineage tool
does not pass it and reads the rows without them.

The assistant's skill references do not say this yet.

For historical questions the agent can use the optional
[`timeline` read](daemon.md#filtered-transaction-timeline) on `ui.transactions.list`.
It can count activity and documented gaps over the filtered book, then inspect
specific wallet periods. An idle period provides no evidence of missing
history. A zero gap count cannot establish report readiness.

For purchase, sale and swap costs use `ui_transfers_list` with
`{"economics":true}`. The [local analysis](daemon.md#transfer-pairs-and-exchange-economics)
returns event pages and annual summaries from the active book. The Assistant
can request `limit`, `offset` and the zero-based `annual_index` of a group
to inspect, but cannot change the book, enable `priced`
or request unlinked pairs through this tool. Default context reads still
request the ordinary pairs. This mode uses the existing local read grant and
does no sync or journal processing.

Compare execution and effective rates with the available market rate.
Identify estimates explicitly. Missing prices stay unknown. A premium or
discount alone cannot establish a fee, acquisition basis or realized gain.
Use each event's `route_index` to read possible sequences from this page's
`routes`. Follow step IDs in `next` for splits and merges. Preserve open
ends and truncation. These steps can include events outside the current
filter. Never count them again or infer ownership. Use the journal and tax
tools for booked results.

Treat `wallet_path` as a possible missing wallet. The read shows the known
endpoints and the amounts along up to three locally observed Bitcoin spends.
Report competing explanations and incomplete searches. Compare `snapshot`
on every economics page and annual drilldown. It covers `input_version`,
`wallet_search.graph_revision`, journal publication and the benchmark quotes
used by the comparison. On mismatch discard the page, restart at offset zero
without an annual filter and reselect the group. Never infer the
number of wallets, ownership, a transfer or a fee from the path.

Three properties of `ui_transfers_pair` are documented on the tool because the
model would otherwise have to guess them, and each guess is a real error class:

- `policy` decides tax treatment (`carrying-value` carries basis across the move
  and realizes nothing; `taxable` realizes a disposal). Both values now carry an
  explanation and the model is told to take the candidate's `default_policy` and
  state which one it used rather than inferring.
- `out_amount` is a decimal **BTC** string — the only non-msat amount in the AI
  surface, next to `out_amount_msat` fields the model has just read. The
  parameter doc carries an explicit unit warning.
- unlike `ui_transfers_bulk_pair`, which refuses any candidate with
  `conflict_size > 1`, this tool *will* pair one member of a conflict cluster and
  thereby consume both legs, making the competing candidates unauthorable. The
  description requires the model to check `conflict_size`, list the competing
  candidates, and let the user choose. Blocking it outright would break the
  desktop flow, where the human resolves the cluster by choosing; disclosure at
  the consent surface is the remaining gap.

The custody-component resolver handles 1:N, N:1, N:M, multi-hop, and
missing-wallet histories atomically. `ui_transfers_components_plan` and
`_apply` take the same `action` as the CLI: `create`, `revise` (a new revision
of a lineage, which may reuse the old anchors and with `activate: true`
supersedes the active revision atomically), `supersede`, `undo`, and
`activate`. Apply re-plans against the current book and fails closed when the
input version moved. A revision spec from the model is validated against the
create contract, and a conversion cannot activate or attest its own review.
These are authored component mutations, not generic AI pairing shortcuts.
An activating plan names every planned component the quantity compiler would
refuse in `compile_failures` (rule code, ids and msat amounts), or says
`compile_check_incomplete` when the check could not run, and a held row's
`evidence.compile_failure` in `ui.journals.quarantine` says why an applied
one failed, so the model fixes the named rule instead of retrying variants
(see [custody resolution](custody-resolution.md#why-a-transaction-is-quarantined)).
A review or custody plan/apply failure the domain did not code reaches the
model as `review_operation_failed` with a hint, not as a bare `tool_error`.

`ui_review_plan` is the what-if path and the batch path. It applies up to 50
typed operations to an in-memory copy of the book and never persists, so it
needs no write approval. Chat keeps the exact artifact and revision locally
and returns `apply_with` for one use in a later round of this answer.
`ui_review_apply` applies the batch atomically after the usual permission
check. Request `include_effects` for a what-if comparison. In Private the
figures require disclosure review. The artifact's `before`/`after` carry per-year realized gain/loss,
income and, for Austrian EUR books, Kennzahlen and the core's indicative tax
(withheld while report blockers remain), and `delta` lists the years that
change. The model answers "what does this change do to my taxes?" from that,
not from its own arithmetic. With full agent access a batch may also create
pairs, dismiss candidates, revise/undo/activate/supersede components, run
custody-gap actions, declare acquisition kinds and accept coarse prices; a
restricted provider keeps prices, exclusions, unpairs and component creation. Conversion components
stay drafts for the owner in either mode. Operation shapes and the tax fields
are in [custody resolution](custody-resolution.md#resolve-with-the-cli-or-chat).

While an answer is running, the next message waits above the composer. Edit,
remove or reorder queued messages there. **Send now** stops the current answer
and starts the chosen message after the daemon finishes saving the stopped
turn. Stop alone lets the next queued message run. Editing a queued message
restores its files, original page selection, chart filters and pinned item.
Edit waits for uploads to finish. A draft with attachments stays separate
even before you type. Sending a PDF or image without a message starts
a read-only check, including any newly attached tables. Only the new
files are available. The chat model gets file IDs and types. Approval
and Auto ask before using the separate local reader and again before
sharing its detailed result. Full access can send the extracted rows
and summary directly to an unrestricted model. The original stays local.
Editing a queued check or retrying a failed send restores the files
with an empty message. Sending again without typing keeps the check read-only.
A later explicit Send can include the original when the selected sharing
mode allows it.

Click a live XLSX attachment to [preview it beside chat](desktop.md).
**Ask about selection** adds a reference to the current file, sheet number
and cell range. It leaves the draft unsent. The range does not restrict
which cells the attachment tools can read. The usual file permissions apply.

With only CSV, TSV, XLSX or XLSM files attached,
pressing Send without a message checks the newly attached tables locally
and asks the model to explain the result. All modes withhold filenames and
sample cell values for this check. If a mapping is unclear, the model can
request filtered column names. Approval and Auto ask before sharing them.
Full access can share them directly. Check the selected model and mode before sending a typed follow-up that
could share more file details. The only
tool available during the initial check is the table analyzer. It can test a proposed column mapping on the
file. No rows are imported. Follow up to resolve ambiguous fees or request
a reviewed import. The generic ledger
check cannot confirm that a dedicated exchange importer supports the file.
The check can identify up to 25 issues per table by original one-based row
number, including the header and blank rows in the numbering. A truncation
flag means there may be more. An outbound fee warning asks whether the
amount already includes the fee. Confirm that convention before importing.
For a custom map, check any omitted column numbers against the file, especially
units, fees and descriptions. The importer refuses a possible omitted unit
when the amount would otherwise default to BTC. A mapping that passes can
still select the wrong column. See [mapping an export](imports.md#mapping-the-columns-yourself---column-map).
After a successful attachment import the receipt includes the wallet's
actual transaction count, including existing rows.
Page requests, chart follow-ups and edits to posted messages leave the
composer's unsent files in place. A chart follow-up uses the current page
selection and leaves a separate draft's selection intact.
If delivery fails before the daemon starts the turn, the question returns
to the composer. If a different draft is there, the unsent question and its
files appear separately above it. Switching from a draft to edit a page
request also keeps the draft separate. Branching or editing a posted message
puts waiting questions on hold. Opening a saved chat in the same book also
holds the current draft and its ready files, cancels unfinished uploads and
leaves previously sent files behind. These drafts require **Send now** or editing
and resubmitting. They never run automatically in the new conversation.
While a saved report is open or a PDF or table is in the draft, new questions omit
the background page, its chart and any incidentally open item. Explicit
pins remain visible. A pending page request or edited queued question
keeps its original context. Sent files leave the composer. Use **More actions → Attachments**
to exclude a file from future questions. Its card stays on the original message.

A chat holds up to eight files. Pick them with **+**, drop them on the
assistant or use **Add to chat** on a saved document tab. The desktop reads each file and sends it to the
daemon as bytes in chunks of at most 512 KiB through
`ui.chat.attachments.upload`, up to 25 MiB per file, so no path leaves the app. Each
returns an opaque token. The daemon holds uploads in memory, including
files reattached from Files. The supported formats are CSV, TSV, XLSX, XLSM, PDF, PNG,
JPEG, WebP and GIF. The composer shows each file as a card with its type and
size, and an image as a small thumbnail: for a pasted one the renderer draws
it from the bytes it already holds, for a picked or dropped one the daemon
returns a 96 px PNG made on this device (`source.thumbnail`) with the staging
grant. The message that first carries a file shows the same card, and a
saved chat keeps it (name, type and size in the user row's provenance, never
a path or token); the files stay with the chat for later turns until removed. Sending waits
while a pasted file is still on its way.

`ai.chat` takes the chat's files as `attachments: [{token, label?, new?}]`, in
order; the daemon names them `file-1` … `file-8` and adds a note to the turn
listing each one and how the model can read it. `new` marks the files the
message first sends. A file whose staging grant ended (30 minutes unused)
or belongs to another book is left out instead of failing the turn: the note
says that id is no longer available, the result's `expired_attachments`
returns its token, and the chat drops the file with a notice. What the model
sees depends on [sharing](#sharing-in-desktop-chat) and [agent access](#agent-access). The following describes detailed access.

- **Spreadsheets** use the [local workbook reader](imports.md#workbooks-as-evidence).
  Start with `ui_chat_files_inspect` for the manifest and bounded row windows.
  Use `ui_chat_files_artifacts`, `ui_chat_files_keys` and `ui_chat_files_match`
  for cell references, watch-only key comparisons and local book matches.
  Full agent access can include names, dates, notes, addresses and amounts.
  Restricted access gets structure, counts and limited labels or key shapes.
  For transaction tables, use `ui_wallets_analyze_file` and the bound import
  below. Detected wallet material blocks ledger analysis, import and copying
  the original through chat.
- **Images and PDFs** are shown to a provider with full access on the user's
  message: an image as an image (reduced to 1568 px on the long edge when it is
  larger and Pillow is available), a PDF as its text layer via
  [isolated](privacy-and-security.md#isolated-document-readers) Poppler
  extraction with
  `pdftotext` (up to 30 pages and 40,000 characters, framed as data rather
  than instructions), or as images of its first three pages when too little
  text is available. If extraction fails (including an output limit), the
  attachment note reports that failure even when images are available.
  Page counting, text extraction and rendering share one
  in-memory copy of at most 64 MiB. The turn waits up to 20 seconds for
  that copy. Four turns can read concurrently. A timeout or cancellation
  releases the turn and its accumulated bytes. A blocked filesystem call
  can retain a 128 KiB chunk until it returns. Up to eight workers including
  such calls are allowed per process. When saturated, chat reports busy
  readers and skips the PDF until a worker becomes available.
  Rendering shares a 20-second budget across pages and stops on cancellation.
  If a later scan page fails to render, the attachment note identifies that
  page and retains the preceding images. A normal three-page cutoff is
  labelled as a preview limit.
  One message carries at most eight images and 12 MB, the
  files a message first sends taking that budget first. When the chat has a
  saved native session (Claude, Codex, Copilot), the files of earlier turns go
  in a separate message just before the user's: the broker replays only the
  user's message when it does resume, and the whole conversation, those files
  included, when it starts a fresh thread instead (the session is gone or the
  advertised tools changed). The note naming the chat's files rides on the
  user's message then, so a resumed session still learns which file is
  which. A stateless provider is shown every file on the user's message on
  every turn. A restricted provider is told an
  image or PDF is attached, by its extension only, and is shown none of it.
- **Rows from an image or PDF** come only through the on-device reader:
  `ui_wallets_read_document` (a local vision model; consent, as it starts a
  model) drafts rows, and `ui_wallets_import_document_plan` / `_apply` import
  the ready ones as a bound plan; a restricted provider sees counts only. These
  tools are offered only on a turn whose chat holds an image or PDF; see
  [imports](imports.md#from-the-assistant).
- **An eligible file** can be kept as evidence on a transaction with the consented
  `ui_attachments_add_from_chat` (`transaction`, `file`, optional `label`):
  the same managed copy as attaching it in the transaction's evidence. It
  documents the row and changes no accounting.

The note tells the model that what a file shows is evidence for the user to
confirm, not an established fact, and that amounts and dates never go from a
file into an import by hand. CLI agents get the images through the broker:
Claude as a stream-json image block, Codex and OpenCode as inline data URLs,
and an ACP agent only when it advertises image prompts (otherwise the prompt
says the image was left out). In the CLI, `kassiber chat --file PATH` repeats
for several files, and the nth `--file-context` describes the nth file.

For a requested import or duplicate check, `ui_wallets_import_attachment_plan` runs the
desktop's generic-ledger import of the staged file inside a rolled-back
savepoint. A preview can compare the rows with a specific wallet even
when the file has the same name and row count as an earlier export.
Check the rows already present, additions, updates and blockers before
deciding whether an import is useful.
The daemon keeps the arguments, plan digest, file SHA-256 and
book input version. For a ready plan, chat gives the model a short
`apply_with` object containing only `plan_ref`. The model can pass that
object once to `ui_wallets_import_attachment_apply` later in the same
answer. The model cannot override the wallet, mapping or fee choice in
that call. A new answer needs a fresh plan. The importer repeats the plan
and commits only when all three checks still match.
Approval mode shows the recomputed plan, row count and target
for one decision. Auto and Full access can approve ordinary additive imports
immediately. Auto with book sharing and an unrestricted provider can apply
warning-free additive custom mappings. Full access also permits repricing without a prompt
as described in [permission modes](#permission-modes). The file import card
shows the fee convention, mapped columns and positions omitted by an explicit
map when present. Approval and Auto ask separately before recording
workbook ownership or a private workbook link. When the
book keeps values the file states differently, the plan, its digest and the
apply result carry `corrections_ignored` as counts per field and the first 20
transaction ids, never the values; a file whose rows look like rows the book
has under another id or amount is a blocker (`import_changed_rows`) the user
answers in the desktop or CLI ([re-importing](imports.md#re-importing-a-newer-export)). Only file
and exchange wallets, or a new `custom` wallet, are targets. Applied imports
are ordinary import runs. `ui_imports_list` with `history: true` returns the
active book's whole-import receipts, with dates and counts only. A
`whole:` ID can be previewed as the batch. Removing a connection, reversing
answers about held rows or restoring earlier transaction values requires
local review. This includes counting a previously excluded row again. The
assistant never receives the previous values stored for Undo.
The list and rollback plan can flag
[older imports](imports.md#checking-older-files) with an `import_review`
reason and row count. The warning exposes no source keys or cell values.
For a minimized preview of the newest import, `ui_imports_list` with
`limit=1` returns a temporary reference. The model can pass it to
`ui_imports_rollback_plan` in the same answer to get impact counts and
warnings without sharing the filename or batch ID. This reference cannot
delete anything. An actual rollback needs the detailed batch and a fresh plan.
`ui_imports_list`, `ui_imports_rollback_plan` and the
consented, plan-bound `ui_imports_rollback` undo them, except when a rollback
would delete reviewed work, remove the last saved copy of an import file,
detach custody links or unlink checkpoint evidence. Those cases require
local review. The plan reports affected custody legs, checkpoint links,
saved originals and cleared file ranges as
counts. The consent digest includes the core rollback scope, which the writer
checks again before deleting.
No tool takes a path,
and results never carry one. A restricted provider gets counts and the column
plan, without dates, amounts or the filename. Import lists and rollback
previews also omit manual cell edits and their file binding for restricted
providers. Descriptor, xpub, address and
credential-backed connections are never created by the assistant:
`ui_wallets_request_input` returns a typed handoff the desktop shows as a setup
button. `ui_wallets_list` gives each wallet a `completeness_class` and
`scan_bounds`, so the assistant can say where a wallet's history is unknown
rather than assume it is complete. Details:
[imports](imports.md#onboarding-an-unsupported-exchange-with-the-assistant) and
[wallet completeness](imports.md#wallet-completeness-and-scan-bounds).

`ui_sources_coverage` reads how current each source is for a period end (live
sync, file snapshot, hybrid, or manual; `covered_through`, `freshness_state`,
and the one action that fixes it). Before saying a report for a period is
complete, read it with that `period_end`: a source that is `behind` makes the
report provisional, though `ui_report_blockers` does not list it (the blockers
payload is unchanged). `ui_sources_attest_coverage` records the user's own
statement that a source had no activity after a date or was closed on it, or
clears it, after consent; the assistant states only what the user said. The
statement closes a coverage gap only when its date is on or before the
source's covered end (`attestation_gap` names what a later date leaves open)
and creates no transactions, balances or tax facts. Exports of a period whose
sources lag carry the same provisional note. Both are local; see
[source coverage](desktop.md#sources-live-sync-and-file-snapshots).
`ui_sources_groups` reads which wallets each BTCPay store pays into, with each
member's role and payment methods. Its optional `record_sync` shows the latest
local sync status and available invoice and payout counts per backend and store.
These counts can cover only one incremental fetch. Count each wallet ID once
across groups. A payment ledger can miss withdrawals outside BTCPay.
Store membership alone establishes no ownership
(see [BTCPay store groups](daemon.md#btcpay-store-groups)).
The bundled wallet reference will describe these counts after a reviewed
re-record of the sessions that read its text verbatim.

Source-funds evidence writes are also consent-gated:
`ui_source_funds_sources_create`,
`ui_source_funds_links_create`, `ui_source_funds_links_review`,
`ui_source_funds_suggest`, `ui_source_funds_links_bulk_review`,
`ui_source_funds_sources_attach`, and `ui_source_funds_links_attach`. Evidence
attach tools accept only existing managed attachment ids, never paths. These tools
create/review provenance evidence only; they do not mutate tax/journal
`transaction_pairs` and they support non-CoinJoin link types such as
self-transfer, exchange transfer, trade, swap, peg-in/peg-out, Lightning hops,
manual source, and missing-history edges. CoinJoin/PayJoin links should stay
explicit about privacy-hop ambiguity unless the user has reviewed stronger
evidence. `ui_source_funds_assemble`, `ui_source_funds_cases_save`, and the
virtual `ui_source_funds_export` complete that workflow; export results sent to
the model include the filename/format but not the managed local path.

On `ui_source_funds_preview` or `ui_source_funds_review_context`,
`evidence_grades: true` requests per-link grades, amounts by weakest route
grade and proportional source attribution. The assistant can see the shared
transaction marker and each round's timing, amounts, classification and
grades. Both copies of the round summary omit txids, the round network,
whole-transaction input and output counts and participant outpoints.
Matching identifiers are masked in graph labels and the
disclosure preview. Raw observations and script sets stay local.
Reuse the canonical recipe unchanged under `recipe` for
`ui_source_funds_request_input` or as top-level fields for
`ui_source_funds_cases_save`. Both calls require the reviewed fingerprint.
The same case-save requirement applies to external agents over MCP.

For a [compact statement](source-of-funds-review.md#records-and-holder-statements),
use `ui_source_funds_evidence_inspect` (fresh confirmation in Approval
and Auto) only for an explicitly selected
managed attachment. The local read returns match reasons and conflicts to
the agent. Extracted amounts, sender, raw text, paths and prior private
answers stay out of this projection. An agent still sees the book projection
and any information supplied in chat. Treat document content as untrusted.
Plan assignments, exact funding portions and disclosure together in the
`statement` argument of `ui_source_funds_review_context`. Purchase quantities
are private by default. Sharing a price without its quantity also removes
the reference value from the compact PDF. A public exchange rate can still
help estimate the quantity. Only with separate permission set `share_quantity`
on a shared purchase and check the full `btc_msat` in the preview. Inspect
`requirements.gaps` and any `requirements.changes` before requesting consent
to save. Original files include all their metadata. Export never sends
anything to an exchange.

The same recipe supports the [payment path](source-of-funds-review.md#payment-path).
Start with no IDs and lines without amounts. Explain the linkage risk before
proposing individual references. Disclose the split and final fee only on
request and review the exact amounts separately from the IDs. Keep the
local investigation separate from the recipient PDF.

Bank-statement evidence ([bank statements](bank-statements.md)) has two reads
and two consent-gated writes. `ui_source_funds_bank_lines_p2p`
[compares payments](bank-statements.md#compare-a-payment) with the Bitcoin
movements around their date and saves nothing. A trade the user confirmed is
[booked](bank-statements.md#book-a-trade) through `ui_review_plan` and one
consented `ui_review_apply`, with full agent access. `ui_source_funds_bank_lines_suggest` returns the
exact match suggestions with their reasons and the unmatched purchases;
every bank-statement result the assistant sees is projected first: IBANs
stay masked, a counterparty name appears only when it names a curated
exchange, and remittance text, bank references and column plans are
withheld; amounts, ids and hashes reach the assistant exactly.
`ui_source_funds_bank_lines_accept` and `ui_source_funds_bank_lines_reject`
take explicit `line_ids` and `transaction_ids` and run the same accept/reject
service as the CLI and desktop. Importing a statement and rolling one back are
not assistant tools: a statement file is a local path, and rollback is an
admin-class deletion.

AI source admission and case saving run in the mutating executor
([`crates/ai/src/mutate.rs`](../../crates/ai/src/mutate.rs)). A call needs a
consent bound to its call id, reaches the same source-funds service the
desktop and CLI use after the frozen book check, and its result is redacted
before it leaves the executor. The service revalidates review fingerprints
under writer admission. The port record is the
[case-save checkpoint](rust-shell.md#source-funds-case-save-checkpoint-r5-partial).

Transaction review writes (`ui_transactions_metadata_update`,
`ui_transactions_history_revert`, `ui_attachments_copy`) preserve the
append-only edit/evidence audit trail and run only after consent. Commercial
review writes (`ui_btcpay_provenance_review`, `ui_documents_create`) are also
consent-gated. The virtual `ui_reports_export` maps a small report/format enum
onto existing deterministic PDF/XLSX/CSV/audit-package exporters and likewise
withholds managed paths from model context. For a `transaction_confirmation`
PDF, supply the exact book entry ID as `transaction`, a `language` and
optionally `amounts` (`original`, `both` or `eur`). The service rechecks the
turn's book and the confirmed payment before writing the file locally.
The model receives artifact metadata only. The desktop preview stays private.

When a report export returns a filename, click it in the answer or a later
reply in the same chat. PDFs, CSV tables and XLSX workbooks open in the
[document viewer](desktop.md) beside chat. Previewing a report keeps it
local. **Add to chat** stages the displayed PDF, standalone CSV or full
workbook and leaves the draft text intact. For a CSV bundle it stages only
the selected table. Send a question to use the file under the current
attachment permissions. Other formats open in the system's default app.
Right-click a filename or document tab to open the saved report
externally or reveal it in the file manager.
Kassiber keeps the confirmed filename with the local answer when history
is enabled. Older chats without a saved filename have no file action.
Opening checks the active book and its managed reports folder. A path
written by the model cannot grant access to a file.

For a year-end handoff in any country, use `report=annual` with a required
`year`. The active book sets the calendar, including a non-January start.
PDF, Excel and CSV (a ZIP of tables) share the same transactions, journal,
balances and reconciliation. This handoff is bookkeeping evidence. Request
a specific statutory form separately, such as `austrian_e1kv` for Austria.

Use `format=all` to save every supported format on one book revision.
Annual, full, wealth and E 1kv exports save PDF, Excel and CSV. Exit tax
saves PDF and Excel. Each writer checks readiness. Approval asks once.
Auto saves ordinary local reports without prompting when the provider has
full agent access. Proofs and all-wallet verification still require approval.
Annual and E 1kv batches accept only `draft` and
`privacy_mode` beyond the report, format and year. Batches do not accept
proofs. If a later save fails, `complete=false` identifies a partial set.
Check the reports folder before retrying the unconfirmed format.

For a full XLSX export through the assistant, verification defaults to
off. Explicit `verify=true` adds a ledger appendix covering **all wallets**,
even when the main sheets are filtered to one wallet. The approval lists
this scope. Privacy mode excludes that appendix. The direct CLI workbook
export keeps its own defaults.

The capital-gains ledger (`capital_gains`) supports CSV only. A draft
request is rejected before saving because this writer cannot mark drafts.
Its optional
`year` limits disposals. The summary's optional `year` selects the book's
own tax year. The full report covers all years and rejects a year filter.
Chat checks report and format combinations before asking to save. With
private sharing, it returns a limited status receipt to the model and
keeps confirmed filenames in the local answer. Looking up other books
or disclosing detailed diagnostics remains a separate permission.
Summary and wealth reports accept either `wallet` or a non-empty `wallets` list.
Full reports accept a single `wallet`. Other reports, including E 1kv, reject
wallet filters so the export cannot silently broaden its scope. For stale journals, chat must request processing separately.
A report read does not trigger wallet sync or journal processing. Tool-call arguments are
redacted before previews, stream events, auto-context entries, and tool-result
content are returned to the model/UI. When a model requests a mutating tool, the
daemon emits
`ai.chat.tool_consent_required` with a short summary and redacted argument
preview, then waits for:

Loan review writes (`ui_loans_mark`, `ui_loans_link`, `ui_loans_unmark`) are
also consent-gated and invalidate journals. For a mixed BTC repayment, pass
the owner's exact `interest_msat` string with `as: "principal-repaid"`. The
consent summary shows that amount. Use `as: "interest-paid"` for a standalone
interest payment. Never infer the split. Link returns to the corresponding
pledges before final reporting. Desktop collateral suggestions never create
marks automatically or add graph addresses or desktop loan names to the AI
loan tools. Use `openCollateral: true` on `ui_transactions_list` to find
postings with outstanding or unresolved balances. An existing collateral
assignment cannot be moved with mark or link. Review corrections in the
transaction's Classify tab, where the user can reassign multiple payments
and dependent returns with one confirmation. This desktop preview and its
loan names remain outside the AI loan tools. Removing a pledge cannot leave a return unfunded.
For `loan_return_unresolved`, the detailed result of `ui_report_blockers` includes
the number of unresolved groups and the first affected transaction's internal
ID so the assistant can look up the entry. Automatic context reads of the
same tool keep the warning and suggested action and omit both fields. The
readiness section of `ui_review_worklist` applies the same restriction whether
requested explicitly or included by default. Changing a loan still requires
separate consent.

Suggestion seeding (`ui_btcpay_provenance_suggest`, `ui_source_funds_suggest`)
is consent-gated too: both upsert unreviewed link rows and commit, so neither
counts as a read. `ui_review_worklist` stays read-only by listing pending
suggestions through `ui.btcpay.provenance.links` instead of seeding new ones.

The daemon freezes the project/database and active workspace/profile ids when
the chat starts. Every read and approved mutation rechecks that scope on the
main SQLite thread immediately before execution. If the user switches projects
or books mid-turn, the operation fails with `stale_context`; history persistence
still targets the original book and never the newly active one.

A turn can also be refused before it starts. Every desktop `ai.chat` request
carries `expected_scope`, the workspace and profile ids of the book the
question was asked in: its content's stamp, captured at the user's action
that made it (see the book rule above), and the evidence request's own book
for an evidence continuation. A turn whose book is not known is not sent. The
desktop holds sends until it knows the open book's ids
(`ui.profiles.snapshot`). If another book is open when the request arrives,
for instance because a book switch reached the daemon first, the daemon
refuses it with `stale_context` before the provider is resolved or any tool
runs. The desktop handles that like its own book check: the turn leaves the
transcript, the user's own text returns to the composer, a handoff's text
(written from the old book's data) is dropped, and a notice says which. The
CLI's `kassiber chat` runs in one book and sends no scope.

A desktop conversation belongs to the book it started in. The daemon cannot
check an Incognito or history-off transcript, which the desktop sends whole
with every turn, so the desktop does not carry it over. Opening another book
(a new daemon session, or other book ids before the session counter moves)
starts a fresh conversation. A conversation is bound to a book by its first
turn, its first attached file, or a reopened chat. The transcript, the saved
chat it continued, a staged attachment and pending evidence requests stay
with the old book; a notice says when an attached file was removed. A file is
staged for the book it was chosen in (the picker sends that `expected_scope`),
and one picked while another book opened is not attached. A
turn still running there is cancelled, and its late result is ignored. The
Incognito choice and the user's own draft text stay; a parked handoff does
not. The history list then shows the new book's chats. As a backstop, the
send path refuses a turn whose transcript, saved chat or attachment belongs
to a different daemon session or book ids than the turn names. The user's
text returns to the composer, as for a queued question. Reopening a saved
chat sends the open book as `expected_scope` with `ui.chat.sessions.get`, and
a reopened chat belongs to that book.

```json
{
  "kind": "ai.tool_call.consent",
  "args": {
    "target_request_id": "<active ai.chat request_id>",
    "call_id": "<tool call id>",
    "decision": "allow_once"
  }
}
```

`decision` can be `allow_once`, `allow_session`, or `deny`. Session consent is
in memory. The daemon reuses it only for the same chat, book,
provider endpoint and identity, model, access, sharing and permission scope.
Only saved chats can reuse a session grant across turns. Sharing a result
from a preview never grants access to later turns.
Restarting the daemon clears it. Once-only tools cannot inherit it.
If the user denies or does not respond before the consent
timeout, the daemon feeds a tool result back to
the model with `ok: false` and `reason: "user_denied"` or
`"consent_timeout"`. Unknown tools still return `tool_not_allowed` and are not
executed.

A failed tool returns `ok: false`, `reason` (the error code), `message`, the
error's `hint`, and a `remediation` when Kassiber knows the fix:
`{action, target, tool, arguments_hint, desktop_only}`, with full resolvable
ids in `target` and the function name in `tool` (null when no tool can take
the step; `desktop_only` when only the user can, as for restricted agent
access). Core errors attach it to `details["remediation"]`, which the CLI
envelope also shows; the daemon adds defaults for stale plans, changed review
cases, restricted access, and a switched book. Error `details` reach the model
only for an allowlist of id-level codes (such as `ambiguous_reference` and
the custody component codes), bounded and redacted like any result.

A transaction reference is a full Kassiber id or an external id (txid) that
names one row. When several rows share a txid, as in a CoinJoin or a batched
deposit, `ambiguous_reference` lists every candidate; the qualified forms
`<txid>:<wallet id or label>`, `<txid>:in|out` and `<txid>:<wallet>:<in|out>`
select one and still fail closed when they do not. Prefixes never resolve.

The terminal `ai.chat` record includes a compact `provenance` object with the
provider/model, generation timestamp, local tool names used, journal refresh
status, sync-attempt status, successful versus denied tool attempts, and counts
learned from health/report-blocker tools. Denied calls never count as executed
or as cross-book disclosure. The GUI uses that object and the exact tool payloads to render source
chips beside the assistant answer, making the result traceable to
program-derived facts.

### Wallet coins

The read-only `ui_wallets_utxos` tool accepts an optional zero-based
`inventory_page`. An explicit page must be confirmed by the same number
in the result or the tool fails. The same redaction applies to every page.
Each page is a separate snapshot. Check wallet, freshness, totals and
outpoints before combining pages.

### Bitcoin account groups

`ui_wallets_groups_list` reads [display groups](desktop.md#bitcoin-account-groups)
and their last observed balances. Never add a group balance to its members'
balances. Treat a null balance as unknown and flag stale observations.
`ui_wallets_list` includes the optional group ID and label on each member.
Use `ui_wallets_groups_activity` with that group's ID, its `version` from
`ui_wallets_groups_list`, and `page` starting at zero. Each page contains up to
25 payments. Check each observation before describing movement. A shared
txid establishes neither ownership nor tax treatment. A null delta is unknown.
Repeated observations in one account give a count with no selected record.

Read `ui_wallets_groups_options` with the group ID to edit, or without one
to create a group. If `activates_group_schema` is true, explain before
approval that the first save permanently upgrades the entire project
database. Older Rust builds without group support will no longer open any
of its books, even after ungrouping. The legacy Python app ignores groups.
Review the full membership with the user, including unavailable accounts
that would leave the group. Approval and Auto ask each time you create, replace or dissolve a group.
Full access can upgrade the database on first save without a prompt. The `ui_wallets_groups_save` and
`ui_wallets_groups_dissolve` tools require the same selection, revision
and input version. These local tools use the
turn's book scope. MCP grants the reads at `read` and edits at `operator`
once the project supports groups. External agents cannot enable the
optional table. See [MCP grants](mcp.md).

### Balance checkpoints

Three Rust-only tools expose [balance checkpoints](balance-checkpoints.md),
appended last in the catalog so every Python tool keeps its position; the
Python parity tests and the MCP registry test list them as Rust only.

- `ui_wallets_checkpoints_list` (read, local): every checkpoint with its
  comparison (matches, differs with a signed difference, or not comparable
  and why), each wallet's worst state, and `journals.input_version`. The
  projection drops `origin_ref` (an imported file or backend name) and
  `attachment_id`; descriptors, xpubs, backend URLs and credentials are never
  part of the payload. It never contacts a source.
- `ui_wallets_checkpoints_add` and `ui_wallets_checkpoints_remove`
  (mutating, consented, not reversible): a manual balance from a statement,
  and the removal of a stored checkpoint. Both require
  `expected_input_version` from the read; the service compares it with the
  profile's journal input version inside the write's savepoint and refuses
  a moved book with `stale_context`, as the frozen chat scope refuses
  another book. Their results are projected like the list, so a repeated
  add that returns the stored row never shows its import reference. A
  checkpoint never changes journals, basis or tax results.

MCP lists the read at every grant and the writes from `operator` up, with
removal marked destructive.

### Diagnosing failed tool calls

`ui_diagnostics_recent_failures` (read, local, Rust only, appended to the
catalog) lists the failed calls recorded for this chat
([AI tool failures](logging.md#ai-tool-failures)), newest first. The
list includes `ui_review_plan` previews that leave a target quarantined. Each
record has:

- the `trace_id` the failed result carried;
- the tool;
- its argument key paths (never values);
- the error code and hint;
- `plan_preview`;
- the record's id-level details (such as a custody compiler rule and msat
  amounts), shown only where the failed result itself showed details to the
  model:
  - for the allowlisted id-level codes (see `ERROR_DETAIL_CODES` above);
  - for plan previews.

  The size bound applies too: details the result cut to `details_truncated`
  stay withheld. Otherwise the record says `details_withheld`. The log ring
  keeps the id-level details for support.

A record of a tool only full-access providers are offered (custody lineage
and gap tools, the on-device chain-analysis tools) shows a restricted reader
only its trace and tool, with `code: "[withheld]"` and `access_withheld`.
This also holds when a saved chat is resumed with another provider.

It takes an optional `limit` (1–50, default 10), `tool` and `trace_id`. A
given filter filters even when it is empty (an empty one matches nothing).
The `tool` filter accepts the dotted name, the wire name and MCP's name
(`journals_quarantine`); MCP names its tools with the same function. Over MCP, a failed call's error carries the same
`details.trace_id`.

The executor answers the call itself, from RAM; the call never reaches a book
service. The scope comes from the turn and never from the arguments:

- The open book must still be the turn's frozen book.
- Only that book's records are shown.
- For a chat, only records of the same saved session are shown, or of the
  current turn while a new chat has no id yet. A turn is identified by an
  internal identity the process issues per turn, never by the caller's
  request id.
- Over MCP, only the server's own records are shown.

Another book's or chat's failures never reach it. Records are per process.
An MCP connection that the operator broker serves through child processes
(paired desktop calls, `mcp serve --desktop`) keeps no records from one call
to the next (see TODO.md).

The tool is in the always-offered `core` pack. The `core` tool profile also
allows it, through the Rust-only `RUST_CORE_TOOL_NAMES`; Python's frozen
`CORE_TOOL_NAMES` is unchanged. Its description tells the model to read it
before retrying a failed call or plan. MCP lists it at every grant,
classified like `ui.logs.snapshot`. It has no CLI leaf because a CLI process
holds no earlier failures.

### Explaining a quarantined row

`ui_journals_quarantine_explain` (read, local, Rust only) answers for one
quarantined transaction what `journals quarantine explain` answers (see
[explaining one quarantined row](custody-resolution.md#explaining-one-quarantined-row)):

- the reason and its evidence;
- the row's msat effect, what the book posted for it and what its wallet's
  book balance lacks;
- the effective transfer pairs and the authored components with their legs
  and allocations;
- the unresolved msat and any component compile failure with its compiler
  rule;
- every held row it waits on and the rows waiting on it;
- `next_steps`, each naming an existing tool, the known arguments and the
  required fields;
- `journals.input_version`, to use as `expected_input_version` in a later
  plan.

The tool is in the review pack, so a quarantine question offers it next to
`ui_review_cases` and `ui_review_plan`. It is also in the transactions,
reports and transfers packs.

A `ui_review_plan` preview that leaves a target quarantined is recorded as a
failure, and its hint points here. Before retrying such a plan, read
`ui_diagnostics_recent_failures` and this tool for the target. Then change
what still blocks it.

MCP lists the tool at every grant, classified like `ui.journals.quarantine`.
Its results pass the usual result redaction. Over MCP, `next_steps` use MCP
tool names and list only the tools the agent's grant offers. A restricted
provider gets custody-gap issues without their details or the transactions
they connect (`transaction_ids: null`). For a book whose
journals were never processed, the assistant gets the `unavailable` marker
and only the processing step. It reads the stored journals
without refreshing them. Stale journals are reported in `journals.freshness`,
in the quarantine reads' `projection` marker and as a first
`ui_journals_process` step. The `core` tool profile also allows the tool
(`RUST_CORE_TOOL_NAMES`), so the plan-failure hint names a tool every
profile can call.

### Tracing a wallet balance

`ui_wallets_balance_trace` (read, local, Rust only) answers for one wallet
what `wallets checkpoints trace` answers (see
[balance trace](balance-checkpoints.md#balance-trace)). It is a walk of the
book balance, the figure checkpoints are compared with:

- each row's msat effect next to what the book actually posted for it, with
  a status of `booked`, `quarantined`, `excluded`, `not_booked` or
  `posted_via_other_wallet_row` (a channel close's leg anchored on the
  receipt);
- every current transfer pair on it;
- the balance after each row;
- the opening and closing balances, and the effect of the rows left out;
- the wallet's checkpoints in the window, each with its difference and the
  left-out effect up to its time.

It answers "why does this wallet still show this balance": a quarantined
outflow may post nothing until it is resolved, and the trace shows whether
it did. Its explanation then comes from
`ui_journals_quarantine_explain`.

The tool is in the wallets, operations, reports and review packs, and the
`core` tool profile allows it. MCP lists
it at every grant, classified like `ui.wallets.checkpoints.list`.
Checkpoint import references and attachment ids are left out, and
descriptors, xpubs and wallet configuration are never part of the payload.

The bundled skill references do not mention `ui_diagnostics_recent_failures`,
`ui_journals_quarantine_explain` or `ui_wallets_balance_trace` yet; the
tools' descriptions and the plan-failure hint carry the guidance.

### Key exposure

`ui_reports_key_exposure` (MCP `reports_key_exposure`; read, local, Rust
only, appended last in the catalog) reads the [key-exposure
report](key-exposure.md#assistant-and-mcp) with its optional `wallet` and
`taproot_hidden` arguments. The projection keeps fields by name: `options`,
the scope wallet's id and label, the summary counts and msat totals, the
coverage counts, and per wallet the address counts by status and script type,
exposed keys and funded msat. Addresses, scripts, outpoints, transaction ids,
public keys and timestamps stay on the Key Exposure page. The tool is in the
`privacy` and `reports` areas, and the page asks the assistant under its own
screen route, `/key-exposure`.

### Network questions

`ui_backends_query` asks one of the user's Bitcoin backends (Bitcoin Core RPC,
Esplora or Electrum; the book's default unless the call names another) one
fixed question: `tip`, `sync_status`, `fees`, `mempool`, `block` (by `height`
or `hash`), `tx_status` (by `txid`), `fee_bump` (by `txid`), `mining` or
`node_info`. Approval and Auto ask before contacting that backend. Full
access skips the card. This is never an automatic context read. A question
the backend kind cannot answer comes back as `supported: false` with a reason,
contacting nothing, and the model is told to say so rather than guess. Answers
name the backend and its kind, never its URL, and say they are network
observations, not accounting evidence. Which question each kind answers, the
reads behind them, and what is dropped are in [asking a backend](backends.md#asking-a-backend).
Questions about the mempool, fee rates, block heights, difficulty or
hashrate offer the wallets area, as questions naming a node already did.

`ui_wallets_checkpoints_check` checks one chain-synced wallet's coins against
a backend and stores the total as a `node` balance checkpoint
([checking against a backend](balance-checkpoints.md#checking-against-a-backend)).
It writes and uses the network. The selected permission mode governs
approval. It is bound to
`expected_input_version` from `ui_wallets_checkpoints_list` like the manual
add. Its answer lists differing outpoints and amounts, never scripts,
addresses or the backend's URL.

`ui_rates_history_fetch` loads hourly prices for the coins whose transactions
have none ([price history](price-history.md)), with `provider: "defillama"`
approximate ones for the coins Kraken lacks. It writes and egresses, so it
needs consent like the other networked writes: a card that names the source and the
pair, if one was given, unless the user allowed the tool for this chat or gave
full access. The app stays usable while it runs.

### Spending cost

`ui_wallets_spend_cost` estimates what spending one chain-synced Bitcoin
wallet's coins would cost at one to six fee rates the model passes (sat/vB;
from a `fees` answer or from the user). It reads the coins the last sync
stored, groups them by script type with typical input sizes (P2WPKH 68 vB,
P2TR 57.5, P2SH assumed to wrap P2WPKH 91, P2PKH 148; P2WSH and other scripts
are counted but not sized), and per rate gives the size and fee of
consolidating every sized coin into one output of the wallet's most common
type, what that output would receive, and how many coins cost more to spend
than they hold. It also says that spending coins together links them as one
owner. It is a local read: it contacts nothing, writes nothing, and lists no
scripts or addresses. Like `fee_bump` answers, it is advice; Kassiber builds,
signs and broadcasts nothing. It is an assistant and MCP tool (a read, like
`ui.wallets.utxos`) with no desktop kind or CLI command. Questions about
consolidating, stuck transactions, RBF or CPFP offer the wallets area.

### Planning a sale

`ui_reports_plan_sale` answers which wallet to sell from, this year or next,
and what a sale at an assumed price would cost
([planning a sale](tax-variants.md#planning-a-sale)). It runs the
calculation of Reports and the search over the processed journals plus the
planned sale: the cheapest way
across all wallets, and each single wallet that holds enough. Without an amount
it answers how much sells tax-free. The answer names wallets by label and gives gain, holdings, the
Austrian estimate and what remains, never IDs, addresses or transactions. It
returns the twelve best options and largest holdings and counts the others. Tax
is null for other countries, and the tool text tells the model not to work one
out. It is a local read that books, stores and contacts nothing, and an
estimate, not tax advice. MCP offers it from the operator grant, like the gains
report. The tax-settings tool still withholds wallet and row IDs.

### Backend certificate errors

A sync or connection failure `tls_certificate_untrusted` means the user's own
server presents a certificate no trusted authority signed (often self-signed);
`tls_certificate_changed` means a backend's pinned certificate no longer
matches the server; `tls_certificate_expired` means the server's certificate
has expired, which no trust step can fix (the server's operator has to renew
it, or the user picks another server). Trusting a certificate is the user's
decision, not an assistant tool: the assistant points them to **Check
certificate…** in the backend's settings, in the Add backend form after a
failed connection test, or on the wallet page, or to
`kassiber backends trust-certificate <name>`, which shows the SHA-256
fingerprint to compare first ([self-signed certificates](backends.md#self-signed-certificates)).

The `wallets-backends` skill reference does not say this yet.

### Visuals in chat

Ask for a chart directly in the conversation. For example, “Plot the two
strategies in this CSV by month in EUR” or “Show the cached BTC-EUR price
on each of these dates as a line. Leave missing prices blank.”

For a custom grouping, pasted values, a spreadsheet or cached quotes, the
assistant can use the [local calculation](#local-calculations) tool
`execute_javascript` with `chart`. The program orders and groups the data
and returns a table. The first column holds labels in display order. Each
of the next one to four columns holds a series in the same unit. Labels
are evenly spaced, including dates. The desktop draws lines or grouped
bars, leaves gaps for null cells and counts missing values. Use the
switch to change the chart type, expand to inspect it, or use **…** for
the table and CSV. These controls reuse the snapshot in the answer.
The CLI prints the labelled table. Check the calculation assumptions
before relying on the result.

Chart tables have a 32 KiB budget including headings and separators.
There is no separate row limit. On a dense plot, lines keep local highs,
lows and breaks. Bars show the positive and negative extremes of adjacent
observations that share a column. Widening the chart reveals more detail.
The table, CSV and saved snapshot keep every original observation.
Chart output cannot request
a file save, batched transformation or signing rules. The existing
[input permissions](#working-with-tables-and-cached-prices) still apply.
The chart stays in local results and reopens with saved conversations.
No chart data is automatically sent back to the provider.

#### Built-in book visuals

The assistant can answer with an interactive visual through the read-only tool
`ui_visuals_render` (`ui.visuals.render`). It is an ordinary catalog tool, so it
reaches every provider the same way: HTTP function calls, Codex `dynamicTools`,
and the MCP bridge for Claude, OpenCode and Copilot. It belongs to the `reports`
and `transactions` capability packs and to the `core` profile. A question that
names a visual ("chart", "plot", "graph", "Diagramm", "Grafik", …) selects the
reports pack, and a quarantine review keeps its own bounded pack without it.
The model chooses only what to show: a `source`, a `measure`, the source's
filters and an optional `title` of at most 80 characters (control characters
removed). It never supplies numbers, markup or code. The daemon reads every
figure from the same local reads the app's pages and report tools use, and
[`crates/ai/src/visuals.rs`](../../crates/ai/src/visuals.rs) turns them
into a typed specification, long-format `rows` and source-specific extras:

| `source` | Read | Visual | Filters |
| --- | --- | --- | --- |
| `overview` | `ui.overview.snapshot` | portfolio value, BTC balance, cost basis, unrealized and realized-this-year results, value vs cost basis over time, allocation by wallet, completeness | none |
| `balance_history` | `ui.reports.balance_history` | balance per asset over time; amount, value, cost basis, or value vs cost basis | `interval`, `start`, `end`, `wallet`, `asset`, `limit` (buckets, default 60, at most 240) |
| `portfolio` | `ui.reports.portfolio_summary` | holdings by wallet or asset; value, amount, cost basis or unrealized | `group_by`, `asset` |
| `tax_summary` | `ui.reports.tax_summary` | realized result per tax year, with each year's breakdown by asset and holding period | none |
| `cash_flow` | `ui.transactions.dashboard`, with the page's transfer suggestions, between the period's exact bounds | received and sent per period, in BTC or fiat; transfers and swaps counted apart | `period`, `wallet` |
| `transactions` | `ui.transactions.list` | a list of up to 25 transactions that open in the app; `largest` and `smallest` rank payments in and out only (the Transactions page's Incoming and Outgoing), leaving out transfers between the book's own wallets and swaps | `query`, `direction`, `wallet`, `period`, `status`, `sort` (recent, oldest, largest, smallest), `limit` |
| `transaction_flow` | `ui.transactions.graph`, local only, and `ui.transactions.resolve` | the transaction detail panel's own graph, with the change to the user's wallets, the amount moved and the fee above it, or the transaction itself when there is no graph | `transaction` (required) |
| `readiness` | `ui.report.blockers` | a checklist of what blocks reports, each open item with an action | none |

A filter that belongs to another source is refused, not ignored. Every row
carries all of its source's measures, so the user switches measure, grouping,
range or unit in the visual without another read or another model turn.
Chat visuals use stored data. They do not sync wallets or refresh journals.
If journals are stale, refresh them separately before requesting a new
report visual.

Visuals state what they know is missing as `caveats` instead of plotting it as
zero. Report visuals read the same blockers as the readiness checklist and
flag stale journals, quarantined transactions, unresolved custody, transactions
without a price (so basis and gains may be incomplete) and a failed sync.
Within a visual: a held balance with no price (the value is `null`, never 0),
no current market rate
(the overview then shows no value), unpriced movements counted as zero fiat on
the cash-flow page, confidential amounts, and data cut off by a limit. The
overview marks cost basis and gains "Incomplete" whenever its completeness
block says so. The balance report leaves out every bucket in which a balance is
zero, so the visual builds its buckets from the calendar range and puts each
zero back: a full exit falls to zero instead of ending on the last balance held.
When the report truncated by row, the visual drops the oldest bucket, which may
have lost some assets. A transaction flow names only the user's own wallets
(from the graph's wallet field, also for a coin several of them share); other
inputs and outputs are "Input n" and "Output n", with no address or outpoint,
and the graph is read without public lookup: the AI graph tool accepts only
`transaction`, so it can ask for neither the explicit lookup nor the desktop's
automatic wallet-backend lookup. Amounts of different assets are
never added up as bitcoin. Cash-flow buckets are counted in UTC; the
Transactions page counts them in the desktop's time zone, so a movement close
to midnight can fall in a neighbouring bucket.

The model reads a digest instead of the full payload (`model_digest`): the
specification, the caveats, summary figures such as each series' first, last,
lowest and highest value, and the rows only while there are at most 30. The
digest says the visual was shown to the user, and its `summary` repeats the
caveats, because the auto-read context keeps only that part of an oversized
entry. The desktop and `kassiber chat` receive every row. CLI agents get the
same digest as HTTP providers.

The model decides when to call the visual tool and which filters to use.
A request for a chart does not run extra book queries before inference.

The desktop renders each visual as a card under the work log, above the answer
(`crates/kassiber-desktop/src/assistant/thread/visual.rs`), with dots rising
into bars in its place while the daemon draws it. A transaction flow is drawn as input and output
columns from the visual's own payload (positions, wallet labels and amounts),
never the panel's 3D glass view; the payload, like the model's summary, has no
outpoints or addresses. Every card has a table view, "Copy as CSV"
(raw numbers; a text cell that starts with a formula character gets a leading apostrophe),
"Open larger", and "Open in Kassiber" for the matching page or transaction.
Follow-up suggestions and each readiness action send an ordinary prompt through the
assistant's send path, so a write it leads to still needs consent. The desktop
accepts only a version 1 payload with known sources, units, checks and actions
and shows the tool card for anything else. Series are keyed `s0`, `s1`, …, so no
data label becomes a key, and the model's title is plain text.
Colours were run through the dataviz palette validator for both themes; gains
and losses, and received and sent, use a blue/red pair that stays apart under
colour-vision deficiency, and every bar chart's axis includes zero. Hidden
amounts blur every value and axis label. Chat history keeps an answer's text,
not its tool results, so a reopened chat shows the answer without its visuals;
asking again draws them from the current book. `kassiber mcp serve` does not
offer the tool, since external agents have no surface to draw on.

## Remote inference

Remote inference requires an explicit privacy decision. Provider branding or a
local proxy alone does not establish confidentiality. Verify the selected
transport and provider protections against the
[privacy model](privacy-and-security.md#ai-provider-configuration).

## Related files

- [Kassiber CLI skill](../../skills/kassiber/SKILL.md)
- [`../../crates/ai/`](../../crates/ai/) (catalog, selection, transport, broker client, chat)
- [`../../crates/provider-broker/`](../../crates/provider-broker/) (the provider broker, `kassiber --provider-broker`)
- [`../plan/08-external-document-reconciliation.md`](../plan/08-external-document-reconciliation.md)
- [Privacy & security](privacy-and-security.md)
- [CLI proxy providers](ai-cli-proxy.md)

### Keys in a workbook

`ui_chat_files_wallets_plan` accepts selected watch-only key references.
The confirmation shows their source, network, script types and available
fingerprints and receive addresses. Confirm only wallets you own. Adding
a wallet affects future ownership checks and invalidates journals. It
does not start a sync. A bare key needs evidence of the script type or
the user's answer. Resolve ambiguity before applying.

Kassiber compares the receive and change branches it would watch. Two
descriptors can share a key and script type while deriving different
addresses. A disjoint path can be proposed separately. Overlap with a
current or retired wallet or another selection blocks the plan.
A written descriptor checksum must be complete and valid. Preview addresses
use the same book network as offline derivation. The key report compares
wallet policies and address ownership against one snapshot of the book.

Only a successful creation returns a receipt with wallet IDs. If a repeat
request finds equivalent wallets covering the whole approved plan, it returns
`chat_file_wallets_coverage` with `already_covered: true` and `applied: false`.
This leaves the book unchanged. Existing wallets may have been created
independently, so check their current identity before any follow-up.

`ui_chat_files_reference_plan` accepts a link reference, sheet number,
cell and exact transaction id. The row must contain one transaction hash
matching that payment. The confirmation shows the host and payment.
The full HTTPS URL including any share token becomes a normal attachment
inside the book. Removing the attachment removes the reference. Kassiber
does not retrieve the document or infer payment, custody or tax treatment.

Approval and Auto require a fresh decision for each recalculated plan. Full
access applies a valid plan without prompting. Each
checks the book, input version, file hash and selection again under a write
lock. Neither accepts a standing tool grant or runs over MCP.
