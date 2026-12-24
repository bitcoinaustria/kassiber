# Operator Unlock Broker

The operator broker is Kassiber's terminal-first way to keep an encrypted
project available for a deliberate work session without giving each CLI
process the database passphrase. It is an authorization convenience over
SQLCipher, not a new encryption layer and not an identity system for agents.

## Principal and threat model

The logged-in operating-system user is the principal. Every process running as
that user can intentionally use an active lease. A lease does not distinguish
Codex, another agent, a shell script, or an interactive terminal, and Kassiber
must never claim otherwise.

The broker preserves these boundaries:

- each OS login user has a separate endpoint, peer identity, native credential
  namespace, broker process, and in-memory lease set;
- each canonical project/database has an independent passphrase, lease,
  capability grant, FIFO queue, worker, and ownership lock;
- the passphrase never appears in argv, environment variables, JSON protocol
  frames, logs, diagnostics, status, or command output;
- SQLCipher still protects the database at rest, and broker death, logout, or
  reboot loses every in-memory brokered lease;
- admin operations require a fresh, single-operation authorization and cannot
  be added to a standing lease;
- in-app AI tool consent remains a separate gate after broker authorization.

Same-user malware, a compromised same-user agent, root/admin, debugger access,
kernel compromise, swap capture, and a compromised OS are outside this
boundary. Subprocess buffers, SQLCipher buffers, and Rust strings cannot
provide a truthful deterministic-zeroization guarantee. Kassiber
minimizes copies, avoids serialization and logging, closes descriptors and
connections promptly, and drops references on lock or process exit; it does
not claim that a managed runtime erased every historical memory copy.

## Modes

The selected mode is project-local, non-secret configuration and is shown by
`kassiber operator status`:

- `manual` — each process supplies `--db-passphrase-fd` or prompts through the
  existing controlling-terminal path. No reusable broker lease and no implicit
  credential-store read.
- `brokered` — an operator authenticates once and the broker retains the
  passphrase only in memory for the chosen lease. This is the recommended mode
  for terminal/agent work sessions.
- `unattended` — explicit use of the existing CLI remembered-unlock item in the
  native OS credential store. It requires no continuing user presence and is
  never described as biometric or brokered authorization.

Reusable modes and CLI remembered unlock are accepted only when adjacent
managed settings are bound both to the current canonical filesystem identity
and to the durable `database_instance_id` obtained through an authenticated
database open. An old marker without that binding is reported categorically
as `binding_state=missing` and is effectively manual until password
re-enrollment. A moved/replaced database beside another project's settings is
reported as `binding_state=mismatch`; no credential-store lookup occurs.
Status remains usable and exposes no raw identities. Selecting brokered mode
never falls through to remembered unlock.

New CLI remembered credentials use a database-bound, random-enrollment account
namespace. Enrollment atomically writes the binding, explicit unattended mode,
marker, and enrollment generation only after password verification and v2
credential storage. Path-keyed CLI and shared desktop/CLI legacy items are
cleanup-only: Kassiber never tries or migrates them during status or automatic
unlock. A copy/restore with the same database ID but a different file identity
must be re-enrolled, which gives it an independent credential generation.

## User commands

```bash
kassiber operator unlock
kassiber operator unlock --duration 8h
kassiber operator status
kassiber operator lock
kassiber operator stop
kassiber operator operation status <operation-id>
kassiber operator operation cancel <operation-id>
kassiber operator mode manual|brokered|unattended
kassiber operator touch-id status
kassiber operator touch-id enroll
kassiber operator touch-id forget
```

An explicitly started session defaults to staying unlocked until an explicit
lock or broker exit. A duration accepts human units such as `30m`, `8h`, and
`2d`. The minimum is one minute; there is no arbitrary maximum below the
platform timestamp range. The default is the preferred deliberate work-session
policy and has no timer.
The default cumulative grant is `accounting_decisions`, which includes `read`
and `operator`, so a real review session can resolve quarantine. A narrower
grant can be selected explicitly. `admin` is never a lease grant.

