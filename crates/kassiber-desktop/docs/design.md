# Design

How the desktop looks, in one page. Buttons and selection controls have their own rules in
[buttons.md](buttons.md). The scales live in `src/theme.rs`; `src/checks.rs`
(`spacing_stays_on_the_scale`) fails on a value that leaves them.

The rules follow IBM Carbon (dense, figure-heavy pages) and Microsoft Fluent 2 (a desktop app on a
4 px ramp), and Apple's layout guidance for hierarchy and alignment. Kassiber keeps its own look:
nothing here imports another system's colours or components.

## Spacing

| Step (rem) | px | Use |
| --- | --- | --- |
| 0.125, 0.25, 0.375 | 2, 4, 6 | inside one item: a glyph and its text, a title and its detail line |
| 0.5, 0.625, 0.75 | 8, 10, 12 | between items: buttons, fields, rows; `card_gap` (0.75) between cards |
| 0.875, 1 | 14, 16 | card headers top and bottom; `card_pad` and `section_gap` (1) |
| 1.25, 1.5, 1.75, 2 | 20 to 32 | the page's outer margin (`page_pad`), empty states |

- Write every size as `tk.r(rem)`. A bare number ignores the app's zoom setting. Bare 1 to 3 is fine
  for hairlines and optical nudges.
- `gaps(row, column)` takes the row gap first, like CSS. A wrapping row of items wants a small row
  gap and a larger column gap.
- Closer means related. Space separates groups before a line does.

## Cards

- One card: `ui::surface` (or `ui::carded` for a row). One corner (`card_radius`), one soft
  lift, a hairline edge only in the light theme. Do not draw another.
- Everything in a card starts on `card_pad`: header, rows, table edge cells, footer. A pressable row
  whose hover fill needs room extends into the padding; its text stays on the edge.
- Cards side by side have the same height, and their headers the same height
  (`card_head`, `card_header`).
- No card inside a card. Use a rule or space.
- Dialogs have a 1 rem corner. Inner boxes and shared form fields use 0.5 rem.
  Use `txdetail::widgets::frame` for custom select triggers in forms to match
  text inputs in both themes.

## Type

| Style | Use |
| --- | --- |
| `frame::figure` at 1.75 rem | the one figure of a stat; the same size in neighbouring cards |
| `tbase(500)` | a card's title |
| `txs(600)`, muted | a tile's caption with its glyph |
| `tsm` | rows, values, controls |
| `txs(400)`, muted | the detail line under a value |

Numbers in columns are right-aligned with tabular figures. Arrows between names are `→`
(`route::arrows` for daemon text).

## Motion

The moves live in `src/ui/motion.rs`. Use one of those before writing another.

| Move | Where |
| --- | --- |
| `give` | anything pressable sinks a little while held |
| `lit`, `ui::segmented` | the highlight glides to the option just picked (nav, ranges, segments) |
| `glyph`, `check`, `ui::check_box` | an icon swaps for another; a check writes itself |
| `figure` | a main figure's digits roll to the new value |
| `trace`, `arrive` | a chart line draws itself for another range; its dots land as it passes |
| `outlast`, `late` | figures asked again stand while a quick answer is on its way; the skeleton only shows for a slow one |
| `rise`, `unfold`, `turned` | a toast, a section, a menu's chevron |

- Motion answers a press or shows what changed. A page that opens or fills in is simply there.
- An answer nobody pressed for lands at once, unless its read is in `FIGURES` (`src/app.rs`): then the
  figures on screen move to it. Add a page's read there when its figures should roll. When more
  than two book refreshes land within ten seconds, the rest land at once.
- A hidden amount is gone in the same frame. Nothing private fades out.
- Give the renderer a target and keep no per-frame state: an idle window draws no frames, and
  Reduce Motion works by itself.
- Keys are unique per window: derive a moving part's key from its owner's.
- In setup, let the underline and selection highlight carry the change. Use
  `Transition::none()` and `mount_whole()` when replacing forms so old fields
  disappear immediately. Use `motion::disclose` for options opened within a step.

## Before calling a screen done

Render it and look, at 1440x900, 2560x1440 and 1024x768, dark and light, English and German
([the skill](../../../skills/kassiber-desktop-design/SKILL.md) has the commands):

1. Do left and right edges line up down the page, titles included?
2. Do neighbouring cards share top, bottom, header line and figure size?
3. Is there one primary button, and does the eye land on the main figure first?
4. Does anything touch, clip or wrap badly?
5. Does it look like the page next to it? Open two sibling pages and compare.
