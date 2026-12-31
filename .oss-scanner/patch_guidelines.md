# How we would like patches made

A maintainer reviews and reworks every patch. Aim for one that shows the right
fix clearly. [CONTRIBUTING.md](../CONTRIBUTING.md) and the `AGENTS.md` nearest
to the changed file have the full rules.

## Size and scope

- Fix the root cause where the untrusted value enters or is used, with the
  smallest change that does it. No refactoring, renames or formatting of
  untouched code.
- If the same mistake exists at other call sites, fix it in the helper they
  share. If there is none, list the other places instead of patching them all.
- Fail closed. Refuse ambiguous input with a structured error. Do not guess,
  truncate, or fall back to a less protected path.
- Keep decisions in the Rust core so the command line, desktop, MCP server and
  assistant behave alike.
- No new dependencies, network requests, disk logging or settings. If the fix
  needs one, say so in the report and leave it out of the patch.
- Do not change tax or journal results, the stored data format or export
  layouts without saying so prominently.

## Code style

- Rust only, on the toolchain in `rust-toolchain.toml`. It must pass
  `cargo fmt --check` and `cargo clippy -- -D warnings`.
- Avoid new `unsafe`. Where it is needed, state the invariant.
- Comment only what the code cannot say, such as why a limit has its value.
- Error text must not repeat the rejected input, a path, a URL or a credential.

## Tests

- Add one regression test beside the crate's existing tests. It must fail
  without the fix.
- Never edit frozen goldens or anything listed in `tests/test-data.lock`.
- Tests use temporary folders, no real network and no sleeping. Bitcoin-only,
  synthetic data.

## Commit message

- Against `main`. The subject says what changes for the user, in plain words,
  for example "Refuse workbook entries that point outside the archive".
- Do not describe how to exploit the bug in the message.
