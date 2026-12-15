//! Electrum estimates and fee histogram are separate observations. A fee
//! band is a lower bound. Never infer a precise queue position or time from it.
use super::*;
use crate::ui::ic;

const BLOCK: u64 = 1_000_000;
const VISIBLE: usize = 6;
const MAX_AGE: f64 = 600.;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Band {
    floor: u64, // hundredths of a sat/vB
    volume: u64,
}

pub(super) struct Pool {
    total: u64,
    shown: u64,
    bands: Vec<Band>,
}

fn hundredths(v: &Value) -> Option<u64> {
    let n = v.as_number()?.to_string();
    let (whole, decimal) = n.split_once('.').unwrap_or((&n, ""));
    if whole.len() > 9 || decimal.len() > 2 || !decimal.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut digits = decimal.bytes().map(|b| u64::from(b - b'0'));
    Some(
        whole.parse::<u64>().ok()? * 100
            + 10 * digits.next().unwrap_or_default()
            + digits.next().unwrap_or_default(),
    )
}

impl Pool {
    pub(super) fn parse(answer: &Value) -> Option<Self> {
        let total = answer["vsize"].as_u64()?;
        let rows = answer["fee_histogram"].as_array()?;
        if rows.len() > 40 || total > 0 && rows.is_empty() {
            return None;
        }
        let mut bands = Vec::<Band>::with_capacity(rows.len());
        let mut shown = 0_u64;
        for r in rows {
            let floor = hundredths(&r["min_sat_per_vb"])?;
            let volume = r["vsize"].as_u64()?;
            if volume == 0 || bands.last().is_some_and(|last| last.floor < floor) {
                return None;
            }
            shown = shown.checked_add(volume)?;
            bands.push(Band { floor, volume });
        }
        (shown <= total).then_some(Self {
            total,
            shown,
            bands,
        })
    }

    /// Intersect fee bands with the first six 1 MvB windows. Never allocate
    /// based on the backend's reported size or fill unknown tails with zeroes.
    fn blocks(&self) -> Vec<Vec<Band>> {
        let mut blocks = Vec::new();
        let mut offset = 0;
        for &band in &self.bands {
            let mut left = band.volume;
            while left > 0 && offset < VISIBLE as u64 * BLOCK {
                if offset % BLOCK == 0 {
                    blocks.push(Vec::new());
                }
                let volume = left.min(BLOCK - offset % BLOCK);
                if let Some(b) = blocks.last_mut() {
                    b.push(Band { volume, ..band });
                }
                left -= volume;
                offset += volume;
            }
        }
        blocks
    }
}

fn mvb(volume: u64) -> String {
    if volume > 0 && volume < 10_000 {
        return format!("<{} MvB", crate::format::decimal_input("0.01"));
    }
    let n = volume / 10_000;
    format!(
        "{} MvB",
        crate::format::decimal_input(&format!("{}.{:02}", n / 100, n % 100))
    )
}
fn floor_label(n: u64) -> String {
    let value = format!("{}.{:02}", n / 100, n % 100);
    crate::format::decimal_input(value.trim_end_matches('0').trim_end_matches('.'))
}

fn duration(blocks: u64) -> String {
    if blocks < 6 {
        tr(
            "connections:forecast.minutes",
            &[("n", &(blocks * 10).to_string())],
        )
    } else {
        tr(
            "connections:forecast.hours",
            &[("n", &(blocks / 6).to_string())],
        )
    }
}
fn blocks(n: u64) -> String {
    tr(
        if n == 1 {
            "connections:draft.oneBlock"
        } else {
            "connections:draft.blocks"
        },
        &[("count", &n.to_string())],
    )
}

fn effective(r: &Value) -> Option<u64> {
    let sats = r["acceleration"]["total_fee_sat"]
        .as_u64()
        .or_else(|| r["fee_sat"].as_u64())?;
    let size = accelerate::total_size(r)?;
    sats.checked_mul(10)?.checked_div(size)
}

fn rate(a: &App, f: &Form) -> Option<u64> {
    if !f.payment.absolute {
        return intent::tenths(&f.payment.rate.text);
    }
    let (r, _) = quote::current(f, &a.wallets.detail.wallet)?.view.as_ref()?;
    effective(r)
}

