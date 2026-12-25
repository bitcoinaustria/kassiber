---
name: kassiber-desktop-design
description: Use when adding or changing any screen, dialog, card, spacing or type in crates/kassiber-desktop, or when asked for a UI review or polish pass. Gives the design rules to read first and the render-and-look check to run before calling the screen done.
---

# Desktop design

1. Read [docs/design.md](../../crates/kassiber-desktop/docs/design.md) and
   [docs/buttons.md](../../crates/kassiber-desktop/docs/buttons.md).
2. Render two sibling pages first and reuse their parts (`ui::surface`, `stat::row_of`, `card_head`,
   `ui::table`, `ui::button`). Fewer elements, not bigger ones.
3. Make the change. Keep every size on the scale in `src/theme.rs`.
4. Render the result and look at the picture yourself. Fix what is off and render again.

## Render

Work on a disposable copy of the demo book, never the real one. Prepare it as in the
[desktop README](../../crates/kassiber-desktop/README.md#run-it), then:

```bash
export KASSIBER_NO_EGRESS=1 KASSIBER_DESKTOP_PREFS_TOOLING=1 HOME=<scratch home>
bin=<target>/release/kassiber-desktop
$bin --data-root <copy> --snap out.png --size 1440x900 --lang en --app-theme dark \
  --scene route --route /reports
```

- `--scene route --route <path>` opens a page; an unknown `--scene` name prints all named states.
- The preferences file needs `"launchBook"` set, or every scene draws Welcome.
- A route that is locked or unknown falls back to Overview: compare the pictures.
- Run one render at a time per book copy, and reset the preferences file between runs.
- Sizes: 1440x900, 2560x1440, 1024x768. Also `--app-theme light`, `--lang de` and
  `--app-scale 1.2`.

Then go through the list in [design.md](../../crates/kassiber-desktop/docs/design.md#before-calling-a-screen-done),
and run `cargo test --release spacing_stays_on_the_scale` in the desktop crate.