Interactive unlock may prompt on the controlling terminal. `--machine`,
`--non-interactive`, piped calls without an explicit secret fd, and ordinary
commands never open a surprise terminal or GUI prompt; they return the existing
`interaction_required` error with an operator command in the hint.
Its `details.reason` is `operator_lease_required` (brokered, no lease),
`database_passphrase` (encrypted book outside a lease), or
`fresh_local_authentication` (admin or unlock work). The hints tell an agent
to ask the user to run the command in their own terminal, never to collect the
passphrase.

The CLI chat transport is a long-lived streaming daemon session and is not
routed through the broker's finite-operation queue. `kassiber chat` therefore
fails before opening the database while the project is in `brokered` mode. Use
the brokered accounting commands directly, or explicitly lock the broker and
select `manual` mode before starting CLI chat. This limitation does not weaken
the existing in-app AI consent checks. `kassiber mcp serve` is also
long-lived and is refused as a broker operation, but it submits each tool call
as a finite `mcp call` operation, so it works under a lease; see
[MCP](mcp.md).

The desktop can grant an **agent session** for whichever book it has open —
encrypted (`manual`, `brokered`, or `unattended`, from the passphrase of its
own unlock) or plaintext / Demo (`authentication_method: "desktop_plaintext"`,
no passphrase frame, verifying the database is plaintext and failing closed on
encrypted databases) — when the user enables external agents and clicks *Unlock
for agents* or *Allow on this book*. Its capability is the user's External
agents grant (`read`, `operator`, or `accounting_decisions`, never `admin`),
pinned to the active `(workspace, profile)` and any allowlisted preference-file
overrides (`KASSIBER_AGENT_ACCESS_FILE`, `KASSIBER_OFFLINE_PREFERENCE_FILE`,
`KASSIBER_WALLET_BACKEND_LOOKUP_FILE`), with three limits (`agent_scope` in
`status`):

- it admits only `mcp call` operations;
- it admits them only from processes allowed with a control secret the
  desktop sent as a secret frame at unlock (`agent_session_decide`);
- it expires after an idle timeout (15 minutes from the desktop), on top of
  its duration.

A `kassiber mcp serve` process asks for approval with `agent_session_open`
(passing `desktop: true` instead of `data_root` for `kassiber mcp serve
--desktop`, which binds to the single active desktop agent session and fails
closed when zero or multiple desktop agent sessions are open) on a connection
it keeps open with heartbeats. Forward-only desktop MCP bridges also call
`desktop_agent_descriptor` (tool catalog/instructions from the broker's own
build) and `desktop_mcp_call` (broker-validated tool calls without
`expected_build` pin). The broker binds the session
to the peer process id the OS reports for that connection (`SO_PEERCRED`,
`LOCAL_PEERPID`, or `GetNamedPipeClientProcessId`) and to the lease epoch, and
ends it at end of file, after 30 seconds without a frame, or with the lease.
The open reply carries a random session token that every submit must
present, together with the matching process id, so a process that reuses the
id after the server exits is refused. If a terminal unlock replaces the
agent lease before submission, the broker refuses calls carrying the old
session token before queueing or returning a prior operation. At most 8
sessions per project and 16 in total can be open. `status` lists them with their
state and read counts. Denying closes the session, freeing its slot,
refuses that process id for the rest of the lease, cancels the reads it still
has queued, and withholds the results of those that ran (`output_withheld`).