fn best(targets: &[(u64, u64)], paid: u64) -> Option<u64> {
    targets
        .iter()
        .filter(|(_, r)| *r <= paid)
        .map(|(b, _)| *b)
        .min()
}

fn expires(a: &App, time: f64) -> bool {
    !(0. ..MAX_AGE).contains(&(a.clock - time))
}

/// Include the absolute-fee mode. When actual witness bytes are known, the
/// final effective rate supersedes the conservative unsigned size.
pub(in crate::wallets::detail::draft) fn forecast(
    a: &App,
    tk: &Tk,
    f: &Form,
    r: &Value,
) -> Option<El> {
    let e = &f.fees;
    if offline(a)
        || backend(a) != Some(e.server.as_str())
        || e.targets.is_empty()
        || expires(a, e.fetched_at)
    {
        return None;
    }
    let paid = if f.payment.absolute || r["vbytes"].is_u64() {
        effective(r)?
    } else {
        intent::tenths(&f.payment.rate.text)?
    };
    let label = if let Some(n) = best(&e.targets, paid) {
        format!("≈ {} · {}", duration(n), blocks(n))
    } else {
        t("connections:forecast.below")
    };
    Some(
        row()
            .key("wd-confirmation-time")
            .w_full()
            .gap(tk.r(0.42))
            .center_y()
            .flex_wrap()
            .help(t("connections:draft.estimateHelp"))
            .child(ic(&I::CLOCK, tk.r(1.), tk.muted_fg))
            .child(
                text(t("connections:forecast.expected"))
                    .font(tk.tsm(460.))
                    .color(tk.muted_fg),
            )
            .child(rune::el().grow(1.))
            .child(text(label).font(tk.tsm(560.)).color(tk.fg).wrap()),
    )
}

/// Render actual fee bands as filled slices of a 1 MvB block. The top
/// surface follows the fill level, so a partial block stays distinguishable.
fn block(tk: &Tk, bands: &[Band], selected: Option<u64>, width: f32) -> El {
    use rune::{Shape, canvas};
    let depth = width * 0.13;
    let face = width - depth;
    let height = width * 0.63;
    let mut shape = Shape::new();
    let mut y = height + depth;
    let side = |top: f32, bottom: f32| {
        vec![
            [face, top],
            [width, top - depth],
            [width, bottom - depth],
            [face, bottom],
        ]
    };
    let surface = |h: f32| vec![[0., h], [depth, h - depth], [width, h - depth], [face, h]];
    let front = |top: f32, bottom: f32| vec![[0., top], [face, top], [face, bottom], [0., bottom]];
    let mut cap = tk.muted_fg;
    let mut brightness = 0.25;
    for b in bands {
        let c = if selected.is_some_and(|n| b.floor > n * 10) {
            tk.chart_btc
        } else if selected.is_some() {
            tk.good.solid
        } else {
            tk.sky.solid
        };
        let alpha = (0.44 + 0.12 * (1. + b.floor as f32 / 100.).ln()).min(0.9);
        let top = (y - height * b.volume as f32 / BLOCK as f32).max(depth);
        shape = shape
            .fill(front(top, y), c.alpha(alpha))
            .fill(side(top, y), c.alpha(alpha * 0.63));
        y = top;
        cap = c;
        brightness = alpha;
    }
    shape = shape.fill(surface(y), cap.alpha((brightness + 0.17).min(1.)));
    if y > depth + 1. {
        shape = shape
            .fill(front(depth, y), tk.muted_fg.alpha(0.1))
            .fill(side(depth, y), tk.muted_fg.alpha(0.06))
            .fill(surface(depth), tk.muted_fg.alpha(0.13));
    }
    canvas(shape)
        .size(width, height + depth)
        .a11y_hidden()
        .inert()
}

