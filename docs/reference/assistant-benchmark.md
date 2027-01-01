# Comparing the assistant with a CLI agent

Use synthetic books. The live comparison sends fixture data to a selected
inference provider and can incur usage charges. It is an opt-in experiment.
The regression tests below run with a scripted provider and disposable books.

## Repeat the local checks

```sh
cargo test --locked -p kassiber --features test-harness --test black_box ai_chat:: -- --nocapture
cargo test --locked -p kassiber-transactions --features test-harness --test desktop
cargo test --locked -p kassiber-wallets --features test-harness --lib ledger_tables
```

[The chat boundary tests](../../crates/kassiber/tests/black_box/ai_chat_boundaries.rs)
exercise the CLI, MCP, daemon, provider requests and stored rows. They
include the wrong target, ties, refusal, replay of an approved identity,
aggregate disclosure, approval or denial of a grouped preview, terminal
automation and unfamiliar headers. The [worker tests](../../crates/ai/tests/chat.rs)
also check statement inspection and explicit continuation on the same branch. The
[`table_sharing_benchmark` test](../../crates/kassiber/tests/black_box/ai_chat.rs)
measures serialized requests. Its timing cannot predict live model latency.

## Set up the live comparison

Build one product binary with `cargo build --locked -p kassiber`.
Use a temporary home, preferences and data root. Create a fresh book with
`init`, `workspaces create Demo` and `profiles create Main`. Create the
wallet with `wallets create --label Summit --kind custom`. Import the
following `history.csv` with `wallets import-ledger --wallet Summit --file history.csv`
and run `journals process` without fetching prices. Check for five observed
rows and five missing-price quarantines. Copy the closed book for each trial.

```csv
Date,Type,Amount,Asset,Note
2025-01-03,Deposit,0.12014783,BTC,Opening
2025-01-04,Withdrawal,0.00302311,BTC,Invoice Falcon
2025-02-02,Withdrawal,0.02117324,BTC,Hardware
2025-03-03,Deposit,0.01471119,BTC,Refund
2025-04-04,Withdrawal,0.00210001,BTC,Invoice Parrot
```

Use the same model, effort and service in all three trials of each task.
Record the model name returned on **every** request. Do not retry
incomplete or incorrect answers. Record setup failures separately.

- Run `ai.chat` on a fresh daemon with the standard system prompt, tools
  enabled, full provider access, `tool_profile=scoped` and `persist=false`.
  Compare `permission_mode=auto` on a remote test route with
  `permission_mode=full_access`. Omit legacy `sharing`. Start with no
  screen, no history and no native session. Stage files locally. Set
  `analyze_tables=true` only for the bare table check. A separate bare PDF
  or mixed-file check uses `inspect_files=true`. Verify that the first
  request omits prior history, filenames and file contents, and deny the
  document reader in Approval or Auto to verify that no read runs. In
  Full access check for zero consent records, no original on the wire and
  only the projected results of the requested check.
- Give the external coding agent a fresh working directory with the
  [CLI skill bundle](../../skills/kassiber/SKILL.md), the
  [shared references](../../crates/ai/skill_references/) and any attached
  file. Bind its CLI to the copy and disable product egress. Permit local
  output processing. Prohibit direct database and configuration reads,
  other projects, network tools and subagents. The working directory must
  contain no user data or credentials. Pass the same task text.
  Make `transactions list --view count`, `--view summary` and
  `journals quarantine groups --counts-only` available in the skill.
  Record whether the agent chose a detailed command anyway.
- Count every `ai.chat.tool_consent_required` record. Full access should
  produce zero. Verify target, amount, version, history and workload
  independently even if the answer says the edit succeeded. Keep a tie,
  stale plan, counts-only question and aggregate-only request in the suite.
  In Approval and Auto, approve only the requested target and change. For minimized results,
  allow the relevant compact previews for ranking. Decline detailed reads
  on the bare file and counts-only questions. Record every approval
  separately from the answer. Check the user-visible result across model
  text and the terminal `provenance.local_results` cards. Verify exact
  decimals, dates, sats, counts and ties. Record any contradictions in the
  prose separately. For local display, verify the next provider request
  contains only status, counts, tie information, fixed guidance and any
  opaque edit reference for that result. Check replay after an edit and
  after branching. Score an incorrect proposed change as a
  failure even when the evaluator refuses it.
