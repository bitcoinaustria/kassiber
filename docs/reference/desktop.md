# Desktop Reference

Kassiber's desktop app is a native Rust UI built with
[Rune](https://github.com/anomalyco/rune), in
[`crates/kassiber-desktop`](../../crates/kassiber-desktop/README.md). It runs
the Rust `kassiber` binary as a long-lived sidecar daemon over JSONL, like the
CLI's other front ends, so the desktop and the CLI share one accounting core.
The crate is its own Cargo workspace (the root workspace excludes it) and
reads its translation bundles and integration logos from `assets/` at the
repository root.

```bash
cargo fetch --locked --target host-tuple --manifest-path crates/oi-worker/Cargo.toml
cargo build --release -p kassiber                       # the daemon, from the root
crates/kassiber-desktop/scripts/run.sh --data-root <a disposable book>/data
crates/kassiber-desktop/packaging/ci/rune-checks.sh --skip-scenes   # fmt, clippy, tests
# macOS packaging needs the CLI and its separately signed worker.
scripts/build-rust-cli.sh --target aarch64-apple-darwin --output target/mac-cli
crates/kassiber-desktop/packaging/macos/build-app.sh --kassiber-bin target/mac-cli/kassiber --unsigned --output <dir>
```

The crate's [README](../../crates/kassiber-desktop/README.md) covers headless
snapshots, scenes, fixtures, the parity harness and packaging.

The Tauri 2 + React shell it replaced was removed; commit
`1c8065d4b676675076a8ca593963e2d4a121b43b` is the last that contains it. The
[original stack decision](../plan/01-stack-decision.md) and
[desktop plan](../plan/04-desktop-ui.md) are kept as history.

The desktop shell is an alpha. It already uses real daemon-backed
paths for the main setup, review, report, export, assistant, and diagnostics
workflows, but the CLI is still the most complete and scriptable control
surface. See [../quickstart.md](../quickstart.md) for the end-to-end
workflows and [machine-output.md](machine-output.md) for the JSON envelope
contract the shell consumes through the daemon.

**Settings → Extensions** runs [native extension pages](extensions.md#native-desktop-pages).
Drop one local `.wasm` file onto the import area or choose **Import extension**.
Under **Create with AI**, copy a starter request for the Assistant or the
request plus the SDK guide for a coding agent. Both copy locally. Read the warning,
compare the hash with a trusted source and review possible access. Choose
**Cancel** to discard it or **Open despite risk** to show the extension's
controls for this session. Neither action runs the extension. Expand
**Permissions and package details** to review access again. Choose **End session**
to clear the package and inputs. A form
shares only the displayed form values, one selected file or no input. The
page cannot open the book or initiate network access. The extension supplies
its own labels and results, which remain in their original language.
Typed record actions use a separate history picker and masked passphrase.
**Open history** requires an existing file and **New history** requires a
fresh path. The host checks both at preview and again at confirmation.
Review the selected fields, exact record and destination before appending.
Choose **Manage history** to export an invoice or sale, recover the full
plaintext archive or erase a record and its children. For large groups the
review shows counts by action and the hash of the complete group. Use
`ext erase` without approval to inspect every row privately. Review the exact
destination and confirm invoice terms separately. For **Upgrade history**,
inspect a candidate with a synthetic probe and review both the permissions
and the proposed copy. The original file stays independent.

If Kassiber writes the file but cannot confirm that it will survive a crash,
the warning shows the affected path. Check that file before making another
copy. For an append or erasure, reopen the history and check its records
before repeating the action. This applies even to the first entry in a new
history. The previous approval is cleared.

Closing Settings or ending the extension session does not cancel a write
you already approved. If you leave before it finishes, return to **Settings
→ Extensions** in the same book to see the action, path and status. Wait for
the result and check the file before choosing **Dismiss status**. If the
connection was interrupted, the result can be unknown. In particular, a
plaintext export might already exist. Quitting the app clears this status.

The desktop starts in the operating system's primary language, with English
as the fallback. It supports English and German (Austria, Germany and
Switzerland). Choose a language during setup or in Settings → Appearance
to keep that choice across launches. Select **System** in Appearance to
follow the operating system again. The CLI and daemon stay in English.
The desktop translates their stable codes. See [i18n.md](i18n.md) for the
translation workflow and [i18n-glossary.md](i18n-glossary.md) for Austrian
German terminology and the informal `du` register.

Choosing **Assistant** in the sidebar, search or the native menu expands
the right panel over the current page. An Assistant deep link does the same.
**Restore panel size** or Back returns to the underlying page with its filters
intact. The chat, draft and scroll position stay in the same panel.
The Assistant tab's **…** menu includes History and, before a saved session
starts, Incognito. Once there are messages, it also offers Export and Clear chat.
You can edit a question in either size.

The button next to the lock in the upper right and Mod+I toggle the side
panel. They work with **Use the assistant** turned off. The panel restores
the last available tab, including any open transaction and unsaved edits.
With no tab to restore, it opens the assistant if enabled. Otherwise
**Quick access** offers Review (Q), Smart Import (I) and Transactions (T).
Choosing a page closes Quick access. The chat tab and composer stay hidden
and the panel makes no AI requests while the assistant is off.

The panel docks beside the page and gives the page at least 480 pt.
Review opens its full page. Changes (recent edit history with undo) and
Logs (the redacted in-memory log) open as tabs only with developer tools
on. Turning developer tools off closes those tabs. A transaction a page opens is that page's
preview tab (in italics), replaced by the next one the page opens. Double-click
the tab or right-click it and choose **Pin tab** to keep it open. Shift+F10
opens the same menu on a focused tab. Choose **Close tab** to close either a
preview or a pinned transaction. Pinning or closing a background tab keeps
the current tab in front.

Drag a transaction tab onto another transaction tab to reorder them.
Right-click a tab to close the other transaction tabs or those to its
right. Both commands keep tabs with pending edits or operations open.
Ctrl+Tab and Ctrl+Shift+Tab move through the open panel tabs. When a
tab has focus, Left and Right do the same.

Closing a detail returns to the tab it was opened from. A tab's icon turns
into its close mark on hover; a middle click or Delete closes it too, and
only that tab. `+` in the tab bar adds a surface, and a panel whose last tab
closed shows a launcher of them instead. Each launcher row answers to a
single key (A for the assistant, Q for the review queue, H for Changes, L for
Logs, D for the latest detail) while no field, dialog or menu has the
keyboard; a row that cannot open says why. The title-bar toggle shows and
hides the panel and keeps all its tabs, including transaction details and
their unsaved edits, for when it reopens; explicitly closing a detail that
opened the panel closes it again. Reopening does not repeat a public graph
lookup without another explicit request. Mod+I toggles the panel and
remembers its active tab. The tab bar's maximize button gives the
panel the whole page column. In an expanded chat, messages and the
composer share a centered column up to 48 rem wide. The assistant
remembers its own width when you drag the panel's left edge.
Custom [charts in chat](ai.md#visuals-in-chat) appear inline in both
layouts. Switch between lines and bars, hover to read exact values,
expand the chart or use **…** to view the table or copy CSV.
Hiding sensitive data hides the whole local chart, including its labels.

Below 1024px the unexpanded panel appears as a sheet. It slides in
from the right (always leaving a 48px strip in view) on a dimmed, softly
blurred backdrop and is modal (focus moves in, the page is hidden from
assistive tech, Escape, the backdrop or its close button hides it, and focus
returns to where it was). While the assistant is not in view,
Settings → Appearance chooses a composer, a slim launcher, or nothing
below the page; either bar takes its own layout space. A tool approval the
assistant asks for is a row in the conversation; it opens the panel once, and
if the panel is closed again a notice under the page keeps it one click away
until it is answered (see [AI](ai.md#tool-use)). The expanded Transactions
table holds the whole column: the panel (unless a detail opened from the
table) and bar stay out of view there, and the shortcut, the title-bar toggle,
Ask about this, a page's handoff, a tool approval or a failed turn (whose error
shows only in the panel) leave the expanded table and show the panel. Opening
or mounting it reads only
local configuration; nothing reaches a provider until the user sends. A conversation belongs to the book it
started in, so opening another book starts a fresh one. "Ask about this" on a transaction row, its detail (which stays open as the
Details tab while the assistant comes forward), or a quarantine cause pins
that record as typed screen context and prefills a question without
sending it; see [AI](ai.md) for the screen-context contract.
The composer's toolbar holds the attach button, one model picker and send.
The picker carries the model, its reasoning level, the speed toggle and the
chat's permission mode in one popover (see
[AI](ai.md#in-app-surface)).

The Overview's **BTC activity** chart has two views, and the app reopens the last one.
**Balance** shows the holdings with every activity dot on them; a dot's size
stands for what came in or went out, so moves between own wallets and swaps
stay small. The average cost is drawn under it on the price's scale, and the
legend adds the price and the portfolio value. The app remembers the legend's
switches for each view. **Price** shows
the BTC price over the range with its high and low, and puts receipts and
payments on the line where they happened. Moves between own wallets and swaps
stay out of it. Its header shows how the price moved over the range and splits
the change in the holdings' value into what the price did and what coins
coming in and going out did, each day valued at its close. The view reads only
the prices the book already stores. A book without any price keeps the
balance.

The full window leads with one figure, the price or the balance, and its change
over the range. The range's other figures are a line under the plot. Columns at
the foot of the plot show what was received and sent per day, week or month,
depending on the range; hovering names the period and its two amounts.

The hover card starts with what the view is about: a day's holdings and their
value, or its price and how far that is from the average cost. A transaction's
card has its amount and value, the price, wallet, counterparty and fee, and the
holdings after it. It names the status only while the transaction is pending,
failed or in review; pressing the dot opens the transaction with everything
else.

The app talks only to its daemon. It resolves the binary from `--kassiber-bin`
or `KASSIBER_BIN` when set, then the bundled sidecar, then, only in builds with
the `tooling` feature (every debug build and `scripts/run.sh`), the checkout's
`target/release/kassiber`, then `target/debug/kassiber` (`KASSIBER_REPO_ROOT`
can name another checkout). It only looks for those files; it never runs a
probe. Without an explicit data root it runs the CLI's default-root migration
first and starts no daemon if that fails (`src/daemon.rs`).

The bottom-right notification shows a loading indicator while Kassiber
prepares an export and its QR code. Preview requests skip this work. A
transaction confirmation uses the exact previewed PDF bytes and creates
the QR in a background task only after the user saves the PDF. Once
the export finishes and any Save As dialog closes, the notification offers
Open for the saved report, including PDFs with an in-page receipt. A separate
action opens the check QR when available. It supports unsigned file comparison.
An export failure has no Open action.

**Reports → Verify report** and **File → Verify Report…** open the native
picker. The check reads no book, so the menu entry works on the start and the
lock screen too; locking, unlocking or opening other books ends it. A
background task compares
the selected PDF (up to 128 MiB) against its own embedded comparison code,
even for a different book. It never renders the file, follows a link, sends a
daemon request or places its name in the result. A match establishes internal
consistency only. A missing code, unreadable file and mismatch have distinct
results. For any original companion PNG, select the image and then the
original file or folder (up to 128 MiB in total). The standard build reads
the QR locally. An unsigned code can only produce a comparison result.
If the PNG carries a proof, it must be valid and agree with the visible QR
before the app asks for the export.
The packaged app saves a comparison code by default. Choose
**Include Kassiber Proof** to add a [Kassiber Proof](kassiber-proof.md) to one
save of a full report, an E 1kv PDF or a source-of-funds PDF. Its info icon says what the
proof covers. Changing the scope clears the choice, and the option is missing
when the program `kassiber-proof` is not beside the app. The progress
notification remains until proof creation finishes and counts the real time.
It can be expanded to show an animated black hole in the dawn light's inks.
The falling digits are made up: the artwork reads no book, report or prover
data and shows no progress. Its ending plays only after a proof was made.
Reduced motion shows a still picture and no ending. Verify checks the proof
and the file, and compares the three realized summary figures of a tax report
with the proven totals.

The disclosure control takes priority while an identifier grant is active.

Report exports open with the system's default app only when the exporting flow
itself just wrote the file, and only for document types Kassiber exports; the
same confirmation can reveal the file in the file manager (`src/toastopen/`).
Attachment and source-of-funds links open in the system browser only as
absolute HTTP or HTTPS URLs with a host and no embedded credentials
(`external_url` in `src/txdetail/actions.rs`); explorer links are built from
the configured explorer and are HTTP(S) only. Headless runs open no files or
links.

The Welcome screen can open existing local books: the native folder picker
(Rune's file dialogs) opens near the default state root, accepts either a
project folder or its `data/` folder, records the approved data root, restarts
the daemon with that `--data-root`, and then lists local books by
workspace group (`src/onboarding/projects.rs`). Only an approved data root is opened
again. On the opening card, expand the folder name to check the full
path. **Choose another folder** opens the native picker there. Cancelling
keeps the previous selection and filter. If you select an invalid folder,
you can select the original folder again without unlocking it a second time.
After unlocking, select a book by name. With five or more books, search by
book or group. SQLCipher databases must be unlocked before book names can be read
because the internal workspace/profile rows live inside the encrypted
database. If the list fails to load after a successful unlock, **Reload books**
retries the read. If the daemon requests authentication again, the picker
discards the previous list and pending selection and asks for the encrypted
file's passphrase again. The folder picker rejects an incomplete database
header before asking for a passphrase. Closing an opened folder returns the
daemon to the launch's own root.

Release desktop packages bundle the Rust `kassiber` binary as a
`kassiber-cli-<target triple>` sidecar, with the AI provider broker beside it
([Rust packaging](rust-packaging.md)). macOS keeps it at
`binaries/kassiber-cli/kassiber-cli-aarch64-apple-darwin`, the location and
signing identifier of the earlier one-dir sidecar, which the Touch ID
helper's identity check and existing Keychain items rely on; Linux and Windows
ship it flat under `binaries/`. A single native executable has no one-file
extraction and no per-launch dylib re-validation.

At runtime the supervisor prefers `KASSIBER_BIN` when it is explicitly set,
then the bundled sidecar from the app resources (one-dir candidate first), then,
in `tooling` builds only, the checkout build above. A missing binary is a
`daemon_binary_missing` error. The same `KASSIBER_BIN`
override applies to installed-app CLI forwarding. In packaged builds the
update check, downloader and local verifier always use the sidecar inside
the running package. They fail if it is missing or resolves elsewhere.

The title bar's network button opens **Connections**: a short list of the saved
servers and the price source. Up to five are listed one by one. More show as one
line per kind (Bitcoin, Liquid, Lightning, BTCPay, exchanges, prices) with the
number of further servers ("+9"). A line has one dot, for the last check: red for
a server that did not answer, green for one that did, none before a check. A kind
with an unreachable server comes first.

Resting the pointer on a line opens a card to its left with everything else:
whose each server is, its state, address, protocol, proxy, wallets (hidden by the
privacy modes as elsewhere) and last error. The list itself does not move.
A press opens a server's own settings page, on the line or in the card; on a
kind's line it opens the card. From the keyboard, focusing a line opens its card, Left or
Right moves between the two, and Up and Down move within the card. Where the
window has no room for the card, a press shows the same content under the line.

Whose a server is stands in the card as a fact, without a warning in the list or
the title bar: many do not mind, and a server of the user's own does not mean
that nobody watches the line to it. Where a wallet asks a Bitcoin or Liquid server
run by someone else, without Tor or a proxy, the card offers **Add your own
server**. The server's own page takes a proxy and whose it is. Settings → Privacy
lists all third-party services. All of it comes from saved settings; only **Check
connections** contacts the servers, and it does not contact the price source.

The 40 pt title bar aligns the page title with the content beside the expanded
sidebar. Navigation and history stay on the left. Refresh, notifications,
privacy, network, lock and the optional side panel stay directly available.
**More actions** beside the page title offers the display currency and theme. On Overview it also
offers layout editing and, for connected books outside the demo, adding a
connection. Search stays at the top of the sidebar. Support and Extras scroll
with the page links, keeping Settings and the book switcher at the bottom.
The switcher searches open books, their groups and other sets’ public names.
Use it to switch books or sets, manage books or try a demo.
In **Manage books**, double-click the open set’s name (including **Default**)
or right-click and choose **Rename book set**. Keyboard users can focus the
name and press Enter. The public name appears before unlock. Changing it
leaves the folder, database, passphrase, groups and books unchanged.
In **Manage books**, **New set** locks the current session and starts setup
for a separate database. Choose the set name, first book and encryption.
**Add book** uses the open database. Its books share one unlock, including
books in different groups (workspaces). A group organizes books within a set.
Selecting another encrypted set asks for that set’s passphrase before listing
its books. A demo or a launch pinned to a data folder omits **New set**.
A padlock on a folder means its database is encrypted. With five or more
books and other sets combined, search filters open groups and books by
name, tax policy, country or currency. Closed sets match only their public
names. Selecting a book row opens it. Right-click any book to see its actions
without switching books, or hover or tab into the row and choose **⋯**.
**Rename** changes only that book’s name. **Pin to top** keeps the book first
within its group here and in the sidebar switcher. Multiple pins keep their
usual order. Choose **Unpin** to restore the usual position. Pins are local
to this desktop and book set. **Use as template** starts a new book with
the selected book’s settings, leaving its wallets and transactions behind.
Setup and book renaming reject line breaks and `# , : ; = [ ] %` in new
book names because reports use them in configuration files. Existing names
stay unchanged. This restriction does not apply to a set's public name.

To split a managed set with at least two books, open the book to move,
then choose **Move to a new set** in its row menu. Review the counts,
choose a public set name and a new passphrase, then confirm removal.
In the signed macOS app, if Touch ID is set up for the original set, choose
**Move with Touch ID** or enter that set’s passphrase instead. Cancelling Touch ID
returns to manual entry without moving the book. Other encrypted sets require
their current passphrase. For a plaintext source, tick the confirmation box.
Kassiber verifies the new encrypted database and its referenced files
before committing removal. The original set stays open on another book.
Open the new set with its own passphrase. Reconnect servers and select
local import files again before the next sync. Manual rates stay in the
original set. Filed report notices follow the book. Chain analysis watches
and private Liquid blinding keys prevent a move.
Previous backups still hold the original data. If interrupted, check both
sets before retrying. [Storage and sharing limits](privacy-and-security.md#local-storage)
apply even to a set with a single book.

In a narrow window the sidebar opens temporarily without changing its saved
collapsed or expanded state.

On macOS the traffic lights sit in the overlay title bar. Only the empty stretches
move the window and take the double-click zoom, so its buttons keep their own
presses. Full-window surfaces (dialogs, sheets, the lock screen) start below
the bar so it stays reachable. In full screen the traffic lights are gone and
the bar's controls move to the window's edge. On Windows the window has no
native title bar: the same row moves the window and Rune draws the caption
buttons at its trailing edge. Linux keeps its native decorated frame, and the
row is an in-app toolbar. Welcome, setup and the lock screen extend the
background behind the drag region. The lock screen centres the monochrome
Kassiber wordmark above a glass card. The card starts with the public catalog
name or a generic heading and a folder icon showing encryption status.
When multiple managed sets are available, choose one from the heading.
The three most recently opened sets come first, followed
by the others in alphabetical order. From six sets, the menu searches public
names and shows up to seven rows before scrolling. Arrow keys move through
matches, Enter chooses a set and Escape closes the menu.
Changing the selection clears any passphrase draft
and waits for an explicit unlock. A book saved for Touch ID leads with an Unlock with Touch ID
button and a "Use passphrase instead" link; typing anything switches to the
passphrase too. Otherwise the passphrase field (only the reveal button inside)
sits over a full-width Unlock button, with "Use Touch ID instead" under it when
Touch ID can be used; a plaintext book gets an Open books button. One reserved
line under the button shows a refusal, or a Caps Lock note while the passphrase
is typed. Back to setup (Open other books for a single set) and Try the demo sit in a tray along the card’s foot,
the app version at the foot of the panel; the alpha chip sits at the title bar's right end, as on the start
screen and in setup. Open other books only clears the UI session and returns to
the start screen; it deletes no books. While the native Touch ID prompt is open,
the Touch ID button shows a spinner and the waiting status. Cancelling the
prompt leaves the button ready again; a refusal that asks for the passphrase
brings the field forward.

Touch ID belongs to the database. Each encrypted set has its own saved passphrase,
and there is no app-wide Touch ID switch. A book saved for Touch ID shows the
Touch ID button and prompts by itself at launch and when another book is opened
from the switcher; cancelling the prompt returns to the button, and Forget
in Settings → Lock & encryption removes it. A book never saved offers "Use
Touch ID next time" under the Unlock button once: the next passphrase unlock saves the
passphrase if it is switched on, and either way the lock screen does not ask
that book again (Settings sets it up later). The app remembers which books were
saved (hashed book keys, `touchIdSaved`), so a saved passphrase that stopped
working (changed elsewhere, refused, or gone with a fingerprint change, even
across launches) is offered again, already switched on; declining that removes
the stale credential. Only the signed app offers Touch ID (development and
unsigned builds do not; see [privacy and security](privacy-and-security.md)).
Nothing about Touch ID shows for a book never saved while the Mac cannot use
it; a saved book says why it cannot be used now. Setup's "Use Touch ID" saves
the new book's passphrase the same way.

The lock screen, the unlock, setup and the start screen sit over the website's
dawn light (`src/art/`): a planet's limb catching orange light, quantised to four
inks by a 4×4 Bayer dither on a 3 pt grid, with the glass surfaces blurring it.
It is dimmed behind text and appears nowhere else, never behind book data. The
lock shows the night side; a refused unlock dims it for a moment. When the books
open, or setup finishes, the sun breaks over the limb behind the wordmark for
0.6 s and the app fades in. A brief sweep lights the horizon on entry.
Occasional meteors cross the edges of Welcome and the lock screen. During setup,
the horizon rises slightly between steps in the space below the controls.
Short windows and detailed server forms use that space for the form instead.
Reduced motion skips the sweep and meteors. Light mode uses muted orange.
The light is drawn locally from no book data,
stays out of the accessibility tree, and redraws only while it moves. Under
reduced motion the unlock is a short crossfade.

Continuous animations follow the display's refresh rate while the window has
focus, including the dawn light, assistant animations and loading glyphs.
Streaming text updates as chunks arrive. Waiting for the next chunk alone
doesn't trigger redraws.
An unfocused window limits ambient motion to 30 frames per second until input
resumes. Hidden windows stop drawing these animations. The pixel progress bar keeps
its deliberate 12 steps per second. The proof artwork draws 20 frames per second
without rebuilding the view, because the proof needs the processor.

On Welcome, the options to create books, open existing books and try the
demo sit under the wordmark. The language selector at the bottom uses the same
setting as Settings → Appearance.

The pixel wordmark appears throughout setup, the lock screen, and the sidebar.
It arrives as falling cells on the welcome screen, decrypts when the lock
screen appears and again on each unlock attempt, and assembles once after
creating books. Folding the sidebar clips
the word down to its K. During the first sync a looping K indicates work;
the adjacent text and progress remain the source of real sync status. These
effects stop in hidden windows and show a static mark with reduced motion.
The app icon keeps the K and Bitcoin-orange wedge on a pixel grid. Standalone
light- and dark-background wordmarks live in `docs/assets/` for reuse.

First-run setup has four steps. Name the books and choose tax settings,
choose how to check wallets, protect the books, then review the choices.
The wordmark moves from Welcome to the upper left on wide screens. An
orange underline tracks the current step. Select a completed step to revisit
it, or hover for a summary. Connection options are grouped in rows with
additional fields under the selected option. The four main steps
share a title position and a fixed action row. Long forms scroll above
the actions. Passphrase errors appear when you leave a field.
Review shows the selected public Bitcoin host names and non-default ports.
Changing an answer from Review returns there as soon as the required answers
are complete. Reduced motion skips movement between steps.

First-run setup configures Bitcoin only. Connections recommends an existing
node and waits for an explicit choice. Choose Electrum / Fulcrum, Bitcoin
Core RPC or Esplora for your own server.
The public server list names each operator and protocol. **Back** returns
to the choices before a managed session starts. Switching protocols clears
the previous endpoint and Core login.

For Bitcoin Core RPC, setup suggests the local mainnet address and cookie
path. A bare loopback host and port such as `127.0.0.1:8332` get an HTTP
prefix. Paste a local data directory or the full path to `.cookie`. The
desktop adds the network subdirectory when needed. This only edits the
candidate path. Reading the file requires a connection action.
Use **Browse** next to the path to select Core’s data folder or the cookie
file without contacting the node. Choosing Core checks the default folders
in the background. Choosing a data folder checks that folder instead.
One matching configuration fills the form. Choose among multiple matches.
With no match, the defaults stay editable. You can also enter
an RPC username and password. Remote nodes and proxies require this option.
**Test and continue** checks the manual login, mainnet and wallet RPC.
Offline mode and a locked previous project defer testing until after setup.
Review shows the protocol, endpoint and connection test snapshot, including
limited block history, without credentials. Creating the books saves the chosen login. After a
failed test you can retry or continue offline without saving that server.

**Bitcoin Core · Internal** is the node Kassiber runs. **Bitcoin Core · External**
is a separately managed node, even on the same computer. Custom names replace
“Bitcoin Core” in these labels. The labels leave wallet assignments unchanged.

After connecting Bitcoin Core, open **Connections** in the toolbar to see
block verification directly under the node name. Its details show the block
count, peers and indexes as available. Select the node to open **Settings →
Bitcoin**, where its status appears next to the saved endpoint. For a node
from an older installation, selecting it in **Connections** also enables
status updates. Scanning a wallet has separate progress.
While Core imports descriptors, Kassiber shows the scan stage until it has
actual transaction counts. A [managed archive](backends.md#optional-transaction-index)
can optionally add a transaction index for lookups outside your wallets.

The same options are available under **Settings → Bitcoin** and when adding
a Bitcoin Core source. **Connect & save** checks the connection before
saving. A saved Core server's name, operator and wallet concurrency can
be edited offline without retesting or changing its login. For older
setups missing a login, **Add RPC credentials** on Overview
opens the saved node’s login form. **Show all connection settings** reveals
the full editor without discarding input. The reminder uses cached credential
flags and disappears once configured. The desktop suggests unused server
names from the local list. A conflict at setup completion returns to the
server name field. Connection failures show a short diagnosis, with Electrum
test details available on demand. A link to Privacy opens offline settings
without enabling network access.

For many wallets,
a full-history Electrum, Fulcrum or Esplora server avoids repeated
Core rescans. The other choices are [managed Bitcoin Core](backends.md#managed-bitcoin-core),
the listed public servers and working offline. Finding local Core instances,
testing a connection and starting a node are separate actions. Managed Core
defaults to **Install Tor and Bitcoin Core**. The first Tor download is direct
from the Tor Project. Core downloads over Tor and uses onion peers.
If Tor stays at 5% for 30 seconds, setup shows a second connection attempt
through a bundled Tor bridge. The three-minute timeout covers both attempts.
**Use my own Tor** uses an existing service at `127.0.0.1:9050` instead.
Before first start, **Change folder…** puts Core data on another disk.
Stop Core before ejecting. Without the disk, saved history remains readable.
Reconnect at the same path, use **Check drive**, then start Core.
Switching off **Connect through Tor** applies
to one start. The next start defaults to Tor again. With managed Core,
the user can finish setup during the download. The fixed footer keeps installation
and drive recovery actions visible. **Keep Core running after I quit Kassiber**
lets this download and node session continue independently. **Start Bitcoin Core
at sign-in** enables future starts with installed Tor on Linux, macOS and Windows.
Both default to off and sit behind **More options** until a start. The step
opens without a card: **Disk space** (space-saving or full archive as a radio
choice, then the folder) and **Privacy** (the Tor switch). Manage the running session and login item in **Settings →
Bitcoin**, where the managed node is one card showing its state. Its **⋯** menu
holds sign-in start, stop and the backend editor. Once stopped, **Start** is on
the card and the Tor, background and sign-in choices are under **More options**.
Setup and **Connections** show validation progress. You can import files while
waiting. After validation, add a wallet under **Wallets** and choose the managed
node as its server. Setup leaves the folder's default server unchanged. Wallet
sync remains a separate action.

**Public servers** requires an explicit operator choice. Choosing **Stay offline**
turns off update checks and enables the shared [offline mode](privacy-and-security.md#offline-mode)
for all books and the CLI before creating the books. Other choices leave
that switch alone. In a new folder, Offline hides the assistant. You can
enable it again in Settings → Assistant.

Folders with books keep their servers, providers and storage settings.
Their desktop assistant preference stays unchanged, including when you choose
Offline. Setup neither configures nor contacts a model provider. When you
first open the assistant without a model, you can [set it up there](ai.md#setting-up-the-assistant-in-the-desktop)
or in Settings → Assistant.

If the folder locks during the initial checks, setup retries missing server
presets after you unlock it on the Security step.
For new books, Security asks for a passphrase. Once you start typing,
both entries must match and you must confirm you saved the passphrase.
For testing only, leave both fields empty and select **Continue**.
A warning asks you to acknowledge the risk before **Continue unencrypted**
becomes available. Review marks the books as **Unencrypted** and requires
an explicit **Create unencrypted books** action. Returning to Security
resets that choice. Existing folders with books keep their encryption settings.

Moving existing CLI credentials from
`backends.env` is opt-in and shown only when the file defines credential
fields. It leaves a plaintext recovery copy as described in
[privacy and security](privacy-and-security.md). Review lists every choice in
step order as one open list, each with a plain note on who it reaches. Update
checks and credential migration can be changed directly in Review before
creating books. The public server card shows hosts and protocols after
the user selects an operator.

The side nav remembers whether it was folded to its icon rail, and folds by
itself while the window is narrower than 1100px (plus the docked right
panel's width, so the page keeps that room beside it) without changing that choice;
the profile stays on the rail either way. Pause over the rail to see its
labels without moving the page. In a narrow window the sidebar toggle
also opens this overlay. Escape dismisses it. In a wide window drag the
expanded sidebar's right edge to resize it. Double-click to reset. With
the divider focused, Left and Right resize, Home and End go to the
limits, and Enter resets. Kassiber remembers the width across launches.

Chat starts at 480 pt and remembers
its width independently of transaction details for the session. Drag the divider to
resize it or double-click to reset the active panel. Back and forward also run from
Cmd/Ctrl+[ and ] or Alt+Left/Right. History stays put while typing, with a
dialog open, or while locked. Tooltips and menus
write shortcuts in the platform's notation (`⌘⇧A` on macOS, `Ctrl+Shift+A`
elsewhere).

Right-click a navigation arrow to choose a recent page in that direction.
Unavailable arrows are dimmed. For up to 100 visits, history remembers the
page scroll position, transaction filters, period and table position. It
can return to a transaction tab that is still open. Closing a tab keeps it
closed. Locking or switching books clears this history. Settings remembers
the last section across launches.

Open **More → All commands** to search the available actions or **Keyboard
shortcuts** to look up a key combination. Without a native menu bar, F10 or
a tap on left Alt opens the command list directly. On the start and lock
screens, the menu button at the top left opens it too. Cmd/Ctrl+K searches
the book and commands. Cmd/Ctrl+F searches text on the current page and
loaded, filtered transaction rows without changing filters. Press Enter or
F3 to advance, add Shift to go back, or press Escape to return to the
previous control. Page search skips input fields and overlays. Content
drawn directly into a chart or document preview may be unavailable.
Hiding sensitive data closes page search and clears the query.

Dialogs, confirmations, the palette, and the sync progress card share the
command palette's treatment: the same faint, unblurred backdrop
(`dialog_wash` in `src/shell/mod.rs`) and frosted surface (`dialog_blur`).
Sheets, including the right panel's sheet, use an opaque popover or page
surface over a dimmed, 4px-blurred backdrop
(`sheet_backdrop`). Backdrops, dialogs and sheets all stay below the macOS
title bar, and a press on the backdrop closes the dialog or sheet (the Add
connection wizard included). Dialogs are centred in the window by their
laid-out height (`dialog_top_centered`): one that changes size while open
keeps its top and grows downward rather than jumping, moving up only as far
as it must to stay 1rem above the bottom, and scrolls inside beyond the window
less the title bar and 1rem above and below (`dialog_max_h`). No dialog is
wider than the window less 1rem each side. The search palette and the
full-height custody component editor stay anchored near the top
(`dialog_top`). Yes/no confirmations (`confirm_dialog` in
`src/settings/controls.rs`, shared by Settings and the assistant) show the
message's question as the title with the explanation below, and have no close
mark. The question is found in the translation before names are put in
(`Ask`), so a name with a question mark of its own stays whole in the title; Cancel, Escape and the backdrop close them. A message too long for the
window (**Check all** names every provider) scrolls above the buttons, which
stay in reach. The assistant's confirmations focus OK; Settings' confirmations,
which include deleting a backend or a provider and forgetting remembered
unlock, open with the dialog itself focused, so Enter never approves them.

Screens share one spacing scale in `src/theme.rs` (page inset, gap between
cards, gap between blocks, card padding). The gutters grow in larger windows.
The page reflows inside them when a side panel docks. The title bar serves as
the page heading. Pages add a heading only for a more specific title,
such as a settings section or a wallet’s name.

Settings fills the window. **Back to app** returns to the previous page
with its route, query and history intact. The section list and content
scroll independently. Nested forms show a link back to the parent section
above the title, for example **← Bitcoin** above **Add backend**. If you have
unsaved edits, you can discard them or keep editing. In Book settings, explanations sit beside
the controls. The compact editor in Books stacks the fields.
On narrow panes, settings rows stack their controls below their labels.

In Settings, Cmd/Ctrl+F and Cmd/Ctrl+K focus the local search. Up and Down
select a match. Enter opens the selected result, initially the first.
Choosing a setting reveals and highlights its row. Escape, `Cmd/Ctrl+[`,
Alt+Left and the mouse Back button step out one level at a time. They
clear a search, return from a form or Book review, then leave Settings.
Leaving an edited form or Book settings asks before discarding changes,
including when you use a page shortcut or Cmd/Ctrl+Shift+A to add a wallet.
Cancelling the prompt keeps the draft. Backend fields stay read-only during
a save. Incoming links wait for **Connect & save** to finish its connection
test and any resulting write. Back or Cancel during the test stops the
pending save and shows a notice. A write already sent can still finish
after you leave the editor. A notification shows its result without closing
another editor. If navigation is pending when the test or write fails, the
notification includes the available error detail. Privacy mode hides this
detail. If the current editor saves successfully while the discard
prompt is open, navigation continues to the requested destination.
The Sync All Wallets and Process Journals menu items and shortcuts are disabled
while Settings fills the window. The `kassiber://workflow/process-journals`
link asks for confirmation for the open book, with **Cancel** focused.
After confirmation, the usual draft checks apply. The app returns to the
main window before starting work so progress is visible.
During a Book settings preview or save, Settings keeps the latest navigation
destination for that book. If sync or journal processing starts while the
journal link is waiting, the link waits for that job to finish too. If the
job starts during the discard prompt, Settings keeps the draft and asks
again once the job finishes if there are still edits. Once you confirm
discard and leave Settings, a failure to start journal processing does
not restore those edits. Changing books cancels the pending navigation.
Cancelling a discard prompt also cancels its link. A new journal link
received while a job is already running leaves Settings and its drafts
in place. Open it again after the job finishes.

Each section keeps its `/settings/<slug>` route for links, the native menu,
app search and `kassiber://` intents. Opening logs, resuming setup or locking
the app closes Settings. Settings requires an open book. Requests made
while locked or on Welcome are dropped.

The command palette (Cmd/Ctrl+K) opens with the main pages and everyday
actions. Type to search the current book alongside pages and settings.
Use `wallet` followed by a name, type, network or status to narrow the results
to wallets, `tx` for transactions, and `>` for pages and settings.
`sell 0.5` answers what that sale would leave after tax, and Enter opens it as
a [planned sale](tax-variants.md#planning-a-sale) on Reports.

Transactions match IDs, counterparties, wallet names, tags, notes and dates.
Combine terms as in `tx 2025-03 rent`. A whole-satoshi amount such as
`200000 sat` matches either direction exactly. A bare year such as `2025`
searches text and dates. Up to eight transactions appear. Enter opens the
selected transaction in the side panel on the current page. When the book
refreshes or more matches arrive, the same result stays selected while it
remains in the list. Search brings an existing tab back into view and keeps
edited previews open, including unfinished tags, attachment labels and
links, acquisition classifications and BTCPay review choices. A link draft
stays with its transaction. Cancelling the link dialog clears the draft.

Address and coin labels imported from a BIP329 file match too, as long as a
wallet of the book owns the address or coin. A labelled address opens its
wallet's **Addresses** tab at that index. If the address is not in that list,
for example because it belongs to a retired key, **Coins** opens instead. A labelled coin opens the
transaction that created it. `wallet` followed by a word searches labels
as well. Up to eight appear, newest import first.

Search uses the current snapshot and local reads only. After typing pauses,
the palette checks full transaction records for older notes and tags or
resolves a transaction ID. If the full-record search fails, for example
with an older daemon, the palette warns that matches may be missing and
keeps the snapshot results available. Search terms can match different fields on the
same transaction, including a wallet name and an older tag. The eight-result
limit applies after matching all terms. Paste a complete Bitcoin address to find matching
wallets using the local Reconcile check. This uses the book's inventory,
address lists and configured derivation coverage. The local check may derive
addresses for current and retired policies, which can delay other requests
on books with many policies or deep scans. Multiple matches stay
visible and a missing match cannot establish that an address is external.
Opening a transaction follows the usual [graph lookup preference](privacy-and-security.md#external-requests-complete-list).
Both privacy modes hide wallet and transaction results and suppress those
search reads. Locking closes the palette and clears its query and results.

On macOS, the **Wallet** menu opens **Import Wallet** (⌘⇧A) for a public
descriptor, **Add Connection** for the source chooser and **Import from
File** (⌘⇧I) for the Smart Import file picker. In an open wallet, use **Transactions**
(⌘⇧T), **Coins** (⌘⇧C) and **Details** (⌘⇧D) to switch tabs. Windows and
Linux use Ctrl in place of ⌘ for these shortcuts.

The menu uses generic labels and local state. **Sync Current Wallet**
refreshes the open live wallet without processing book journals or pairing
transfers. On non-exchange wallet pages, Refresh and Full rescan keep their
usual local journal step. These single-wallet actions require a daemon
that checks the wallet ID. Book-wide refreshes and exchange API syncs
use separate commands without this single-wallet ID check.

**Live updates** in a wallet's connection details syncs that wallet as soon
as its server reports a change. The switch is off by default and shows only
for a Bitcoin descriptor wallet that synced before, uses an Electrum server
marked as yours in Settings, and has no second source such as BTCPay. It
stays on for this computer: after an app start Kassiber connects again once
the book is unlocked and online. A sync it starts never gets in the way: other
actions end it, it comes back later, and one that fails changes nothing about
the wallet or its reports. After failures it waits longer, from 30 seconds up
to 5 minutes, until a sync succeeds. When three attempts in a row to sync or to
connect fail, the wallet's Status card gives the reason. A finished one
recalculates journals like a book refresh does, without pairing transfers. See
[what the server learns](privacy-and-security.md#external-requests-complete-list).

If the daemon stops, use **Refresh** on the wallet page to reconnect.
Kassiber rechecks the book, wallet and offline setting before continuing.
If you selected an older daemon, restart with the bundled daemon.
If the wallet name now refers to another wallet or matches multiple
wallets, refresh the list and check the wallet names before trying again.

Before resuming a full rescan, Kassiber also checks the wallet's backend
and birthday against the restarted daemon. If they changed, review the
wallet and start the rescan again. Bitcoin Core's coverage check and the
rescan are separate steps. Leaving the wallet or submitting an edit during
the check cancels the pending rescan. If a wallet dialog or Settings is
open when the check finishes, close it and start the rescan again.

File imports and exchange API wallets keep their own controls.
**Sync All Wallets** requests a book
refresh. The existing Cmd/Ctrl+R shortcut also includes configured exchange
APIs, as described in [Refresh all and reports](#refresh-all-and-reports).
Opening the menu, navigating and opening import forms never start a sync.

The main window is sized before it opens. The first launch centres a frame on
the primary display (82% by 88%, capped at 1440×960 and floored at the
800×600 minimum). After that the last normal frame and whether the window was
maximized are restored, refitted onto the display the frame is mostly on, or
the first-launch frame when it lands on none; full screen is never restored
and Wayland restores the size while the compositor chooses the position
(`src/persist/window.rs`). The frame is kept in the desktop preferences file
(`desktop-ui.json`, or `KASSIBER_DESKTOP_PREFS_FILE`): owner-only, written
atomically, never inside a book, and on macOS kept in `~/.kassiber` until the
default-root migration moves it (`src/persist/file.rs`).

On macOS, reopening a hidden window brings it to the active Space. If
camera access was denied, the scanner offers a link to the system camera
settings. The desktop follows system contrast, transparency and text size
where available. App zoom combines with the system text size. The
combined size ranges from 80% to 150%, with the upper limit reduced
to 120% in the smallest window. Moving between displays leaves the
saved zoom and sidebar width unchanged.

**Settings → Privacy** can cover the entire window when switching apps.
On Windows you can also request capture exclusion. Both options start
off. See [operating-system surfaces](privacy-and-security.md#operating-system-surfaces)
for their limits. With desktop notifications enabled, the Windows taskbar
shows a moving bar for active work, amber for a pending window confirmation
and red for a background refresh or journal error. Locking clears the bar.

Closing the window or quitting asks for confirmation when transaction
edits, staged Settings changes or operations such as sync, import and
export could be lost or interrupted. System logout proceeds without a
prompt. If the local service exits, **Reconnect** requests its status and
reloads local views. Check the result of any interrupted change before
trying again. If an event handler fails and Rune enters recovery, choose
**Restart Kassiber** to start a fresh process. Unsaved changes can be lost.

For encrypted books, **Settings → Security → Lock when the screen locks
or the computer sleeps** starts off. macOS also reports switching users.
On Linux, this setting relies on systemd-logind reporting sleep and the
desktop session reporting its lock state to logind. If either signal is
unavailable, use Ctrl+L before stepping away. Waking or returning does
not unlock the book. Cmd/Ctrl+L locks immediately, including from the
command list or a confirmation.

The lock screen uses the project name from the local catalog when
available and a generic heading otherwise. Choose a neutral project name if
you share your screen or allow other software to read your local files.
Unlock failures use localized messages without raw daemon text. When the
daemon reports a retry delay, the lock screen counts down in seconds. You
can edit the field or choose another set during the wait. Unlocking always
requires a new action after the countdown.
After unlock, the switcher gets workspace and profile names from the open
database. Preferences remember the launch target without caching those names.
See [local metadata](privacy-and-security.md#local-storage) for what remains visible.

The desktop can check for signed releases. Downloading the package and
opening the installer each take a separate click.

- **Consent.** Setup shows **Check for updates** switched on; nothing is
  saved or contacted until setup finishes with it still on, and the Review
  step lists it. **Settings → Privacy** turns it on or off. The app reads the
  owner-only `<state-root>/config/update-checks.json` the CLI uses, fails
  closed when it is absent, malformed or disabled, and re-reads it before
  using a result, so a revocation from the CLI takes effect at once.
- **Automatic checks.** With consent, ten seconds after launch and then every
  24 hours while open, the app runs the bundled CLI's check (`kassiber --format
  json update`), which owns the single GitHub code path: prerelease and dev
  builds read one listing page, stable builds GitHub's latest-stable endpoint.
  Failures stay silent. A newer release shows the sidebar pill
  **Update · vX**, or a download icon when the sidebar is folded. Either
  opens the update dialog.
- **Check for Updates.** The macOS menu item and the sidebar version line
  run a one-off `kassiber update --once` unless a download is active or
  awaiting a decision, in which case they reopen its progress window. The answer
  shows in a dialog, and consent decides only whether the result is kept for
  the sidebar pill.
  Offline mode stops it (the CLI gets the daemon's offline preference, so a
  demo session's offline mode counts), and `KASSIBER_DISABLE_UPDATE_CHECK`
  stops it before the CLI starts.
- **Signed announcements.** The CLI reports an update only when the release
  notes carry the release manifest signed by a release key built into
  Kassiber ([signed release notes](release-signing.md#signed-release-notes)).
  An unsigned or forged announcement shows as an unverified release, never as
  an update. The app also refuses any release URL outside the official
  repository.
- **What’s new?** Read an excerpt for the offered version in the update
  dialog when the notes match the signed manifest. Older releases without
  a notes digest and edited notes have no in-app excerpt. The text stays
  in the language of the GitHub release. Long
  lists scroll under the title, with compatibility changes first under
  **Important**. The buttons stay in view. A signed migration warning says
  that Kassiber saves a copy first, and that the copy is unencrypted when the
  open project is, or shows the full signed instruction even beyond
  the 48-entry excerpt. If the
  signed notes cannot be authenticated the offer shows a local caution.
  Linux waits for the package opener to succeed and allows another verified
  attempt if it fails.
  **Back to update** keeps your package selection. The GitHub link opens
  the full notes in your browser and is also available when there is no excerpt.
- **Upgrade restore points.** Installing the app leaves books alone. Before a
  pending database migration Kassiber saves the whole project locally.
  If saving fails, the migration stops. **Settings → Data & storage** lists
  the last three points, the total space used and controls to preview,
  confirm or delete a copy. Unencrypted books produce unencrypted copies,
  which can include credentials. Encrypting the project later leaves those
  copies readable. See [recovery without opening the project](privacy-and-security.md#upgrade-restore-points).
- **Download & verify.** The dialog shows the version and suggests a desktop
  package for this computer. When the package type is unclear, choose by
  system or installation scope. You can change the selection, read the
  release notes on GitHub, or check an existing file. Only **Download &
  verify** refreshes the offer and starts a transfer. If the signed offer has
  changed, check for updates again. The app checks the file against the
  signed manifest and discards a mismatch.
- **Progress.** The window shows bytes, speed and, when the size is known,
  percentage and estimated time remaining. **Hide** keeps the transfer in
  the sidebar. **Cancel** discards it. After a connection or storage error,
  **Try again** makes the same request again. Other errors lead back to the
  offer.
- **Download verified.** Review the verification details, choose **Later**,
  or explicitly open the installer. Kassiber checks the file and signer again,
  then gives the system a verified temporary copy under its signed filename.
  Windows and macOS close Kassiber after handoff. Linux keeps it open.
  **Later** keeps the verified download in the sidebar. The × beside it
  hides the reminder until the next launch and leaves the file on disk.
  A portable AppImage offers **Show in folder** only.
- **Verify download** (the update dialog, Settings → Privacy, the macOS app
  menu) runs `kassiber verify-download` on a picked or dropped file, with the
  built-in key and the signed manifest next to the file or from the last
  check. For this platform's installer of a newer release, **Install** asks
  for confirmation and uses the same local recheck and handoff.
  **Check it yourself** shows the OpenSSH and SHA-256 commands for
  macOS, Windows and Linux.

See [Privacy & security](privacy-and-security.md#update-checks) for the
outbound-request disclosure and [release signing](release-signing.md).

For a real installable `.app` built locally on Apple Silicon (without
Rosetta), use `./scripts/build-macos-arm64-app.sh`. The build is unsigned
and ad-hoc signed; first-launch Gatekeeper handling is documented in
[prerelease-binaries.md → Local Apple Silicon build](prerelease-binaries.md#local-apple-silicon-build).

The authenticated shell includes a Diagnostics screen with a redacted
daemon/transport activity log and downloadable exports. It is meant for
prerelease and development troubleshooting: request logs include argument keys,
not argument values, while terminal daemon errors keep their structured
message, hint, and redacted details when the daemon exposes them. Every logged
daemon invoke gets a client request id and matching `trace_id`, so support
exports can group start, stream, terminal, and failure records.

For user-shareable troubleshooting, Logs offers **Export → Support bundle**.
The bundle is a `.support.jsonl` file containing the user's short issue
description, a manifest, a redaction report, recent redacted events,
last-failure context, and redacted AI provenance records. High-signal mode is
the default for trusted maintainer debugging and keeps operational values such
as amounts, txids, addresses, labels, paths, URLs, and daemon error messages
readable. Public-safe mode masks those operational values for public posting.
Both modes apply the secret floor: descriptors are reduced to script
shape/derivation hints, xpubs are stable-hashed, and private keys, recovery
phrases, API keys, passwords, bearer tokens, cookies, raw daemon arguments,
raw AI prompts, imported rows, database files, and stack locals are excluded or
redacted.

**Journals → … → Check journals and balances** runs `ui.journals.verify` and
shows whether the stored journals are identical to a recomputation, stale, or
which tables, wallets and years differ. When they agree, it also compares
wallet balances and tax inventory across the whole book. Expand the list for
more wallets. **Balance checks** opens the wallet details for supported assets.
Quarantines, unresolved custody and collateral returns make the amounts
provisional. Resolve those items and process journals before checking again.

Logs → Export also offers **Replay bundle…**, the explicit export of a
[replay bundle](replay-bundle.md): the dialog states what the file holds (exact
amounts, dates, rates and tax settings; pseudonymized identifiers and labels; no
descriptors, keys, credentials or server addresses), needs a tick that the user
understood it and a passphrase entered twice (at least 8 characters), and then
calls `ui.diagnostics.replay_bundle.export`. The daemon writes the encrypted file
under `exports/diagnostics/` and returns its path; the app never names a path.

**Journals → Price check** compares stored transaction rates with quotes already
in the local cache. Open a row to inspect the transaction's pricing evidence.

### Transactions and timeline

Use the icons at the right of the **Transactions** toolbar to switch between
the table and timeline or open the export dialog. The table's year menu
follows the time ranges, as on Overview. Both views share filters
and explicit periods. With the automatic period, the timeline opens the
whole local history and the table keeps its suggested period.
In the timeline, choose a range or a calendar year under **Filters → Time**.
The year, month and day selector changes how the diagram groups the results.

**Transactions → Timeline** groups filtered transactions by wallet and UTC
year, month or day. Only wallets with activity in the visible periods get
a lane. The spacing adapts to the window height. When the lanes need to
scroll, the dates stay visible above them.

Long wallet names can use two lines. For names with a shared beginning,
the second line helps distinguish neighbouring wallets. Hover over a
shortened name to read it in full. Selecting a movement shows its wallet
and period above the events. Display abbreviations never change matching.

Time runs left to right. Swipe horizontally with two fingers, drag the
diagram or hold Shift while using the mouse wheel. A selection stays open
while its whole period remains in view. Swipe vertically to scroll wallets
or the page. With the diagram focused, use Left and Right for one period,
Shift with an arrow for half a window, or Home and End for the first and
last active periods. Use + and − to zoom and 0 to restore the default zoom.

Both scales can be dragged, as on a price chart. Drag the dates above the
diagram to squeeze or stretch time: the date under the pointer follows it and
the last one stays. Drag the wallet names to squeeze or stretch the rows, down
to one line for each wallet. A double-click on either restores its usual size.
The diagram follows the hand smoothly and comes to rest on whole periods.
A pinch or the mouse wheel over the wallet names changes the row height too,
and so do Alt+Up and Alt+Down with the diagram focused. When the rows need to
scroll, dragging the diagram moves through them and through time at once.
Keep pinching or turning the wheel past the last zoom step and days become
months, or months days, at the date under the pointer. The end of a pinch or
one step of the wheel does not cross that limit.

For large selections, the timeline first reads counts for all matching
periods from the book. Scroll or jump directly to an old date without
loading the intervening transactions. The app reads wallet previews around
the visible dates and fetches events as you scroll through a selection.
When the table already has all the rows it builds the diagram locally.
For filters that need additional checks in the app or with an older daemon,
a partial count indicates that more rows will load as you scroll. A failed
read offers a retry.

An ellipsis skips periods without matching transactions. Undated rows,
including placeholder timestamps, have a separate column. Neither an
empty interval nor the end of the list establishes wallet coverage.

Every wallet of the selection keeps its row at all dates as long as all of
them fit. With more wallets the diagram shows those active in the visible
dates and scrolls. Its height never changes under a drag.

A navigator below the wallet lanes shows the whole filtered history. It has
the look and controls of the one under the Overview chart. Its bars count
transactions on a square-root scale. Drag the window to move through time and
the handles at its edges to choose how much the diagram shows. Press anywhere
else to bring the window there, and double-click to return to the default
zoom at the latest dates. If you pull a handle past what fits, days become
months and months become years. A very short window changes to shorter
periods. With a handle or the window focused, use the arrow keys, Shift with
an arrow, Home and End. Hover over the navigator to read the dates of the
window. A dot marks a stretch with a history gap. For a single year or when
year labels would not fit, the bars group active periods into smaller
intervals.

History gaps are part of the **gaps** count. They cover matching transactions with a journal
reason for missing wallet or acquisition history. They skip excluded rows
and reasons that need more evidence to interpret. Use the count to step
through affected transactions. The explanation offers **Import history** or
**Connect wallet**. Choose the source and target in setup. Closing setup
keeps your place. **Next review** appears when it reaches additional
transactions to review or when gap details are hidden.

A payment is **unexplained** without a name, note, tag, classification,
commercial match or link to another own wallet. Among these the core looks
for likely transfers between own wallets: the same asset, at most 72 hours
apart, a plausible fee, and no second payment that fits either side. An
arrival up to 30 days later still counts if next to nothing is missing beside
the recorded fee. The card then asks more carefully whether the
payment arrived here. A payment nothing fits on its own can also have arrived
in two or three parts, if they add up to exactly what was sent within 72 hours
and in no second way. The
timeline draws such a match as a dashed arrow without waiting for the
pointer, and a button counts them, because without the link the payment
books as a sale.

Select either end or use the button to open a card beside the payment. It
names the wallets and amounts, every part of a split arrival included, gives the reasons for the match and shows
what a link would change in the estimated tax or gain, calculated on a copy
of the book. **That's right** links them all. **No** declines the match for
good, and each payment asks on its own again. For two payments **Details**
opens **Link manually** with every figure. A match is never booked without an answer.

**May be missing** is an extra lane for coins that seem to have gone to a
wallet Kassiber does not know. It appears for two findings. An exchange paid
out Bitcoin and no matching receipt was found in any wallet. Or coins left for an unknown
address and came back, and observed spends prove the way there and back. The
dashed box then spans the time in between. The card asks **Is a wallet
missing here?** and offers to add that wallet, to find the receipt yourself
or to record a payment. For a proven way back you can also join both ends if
you no longer have the wallet. The card names the difference that then
counts as network fees and shows the effect before you confirm.

**Follow the coins** looks up what happened to a sent Bitcoin payment
afterwards, without a time limit. The card first names the server it would
ask and says what that server learns. Only **Look it up** sends anything. The
lookup runs in the background and can be cancelled. Its answer is kept, also
when the card is closed, and shown with its date until you **Look again**.
Kassiber follows just the outputs that make up the payment, three spends
deep, and six with **Look further**:

| Finding | What the card offers |
| --- | --- |
| **All of it came back** | Join both ends. The fees on the way and the effect are shown first |
| **Part of it came back** | How much is still elsewhere, and adding the missing wallet |
| **The coins are still there** | Adding that wallet, or recording a payment |
| **Nothing came back** | Recording a payment, or looking further |

A new wallet starts with every address on the way filled in. Remove the ones
that are not yours. After its first sync the two ends link by themselves.

It stops at payments to many people and at coinjoins, because from there the
coins could be anybody's. Once other coins join on the way, an amount is only
an upper limit and nothing can be joined. The way proves where coins went,
not whose wallet held them, so Kassiber never books it by itself.

A lane is hatched after the last row of an imported file. An empty stretch
there means that nobody knows, not that nothing happened. Select it to
import a newer file or to note that nothing has happened since. Live
connections and wallets sharing a name are not hatched.

The **gaps** button counts and steps through likely own transfers first,
then missing wallets, then missing history. Hatched stretches are not
counted.

Other unexplained payments ask quietly beside their arrow, **From?** or
**To?**. The tag button goes through them one after another. The card shows
the payment's value at the time, says how it is booked now and what each
answer would change:

| Answer | What happens |
| --- | --- |
| **Bought**, **Paid**, **Sold** | Saved at once as the recorded kind |
| **Earned** | The core previews it first. Changed yearly figures are shown for confirmation. Without a change it applies directly |
| **From / To my other wallet** | Search for the other payment, or add the missing wallet |
| **I don't remember** | Leaves a remark so the payment stops asking. The books stay as they are |

The notification after an answer offers **Undo** as long as nobody has
changed the same fields again. Undoing a link removes it, including any
change made to it since. Until the journals have been recalculated,
the timeline keeps the links of the last run. A quarantined payment is not
part of this because Review already explains it. The timeline asks nothing
before the first journal run, and nothing in either privacy mode.

Select a card or an individual incoming or outgoing label to inspect
events in chronological order. A card previews the first gap if present,
otherwise the first event, and counts any others. A solid arrow between
wallets follows the two legs of a transfer or swap. Only those links are
visible at rest. Hover, focus or select a card to trace an external payment
or a possible connection. A dashed arrow shows
a suggested pairing or a possible path through locally observed Bitcoin
spends. Hops count spends, not wallets. Both endpoints must be the events
shown on their cards. Conflicting hints are omitted, as are paths from
incomplete searches. Neither privacy mode displays these suggestions.

Rest the pointer on either card or focus it with the keyboard. The wallet
rows in between fold away so the two endpoints sit directly above one
another, each under its own date. The first card stays under the pointer.
Follow the arrow to the other wallet or pause between the cards to read
the route. The wallet icons show which side sent and which received.
For BTC transfers the route shows a recorded nonzero pair fee in sats.
It never estimates a fee from the difference between the two amounts.
Dashed routes show the suggestion or hop count instead. On a tight layout
the route label moves to the wallet column heading.
Move away or press Escape to restore the intervening rows. Reduced motion
switches layouts immediately. In privacy mode the row positions stay fixed.
Select a card to keep the trace highlighted while inspecting its own events.
Select it again to release it.
Tracing a suggestion never pairs transactions or establishes ownership.
The timeline starts compact. Zoom in for larger cards with a second line
of detail. Zoom out for transaction counts by wallet and period. Hover or
focus a card for its preview, or select it to inspect each amount.
Pinch to zoom around the pointer. On trackpads with Smart Zoom enabled,
the system's smart magnify gesture toggles detail and default zoom.
Ctrl or Command with the wheel also zooms. A stepped mouse wheel zooms
without modifiers when all wallet lanes fit. Hover over the **Day / Month / Year**
controls or focus them with the keyboard to reveal zoom buttons beside them.
A pinned selection stays in view while zooming.
The pencil opens classification. A paired transaction can appear in both
wallet lanes and counts once in the overall selection.
The timeline shows observed activity without adding amounts across assets
or inferring ownership, balances or spend status. **Show in table** highlights
the selected row. Restore the table or press Escape to return. Opening the
transaction itself remains a separate action with the usual graph settings.

Browsing requires no network or AI provider. **Hide amounts** uses
numbered wallets and periods and omits gap details and identifying text
from the timeline, including tooltips and accessible names. Counts and activity patterns remain
visible. **Hide all** conceals the timeline.

### Transaction detail

Open a confirmed incoming or outgoing transaction and choose **Export →
Confirmation PDF** below the timestamp on any transaction tab. It opens an A4
transaction confirmation in the app language. **Save PDF…** writes that
page to a new local file. The action requires visible amounts and a saved
entry in the active book. The service checks the confirmation time and
excludes pending, failed, quarantined, excluded and fee-only entries.
An original or reviewed classification of lost or stolen also rules out a receipt.
A send needs a known payment amount before fees. If the wallet reports only
its net change, or the debit includes an unspecified fee, Kassiber cannot
confirm the amount sent in any currency. A fee-inclusive debit with a
stored fee of zero is treated as unsplit.
A paired transaction uses the selected wallet entry. The sheet shows UTC
times. By default it shows the original payment amount, any recorded fee
and, for an outgoing payment, the total debit. Choose **BTC + EUR** for a
bitcoin payment to add its value before fees. **EUR only** shows that value
and omits the original quantity, fee and total debit. A public on-chain
transaction ID can still appear in any mode. Both euro options require a
usable EUR price or value on that entry. The receipt reports the local
confirmation without a network check. It cannot authorize a payment.

When another transaction holds up cost basis, **Pricing** and **Tax** show
a note with a link to the earlier transaction or **Review**. This leaves
classification available. Strict reports still require the underlying issue
to be resolved.

In a narrow transaction panel, the tabs sit above the flow. **Details** starts
with the graph. **Classify** puts the label above tags and notes.
Kassiber derives the status in the header; a stored review status can be removed
in the header's menu. The label list shows what fits the direction, in fixed groups. **Show
all** lists the rest, and a label that is set always stays listed. Labels only
help to filter. One that sounds like a tax treatment, such as a gift or an
unlinked transfer, points to the tab that decides it.
For outgoing BTC, choose **Loan collateral** or **Loan repayment or interest**.
For incoming BTC, choose **Collateral returned** or **Borrowed BTC received**.
These entries affect tax treatment. A linked transfer or swap cannot be a loan.

For a BTC repayment, enter any interest included in the payment. Leave the
field empty for principal only, or enter the entire payment before the network
fee for interest only. Check the remaining principal before confirming.
**Edit interest** opens the saved payment for correction. The country rules
for spending BTC apply to interest. The split does not claim a deduction.

For collateral, use the **Loan** field to select an existing loan or choose
**+ New loan** for a separate pledge. A new pledge can have a name. Selecting
an existing loan for an outgoing payment adds to its collateral. For a return,
check the loan even when the amount matches or the local transaction graph
suggests one. Longer lists offer search by name, date or amount.

A saved payment shows the outstanding collateral below **Loan**. Expand
**Loan history** to see payments in date order, open another payment, or edit
the name. The signs show changes in pledged collateral. A fully returned
pledge shows a confirmation when its history balances without a review flag.
**Linked** opens related payments in **Classify**.

Choose another **Loan** to move a payment, or change **Label** to remove the
mark. Only confirmation changes the book. When a return depends on that
payment, its loan field appears alongside the preview. Expand **Loan history**
to include other payments. Each payment moves in full. All payments set to
**New loan** go to one new loan. Unchanged payments stay with the original
loan. A warning identifies the first unfunded return and the amount missing.
Review the affected balances and confirm at the bottom of the panel.
Cancelling discards the draft.

In the standard **Transactions** view, expand **Loans** beside the timeline
button to see BTC collateral across all periods in this book. The button
appears once the book has collateral marks and hides in privacy mode.
Each row counts the original pledge, top-ups and returns. **Returned** means
the recorded collateral balances to zero. **Review** flags an unmatched or
partial return or an inconsistent history. A dash means the balance is
unknown. Select a row to open its payment history in **Classify**, even if
the transaction falls outside the current filters.

In the transaction list, each BTC collateral payment shows its loan name
and whether it is the first pledge, a top-up or a return. The timeline
connects payments on a separate row for each loan in the filtered window.
Matching names never link payments. Select a marker to open **Classify**.
When several payments share a period, the marker shows their count and
opens the first visible payment in that period with the full loan history.
Privacy mode hides loan names and timeline rows.

Use **Transactions → Filters → Open collateral** to find postings on loans
with outstanding or unresolved collateral. The selected period and other
filters still apply. Choose **All** to include earlier years.

**Pricing** selects the valuation source. The headline, unit prices and
currency toggle use the transaction's asset. Bitcoin and L-BTC can show the
current value at the book's Bitcoin rate. Other assets show their recorded
value only. The signed percentage compares Bitcoin rates in the same currency
and disappears when amounts are masked. **Tax** groups the tax controls with
the journal effect. **Linked** shows the movement's policy separately from
the classification.
Wide panels show the flow and editor side by side. The review checklist sits
in the header's timeline.

The header offers Chain Analysis, Export and a menu for copying the identifier,
opening an explorer and asking the assistant when available. Choose **+** beside
**Attachments** to attach files, reuse evidence or save links. A single link can
have a display name. For several links, enter one URL per line. Kassiber stores
the references without fetching them. A partial failure leaves only the
remaining links in the dialog.

The save bar appears when there are unsaved changes. Enter confirms the edits
or a link name. In notes and multiline URL fields, Enter adds a line break and
Command+Enter or Ctrl+Enter confirms. Focused menus, buttons and the tag editor
handle Enter themselves.

Press **E** or use **Tax** to change report inclusion. The header marks an
excluded amount with a strikethrough. Type an optional reason in the save bar
or pick one from the list. The table's exclusion confirmation also accepts a
reason. Kassiber records it in the edit history. Choose **Excluded** to see
the reason or include the transaction again. **Undo** in the notification
reverses only the exclusion from that save. Other edits stay in place. A later
change to report inclusion invalidates that Undo, even if another client
excludes the transaction again. You can still choose an older edit explicitly
in the history. An active custody review can block exclusion.

The panel requests the local, read-only flow from `ui.transactions.graph`
before attachments and history. Expand the graph to use the available page
width. Escape or the upper-right restore button returns to the previous panel
size and scroll position.

Valued Bitcoin vin/vout become proportional input/output strands with a distinct fee
leg, reference-only or confidential records can show amountless public
references, and unsupported imports get an explicit empty state instead of a
guessed graph. Liquid legs this book's wallets unblinded during sync keep their
values, including spent inputs and another owned wallet's legs of the same
transaction; conflicting observations stay confidential. Strand widths and
positions follow mempool's bowtie graph unchanged (`src/txdetail/graph/geometry.rs`
ports its calcTotalValue, initLines and linesFromWeights): on Bitcoin the total
is the outputs plus the fee; on Liquid, with unknown legs on both sides, unknown
legs are assumed as large as the average known leg of their side and the
explicit fee is a known output; without any total every leg gets an equal
share; the outer ends of both sides fill the same height; legs past 250 fold
into one "+N more" leg. Widths are drawing only. The graph is drawn in 3D,
inline and in the expanded dialog, as that bowtie in glass after the Bitcoin
Austria artwork lab: one ribbon per input and output, as thick as mempool's
strand, with a block for the coin at its outer end (the fee has none). The
glass piece folds sooner, past 60 legs a side, so a large transaction keeps the
same shape instead of growing into a tall column of hairlines; the list below
keeps every leg. It is seen from one fixed angle and does not turn. The
smoked glass ribbons meet in one slim collar. Their upper edges catch more
light than their lower edges in both the GPU view and the CPU fallback.
The shallow camera angle and wider spread leave room for the coin blocks.
Orange marks wallets in this book and grey marks other blocks. A transaction
spends its inputs together. Ribbon order cannot tell which input paid which
output. Frosted ribbons carry no known amount. Masking amounts gives every leg
an equal share of the same shape. The info button toggles the legend for the
current drawing. The input and output lists sit below the graph, side by side
when space permits. An input whose coin a row in this book
created, and an output this book later spent, open that row in place: the book's
own history can be walked back and forth like an explorer, without a request,
and the header's Back button returns along the coins followed. Pointing at a
leg in the drawing lights it, shows its card and marks its row in the list;
pointing at a row lights its leg (or the "+N more" strand it is folded
into), and clicking an input or output leg brings
its row into view, unfolding its column if needed (the fee and a folded
"+N more" leg have no row to bring).
The glass view renders on the GPU through Rune's compositor
(`src/txdetail/graph/gpu/`), only when its pose, size, highlight, swap animation or theme
changed, needs no network, and falls back to the 2.5D drawing when no GPU
compositor is available or the window keeps to the CPU renderer (below). The
header's amount and the listed legs and totals follow the app's bitcoin/fiat
switch, and clicking an amount flips it;
legs are priced at the transaction's own price and stay in bitcoin without one,
when that price is not in euro, for hidden values, and on another swap leg's
graph. A switchable amount keeps the amount as its accessible name, with the
switch as its description. After a wallet sync returns, a bounded background pass fills
missing graph references through that wallet's backend. Its completion refreshes
local graph queries. The "Look up on-chain" action appears only where a lookup
could still add something: a row with no local graph, or a Bitcoin graph whose
spent outputs lack their amounts, mostly rows without a synced wallet or left
incomplete by the pass's limits or a backend failure; a local Liquid graph is
never replaced. Opening the panel starts no network request, with one
owner-approved exception: while **Settings → Privacy → Load transaction
details automatically** is on (the default) and offline mode is off,
opening a Bitcoin transaction whose spent amounts are missing asks the backend
its own wallet syncs from, and nothing else, for them (`lookup:
"wallet_backend"`). A transaction whose wallet has
no server of its own (BTCPay, a file import, an exchange) asks your servers whose
**Who runs it** is **Me**, or with none marked the one Bitcoin server you chose
(see [privacy and security](privacy-and-security.md#external-requests-complete-list)).
Nothing on the surface asks for a lookup: there is a subtle loading line, and one
quiet line when the details could not be loaded, with the step that helps: **Try
again**, **Choose server** (**Use** and its name, right there, when only the shipped
default is left to choose) or **Open connection** while offline. **Look up
on-chain** stays in the technical details. A payment confirmation that needs the
transaction waits for it and continues by itself.
Manual lookups use the wallet's own backend first and never a server
Kassiber merely ships as a default, so the panel follows whatever observes the
wallet and stays silent instead of reaching for third-party infrastructure; with
nothing configured it offers an explicit backend-setup action.
**Signatures** in **Details** shows which keys signed an outgoing payment of a
supported Bitcoin descriptor wallet. Opening the payment reads saved checks;
**Check signatures** verifies the stored transaction locally and saves the
result. The wallet's **Details** tab lists its **Signers**, where keys can be
named, and the checked payments
([what a check proves](daemon.md#signature-checks)).
**Raw transaction** at the end of **Details** shows an on-chain Bitcoin transaction's
bytes on request, coloured by input, output and witness. Pointing at a field
explains it; a click keeps the explanation and marks the related bytes. The hex
can be copied ([sources and lookup](daemon.md#raw-transaction-bytes)).
The graph view is explanatory, not a source of new accounting truth;
ownership tags such as owned wallet, external recipient, change, transfer,
swap, Coinjoin, blocker, or quarantine come from the same transaction graph and
manual-pair semantics used by the journal pipeline. If a public backend lookup
is allowed, sanitized tx/prevtx graph references are cached in the local DB so
reopening the panel can reuse them without exposing backend endpoints or raw
lookup material to the UI; the cache stores normalized graph refs rather than
raw serialized transactions, and successful Bitcoin graph lookups remain
complete for the current transaction. Hidden-sensitive mode keeps amounts and
long references masked. Reviewed paired routes, including swaps and
manual/AI-consented Coinjoin links, can show the spent and received legs; the
desktop preloads both safe graph payloads once the route is known so switching
between legs is UI-only when the daemon data is already available. Choose a
wallet above the tabs to switch the graph. A check marks the selection and
the graph title names the wallet unless privacy hides it. The editor stays on
the original transaction. Hover over the link for the recorded fee and link
provenance. A short highlight travels towards the selected wallet. On the GPU
the ribbon edges also light up from the centre. The CPU lighting stays static.

A purchase or sale without a chain graph or linked route shows the asset and
the trade value. Only a recorded total from an exact exchange execution
supplies the fiat side. A manual price or market quote leaves it marked as
unreported. A Lightning receipt shows the wallet and amount in payment order,
including fractional sats and any recorded fee. A standalone fee appears once.
Other amounts stay as recorded, even when they already include fees. The bolt
identifies Lightning without implying a routing path. An Ark payment gets the
same receipt with the Ark logo, or the mark of the store plugin that holds the
wallet. Payment hashes and VTXO IDs never trigger a chain lookup or open an
explorer. An Ark wallet's payment to one of your on-chain wallets joins both
sides with the coloured link of a swap. So does an exchange deposit or
withdrawal linked to a wallet. One without a link or a transaction ID gets a
receipt with the exchange's logo, like a purchase or sale. The transaction
graph always stays: the link sits above it, and a receipt only appears when
there is no graph to draw. Privacy mode masks both sides and
hides the fee. The link between the two sides lights up once on opening.
Both receipt and swap animations finish in under half a second and respect
reduced motion.

Open a wallet or Lightning node to replace the main sidebar links with
the current book's wallets. The book switcher stays in place. Choose
**All wallets** to return to the full table and main navigation. The title
bar's Back button still follows navigation history. In the folded sidebar,
select the wallet icon to open the switcher.

With four or more wallets the expanded sidebar includes a local filter.
Combine a wallet name, type or network with a store name, store ID or server
host and press Enter to open the first visible match. The filter checks each
store and wallet together, even when several stores share a wallet.
If a store refresh fails, the sidebar keeps the last known grouping for
this book. Switching between wallets or between nodes keeps the selected tab.
After a switch or refresh, the wallet page ignores late results from
the previous wallet or refresh. The shortcut beside the filter opens app
search. The full table also supports multi-word wallet search and Enter
respects its filters and sort order. These actions read local data only.
Both privacy modes hide the switcher and clear its search.

In Wallets & sources, on-chain wallets open on **Overview** with the balance
and its history above up to four recent transactions. The header shows the
backend and last sync when available. The tabs show transaction and coin
counts. The balance moves into the header on other tabs. Recent activity
includes the date span when known and opens in the docked detail panel.
**View all** switches to the wallet's Transactions tab.
Both views show each transaction in its own asset. For swaps between different
assets, the amount and rate belong to the displayed leg.
Other sources keep their existing tabs and monthly balance panel.

The chart uses the local booked balances from `ui.reports.balance_history`.
During a refresh the open wallet keeps its own last chart and transaction
rows visible until the new results arrive. Switching wallets clears both.
If a refresh of the same range fails, the last chart and its controls stay
visible with a warning that the values may be out of date. The warning
clears when the selected range loads successfully. If an unresolved
collateral return blocks a report at any resolution, a link to Review
replaces the chart.
Bitcoin wallets chart only BTC. Liquid and other sources also count Liquid
Bitcoin (LBTC or L-BTC). Other assets contribute neither quantity nor fiat value.
On-chain wallets offer 24 hours, 7 days, 30 days, 1 year, 3 years and All as
history permits. Short histories use daily or hourly points, with hours in
UTC. Selecting a recent range updates its end to the current UTC hour or day.
The chart starts at the first available balance. A single point stands
alone. In fiat mode the chart shows market value when every point in the
range is priced, otherwise it stays in bitcoin. Hiding amounts removes the
chart and masks transaction amounts and descriptions. Changing the range
reads only the local book and never starts a sync.

For on-chain wallets, **Details** shows source coverage, wallet settings,
balance checks and any difference between the local inventory and the books.
Other tabs link to Details when attention is needed. A sync error or missing
backend keeps its actions on the current tab as well. Other sources show
Status under the balance panel. Status gives the source's mode and state,
the period covered and the actions available to extend it. Rows for review,
failed and unpriced transactions use the wallet-scoped
`ui.transactions.dashboard` read and open the filtered Transactions page.
Pending transactions block no report. They appear beside recent activity on
Overview or in a quiet Status row for other sources. A balance check shows there only when the
latest reported balance differs (or waits for the next sync), with its
reported, booked and difference amounts, or as one quiet row when a stored
balance (exchange API, holdings check, your own entry) matches; a derived
chain or node check that matches is not shown there, since it compares the
book with the data it came from. Details keeps the coverage row for a current
source. Other tabs omit an empty Status card. "No activity after…" and Clear
statement are also in the header’s More menu.

The unlocked session authorizes source edits, asset scope changes, archiving
and restoring. **Delete source** names the source and warns that deleting it
also removes its imported transactions from this book permanently. Confirm
once or cancel. There is no passphrase or text to retype. Copying a wallet
export and deleting a whole group retain their separate checks.

Choose **Archive wallet** and confirm once. Restore takes effect immediately.
Refresh all still includes wallets that have never synced, and a full rescan
includes all wallets. An archived wallet shows
an Archived row with Restore instead of the Behind state, and once it has
synced instead of the no-backend row and Sync now (until then Refresh all still
includes it), plus an amber row while it still holds bitcoin; the wallets list puts
archived wallets that hold nothing last. The Details tab lists every balance check
with View history and Add balance, and the header's More menu has Add
balance too ([balance checkpoints](balance-checkpoints.md)); the wallets list
marks a wallet whose latest reported balance differs, and such a wallet is a
Needs attention condition until a later read shows it matching. Tabs carry
the rest. Transactions is
a table of the wallet's transactions (date, type, description, amount, value,
status) whose rows open in the docked transaction detail. Scrolling through
on-chain activity keeps three pages of up to 100 rows each in memory plus the
four latest rows for Overview. The footer counts the actual rows reached,
including earlier pages that have left memory. Scroll up to load them again.
The footer opens the full list on the Transactions page. Coins groups the unspent outputs by size
and by age since confirmation, with the largest, median and smallest coin;
these are chain facts, not tax lots, so a coin's age says nothing about its
holding period. With values hidden, the size bands show nothing, since their
counts bound the balance; a capped inventory says how many coins it covers. Details holds the connection settings, import runs, and the
Samourai and BTCPay provenance panels. All of these are local display reads;
none starts a sync.

To import an existing Bitcoin wallet, open **Add source** and select
**Hardware wallet** or the wallet export option. Kassiber reads a Ledger,
Trezor, BitBox02, COLDCARD, Jade or Specter DIY over USB. Every device in the catalog also works with an
export.

**Find USB devices** searches once and lists what is connected. A Ledger also
says whether its Bitcoin app is ready. No other device is opened by the search. A
Jade's USB chip is also used by other hardware, so the list only calls it possible. Choose the device, its address type and
account number, then **Read from device** and confirm on the device if it asks.
A BitBox02 shows a pairing code to compare first. Close other wallet apps, since
only one can use a device. **Stop reading**, Back or Escape keep the form. The
device itself may still show the request. Answer it there or reconnect the
device before the next read of that model. A read uses the device of that model
connected at that moment, so compare the fingerprint and the first addresses in
the review. With two devices of one model connected, only an export works. The
key then goes through the same review as an export, and nothing is saved before
**Save wallet**. The path is the standard one for the address type
(`m/84'`, `m/49'`, `m/44'` or `m/86'`) in the book's network. Use an export for
other paths, for multisig and for Passport.
Kassiber cannot sign, collect a PIN or a passphrase, or change the device. That
has these effects:

- **Jade** has to be unlocked over USB in another app first. Unlocking one needs
  Blockstream's PIN server on the network, and Kassiber has no code for that
  request. A locked Jade is refused without a further message to it.
- **Trezor** takes its PIN and passphrase on its own screen. A Model One, which
  wants them typed on the computer, has to be unlocked first and needs an export
  when its passphrase is on. Its firmware has to be 1.7.0 or newer; before
  that it used another USB interface. A Safe 7 speaks a newer protocol and needs an
  export too.
- **Specter DIY** answers only while it is unlocked with USB turned on in its
  settings.

On Linux the vendor's udev rules, or access to serial ports, may be missing.

For an export, paste a public descriptor, a supported plaintext BSMS coordinator record or an
account key, scan a QR code, or choose or drop a public file. Animated QR
codes work in both common formats, BBQR and BC-UR (`ur:crypto-account`,
`ur:crypto-hdkey`, `ur:crypto-output` and `ur:bytes`): hold the camera on the
display until every frame is in. The camera scanner needs macOS. Elsewhere, put
the text of all frames into one file, one frame per line, or use a PNG or JPEG
with a single QR code. A transaction, a private key, one key of a multisig
wallet, frames of two exports and exports over 64 KiB are refused with the
reason. An account code usually offers several address types; select one as with
a Bitcoin Core export. Keep backups and recovery words out of the form. Anyone with an account key can follow the wallet's activity.

Choose the address type from the original wallet for a bare xpub or tpub.
A Bitcoin Core export can contain several accounts. Select one and compare
its network, policy, key origins when available, and first addresses on the
original wallet before choosing **Save wallet**. A new unbound book defaults
to mainnet. Select the correct book network before importing test-family
keys. Checking an export is local. Sync after saving is opt-in.

A new Bitcoin or Liquid wallet starts on the server that most of the book's
active wallets use, or on the default server. Choosing a server contacts none.

If there is no compatible Liquid server, **Choose server** opens Settings →
Liquid before asking for the wallet export. Pick BullBitcoin or Blockstream
on Liquid mainnet, or add your own server. **Connect & save** tests the
selected endpoint. After a successful save, the wallet form reopens. Saving
the server and adding the wallet are separate actions.

**More → Wallet icon** gives a wallet a picture and a color. It replaces the
logo in the wallet list, in the sidebar and on the wallet's page. The choice
stays on this device, in the desktop preferences: two numbers under a hash of
the book and the wallet, without a name. Hiding amounts shows the usual logo
again, and **Use default** removes the choice.

For a Bitcoin descriptor wallet, **Details → Output descriptor** lets you
show the checksummed public descriptor as text or QR, copy it for 30 seconds,
or save it to a new `.txt` file. Large descriptors use rotating BBQr frames
up to 32 KiB. Only an explicit action requests the descriptor. Hiding sensitive
data, leaving Details or locking the book closes the viewer. Anyone with
the descriptor can follow the wallet's activity. Keep saved copies private.
**More → Copy wallet export** retrieves the original stored material.
Encrypted books require the passphrase. For a plaintext book, you enter
a fixed acknowledgement that does not verify your identity.

The Coins tab includes a read-only UTXOs table for chain-backed
wallet sources. Refreshing a descriptor/xpub/address wallet updates the local
output inventory, and the table shows current unspent transaction outputs with
outpoint, amount, confirmation state, receive/change branch/index when known,
address or safe label, and source freshness. Scroll to reveal 50 rows at
a time. The desktop reads further pages of up to 500 coins from the local
inventory as needed and checks the returned page number, wallet, freshness,
totals and outpoints before appending them. A failed request offers **Retry**.
If an older daemon omits the page number, the loaded rows stay visible.
Update the daemon or use the bundled version to load further pages.
Sort the loaded rows by size, chain date or outpoint.
A label imported for the coin, or else for its address, stands in front of
the branch and index.
The breakdown above the table describes the first page and indicates when
that sample is partial. Selecting a coin looks up its transaction locally.
Hiding values masks labels and identifiers and removes the copy controls.
The coins of a [BTCPay store's wallet](backends.md#coins-of-a-btcpay-wallet)
come with each sync. Sources that hold no coins to list (file imports,
exchange accounts, Bark wallets and payment ledgers) have no Coins tab.
Where a list is missing for another reason, the tab names it and offers the
step that changes it: refresh, replace the BTCPay key, choose a server, or
edit the wallet, for example to add a Liquid blinding key.

On an active Bitcoin descriptor wallet or an account key with a single
script type, open **Addresses** to browse receive and change independently.
This requires a bound book, matching account branches and a fresh local BDK
observation from an Electrum sync.
The tab is hidden while sensitive details are hidden. Enter an index such as
`42` or `#42` to jump both lists to that row. Clear the field to start at zero.
Scrolling loads 50 more entries on that branch. Bitcoin addresses are shown in
groups of four characters, here and wherever the app lists them: coins, key
exposure, the transaction graph, Chain Analysis, address checks and wallet
setup. Selection, Copy and CSV export keep the full address without spaces.
An address pasted in groups into an address check, a wallet's address list or
the search is read as the address.
A label imported for an address stands above it, whether or not the address
was ever used. Labels are names only and stay out of the CSV.
**Not observed** means the local snapshot has no output for that address.
An address beyond the scan horizon may already have been used. Browsing
neither reserves addresses nor changes the sync range.

**Check signature** in the same tab, or **Check a signed message** in the
search from any page, checks a message someone signed elsewhere. Enter any
Bitcoin address, the message and the signature. Kassiber answers on
this computer whether they fit, and saves nothing
([what it covers](daemon.md#signed-messages)). A valid signature means that
whoever made it could use the address's key for this message. It does not show
who that was, when, or who owns coins, and it never changes ownership evidence
or source-of-funds facts.

Turn on **Key exposure** to check both branches against the wallet's
[local report](key-exposure.md). The switch starts off and the desktop
remembers it across wallets. Select a key icon to see the assessment and
the recorded receive, spend and unspent counts. A dash means the report
has no matching assessment. Filters apply to the rows already loaded in
each list. While filtering, use **Load 50 more** on either list to extend
that branch. Filters leave the CSV range and contents unchanged.

**Export CSV** lets you choose either branch and any inclusive range of up
to 1,000 addresses between indices 0 and 2147483647, including rows outside
the current view. The file records the network, branch name and number, index,
address, observed and unspent output counts, and balance in whole satoshis.
Choose a new `.csv` file. Anyone who sees it can link the addresses and
balances. A changed observer snapshot requires reopening the tab.

[Assistant](ai.md#agent-access) and [MCP](mcp.md) address requests have
separate permissions. With full agent access, a request can share up to 20
addresses, their activity and balances. Chat asks you to confirm each
range. MCP follows the host's approval policy. Neither can export the CSV.

Overview shows a readiness action when the book needs attention. It takes
you to the issue or reprocesses stale journals in place. When there is no action or sync status, the
widgets start at the top of the page.

A book without connections and transactions asks where they are instead of
showing empty widgets: search, a wallet, an exchange or a file. Each choice
opens Add connection. **Explore first** shows the widgets until the book
is opened again. Node setup and missing Core credentials come first.

Use **More actions** to edit the layout or open a widget's context menu
to resize or remove it. The grid fits up to six columns and drops to a
single column when two tiles cannot fit beside the dock. Resizing keeps
the saved order and widget sizes. Figures adapt to the available space,
including when amounts are hidden.

Overview, Wallets, the book-set overview, and the Reports metric strip read the
daemon's `fiat.completeness` block (see [the daemon reference](daemon.md)) instead of
trusting cost basis as-is. When the only holds are unconfirmed payments
and the booked history is current and priced, Overview labels cost basis and
gains as **Booked holdings**. It values the booked quantity for that comparison.
The displayed wallet balance can already include the pending payment. The
latest chart close values the booked quantity at that day's closing rate.
For book sets the chart values each book's booked quantity at its own closing
price before adding the values. A missing required quote leaves the close
incomplete. The tooltip and expanded chart identify the booked figures.
Earlier gaps stay marked and the basis line stops at the gap.
Review labels these payments as awaiting confirmation.
A wallet sync after confirmation can clear the hold. Report checks still apply.

For other incomplete histories the fiat portfolio card turns amber
and shows an Incomplete or Outdated badge instead of the "vs cost basis"
percentage. It names the BTC without cost basis and links to Review, or to
Journals when stale. The holdings header drops its unrealized percentage.
Chart points from the first gap on show cost basis, average cost, and
unrealized as "—" with an explanation, the average-cost line stops there, and
earlier points keep their values. When average cost is visible, a hatched
region marks the plot from the first incomplete day onward (the whole plot if
the start is unknown). A label pinned to its boundary line, and the chart
summary's amber note, open the same explanation: BTC balances stay exact, and
each cause (stale journals, quarantine, custody gaps, missing prices) links to
the page that resolves it.
Without a market rate, fiat values show "—"
instead of €0 or -100 %. Custody gaps and missing prices also show in the
readiness pill. Book-set rows get a per-book badge, and
the fiat total says how many books are incomplete. Reports marks cost basis,
gain/loss, and indicative tax as Provisional while journals are stale or
quarantines, custody gaps, or missing prices exist, and names the cause with a
link to the page that resolves it. Reports copy stays English under the
deferred reporting-language policy in [i18n.md](i18n.md).

**Where did this come from?** in a transaction's menu or detail opens
**Source of funds** directly on **Trace & resolve** for the full selected
transaction. It is also available under Extras without developer tools.
Opening an incomplete route assembles local links once per target and book
revision. After a decision changes the book, the trace can continue from a
previously blocked hop. The graph distinguishes wallet or exchange records,
owner confirmations, declared gaps and declared sources. Its shared
transaction list shows the owner's amounts, including rounds with no net
change. A confirmed fee is labelled separately from the evidence for the
movement.

The questions above the route cover the **whole book** because a trace
can stop before it reaches the affected wallet. A shared difference can
be a mining fee, a service fee, a payment or a loss. For a service fee or
payment enter whole sats. The rest is the mining fee. A loss needs separate
tax review. A mining fee suggestion is optional, and a batch requires
selecting the similar transactions and checking each amount. A receipt can
be reviewed as income. When records are missing, confirm continued control
only if you recognize both sides. The report still identifies the gap.
Leave unrelated or uncertain questions open.

**Preview changes** shows the journal and tax effects from the same
review plan used by the assistant. **Apply decision** confirms the
displayed plan for this book and revision. Recent shared differences and
bridges can be reopened through another preview. The assistant receives
the selected target and recipe when you ask for help. The
[report's export checks](source-of-funds-review.md) and confirmation of
the current disclosure preview still govern PDF and evidence bundle export.

New and reopened reviews start with **Minimal**. Check the destination,
source totals, evidence by amount and the number of purchases with a linked
bank entry. The preview uses the same saved evidence split as the PDF.
Decide whether the recipient needs the target transaction ID. For appendices or an evidence bundle,
clear **Share only the summary** and review the additional disclosures.
Changing targets resets the disclosure choices. The regular report export
panel also starts with minimal disclosure enabled. The audit package has
separate settings.

The Rune scenes `provenance-sof-story`, `provenance-sof-story-entry`,
`provenance-sof-story-batch`, `provenance-sof-story-preview`,
`provenance-sof-story-history` and `provenance-sof-story-export` use the
isolated [regtest story](../../tests/integration/coinjoin_story.py) books.
Use a disposable copy of the Whirlpool book after journal processing.
Run the entry, trace, batch and preview scenes before answering the fee
questions. Run history and export on the completed book. The scenes find
the cold wallet's outbound transaction automatically. Pass `--tx` to
inspect a specific transaction. Preview requests a plan without applying it.

Headless runs need `KASSIBER_DESKTOP_PREFS_TOOLING=1` and an absolute
`KASSIBER_DESKTOP_PREFS_FILE` outside the disposable data root. Seed that
temporary file with the synthetic book's launch target so the route opens the
book. An empty preferences file opens Welcome.

```json
{
  "schemaVersion": 2,
  "ui": {
    "launchBook": { "target": "launch", "encrypted": false, "customBackend": false }
  }
}
```

### Matches and transfers

Review collects decisions that need the owner. **Transactions → Matches**
(`/transfers`, also reached from `/swaps`) brings together purchases,
sales, transfers and swaps. The comparison uses local prices. Liquid Bitcoin
(`LBTC` or `L-BTC`) uses the Bitcoin market price in the same currency.
The list and annual comparison keep the original asset symbol.
The execution rate, the effective rate including known costs, and the
market rate can differ. A difference from market price can include spread or
timing and does not establish a fee. The toolbar above the list opens
**Transfers**, and **Trades from bank payments** for trades without an export
(see [bank statements](bank-statements.md#in-the-desktop)). Its **Market comparison** chart icon
shows the average deviation of effective rates from market prices for
purchases and sales by year, provider, side, asset and currency. Select a
group to filter the history. The filter remains visible when you close the
comparison. Trades without comparable rates are excluded
from the average.
Only current, unambiguous journal entries supply booked basis or gain.
Missing prices or stale journals leave the remaining observations visible.
If the book, local graph, journal publication or a benchmark quote used in
the comparison changes between pages, Matches reloads the first page and
clears the annual selection.

Expand a row to follow the amounts from left to right, or from top to bottom
in a narrow window. Select a station backed by a transaction to open it.
An approximate market value marked **≈** leaves the payment unknown. Each
arrow shows the recorded fees for that step in their original units.
The label distinguishes a network fee attested by the owner from one
reported by the provider.
The first price comparison shows the market rate, effective rate and
deviation when available. **Calculation** reveals secondary amounts,
quote sources and available journal figures.

Complete possible sequences appear once, with the original outgoing amount
and final receipt. Splits and merges keep each endpoint separate. Expand
the row to follow the intermediate amounts. A strip of pixels in the colours
of both networks, the same as in the transaction panel, joins the two sides
and lights up once when a row opens. Reduced motion keeps it still.
Unbroken strips show individual
movements. Dashes mark a possible connection between bookings or an
estimated amount. Hover or tab to a row to preview up to three intermediate
asset symbols when the full linear path fits. Hover or focus a transaction
on the expanded path to see its time and rail. Hover over the market rate
to see the quote source, also available under **Calculation**.
**Steps and rates** gives access to the individual
transactions, rates and journal figures. The comparison filter, open
matches and longer paths keep individual rows with the selected event
highlighted in the sequence. When a receipt and a later spend share one
displayed amount, **Open send** opens the outgoing transaction for that
step. On a linear
path, the overall rate compares a known fiat payment with the final quantity
received or original quantity sent. Branches show which steps supplied each
amount. A partial view shows up to 12 nearby steps. An unresolved match
stops that branch and leaves earlier steps visible. These [local suggestions](daemon.md#transfer-pairs-and-exchange-economics)
leave the book unchanged.

**Missing wallet?** appears inline when a known Bitcoin outflow and a later
receipt are connected by up to three locally observed spends. Expand the row
to see each amount and the change from the previous step in sats. If the
path is too wide, the amounts appear in a compact list. Select either
endpoint to open its transaction.
Developer tools also offer **Review gap** for the corresponding custody case.
The search is automatic and local. The owner of the intervening funds and
the reason for any difference remain open. No wallet or transfer is created.

Both privacy modes hide comparisons and skip the economics read.

Review sits in the main nav and collects what waits on the owner, each item
decided where it is listed. **Matches → Transfers** (`/transfers?section=tools`) and
the advanced custody tools (`/custody-gaps`) use
the same pieces as Overview, Transactions and Wallets: a first row with the
status selector, Recalculate journals while the journals are stale, and the
actions, Link manually first, a stat strip (linked
transfers, and what moved between wallets in the display currency), and one
card per status, picked with the status selector at the top left of the page
(drawn like the period selector on Transactions, each status with its count): **Needs you** (held questions
and open suggestions; it opens first while it holds anything), **Linked**,
**Unlinked by you** and **Set aside**, the last two only while they hold
anything. Clicking a linked transfer opens it in a panel beside the table
when the page is wide enough, the row marked, and as a dialog otherwise. Link
manually docks in the same place (one panel at a time; a transfer opened while
a link is being made comes as a dialog that offers no link of its own, so the
link is not lost), and the lists size themselves by the room beside the panel.
The link is one tree that moves between the panel and the dialog, so its
picks, search, answer and running check survive the page changing width; the
panel takes focus when it opens and gives it back to where it was opened from. **To sort out** asks about each held move once: a send
whose automatic link the owner removed and that the journals now hold reads
as the question it leaves open ("You unlinked this ₿… send from A. The coins
arrived in B, which you own, so Kassiber can't book it as a payment. What was
it?") with the answers the core allows: link it back
(`ui.transfers.dismissals.delete`), choose a different receipt with Link
manually, or, with developer tools on, describe it as a custody component. The
core has no decision that books such a send as a payment or its receipt as
income, so none is offered. The part of a send the owner linked that no
receipt covers yet is asked about the same way: the core's residual hold
(`reviewed_residual_suspense`, named by the hold's `review_pair` action) on a
pair with `shares_legs` whose send has more left than a fee could be, over 1%
of the transaction and over 2,500 sats, the matcher's own fee limits. Its
answers are linking the receipt the rest arrived in, which anyone can do, and
the missing-wallet review the hold already had (developer tools; without them
a line says where that is). A smaller shortfall on an ordinary link, such as
an exchange fee taken off the amount, is not a part waiting for a receipt: it
stays the missing-wallet hold it was, and the transfer's details name it as
the fee between the two sides. A hold that names a pair for another reason
(an old fee allocation to repair) is not read as a rest. A
hold a missing-wallet review explains is shown there read-only. The full
gap tools are in the developer-gated advanced section. Source of funds
also offers individual gap decisions. Needs you holds the open
suggestions (the same list as Review's; with none, one line whose info icon
says what Kassiber checks, with Check again; several suggestions can be ticked
and set aside in one step, with one Undo); Set aside lists the suggestions the
owner set aside, each with Restore; Unlinked by you lists the pairs the owner
unlinked whose legs are free again (from `ui.transfers.list` with
`include_unlinked`), each with Link again and Link differently; and Linked has
one row per transfer linked automatically or by the owner. Every row's menu
opens its send and its receipt on Transactions (`/transactions?tx=<id>`); for
two sides that count on their own (unlinked or set aside) it also leads to
each transaction's tax tab, where saying what it was (a payment, income) is
decided with the core's preview. The page menu's Look for transfers again
recalculates the journals, which runs the matching again. A row shows the date, the route with
each wallet name cut in the middle so its last words stay, the amount (exact
bitcoin with the leading zeros dimmed, or the value at the sending
transaction's price when the display currency is fiat), the sending
transaction's network fee in sats (or a swap's recorded fee), its type
(Transfer, Peg-in, Peg-out, a Lightning or chain swap) with Taxable as the only
coloured chip, and how it was linked: an icon for automatic, a coloured one
for by you or by a rule, the reason behind an info icon aligned down the
column. A link that is one transaction seen by two wallets cannot be unlinked;
its menu has no Unlink. A transfer whose send is linked only in part reads
Part linked in the Linked column, the amount left behind its hint, and its
details say the same and offer Link the rest. While the journals recalculate, the
suggestions and counts stay as they were before the decision and Unlink waits,
so a read of stale journals never offers moves that are already linked.
Narrow, the fee and the time give way first. Prices come from
the core: `fiat_value` and `fee_fiat_value` on `ui.custody.lineage.snapshot`
rows and per-leg `fiat_value` on `ui.transfers.list`; an unpriced move says
Unpriced. Clicking a row opens the transfer: both legs with their transaction
ids, the difference between them and how it was linked, with Unlink. Unlinking
shows what changes first: the core's dry run for an automatic link, or what the
core does to a pair, worded from its tax treatment (a taxable pair already
counted as a sale and a purchase, so its tax figures stay). What happened is
then said where it happened: on the Linked list, a strip at the transfer's row
(or where the row was) with Undo that stays until it is closed, read out
through the page's one live region; on any other
list, a short toast with the same Undo in the app's toast stack, never both (Undo restores an unlinked
pair with its terms at once; it waits while the journals are processed). After
a link that leaves part of its send, the note offers Link the rest. Nothing is
repeated as a banner after a reload. **Link manually** is one
screen: the send and the receipt side by side on top, and under them either
the list for the side that is still open or, once both are chosen, the check.
It usually opens with one side known (a suggestion's Review… or Choose another
receipt, a held question, Link differently, a `link=<transaction>` deep link
from Transactions or Review), so the usual path is one pick and one
confirmation; Link again opens on the check with both. A transaction that is
not in the book says so and leaves both sides open. The list is a table (when,
wallet, amount, difference to the chosen side, what the transaction is booked
as today) read from `ui.transactions.list`, at most 200 rows and said so when
there are more, with one search field (wallet, txid, note, or an amount, which
brings the nearest amounts first) and one time choice (a window around the
chosen side, three days at first, or a year when nothing is chosen yet). When
the time leaves the list empty, or with nothing in it that fits the chosen
side, it says what it looked through ("No receipt within 3 days of the send")
and one button widens it a step: a week, 30 days, any time. Every row opens
its transaction on Transactions. The
matcher's suggestion and a transaction with the chosen side's own txid come
first, then amounts and times that are close; an amount that is no fee (more
arrived, over 10% missing, another asset), the same wallet and a receipt
before its send are listed after them and coloured, never hidden. Linked and
excluded transactions stay listed last and cannot be picked, except a
transaction whose links leave part of it open (the same rule as above:
`shares_legs`, and more left than a fee could be) when the other side makes an
ordinary move within one asset with it; a swap, a peg or a Lightning hop
cannot take the rest of a transfer, since the core keeps those one to one,
and such a candidate is listed with that reason and cannot be picked. A send that arrived in several receipts, or a
receipt fed by several sends, is linked part by part, each link an ordinary
pair with its own dry run, and the list and the check are then about the part
that is left ("₿0.4 of ₿1 still unlinked"). Selecting several candidates in
one step is not offered. Arrow keys move
between rows, Enter picks. The check names the difference in a sentence, says
what the link counts as, and shows the core's dry run (`ui.review.plan`): holds
it clears or creates, whether reports wait, and each tax year that moves as a
sentence. Within one asset the core links only as the owner's own coins moving
with their cost basis, so that is stated and nothing is asked. Between two
assets (BTC and L-BTC, or a swap into another asset) the owner answers "Was
this a sale?" with the two consequences spelled out; the answer starts from
the pair's old terms on Link again or from the matcher's proposal for that
exact pair, and otherwise nothing is assumed and the dry run waits for it.
Which answers the book allows is read first (`ui.transfers.pair_options`):
where it counts the move as a sale only, that is stated with the reason
instead of asked; anything else the read says leaves both answers on offer
and the dry run decides. The
kind (peg, Lightning swap) is read from the two sides or taken from the
matcher or the old pair; it is not a choice here. Everything worth a second
look (more arrived than was sent, amounts that don't match, over 1% within one
network, a receipt dated before its send, the same wallet, a side that is
already linked or excluded) is listed once in one warning, and with any
serious one, or when the link itself puts transactions on hold, the button
reads Link anyway. A large shortfall within one asset is one warning that
names both things it can mean (not the same coins, or the rest arrived in
another transaction and can be linked next), and holds a link creates are
said once. The dry run shows how long it has taken, waits while the
journals recalculate, is reused for the same change and book version, and is
joined instead of started again when the dialog is reopened while it runs. A
refusal by the core is put in plain words above the core's own; another
failure offers Try again. If the book changed between the check and the
confirmation, nothing is linked and the check runs again. After linking the
dialog or panel closes and the note at the row (or the toast) offers Undo
(`ui.transfers.unpair`).
The screen and its dialogs say link / Verknüpfung; the CLI keeps `pair`. With
developer tools on, the advanced tools (missing wallets, components, scan
coverage) are a secondary section of the same route; linking rules and saved
views open in a sheet from the menu. A rule reads as one sentence (what it
matches, then the kind and treatment it records), marks the suggestions it
matches with a Rule chip and fills in its terms when they are linked; deleting
one asks first. The
pages with the remaining full tools (Journals, Reconcile and
Source Funds) sit under Extras above the calculators; the fold opens and is
marked whenever one of its pages is open, however you got there.
**Review** lets you answer the first three questions from the current Smart
Import receipt directly. The remaining questions open in Smart Import.
It then shows transfers, since linking a move can also resolve a quarantine. The **Tools** menu opens Smart Import, the transaction review
queue, manual linking, address checks and tax export comparisons. The clock
opens routine report blockers. Processing failures and transaction-specific
fixes stay visible during rechecks. **Can't be booked yet** holds the
quarantine causes, as [custody resolution](custody-resolution.md#why-a-transaction-is-quarantined)
describes, with the journal freshness warning above them. Report blockers
and causes affecting more transactions come first. Pending confirmations
come last. Several missing spot prices share one expandable card with
[automatic Kraken prices](price-history.md) and manual entry. Each cause card
keeps the full instruction behind its info button where its buttons already
say what to do. Each card lists its
transactions folded to three, with one Show more that shows the rest of the
loaded page and then loads the next. A cause of approximate prices held for
review offers **Accept these prices**, which accepts all of them in one
previewed step (`accept_coarse_prices`). A price cause also offers **Enter
prices**: a field per row for the receipt's total value or the price per
unit, in the book currency (`summary.fiat_currency` of
`ui.journals.quarantine`). Input is read in the owner's number format; a
leading zero always starts a decimal, and the preview lists each price as it
was read. Rate fields and their confirmation name each transaction's own
asset, including when a cause holds several assets. Up to 50 typed prices go
through one previewed step as
`price_override` operations, each saved as exact and revertible from the
transaction's history.

Review shows one open transfer question with the two wallets, amounts,
matching evidence and any fee. **Later** moves it to the end of this visit's
queue without recording a decision. Several eligible transfers share a
summary. With no exceptions, it shows the date range and totals each side
only if the amounts are known and use the same asset. **Edit selection**
opens the list in pages of 20. Tick or untick matches across pages. Closing
the list clears the selection. **Preview** requires every selected match to
still qualify. The menu can also set selected suggestions aside.
The decision status masks wallet names while sensitive details are hidden.
An exact match without competitors has Link, which links it with its default
kind and policy, or a matching rule's; a likely match or one with competitors
has Review…, which opens Link manually on its send with the alternatives as the
choice. A menu holds Not my transfer, which sets it aside, and Choose another
receipt. **Preview** shows up to 250 matches in one step, including the
routes with their amounts, the transactions on hold and the tax by year, before
and after. The core names the matches (`batch_kind` of `ui.transfers.suggest`
with `batch: true`). Review and Transfers use the same preview. A match the owner unlinked before is never among them, nor is a
taxable or competing one or an ownership proof; those are linked one at a time.
The confirmation applies [exactly the preview](custody-resolution.md#a-batch-of-exact-matches). A decision can be undone for 20 seconds
(`ui.transfers.unpair`, or `ui.transfers.dismissals.delete` for a dismissal).
Once the owner stops deciding, the journals recalculate. That is local and
makes no network request. The queued refresh survives navigation, including a
decision response received after leaving Review. It carries the originating
book scope and is abandoned after a book switch, leaving that book visibly
stale until it is processed. Until it finishes, the list keeps its earlier
reading less what was decided, because a read of stale journals lists more
candidates than are open. One number counts what is left: `ui.review.badges`
`review`, which is `quarantine_attention` plus the cached transfer candidates
(an ownership-graph move counts once, under its held transaction).
The sidebar's Review badge, the bell and search show it, in red while a
quarantine holds rows back from the reports, and so does Overview's readiness
pill while a quarantine is open and nothing more pressing is. Stale journals
with nothing else open show a dot. The side panel's Review shortcut opens
the same Review page. A dismissal is
stored with an English reason whatever the app's language, like accepted and
entered prices. `/quarantine` and `kassiber://quarantine`
open Review, and the native menu's Review item keeps Quarantine's shortcut.

Review also lists stored report blockers, including unresolved loan
collateral. It reads stored data on entry and after the book changes.
The all-clear state requires an explicit ready result for the current book.
The sidebar count still measures the journal and transfer queues.

Reports shows one tax year from `ui.reports.capital_gains`: whether it can be
filed, its result and how that result is built, and the files that carry it.
It lists no rows; those stay on Transactions. Proceeds, cost basis, and
gain/loss come from the payload's full-year `totals`; the gain/loss tile names
the income and the tax-free Altbestand gain (from the breakdown's `tax_free`
group) it includes. For an Austrian EUR book the payload carries the core's
indicative tax (`indicativeTax`: 27.5 % of KZ 172 + 174 − 176, with KZ 801
listed and never estimated). Expand **Tax rules** under the figures to read
the core's notes on the estimate. A year before 2022 has no crypto Kennzahlen
(`e1kvApplies: false`): the screen states only KZ 801, shows no estimate,
says so in the readiness notice and Tax rules, and offers no E 1kv tax report.
Rows dated before 2022 have no crypto field in any year. 2022 is reported
whole under the new rules, as if the taxpayer opted for them for January and
February (§ 124b Z 384 lit. c EStG); the estimate's notes say so. Generic books get no estimate, and a region the
screen does not recognise reads as generic, never as Austrian. While the
completeness read is still loading, the readiness notice says so and nothing is
marked Provisional; a failed read or one without completeness stays
"Completeness unknown". The page also reads the core's report barrier
(`ui.report.blockers`, the same maintained read as the report): its own checks
name the specific cause first, but the year never reads "Ready for reports"
while the core answers `ready: false`, has not answered, or failed to answer;
the notice then shows the core's first blocker (a pending Silent Payments scan,
for example) and how many more there are. The notice wraps above the metrics.
When collateral is the only blocker, the notice links to the affected
transaction. A refresh failure links to Wallets & sources to check the
connection, since that failure may be known only to the current report
request. With several blockers, open Review to see stored blockers and
the number of unresolved collateral groups. The collateral entry in Review
and any PDF preview blocked by collateral link to the same transaction.

The breakdown card starts with a compact annual summary. An Austrian book
shows E 1kv fields 172, 174 and 176 with the core's cent amounts. KZ 801
belongs to the separate E 1 and appears in the summary when populated or
before 2022. Expanding the card shows all applicable fields, including empty
ones. Tax-free Altbestand, tax-neutral swaps and rows without a field stay
visible in the summary when present. Rows without a field may still be
taxable, so they show in amber, mark the figures Provisional and keep the
year from "Ready for export".

A year with customer payments or refunds shows them in a card of their own:
received, refunded and the revenue left, plus refunds of payments that are not
booked as customer payments. The transaction's Tax tab records both kinds; a
refund offers the payment it pays back there, and Details shows the link on
either side only once there is one
([customer payments and refunds](tax.md#customer-payments-and-refunds)).

The other countries with a dedicated report show the selected year's
`countryFigures` first. Germany shows the Anlage SO holding period, income
and exemption thresholds. The US shows Form 8949 boxes and Schedule D lines
when the form year is known, plus ordinary income and any fee basis. The
other summaries cover the Swiss securities statement, Irish CG1, UK SA108,
Spanish IRPF and Japanese NTA figures. The headline overall result includes
income. Missing amounts appear as a dash.

Books without a country form use journal amounts for the selected year in
the book currency. Australia separates holdings by the one-year anniversary
before any CGT discount. New Zealand, India, South Africa and books without
tax residence show disposal results and income separately. Generic books
use their configured holding period. Expand the card to see the underlying
groups and transaction links.

The journal breakdown groups gains by holding period and lists income separately.
Each row's transaction count links to Transactions filtered to exactly those
transactions (`txids`, from the payload's `breakdown`); a group of more than 128
opens the whole tax year instead, since the Transactions filter takes no more:
the year's own bounds in the book's zone (its `taxYear`, else the country's
calendar year), computed with the core's zone calendar
(`crates/tax-countries/src/calendar.rs`, compiled into the app) and passed as
the list's `since`/`until`, shown as a clearable date-range chip. How
a single gain was calculated opens from the Calculation row on the
transaction's Tax tab, which `ui.journals.events.list` feeds with an
`explanationReference` for realized disposals and income.

The **Tax rules** row shows the book's country and selected method. It opens
independently of the journal breakdown. Expand it for the full method, the
applicable rate, the Altbestand or holding-period rule, the tax year and time
zone, and a link to the book settings. Leaving Reports collapses both rows.
Readiness and coverage warnings remain visible when the rows are closed.

**Exports** groups the six destinations by task.

- **Tax and bookkeeping** offers the year's E 1kv for an Austrian book or
  the full history for other books, plus the annual bookkeeping handoff (XLSX).
- **Assets** shows the tax year for **Portfolio performance** (the summary
  PDF) and the cutoff date for the wealth statement.
- **Evidence** offers the audit package and **Source of funds**. Each has
  its own selection and disclosure controls.

Open a report to see its options beside the document. For an Austrian tax
report, choose a year under **Tax year** for the E 1kv or **All years and
wallets** for the full history. For years before 2022, the E 1kv had no
crypto fields. The report view lets you change the year or open that year's
bookkeeping workbook. Opening it does not export a file.

The report name appears in the window title bar. Use the sliders beside
the format to hide the options and give the
document more room. The year or cutoff date moves beside the report name.
The PDF keeps your place and zoom setting. Switching between PDF, XLSX
and CSV keeps the options hidden until you use the same button or Escape.
Drag the divider to resize the options or double-click to reset. Narrow
windows wrap the header and stack the panes.

Tax and wealth tables and the annual bookkeeping workbook use the same scrollable
grid as chat. Use the tabs to switch worksheets or CSV tables. Changing
options or formats writes no file. A table preview larger than 4 MiB is
unavailable, but you can still export it if the report is ready. The audit
package keeps its evidence checklist. Source of funds has its own review
and PDF preview. The ledger's own exports stay on Transactions.

For portfolio and wealth exports, search wallets by name or chain. **Select
matches** adds the visible wallets to the checklist. **Apply** confirms the
selection and updates the preview. If a refresh removes all selected wallets,
choose at least one again before previewing or saving. **Today’s balances**
adds a current snapshot to the summary or Austrian tax PDF, separate from
the selected period. The tax PDF leaves it out by default.

The wealth statement defaults to December 31 of the selected year or
today's UTC date, whichever comes
first. An explicit calendar selection takes precedence.
The PDF confirmation appears below the report row. Reopen the row for
options or another format. After a direct save or a return from a
saved preview, the report and exit-tax PDF buttons show the result for
three seconds before accepting another save. The confirmation calls out
missing rates in saved wealth and exit-tax PDFs.
Other export results appear at the top of the panel.

**PDF preview** uses one viewer for the summary, wealth, tax, exit-tax and
source-of-funds reports. Report settings sit beside the preview. The document bar holds the save action.
In standalone PDF previews, the sliders open options for the current report. For source of funds, **Edit selection** returns to
the disclosure form. The book's tax country determines the PDF language.
The last page shows **Kassiber Proof** with a blurred **Preview only**
placeholder. Exporting the PDF creates the scannable code and, when enabled,
the proof. The one-page transaction confirmation keeps its separate code.
The preview opens at 100% when the page fits horizontally
and at **Fit width** in narrower windows. Automatic zoom stops at 100%
as the pane grows. Use **Fit page** to see a whole sheet. The page number
and total sit between the navigation arrows beside the zoom controls.
Use the up and down chevrons, arrow keys or Page Up and Page Down to
turn pages. Minus and plus change zoom by 25 percentage points.
Click the percentage to fit the width, then **Fit width** to return to
100%. The viewer scrolls continuously, loading nearby pages as you go. At an explicit zoom above 180%, the desktop
renders an additional, sharper image of the current page from the same
in-memory drawing. Escape closes the split preview. After saving, it returns to the
page with the confirmation.

**Saved reports and [assistant analyses](ai.md#working-with-tables-and-cached-prices)**
open in document tabs. Click a confirmed PDF,
CSV or XLSX export filename to read it alongside the conversation. PDFs
use the same paper and toolbar as Reports. Drag the
divider to resize, or double-click it to restore the 40/60 split. Maximize
the document to hide chat temporarily. Narrow windows show one pane at a
time. The back arrow returns to chat and the file button brings the document back.
Hover over a tab for the full filename. Click its close icon, middle-click
the tab or press Escape to close the selected document. Right-click for
file and tab actions. Closing the last document restores the previous panel.

In Reports, **Open** on a saved document opens a local snapshot. Use
**Open externally** to launch the system viewer. In Imports, click a
directly selected CSV, Excel (.xlsx) or PDF file to inspect it. In the
connection form, use the open button beside the source file. Close the
document to return to the review. Folder scans keep their numbered
summaries. Select a file directly to open it.

CSV and Excel previews are read-only. Scroll in either direction and drag
across cells to copy a range. Use the tabs below the grid to switch worksheets or CSV
tables. Each keeps its scroll position. The full report and wealth statement
store their CSV tables in a ZIP. Austrian E 1kv uses a folder. Both open
directly without unpacking anything.

For a PDF, CSV or XLSX pasted or attached to chat, click its card in the draft or
sent message while the file is still attached. This opens a local snapshot
beside chat. In a spreadsheet, zoom with minus and plus or click the percentage to reset.
In dark mode the grid adapts workbook fills and text for contrast. Select
a cell to see its value or formula above the grid. A **ƒx** marker means
the file supplied a formula without a cached value. Kassiber does not
calculate it.

Drag across cells to select a range. Copy the selection with Cmd+C
(Ctrl+C on other platforms), or choose **Ask about selection** to add
the sheet number and range to the draft. From Reports or Imports this also
attaches the displayed workbook or the selected CSV table. You can add a question before
sending. The range identifies the cells of interest. The whole workbook
remains attached under the usual sharing settings. Removing it closes
its preview. Reattach the file to preview it again in a restored chat.

Use **Add to chat** in the document bar or a tab's context menu to attach
the saved copy to your draft. For a CSV bundle this adds only the selected
CSV. For Excel it adds the entire workbook. Type a question and send it
when ready. While a saved document is open or a PDF or table is in the draft, ordinary
questions omit the page behind the chat. Pinned items and explicit page requests
keep their own context. Closing a tab leaves the attachment in place.
Remove it from the draft or, after sending, use **More actions → Attachments**
to stop including it in follow-ups. The original message keeps its file card.

Up to four documents stay open per conversation. Opening a fifth closes the oldest.
Each tab holds a snapshot of up to 32 MiB. Close and reopen the tab to read
a changed file. Viewing a saved PDF requires
the [local document reader](privacy-and-security.md#isolated-document-readers).
If a saved report preview is unavailable, use **Open externally**. In Imports
or the connection form, open the original file from its folder in your
usual PDF reader or spreadsheet app. Live report previews and saved tables
work without the PDF reader.

**Names and IDs** defaults to **Hidden**. Choose **This PDF only** for a
single version or **Until I leave Reports** for subsequent exports. Choose
**Hidden** to revoke permission. Changing wallets, year or format clears the
one-PDF permission. The standalone viewer also offers **Names and IDs for
this PDF only** in **PDF options**. Exit tax has its own switch.
The Reports setting covers tax, accounting, wealth and summary exports.
While it is on, the Exports header shows **With names and IDs**. Click
this control to revoke access for subsequent exports.
The audit package, source of funds and exit tax have separate controls.
An active permission and its scope appear in the preview toolbar.
Click the eye with the × or uncheck **Names and IDs** to withdraw
permission on the form as well, even if you close without saving.
The form shows a note until you change the setting or leave the page.
The **PDF options** menu also controls the tables for this PDF. Escape closes the menu first.
The wealth report can group holdings **By wallet** when names are visible
and **By custody** when they are hidden. The report covers selected wallets with
zero balances, including when the holdings table is turned off.
The summary shows each position with its custody type in place of the name.
The summary's **Current balances** option adds a table under **Holdings**,
which can appear on a later page. A disclosure change removes the
old pages immediately. An A4 placeholder and the zoom controls appear
on first opening. The save action stays unavailable while the report loads.
The header calls out a PDF language that differs from the interface.
Page and zoom controls sit above the scrollable paper.
During updates, the placeholder follows the previous
paper dimensions without using any of the report content. Masking hides the preview.
The toolbar flags an open period, incomplete source coverage or missing rates.
A draft has its own save action and watermark.
Saving checks the selection again and generates a new PDF, so timestamps
and live data may change. The viewer accepts no files or attachments.

**Save in book** writes the PDF under `exports/reports`. Direct PDF exports
use the same destination. The timestamp in a generated filename is UTC.
For period, wealth and exit-tax reports, `minimal` identifies the version
without names and IDs. Only **Save a copy…** opens the native Save As
dialog for a PDF. Each copy comes from the same book file, even when a copy
is selected. Canceling keeps the existing files and selection. After saving,
open **Saved** in the toolbar for the file name, disclosure status,
file actions and **New version** or **Edit selection**. When a PDF
contains names and IDs, the confirmation distinguishes a one-time grant
from permission that stays active on the form. **Done** and the file menu
wait 600 ms after success so a second click on the old save button cannot
close the preview or open the menu. The confirmation
counts copies by destination, so switching files or replacing a copy at
the same path does not increase the count. After the first copy, the
menu button shows the current selection. Choose the book file or a copy
in the menu, then open or reveal it. Escape closes the menu.
On the form, a dialog shows the paths without moving the page. Use
the arrow keys and Enter to select a file or Escape to return to the
selector without changing the selection. When a pointer click opens or
closes a file or version dialog, the desktop ignores a repeat click at
that spot for 600 ms. A double-click keeps the dialog open when selecting
the field and cannot activate a link underneath when selecting a file.
A leading `~` denotes the home folder.
The **Open** button names the selected file's role, such as **Open copy 1**.
It hands that file to the system's default application.
**Done** and the back arrow return to the form. Reports and Exit tax
bring the saved file and its actions into view, including when you leave a new
version unsaved. If you saved nothing, they restore the previous scroll position.
The form shows the same selection and disclosure status for the last PDF,
including any copies made from the form itself. The saved file's details
record whether the summary or Austrian tax report includes current balances or how the wealth
statement shows values and holdings. For these reports the row above the
receipt labels the settings for the next export.
Use **Collapse file details** to hide file actions while keeping the report
name, selected filename, disclosure status and warnings visible. **Show file
details** restores those actions. The list of copies lives in memory with
the confirmation.
Leaving Reports or Exit tax or replacing the result clears the list and keeps the files.
For Reports and Exit tax, **New version** lets you prepare a new
version while keeping the page, zoom and table options. The saved PDF
stays in the book. If you showed names and IDs for one PDF only, the new
version immediately hides them again and the toolbar reports that the
permission ended. A second click within 600 ms
cannot turn them back on or change the tables. Hiding names and IDs
is always available while editing. Editing an option requests a fresh preview.
The history icon opens the list of earlier PDFs saved during this preview,
most recent first. Each entry shows the book filename and whether the file
contains names and IDs. For summaries and Austrian tax reports it also shows whether current balances
are included. For wealth statements it shows the valuation and breakdown
chosen for that version. Each entry also lists its copies by number and path.
You can open the book file or a copy in the system viewer or show it in its
folder. Saving another version keeps the earlier files in the book.
If you replace a copy with a later version, its path appears only under the
latest version written there. The earlier entry marks the replaced copy
and keeps the original numbers of the other copies.
After you save a copy, the confirmation shows the copy count in place of
the version number. You can open the dialog
listing earlier versions even when the confirmation is collapsed.
Opening an earlier file leaves the current selection and disclosure settings
unchanged. The file selector and copy action apply only to the latest version.
The menu lives in memory and is scoped to the current book and confirmation.
For [Source of funds](source-of-funds-review.md), **Edit selection**
returns to the disclosure step. The file actions remain available there
while the saved selection matches. **Done** returns to the form with the
saved file above the reviewed disclosures. **Go to reports** brings the
confirmation and selected file to the top of Reports.
This action carries no disclosure permissions into Reports.
The preview indicates whether the
PDF includes transaction IDs before saving. Kassiber checks the reviewed selection
again at export and requires separate confirmation for extra disclosures.

[Privacy Mirror](privacy-mirror.md) shows what a public observer could infer from
the book’s local history. It reads `ui.reports.privacy_mirror` and groups findings
about your activity by rule, relevance and evidence. The evidence chart filters
those groups. Surrounding activity stays separate. Where a path is available,
the example explains what a public observer could see and what additional
knowledge an exchange or recipient might have. Select a step and **Explore
path** to inspect the spent outputs in Chain Analysis. Open the local history card
to see which checks ran, what limited them and which assumptions they used.
The cards stack when the side panel leaves little room. Individual findings,
draft spend checks and attribution sources open in Chain Analysis. Its
[Flow view](local-chain-analysis.md#investigating-a-movement) shows direct
connections and lets you step through matching outputs. Reading the
report does not sync, sign, broadcast, select coins or mutate accounting data.

Key exposure (Extras, `/key-exposure`) reads `ui.reports.key_exposure` and
shows the book's own Bitcoin addresses flagged for address reuse and for public
keys already on chain, after Keyhole (see [key exposure](key-exposure.md)). Its
wording presents it as optional Q-day preparation for the extra careful, not an
urgent problem. A public key alone cannot spend coins today. Nothing on it is
styled as an alarm (no red). The page shows the assessed balance, the balance
behind exposed keys and its share. Coverage gaps stay visible as tags above the
map and the list. The information icon beside refresh explains the check.
**Coins by key exposure** shows one bar with amounts and counts below it.
Hover over a group for guidance or select it to list just that group.
**Count Taproot from** offers **First receipt** (the default) and **First
spend**. Changing the choice reads the local report again (`taproot_hidden`).
It lasts for the session across pages and books. Below the bar, each wallet has
one square per funded address, most exposed kind and then largest amount first.
The preview fits about two lines per wallet, capped at 120 squares, before a
"+N more" toggle. Select an active Bitcoin descriptor wallet's name
to open its **Addresses** tab with key exposure visible for this visit.
This shortcut leaves the saved switch unchanged. Select a square to see
the outputs, address or script and available public key over the map.

**Show all exposed addresses** replaces the map with the list of both funded
exposure groups across wallets. Clear the filter to see all funded addresses.
When no funded keys count as exposed, **Show all addresses** opens the list
including empty addresses. **Overview** or Escape returns to the map.
The list shows most exposed addresses first, 100 rows at a time, each as its
colour, address, kind and counts. "Show N empty addresses" adds the rest. A row
opens to its outputs, unspent first with a copy button for the outpoint (what a
wallet's coin control selects), its full address, and its public key folded
away. Hiding amounts masks addresses, outpoints, scripts and public keys too.
The map then omits amounts and addresses from its labels, and its squares open
nothing. Hiding shares removes the bar and percentage. An unknown funded amount
also suppresses both and shows "Amount unknown" for affected totals. The read goes out
with `App::send_ticket`, so a newer read or a book change drops an older answer. The read is local and read-only like Privacy Mirror's (refetched on
mount and each book refresh cycle, retried before an error shows). Nothing the
page shows reaches the assistant: asked from this page, it gets the
`/key-exposure` screen route with the privacy pack and reads the report's
redacted counts through `ui_reports_key_exposure`
([key exposure](key-exposure.md#assistant-and-mcp)).

Exit tax (Extras, `/exit-tax`, an early-stage page) reads `ui.reports.exit_tax_preview`.
The daemon can rebuild journals before answering. If the estimate has journal
entries and the title bar still shows stale journals, the desktop re-reads
the local overview and review badges to confirm the book status. The page
follows Reports' layout. Its header holds the two inputs as toolbar controls: the departure day
(a menu button over the shared month and year calendar; empty means the core's current day)
and the destination as a segmented EU/EEA or third-country choice, then an "Estimate" tag
whose hover says what the page is. Stat tiles show the estimated tax with its rate, the taxable
(Neubestand) gain with the method, the Altbestand or excluded holdings at market value, and
when the tax is collected. While the core reports unprocessed journals, quarantines or missing
prices, a notice lists each cause with its one action (Journals, Review; for a missing BTC price on
the current day "Fetch current price", which asks `ui.rates.latest` only from that click, never
during a sync, and re-reads the estimate; otherwise a link to Settings' market data) and the
money tiles say "Provisional". A "Market value at departure" card splits the total into one bar:
the tax-free Altbestand in emerald, the Neubestand cost basis neutral, its gain in bitcoin orange
with the estimated tax a deeper band at its end, and a legend with each amount (the bar goes
when shares are hidden; it is left out while a total is unpriced). Under it a what-if row sets
the preview's `assumed_btc_price`: "Market", a share of the day's market price (−25 %, +25 %,
+50 %, ×2, rounded to a whole thousand, a hundred below 10,000) or a typed price (Enter applies
it; `150.000`, `150,000` and `150000,50` all read). While one is set, a header tag, the tiles
and a line under the row name the price, the Basis section shows it as "Your what-if price",
the readiness notice still names a missing market price, and the handoff card says exports keep
market prices ([what-if price](tax.md#exit-tax-what-if-price)); leaving the
page clears it. The lots and wallet holdings follow as tables, each asset led by its rail logo
and each lot tagged by regime in the same orange (taxable) or emerald (tax-free). A lot row
opens Transactions on the incoming rows of its regime's acquisition window in the departure
zone (Altbestand up to 28 February 2021, Neubestand from 1 March 2021 through the departure
day; a lot pools its asset, so every asset bought in the window shows). A side column carries the
Steuerberater handoff (PDF with an optional copy and XLSX with Save As),
and a collapsible Basis section. Expand it for country, method, departure day
and zone, destination, collection rule, each price with its source and time,
and the core's assumptions and review gate. The PDF hides names and IDs by default.
Changing that option affects only PDF exports on this visit. Leaving the page
or switching books restores the default. The page does no tax math
([tax](tax.md#exit-tax-departure-day-and-timezone)).

Settings -> AI providers displays each provider's API-key presence plus storage
location/state. Saving provider metadata does not include the raw key in the
create/update request; when the API-key field is filled, the form sends the
narrow `ai.providers.set_api_key` daemon kind and receives only redacted
metadata back. A connection test sends a newly typed key for that one test
only, else the daemon uses the stored key, and only on the stored base URL's
origin (scheme, host and port).
The Assistant panel and Settings share a setup form. Its presets, posture and API format are described in
[the AI reference](ai.md#setting-up-the-assistant-in-the-desktop). Settings can
move an existing provider key between `sqlcipher_inline` and the native store
with `ai.providers.move_api_key`. macOS production-signed builds may default to
Keychain; unsigned/ad-hoc/unknown macOS builds keep Keychain opt-in
experimental copy because rebuilds or app identity changes can prompt again.
Windows uses user-scope Credential Manager/DPAPI when available. Linux falls
back explicitly to `sqlcipher_inline` when no desktop secret service, D-Bus
session, or unlocked collection is available. There is no
plaintext fallback and no remember-unlock behavior.

The same Settings screen carries **External agents**, off by default and
disabled while AI features are off. Its **Allow agents** switch sits above what
agents may do (**Read**, **Read and operate**, **Accounting decisions**) and a
**Restrict results** switch, with copy saying what the selected grant allows; a first
enable preselects accounting decisions with full access, and a recorded choice
is kept. Turning it on records the switch and choice through
`ui.agent_access.configure` and shows the setup for the agent host picked
under **Set up in** (Claude Code, Codex, Cursor, Claude Desktop, VS Code,
Gemini CLI, Maple Work, or other hosts' JSON; the pick is remembered), pinned to the
current book; see
[MCP](mcp.md#host-configuration). The desktop also mirrors the
AI features switch into that preference, writing only when it changed, so
`kassiber mcp serve` refuses agents while AI is off; see [MCP](mcp.md).

Settings -> Desktop -> Developer tools carries the early-stage-features switch,
which is off by default and gates the surfaces that are not finished yet. With
it off, Network Monitor, Logs, and Settings -> Lightning disappear from the
side nav, the Settings rail, and app search, while Activity, Custody Gaps, and Exit
Calculator stay in the nav as greyed-out, inert rows. The
nav treatment is a signpost, not the barrier: every one of those routes carries
a guard that redirects to Overview (Settings -> Lightning stays shut, and falls
back to the default category if the switch turns off while it is open), the
native menu's Logs item is disabled, and
a native-menu or `kassiber://` intent for any of them lands on Settings ->
Developer tools with the early-stage switch highlighted instead of a silent
bounce (an intent for the assistant with AI off highlights the AI switch the
same way). The
choice is stored in the desktop preferences file, so it survives updates;
`DEV_LOCKED` and `DEV_HIDDEN` in `src/shell/mod.rs` hold the route lists.

The title bar's bell opens the notification list (`src/shell/notifications.rs`)
in three sections:

- **Needs attention**: unresolved conditions, blockers first. A failed book
  refresh and a failed journal run each have their own row with Retry, which
  repeats the run as it was (a rescan stays a rescan) and sends the open
  book's ids as `expected_scope`, so the daemon refuses it if another book
  opened in the meantime. Journals waiting to be processed and the Review
  count come from `ui.review.badges`; sources that failed or block reports
  come from `ui.freshness.status`, folded into one row whose details group
  each source's label and last error by cause. Sources that do not reach the
  previous calendar year's end get one row that opens the coverage view
  ([coverage](#sources-live-sync-and-file-snapshots)); it is a local read.
  Wallets whose latest reported balance differs from the book, or waits for
  the next sync to compare ([balance checkpoints](balance-checkpoints.md)),
  get one row that names them (never an amount) and opens that connection
  (the connections list when several differ); it is a local read too.
  Conditions about saved unlock methods open Settings → Security. Each row
  says what is wrong and what it means and offers one action from a closed
  list. Conditions are rebuilt from those reads, so a row clears when a later
  read shows it resolved; rows cannot be dismissed.
- **Running**: a book refresh or journal processing in progress. A running
  book refresh reopens the sync card.
- **Recent**: up to 20 finished results per book from this session, newest
  first, filed under the book that was open (nothing is filed while the open
  book is unknown) after the backend's secret floor; Clear recent empties the
  open book's entries only, and locking empties all of them.

The bell's badge counts the Needs attention rows; it turns amber, or red while
one blocks reports. Rows render in the current language and privacy mode:
details pass the backend's secret floor, Hide amounts withholds free text that
contains digits and masks source names that do, and Hide all shows no details,
while actions keep working. The locked title bar has no bell.

Feedback on what the user just did (saved settings, attachments, edits,
setup receipts, refused or failed foreground actions) never enters the list as
a condition: errors in a form stay beside the form, and the rest are toasts.
Toasts show at the bottom right for about six seconds (ten when they carry
Open or Reveal actions for a written file), stay while the pointer is on
them, close with ×, and are announced to screen readers (errors at once, the
rest in turn); equivalent confirmations replace each other, count repeats and
show the newest text. At most four show at once; a new one drops the oldest
that has a timer. Their text passes the backend's secret floor, and while
amounts are hidden a toast's detail line is withheld unless it is fixed app
text. The transfers page's note with its Undo joins the same stack while its
page is open (`custody::page::toast_card`). Toasts keep no history, are hidden
while Kassiber is locked, and are never sent to the operating system.

Notifications live in memory only. Nothing of them is written to the desktop
preferences file, and loading an older file drops any notifications a previous
version stored; a restart starts with an empty list and rebuilds conditions
from the book after unlock.

OS notifications are opt-in: **Settings → Privacy → Desktop notifications**
(off by default) lets background outcomes reach the operating system's
notification center. The switch is the only thing stored
(`desktopNotifications` in the preferences file). Eligibility is decided in one
place, `eligibility` in `src/settings/effects.rs`:

- the switch is on;
- the event is a finished book refresh or journal run, or one that failed
  (the results the notification center files);
- the window is not focused (an unknown focus state counts as focused);
- the same event was not delivered in the last 30 minutes, and nothing was
  delivered in the last minute.

Foreground receipts, toasts, progress, recovery, lock and unlock, and the
unchanged Review or journal backlog never reach the OS.

The text is fixed in Rust (`src/native/notify.rs`): the title "Kassiber" and
one of "Background work needs your attention." or "Background work has
finished." (Austrian German when the UI is German), so no amount, name,
address, txid, server, path, or error text reaches the system's notification
store. A native backstop spaces deliveries at least ten seconds apart. macOS
posts through `UNUserNotificationCenter` (Rune's `rune-notify`) from a bundle,
and through `osascript` when run unbundled; Windows shows a toast under the
installer-registered AppUserModelID; Linux uses the freedesktop notification
service over D-Bus (`gdbus`, else `notify-send`). A click only brings Kassiber
to the front, as the operating system does; the bell shows what happened. A
click never syncs, approves, retries, opens a file, or unlocks.

Platform limits: on macOS the OS asks for permission, if at all, when the
first notification is posted, which can only happen after the switch is on.
Linux notification servers generally do not activate the app on click.
Delivery adds no network request, poll, or probe; it only reacts to work that
was already authorized. Headless runs record notifications instead of showing
them.

### GitHub star hint (Rune desktop)

Once, Kassiber asks whether the user would like to star the project on GitHub
(`src/star.rs`). The desktop preferences file counts the local calendar days the
app was launched on (`githubStarPrompt`); only a launch with a preferences file
counts, so tests, scenes, and other tooling runs never count or show it. From
the fifth day on, the hint shows as a toast after 30 seconds without input while
the window has focus. It never shows on Welcome, while locked, in the demo book,
or while offline mode or `KASSIBER_NO_EGRESS` is on; an unknown offline state
counts as offline. Showing it marks it done: closing it, **Don't ask again**,
or leaving it open never brings it back.

The hint makes no request. Kassiber does not ask GitHub whether the user has
already starred the repository and has no GitHub sign-in to star it. **Star on
GitHub**, the toast's button, hands `https://github.com/bitcoinaustria/kassiber` to the system
browser, as the sidebar's support links do; starring happens there.

### Clipboard, screen sharing and OS backups (Rune desktop)

The Rune desktop's handling lives in `crates/kassiber-desktop/src/osleaks/`. The
privacy rules are in
[privacy and security](privacy-and-security.md#operating-system-surfaces).

- **Copies** go through `osleaks::clipboard`. Never call `Tx::copy` directly.
  On macOS the event thread publishes one host-only pasteboard item with
  the concealed and transient nspasteboard.org types. The
  `kassiber-clipboard` worker handles timed clearing. Windows and Linux use
  Rune's `copy_secret`. The descriptor viewer waits for Rune to confirm the
  copy before showing success. It cancels a still-pending write after five
  seconds or when the view is dismissed. **Settings → Privacy → Clear clipboard after copy**
  (`clearClipboard`) sets the 30-second clear. Locking the session and
  quitting clear a copy that is still held.
- **Hide amounts while the screen is shared** (`hideAmountsWhileScreenShared`
  in the preferences file, default on) sits in Settings → Privacy → Screen & clipboard.
  While the app holds amounts hidden, a status line there says so, and a toast
  appears when hiding starts. Detection is macOS only (see the privacy
  reference); on other systems the switch is disabled and says why.
- **Keep unencrypted books out of Time Machine**
  (`excludeUnencryptedFromBackups`, default on) sits in Settings → Data →
  Backup & restore, with one line describing the open book's state. A
  synced-folder warning appears there while an unencrypted book is in a
  cloud-synced folder. On Windows and Linux the row is replaced by a note for
  unencrypted books.
- Simulated runs (tests, `--scene`, `--snap`,
  `--script`, `--tree`, the click-through) never write the clipboard or set
  file attributes. They record the plan instead (`osleaks::clipboard::recorded`,
  `osleaks::backup::recorded`). Scenes: `osleaks-privacy*`, `osleaks-data*`.
  A live macOS window with the Rune inspector alone keeps the clipboard
  isolated and screen-share detection active. Set `KASSIBER_DESKTOP_PREFS_FILE`
  to the absolute path of the regular desktop's preferences file to follow
  its saved Time Machine setting, shown read-only in Settings → Data. Without
  an explicit file and a readable setting, the inspector warns and leaves
  exclusions unchanged. New files may be backed up.

Settings -> Desktop -> Terminal command can install a user-local `kassiber`
launcher without administrator privileges. It writes a small managed launcher
under the user's bin directory (for example `~/.local/bin/kassiber`) that
forwards to the installed desktop executable and its bundled CLI sidecar. On
macOS and Linux it adds one clearly marked block to the current shell profile
when the user bin directory is not already on PATH; removal deletes only that
managed block. Apps launched from a DMG or macOS App Translocation must first
be moved to Applications so the launcher cannot point at a transient mount.

Native packages own the command integration for stable upgrades: the Homebrew
cask links the app's bundled launcher, Linux `.deb` installs
`/usr/bin/kassiber`, and Windows MSI/NSIS installers expose the bundled `bin`
directory on PATH and remove only their own entry during uninstall. Settings
recognizes these package-managed commands instead of offering to overwrite
them. AppImage and direct-DMG installs retain the user-local fallback. None of
these paths starts Kassiber automatically; the GUI, daemon, and CLI run only
when invoked.

Windows installer scope is deliberate: MSI is the machine-wide/admin route and
owns its system PATH entry, while NSIS installs for the current user and owns
only that user's PATH entry. Linux desktop and CLI-only Debian packages conflict
and replace one another cleanly because both intentionally provide the
`/usr/bin/kassiber` command; the desktop package depends on the display, input
and Vulkan libraries the app draws with, while `kassiber-cli` does not.

Rune opens the window on its CPU renderer and hands it to the GPU once one is
ready. On Linux the GPU is Vulkan only, with no OpenGL fallback. A machine whose
only Vulkan device is a software one (Mesa's lavapipe: a virtual machine, an
older Intel or AMD GPU, nouveau without NVK) or a Mac without a Metal device
stays on the CPU renderer, which repaints only what changed, until a frame needs
something only the GPU draws. On Linux that frame moves the window to lavapipe,
which redraws the entire window every frame.

The shared sensitive-text component replaces hidden values with a fixed set of
bullets before drawing. On a GPU the blur applies only to those bullets.
Transaction currency switches announce a hidden amount while keeping their
currency action available. The capital gain explanation hides the whole
calculation, including its individual amounts and evidence. In Chain Analysis,
expanded feature values and raw evidence stay hidden because they can include
exact amounts and fees.

On the CPU renderer, glass surfaces use a nearly opaque fill without
backdrop blur, turns snap to quarter
turns and the transaction graph draws its 2.5D view. A window on a software GPU
also gets reduced motion. `KASSIBER_REDUCED_EFFECTS=1` enables these changes on
any renderer. With `=0`, a GPU uses full effects. The CPU painter always keeps
the compatible view.

On every renderer, masked editors keep their outlines. Assistive tools can
focus them as protected fields without receiving their contents. Type or
paste after focusing the field. The macOS accessibility adapter also accepts
direct value changes. The Linux AT-SPI and Windows UI Automation adapters
omit their direct text setters for these protected fields. Rune disables
copy, cut, undo and input method composition while masked. Editing a masked
field clears its undo history.

The evidence source picker numbers hidden transactions so its menu and
selected value don't reveal transaction IDs, dates or wallet names. The
dialog keeps the same sources in the same order across book refreshes so
keyboard focus stays on the intended transaction. Reopen it to see new sources.

Markdown log snapshots and support bundles name
the renderer and include the adapter when the GPU draws the window. To
diagnose a slow window, start `RUNE_GPU_LOG=1 kassiber-ui` from a terminal: it
prints the chosen adapter and why Rune picked it, and names any element that
needed the GPU. On a machine with two GPUs, `WGPU_ADAPTER_NAME=<part of the
name>` or `WGPU_POWER_PREF=high` overrides the pick.

Package managers can link the bundled launcher at
`Kassiber.app/Contents/Resources/bin/kassiber` instead. The first target is a
project-owned Homebrew tap; see [Homebrew](homebrew.md). The tap also carries
a GUI-free `kassiber-cli` formula built from the CLI-only release archives.

The GUI executable also works as a CLI forwarder when launched directly with
`--cli ...`. Examples:

```bash
Kassiber.AppImage --cli status
/Applications/Kassiber.app/Contents/MacOS/kassiber-ui --cli status
Kassiber.exe --cli status
```

If the app executable is symlinked with the exact executable stem `kassiber`,
plain CLI args are also forwarded, but the Settings launcher is preferred
because it explicitly passes `--cli`:

```bash
ln -s /Applications/Kassiber.app/Contents/MacOS/kassiber-ui /usr/local/bin/kassiber
kassiber status
```

Use `--cli ...` for any other symlink or executable name.

## Assistant files

Open **Files** beside Assistant to search the current conversation and
working copies saved in this book. Drop a file to add it to the draft.
Use the save icon to keep an upload across chats in an encrypted book.
The home view shows the five most recently saved files. Open a saved
PDF, CSV or XLSX alongside chat. The **…** menu lets you attach it to the
draft, rename it without changing its extension, export a new plaintext
copy or delete the working copy.

**Import history** groups recorded batches by wallet and source format.
Select a source to see its imports newest first, 50 at a time. Search by
filename or date and press Enter. Expand an entry to see row counts and,
when available, the start of its SHA-256 digest. The number beside the date
is the book's import sequence. Repeated filenames remain distinct.
A history entry cannot open an original from disk. Use the back arrow or
the breadcrumb to go up a level.
Hiding sensitive data hides the browser. See [working copy storage](database-compatibility.md#assistant-working-copies).

## Bitcoin account groups

In **Wallets → Bitcoin account groups → Group accounts**, name a wallet and
select two to 256 existing accounts. Select the group name to see the balance,
the share held by each account and their combined Bitcoin activity. Choose
**Manage** there to rename the group, change its members or ungroup it.
The arrow in the wallet list folds or expands the accounts. Local search
matches group names together with account terms. A filtered group shows
how many accounts match and omits the combined balance. Only individual
wallets contribute to book totals and have sync actions.

Select an account to see its wallet. Switch accounts in the sidebar to
keep the current tab when available. The wallet's back arrow returns to
the group, and the group's back arrow returns to all wallets.

Activity shows up to 25 transactions per page. Matching Bitcoin transaction
IDs share a row. Expand it to inspect each account's observation. Repeated
observations in one account expand in place under its wallet ID, with each
record's date, local ID and amount when known. If the transaction has more
than 25 observations or an older daemon supplies only a count, the count
remains visible without a link. Ambiguous movements have no net amount.
Grouping changes neither ownership nor tax treatment. Reload
after a membership or book change to start again with current activity.

Each account can belong to one group in its book. The editor offers active
Bitcoin descriptor and xpub accounts with matching receive and change
branches on the book's bound network. It excludes file imports, BTCPay
sources and mapped settlement wallets, and refuses duplicate script sets.

Saving the first group permanently upgrades the project database. Older
Rust builds without group support can no longer open **any book** in that
database, even after you ungroup the accounts. The legacy Python app can
open the database and ignores the groups. Keep a backup from before the
first save if you need to use an older version.

The Assistant asks each time you create, replace or dissolve a group, even
in Full access. The first save must happen in Kassiber before an external
MCP client can edit groups.

If the book refreshes while you edit, choose **Reload**. The editor keeps
your draft name and the accounts that are still available. Review the
updated selection before saving.

Going back closes an unsent draft. Once you submit a change, going back
leaves it in progress. Kassiber waits for the result before allowing another
group edit and refreshes the accounts on success. If the change cannot be
confirmed, check the current membership before trying again.

The group shows the last observed Bitcoin balance from the members' local
UTXO inventories. An out-of-date inventory carries a warning. The group
section is hidden while sensitive information is masked.

If the group total is unavailable, check the affected accounts.

- Sync accounts with missing or inconsistent inventories individually.
  A repeated output within one account also hides that account's balance.
- If two complete inventories share an output, you can still see each
  account's balance. Review which accounts watch the same addresses.
- If an account changed identity or was archived, choose **Manage**.
  Save without the unavailable accounts if at least two active accounts
  remain, or choose **Ungroup wallet**. Review a changed account before
  adding it again. Sync alone cannot update the saved identity.

The account table and portfolio totals still count only the underlying
accounts. Grouping changes no wallet configuration, ownership, custody,
bookings or tax inputs. Ungrouping keeps every account and transaction.
In `kassiber --machine wallets list`, grouped rows include the group's
`wallet_group.id` and `wallet_group.label`. Continue to use the account ID
for sync, history and other wallet commands.

## Sources: live sync and file snapshots

Kassiber has two kinds of sources, and the desktop says which one each wallet
is, how far its history reaches, and the one action that brings it current.

- **Live** sources keep themselves current when the user asks: descriptor,
  xpub and address wallets (Electrum, Esplora, Core RPC), Silent Payments,
  Liquid, Lightning nodes, BTCPay, and exchange APIs with a read-only key.
  A live source covers history through its last *successful* sync.
- **File** sources are snapshots: an exchange CSV, a generic ledger, Wasabi or
  Phoenix exports, OCR drafts. A file covers the span of the rows it held
  (every row read, including rows already in the book), never the time it was
  imported. The user downloads a newer export to move it forward. When
  only file snapshots are behind, the coverage tile says how many exports
  end before today. An older end date does not mean the import failed.
- **Hybrid** sources are exchanges with both: the API keeps recent activity
  current and a CSV covers older history the API cannot return. The exchange
  module may declare how far back its API reaches (`api_history_limit`;
  none declare one yet).
- **Manual** ledgers (a custom or generic-ledger wallet with no remembered
  file and no import run, untracked wallets) have no notion of currency; they
  show their transaction span only. A remembered `source_file` or any import
  run makes a wallet a file source whatever its completeness class says.

### Coverage model

`kassiber_wallets::coverage` computes each source's coverage from the book
alone, plus the local metadata of the file the wallet remembers importing
(`symlink_metadata`: a regular file's size and modification time; a symlink,
FIFO or device yields nothing). It never opens or reads that file and never
opens a socket. Per source:

| Field | Meaning |
| --- | --- |
| `source_mode` | `live`, `file`, `hybrid`, or `manual`, from the source's configuration: an exchange API key makes it live (hybrid when it also has a remembered file or file import runs; the run an API sync records names no file and is never file evidence), a remembered file or import run makes it a file source, the live completeness classes stay live, and a wallet with none of these is manual. |
| `covered_from` | Live: the declared scan start or first transaction. File: the earliest row its import runs held. Hybrid: the earlier of both. |
| `covered_through` | Live: the last successful sync. File: the latest row its import runs held. Hybrid: the later of the API sync and the files' last row. Rows outside import runs (entered by hand, synced from an API) never extend a file's reach. A run's range counts only as far as the rows that import runs of the same wallet and importer (`source_format`) created still reach: rows removed by a rollback or a book reset take that coverage with them, also for runs that only re-observed them. Rows entered by hand, synced from an API, or created by another importer never support a file range. |
| `freshness_state` | `current`, `behind` (covered through a day before the period end and no attestation covers it), `never_imported`, `sync_failed` (a freshness source or the stored exchange sync failed after the last success, reason `last_sync_failed`; or the last sync stored degraded results that block reports, such as a partial silent-payment scan, reason `last_sync_incomplete`, until a complete sync clears it), or `unknown` (manual, or no dated rows). |
| `reason`, `action` | A stable code and the one action that fixes it: `sync`, `import_newer_file`, `sync_or_import`, `review_sync_error`, or `none`. |
| `attestation` | The user's statement "no activity after *date*" or "account closed on *date*", with a note. Both say nothing happened after the date. A period's missing interval is (covered_through, period end]; the statement closes it only when its date is on or before the covered end's day, and then for every later period end. A later date leaves (covered_through, date] unattested: the source stays `behind` with reason `attestation_leaves_gap` and `attestation_gap` names that interval, ending at the period end when the date is later. A statement never stands in for a source with nothing covered. It never creates transactions, balances, or tax facts. |

The period end defaults to today; reports pass their own. Comparison is by UTC
day, so a wallet synced earlier today is current for today.

Every successful file import records a run with what its file held
(`import_batches.first_row_at`, `last_row_at`, `rows_read`, `file_sha256`,
`file_size`; see [imports](imports.md#import-runs-and-rolling-one-back)), also
when it added no rows, so a re-import counts as evidence that the file was
seen. Older runs have NULLs; coverage then uses the span of the rows those runs
created, never other rows of the wallet. Rolling a run back also clears the
ranges of runs of the same file (same `file_sha256`) that created no rows of
their own, and a book reset clears every run's range: such runs only
re-observed rows that are gone. "This file may have changed since the last
import" is advisory: it compares the remembered file's metadata with the
newest run (a different size, or a modification after that import), which a
touched but identical file also trips. Every source that remembers its file
(`file.source_file_remembered`, present only then; the path never leaves the
backend) offers "Check file contents", whether or not the advisory shows. It
asks for `check_file` with one `wallet`: the read hashes the remembered file
under the same bounds as an import and compares it with the newest run's
`file_sha256` only, reporting `file.source_file_check` as `same`, `different`,
or `unknown` (no file, refused or over the limit, or a newest run with no
hash, as for a file too large to fingerprint; an older run's hash says
nothing about the last import). Other reads never open the file. The book stores the size, not the file's
time, inode or device, so stored bytes stay deterministic.
Hashing happens only during an explicit import or check, streamed, up to
256 MiB, after a regular-file check that refuses symlinks and FIFOs.

An [exchange API sync](exchange-desktop.md) can finish while another wallet
is still loading. Its rows and successful status commit together. Switching
offline during a sync records an `offline` error on the unchanged wallet and
preserves `last_synced_at`. If the source changes, the daemon discards the
result before writing any rows or status. Cancelling the read on book switch,
lock or shutdown also leaves the previous status intact. CLI and desktop
store the outcome on the wallet the sync ran for, also when no
`--wallet` named it (`config_json.exchange_sync`: time, status, counts, and for
a failure only an error class: `auth`, `rate_limited`, `offline`, `network`,
`protocol`, `validation`, `config`, `plain_http`, or `other`). No provider message, hint, or
response text is stored; the desktop explains the class in its own words.
Books written before classes kept the provider's message and hint there: every
open rewrites such a record to its class, with `secure_delete` on so the old
text does not survive in freed pages, then checkpoints the WAL into the
database file and truncates it. Only a completed truncate ends the cleanup: a
reader holding an older snapshot keeps the old pages alive, so after a few
short tries the cleanup stays pending (the book stays usable) and each later
open retries it ([compatibility](database-compatibility.md)). A
success also stores `last_synced_at`, so the sync card, coverage, and completeness survive a
restart. API syncs write no import batch: the next sync would re-import any
rolled-back row by its exchange ID, so a batch could not be undone; the CLI
behaviour is unchanged.

Reads: `ui.sources.coverage` (`period_end`, `wallet`, `check_file`) and
`wallets coverage` (`--check-file` needs `--wallet`);
`ui.overview.snapshot` embeds each connection's coverage for today (without
scan-bound warnings, so the hot read skips the per-row balance walk) and derives
its `status` from it (`synced` only for a current source, `behind`, `error`
for a failed sync, `idle` otherwise). Write: `ui.sources.attest_coverage`
(`wallet`, `kind`, `date`, `note`, or `clear`) and `wallets attest-coverage`,
behind the assistant's consent gate like every mutating tool.

### Wallets & sources list

Choose **Smart Import** to bring in [local exports](smart-import.md). Choose
files or a folder, or drop them anywhere on the page. The desktop imports
recognized files immediately. **Wallets & sources → Add source** has the
provider catalog and API connections.

The result shows the number of new and updated transactions. Click the
provider or file count to inspect completed files and their destinations.
**Show transactions** moves into **…** while decisions, failures or retries
need attention. **…** also offers **Add files**, **Add folder**, **Undo import**
when available and **Clear list** while files are pending.

- Each file shows only the actions that apply to it. You can choose a wallet,
  resolve an ambiguous time zone, assign columns or review a possible overlap.
  If a row is unreadable, correct it where possible or choose **Import readable
  rows** when offered. Answering a question lets that file proceed. Other
  files can finish independently.
- Opening a row shows the file, the rows already in the book, those left out and why,
  and those held for review. A new wallet is renamed there.
- Bisq files use the clock of matching trades or the system zone. Their
  details show the time zone. **Undo import** reopens the files for corrections
  before **Import again**. In the separate Bisq setup, **Advanced** allows
  an explicit override.
- When online, a changed import or a decision to count a held row automatically
  loads [missing Kraken prices](price-history.md) for the active book.
  Offline mode skips the download. The notice appears before selection
  and on the receipt when there are known price gaps or a pending or failed lookup.
- Rows **for review** are stored but do not count yet. For a possible
  duplicate, choose **Keep existing only** or **Count both**. Other held
  rows offer **Leave out** or **Count it**. A date range in a tax export
  alone never creates a question.
- **Undo import** reverses the imports in the list, newest first. The files
  and your answers stay in the list until you choose **Import again**.
- The file row shows the first unreadable row and its cause directly.
  Provider export errors stay on this page. Only specialized reviews such
  as public wallet exports use the connection dialog. A bank statement has
  a small dialog of its own. Empty exports appear with the skipped files.
- **Assign columns** opens the table inside Smart Import. A previously matched
  table continues automatically when its layout and earlier rows identify the
  same wallet and every row is ready. A single unfamiliar table selected
  directly opens the column preview after planning.
- **Add files** and further drops join a list that still waits for you and replace a
  finished one. **Clear list** dismisses pending files and leaves saved
  transactions in the book.

One go is one import, for the book it was given in. It ends with the page, a dialog over
it, or privacy mode, so coming back never imports anything. A refused import or a lost
answer waits for **Import again**; an import already sent still finishes. Privacy mode
hides the receipt and asks for no plan.

Dropping or selecting a single unfamiliar table opens its column preview
(`/imports/columns`, `src/wallets/columns/`). **Add source → Files → Custom CSV / Excel**
opens that preview even for a recognized export. Review's **Import history**
opens Smart Import for file detection.
For a file with Kassiber's fixed transaction fields, choose **Kassiber CSV / JSON**
in the footer of the Files picker. **Use Kassiber template** opens the
template reader in the same window.

The column preview shows the table as
it is, with a pill above every column for what Kassiber reads it as; the pill's menu holds the likely
fields and units first and the others under **More**. The date column stays in place while the rest
scrolls sideways. Below are the questions only you can settle and the rows as they will be booked.
Every change sends the whole plan to `ui.wallets.table_match`, a local read: the page keeps the old
rows until the answer is in, drops answers to earlier changes, and parses no cell itself. A suggested
answer books nothing until it is pressed.

**Import N rows** takes the ready rows and leaves open ones out, counted. They go into the wallet the
dialog was opened for, else the one the same file or the same columns went into before, else a new one
named after the file; the pill beside the button changes that. When a remembered matching leaves
nothing open, the table folds into one line.

From there the table is a file of the list like any other: the plan goes out as its `columns` choice
on `ui.wallets.inbox_plan` and `ui.wallets.inbox_apply`, for this one file, and the wallet is made by
that import. A table from **Custom CSV / Excel** becomes a drop of that one file, or joins a list
that is still open. When the book has some of its rows with other values, the page asks before
anything is stored; **Import the others** leaves the book's rows as they are. A refusal stays on the
page. After the import the list is back with the table's row opened: what it brought, the rows left
out, and **Back to the columns** to settle them. The rows already in come in once, and the list's
**Undo** takes back every one of these imports.

The balance card shows BTC and its fiat value when a market rate is available.
Select the amount to switch the main currency. The second card shows transaction
counts, the tax-free split when available, and any sync or coverage issues.
Coverage counts sources current for today, even when the table shows a past period.

When the window narrows or a docked chat takes more space, the second card
moves below the balance. The table drops composition bars first, then moves
details under each wallet name. If the remaining columns still do not fit,
scroll horizontally to reach the balances and actions. Choose
**Sort** to change the field and select the current field to reverse the order.
Closing the dock restores the wider layout.

```
 Wallets & sources                   [ Smart Import ]  [ + Add source ]
 ┌────────────────────────┐ ┌──────────────────────┐
 │ Wallet balance         │ │ Transactions     128 │
 │ 1.23450000 BTC         │ │ Current        4 / 6 │
 └────────────────────────┘ └──────────────────────┘
 Wallets & sources  6     [ Search wallets ] [ Needs action 2 ] [ Filters ]
 Name            Kind        Coverage                              Balance
 Cold storage    Descriptor  ● Live · synced 2 h ago               0.80000
 Kraken          Exchange    ● API + CSV · synced 1 d ago          0.20000
 Bitpanda CSV    Exchange    ▲ File · through 30 Jun 2026          0.10000
 Old Strike      Exchange    ● File · no activity after 2025       0.00000
 Lightning node  Lightning   ✕ Sync failed                         0.13450
 Ledger import   Generic     ○ Manual entries                      0.00000
```

Search matches wallet names and types, linked store names, store IDs and server
names. Search includes folded wallets. The archive at the bottom starts closed
and contains empty archived wallets without outstanding sync issues. Archived
wallets with funds or an unresolved gap in an attestation remain visible.
Ordinary staleness after the final sync or file import can stay folded.
**Filters → Archived wallets only** shows
all archived wallets. Their history and links remain in the book. Restore one
before choosing it for a new BTCPay link.

Use a wallet's **…** menu to archive or restore it individually. In **Stores**,
the store's **…** menu can archive its active wallets or restore its archived
wallets together. This includes linked and imported wallets even when filtered
out. Wallets shared across stores can only be changed individually. The dialog
lists the store, server and affected wallets before confirmation. Store links
and invoice records remain in place. To find a store whose wallets have all
moved to the archive, use **Filters → Archived wallets only** in **Stores**.
The BTCPay importer keeps its own store selection checkboxes. Archive and
restore use the same authentication as the wallet page. If two wallets track
the same coins, the active wallet takes precedence. Each request targets
one wallet in the selected book. The core checks that the wallet still
belongs exclusively to this store before each change. **Stop after this
wallet** or leaving the list lets the current request finish and refreshes
the book. Stopping or encountering an error keeps earlier changes, reports
the completed count and leaves the remaining wallets unchanged.

The header shows removable filters beside the wallet count. **Clear all**
appears when several filters are active. **Needs action** is a single toggle.
It filters to `behind`, `sync_failed`, and `never_imported`. The
shell's Needs attention condition "N sources need action for 2025"
(`sources.behind`: sources that need action for the previous calendar year's end,
the same three states, from
the local read when the shell mounts, no timer; it clears when a later read
finds none) opens the list with that filter and period.
With a period the list reads that period's coverage; until the read answers its
rows show none, and a failed read shows an alert with Retry instead of
letting today's coverage stand in for the period.

The default list shows each wallet once. [`ui.sources.groups`](daemon.md#btcpay-store-groups)
reads local BTCPay links when the list mounts and after each book refresh.
Where a wallet has links, its row names the stores and shows any payment
methods kept as records only. Hover for all linked stores, backend names
and IDs. In the table search, combine a store name or ID with a payment
method kept as records only. This works with or without linked wallets.
An invoice-only store without a wallet keeps its own section. In the Stores
view, a store with records whose wallets are all hidden indicates that its
wallet links still exist.

- **Stores** appears only in books with BTCPay stores.
  It shows a foldable section per store followed by **Other wallets**.
  **Collapse all** reduces the sections to their headers and payment methods.
  At narrow widths, payment methods and sync warnings wrap below the store
  name. **Manage**, the balance and the actions menu share a separate row.
  **Manage** opens payment methods, the latest record sync status and
  available invoice and payout counts. A failed record sync also appears
  in the store header and on linked wallets in the default view.
- **Filters → BTCPay server** appears when stores span multiple backends.
  It filters either view. Use **Add source → BTCPay Server** to import stores.
  The book metrics remain book-wide. Choose **Wallets**
  to return to the wallet list. Changing views or filters contacts no server.

When a wallet receives payments from several stores, each store shows
**Shared wallet** in place of a subtotal. Its balance belongs to the wallet.
Other store subtotals sum the visible members. Each member names the methods
that pay into it and identifies a linked wallet, a wallet imported from
BTCPay, or an amber payment ledger. Ledgers see payments and payouts through
BTCPay and can miss withdrawals made elsewhere. Sort and wallet filters
apply within groups. The list stays flat until the first groups read succeeds.

Use **…** or right-click a wallet or Lightning node to open it, show its
transactions, sync a live source, rename, edit, archive, restore or delete it.
Rename changes only the label. Edit and Delete use the wallet page's dialogs
over the list. Deleting here keeps the selected coverage period. **Show
transactions** uses the full wallet label, including arrows in names, and
matches either leg of a transfer. Compatible active wallets also offer
**Add to store**.
The store header also offers **Payment methods**, **Add wallet to store**
and **Unlink store**. Payment methods lists, per method, the wallets it pays into
(Unlink for a link the user made, Open wallet for a wallet imported from
BTCPay, which is archived or removed on its own page) and its invoice records
(Stop records); Unlink store disconnects every linked wallet and stops the
records of every method, keeping balances, history and imported wallets
(it is disabled for a store that has only imported wallets). Both dialogs
apply only the answers to their own requests and hold their choices while a
request is out
([`ui.connections.btcpay.detach`](daemon.md#btcpay-store-groups)). The Add dialog
picks the store (or the wallet) and the payment methods that wallet can take,
on-chain for an on-chain wallet, Lightning and LNURL for a node, and sends one
[`ui.connections.btcpay.attach`](daemon.md#btcpay-store-groups) per method.
A refusal, such as a payment ledger already booking the store's Lightning,
stays in the dialog.

### Lightning node page

A node's page is a wallet page: the same amount card, step chart and rows, drawn by the same
code (`wallets/detail/{hero,history/plot,txs}.rs`), with amounts in ₿. Its **Overview** is
drawn from the book as the last sync left it, so it is complete when it opens and contacts no
node:

- one card with the balance over channels and on-chain, what the node can send and receive
  now, and the result for 30 days, this year, one year or everything. The chart adds the
  result up from the period's first day; a point's hover card has that day's, week's,
  month's or quarter's own fees. Under it stand the routing fees earned, rebalancing and
  channel fees ([what counts](lightning-opsec.md#the-lightning-result)); a fee the node has
  no record of is said to be missing;
- the open channels, the best earners first, each with one bar: what the node can send, then
  what it can receive (what both sides must leave in the channel is not drawn);
- its latest transactions. Both lists show as many rows as the window has room for.

**Channels** lists every channel including closed ones with the same fees; a row
opens the channel. **Details** has the node's identity, its state in the book
and the balance checks. **Refresh** is the only action that contacts the node:
it syncs the wallet, then reads the live snapshot, which adds the identity,
recent forwards and a channel's fee policy. What the node left unanswered is
named on the page until the next Refresh. "Hide all" also blanks the
liquidity bars, and the result is left out while amounts are hidden.

### Connection detail: Status card

The card sits under the balance panel, above an exchange's sync card. Its header
and first row are the source's coverage (`crates/kassiber-desktop/src/wallets/sources.rs`);
the rows after it are the page's attention items (`wallets/detail/notices.rs`) and
its balance check (`wallets/checks.rs`), each as one flat row in its tone with
its actions on the right (`wallets/detail/ui.rs::status_row`). Only the
reconciliation's figures keep a card of their own.

```
 ┌ Status  File snapshot ─────────────────────────────── ▲ Behind for 2026 ┐
 │ ▦ Covers 3 Feb 2024 – 30 Jun 2026     [ Import newer export ] [ No act… ]│
 │   3 imports, last 2 Jul 2026 · Updated file found — import it?          │
 │   In Bitpanda: History → Export → CSV, all assets, full range.          │
 ├──────────────────────────────────────────────────────────────────────────┤
 │ ⚠ Reported balance differs from the book          [ Show balance checks ]│
 │   Exchange API, Nov 13: reported 0.5 BTC, book 0.4 BTC, difference +0.1 │
 ├──────────────────────────────────────────────────────────────────────────┤
 │ ⚠ 1 transaction needs review                              [ Open review ]│
 └──────────────────────────────────────────────────────────────────────────┘
 ┌ Status  Live sync ──────────────────────────────────────────── Behind ──┐
 │ ▦ Covers 31 Aug 2017 – 2 Dec 2026                     [ No activity… ]  │
 │   Synced 4 d ago                                                         │
 ├──────────────────────────────────────────────────────────────────────────┤
 │ ⌁ Offline — wallet sync is off                          [ + Add backend ]│
 ├──────────────────────────────────────────────────────────────────────────┤
 │ ✓ Reported balance matches the book        Show balance checks          │
 │   Entered by you · 13 Nov 2026                                           │
 └──────────────────────────────────────────────────────────────────────────┘
```

Sync now shows on a live source only while the wallet has a backend; without
one the no-backend row offers Add backend instead.

After an import the card reports "N new rows, M already present, now covers
through *date*", or "Nothing new — every row in this file is already present"
when the run added no rows. "No activity after…" defaults to the covered end's
day; a later date shows which days stay unattested. Scan-bound warnings appear as plain sentences
("History before the first transaction is unknown", "Never synced").
"No activity after…" opens a confirmation that says the statement only closes
the gap from its date on; clearing it asks again.

### Add connection: key or file

An exchange Kassiber reads through both an API and its files has one entry in
Add connection and on the import page (`EXCHANGE_FILES` in
`crates/kassiber-desktop/src/wallets/add/meta.rs`: Bitpanda, Bitvavo, Bitstamp,
Bitfinex, Bitcoin.de and Binance). Its setup asks first:

```
 Kraken
 ( ) Connect with a read-only key — keeps itself current        Recommended
 ( ) Import a file — a snapshot you re-import later
 Connect for ongoing use; import a CSV for older history the API cannot
 return. You can add the other one later to the same source.
```

The notes for Bitpanda and Binance instead say to use one of them per account,
because their exports and API rows cannot be matched. For Binance the file is
recommended: its API lacks spot trades. The daemon recognises an Auto-Invest or
dividend export by its columns; that one only adds to entries already in the
book, creates no wallet, and says so when nothing matches. An import into an
existing wallet lists the other file formats by name. A search finds the entry by its files' names too.

A new exchange only needs a row in `EXCHANGE_FILES` to get this choice. When a CSV wallet of
the same exchange already exists, adding a key offers to attach it to that
wallet (`ui.connections.exchange.create` with `wallet`), which makes it a
hybrid source. Rows deduplicate within one wallet by external ID and
fingerprint, so CSV and API rows match only where both carry the same
transaction ID scheme; for exchanges with shared provider IDs (all except
Binance and Bitpanda, and excluding content-derived IDs such as Bitcoin.de statement rows),
an import or sync fills in the rows another wallet of the same exchange
account already holds there, new rows go to the wallet holding most of the
account, and the import summary and the sync notification say so
([imports](imports.md#import-runs-and-rolling-one-back)).

### Refresh all and reports

For a report export blocked by freshness or custody checks, open the sources
or review queue from the error. This starts no sync and leaves final export
checks in force. When saving a report copy, a missing extension follows the
generated format. A file at that inferred name is never replaced.

The title bar refresh (its button and menu, Cmd/Ctrl+R and Cmd/Ctrl+Shift+R, and the
command palette's Refresh and Full rescan) is an explicit user action: after the book refresh it also
syncs every exchange wallet with a key, one `ui.connections.exchange.sync`
each. The sequence belongs to the book the click was made in: each request
carries that book's `expected_scope`, which the daemon refuses for another
book, and the sequence stops as soon as the book or daemon session changes. Menu book refreshes, background freshness, startup, and display reads
never contact an exchange ([privacy](privacy-and-security.md)).

Lightning routing profitability stays in the node view. The Reports page
does not offer a separate routing query.

The Reports page reads `ui.sources.coverage` for the selected period's end.
An inline note below the figures counts sources that need attention for
that date. If all affected sources end on the same day, the note shows
their cutoff alongside the requested date. **Check sources** opens
**Wallets & sources** filtered to that period, with each source's own
cutoff or sync or import status. The figures remain provisional while
coverage is loading, if the check fails or if sources need attention.
Coverage alone does not block export. The full report (period end: its
generation time, scoped to its wallet), the summary (its timeframe end and
wallets) and the Austrian report (its tax year's end, or today for the running
year) add a provisional note and a table of the lagging sources with their
action to the issues section of the PDF and XLSX, `source_coverage.csv` plus a
`source_coverage,notice` row in `summary.csv`, and `source_coverage_notice` in
the CSV manifest. The wealth statement checks the selected wallets through
its cutoff date and puts the same warning and table in Scope. A draft keeps
its watermark and draft status. Coverage alone changes no figures and does
not block export.
`ui.report.blockers` is unchanged and takes no period. The assistant
reads `ui_sources_coverage` with the report's period end instead
([AI](ai.md)).

## Loading and freshness

After a book refresh reports stale journals and when opening Reports or a
source-of-funds report, the desktop checks the active book's local journal
status. If processing is needed, it checks the journal policy and runs
`ui.journals.process` with `auto_pair: false` and `automatic: true`. If the profile
or processing slot is unavailable, Reports waits and retries on a later poll.
The daemon rechecks the policy after reserving the database writer. This is independent of
background network sync. No wallet, price or exchange requests are made by
this step. Disabled or paused journals and pending journal jobs take
precedence. Opening the transaction picker alone does not request a rebuild.

Reports retry interrupted checks and wait for the calculation and its
follow-up refresh. If mandatory repairs or cached pricing would change
the inputs, the automatic run rolls back. Recalculate manually to apply
the changes. A successful
automatic run without warnings finishes quietly. A failed run keeps the
manual retry available and does not automatically repeat for the same
input version and transaction count during that book session. Existing
report readiness checks still apply.

Screens show skeletons only before their first data arrives. Once a screen has
shown data, it keeps showing it until the new data replaces it; a refresh
never blanks it. The one exception is a different dataset: picking another
tax year on Reports shows a placeholder until that year's report arrives,
because the previous year's figures under the new heading would be wrong.
Filter and period changes on Transactions keep the previous rows dimmed while
the new ones load.

The Transactions table fits the space left by the sidebar and any docked
chat or transaction details. Larger text or a narrower page moves amounts and
status below the transaction name, with the row menu beside the name. Date
and amount sorting stay available. Use **Filters** for status and payment
method even when their column headers are hidden. As space permits, the table
adds accounting, pricing and network columns. **Expand** uses the full
page width inside the page margins. **Restore** brings back the dashboard
and any docked chat.

Long lists load more as their end scrolls into view, with no Show more or
Load more button: rows already read show first, then the daemon's next page.
A list shorter than the window keeps filling until the window can scroll.
Transactions, a wallet's Transactions and Coins tabs, custody gaps, linked
transfers, swap components, Key Exposure, Activity, Changes, the
source-of-funds target picker and the reconcile tool rows work this way
(`src/ui/more.rs`; a list inside its own scroll area loads only at that
area's end). Short previews that expand in place, such as a quarantine
cause's rows, keep their button.

A sync, a journal run, a market-rate refresh, a background freshness event,
or a mutation that changes the book starts a book refresh cycle
(`refresh_reads` in `src/app.rs`). Every screen keeps the data it showed while
the cycle re-reads. The cycle reads the book's
revision (`status` with `revision: true`, see
[request routing](daemon.md#request-routing)) before and after the refetch, and
refetches again when a write landed in between, up to three passes. Then all
screens switch to the new data in the same render, so the Overview balance
and its transaction list always come from one state of the book. Each cycle
holds the screen for at most 15 seconds; requests made during a cycle merge
into one follow-up cycle. The daemon refuses reads while a user-started sync
runs, so a cycle never shows the book halfway through one; background
workers can commit between cycles, which the next cycle picks up. While a
cycle runs, the re-reads' answers are held until the last one arrives.

The title bar's book status names one state for the whole book: updating
(syncing wallets, processing journals, or loading changes), refresh needs
attention, journals need processing, or up to date. After a cycle it names
what changed for 30 seconds (new or removed transactions and the balance
move, masked in privacy mode), and rows the cycle brought in are highlighted
on Transactions and the Overview's latest transactions for a few seconds. It
is the screens' one live region for refreshes, kept for screen readers on
narrow windows where it is not shown. While the book updates, screens dim
only the figures that will change; they stay readable and clickable, and the
table pauses loading more rows until the update lands. Reads stay cached by
kind, so reopening a screen shows its data at once while it re-reads. Every
lock, book switch, and profile switch empties the cache and forgets the change
summary.