The desktop also asks the broker to grant only if no lease exists, and to end
only that lease (by its `lease_id` from `status`) while putting a previously
`manual` book back into `manual` mode if it is still `brokered` (`unattended`,
plaintext, and Demo desktop sessions pass `preserve_unlock_mode: true` and
never alter on-disk unlock mode). Each of these
is decided inside the project's broker transition, so a terminal unlock can
neither be replaced nor ended, nor lose its mode. The desktop ends its
session on lock, quit, book switch (`ui.profiles.switch`), project switch, or
expiry; see [MCP](mcp.md#books-and-encrypted-databases).

When desktop agent access starts a new broker, that broker exits after
the last client disconnects and a quiet interval passes. It checks every
two seconds and needs two consecutive idle checks with no connections
between them. The same check as `operator stop` protects terminal leases,
running and queued operations, project transitions and pending cleanup.
Agent calls get up to ten seconds from completion for a final status poll.
Cache eviction can shorten this period. Revocation immediately withholds output.

If a terminal also ran commands under its own lease on that broker,
the broker stays available while it holds any of those results, even
after the lease ends. Reading status or requesting cancellation cannot
prove that a command's caller received its output. The bounded cache can
evict results, but it has no time limit. Once all work and leases have
ended, use `kassiber operator stop` to discard the remaining results and exit.
If the desktop connects to a broker already running for the terminal,
the terminal retains control of its lifetime.

On macOS, an enrolled operator-specific Keychain item may authorize an unlock
after Touch ID through the signed desktop app's native LocalAuthentication
path. The broker starts the helper with a broker-created inherited output pipe.
The signed CLI binds broker handoff to the live launcher's verified bundle
identifier, TeamIdentifier, and code-directory hash. Before the broker writes
an enrollment passphrase, it dynamically verifies the spawned helper PID
against that Developer ID requirement; checking only the mutable executable
path is not sufficient. An inherited readiness/release gate keeps the helper
alive and blocks every Keychain action until that live validation completes.
Before any get, store, delete, or status action, the helper verifies that its
parent is the matching production-signed bundled Kassiber CLI sidecar. The
helper checks the live parent process with macOS Security.framework against a
fixed Developer ID Application requirement combining the exact
architecture-specific sidecar signing identifier and the helper's verified
TeamIdentifier. It also validates the bundle path and both static signatures.
It has no caller-selected socket or general
raw-secret "get" action and never returns the passphrase to the invoking CLI.
A failing helper exits 1 with `kassiber native auth: <text>` on stderr; the
broker returns its fixed texts unredacted as `native_auth_failed` messages and
redacts anything else (see [logging](logging.md)).
Production-entitled builds use an item-level current-biometry policy. Unlike
the separate desktop remembered-unlock feature, operator Touch ID has no
preview-build application-level fallback: unsigned/ad-hoc builds report it as
unavailable and use password authorization. Windows Hello and Linux desktop
biometrics are not implemented. Password authorization is supported on macOS,
Linux, and Windows through the controlling-terminal/fd path. Enrollment and
mode changes verify a fresh database passphrase; non-interactive callers use
the command's passphrase fd (or global `--operator-auth-fd` for a brokered
admin command) and never cause a surprise prompt. This fresh verification takes
a temporary project-owner lock, so mode selection and Touch ID enrollment work
from a clean locked state without creating a lease. That owner remains held
through the authenticated mode change or credential-store action, including
failure cleanup.

The first CLI invocation in a login session may have started a broker without
the signed app's native helper environment. A later signed-app Touch ID command
atomically requests an idle broker handoff and starts a replacement that
inherits the helper. If the broker has already exited when the CLI tries
to connect for handoff, the CLI skips the restart request and verifies
the replacement's helper identity as usual.
The handoff is refused while any lease, operation,
project transition, or ownership cleanup is active; lock active leases and
wait for work to finish before retrying. No accepted operation is interrupted
and terminal result caches are the only state discarded with the old broker
generation.

For both handoff and explicit stop, a broker advertising
`generation_bound_restart` in its ping reply accepts `restart_generation`
only for the generation that answered the ping. A successor refuses a stale
request with `operator_broker_changed` before touching its cached results.
An older successor rejects the unknown action. The client never retries
that request as an unqualified restart.

Older clients use `restart_for_native_auth` without identifying the broker
they inspected. A current broker accepts this request only when idle with
an empty result cache. If the broker is idle but still holds results,
it returns `operator_broker_generation_required`. Collect any needed
results, then use the current CLI to stop the broker.
A current client still uses the legacy command when the original
ping came from an older broker. Older brokers cannot enforce this safeguard.

`kassiber operator stop` ends an idle broker of any build that speaks the
same protocol, through the same handoff check, and reports `broker: stopping`;
it is refused with `operator_broker_busy` while a lease or operation is live,
so lock first. It is an admin command. An absent broker is not an error,
including when it exits between the ping and the stop connection. A timeout
or lost reply does not establish that the broker stopped.

## Several builds on one machine

Every Kassiber build run by one OS user (a release app, a prerelease, a
locally built app, a source checkout) shares the one per-user broker endpoint,
and the broker runs its own build's code for every queued child. The broker
therefore names its build in `ping` and `status`: version, channel, a short
commit, whether it is packaged, and a short digest of where it runs from (the
executable for packaged builds, the AppImage file rather than its per-launch
mount, the package directory for source runs). The
digest keeps worktrees and installs apart without exposing a path. This is an
integrity guard against accidental mixing, not a boundary against same-user
code, which can claim any identity.

