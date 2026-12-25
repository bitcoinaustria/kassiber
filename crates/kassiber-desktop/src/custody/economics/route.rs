//! Complete routes have one row. Partial routes stay attached to each booking.
use super::*;

pub(super) fn lookup<'a>(v: &Value, data: &'a Value) -> Option<&'a Value> {
    let path = arr(data, "routes").get(usize::try_from(v["route_index"].as_u64()?).ok()?)?;
    (path["status"] == "possible" && arr(path, "steps").iter().any(|e| e["id"] == v["id"]))
        .then_some(path)
}

// Follow direct successors instead of assuming a single first and last leg.
pub(super) fn endpoints<'a>(path: &'a Value, side: &str) -> impl Iterator<Item = &'a Value> {
    let steps = arr(path, "steps");
    let incoming = side == "in";
    steps.iter().filter(move |step| {
        if incoming {
            arr(step, "next").is_empty()
        } else {
            !steps
                .iter()
                .any(|other| arr(other, "next").contains(&step["id"]))
        }
    })
}

pub(super) fn count(path: &Value, selected: Option<&Value>) -> String {
    if path["truncated"] == true {
        return l("excerpt");
    }
    let steps = arr(path, "steps");
    if let Some(i) = selected.and_then(|v| steps.iter().position(|step| step["id"] == v["id"])) {
        return tr(
            "review:economics.position",
            &[("i", &(i + 1).to_string()), ("n", &steps.len().to_string())],
        );
    }
    tr("review:economics.steps", &[("n", &steps.len().to_string())])
}

// Keep the line's full width at rest. A preview is useful only when the
// entire middle fits and the order is linear.
pub(super) fn preview(tk: &Tk, marks: AssetMarks<'_>, path: &Value, slot: f32) -> Option<El> {
    let steps = arr(path, "steps");
    if path["branched"] == true || !(2..=4).contains(&steps.len()) {
        return None;
    }
    let (value, note) = leg_value(&steps[0], "out", true);
    let used = ui::table::text_width(&value, c::tnum(tk.tsm(500.))).max(
        note.as_deref()
            .map_or(0., |s| ui::table::text_width(s, tk.txs(400.))),
    );
    let middle = &steps[..steps.len() - 1];
    if slot < used + tk.r(3. + middle.len() as f32 * 1.65)
        || middle
            .iter()
            .any(|e| matches!(asset_mark(&e["in"]), AssetMark::Other))
    {
        return None;
    }
    Some(
        row()
            .absolute(0., 0.)
            .w_full()
            .h_full()
            .center()
            .gap(tk.r(0.375))
            .on_reveal()
            .group_scale(1.06)
            .a11y_hidden()
            .children(
                middle
                    .iter()
                    .map(|e| marks.icon(tk, asset_mark(&e["in"]), (1.05, 1.25))),
            ),
    )
}

fn marker(tk: &Tk, i: usize, len: usize, current: bool, branch: bool) -> El {
    let stem = |visible| {
        let line = rune::el().w(1.).grow(1.).a11y_hidden();
        if visible && !branch {
            line.fill(tk.muted_fg.alpha(0.45))
        } else {
            line
        }
    };
    let n = (i + 1).to_string();
    let mut dot = row()
        .size(tk.r(1.35), tk.r(1.35))
        .center()
        .radius(tk.r(0.7))
        .fill(if current {
            tk.sky.solid.alpha(0.22)
        } else {
            tk.fg.alpha(0.07)
        })
        .child(text(n.clone()).font(tk.txs(600.)).color(if current {
            tk.sky.text
        } else {
            tk.muted_fg
        }));
    if current {
        dot = dot.label(tr("review:economics.selectedStep", &[("n", &n)]));
    }
    col()
        .self_stretch()
        .center()
        .child(stem(i > 0))
        .child(dot)
        .child(stem(i + 1 < len))
}

fn parents(steps: &[Value], step: &Value) -> Option<String> {
    let numbers = steps
        .iter()
        .enumerate()
        .filter(|(_, other)| arr(other, "next").contains(&step["id"]))
        .map(|(i, _)| (i + 1).to_string())
        .collect::<Vec<_>>();
    (!numbers.is_empty()).then(|| tr("review:economics.routeFrom", &[("n", &numbers.join(" + "))]))
}

fn timestamp(step: &Value, selected: &Value) -> Option<String> {
    let at = s(step, "occurred_at");
    let time = super::super::link_model::time_part(Some(at));
    let Some(day) = format::Day::parse(at) else {
        return Some(date(at));
    };
    if format::Day::parse(s(selected, "occurred_at")).is_some_and(|d| d.iso() == day.iso()) {
        return time;
    }
    Some(match time {
        Some(time) => format!("{} {time}", day.numeric_ui()),
        None => day.numeric_ui(),
    })
}

