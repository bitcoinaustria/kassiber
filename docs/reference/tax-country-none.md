# No tax residence (`none`): tax country specification

**Status:** in the registry since 2026-12-11. Not a country: a book for
someone with no tax residence anywhere, so no capital gains are taxed. No
country's law applies, so there is nothing for a tax professional to review
and the entry is not a preview. Nothing here is tax advice: whether a person
really has no tax residence is a question of every country they live in,
work in or hold citizenship of, which Kassiber does not answer.

## Registry entry

| Field | Value | Why |
| --- | --- | --- |
| `iso` | none | not a country |
| `rules` | `NoTax` | |
| `fiat` | the profile's | no country fixes it |
| `long_term` | `Never` | no capital gains tax, so no holding period decides anything (the desktop shows no holding countdown) |
| `methods` | FIFO, HIFO, LIFO, LOFO, MOVING_AVERAGE; FIFO | as `generic`: the method changes only the informational gains |
| `pool_scopes` | global (default), wallet | as `generic` |
| `timezone`, `tax_year_start` | UTC, 01-01, locked | a book may choose another zone; the year stays the calendar year, which the engine's rules country keeps |
| `engine` | generic rules | fee units as basis, swaps at their own values, gifts quarantined |
| `income_categories` | RP2's earn types | received coins still get their value as cost basis, for a later residence |
| `report_generators` | `open_positions` | the only generator the country lists; the list is descriptive, so `reports capital-gains` and `reports summary` still run |

Disposals are still computed, so a book that later moves to a residence
with a capital gains tax keeps its lots and cost basis. Those gains are
informational: nothing in this book is taxable. `reports capital-gains`
lists them, and the summary's method section says no capital gains tax
applies. The exit-tax estimate (`reports exit-tax`, its exports and the
desktop's Exit tax screen) is refused: a book without a tax residence has no
exit tax, and its lots would otherwise read as taxable gains.

An older build that does not know `none` refuses a workspace holding such a
book, as it would any newer country; switch the book's country with a build
that knows it before going back to an older one.
