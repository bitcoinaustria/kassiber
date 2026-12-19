//! Multisig policy. Preview a drag without resizing the roster under the pointer.
use super::*;
use rune::{Cursor, el, text};
use rune_kit::headless::{RangeHandle, RangeSlider};

fn change(s: &mut Setup, handle: RangeHandle, value: usize, done: bool) {
    let n = s.slots.len();
    let max = s.script.max_signers();
    if n < 2 || max < n || s.pending_change.is_some() {
        return;
    }
    let (required, total) = match handle {
        RangeHandle::Low => (value.clamp(1, n), n),
        RangeHandle::High => (s.k, value.clamp(s.k.max(2), max)),
    };
    s.quorum_preview = (!done).then_some((required, total));
    if done {
        if total != n {
            s.request_change(PolicyChange::Count(total));
        } else {
            s.k = required;
        }
    }
}

pub(super) fn control(tk: &Tk, s: &Setup, cx: &rune::Cx<App>) -> El {
    let (k, n) = s.quorum_preview.unwrap_or((s.k, s.slots.len()));
    let max = s.quorum_extent.max(9).min(s.script.max_signers());
    let label = t("connections:pro.quorumLabel");
    let total = t("connections:pro.total");
    let value = tr(
        "connections:pro.quorumValue",
        &[("k", &k.to_string()), ("n", &n.to_string())],
    );
    let h = tk.r(2.25);
    let w = cx
        .layout_size("pro-quorum")
        .map_or(tk.r(20.), |size| size[0])
        .max(tk.r(2.));
    let inset = tk.r(0.875);
    let y = tk.r(0.48);
    let step = (w - inset * 2.) / (max - 1) as f32;
    let x = |v: usize| inset + (v - 1) as f32 * step;
    let mid = (x(k) + x(n)) / 2.;
    let rail = |from: f32, to: f32, color| {
        el().absolute(from, y - 1.)
            .size(to - from, 2.)
            .radius(1.)
            .fill(color)
            .inert()
    };
    let mut track = el()
        .w_full()
        .h(h)
        .child(rail(x(1), x(max), tk.fg.alpha(0.18)))
        .child(rail(x(k), x(n), tk.chart_btc));
    for v in 1..=max {
        let active = v == k || v == n;
        track = track.child(
            el().key(format!("pro-tick-{v}"))
                .absolute(x(v) - 0.5, tk.r(1.0))
                .size(1., tk.r(0.2))
                .fill(tk.muted_fg.alpha(0.65))
                .inert(),
        );
        if step >= tk.r(1.25) || v == 1 || v == max || (v % 5 == 0 && max - v > 1) {
            track = track.child(
                row()
                    .key(format!("pro-tick-label-{v}"))
                    .absolute(x(v) - inset, tk.r(1.25))
                    .w(2. * inset)
                    .center()
                    .inert()
                    .a11y_hidden()
                    .child(
                        text(v.to_string())
                            .font(tk.txs(if active { 600. } else { 400. }))
                            .color(if active { tk.fg } else { tk.muted_fg }),
                    ),
            );
        }
    }
    // Split the rail at the midpoint. Even for N-of-N each half remains
    // independently draggable and keyboard focus follows the same handle.
    let offset = if k == n { tk.r(0.48) } else { 0. };
    for (key, center) in [
        ("pro-required-dot", x(k) - offset),
        ("pro-total-dot", x(n) + offset),
    ] {
        let radius = tk.r(0.43);
        track = track.child(
            el().key(key)
                .absolute(center - radius, y - radius)
                .size(2. * radius, 2. * radius)
                .radius(radius)
                .fill(tk.card)
                .border(tk.r(0.16), tk.chart_btc)
                .inert()
                .a11y_hidden(),
        );
    }
    let area = |key: &'static str, left, width| {
        el().key(key)
            .absolute(left, 0.)
            .size(width, h)
            .cursor(Cursor::ResizeColumn)
    };
    let (track, low, high) = RangeSlider::new("pro-quorum", k as f32, n as f32)
        .range(1.0..=max as f32)
        .step(1.)
        .knob_size(inset * 2.)
        .fallback_width(w)
        .label(label.clone())
        .low_label(label)
        .high_label(total.clone())
        .low_value_text(value)
        .high_value_text(n.to_string())
        .container(track)
        .low_handle(area("pro-required", 0., mid))
        .high_handle(area("pro-total", mid, w - mid))
        .on_change_tx(|a: &mut App, handle, value, done, tx| {
            change(&mut a.wallets.pro, handle, value as usize, done);
            tx.instant();
        })
        .on_cancel_tx(|a: &mut App, tx| {
            a.wallets.pro.quorum_preview = None;
            tx.instant();
        })
        .build_parts();
    // A one-of-N wallet still needs at least two signers in multisig mode.
    let high = high.range_value(n as f64, k.max(2) as f64, max as f64);
    col()
        .key("pro-count")
        .w_full()
        .gap(tk.r(0.75))
        .child(policy_row(
            tk,
            caption(tk, &total),
            track.child(low).child(high),
        ))
        .child(policy_row(
            tk,
            caption(tk, &t("connections:pro.quorumRatio")),
            row().center_y().h(h).child(
                text(format!("{k} / {n}"))
                    .key("pro-quorum-value")
                    .font(tk.tsm(500.).features("'tnum' 1"))
                    .color(tk.fg),
            ),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_previews_until_release_and_both_handles_work_at_equal_counts() {
        let size = (620., 120.);
        let spec = rune::AppSpec::new(
            "quorum",
            size,
            crate::app::tests::quiet_app,
            |a: &App, cx: &mut rune::Cx<App>| control(&a.tk(), &a.wallets.pro, cx),
        );
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.update(|a, _| {
            let s = &mut a.wallets.pro;
            s.resize(3);
            s.k = 2;
        });
        let frame = |rt: &mut rune::Runtime<App>| {
            rt.frame(1. / 60.);
            rt.settle_all();
            rt.frame(1. / 60.);
        };
        frame(&mut rt);
        let point = |rt: &rune::Runtime<App>, key: &str| {
            let [x, y, w, h] = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap()
                .rect;
            (x + w / 2., y + h / 2.)
        };
        let low = "pro-required-dot";
        let high = "pro-total-dot";
        let step = point(&rt, high).0 - point(&rt, low).0;
        let drag = |rt: &mut rune::Runtime<App>, key, steps: f32, cancel: bool| {
            let (x, y) = point(rt, key);
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_move(x + step * steps, y);
            frame(rt);
            let preview = rt.state.wallets.pro.quorum_preview;
            if cancel {
                rt.cancel_pointer();
            } else {
                rt.pointer_up(x + step * steps, y);
            }
            frame(rt);
            assert!(rt.state.wallets.pro.quorum_preview.is_none());
            preview
        };
        assert_eq!(drag(&mut rt, high, 2., true), Some((2, 5)));
        assert_eq!(rt.state.wallets.pro.slots.len(), 3);
        assert_eq!(drag(&mut rt, high, 6., true), Some((2, 9)));
        assert!(rt.find("pro-tick-label-10").is_none());
        assert_eq!(drag(&mut rt, low, 1., false), Some((3, 3)));
        assert_eq!(rt.state.wallets.pro.k, 3);
        assert!(point(&rt, low).0 < point(&rt, high).0);
        assert_eq!(drag(&mut rt, high, 2., false), Some((3, 5)));
        assert_eq!(rt.state.wallets.pro.slots.len(), 5);
        drag(&mut rt, low, 2., false);
        assert_eq!(rt.state.wallets.pro.k, 5);
        drag(&mut rt, low, -3., false);
        assert_eq!(rt.state.wallets.pro.k, 2);
        rt.update(|a, _| a.wallets.pro.slots[3].name = TextEdit::new("Backup"));
        assert_eq!(drag(&mut rt, high, -3., false), Some((2, 2)));
        let s = &rt.state.wallets.pro;
        assert!(matches!(s.pending_change, Some(PolicyChange::Count(2))));
        assert_eq!(s.slots.len(), 5);
        assert_eq!(s.slots[3].name.text, "Backup");
    }

    #[test]
    fn scale_extends_on_release_without_moving_the_ticks_on_the_way_back() {
        let mut s = Setup::default();
        s.resize(3);
        change(&mut s, RangeHandle::High, 9, false);
        assert!(s.quorum_extent <= 9);
        change(&mut s, RangeHandle::High, 9, true);
        assert_eq!(s.quorum_extent, 10);
        change(&mut s, RangeHandle::High, 10, true);
        assert_eq!(s.quorum_extent, 11);
        change(&mut s, RangeHandle::High, 3, true);
        assert_eq!(s.quorum_extent, 11);
        s.resize(1);
        s.resize(3);
        assert!(s.quorum_extent <= 9);
    }

    #[test]
    fn one_signature_keeps_multisig_and_total_respects_script_limit() {
        let mut s = Setup::default();
        s.resize(3);
        change(&mut s, RangeHandle::Low, 1, true);
        change(&mut s, RangeHandle::High, 1, true);
        assert_eq!((s.k, s.slots.len()), (1, 2));
        s.switch_script(Script::Sh);
        change(&mut s, RangeHandle::High, 16, true);
        assert_eq!(s.slots.len(), 15);
        change(&mut s, RangeHandle::Low, 16, true);
        change(&mut s, RangeHandle::High, 2, true);
        assert_eq!((s.k, s.slots.len()), (15, 15));
    }
}
