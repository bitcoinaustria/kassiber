# Buttons

The owner asked on 2026-12-05 for one button system: too many variants, and several stood out.
This page records the rules, the decisions behind them and the inventory taken on `main`
`7a71b1225`. `src/ui/button.rs` and the selection controls in `src/ui.rs` implement it, and the
`buttons` scene (`/dev/buttons`, tooling builds) shows all of it in both themes.

## Rules

| What | Use | Look |
| --- | --- | --- |
| The main action of a page, dialog or flow step | `Variant::Default`, at most one per surface | filled, ink colour |
| Every other action, row actions included | `Variant::Outline` | soft: a faint ink fill, no border |
| Toolbar and tertiary actions, icon buttons | `Variant::Ghost` | no fill until hovered |
| Removing or discarding | `Variant::Destructive` | soft red: red ink on a faint red tint |
| A text action (show more, clear filters, a reference) | `Variant::Link` | muted text, foreground on hover |
| A menu in a toolbar (period, year, view) | `button::trigger` | a secondary button, chevron after the label |
| A toggle among options | `ui::segmented` + `ui::segment` | soft pill track, the chosen one raised |
| A filter toggle | `ui::chip` | 1.5 rem pill, chosen = soft fill |
| An applied, removable filter | `ui::filter_chip` | 1.5 rem soft pill with an X |
| On/off | `ui::switch` | 2.125 × 1.25 rem track with a 0.125 rem thumb inset |

- **Shape.** Every button is a pill (`radius` is half the height); a square icon button is a
  circle. Form fields (inputs, and select fields inside forms) keep rounded-rectangle corners, so a
  field never looks like an action.
- **Sizes.** `Sm` 2 rem everywhere, dialog footers included; `Xs` 1.75 rem inside rows, cards and
  tables; `Lg` 2.5 rem for Welcome choices and the main setup action. Icon buttons are 2 or 1.75 rem.
- **Colour.** State colour (amber, emerald, red, the network tints) goes on an icon or a `tag`,
  never on a button's fill or border. No shadows on buttons.
- **Busy.** A pending action uses `button_busy` (spinner in place of the leading glyph), never a
  hand-placed spinner.
- **Build through the shared functions.** An area may keep a thin wrapper for its own defaults,
  but not one that restyles; a pressable that draws its own fill, border or radius needs a reason
  in its doc comment (the composer's Send/Stop, graph canvases, cards that are choices).

Decided with the owner on 2026-12-05: one primary per surface; soft secondary over a hairline
border; pills over 0.5 or 0.75 rem corners; soft red; two sizes plus the first-run size; toolbar
menus as buttons with a chevron (the report period keeps its custom tax-year ranges in the menu);
dialogs and dropdowns follow the same rules.

## Inventory (2026-12-05)

Counted per call site (a loop counts once) across `src/`:

| Kind | Sites | Through the shared button |
| --- | --- | --- |
| Text buttons | ~540 | ~90 %, through ~25 duplicate wrappers |
| Icon buttons | ~180 | ~60 % |
| Chips, tabs, segments, toggles | ~140 | almost none: 7 segment looks, 4 chip looks, 3 tab sets |
| Text links | ~110 | none: 6+ styles (underlined, arrow, accent, dotted, "→", no cue) |

### What stood out

1. Several filled primaries on one surface: the Imports list (one per source card), Review (one
   per card), Source of funds trace (up to five), Chain analysis acquire and datasets (three each),
   a primary "Pair" on every suggestion row, primary fill as the selected state of year grids and
   toggles.
2. Eight or more rounded-full pills with their own fills: the assistant's approve pill (foreground
   fill, no hover), the orange Stop button, chart "Reset zoom", count pills, the amber basis-gap
   pill, assistant chips.
3. Hard-coded tints on controls: blue filter chips, red "Clear all", amber notice and inbox
   buttons, emerald choice cards, the network and notification buttons, "Filters" with a primary
   border.
4. Off-scale sizes: 1, 1.25, 1.5, 1.625 and 1.875 rem buttons next to the official 1.75, 2, 2.25
   and 2.5; dialog footers at 2 rem in some dialogs, 2.25 rem in others; small buttons patched to
   2.25 at the call site.
5. The busy state rebuilt about seven times, with the spinner before or after the label.
6. Six own `select_trigger` copies with a form-field look (input border and fill, 0.375 rem
   corners, a 50 % chevron at the far end) used as toolbar menus.

### Duplicate wrappers to fold into the shared button

`custody::kit::{btn, btn35, btn_xs, btn_md, btn_busy, icon_btn}`,
`review::kit::{btn, btn_md, btn_busy, link, link_named}`, `unlink::common::{md_btn,
destructive_btn}`, `form::md_busy`, `review::dialogs::busy_md`,
`txdetail::widgets::{small_button, icon_btn, ui_switch}`, `settings::controls::{btn, btn_lg}`
with its own `Btn` enum, `wallets::detail::ui::btn`, `wallets::add::btcpay::form::button` (its
`Secondary` drew as Outline, so selections did not show), `wallets::add::picker::button`,
`onboarding::fields::{button, button_lg}`, `provenance::chain::kit::{btn, btn_destructive}`,
`provenance::sof::kit::button`, `reports::ledger::common::action`, `ui::button_xs_outline`,
`wallets::detail::ui::destructive_button`.

### Own controls that stay special

The composer's round Send/Stop (no orange, no shadow), the sidebar navigation rows, menu rows,
choice and radio cards, steppers, the graph canvases' controls, table sort headers, closable
editor tabs in the detail panel and the assistant tab bar, and the update pill. They follow the
colour and size rules even where their shape is their own.
