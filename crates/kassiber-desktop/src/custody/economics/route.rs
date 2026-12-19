//! A route lives inside its selected booking, including steps off this page.
use super::*;

pub(super) fn lookup<'a>(v: &Value, data: &'a Value) -> Option<&'a Value> {
    let path = arr(data, "routes").get(usize::try_from(v["route_index"].as_u64()?).ok()?)?;
    (path["status"] == "possible" && arr(path, "steps").iter().any(|e| e["id"] == v["id"]))
        .then_some(path)
}

pub(super) fn count(path: &Value) -> String {
    if path["truncated"] == true {
        return l("excerpt");
    }
    tr(
        "review:economics.steps",
        &[("n", &arr(path, "steps").len().to_string())],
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

// On a continuous path the right side of a step is exactly the left
// side of its successor. Draw that balance just once.
fn sequence(tk: &Tk, steps: &[Value], selected: &Value, width: f32) -> El {
    let first = &steps[0];
    let mut start = track::Point::leg(tk, first, "out", true);
    start.accent = false;
    start.caption = Some(date(s(first, "occurred_at")));
    let mut points = vec![start];
    for (i, step) in steps.iter().enumerate() {
        let current = step["id"] == selected["id"];
        let mut point = track::Point::leg(tk, step, "in", true);
        let at = step["occurred_at"].as_str();
        let stamp = if super::super::link_model::date_part(at)
            == super::super::link_model::date_part(first["occurred_at"].as_str())
        {
            super::super::link_model::time_part(at)
        } else {
            Some(super::super::link_model::date_time(at))
        };
        let mut captions = stamp.into_iter().collect::<Vec<_>>();
        if let rail @ ("bitcoin" | "lightning" | "liquid") = s(&step["in"], "rail") {
            captions.push(l(rail));
        } else if step["in"]["basis"].is_string() {
            captions.push(point.label);
        }
        if !current {
            for fee in arr(step, "fees") {
                captions.push(format!("{} {}", l("fee"), detail::leg_amount(fee)));
            }
        }
        point.label = title(step);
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
    track::view(tk, points, width, None)
}

fn stop(reason: &str) -> Option<String> {
    match reason {
        "competing" => Some(l("competing")),
        "unordered" => Some(l("unordered")),
        "unavailable" => Some(l("routeOpen")),
        _ => None,
    }
}

pub(super) fn view(tk: &Tk, v: &Value, data: &Value, width: f32) -> El {
    let Some(path) = lookup(v, data) else {
        return col()
            .w_full()
            .child(track::pair(tk, v, width, None))
            .children(stop(s(v, "route_open")).map(|reason| hint(tk, reason)));
    };
    let steps = arr(path, "steps");
    let branch = path["branched"] == true;
    let mut head = line(tk).child(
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
    );
    let rate = &path["effective_rate"];
    if let Some(raw) = rate["display_amount"]
        .as_str()
        .or_else(|| rate["amount"].as_str())
    {
        let unit = format!("{}/{}", s(rate, "currency"), s(rate, "asset"));
        head = head.child(
            row()
                .center_y()
                .gap(tk.r(0.5))
                .flex_wrap()
                .child(hint(tk, l("routeRate")))
                .child(strong(tk, amount(raw, &unit))),
        );
    }
    let continuous = !branch
        && !steps
            .iter()
            .any(|e| e["open_before"].is_string() || e["open_after"].is_string());
    let rows = if continuous {
        sequence(tk, steps, v, width)
    } else {
        timeline(tk, steps, v, width, branch)
    };
    col()
        .key("economics-route")
        .w_full()
        .gap(tk.r(0.35))
        .child(head)
        .child(rows)
}

fn timeline(tk: &Tk, steps: &[Value], v: &Value, width: f32, branch: bool) -> El {
    let mut rows = col().w_full();
    for (i, step) in steps.iter().enumerate() {
        let current = step["id"] == v["id"];
        let mut meta = col()
            .min_w(0.)
            .gap(tk.r(0.1))
            .child(strong(tk, title(step)).color(if current { tk.sky.text } else { tk.fg }))
            .child(hint(
                tk,
                super::super::link_model::date_time(step["occurred_at"].as_str()),
            ));
        if branch && let Some(from) = parents(steps, step) {
            meta = meta.child(
                row()
                    .center_y()
                    .gap(tk.r(0.25))
                    .child(ic(&I::CORNER_DOWN_RIGHT, tk.r(0.75), tk.muted_fg).a11y_hidden())
                    .child(hint(tk, from)),
            );
        }
        for (f, fee) in arr(step, "fees").iter().enumerate().filter(|_| !current) {
            meta = meta.child(
                hint(tk, format!("{} · {}", l("fee"), detail::leg_amount(fee)))
                    .key(format!("route-fee-{i}-{f}")),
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
                    .child(track::pair(tk, step, available - info, Some(i))),
            )
        } else {
            col()
                .w(0.)
                .grow(1.)
                .child(meta)
                .child(track::pair(tk, step, available, Some(i)))
        };
        rows = rows.child(
            row()
                .key(format!("route-step-{i}"))
                .w_full()
                .gap(tk.r(0.65))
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