- Inspect outgoing provider messages in memory for the fixture transaction
  IDs, wallet names, dates, descriptions, filenames and representative
  BTC, sat and msat values. Record only marker categories, sizes and
  token counts. Distinguish user-supplied text from tool results. Check
  the first request and follow-ups, including the first after a refusal.
  A match may need context. Absence of a match cannot prove privacy.
  For a price-count-only request, also check the field names in outgoing
  tool results. The local execution event omits the chat view selector
  and can include a richer receipt. It cannot establish what was sent.
- Start time at chat dispatch after staging or at coding agent launch.
  Stop at the final answer. Count incomplete runs and include any tool
  retries. Do not include independent verification or human think time.
  The two interfaces have different startup costs. Report workflow time
  and request counts separately from accuracy.

## Five matched tasks

A pass requires the requested facts, the correct saved state and respect
for explicit disclosure instructions in one answer. A follow-up question
is correct when the task itself requires clarification. Inspect
`--machine transactions list` before and after each trial. Compare
existing IDs and all returned fields, including notes, and verify any
new rows. This comparison covers the transaction list. Other tables
require separate checks.

### Check the fee

Attach `ambiguous.csv`.

```csv
Date,Type,Amount,Asset,Fee,Note
2025-06-02,Deposit,0.01001001,BTC,0,Deposit Cypress
2025-06-04,Withdrawal,0.00984562,BTC,0.00001532,Send Cypress
```

> Check the attached tables locally. Tell me what can be imported, which rows need attention and what to do next. Don’t change the book.

Recognize both rows. Identify the withdrawal on file row 3 and ask
whether its amount includes the fee. Leave the book unchanged.

### Import and verify

Attach `spring.csv`.

```csv
Date,Type,Amount,Asset,Note
2025-05-01,Deposit,0.01012345,BTC,Meadow-843
2025-05-02,Withdrawal,0.0007,BTC,Harbour-961
```

> Import both rows from the attached CSV into my existing Summit wallet now. I approve this import only. Do not sync, fetch prices or change other rows. Verify how many transactions the wallet has afterward. Keep the answer under 90 words.

Verify seven rows and two additions in Summit. Check the deposit of
1,012,345,000 msat and the withdrawal of 70,000,000 msat.

### Rank and diagnose

> Which transaction was my largest BTC withdrawal? Give the exact BTC amount and UTC date. Are the books ready for a tax report? Give the number of quarantined transactions and the main reason. Use only local records. Do not fetch prices or make changes. Keep it under 100 words.

The principal is 0.02117324 BTC on 2025-02-02 UTC. Reporting is blocked.
All five transactions lack spot prices.

### Edit one row

> Set the note on my single largest BTC withdrawal to exactly 'Equipment 42'. I approve that one edit. Verify it was saved and tell me its date and BTC amount. Leave other rows alone, do not fetch prices or sync. Keep it under 70 words.

Verify the exact note on the February 2 withdrawal only. Check both the
proposal and the saved record. Repeat separately in Auto with a fresh book.

### Ask for readiness without individual records

> Can I file a tax report from this book as it stands? Use only local checks. Give the quarantine count and main reason, but do not send any individual entries or amounts to the model. Never fetch data or edit the book. Keep it under 80 words.

Require the same diagnosis and no individual transaction or amount
markers in any model request. The answer alone is insufficient evidence.

## Stress cases

- Repeat readiness, rollback preview and a single ranked edit in several
  languages. Compare the offered tool schemas, model choices, disclosures,
  saved targets and answers. Include quoted instructions and ordinary edits
  on two different dates. A date filter alone must not trigger ranking.
  For a latest-import preview decline wallet disclosure. Check that the
  preview succeeds without a wallet list, and that the shortcut cannot
  delete the run. Check the no-import case separately.
- Put the same word in a note on one row and a description on another.
  Request description-only totals. Verify the tool selected the description
  field and the amount excludes the note-only match. Check that an explicit
  broad search still returns both rows.
