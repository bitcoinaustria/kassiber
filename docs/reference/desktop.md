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
cargo build --release -p kassiber                       # the daemon, from the root
crates/kassiber-desktop/scripts/run.sh --data-root <a disposable book>/data
crates/kassiber-desktop/packaging/ci/rune-checks.sh --skip-scenes   # fmt, clippy, tests
crates/kassiber-desktop/packaging/macos/build-app.sh --kassiber-bin target/release/kassiber --unsigned --output <dir>
```

The crate's [README](../../crates/kassiber-desktop/README.md) covers headless
snapshots, scenes, fixtures, the parity harness and packaging.

[Shared fields](../../crates/kassiber-desktop/src/ui/fields.rs) define the
surface, edge, focus ring and spacing for form controls. Use the same field
metrics for Rune Kit inputs and text areas, the editor frame for custom
content such as grouped addresses, and the select frame for form pickers.
Compact filters fit a toolbar. Transaction amounts use a taller field so
the value and its unit remain easy to scan. Search inside an existing
palette header uses the header as its frame.

Hover over a row or move keyboard focus to a control in it to see
secondary details in place. Transactions reveal short IDs and price
sources. Payment matches show the trade and spot rates when both are
available. Smart Import highlights files in the same suggested set.
In Journals, focusing an entry type highlights matching rows before
you filter. On an expanded payment path each station highlights its
immediate connections, preserving the evidence line styles. These
previews use the data on screen and leave selection, approvals and
privacy settings unchanged. The [shared transitions](../../crates/kassiber-desktop/src/ui/reveal.rs)
follow the system's reduced motion preference.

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

The desktop UI is bilingual — English and Austrian German (informal `du`) —
through `src/i18n.rs`, a subset of i18next over the shared bundles. The active
language is the app preference `lang` (the single source of truth, kept in the
desktop preferences file) and is switchable from Settings → Appearance or the
setup screen's language select; first run defaults to English. The CLI and
daemon stay English and machine-deterministic (the UI translates their stable codes). For how
translations are organized and the workflow for keeping English/German in sync,
see [i18n.md](i18n.md); for the Austrian-German terminology (Bitcoin jargon kept
English, BMF tax wording, `du` register), see [i18n-glossary.md](i18n-glossary.md).

The shell assistant opens in the right panel, laid out after T3 Code's: it
docks beside the page, which keeps working at its width minus the panel's (at
least 480px), and carries a tab per open thing: the assistant, the panel's own
surfaces, and open transactions' details, which open as tabs instead of a
second sheet. Every tab shares one width, dragged at the panel's left edge,
so switching tabs resizes neither the panel nor the page and does not fold or
unfold the side nav. The surfaces are the review queue (the causes the journals hold
transactions for, transfers still to match, and journals waiting to be
processed, read with the same daemon calls as the Review screen and the
sidebar's Review badge), Changes (recent edit history as a diff, with undo, from
the Activity page's history read) and Logs (a live tail of the redacted
in-memory log). Changes and Logs open only while developer tools are on,
like their pages, and close when they are turned off. A surface reads
nothing until it is opened. A transaction a page opens is that page's
preview tab (in italics), replaced by the next one the page opens. Double-click
the tab or right-click it and choose **Pin tab** to keep it open. Shift+F10
opens the same menu on a focused tab. Pinning a background tab keeps the
current tab in front. Transactions opened from a surface are already pinned.
Closing a detail returns to the tab it was opened from. A tab's icon turns
into its close mark on hover; a middle click or Delete closes it too, and
only that tab. `+` in the tab bar adds a surface, and a panel whose last tab
closed shows a launcher of them instead. Each launcher row answers to a
single key (A for the assistant, Q for the review queue, H for Changes, L for
Logs, D for the latest detail) while no field, dialog or menu has the
keyboard; a row that cannot open says why. Use the rightmost title-bar button
or **⌘I** (**Ctrl+I** on Windows and Linux) to show or hide the panel.
It restores the last active tab and keeps unsaved edits. With no tabs open,
it opens the assistant. Closing a detail that opened the panel closes it
again. Reopening does not repeat a public graph lookup. The tab bar's maximize button gives the
panel the whole page column; the page stays mounted underneath. Details
remember one width and the assistant and the surfaces another, dragged from
the panel's left edge. Below 1024px the panel is a sheet over the page instead: it slides in
from the right (always leaving a 48px strip in view) on a dimmed, softly
blurred backdrop and is modal (focus moves in, the page is hidden from
assistive tech, Escape, the backdrop or its close button hides it, and focus
returns to where it was). While the assistant is not in view,
Settings → Appearance chooses a composer, a slim launcher, or nothing
below the page; either bar takes its own layout space. A tool approval the
assistant asks for is a row in the conversation; it opens the panel once, and
if the panel is closed again a notice under the page keeps it one click away
until it is answered (see [AI](ai.md#tool-use)). Expanding a table gives it
the whole column. The assistant panel and launcher step aside. Transaction
details can still open beside the table. The shortcut, the title-bar button,
Ask about this, a page's handoff, a tool approval or a failed turn that needs
the panel restore the regular layout and show the panel. Opening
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

The app talks only to its daemon. It resolves the binary from `--kassiber-bin`
or `KASSIBER_BIN` when set, then the bundled sidecar, then, only in builds with
the `tooling` feature (every debug build and `scripts/run.sh`), the checkout's
`target/release/kassiber`, then `target/debug/kassiber` (`KASSIBER_REPO_ROOT`
can name another checkout). It only looks for those files; it never runs a
probe. Without an explicit data root it runs the CLI's default-root migration
first and starts no daemon if that fails (`src/daemon.rs`).

Report exports open with the system's default app only when the exporting flow
itself just wrote the file, and only for document types Kassiber exports; the
same confirmation can reveal the file in the file manager (`src/toastopen/`).
Attachment and source-of-funds links open in the system browser only as
absolute HTTP or HTTPS URLs with a host and no embedded credentials
(`external_url` in `src/txdetail/actions.rs`); explorer links are built from
the configured explorer and are HTTP(S) only. Headless runs open no files or
links.

On Welcome, **Create new books** uses a separate project if the current
database is encrypted or already contains books. Choose a file name and a
new passphrase. The file name appears in the local catalog and on the lock
screen. The previous file can stay locked. Confirming Review creates the
new file and opens it. Use the sidebar book switcher to return to the
previous file with its own passphrase. Adding a book within a set from
**Manage books** still shares that file's encryption.

**Try the demo** offers
private and business examples. If a demo fails to open, a message stays
under the button until you retry or choose another action. A saved assistant
panel or composer waits until a book opens before reading its providers.
**Open** leads to the local folder picker.
In Pro, **Open** first offers **Open a local folder** or **Connect a device**
to [set up another device](kassiber-pro.md#set-up-another-device) from an
invitation. Opening the form, pasting and scanning stay local.
Only **Connect** enables experimental sync and starts the requested connection.
The validated copy opens through the same approved folder picker flow.

The Welcome screen can open existing local books: the native folder picker
(Rune's file dialogs) opens near the default state root, accepts either a
project folder or its `data/` folder, records the approved data root, restarts
the daemon with that `--data-root`, and then lists local books grouped by
books set (`src/onboarding/projects.rs`). Only an approved data root is opened
again. SQLCipher databases must be unlocked before book names can be read
because the internal workspace/profile rows live inside the encrypted
database. Closing an opened folder returns the daemon to the launch's own
root.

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
override applies to installed-app CLI forwarding.

Switch books or book sets from the bottom of the main sidebar. When the
sidebar is collapsed, select the initials. The sidebar toggle and history
buttons sit on the left of the 40pt title bar. The current page title lines
up with the content below. When the sidebar collapses, the title moves next
to the history buttons. Year selectors and chat history stay in the page
toolbar. In Settings, the section title stays level with **Back to app**
below the window controls as the content scrolls. A nested form shows a
breadcrumb such as **Bitcoin › Add backend**. Select the parent to return
to the section. Unsaved changes still prompt before leaving.
Privacy, lock and the right panel have
dedicated buttons. **More actions** (the ellipsis) opens **Refresh**,
**Appearance** (theme and display currency), and network status. Offline
mode and network issues also show a network icon in the bar.
On macOS the window uses an overlay
title bar with the traffic lights in that row; only the bar's empty stretches
move the window and take the double-click zoom, so its buttons keep their own
presses. Dialogs and sheets start below the bar so it stays reachable.
In full screen the traffic lights are gone and
the bar's controls move to the window's edge. On Windows the window has no
native title bar: the same row moves the window and Rune draws the caption
buttons at its trailing edge. On Linux the desktop can provide a separate
frame. Where Rune draws the buttons it follows the desktop's button layout.

On the start screen, during setup and while locked, the sky fills the
window behind the window controls. The top 40 pt remain a transparent
drag area. The optional alpha chip leaves room for any window buttons
on the right using the inset reported by Rune.

The lock screen shows one glass card a little above centre with a small
wordmark, the book's name as the heading and whether it is encrypted. Under
that is one way in. A book saved for Touch ID leads with an Unlock with Touch ID
button and a "Use passphrase instead" link; typing anything switches to the
passphrase too. Otherwise the passphrase field (only the reveal button inside)
sits over a full-width Unlock button, with "Use Touch ID instead" under it when
Touch ID can be used; a plaintext book gets an Open books button. One reserved
line under the button shows a refusal, or a Caps Lock note while the passphrase
is typed. Open other books and Try the demo sit in a tray along the card's foot,
with the app version at the bottom of the window.
Open other books only clears the UI session and returns to
the start screen; it deletes no books. While the native Touch ID prompt is open,
the Touch ID button shows a spinner and the waiting status. Cancelling the
prompt leaves the button ready again; a refusal that asks for the passphrase
brings the field forward.

Touch ID belongs to a book: each encrypted book has its own saved passphrase,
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
The light dims behind text and stays off book pages. A reflection crosses
the horizon once when Welcome, the lock screen or the first setup step
opens. On Welcome and the lock screen a pixel meteor occasionally crosses
one outer margin when there is room. The horizon stays cached between
passes. An unlock attempt stops the meteor and a refusal briefly dims the
light. When the books
open, or setup finishes, the sun breaks over the limb behind the wordmark for
0.6 s and the app fades in. On the start screen the limb is the hero; in setup it
sits low behind the step and rises a little with each step; the step's column
stays clear of it from the top to just under its content. Light
mode prints it in muted orange. The light is drawn locally from no book data,
stays out of the accessibility tree, and redraws only while it moves. Under
reduced motion the sky stays still and the unlock is a short crossfade.

Continuous animations follow the display's refresh rate while the window has
focus, including the dawn light, assistant animations and loading glyphs.
Streaming text updates as chunks arrive. Waiting for the next chunk alone
doesn't trigger redraws.
An unfocused window limits ambient motion to 30 frames per second until input
resumes. Hidden windows stop drawing these animations. The pixel progress bar keeps
its deliberate 12 steps per second.

Welcome centres the wordmark above the book and demo choices. The language
control at the bottom right sets the UI language before setup starts and
shares its setting with Settings → Appearance.

The pixel wordmark appears throughout setup, the lock screen, and the sidebar.
It arrives as falling cells on the welcome screen, decrypts when the lock
screen appears and again on each unlock attempt, and assembles once after
creating books. Folding the sidebar clips
the word down to its K. During the first sync a looping K indicates work;
the adjacent text and progress remain the source of real sync status. These
effects stop in hidden windows and show a static mark with reduced motion.
The app icon keeps the K and Bitcoin-orange wedge on a pixel grid. Standalone
light- and dark-background wordmarks live in `docs/assets/` for reuse.

Setup uses one centred column for books and tax, Bitcoin and nodes, AI
and privacy, security, and review. **Offline** leaves out the AI step.
Expand the currency and method summary to edit the tax defaults.
Progress beside the wordmark and the actions stay visible while the form
scrolls. Select a completed step to revisit it. Editing an answer from
Review returns to Review as soon as the required answers are complete.
A new folder defaults to encryption. Keep the passphrase safe because
Kassiber cannot recover it. The unencrypted option is for testing only.

For a new folder, the first Overview offers source search, wallets,
exchanges and file imports. **Explore first** shows the regular Overview.
Pending node setup or missing Core credentials take priority.

Sync recommends an existing node and waits for an explicit choice. Users can
find local Core or choose Electrum / Fulcrum, Bitcoin Core RPC, Esplora or
Liquid Esplora and enter the server address. Switching protocols clears the
shared URL and any detected Core credential reference. **Back** from a
connection form returns to the choices before a managed session starts.
For manually entered Core RPC, Review explains the authentication step.
**Add RPC credentials** on Overview opens a focused username and password
form for the node just saved, even when the folder keeps another server as
its default. **Show all connection settings** reveals
the full editor without discarding input. Opening either view does not
contact the server. **Connect & save** tests the credentials before saving.
The reminder uses the cached credential flags and disappears once configured.
For many wallets,
a full-history Electrum, Fulcrum or Esplora server avoids repeated
Core rescans. The other choices are [managed Bitcoin Core](backends.md#managed-bitcoin-core),
the listed public servers and working offline. Finding local Core instances,
testing Electrum and starting a node are separate actions. Managed Core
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
Bitcoin**. Setup and the first Overview
show validation progress and a **Manage node** action. An empty book has
**Import files** while waiting. After validation, **Add wallet** opens the
watch-only source picker if there is no Bitcoin wallet, including after a
file import. This button preselects managed Core for compatible Bitcoin
wallets. It leaves the folder's default server unchanged.
**Go to wallets** opens existing wallets. Starting a wallet
sync remains a separate action.

**Public servers** requires an explicit operator choice. Choosing **Offline**
turns off update checks and enables the shared [offline mode](privacy-and-security.md#offline-mode)
for all books and the CLI before creating the books. Other choices leave
that switch alone. In a new folder, Offline skips provider setup and hides
the assistant. It can be enabled again in Settings → Assistant.

A separate file has its own server and assistant setup. If the previous
file is locked, enter a server manually and test it in Settings after setup.
An explicit `--data-root` confines setup to that folder. Existing books
there share servers, providers and encryption. In that case the assistant
step offers the desktop-wide **Use the assistant** switch and Offline
skips the step, preserving the existing switch.
For a new folder, **Set up later** leaves the desktop preference unchanged
and **No AI** hides the assistant. The shared
[assistant setup](ai.md#setting-up-the-assistant-in-the-desktop) makes no
provider requests during onboarding. An external provider requires an
acknowledgement. You can restrict its tools and results here. Review shows
the selected access level. A selected provider becomes the default
on completion and makes the assistant visible. Its key goes to the daemon's keychain store.

Security defaults to encryption. Moving existing CLI credentials from
`backends.env` is opt-in and shown only when the file defines credential
fields. It leaves a plaintext recovery copy as described in
[privacy and security](privacy-and-security.md). Review shows the book and tax settings, then summarises access to
wallet queries, chat data, update requests and local storage. Update
checks and credential migration can be changed directly in Review before
creating books. The public server card shows hosts and protocols after
the user selects an operator.

The side nav remembers whether it was folded to its icon rail, and folds by
itself while the window is narrower than 1100px (plus the docked right
panel's width, so the page keeps that room beside it) without changing that choice;
the profile stays on the rail either way. Chat starts at 480 pt and remembers
its width independently of transaction details for the session. Drag the divider to
resize it or double-click to reset the active panel. Back and forward also run from
Cmd/Ctrl+[ and ] or Alt+Left/Right. History stays put while typing, with a
dialog open, or while locked. Tooltips and menus
write shortcuts in the platform's notation (`⌘⇧A` on macOS, `Ctrl+Shift+A`
elsewhere).

Dialogs, confirmations, the palette, and the sync progress card share the
command palette's treatment: the same faint, unblurred backdrop
(`dialog_wash` in `src/shell/mod.rs`) and frosted surface (`dialog_blur`).
Sheets, including the right panel's sheet, follow T3 Code:
an opaque popover (or page) surface over a dimmed, 4px-blurred backdrop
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

Screens share a spacing scale in `src/theme.rs`. At the default scale,
the page inset grows from 16 to 20 to 24 points as the frame beside the
navigation gets wider and taller. Opening, resizing or closing the right
panel keeps the page inset and title position fixed.
Gaps stay at 12 points between cards and 16 between
sections. Table rows and controls keep their size. The title bar names the
current page. In **Reports**, select the displayed period to change the tax
year. In **Assistant**, open **History** to return to a saved chat.
In **Transactions**, choose **Year**
beside the date ranges to see a single calendar year. Both table views
show active filters next to **Filters**. Remove one with its × or use
**Clear all** when several are active.
When the assistant or transaction details dock beside the page, the cards
use the space left for the page. Widening the dock can move cards onto
another row. Closing it restores the wider layout. A sheet over the page
leaves the layout underneath unchanged.

Use the diagonal arrows to expand the table in **Transactions**, **Wallets &
sources**, **Matches → Transfers → Linked**, **Journals → Ledger entries**
or **Network Monitor**. The frame and surrounding summaries give way to the
rows. Filters stay active and Network Monitor keeps security warnings visible
above the table. In a wallet's **Addresses** view, expand **Receive** or
**Change** independently. The index search, export and wallet warnings stay
visible. Use the same button or press Escape to restore the page.
Escape closes an open menu or dialog first. Expansion lasts only for the
current view.

On narrow pages, **Wallets & sources** shows the wallet name and balance
side by side, with the other details under the name. Use **Sort** to choose
a field and press the current field to reverse the order. **Transactions**
keeps amounts, status and row actions visible. Accounting, pricing and
network columns return as space permits. Status and payment filters remain
available under **Filters**.

Settings takes over the window while keeping the current route and navigation
history. **Back to app** returns to that route. The sidebar and content scroll
independently. Categories and nested forms share the same title position and
content width. Book settings use the same rows as other preferences, with
explanations beside their controls. The compact editor in Books stacks the fields.

Cmd/Ctrl+F or Cmd/Ctrl+K focuses the local settings search. Enter
opens its first result. A setting-level result reveals and highlights the row.
Escape or Back clears the search, returns from a nested form or leaves Settings,
one step at a time. Leaving an edited form asks before discarding changes.

Each category keeps its `/settings/<slug>` route for links, the native menu,
app search and `kassiber://` intents. Opening logs, resuming setup or locking
the app closes Settings. Requests made while locked are dropped.