// On a continuous path the right side of a step is exactly the left
// side of its successor. Draw that balance just once.
fn sequence(tk: &Tk, marks: AssetMarks<'_>, path: &Value, selected: &Value, width: f32) -> El {
    let steps = arr(path, "steps");
    let first = &steps[0];
    let mut start = track::Point::leg(
        marks.icon(tk, asset_mark(&first["out"]), role::ASSET_BADGE_SM),
        first,
        "out",
        true,
    );
    start.accent = false;
    let mut points = vec![start];
    for (i, step) in steps.iter().enumerate() {
        let current = path["grouped"] != true && step["id"] == selected["id"];
        let mut point = track::Point::leg(
            marks.icon(tk, asset_mark(&step["in"]), role::ASSET_BADGE_SM),
            step,
            "in",
            true,
        );
        let mut captions = timestamp(step, selected).into_iter().collect::<Vec<_>>();
        if let rail @ ("bitcoin" | "lightning" | "liquid") = s(&step["in"], "rail") {
            captions.push(l(rail));
        } else if step["in"]["basis"].is_string() {
            captions.push(point.label);
        }
        point.label = title(step);
        point.provider = marks.provider(tk, s(step, "provider"), 0.9);
        // Joining a receipt to a later spend is inferred, even at an exact amount.
        point.inferred_after = i + 1 < steps.len();
        if track::unknown_cash(step) {
            points.last_mut().unwrap().inferred_after = true;
        }
        point.caption = (!captions.is_empty()).then(|| captions.join(" · "));
        point.accent = current;
        if current {
            let selected = tr(
                "review:economics.selectedStep",
                &[("n", &(i + 1).to_string())],
            );
            point.help = Some(match point.help {
                Some(action) => format!("{selected} · {action}"),
                None => selected,
            });
        }
        points.push(point);
    }
    let path_view = track::view(tk, points, width, None, pulse(marks.app));
    if path["grouped"] == true {
        return path_view;
    }
    // A reused balance still has two distinct observations. The previous
    // point opens its receipt. Offer the spend separately without repeating
    // the amount, including when a sale ends at a transactionless cash leg.
    let sends = steps.iter().enumerate().skip(1).filter_map(|(i, step)| {
        let id = super::super::route::entity_id(step["out"]["transaction_id"].as_str())?;
        let label = format!("{} · {}", count(path, Some(step)), l("inspectSend"));
        Some(
            button(
                tk,
                format!("route-send-{i}"),
                Variant::Link,
                Size::Xs,
                Some(&I::ARROW_UP_RIGHT),
                &label,
                true,
            )
            .help(format!("{} · {label}", title(step)))
            .on_press(move |a: &mut App| super::super::show_transaction(a, &id, None)),
        )
    });
    col()
        .w_full()
        .child(path_view)
        .child(row().w_full().flex_wrap().gap(tk.r(0.5)).children(sends))
}

fn stop(reason: &str) -> Option<String> {
    match reason {
        "competing" => Some(l("competing")),
        "unordered" => Some(l("unordered")),
        "unavailable" => Some(l("routeOpen")),
        _ => None,
    }
}

pub(super) fn rate_label(tk: &Tk, path: &Value) -> Option<El> {
    let rate = &path["effective_rate"];
    let raw = rate["display_amount"]
        .as_str()
        .or_else(|| rate["amount"].as_str())?;
    let unit = format!("{}/{}", s(rate, "currency"), s(rate, "asset"));
    Some(
        row()
            .center_y()
            .gap(tk.r(0.5))
            .flex_wrap()
            .child(hint(tk, l("routeRate")))
            .child(strong(tk, amount(raw, &unit)).min_w(0.).shrink()),
    )
}