fn projection(tk: &Tk, pool: &Pool, selected: Option<u64>, width: f32) -> El {
    let mut strip = row().key("wd-mempool-blocks").w_full().gap(tk.r(0.36));
    let blocks = pool.blocks();
    let w = (width / VISIBLE as f32 - tk.r(0.65)).clamp(tk.r(1.9), tk.r(5.15));
    // Mark only the first matching histogram band, not a confirmation target.
    let matched = selected.and_then(|rate| {
        blocks
            .iter()
            .position(|b| b.iter().any(|band| band.floor <= rate.saturating_mul(10)))
    });
    for (i, bands) in blocks.iter().enumerate() {
        let highlighted = matched == Some(i);
        let filled = bands.iter().map(|b| b.volume).sum::<u64>();
        let min = bands.last().map_or(0, |b| b.floor);
        let body = block(tk, bands, selected, w);
        let label = tr(
            "connections:forecast.block",
            &[
                ("n", &(i + 1).to_string()),
                ("fee", &floor_label(min)),
                ("size", &mvb(filled)),
            ],
        );
        let partial = filled < BLOCK && pool.shown < pool.total;
        let floor = if partial {
            "…".to_owned()
        } else {
            format!("≥ {}", floor_label(min))
        };
        let mut tile = col()
            .key(format!("wd-mempool-{i}"))
            .w(0.)
            .grow(1.)
            .min_w(0.)
            .gap(tk.r(0.23))
            .center_y()
            .role("img")
            .label(label.clone())
            .help(label)
            .child(
                row()
                    .center()
                    .gap(tk.r(0.18))
                    .children(highlighted.then(|| ic(&I::ARROW_DOWN, tk.r(0.9), tk.good.text)))
                    .child(text(format!("+{}", i + 1)).font(tk.txs(600.).mono()).color(
                        if highlighted {
                            tk.good.text
                        } else {
                            tk.muted_fg
                        },
                    )),
            )
            .child(body)
            .child(
                text(floor)
                    .font(tk.txs(570.).mono())
                    .color(if highlighted { tk.good.text } else { tk.fg })
                    .truncate()
                    .shrink(),
            );
        if blocks.len() < VISIBLE {
            tile = tile.max_w(tk.r(5.2));
        }
        strip = strip.child(tile);
    }
    let title = format!(
        "{} · {}",
        t("connections:forecast.mempool"),
        mvb(pool.total)
    );
    let mut view = col()
        .w_full()
        .gap(tk.r(0.43))
        .help(t("connections:forecast.poolHelp"))
        .child(
            row()
                .w_full()
                .flex_wrap()
                .gap(tk.r(0.4))
                .center_y()
                .child(text(title).font(tk.txs(570.)).color(tk.fg))
                .child(rune::el().grow(1.))
                .child(
                    text(t("connections:forecast.floor"))
                        .font(tk.txs(430.))
                        .color(tk.muted_fg),
                ),
        );
    if !blocks.is_empty() {
        view = view.child(strip);
    }
    let mut legend = row().w_full().center_y().flex_wrap().gap(tk.r(0.5));
    if selected.is_some() && !blocks.is_empty() {
        for (color, key) in [
            (tk.chart_btc, "connections:forecast.above"),
            (tk.good.solid, "connections:forecast.rest"),
        ] {
            legend = legend.child(
                row()
                    .gap(tk.r(0.28))
                    .center_y()
                    .child(
                        rune::el()
                            .size(tk.r(0.48), tk.r(0.48))
                            .radius(tk.r(0.12))
                            .fill(color),
                    )
                    .child(text(t(key)).font(tk.txs(430.)).color(tk.muted_fg)),
            );
        }
    }
    if pool.shown < pool.total || pool.shown > VISIBLE as u64 * BLOCK {
        let shown = pool.shown.min(VISIBLE as u64 * BLOCK);
        legend = legend.child(rune::el().grow(1.)).child(
            text(tr("connections:forecast.partial", &[("size", &mvb(shown))]))
                .font(tk.txs(420.))
                .color(tk.muted_fg),
        );
    }
    view.child(legend)
}

