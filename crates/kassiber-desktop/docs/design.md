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
- Dialogs have a 1 rem corner, inner boxes 0.5, fields 0.375.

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

## Before calling a screen done

Render it and look, at 1440x900, 2560x1440 and 1024x768, dark and light, English and German
([the skill](../../../skills/kassiber-desktop-design/SKILL.md) has the commands):

1. Do left and right edges line up down the page, titles included?
2. Do neighbouring cards share top, bottom, header line and figure size?
3. Is there one primary button, and does the eye land on the main figure first?
4. Does anything touch, clip or wrap badly?
5. Does it look like the page next to it? Open two sibling pages and compare.