pub(super) fn view(tk: &Tk, marks: AssetMarks<'_>, v: &Value, data: &Value, width: f32) -> El {
    let Some(path) = lookup(v, data) else {
        return col()
            .w_full()
            .child(track::pair(tk, marks, v, width, None))
            .children(stop(s(v, "route_open")).map(|reason| hint(tk, reason)));
    };
    let steps = arr(path, "steps");
    let branch = path["branched"] == true;
    let head = (path["grouped"] != true).then(|| {
        line(tk)
            .child(
                row()
                    .center_y()
                    .gap(tk.r(0.5))
                    .child(
                        ic(
                            if branch { &I::GIT_BRANCH } else { &I::LINK_2 },
                            tk.r(1.),
                            tk.muted_fg,
                        )
                        .a11y_hidden(),
                    )
                    .child(strong(tk, l("route"))),
            )
            .children(rate_label(tk, path))
    });
    let continuous = !branch
        && !steps
            .iter()
            .any(|e| e["open_before"].is_string() || e["open_after"].is_string());
    let rows = if continuous {
        sequence(tk, marks, path, v, width)
    } else {
        timeline(tk, marks, path, v, width)
    };
    col()
        .key("economics-route")
        .w_full()
        .gap(tk.r(0.375))
        .children(head)
        .child(rows)
}

fn timeline(tk: &Tk, marks: AssetMarks<'_>, path: &Value, v: &Value, width: f32) -> El {
    let steps = arr(path, "steps");
    let branch = path["branched"] == true;
    let mut rows = col().w_full();
    for (i, step) in steps.iter().enumerate() {
        let current = path["grouped"] != true && step["id"] == v["id"];
        let mut meta = col()
            .min_w(0.)
            .gap(tk.r(0.125))
            .child(
                row()
                    .center_y()
                    .gap(tk.r(0.375))
                    .children(marks.provider(tk, s(step, "provider"), 1.))
                    .child(
                        strong(tk, title(step))
                            .min_w(0.)
                            .shrink()
                            .color(if current { tk.sky.text } else { tk.fg }),
                    ),
            )
            .children(timestamp(step, v).map(|time| hint(tk, time)));
        if branch && let Some(from) = parents(steps, step) {
            meta = meta.child(
                row()
                    .center_y()
                    .gap(tk.r(0.25))
                    .child(track::dashes(tk, tk.r(1.)))
                    .child(hint(tk, from)),
            );
        }
        if let Some(reason) = stop(s(step, "open_before")).or_else(|| stop(s(step, "open_after"))) {
            meta = meta.child(hint(tk, reason));
        }
        let available = width - tk.r(2.);
        let body = if available >= tk.r(32.) {
            let info = tk.r(12.);
            row().w(0.).grow(1.).center_y().child(meta.w(info)).child(
                row()
                    .w(0.)
                    .grow(1.)
                    .child(track::pair(tk, marks, step, available - info, Some(i))),
            )
        } else {
            col()
                .w(0.)
                .grow(1.)
                .child(meta)
                .child(track::pair(tk, marks, step, available, Some(i)))
        };
        rows = rows.child(
            row()
                .key(format!("route-step-{i}"))
                .w_full()
                .gap(tk.r(0.625))
                .child(marker(tk, i, steps.len(), current, branch))
                .child(body),
        );
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_and_merges_keep_all_external_legs_in_order() {
        let path = json!({"steps":[{"id":"a","next":["c"]},{"id":"b","next":["c"]},
            {"id":"c","next":["d","e"]},{"id":"d","next":[]},{"id":"e","next":[]}]});
        let ids = |side| {
            endpoints(&path, side)
                .map(|v| s(v, "id"))
                .collect::<Vec<_>>()
        };
        assert_eq!(ids("out"), ["a", "b"]);
        assert_eq!(ids("in"), ["d", "e"]);
    }

    #[test]
    fn only_the_day_in_the_open_heading_can_be_omitted() {
        let selected = json!({"occurred_at":"2026-03-16T13:20:22Z"});
        let earlier = json!({"occurred_at":"2026-03-16T10:01:22Z"});
        let prior = json!({"occurred_at":"2026-03-15T10:01:22Z"});
        assert_eq!(timestamp(&earlier, &selected).as_deref(), Some("10:01"));
        let day = format::Day::parse("2026-03-15").unwrap().numeric_ui();
        assert_eq!(timestamp(&prior, &selected), Some(format!("{day} 10:01")));
    }

    #[test]
    fn only_a_possible_route_containing_the_current_booking_can_render() {
        let v = json!({"id":"trade:x","route_index":0});
        let mut data =
            json!({"routes":[{"status":"possible","steps":[{"id":"trade:x"},{"id":"trade:y"}]}]});
        assert!(lookup(&v, &data).is_some());
        data["routes"][0]["status"] = json!("stale");
        assert!(lookup(&v, &data).is_none());
        data["routes"][0]["status"] = json!("possible");
        data["routes"][0]["steps"][0]["id"] = json!("trade:another");
        assert!(lookup(&v, &data).is_none());
        assert!(lookup(&v, &json!({})).is_none());
    }
}