- `operator unlock`, `operator mode`, and the Touch ID commands refuse a
  broker of another build with `operator_broker_build_mismatch` before any
  secret is sent. The broker names its build in the same reply that asks for
  the secret, so a broker that took the endpoint after an earlier check is
  refused too. A broker without a build identity counts as another build. The
  details name both builds; the hint is to lock and stop it first.
- A broker speaking another protocol version fails fast with the same code
  instead of being retried until the startup deadline. It also refuses
  `operator stop` from this build; stop it from its own build. Builds from
  before this binding speak an older version, so after an upgrade a broker
  they left running is refused until it is stopped from that build or ends
  at logout.
- `kassiber mcp` submits tool calls only to a broker of its own build. The
  request names the required build, so another build's broker refuses it
  before admitting anything; work accepted by a broker that ignores that is
  cancelled and refused.
- Ordinary brokered commands never start a broker. Without one they return
  `interaction_required` with `details.reason = operator_lease_required`. When
  they reach a broker of another build, they are refused with
  `operator_broker_build_mismatch`: the broker names its build before the
  client sends the command line, which can carry secrets (`--token VALUE`)
  and book data, so nothing of the command reaches another build. The
  accepted event carries `broker_build`.
- `operator status` reports `broker_build`, `this_build`, and `same_build`.

Two desktop apps cannot open the same project at once: the second receives
`project_in_use`. A desktop app and the broker can, as described below. A
command that waits past the SQLite busy timeout for a write lock held by
another Kassiber process returns retryable `database_busy` (a denied
`database_busy` result for an AI or MCP tool call) rather than
`internal_error`.

## Endpoint and peer validation

The broker is one process per logged-in OS user.

- Linux uses an owner-only Unix socket and verifies `SO_PEERCRED.uid`.
- macOS uses an owner-only Unix socket and verifies `getpeereid()`.
- Windows uses a local named pipe whose protected DACL grants the current user
  only; after connection the broker resolves the client process token and
  compares its user SID with the broker SID. Remote pipe clients are rejected,
  and overlapped `ReadFile` / `WriteFile` operations use a monotonic deadline
  through `GetOverlappedResultEx`; timed-out operations are cancelled with
  `CancelIoEx` while their buffers remain alive until cancellation completes.

Runtime directories are created without following symlinks, must be owned by
the current user, and allow no group/other access. Named-pipe creation is the
single-instance election on Windows. Unix uses a separate owner-only,
non-blocking startup lock across stale probing, bind, and listen. On both
platforms the client tries to connect to the winner. If its candidate lost
the election and the endpoint is absent, the client retries startup with
backoff within the original deadline, before sending an unlock or command.
If the endpoint disappears after a successful ping, an unlock, mode change
or Touch ID configuration can repeat startup and the build check once before
connecting again. This retry only covers an absent endpoint before the first
request frame. A connection can also close before admission. Once connected,
the client cannot tell whether the broker read the request and never
automatically repeats it after a lost reply.
The launcher waits for each detached child on a separate thread so the OS
can release its process entry if the desktop stays open after a lock.
Stale Unix socket files are removed only by
the startup-lock holder after an ownership/permission check, and listener
shutdown unlinks only the exact socket inode it created.

On Linux, the broker watches logind's per-user state and the owner-only XDG
runtime directory, including the directory's original device/inode identity.
`closing`, `lingering`, or `offline` user state, removal, or replacement of the
runtime directory closes the broker and drops its leases. `online` is kept
alive because it is a valid logged-in but non-foreground user. macOS and
Windows logoff terminate the user process. On Linux systems exposing neither
logind nor an XDG runtime directory, broker startup fails with
`operator_session_lifetime_unavailable`; manual mode remains available rather
than claiming a logout guarantee the platform session cannot prove.

