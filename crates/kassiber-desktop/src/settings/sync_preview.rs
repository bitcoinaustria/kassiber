//! Tooling-only design study. No live book reads, transfer or merge actions.
use super::{controls::boxed, *};
use rune::{Color, LineCap, Shape, canvas};

const DEVICES: [&str; 3] = ["Alice Mac", "Bob Thinkpad", "Max Server"];
// Newest first. Bob and Alice both changed the label after the same snapshot.
const HISTORY: [(usize, &str, &str, &str); 5] = [
    (0, "14:32", "receipt", "9bf3a8"),
    (1, "14:08", "label", "c27d16"),
    (0, "13:54", "label", "01da42"),
    (2, "12:15", "common", "35f2c0"),
    (0, "09:16", "import", "d975e1"),
];
fn copy(key: &str) -> String {
    t(&format!("settings:syncPreview.{key}"))
}
fn color(tk: &Tk, device: usize) -> Color {
    [tk.sky.text, tk.warn.text, tk.muted_fg][device]
}
fn choose(i: usize) -> impl Fn(&mut App) {
    move |a| {
        if let Some(current) = &mut a.settings.preview_revision {
            *current = i
        }
    }
}
fn heading(tk: &Tk, label: &str) -> El {
    text(copy(label))
        .font(tk.tsm(600.))
        .color(tk.fg)
        .role("heading")
        .level(3)
}
fn device(tk: &Tk, d: usize, compact: bool) -> El {
    let latest = [0, 1, 3][d];
    let detail = format!(
        "{} · {}",
        copy(["local", "changed", "base"][d]),
        HISTORY[latest].1
    );
    let mut tile = row()
        .key(format!("history-device-{d}"))
        .center_y()
        .gap(tk.r(0.7))
        .padding(tk.r(0.9))
        .role("button")
        .label(format!("{} · {detail}", DEVICES[d]))
        .focusable(true)
        .on_press(choose(latest));
    if compact {
        tile = tile.w_full()
    } else {
        tile = tile.w(0.).grow(1.)
    }
    let ink = color(tk, d);
    tile.child(
        row()
            .size(tk.r(2.2), tk.r(2.2))
            .center_y()
            .justify_center()
            .radius(tk.r(0.55))
            .fill(ink.alpha(0.11))
            .child(ic([&I::LAPTOP, &I::LAPTOP, &I::SERVER][d], tk.r(1.16), ink)),
    )
    .child(
        col()
            .gap(tk.r(0.1))
            .child(text(DEVICES[d]).font(tk.tsm(600.)).color(tk.fg))
            .child(text(detail).font(tk.txs(400.)).color(tk.muted_fg)),
    )
}