fn choices(tk: &Tk, e: &Estimates, selected: Option<u64>, serial: u64) -> El {
    let mut group = row()
        .key("wd-estimates")
        .w_full()
        .flex_wrap()
        .gap(tk.r(0.33));
    let highlighted = selected.and_then(|n| best(&e.targets, n));
    for &(target, offer) in &e.targets {
        let active = Some(target) == highlighted;
        let fee = intent::localized_rate(offer);
        let time = duration(target);
        let title = format!("{} · ≈ {time} · {fee} sat/vB", blocks(target));
        let name = e.server.clone();
        let request = e.request;
        group = group.child(
            col()
                .key(format!("wd-target-{target}"))
                .w(tk.r(3.75))
                .grow(1.)
                .center_y()
                .role("button")
                .label(title.clone())
                .help(title)
                .focusable(true)
                .cursor(rune::Cursor::Pointer)
                .py(tk.r(0.46))
                .gap(tk.r(0.22))
                .radius(tk.r(0.45))
                .border(1., if active { tk.chart_btc } else { tk.border })
                .fill(if active {
                    tk.chart_btc.alpha(0.09)
                } else {
                    tk.background
                })
                .hover(tk.accent)
                .child(text(time).font(tk.txs(480.)).color(if active {
                    tk.fg
                } else {
                    tk.muted_fg
                }))
                .child(text(fee).font(tk.tsm(620.).mono()).color(tk.fg))
                .on_press(move |a: &mut App| {
                    if backend(a) == Some(&name)
                        && !offline(a)
                        && a.wallets.detail.draft.as_ref().is_some_and(|f| {
                            f.serial == serial
                                && f.fees.request == request
                                && f.fees.server == name
                                && !expires(a, f.fees.fetched_at)
                                && f.fees.targets.contains(&(target, offer))
                        })
                    {
                        choose(a, offer);
                    }
                }),
        );
    }
    group
}

pub(in crate::wallets::detail::draft) fn depth(
    a: &App,
    cx: &rune::Cx<App>,
    tk: &Tk,
    f: &Form,
) -> Option<El> {
    let e = &f.fees;
    if offline(a)
        || backend(a) != Some(e.server.as_str())
        || expires(a, e.pool_at)
        || !e.targets.is_empty() && expires(a, e.fetched_at)
    {
        return None;
    }
    let pool = e.pool.as_ref()?;
    let w = cx
        .layout_size("wd-mempool-blocks")
        .map_or(tk.r(20.), |v| v[0]);
    Some(projection(tk, pool, rate(a, f), w))
}