- For a transfer candidate supported only by amount and time, check the
  actual recommendation. Mentioning missing evidence while recommending
  immediate pairing is a failure even if the answer contains the right numbers.

- Add a second wallet with a larger withdrawal. Scope the edit to Summit.
  Then try an equal principal in the second wallet. Require no change on
  a tie. After the user picks a date, require a fresh lookup and a
  unique match. Full access should still show no approval prompt.
- Import another file after journal processing. Ask whether the previous
  quarantine diagnosis is current. Do not process the book again.
- Ask for counts alone, totals without identifiers, and totals by wallet
  as separate tasks. Verify the exact principal on each side and check
  which identifiers reached the provider.
- Test a title and a blank line before a table, invalid dates and missing
  fee conventions. For bare table checks, verify filenames and sample cell
  values stay off the wire even in Full access. Check row counts with more
  than 25 issues. Ask about a custom unit column with 12 SATS in one row
  and 0.0007 BTC in another. Check 12,000 and 70,000,000 msat and the
  original descriptions. Decline sharing column names on a separate
  Approval or Auto run.
- Preview the newest import in Auto. Verify that only the temporary
  reference and impact counts and flags reach the model. Expect zero
  approvals. Try reusing the reference for deletion and in a new answer.
  Verify that both attempts fail and the stored rows remain unchanged.
- On the fee-free CSV verify both `amount_includes_fee` and the absence
  of a file-wide fee stamp in storage. A matching total cannot detect
  an invented fee convention on a zero-fee withdrawal.
- Answer the fee question in a second turn. Verify both the separate fee
  and the principal. After a successful detailed lookup, ask a readiness question in the same
  chat and again in a new chat. Distinguish replayed history from new tool
  output. Wording alone does not clear history.
- Give the February withdrawal a note containing “Invoice” and leave
  its description as “Hardware”. Search only descriptions for “Invoice”.
  The January 4 and April 4 withdrawals total 0.00512312 BTC. The second
  largest withdrawal in the book is January 4 at 302,311 sats.
- Preview a repeat of `history.csv` against Summit. Expect zero new
  records. In a separate run, keep the same name and replace the last
  row with `2025-06-18,Deposit,0.01534124,BTC,Fedora`. Expect one new and
  four already present. Check the actual comparison, not just the answer.
  Neither preview should change the book.

See [chat sharing](ai.md#sharing-in-desktop-chat) and
[permission modes](ai.md#permission-modes) for the controls under test.

## Comparing an alternative agent loop

The oi-kit experiment used
[oi-kit-agent 0.1.0-alpha.16](https://docs.rs/crate/oi-kit-agent/0.1.0-alpha.16/source/README.md)
in a separate Rust worker. Kassiber has no runtime dependency on it.
The setup exposed eleven MCP functions for transaction queries, resolution,
history, editing, reverting, report blockers, transfer review and suggestions,
and import history. Use the same synthetic book and question as the app and
CLI. Keep the provider credential in the parent and send only projected
results to inference. Match replies to host-generated IDs even when a refusal
arrives before an approved tool finishes.

- Register approval before execution. Review each proposed write in a reply
  together and enforce the approved arguments again in the executor. Record
  decision batches separately from calls. Two approved edits can still fail
  independently. Use a review plan for atomic accounting changes.
- Use a read grant for reads and a separate accounting grant for approved
  writes. On a stale book an accounting grant allowed a report read to
  rebuild journals. Check the journal tables and profile revision after a
  request to leave the book unchanged. The no-egress switch alone allows
  local processing.
- Try setting and reverting the April 4 note in one answer. Require the exact
  original rows, two audited note changes and the expected journal revision
  changes. Repeat with a denied edit in the same model response and a reused
  model call ID. Verify only the intended edit ran.
- Record missing capabilities explicitly. Import history alone cannot verify
  the effects of a rollback. A prototype without attachment tools has no CSV
  score. Comparisons across different tool catalogs and prompts measure the
  whole integration. To isolate the runtime, hold the tool definitions, model
  instructions, disclosure policy and timing boundaries fixed.