Normal protocol records are length-prefixed JSON. Passphrases use a separate
length-prefixed secret frame bound to a one-use random challenge; secret bytes
are never members of a JSON object. Frames and command arguments are excluded
from logs. The broker admits at most 64 connected clients at once and gives an
accepted Unix or Windows client 30 seconds to finish an individual inbound
protocol frame. Excess clients receive retryable `operator_client_limit`
backpressure;
an idle or partial client therefore cannot consume threads without bound.
Windows named-pipe reads and writes use overlapped I/O with the same monotonic
deadline; a peer that stops reading cannot pin a broker client slot indefinitely.

## Canonical project identity and ownership

Callers select projects through the existing `--project` / `--data-root`
resolution. The broker resolves the database without trusting a display path,
rejects unsafe ownership, follows the final canonical target, and binds the
lease to a fingerprint of the resolved database file identity. Symlink aliases
therefore rendezvous with one lease. Replacing a database file produces a new
identity; moving the same file retains its file identity while the broker is
alive and is re-resolved on the next session.

The admitted filesystem identity is re-resolved again immediately before
worker dispatch, again before child launch, and by the child immediately
before runtime/database bootstrap. Every initialized database also carries a
durable random `database_instance_id` in its own settings table. Unlock records
that identity from the opened connection, and broker children require the same
identity from the database they actually opened before schema migration or
command work. This applies to normal runtime bootstrap and direct SQLCipher
opens used by administrative commands. A queued operation is cancelled rather
than opening a replacement database at the admitted path.

At admission the broker also replaces every caller alias with the resolved
database parent's canonical path in both operation state and the child's
pinned global `--data-root`. No original symlink token survives into queued
argv, so retargeting that alias cannot redirect later no-bootstrap secret or
configuration work.

Unlock, fresh-auth continuations, retained lease state, scope refresh, and the
desktop owner's database open use that same canonical root. The desktop
project-switch path resolves and owns its target once, then verifies and opens
through that resolved root rather than returning to a catalog alias. It closes
a retired connection before releasing that project's ownership lock. A close
failure retains both resources for retry, so a second desktop runtime cannot
acquire the old project while its SQLite connection may still be live.

The broker and desktop daemon take compatible non-blocking project ownership
locks before opening or retaining an unlocked runtime. A shared compatibility
lock blocks older Kassiber versions that used one exclusive owner, while
role-specific locks exclude duplicate brokers and duplicate desktop daemons.
One broker and one desktop daemon may therefore use the same canonical
database concurrently; ordinary and brokered CLI commands remain available
while the GUI is open. A short-lived per-path admission mutex serializes the
role-lock acquisition and opposite-role identity check, so simultaneous
broker/desktop startup cannot mistake the other process's probe for a live
owner or admit different database identities at the same path. One lock set is
keyed by stable canonical file identity, one by each admitted canonical path,
and one is stored locally beside the project database. The global owner
namespace is stored below the OS account's persistent Kassiber runtime
directory, is derived from the account database rather than caller environment
variables, and deliberately ignores broker endpoint/runtime overrides. The
identity lock follows a moved file, while path locks reject a different
database identity at a path still held by either role. Directory and database
symlinks are resolved before policy or ownership decisions. A database with
more than one filesystem hard link is rejected before unlock-mode,
remembered-credential, broker, or desktop ownership routing; otherwise two
path-scoped policy stores could disagree about the same encrypted file.
Short-lived broker child commands run only through the owning project's
serialized broker worker; SQLite continues to arbitrate ordinary database
access between that worker and the desktop daemon.

A conflicting owner is reported with its pid. The lock record names a process
of the same OS user inside a `0700` directory, so the principal could already
read it; withholding it only leaves an operator unable to find the holder.

Passphrase rotation is database-wide maintenance rather than ordinary SQLite
access. It temporarily reserves the opposite role and fails with
`project_in_use` before closing or rekeying anything if another role is live.
Close the desktop project before a brokered rotation, or lock the broker lease
before desktop rotation, then retry. Direct CLI SQLCipher initialization and
plaintext migration reserve both roles for the duration.

Workspace/profile/book selection is made explicit at admission. A brokered
command whose CLI contract declares `--workspace` or `--profile` must supply
each declared scope flag; missing scope fails with `operator_scope_required`.
`context set` must supply at least one scope flag. The broker never borrows a
mutable lease-global context as an authorization default. The child re-parses
the pinned scope inside the selected project, so a later context change cannot
retarget queued work.

## Capabilities