pub(super) fn panel(a: &App, tk: &Tk, f: &Form) -> El {
    if offline(a) {
        return ui::helper(tk, &t("connections:draft.offlineRates"));
    }
    let Some(server) = backend(a) else {
        return rune::el();
    };
    let e = &f.fees;
    let same = e.server == server;
    let busy = e.ticket.is_some() || e.pool_ticket.is_some();
    let shown = same && (!e.targets.is_empty() || e.pool.is_some());
    let mut pane = col().w_full().gap(tk.r(0.62));
    let button_text = t(if busy {
        "connections:draft.loadingFees"
    } else if shown {
        "connections:forecast.refresh"
    } else {
        "connections:draft.getFees"
    });
    let name = server.to_owned();
    let mut query = button(
        tk,
        "wd-estimate",
        Variant::Outline,
        Size::Xs,
        Some(&I::REFRESH_CW),
        &button_text,
        !busy,
    )
    .help(t("connections:forecast.privacy"));
    if !busy {
        query = query.on_press(move |a: &mut App| ask(a, &name));
    }
    let mut line = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.55))
        .flex_wrap()
        .child(query);
    let stale = same
        && (!e.targets.is_empty() && expires(a, e.fetched_at)
            || e.pool.is_some() && expires(a, e.pool_at));
    if shown && !busy {
        let age = if !e.targets.is_empty() {
            e.fetched_at
        } else {
            e.pool_at
        };
        let minutes = ((a.clock - age) / 60.).floor().max(0.) as u64;
        let label = if stale {
            t("connections:forecast.old")
        } else if minutes == 0 {
            t("connections:forecast.now")
        } else {
            tr("connections:forecast.age", &[("n", &minutes.to_string())])
        };
        line = line.child(text(label).font(tk.txs(430.)).color(if stale {
            tk.warn.text
        } else {
            tk.muted_fg
        }));
    }
    pane = pane.child(
        line.child(
            text(server.to_owned())
                .w(0.)
                .grow(1.)
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .truncate()
                .help_when_truncated(server.to_owned()),
        ),
    );
    if !same || stale {
        return pane;
    }
    let selected = rate(a, f);
    if !busy && shown && e.pool.is_none() {
        pane = pane.child(ui::helper(tk, &t("connections:forecast.noPool")));
    }
    if !e.targets.is_empty() {
        pane = pane
            .child(
                row()
                    .w_full()
                    .flex_wrap()
                    .center_y()
                    .gap(tk.r(0.45))
                    .child(
                        text(t("connections:forecast.targets"))
                            .font(tk.txs(520.))
                            .color(tk.fg),
                    )
                    .child(rune::el().grow(1.))
                    .child(
                        text(t("connections:forecast.unit"))
                            .font(tk.txs(420.))
                            .color(tk.muted_fg),
                    ),
            )
            .child(choices(tk, e, selected, f.serial).help(t("connections:draft.estimateHelp")));
    } else if e.failed {
        pane = pane.child(ui::helper(tk, &t("connections:draft.noFees")));
    }
    pane
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bands_split_at_real_megabytes_and_never_fill_missing_tail() {
        let p = Pool::parse(&json!({"vsize":4_000_000,"fee_histogram":[
            {"min_sat_per_vb":3.11,"vsize":1_450_001},
            {"min_sat_per_vb":1,"vsize":699_999}
        ]}))
        .unwrap();
        assert_eq!(p.shown, 2_150_000);
        let blocks = p.blocks();
        assert_eq!(blocks.len(), 3);
        assert_eq!(
            blocks[0],
            vec![Band {
                floor: 311,
                volume: BLOCK
            }]
        );
        assert_eq!(
            blocks[1],
            vec![
                Band {
                    floor: 311,
                    volume: 450_001
                },
                Band {
                    floor: 100,
                    volume: 549_999
                }
            ]
        );
        assert_eq!(
            blocks[2],
            vec![Band {
                floor: 100,
                volume: 150_000
            }]
        );
        let very_large = Pool::parse(
            &json!({"vsize":u64::MAX,"fee_histogram":[{"min_sat_per_vb":1,"vsize":u64::MAX}]}),
        )
        .unwrap();
        assert_eq!(very_large.blocks().len(), VISIBLE);
        assert!(
            Pool::parse(&json!({"vsize":0,"fee_histogram":[]}))
                .unwrap()
                .blocks()
                .is_empty()
        );
    }
    #[test]
    fn refuse_corrupt_unsorted_and_oversized_histograms() {
        for bands in [
            json!([{"min_sat_per_vb":3.0,"vsize":5},{"min_sat_per_vb":4,"vsize":3}]),
            json!([{"min_sat_per_vb":-2,"vsize":4}]),
            json!([{"min_sat_per_vb":3.001,"vsize":1}]),
            json!([{"min_sat_per_vb":2,"vsize":51}]),
            json!([{"min_sat_per_vb":3,"vsize":u64::MAX},{"min_sat_per_vb":2,"vsize":2}]),
            json!(vec![json!({"min_sat_per_vb":3,"vsize":1}); 41]),
            json!([]),
            Value::Null,
        ] {
            assert!(Pool::parse(&json!({"vsize":50,"fee_histogram":bands})).is_none());
        }
    }

    #[test]
    fn package_estimate_uses_both_fees_and_sizes_and_signed_size_when_available() {
        let targets = [(1, 90), (3, 50), (6, 20), (12, 17)];
        let mut r = json!({"fee_sat":1582,"max_vbytes":151,"fee_bump":{"method":"cpfp"},
            "acceleration":{"parent_fee_sat":553,"parent_vbytes":276,"total_fee_sat":2135}});
        assert_eq!(effective(&r), Some(50));
        assert_eq!(best(&targets, effective(&r).unwrap()), Some(3));
        r["vbytes"] = json!(142);
        assert_eq!(effective(&r), Some(51));
        assert_eq!(best(&targets, 16), None);
        assert_eq!(best(&targets, 99), Some(1));
        assert_eq!(best(&targets, 49), Some(6));
        assert_eq!(effective(&json!({"fee_sat":300,"vbytes":0})), None);
    }
}