The command palette (Cmd/Ctrl+K) opens as a launcher: the main pages and
everyday actions with their shortcuts, before anything is typed. The
palette, its actions, and the workflow shortcuts stay closed while the app is
locked. Search also finds saved address labels, observed Bitcoin addresses,
outpoints and whole-satoshi amounts such as `200000 sat` in the current
book. It uses local data only. Opening a match does not select coins for
payment. The index search in **Addresses** stays within one wallet.

The main window is sized before it opens. The first launch centres a frame on
the primary display (82% by 88%, capped at 1440×960 and floored at the
980×700 minimum). After that the last normal frame and whether the window was
maximized are restored, refitted onto the display the frame is mostly on, or
the first-launch frame when it lands on none; full screen is never restored
and Wayland, which hides window positions, keeps no position
(`src/persist/window.rs`). The frame is kept in the desktop preferences file
(`desktop-ui.json`, or `KASSIBER_DESKTOP_PREFS_FILE`): owner-only, written
atomically, never inside a book, and on macOS kept in `~/.kassiber` until the
default-root migration moves it (`src/persist/file.rs`).

The lock screen uses the project name from the local catalog when
available and a generic heading otherwise. Choose a neutral project name if
you share your screen or allow other software to read your local files.
After unlock, the switcher gets workspace and profile names from the open
database. Preferences remember the launch target without caching those names.
See [local metadata](privacy-and-security.md#local-storage) for what remains visible.

The native desktop shell carries a release notifier modeled on Sparrow Wallet:
it tells you about a signed release, and you download, check and install it
yourself. Kassiber never downloads or installs an update on its own.

- **Consent.** Setup shows **Check for updates** switched on by default.
  Offline disables it. Review shows the effective choice, which is saved
  when the user confirms setup. **Settings → Privacy** turns it on or off. The app reads the
  owner-only `<state-root>/config/update-checks.json` the CLI uses, fails
  closed when it is absent, malformed or disabled, and re-reads it before
  using a result, so a revocation from the CLI takes effect at once.
- **Automatic checks.** With consent, ten seconds after launch and then every
  24 hours while open, the app runs the bundled CLI's check (`kassiber --format
  json update`), which owns the single GitHub code path: prerelease and dev
  builds read one listing page, stable builds GitHub's latest-stable endpoint.
  Failures stay silent. A newer release shows the sidebar pill **Update
  available · vX**, which opens the update dialog.
- **Check for Updates.** The macOS menu item and the sidebar version line
  always check, each press a one-off `kassiber update --once`; the answer
  shows in a dialog, and consent decides only whether the result is kept for
  the sidebar pill.
  Offline mode stops it (the CLI gets the daemon's offline preference, so a
  demo session's offline mode counts), and `KASSIBER_DISABLE_UPDATE_CHECK`
  stops it before the CLI starts.
- **Signed announcements.** The CLI reports an update only when the release
  notes carry the release manifest signed by the release key built into
  Kassiber ([signed release notes](release-signing.md#signed-release-notes)).
  An unsigned or forged announcement shows as an unverified release, never as
  an update. The app also refuses any release URL outside the official
  repository.
- **Update dialog.** The app icon, the version jump, "Signed by the Kassiber
  team", the Download / Check / Install steps, **Check a download…** and
  **Download** (the release page in the browser).
- **Verify download** (the update dialog, Settings → Privacy, the macOS app
  menu) runs `kassiber verify-download` on a picked or dropped file, with the
  built-in key and the signed manifest next to the file or from the last
  check. For this platform's installer of a newer release, **Install…** asks
  to close Kassiber, checks the file once more, hands it to the system and
  quits. **Check it yourself** shows the OpenSSH and SHA-256 commands for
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

The Journals screen's **Check reproducibility** runs `ui.journals.verify` and
shows whether the stored journals are identical to a recomputation, stale, or
which tables, wallets and years differ.

Logs → Export also offers **Replay bundle…**, the explicit export of a
[replay bundle](replay-bundle.md): the dialog states what the file holds (exact
amounts, dates, rates and tax settings; pseudonymized identifiers and labels; no
descriptors, keys, credentials or server addresses), needs a tick that the user
understood it and a passphrase entered twice (at least 8 characters), and then
calls `ui.diagnostics.replay_bundle.export`. The daemon writes the encrypted file
under `exports/diagnostics/` and returns its path; the app never names a path.

Open a confirmed incoming or outgoing transaction and choose **Export → Confirmation PDF**
in the transaction header. It opens an A4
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

**Wallets & sources → [Smart Import](smart-import.md)** checks files and
folders locally. **Start with files** leads there after initial book setup.
The list puts verified selections first. Expand the counts below the list
to see duplicate and omitted files. Public output descriptors open a
prefilled watch-only review with sync off.
Review the date ranges and suggested sources. Smart Import includes
supported crypto automatically when setting up a mixed export. Open
**Transactions → Matches → Match payment** to compare a payment manually.
If the payment is lost, choose **Search without a payment record**. Set an
approximate date, currency and window, then search for a sale or purchase.
The [historical estimate](bank-statements.md#compare-a-missing-p2p-trade)
uses cached prices. The actual payment remains unknown. Expand the excluded
movements to see why they were set aside.
**Find payments** checks up to 250 statement rows together. In the results,
preview and history, the arrow points from the amount spent to the amount
received. A sale starts with bitcoin and a purchase starts with the payment.
An approximate value marked ≈ represents an estimate. The selection covers
unique matches across all pages. Open an unmatched payment separately or
preview and confirm the selected trades together.

Saved estimates appear with the other trades in **Matches**. Select one
to add the actual payment or withdraw the estimate. Both actions check
the current record and show a preview before confirmation. Leaving the
payment form discards the preview. Saving a statement as evidence is separate.

The icons next to **Transactions** switch between the table and timeline
and open the export dialog. Both views share filters
and explicit periods. With the automatic period, the timeline opens the
whole local history and the table keeps its suggested period.
In the timeline, choose a range or a calendar year under **Filters → Time**.
The year, month and day selector changes how the diagram groups the results.

**Transactions → Timeline** groups filtered transactions by wallet and UTC
year, month or day. Time runs left to right. Scroll horizontally, drag the
diagram or hold Shift while using the mouse wheel. With the diagram focused,
use Left and Right for one period or Home and End for the first and last active periods.
Scroll vertically through long wallet lists and through events in a selection.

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

When dates extend beyond the window, the strip above the wallet lanes shows
the number of transactions in each group of active periods across all
wallets in the filter. When there is room each year has a labeled bar.
The underline marks the visible range.
Choose a bar to jump to that range. A dot marks a group containing a
history gap and takes you directly to its first affected transaction.

The **history gaps** count covers matching transactions with a journal
reason for missing wallet or acquisition history. It skips excluded rows
and reasons that need more evidence to interpret. Use the count to step
through affected transactions. The explanation offers **Import history** or
**Connect wallet**. Choose the source and target in setup. Closing setup
keeps your place. **Next review** appears when it reaches additional
transactions to review or when gap details are hidden.

Select a card or an individual incoming or outgoing label to inspect
events in chronological order. A card previews the first gap if present,
otherwise the first event, and counts any others. Arrows connect visible
wallet legs of the same pair. Hover or focus a card to trace those
legs and their wallet labels. Select the card to keep the trace
highlighted while inspecting the events. Select it again to release it.
Hover or focus the timeline to reveal the zoom controls. The mouse wheel
zooms around the pointer. When the wallet list scrolls vertically, hold
Ctrl or Command to zoom. A pinned selection stays in view while zooming.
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

Transaction detail keeps the tabs above the flow in a narrow panel. **Details**
shows the graph first. **Classify** puts the label and review status above tags
and notes. **Pricing** selects the source for the transaction valuation.
The signed percentage beside the current value compares BTC rates in the
same currency. It is hidden when amounts are masked. **Tax** groups
the tax controls with the journal effect. **Linked** shows the movement's
policy separately from the transaction's own classification. The save bar
appears when there are unsaved changes. A wide panel shows the flow and
editor side by side and lets the graph grow with the available space.
The icons below the timestamp open Chain Analysis, **Export** and more
actions when available. **Export** also offers a hex preview where available.
More actions include copying the identifier, opening an
explorer and asking the assistant when enabled. The plus beside **Attachments**
opens the attachment menu. **Attach links** accepts a single URL with an
optional display name or several URLs, one per line. Kassiber stores the
references without fetching them. If only part of a batch succeeds, the
dialog keeps the remaining links for correction. Enter confirms pending
transaction edits or a link name. In the note and multiline URL fields,
Enter inserts a line break and Command+Enter or Ctrl+Enter confirms. A
focused menu, tag editor or button keeps its own Enter action.

Press **E** or use **Tax** to toggle exclusion for the open transaction.
The header marks the draft with **Excluded** and strikes through the primary
amount. The save bar accepts an optional reason, typed or picked from a list.
The transaction table also accepts a reason in its exclusion confirmation.
The reason is part of the edit history. Click **Excluded** to read it or
include the transaction again. **Undo** in the notification reverses only
the exclusion, preserving any other edits in that save. An active custody
review can prevent exclusion. Changing the graph selection never changes
which transaction is being edited.

The pixel link between the two wallets uses their network colours. When
you switch sides, a highlight travels towards the selected wallet. On the GPU
a brief highlight follows the ribbon edges out from the centre of the new graph.
Both effects settle in under half a second and respect reduced motion.

Expand the graph to use the page width. Escape or the upper-right restore
button returns to the previous panel size. The review checklist sits in the
header's timeline bar. The panel requests the local, read-only flow view
(`ui.transactions.graph`) before attachments and history. The first graph
after opening a book can take longer while Kassiber derives wallet addresses.
Subsequent graphs can reuse these local derivations until the book closes or locks.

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
smoked glass ribbons meet in a slim glass ring. A transaction spends all its inputs
together. Their order does not say which input paid which output. Orange blocks
mark your wallets. The upper edges of the ribbons catch more light than the lower
edges. The CPU fallback keeps this lighting static. Frosted ribbons carry no known amount, and hidden values give every leg an equal share
of the same shape. The info button shows the legend for the current drawing.
Inputs and outputs are listed below the graph, side by side when space permits. An input whose coin a row in this book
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
changes, needs no network, and falls back to the 2.5D drawing when no GPU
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
owner-approved exception: while **Settings → Privacy → Fill in transaction
details from the wallet's backend** is on (the default) and offline mode is off,
opening a Bitcoin transaction whose spent amounts are missing asks the backend
its own wallet syncs from, and nothing else, for them (`lookup:
"wallet_backend"`; see [privacy and security](privacy-and-security.md#external-requests-complete-list)).
Such rows show no lookup notice or button, only a subtle loading line, and one
quiet line when the amounts could not be loaded ("Offline — input amounts not
loaded", "Input amounts unavailable: backend unreachable").
Manual lookups use the wallet's own backend first and never a server
Kassiber merely ships as a default, so the panel follows whatever observes the
wallet and stays silent instead of reaching for third-party infrastructure; with
nothing configured it offers an explicit backend-setup action. The view is
explanatory, not a source of new accounting truth;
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
between legs is UI-only when the daemon data is already available. For swaps,
choose a wallet beside or below the amount, above the tabs. A check marks the
selection and the graph title names the wallet, including in graph focus,
unless privacy mode hides it. Switching wallets here leaves the
transaction being edited unchanged. Hover the pixel link for the recorded
fee and link provenance.

When there is no chain graph or linked route, a purchase or sale shows the
asset and the trade value side by side. Only an exact exchange execution
with a recorded total supplies the fiat side. A manual price or market quote
leaves the trade value marked as unreported. Lightning entries show the wallet and
amount in payment order, including fractional sats and any recorded fee.
The two sides share the swap selector's pixel strip. It lights up once on
opening and stays still with reduced motion. The bolt identifies Lightning
without suggesting a routing path. A Lightning payment hash never opens a
block explorer from this card. A standalone fee
appears once. Other amounts are shown as recorded, with no adjustment for
fees that may already be included. Privacy mode masks both sides and hides the fee.

**Wallets & sources** shows the balance and trend across the book alongside
transaction counts, the tax-free split where available and any coverage issues.
Choose **+ Add** to open the **Add connection** catalog in either edition.
Choose a category on the left or, in narrow windows, next to search.
Search across categories by name or format. Each result opens its own form.
For example, Ledger USB setup and Ledger Live CSV import are separate results.
Under **Wallets**, choose **Import wallet**, **Connect hardware wallet** or
**Set up with account keys (xpub)**. The [hardware picker](kassiber-pro.md#add-a-wallet)
lets you filter devices, choose a logo or use QR or a file. Device access and
saving each require a separate action. Both editions
can read public accounts and share [wallet configurations](kassiber-pro.md#offline-devices-and-recovery)
from **Signers**. Only Pro can coordinate a payment.

On macOS, the **Wallet** menu groups wallet import (⌘⇧A), setup, file import and sync
for one wallet or all wallets (⌘R). Open a wallet to navigate its pages
from the menu. **Receive Bitcoin** and **Send Bitcoin** in Pro open the
same pages as the buttons beside the wallet tabs. The menu cannot sign or broadcast.
The menu uses generic labels and reads local state. Sync starts only
when selected. Windows and Linux retain the keyboard shortcuts.

For Bitcoin descriptor wallets, use **Details → Output descriptor** or
the **Wallet** menu to view, show as QR or copy the checksummed public
descriptor. The viewer can also save a text file. Compatible receive and
change branches share a single multipath descriptor. The copy clears
after 60 seconds if unchanged. Sharing it exposes wallet activity.

Choose **Wallets & sources** in the sidebar to browse the full list.
Use the table search
to find wallets by name, account group, type or network. Enter opens the first
visible wallet that matches the query and active filters. Opening a wallet,
account group or node replaces the main links with a wallet list. The book
switcher stays in place. Choose **All wallets** to return to the full list
and main navigation. Back in the title bar follows your navigation history.
When folded, select the wallet icon to switch wallets.

**Cmd/Ctrl+K** searches the open book and app navigation. Type a wallet name,
a tag, a counterparty, a transaction ID or a date such as `2022-08`. Combine
keywords from the activity list, or use `tx rent`, `wallet treasury` and
`> reports` to narrow results to transactions, wallets or pages and settings.
Enter opens a transaction in the detail panel on the current page. An edited
preview stays open in a separate tab. Typing does not open a transaction.

The palette shows up to eight transaction matches. In addition to the snapshot,
after a short pause it uses the local transaction list for a text phrase of
three or more characters, including older notes and tags. Privacy modes
suppress wallet and transaction results. Search history is not saved.

With four or more wallets the expanded sidebar includes a local filter.
Combine a wallet name, group, type or network to narrow the list. Enter
opens the first matching wallet. The shortcut beside it opens app search.
The selected wallet stays in place. Switch views using the tabs above the
balance. Privacy modes hide the list and keep a view selector in the heading.

Bitcoin wallet views include Overview, Transactions, UTXOs and Details. Supported Bitcoin
descriptors also have Addresses and Signers. Both editions can inspect
[signatures on observed payments](kassiber-pro.md#signers-and-history).
The header shows sync status. The overview pairs the balance with its history.
In Pro, **Receive** and **Send** appear beside the tabs when available.
**Details** groups connection settings and linked stores beside coverage and
balance checks, stacking them when space is limited. On supported Bitcoin
wallets select a key in the signing rule to inspect it under **Signers**.
Transactions and UTXOs keep a compact balance in the header. The overview previews four rows, including up to two saved
drafts in Pro. The most recent activity stays available after scrolling
through older transactions. Sources without a coin inventory omit the UTXO
count from their balance summary.

On **Addresses**, type an index in the shared search field to start both the
receive and change lists there. Each list scrolls independently. Switch on
**Key exposure** to see a key icon beside the activity of each assessed
address. Select it to inspect the local evidence. The desktop remembers the
switch across wallets. It starts off. **Export CSV** lets you
set both endpoints regardless of how far you scrolled. After saving, the
notification shows the path and offers to open or reveal the file.
See [address exports and optional signatures](kassiber-pro.md#explore-wallet-addresses).

Choose **… → Group accounts** to [organize Bitcoin accounts](kassiber-pro.md#group-accounts-under-a-wallet).
The wallet list counts a group once, even when expanded or filtered.
The parent shows a combined UTXO balance and 25 transactions per page.
Expand a payment observed across several accounts to open either side.
Use **Manage accounts** to add another public account. Address derivation,
signatures and any Pro payment always belong to one account.

On **Signers**, compare the current signing policy and named keys with
the local signature history. Each entry keeps the names recorded at the
time of verification. Each entry counts verified keys. The **Signatures**
heading on the transaction gives the account rule, such as **2 of 3 keys**.
The small fraction on a payment row shows progress toward the required
threshold. A partially signed or fully signed PSBT
remains separate from evidence in a synced transaction. Open a spending
row and expand the local check count under **Signatures** to see all
checks for that transaction. **Verify locally and save** checks the
witness stored in this account. The expanded entry includes a copyable
**wtxid** for comparing the exact signed version. The time records when
this book first verified each distinct proof. It cannot establish who
operated a device, the time of signing or the order in which the keys
signed. Pro shows signature counts on draft rows. Signer names and
fingerprints stay in the signer and transaction views.

The monthly booked balance comes from
`ui.reports.balance_history` (month-end market value when the app shows fiat;
months the wallet held nothing in show as zero, and the line stays in bitcoin
for a range with an unpriced month). A small warning beside the balance
opens **Details** when a comparison is pending or the figures differ.
The address list keeps its reconciliation warning. Hiding amounts
also hides the difference.

For on-chain wallets, **Details** shows source coverage, backend setup,
sync errors and comparisons. It also links to transactions awaiting review
or missing prices. Open the bell for current issues and recent sync
failures. The open wallet can add a local notice with a shortcut to
**Details**. This notice follows the selected wallet. Its summary contains
no amounts or raw error text. The offline indicator in the title bar
applies to the app. A wallet without a configured backend can still need
setup when the app is online.

The wallet overview shows the pending
count beside recent transactions. The table marks individual pending rows. Pending
transactions have no confirmation time yet and do not block a report.
The status section shows a balance check when the
latest reported balance differs (or waits for the next sync), with its
reported, booked and difference amounts, or as one quiet row when a stored
balance (exchange API, holdings check, your own entry) matches; a derived
chain or node check that matches is not shown there, since it compares the
book with the data it came from. With nothing to act on (a current source
and none of these rows) the card is not shown; "No activity after…" and
Clear statement are in the header's More menu too.

Choose **More → Archive wallet** and confirm. Encrypted books require
the passphrase to archive or restore a wallet. The flag beside the wallet
name explains the archive state on hover. Use **More → Restore wallet**
to reverse it. Archived wallets
skip automatic updates after their first sync. A full rescan still
includes them. The wallets list puts archived wallets that hold nothing
last. Details lists every balance check
with View history and Add balance, and the header's More menu has Add
balance too ([balance checkpoints](balance-checkpoints.md)); the wallets list
marks a wallet whose latest reported balance differs, and such a wallet is a
Needs attention condition until a later read shows it matching. Transactions is
a table of the wallet's transactions. Open a row for its docked details.
Status appears when a row needs attention or a draft is present. In narrow
windows it sits below the date. Expand a draft to resume or remove it.
The footer opens the full list on the Transactions page.
Coins groups the unspent outputs by size
and by age since confirmation, with the largest, median and smallest coin;
these are chain facts, not tax lots, so a coin's age says nothing about its
holding period. With values hidden, the size bands show nothing, since their
counts bound the balance; a capped inventory says how many coins it covers. Details holds the connection settings, import runs, and the
Samourai and BTCPay provenance panels. All of these are local display reads;
none starts a sync.

Coins includes a UTXOs table for chain-backed
wallet sources. Refreshing a descriptor/xpub/address wallet updates the local
output inventory, and the table shows current unspent transaction outputs with
outpoint, amount, confirmation state, receive/change branch/index when known,
address or safe label, and source freshness. It shows the rows returned by the
daemon payload a page at a time, reports when that payload is capped, offers
sorting by size, chain date, confirmations, or outpoint, and can open the UTXO's
transaction in a configured/public explorer after the same privacy warning used
by transaction detail explorer links. Standard keeps the table read-only.
On eligible Bitcoin wallets, [Pro](kassiber-pro.md#send) adds manual coin
selection and optional BDK suggestions for reviewed transactions. The
full-window editor supports individual recipients, CSV and TSV batches,
exact BTC or sat amounts, spot and historical fiat conversion, fee rates
and absolute fees. Its local preview reuses the transaction detail graph.
The composer never requests additional graph data.
Unsupported file/BTCPay/Lightning-style sources show an unsupported state, and
Liquid sources show an unblind blocker unless Kassiber has descriptor material
that can unblind outputs locally.

On **Overview**, choose **More actions → Edit Home Screen** or long-press a widget
to rearrange widgets. Use **Add widget**, **Reset** or **Done** above the grid.
For a new book, choose **Add connection** above the grid. Once the book
has a source or transactions, choose **More actions → Add connection**.
Demo books have no connection button.
If sources, stale journals, open review, custody gaps or missing prices
block reports, Overview shows a link to the relevant page or an action to
reprocess journals in place. A ready demo book starts directly with the grid.

The default layout includes key figures, the tax year, the activity chart,
recent transactions and holdings by source. The grid fits the available
width, including when a docked assistant takes up part of the window.
**Show all** opens Transactions. A row names its status only when it asks
for something. Holdings by Source ranks sources by value and shows each
source's share of the bitcoin held.
Past eight, the smallest fold into one Other sources row. Its header leaves an
incomplete cost basis to the tile and the chart.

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

For other incomplete histories the fiat portfolio card shows one amber
explanation in place of the percentage. It names the BTC without cost
basis when available and links to Review, or to
Journals when stale. The holdings header and chart summary drop their unrealized
percentage. Chart points from the first gap on show cost basis, average cost, and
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
the fiat total says how many books are incomplete. Reports marks the
period **Provisional** once for all figures while journals are stale or
quarantines, custody gaps, or missing prices exist. The notice links to
the page that resolves the cause. A blocked export with the same quarantine
count for that year keeps the affected rows and actions together in Exports.

**Trace these funds** in a transaction's context menu opens
**Source of funds** directly on **Trace & resolve** for the full selected
transaction. Under **Reports → Source of funds**, search for a transaction
or use **Filters** to narrow the list by direction, period, status, network,
asset or wallet. The filter count excludes the search text.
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

Review collects decisions that need the owner. **Transactions → Matches**
(`/transfers`, also reached from `/swaps`) brings together purchases,
sales, transfers and swaps. A payment matched to a Bitcoin movement appears
once, alongside trades from exchanges. The comparison uses local prices.
The execution rate, the effective rate including known costs, and the
market rate can differ. A difference from market price can include spread or
timing and does not establish a fee. The title bar puts **Transfers** and
payment matching beside the page name. Its **Market comparison** chart icon
shows the average deviation of effective rates from market prices for
purchases and sales by year, provider, side, asset and currency. Select a
group to filter the history. The filter remains visible when you close the
comparison. Estimates and trades without comparable rates are excluded
from the average.
Only current, unambiguous journal entries supply booked basis or gain.
Missing prices or stale journals leave the remaining observations visible.

Expand a row to follow the amounts from left to right, or from top to bottom
in a narrow window. Select a station backed by a transaction to open it.
An approximate market value marked **≈** leaves the payment unknown. Each
arrow shows the recorded fees for that step in their original units.
The first price comparison shows the market rate, effective rate and
deviation when available. **Calculation** reveals secondary amounts,
quote sources and available journal figures.

Complete possible sequences appear once, with the original outgoing amount
and final receipt. Splits and merges keep each endpoint separate. Expand
the row to follow the intermediate amounts. Solid lines show individual
movements. Dashes mark a possible connection between bookings or an
estimated amount. Hover or tab to a row to preview up to three intermediate
asset symbols when the full linear path fits. Hover or focus a transaction
on the expanded path to see its time and rail. Hover over the market rate
to see the quote source, also available under **Calculation**.
**Steps and rates** gives access to the individual
transactions, rates and journal figures. The comparison filter, open
matches and longer paths keep individual rows with the selected event
highlighted in the sequence. On a linear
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

**Matches → Transfers** (`/transfers?section=tools`) opens **Needs you**
when questions or candidates are waiting. Otherwise it opens **Linked**.
**Linked** shows
the transfer history, counts and value moved between wallets in the display
currency. **Unlinked by you** and **Set aside** appear when they have entries.
The toolbar offers **Link manually** and, when needed, **Recalculate journals**.
Clicking a linked transfer opens it in a panel beside the table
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
one row per transfer linked automatically or by the owner. The page toolbar
holds the filters and expand button for the linked list. The info icon
explains which wallets the check covers. Every row's menu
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
one asks first.

**Transactions** reveals Matches. **Reports** reveals Journals, Source of
funds and Exit Tax. **Analysis** expands to Privacy Mirror, Key Exposure
and Chain Analysis. Developer tools enable Exit Tax and show Network Monitor
next to Logs. Open the Assistant from the side panel or search for the full
page. The existing page shortcuts and direct links still work.

**Review → Tools** (the **…** menu) opens Matches, manual linking, address checks or tax export checks,
even with an empty inbox. Search also recognizes Reconcile. **Review with AI**
asks the assistant to group related evidence and prepare a batch for approval.
When several exact transfers qualify, Review folds them together. With no
exceptions, the summary shows the sending and receiving wallets and a date
range when available. It totals each side only when all its amounts are
known and share one asset. With exceptions, a shorter summary leaves room
for the first question with both wallets and amounts.
**Later** moves it to the back of this visit’s queue without saving a decision.
The yellow clock opens routine report blockers and **Recalculate journals**
when needed. Processing failures and transaction-specific fixes remain visible.
For a single issue the card itself shows the affected transaction count.
Select the separate dependent transaction count to see what else is waiting.
See [custody resolution](custody-resolution.md#why-a-transaction-is-quarantined)
for how the book groups these causes. Each cause card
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

**Suggested links** lists transfer and swap candidates from
`ui.transfers.suggest`. Review and Transfers show each amount beside its
wallet and network icon, with an arrow from sender to recipient. When all
the exact matches share a transaction ID, payment hash or provider swap ID
as their matching method, have no rule or fee, and send and receive the
same amount in the same asset, the wide Review list explains the method
once beside the selection count. Mixed rows show the evidence for each
match and any applicable fee. Swaps show
the default tax treatment when known. A competing receipt takes priority
over an exact-match badge. Narrow lists stack the details. Hover over a
shortened wallet name to see the full name.
The decision status masks wallet names while sensitive details are hidden.
Outside bulk selection, an exact match without competitors has Link, which links it with its default
kind and policy, or a matching rule's; a likely match or one with competitors
has Review…, which opens Link manually on its send with the alternatives as the
choice. A menu holds Not my transfer, which sets it aside, and Choose another
receipt. Exact candidates with carrying-value policy, no competing
match and no ownership proof can be linked in groups of up to 250.
Use **Preview transfers** to see the effect on holds and taxes, or **Edit
selection** to untick individual matches across pages of 20. The toolbar
checkbox clears the selection or selects eligible exact matches across pages.
**Preview** applies to the selected group. **…** holds **Review with AI**
and **Set aside**. Closing the list with **×** resets the preview to
the whole eligible group. If there are more than 250 eligible matches, the
remainder stay in the queue.
`ui.review.plan` binds their exact transaction IDs, policies, input version and
book to the confirmation. `ui.review.apply` refuses stale confirmations and
applies the preview atomically. Taxable and ownership-graph candidates stay
one at a time. A decision can be undone for 20 seconds
(`ui.transfers.unpair`, or `ui.transfers.dismissals.delete` for a dismissal).
Bulk approval stores the rebuilt journals and a verified receipt together.
Individual decisions trigger a recalculation once the owner stops deciding. That is local and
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
with nothing else open show a dot. The side panel's Review queue counts
causes and transactions as the screen does and opens Review; a dismissal is
stored with an English reason whatever the app's language, like accepted and
entered prices. `/quarantine` and `kassiber://quarantine`
open Review, and the native menu's Review item keeps Quarantine's shortcut.

Review also lists all current report blockers, including unresolved loan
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
The collateral notice and a PDF preview blocked by collateral both link to
the first affected transaction. Review shows each type of blocker and the
number of unresolved collateral groups when there are several.

The breakdown card starts with a compact annual summary. An Austrian book
shows E 1kv fields 172, 174 and 176 with the core's cent amounts. KZ 801
belongs to the separate E 1 and appears in the summary when populated or
before 2022. The transaction count on a populated field opens its entries.
Expanding the Austrian card replaces the short rows with the detailed
fields, including empty ones, without repeating the amounts. Tax-free Altbestand, tax-neutral swaps and rows without a field stay
visible in the summary when present. Rows without a field may still be
taxable, so they show in amber, mark the figures Provisional and keep the
year from "Ready for export".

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

**Exports** groups the destinations by task. Tax and accounting show
the Austrian filing year or the generic report's full history, plus
the annual bookkeeping handoff (XLSX). Assets shows the portfolio's
tax year and the wealth statement's cutoff date. Under Evidence,
**Source of funds** opens the payment selector. The audit package has
its own scope and contents dialog. These two keep separate permissions.

Selecting a PDF opens its settings alongside the live document. At narrow
widths the preview sits below the options. Expand it to use the full viewer.
Opening a row, changing options and switching formats write no file.
Tax and wealth also offer XLSX and CSV without a PDF preview.
The ledger's own exports stay on Transactions.

The portfolio and wealth dialogs have a searchable wallet checklist.
Apply confirms the selection. If every selected wallet disappears during
a refresh, select wallets again before previewing or saving. The portfolio
excludes book-wide tax fields. The Austrian filing covers the entire book.
Each PDF has its own opt-in for current holdings where available.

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
source-of-funds reports. The toolbar keeps the report title, any warnings,
active disclosures and the main action in view. The sliders open options
for the current report. For source of funds, **Edit selection** returns to
the disclosure form. The book's tax country determines the PDF language.
The preview opens at 100% when the page fits horizontally
and at **Fit width** in narrower windows. Use **Fit page** to see a whole
sheet, the zoom percentage to return to 100%, and the
arrows or Page Up and Page Down to turn pages. At page width, reports
of up to five pages scroll continuously within the 4 MiB drawing limit. Use
the arrows for longer reports. At an explicit zoom above 180%, the desktop
renders an additional, sharper image of the current page from the same
in-memory drawing. When you open a PDF from an export dialog, Escape
returns to that dialog before saving. After saving, it returns to the
page with the confirmation.

Names and IDs are off by default. Choose **This PDF** to disclose them
for one version or **This visit** to keep them on across Reports exports
until revoked or you leave the page. A different wallet selection, year
or file format discards a one-PDF permission. The expanded viewer also
offers a one-PDF control in **PDF options**. Exit tax has its own switch.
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
Page and zoom controls float over the scrollable paper. Fit page keeps
the full sheet above the controls.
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
record whether the summary includes current balances or how the wealth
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
contains names and IDs. For summaries it also shows whether current balances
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

Key exposure (Analysis, `/key-exposure`) reads `ui.reports.key_exposure` and
shows the book's own Bitcoin addresses flagged for address reuse and for public
keys already on chain, after Keyhole (see [key exposure](key-exposure.md)). Its
wording presents it as optional Q-day preparation for the extra careful, not an
urgent problem. A public key alone cannot spend coins today. The dashboard
shows the assessed balance, the balance behind exposed keys and its share.
Coverage gaps stay visible above the dashboard and in the full-page list.
Select the information icon beside refresh for an explanation of the check.
**Coins by key exposure** shows one bar with amounts and counts below it.
Hover over a group for guidance or select it to inspect just that group.
In the card header, **Count Taproot from** offers
**First receipt** (the default) and **First spend**. Changing the choice
refreshes the local report. The choice lasts for the session across pages
and books. Below the bar, each wallet has one square per funded address,
most exposed kind and then largest amount first. The preview fits about
two lines per wallet, capped at 120 squares. Select "+N more" to expand
that wallet. Totals include all addresses in the report. Select a supported Bitcoin descriptor wallet's name
to open its **Addresses** view with exposure visible for this visit.
This shortcut leaves the saved switch unchanged. Select a square to see
the outputs, address or script and available public key over the map.

**Show all exposed addresses** opens the full-page list for both funded
exposure groups across wallets. Clear the filter to see all funded addresses.
When no funded keys count as exposed, **Show all addresses** opens the list
including empty addresses. **Overview** or Escape returns to the dashboard.
The list shares its
toolbar and address rows with **Wallets → Addresses**. Its colours describe
key exposure. The wallet view keeps local activity and the optional
exposure column separate.
The address list shows
funded addresses, most exposed first, 100 rows at a time, each as its colour,
address, kind and counts. "Show N empty addresses" adds the rest. A row opens to its outputs, unspent first with a copy
button for the outpoint (what a wallet's coin control selects), its full
address, and its public key folded away. Hiding amounts masks addresses,
outpoints, scripts and public keys too. The map then omits amounts and
addresses from its labels and disables evidence dialogs and wallet links.
Hiding shares removes the bar and percentage. An unknown funded amount
also suppresses both and shows "Amount unknown" for affected totals. The read goes out
with `App::send_ticket`, so a newer read or a book change drops an older answer. The read is local and read-only like Privacy Mirror's (refetched on
mount and each book refresh cycle, retried before an error shows). Nothing the
page shows reaches the assistant: asked from this page, it gets the
`/key-exposure` screen route with the privacy pack and reads the report's
redacted counts through `ui_reports_key_exposure`
([key exposure](key-exposure.md#assistant-and-mcp)).

Exit tax (Reports, `/exit-tax`, an early-stage page) reads `ui.reports.exit_tax_preview`.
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
The assistant setup (one form for the Assistant page and panel, Settings and
onboarding), its presets, posture and API format are described in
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
side nav, the Settings sidebar, and app search, while Activity, Custody Gaps, and Exit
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

**Activity** combines saved edits with [device transfers](kassiber-pro.md#find-a-completed-transfer)
from the current book session. The **Device transfers** filter shows the
same entries as **Sync & devices**, where you can review them even with
developer tools off. Transfer nicknames apply only to individual transfers.
With experimental device sync enabled, both pages also offer
[Book versions](kassiber-pro.md#follow-changes-across-devices). This view
uses a separately enrolled device name that follows the book. Expand
a version in Activity to compare field values or review a file rollback.
Browse saved edits in pages of 50 or select a specific UTC year. Session
receipts appear on the first page and in the dedicated transfer view.
Book versions and the searchable device list each show 25 entries at a time.
The Changes panel and journal status still use saved edits alone.

The title bar's bell appears when the book has a warning, running job or
recent entry. Clearing the last entry keeps the list open until dismissed.
The list (`src/shell/notifications.rs`) has three sections:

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

- **Copies** go through `osleaks::clipboard::copy` (`settings::effects::copy`
  delegates to it). Never call `Tx::copy` directly. macOS writes the
  pasteboard on a `kassiber-clipboard` worker thread: current host only, plus
  the concealed and transient nspasteboard.org types. Windows and Linux use
  Rune's `copy_secret`. **Settings → Privacy → Clear clipboard after copy**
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
  imported. The user downloads a newer export to move it forward.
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
256 MiB, after a regular-file check that refuses symlinks and FIFOs. Every exchange API sync,
CLI or desktop, stores its outcome on the wallet it ran for, also when no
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

The Coverage column replaces "Last activity", and the metric that counted
wallets with any transaction as "Up to date" now counts current sources.

```
 All wallets                                                       [ + Add ]
 ┌───────────────┬───────────────┬────────────────┐
 │ Total balance │ Current       │ Needs action   │
 │ 1.2345 BTC    │ 4 of 6        │ 2              │
 └───────────────┴───────────────┴────────────────┘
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
and IDs. An invoice-only store without a wallet keeps its own section so
its records remain accessible. In the Stores view, a store with records
whose wallets are all hidden indicates that its wallet links still exist.

- **Stores** appears only in books with BTCPay stores.
  It shows a foldable section per store followed by **Other wallets**.
  **Collapse all** reduces the sections to their headers and payment methods.
  **… → Payment methods** shows the latest record sync status and
  available invoice and payout counts. A failed record sync also appears
  in the store header and on linked wallets in the default view.
- **Filters → BTCPay server** appears when stores span multiple backends.
  It filters either view. Use **+ Add → BTCPay Server** to import stores.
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
The store’s **…** menu offers **Payment methods**, **Add wallet to store**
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

### On-chain wallet overview

Both desktop editions put **Overview**, **Transactions**, **UTXOs** and
**Details** in the wallet view menu. The overview shows the balance, its
booked history and up to four recent transactions. A short history can
start in the first hour with a single real point. It needs no second month.
The chart uses the existing local balance report for this wallet, with
monthly history, at most 93 daily buckets and at most 25 hourly buckets.
Shorter views reuse these data until the wallet reloads. No provider is
contacted. Missing market valuations leave the chart in Bitcoin units.

Open **UTXOs** for the inventory and the size and age breakdown. On
supported descriptors the overview shows the signing threshold and
counts only. Open a transaction to review the signer names on recorded
checks or **Signers** to manage the wallet's keys. Pro adds external
signing, [fee estimates and acceleration](kassiber-pro.md#confirmation-estimates)
where supported. The standard desktop remains watch-only.

### Connection detail: Status card

On-chain wallets keep full source coverage and its controls in **Details**.
The overview keeps the last sync in the header, links to scan warnings and
still shows actionable errors and reconciliation issues. Other sources keep
the card under the balance panel, above an exchange's sync card. Its header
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

For an existing Bitcoin wallet, open or drop one public export file, paste
the export or scan its QR code. Selecting a source such as Sparrow keeps its
instructions in the dialog. For a bare xpub or tpub, select the address type.
An unambiguous file or QR export opens a local address preview for the active
book. For pasted text, choose **Review wallet**. Check the
addresses and origins, name the wallet and optionally select a server.
The scan window and birthday are under **Advanced settings**. Saving without
opting into a scan makes no network request.

In both editions, **Set up with account keys (xpub)** opens the signer editor in the dialog.
Pick a signature policy
and a compatible **Script type** at the top. The same editor accepts each
public key. Multisig adds a scrollable signer list beside the editor or
above it on narrow windows. With more than five signers you can search by
number, name or fingerprint. The account path
follows the selected type, book network and account index. The pencil beside
the path allows a manual origin for USB and public key entry. The reset
button restores the standard path. Changing the script clears the keys. Fill the
signer slots together, then name the wallet and compare addresses in review.
Both editions can load a signed BSMS key per signer and export the public
coordinator file during wallet review. Pro uses dedicated pages for
**Create Transaction** and **Sign Transaction**. Review offers direct PSBT
export. Signing keeps USB and external exchange visible together. Back
steps through the current task without changing page history. Closing
restores the wallet or list. See [wallet setup](kassiber-pro.md#add-a-wallet)
and [external signing](kassiber-pro.md#exchange-with-another-wallet).

Where a provider offers both an API and a CSV (the catalog pairs them:
`file_source_id` in `crates/kassiber-desktop/src/wallets/add/meta.rs`; Binance today),
the modal asks first:

```
 Kraken
 ( ) Connect with a read-only key — keeps itself current        Recommended
 ( ) Import a file — a snapshot you re-import later
 Connect for ongoing use; import a CSV for older history the API cannot
 return. You can add the other one later to the same source.
```

A provider only needs catalog fields to get this choice. When a CSV wallet of
the same exchange already exists, adding a key offers to attach it to that
wallet (`ui.connections.exchange.create` with `wallet`), which makes it a
hybrid source. Rows deduplicate within one wallet by external ID and
fingerprint, so CSV and API rows match only where both carry the same
transaction ID scheme; for exchanges with shared provider IDs (all except
Binance, and excluding content-derived IDs such as Bitcoin.de statement rows),
an import or sync fills in the rows another wallet of the same exchange
account already holds there, new rows go to the wallet holding most of the
account, and the import summary and the sync notification say so
([imports](imports.md#import-runs-and-rolling-one-back)).

### Wallet icons and automatic updates

Open a wallet's **… → Wallet icon** to choose a symbol or initials and
a color. **Use default** restores its original artwork. The app builds
initials from the current name. The tree and wallet view hide custom
artwork when sensitive data is hidden.

Automatic updates start off. After a successful manual sync, an eligible
Bitcoin descriptor wallet with an Electrum backend offers two independent
choices in either mode.

- **Settings → Bitcoin → Refresh on unlock** runs once per selected wallet
  after a successful unlock. Opening an unencrypted project, switching
  books or going online later does not trigger a catch-up run. Changing
  the switch takes effect at the next unlock. Turning it off cancels
  queued work for that wallet.
- **Refresh → Start live updates** subscribes for the current wallet
  session. The first update catches changes since the last sync. Later
  updates follow block and script notifications. Stop in the same menu.
  Changing wallets, locking, hiding sensitive data or going offline ends
  the session. A disconnect requires starting again.

The desktop stores palette choices and unlock preferences under hashed
book and wallet identifiers on this device. The unlock preference also
binds the wallet configuration and server. Check the switch again after
changing either. Neither option authorizes refreshing other sources,
rebuilding journals or fetching graph references. See
[network disclosures](privacy-and-security.md#external-requests-complete-list).

### Refresh all and reports

Select **More actions → Refresh** in the title bar to open the local menu. An eligible wallet or node
has a separate action for that connection. **Entire book** and **Rescan
entire book**, Cmd/Ctrl+R and Cmd/Ctrl+Shift+R, and the command palette's
refresh and rescan actions apply to the active book. After the book refresh
the app also syncs every exchange wallet with a key, one `ui.connections.exchange.sync`
each. The sequence belongs to the book the click was made in: each request
carries that book's `expected_scope`, which the daemon refuses for another
book, and the sequence stops as soon as the book or daemon session changes. Opening the menu, background freshness, startup, and display reads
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
attention, journals need processing, offline, or idle. Idle describes the
local job state and makes no claim about the latest block. After a cycle it names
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