The authoritative exact-path registry is shared by CLI metadata, daemon
routing, and broker admission:

1. `read` — status, lists, searches, balances, report reads, and previews.
   This includes `transfers list --economics` and the optional timeline on
   `ui.transactions.list`. Both use existing book data and cached prices.
2. `operator` — imports, connection setup, sync, live-rate acquisition,
   journal processing, note/tag maintenance, and ordinary exports.
3. `accounting_decisions` — quarantine resolution, reviewed custody/transfer
   decisions, exclusions, classification, and comparable interpretation
   changes.
4. `admin` — secret reveal/backup, passphrase and unlock-policy changes,
   destructive deletes/resets, and credential management.

The first three grants are cumulative. Unknown commands and daemon kinds fail
closed. Admin work always consumes a fresh, challenge-bound authorization for
one operation and does not upgrade the lease.

`transfers list --economics` and `ui.transfers.list` with `economics: true`
use the existing `read` grant. They compare local prices and reconstruct
possible sequences from existing movements. Fetching new prices
requires `operator` and recording a reviewed pair requires `accounting_decisions`.

`mcp call` is `read` as a command, but one command line can run any external
agent tool, so admission classifies it by the tool's own capability (the
registry entry of the daemon kind it executes, as `call_capability` in
`crates/mcp/src/tools.rs` derives it), raised to any `--grant` the call claims; a claimed grant lets a
read refresh journals, so the lease must cover it too. The worker then runs
the call with no more than that. No agent tool is ever admin-class.

Backend connection setup is deliberately `operator` work, including creating
or updating an endpoint and submitting a new caller-supplied token. This lets a
granted work session connect and sync the project's accounting sources without
another prompt. It does not authorize reading a token already stored in the
project or deleting the backend: `backends reveal-token` and `backends delete`
remain `admin`. Because every same-user process may exercise the standing
grant, an operator lease should be granted only when routine import, sync, and
connection-configuration changes are acceptable for that session.

`backup import --install` is not brokerable. A queued destructive restore could
otherwise retarget either its destination or global project symlink after
validation, outside the inherited ownership handles. Backup import may still
decrypt and validate into a staging directory through a fresh-authorized
broker operation. Installing it requires locking the lease, selecting manual
mode, and explicitly running the restore for its destination.

## Queue and operation semantics

Each project has one bounded FIFO queue (64 admitted operations). Different
projects have independent workers and can run concurrently. Capability and
lease validity are checked at admission and again immediately before dispatch.
Fresh admin authorization has a 60-second monotonic dispatch lifetime; an admin
operation that waits longer is cancelled and its staged secrets are wiped.
Queue overflow returns retryable `operator_queue_full` with the limit; it never
pretends the operation was accepted.

Every accepted operation has an opaque id and one of these states:

- `queued`
- `running`
- `completed`
- `failed`
- `cancelled`
- `result_unknown`

The broker keeps at most the latest 256 terminal operation/result records and
16 MiB of retained result text in RAM, ordered by completion time and pruned on
both admission and terminal transition. It also keeps 1,024 bounded
request-binding tombstones containing only a project id and request
fingerprint: replaying a recent evicted operation id returns `result_unknown`
and can never execute the command again. Queued and running records do not
consume the terminal-result budget. Reconnecting clients can query retained
results or cancel queued work.

An individual result that cannot fit safely in the 8 MiB IPC frame is not
truncated into plausible machine output. Its operation keeps the truthful
terminal state and exit code but returns `output_available: false` with the
typed `operator_result_too_large` contract; stdout/stderr are discarded. The
caller must narrow the query or use a file export, and must reconcile a
mutation before retrying it.
A client disconnect does not cancel accepted work. Running cancellation is
advertised only where a command has a cooperative cancellation contract;
otherwise cancel returns an accurate `not_cancellable` result.
If Ctrl-C arrives during a CLI status poll, the CLI delivers any final
result that poll returns. It requests cancellation if work is still pending
or the connection drops during the poll. Without Ctrl-C, a lost connection
still reports `result_unknown` with reason `broker_unreachable`.
If the submission reply is lost, the CLI uses a final result recovered
during reconciliation directly. When reconciliation can only report an
unknown outcome, it leaves the retained status for explicit inspection.