// One continuous graph beside the rows. Branch order identifies ancestry,
// while the times on the right describe the local device clocks.
fn graph(tk: &Tk, selected: usize, h: f32) -> El {
    let x = tk.r(1.35);
    let branch = x + tk.r(1.25);
    let y = |i: usize| (i as f32 + 0.5) * h;
    let fork: Vec<_> = (0..=32)
        .map(|i| {
            let p = i as f32 / 32.;
            [
                branch - (branch - x) * p * p * (3. - 2. * p),
                y(2) + h * (0.14 + 0.86 * p),
            ]
        })
        .collect();
    let line = Shape::new()
        .line(
            [x, y(0)],
            [x, y(3)],
            2.,
            LineCap::Round,
            color(tk, 0).alpha(0.8),
        )
        .line(
            [x, y(3)],
            [x, y(4)],
            2.,
            LineCap::Round,
            tk.muted_fg.alpha(0.6),
        )
        .line(
            [branch, y(1)],
            [branch, y(2) + h * 0.14],
            2.,
            LineCap::Round,
            color(tk, 1),
        )
        .stroke_with(fork, false, 2., LineCap::Round, color(tk, 1));
    let mut layer = el()
        .absolute(0., 0.)
        .size(tk.r(3.5), h * 5.)
        .inert()
        .a11y_hidden()
        .child(canvas(line).absolute(0., 0.).size(tk.r(3.5), h * 5.));
    for (i, (d, ..)) in HISTORY.iter().enumerate() {
        let ink = color(tk, *d);
        let cx = if i == 1 { branch } else { x };
        let r = tk.r(if selected == i { 0.42 } else { 0.315 });
        if selected == i {
            layer = layer.child(
                el().absolute(cx - r * 1.8, y(i) - r * 1.8)
                    .size(r * 3.6, r * 3.6)
                    .radius(2. * r)
                    .fill(ink.alpha(0.18)),
            );
        }
        layer = layer.child(
            el().absolute(cx - r, y(i) - r)
                .size(r * 2., r * 2.)
                .radius(r)
                .fill(if i == selected { ink } else { tk.background })
                .border(2., ink),
        );
    }
    layer
}
fn history(tk: &Tk, selected: usize) -> El {
    let h = tk.r(4.35);
    let mut list = col()
        .w_full()
        .radius(tk.r(0.5))
        .border(1., tk.border)
        .border_layout()
        .clip_rounded(tk.r(0.5));
    for (i, (d, time, event, id)) in HISTORY.iter().copied().enumerate() {
        let label = copy(event);
        let mut item = row()
            .w_full()
            .h(h)
            .center_y()
            .pl(tk.r(3.65))
            .pr(tk.r(0.9))
            .gap(tk.r(0.5))
            .key(format!("sync-revision-{i}"))
            .role("button")
            .focusable(true)
            .label(format!("{} · {label} · {time} · {id}", DEVICES[d]))
            .on_press(choose(i));
        if i == selected {
            item = item.fill(tk.row_active)
        }
        let detail = col()
            .grow(1.)
            .gap(tk.r(0.16))
            .child(text(label).font(tk.tsm(500.)).color(tk.fg))
            .child(text(DEVICES[d]).font(tk.txs(500.)).color(color(tk, d)));
        list = list.child(
            item.child(detail)
                .child(
                    col()
                        .gap(tk.r(0.16))
                        .child(text(time).font(tk.txs(500.).mono()).color(tk.fg))
                        .child(text(id).font(tk.txs(400.).mono()).color(tk.muted_fg)),
                )
                .child(ic(&I::CHEVRON_RIGHT, tk.r(0.88), tk.muted_fg)),
        );
    }
    list.child(graph(tk, selected, h))
}
fn value(tk: &Tk, caption: &str, body: &str, ink: Color) -> El {
    col()
        .w_full()
        .px(tk.r(1.))
        .py(tk.r(0.8))
        .gap(tk.r(0.18))
        .child(text(caption).font(tk.txs(500.)).color(ink).wrap())
        .child(text(body).font(tk.tsm(500.)).color(tk.fg).wrap())
}
fn inspect(tk: &Tk, i: usize) -> El {
    let (d, time, key, id) = HISTORY[i];
    let conflict = matches!(i, 1 | 2);
    let (icon, title, sub, ink) = if conflict {
        (&I::GIT_BRANCH, copy("conflict"), copy("tx"), tk.warn.text)
    } else {
        (
            [
                &I::PAPERCLIP,
                &I::TAG,
                &I::TAG,
                &I::SERVER,
                &I::ARROW_DOWN_LEFT,
            ][i],
            copy(key),
            format!("{} · {time} · {id}", DEVICES[d]),
            color(tk, d),
        )
    };
    let mut lines = vec![
        row()
            .w_full()
            .padding(tk.r(1.))
            .center_y()
            .gap(tk.r(0.7))
            .child(ic(icon, tk.r(1.25), ink))
            .child(
                col()
                    .gap(tk.r(0.25))
                    .child(text(title).font(tk.tbase(600.)).color(tk.fg))
                    .child(text(sub).font(tk.txs(400.)).color(tk.muted_fg).wrap()),
            ),
    ];
    if conflict {
        for (index, label) in [(3, "original"), (2, "alice"), (1, "bob")] {
            let (author, stamp, ..) = HISTORY[index];
            let caption = format!("{} · {stamp}", DEVICES[author]);
            let entry = value(tk, &caption, &copy(label), color(tk, author));
            lines.push(if index == i {
                entry.fill(color(tk, author).alpha(0.06))
            } else {
                entry
            });
        }
    } else {
        let tx = copy("tx");
        let original = copy("original");
        let fields = match i {
            0 => [
                ("file", "RE-1042.pdf"),
                ("txTitle", tx.as_str()),
                ("previous", "01da42"),
            ],
            3 => [
                ("previous", "d975e1"),
                ("txTitle", tx.as_str()),
                ("originalTitle", original.as_str()),
            ],
            _ => [("book", "Treasury"), ("incoming", "2"), ("outgoing", "1")],
        };
        for (name, body) in fields {
            lines.push(value(tk, &copy(name), body, tk.muted_fg));
        }
    }
    boxed(tk, lines)
}
pub(super) fn view(a: &App, tk: &Tk, selected: usize) -> El {
    let width = super::layout(a, tk).width;
    let compact = width < tk.r(37.);
    let split = width >= tk.r(48.);
    let mut tiles = if compact { col() } else { row() };
    for d in 0..3 {
        if d > 0 && !compact {
            tiles = tiles.child(el().w(1.).h(tk.r(2.35)).fill(tk.border));
        }
        tiles = tiles.child(device(tk, d, compact));
    }
    if !compact {
        tiles = tiles.center_y();
    }
    let history = col()
        .gap(tk.r(0.6))
        .child(heading(tk, "history"))
        .child(history(tk, selected));
    let info = col()
        .gap(tk.r(0.6))
        .child(heading(tk, "detail"))
        .child(inspect(tk, selected));
    let panels = if split {
        row()
            .w_full()
            .gap(tk.r(1.))
            .child(history.w(0.).grow(1.15))
            .child(info.w(0.).grow(1.))
    } else {
        col()
            .w_full()
            .gap(tk.r(1.))
            .child(history.w_full())
            .child(info.w_full())
    };
    col()
        .w_full()
        .gap(tk.r(1.2))
        .child(
            col()
                .gap(tk.r(0.65))
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(tk.r(0.5))
                        .child(ic(&I::BOOK_OPEN, tk.r(1.08), tk.muted_fg))
                        .child(
                            text("Bitcoin Austria")
                                .font(tk.tbase(600.))
                                .color(tk.fg)
                                .grow(1.),
                        )
                        .child(
                            row()
                                .center_y()
                                .gap(tk.r(0.35))
                                .px(tk.r(0.55))
                                .py(tk.r(0.24))
                                .radius(tk.r(1.))
                                .fill(tk.warn.bg)
                                .child(ic(&I::GIT_BRANCH, tk.r(0.82), tk.warn.text))
                                .child(text(copy("open")).font(tk.txs(500.)).color(tk.warn.text)),
                        ),
                )
                .child(boxed(tk, vec![tiles.w_full()])),
        )
        .child(panels)
        .child(
            text(copy(if matches!(selected, 1 | 2) {
                "why"
            } else {
                "note"
            }))
            .font(tk.tsm(400.))
            .color(tk.muted_fg)
            .wrap(),
        )
}
