//! Every arrow is a specific UTXO. Keep the amount on that row, so a change
//! between two rows never looks like a fee or a continuous value transfer.
use super::*;

pub(super) fn list(app: &App, tk: &Tk, path: &Path, width: f32) -> El {
    let chain = &app.provenance.chain;
    let Some(result) = &chain.result else {
        return el();
    };
    let hidden = app.prefs.hide_sensitive();
    let [a, b] = path.focus(&chain.trail);
    let visible = a.min(b)..=a.max(b);
    let compact = width < tk.r(36.);
    let mut list = col()
        .w_full()
        .key("trail-outputs")
        .gap(tk.r(0.125))
        .pt(tk.r(0.75))
        .border_sides([1., 0., 0., 0.], tk.border)
        .child(
            text(label("outputsTitle"))
                .font(tk.txs(500.))
                .color(tk.muted_fg)
                .role("heading")
                .level(3)
                .wrap()
                .w_full()
                .mb(tk.r(0.25)),
        );
    for i in visible.clone() {
        let next = path.next(i);
        if !visible.contains(&next) {
            continue;
        }
        let Some(step) = path.step(i) else { continue };
        let Some(node) = result.node(&step.out) else {
            continue;
        };
        let id = if hidden {
            result.private_ref(&step.out)
        } else {
            reference(node.identity())
        };
        let route = format!("{} → {}", path.name(i), path.name(next));
        let spoke = row()
            .min_w(0.)
            .center_y()
            .gap(tk.r(0.5))
            .child(
                el().size(tk.r(0.5), tk.r(0.5))
                    .radius(tk.r(0.25))
                    .fill(ink(tk, i, path.end()))
                    .a11y_hidden(),
            )
            .child(
                text(route.clone())
                    .font(tk.tsm(500.))
                    .color(tk.fg)
                    .wrap()
                    .min_w(0.),
            );
        let mut line = if compact {
            col().gap(tk.r(0.25)).child(spoke)
        } else {
            row().center_y().gap(tk.r(1.)).child(spoke.w(0.).grow(1.))
        };
        let mut values = row()
            .center_y()
            .gap(tk.r(0.75))
            .flex_wrap()
            .min_w(0.)
            .child(
                text(id.clone())
                    .font(tk.txs(400.).mono())
                    .color(tk.muted_fg)
                    .wrap_anywhere(),
            );
        let mut accessible = format!("{route} · {id}");
        if !hidden {
            let amount = node.display_amount(false);
            accessible.push_str(&format!(" · {amount}"));
            let value = text(amount)
                .font(tk.tsm(500.).features("'tnum' 1"))
                .color(tk.fg)
                .align(rune::Align::End)
                .wrap_anywhere();
            values = values.child(if compact { value } else { value.w(tk.r(11.)) });
        }
        line = line.child(values);
        let selected = chain
            .sel
            .as_ref()
            .is_some_and(|s| !s.edge && s.id == step.out);
        list = list.child(
            row()
                .key(format!("trail-output-{i}"))
                .w_full()
                .center_y()
                .gap(tk.r(0.625))
                .padding(tk.r(0.625))
                .radius(tk.r(0.5))
                .role("button")
                .label(accessible)
                .checked(selected)
                .focusable(true)
                .cursor(rune::Cursor::Pointer)
                .fill(if selected {
                    tk.muted
                } else {
                    Color::TRANSPARENT
                })
                .hover(tk.muted.alpha(0.7))
                .focus_highlight(tk.muted)
                .child(line.w(0.).grow(1.).min_w(0.))
                .child(ui::ic(&I::CHEVRON_RIGHT, tk.r(0.875), tk.muted_fg).a11y_hidden())
                .on_press(move |a: &mut App| choose_step(a, i)),
        );
    }
    list
}