Lock or expiry immediately drains and cancels queued work, wipes its staged
secrets, and releases queue capacity. A running child is allowed to finish or
roll back normally, after which the broker drops the retained passphrase. A
client waits by polling operation state without a fixed total timeout, so an
accepted mutation is never converted into a false terminal failure merely
because a UI deadline elapsed.

Each operation runs in a short-lived direct CLI child. The lease passphrase and
any command-specific fd/stdin secrets cross inherited anonymous pipes, never
argv, environment variables, or JSON. Unix uses an explicit inherited-fd list;
Windows uses an explicit `STARTUPINFOEX` handle list and raw inherited handles.
The child eagerly drains and caches its lease pipe after project binding and
before command dispatch. The parent feeds all secret pipes on a dedicated
thread while concurrently draining child stdout/stderr, so platform pipe
capacity cannot deadlock a later command-specific secret handoff.
The submitting client also sends its working directory and whether its own
`KASSIBER_NO_EGRESS` kill switch is set. The admitted operation binds both,
including in the replay fingerprint, so a reused operation id must repeat the
same caller context. The broker and its children are launched from the
directory of the running `kassiber` executable (never a client's directory),
so an agent's repository cannot shadow anything the child loads before the
lease pipe is read. It changes into the caller's directory before dispatch, so
relative `--output`, `--file`, and proposal paths mean what they meant to the
caller; a vanished directory fails the operation rather than falling back.
The caller's egress kill switch can only tighten the child's environment.
The broker advertises this in `ping`; against an older running broker the
client refuses a no-egress caller (`operator_broker_outdated`) and warns that
relative paths resolve in the broker's directory.
No-bootstrap children then authenticate and close the canonical database as a
preflight, enforcing the queued durable database identity before even a
credential-store-only or staged-backup handler can run.
The worker child inherits duplicate broker-owner handles. If the broker dies,
the OS therefore keeps broker ownership exclusion in force until the orphan
child exits; a replacement broker cannot overlap it, while the desktop may
continue through its separate role lock. The broker and its workers re-exec
the same `kassiber` executable: the broker through the hidden
`--operator-broker-server` entry mode, workers with the queued command's argv
and `KASSIBER_OPERATOR_CHILD` set. POSIX uses duplicated `flock` file descriptions; Windows opens
compatibility files with read/write sharing so the two new roles can coexist,
while role files allow read-only probes but reject a competing writer. This
also conflicts bidirectionally with older share-mode-zero owners. Inherited
duplicates preserve those open-file reservations rather than relying on
process-owned byte-range locks.

The operation id includes the broker generation. If a client asks a restarted
broker about an operation accepted by a dead generation, the answer is
`result_unknown` with a reconcile-before-retry hint. Kassiber does not claim
exactly-once mutation delivery across broker or worker crashes.
Unproven nonzero exits from mutating/admin children are likewise
`result_unknown`; only read-only child failures are safely reported as
`failed`. The brokered CLI surfaces these states to machine callers. In
`--machine` mode it writes one `operator.operation.accepted` JSON line with
the operation id to stderr on admission. A child's own envelope passes through
stdout unchanged. When the child produced no output, `cancelled`, `failed`,
`result_unknown`, and oversized results become typed error envelopes
(`operator_operation_cancelled`, `operator_operation_failed`,
`operator_result_unknown`, `operator_result_too_large`) carrying the operation
id and state. Every brokered passphrase-rotation attempt revokes the old lease and
cancels its queued work after the child exits; this also covers a rekey that
succeeded before a later acknowledgement/invalidation failure, so status never
advertises an unusable stale secret. A live desktop owner prevents the child
from starting the rekey, leaving both the desktop connection and old database
passphrase usable.

The desktop app's daemon calls likewise have no arbitrary accepted-operation
timeout. They wait for the exact request-id terminal record
or explicit process/transport failure; test-only supervisors may inject a
deadline to exercise late-response handling.

## Logging and audit

Unlock, lock, expiry, rejection, queue admission, dispatch, and crash state use
the existing bounded RAM-only log policy with insert-time secret-floor
redaction. No generic durable broker log or activity table is created. Durable
accounting audit continues to come from transaction edit history, custody
revisions, filed-report snapshots, and the domain-specific provenance written
by the operation itself.
