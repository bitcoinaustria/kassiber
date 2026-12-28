//! The managed node on Settings → Bitcoin: one card that shows its state and asks at most one
//! question. Stop, sign-in and editing wait in its menu; what a start can change waits folded.
use super::*;
use crate::settings::controls::{desc, srow, switch};
use crate::ui::kit_menu::{self, Entry, Item};
use std::rc::Rc;

/// The menu's trigger, and its open state in `Settings::select`.
const MENU: &str = "node-menu";

/// The one thing a node that needs nothing still offers: its backend's page, or hiding it.
pub(crate) struct Tail {
    pub glyph: &'static rune::Icon,
    pub key: String,
    pub label: String,
    pub press: Rc<dyn Fn(&mut App)>,
}

/// The node has something to show here. A folder without a node yet still needs the setup form.
pub(super) fn ready(n: &State) -> bool {
    let stage = n.status["stage"].as_str().unwrap_or("");
    n.unknown || active(stage) || saved(n) || stage == "drive"
}

/// The attached node: `name` is its backend's name line and `edit` opens the backend.
pub(crate) fn attached_card(app: &App, tk: &Tk, layer: &mut Vec<El>, name: El, edit: Tail) -> El {
    let n = &app.onboarding.node;
    if ready(n) || n.status.is_null() || n.status["stage"] == "unsupported" {
        return card(app, tk, layer, name, edit, true);
    }
    // Added to the book, but no node is set up on this computer.
    crate::ui::surface(tk)
        .key("node-managed")
        .w_full()
        .child(
            row()
                .w_full()
                .px(tk.card_pad())
                .py(tk.r(0.875))
                .gap(tk.r(0.5))
                .center_y()
                .child(col().grow(1.).min_w(0.).child(name))
                .child(tail_button(tk, edit)),
        )
        .child(
            col()
                .w_full()
                .padding(tk.card_pad())
                .border_sides([1., 0., 0., 0.], tk.border)
                .border_layout()
                .child(panel(app, tk, true, true)),
        )
}

/// A node on this computer that this book does not use yet.
pub(super) fn detached_card(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let title = match app.onboarding.node.status["version"].as_str() {
        Some(version) => tr("onboarding:node.coreVersion", &[("version", version)]),
        None => t("onboarding:node.core"),
    };
    let hide = Tail {
        glyph: &I::X,
        key: "node-collapse".into(),
        label: t("onboarding:node.hide"),
        press: Rc::new(|a| a.onboarding.node.settings = false),
    };
    card(app, tk, layer, f::row_title(tk, &title), hide, false)
}

fn card(app: &App, tk: &Tk, layer: &mut Vec<El>, name: El, tail: Tail, attached: bool) -> El {
    let mut c = crate::ui::surface(tk)
        .key("node-managed")
        .w_full()
        .child(head(app, tk, layer, name, tail));
    for r in rows(app, tk, attached) {
        c = c.child(
            r.px(tk.card_pad())
                .border_sides([1., 0., 0., 0.], tk.border)
                .border_layout(),
        );
    }
    c
}

fn tail_button(tk: &Tk, tail: Tail) -> El {
    let press = tail.press;
    crate::ui::icon_button(tk, &tail.key, tail.glyph, &tail.label)
        .on_press(move |a: &mut App| press(a))
}

/// Stop, start at sign-in and `tail`; only `tail` while the node does not run.
fn menu(app: &App, tk: &Tk, layer: &mut Vec<El>, free: bool, tail: Tail) -> El {
    let n = &app.onboarding.node;
    let stage = n.status["stage"].as_str().unwrap_or("");
    if !active(stage) {
        return tail_button(tk, tail);
    }
    let label = t("onboarding:node.controls");
    let open = app.settings.select.as_deref() == Some(MENU);
    let trigger = crate::ui::popup::trigger(
        crate::ui::icon_button(tk, MENU, &I::ELLIPSIS, &label),
        crate::ui::popup::Kind::Menu,
        open,
        |a: &mut App| {
            a.settings.select = (a.settings.select.as_deref() != Some(MENU)).then(|| MENU.into())
        },
    );
    if !open {
        return trigger;
    }
    let mut entries = vec![];
    if login_offered(n, true) {
        let mut login = Item::new(t("onboarding:node.login"));
        login.description = Some(t("onboarding:node.loginHint"));
        login.checked = Some(n.status["autostart"] == true);
        login.disabled = !free;
        login.on = Some(Rc::new(|a, _| {
            a.settings.select = None;
            toggle_login(a);
        }));
        entries.push(Entry::Item(login));
    }
    let mut halt = Item::new(t("onboarding:node.stopCore"));
    if stage != "stopping" {
        halt.description = Some(t(if n.status["background"] == true {
            "onboarding:node.keepsRunning"
        } else {
            "onboarding:node.untilQuit"
        }));
    }
    halt.disabled = !free || stage == "stopping";
    halt.on = Some(Rc::new(|a, _| {
        a.settings.select = None;
        stop(a);
    }));
    entries.push(Entry::Item(halt));
    entries.push(Entry::Sep);
    let mut last = Item::new(tail.label);
    let press = tail.press;
    last.on = Some(Rc::new(move |a, _| {
        a.settings.select = None;
        press(a);
    }));
    entries.push(Entry::Item(last));
    kit_menu::mount(
        tk,
        layer,
        MENU,
        MENU,
        rune_kit::Placement::BottomEnd,
        4.,
        tk.r(16.),
        entries,
        Rc::new(|a| a.settings.select = None),
    );
    trigger
}

/// Name, live state and its facts. On the right the one action the state calls for, if any,
/// then the menu.
fn head(app: &App, tk: &Tk, layer: &mut Vec<El>, name: El, tail: Tail) -> El {
    let n = &app.onboarding.node;
    let stage = n.status["stage"].as_str().unwrap_or("idle");
    let running = active(stage);
    let restarting = restarting(n);
    // A failed Tor check says nothing about a start that no longer uses that Tor.
    let obsolete = (stage == "tor" && (n.direct || !n.existing_tor))
        || (!running && stage.starts_with("tor_") && (n.direct || n.existing_tor));
    // "Stopped" alone: where the data stays is in the options below.
    let (message, tone) = if (obsolete || stage == "stopped") && !n.unknown && n.error.is_none() {
        (status_text("idle", 0), tk.muted_fg)
    } else {
        let tone = if n.unknown || n.error.is_some() {
            tk.warn.solid
        } else if restarting || (running && stage != "synced") {
            tk.sky.solid
        } else if running {
            tk.good.solid
        } else if n.status.is_null() || matches!(stage, "idle" | "stopped") {
            tk.muted_fg
        } else {
            tk.warn.solid
        };
        (
            if restarting {
                t("connections:add.core.restartTitle")
            } else {
                status(n)
            },
            tone,
        )
    };
    let mut state = row()
        .key("node-state")
        .w_full()
        .flex_wrap()
        .gaps(tk.r(0.125), tk.r(0.75))
        .child(
            row()
                .min_w(0.)
                .gap(tk.r(0.5))
                .items_start()
                .child(
                    row()
                        .h(tk.r(1.25))
                        .center_y()
                        .child(crate::ui::dot(tk.r(0.5), tone)),
                )
                .child(
                    text(message)
                        .font(tk.tsm(400.))
                        .color(tk.fg)
                        .min_w(0.)
                        .wrap(),
                ),
        );
    let facts = facts(n, running, stage);
    if !facts.is_empty() {
        state = state.child(
            text(facts.join(" · "))
                .font(tk.tsm(400.))
                .color(tk.muted_fg)
                .min_w(0.)
                .wrap(),
        );
    }

    let free = n.request.is_none() && !restarting;
    let mut actions = row().gap(tk.r(0.5)).center_y();
    if n.unknown {
        actions = actions.child(action(
            tk,
            "node-retry",
            "onboarding:node.refresh",
            free,
            refresh,
        ));
    }
    if !running && stage == "drive" {
        actions = actions.child(check_drive(n, tk));
    } else if !running && saved(n) && !n.unknown {
        actions = actions.child(start_button(n, tk));
    }
    actions = actions.child(menu(app, tk, layer, free, tail));
    let mut c = col()
        .w_full()
        .px(tk.card_pad())
        .py(tk.r(0.875))
        .gap(tk.r(0.625))
        .child(
            row()
                .w_full()
                .gap(tk.r(0.75))
                .center_y()
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(tk.r(0.25))
                        .child(name)
                        .child(state),
                )
                .child(actions),
        );
    if n.login_error {
        c = c.child(note(tk, &t("onboarding:node.loginError")).color(tk.warn.text));
    }
    if n.unknown || restarting || n.status.is_null() {
        return c;
    }
    if has_meter(stage) {
        c = c.child(meter(tk, n.status["percent"].as_u64().unwrap_or_default()));
    }
    let hint = if stage == "drive" {
        Some("onboarding:node.driveResume")
    } else if !running {
        // A start that reaches Tor or the network in another way than usual says so up front.
        (saved(n) && (n.direct || n.existing_tor || n.status["tor_installed"] != true))
            .then(|| route_hint(n))
    } else if matches!(stage, "synced" | "checking_tor" | "stopping") {
        None
    } else if !stage.starts_with("tor_") {
        Some("onboarding:node.pending")
    } else if n.status["installed"] == true {
        Some("onboarding:node.torThenStart")
    } else {
        Some("onboarding:node.torThenCore")
    };
    match hint {
        Some(key) => c.child(desc(tk, t(key)).unwrap()),
        None => c,
    }
}

/// How the node runs, next to its state: its route, the blocks it keeps, an index once built.
fn facts(n: &State, running: bool, stage: &str) -> Vec<String> {
    let mut out = vec![];
    if n.unknown || n.status.is_null() {
        return out;
    }
    if running && !stage.starts_with("tor_") && stage != "checking_tor" {
        out.push(t(if n.status["tor_only"] == false {
            "onboarding:node.viaDirect"
        } else {
            "onboarding:node.viaTor"
        }));
    }
    if running || saved(n) {
        out.push(t(if n.pruned {
            "onboarding:node.shortPruned"
        } else {
            "onboarding:node.shortArchive"
        }));
    }
    if n.status["txindex"] == "ready" {
        out.push(t("connections:add.core.transactions"));
    }
    out
}

fn restarting(n: &State) -> bool {
    n.status["txindex"] == "restarting" || (n.enabling && n.request.is_some())
}

fn rows(app: &App, tk: &Tk, attached: bool) -> Vec<El> {
    let n = &app.onboarding.node;
    let stage = n.status["stage"].as_str().unwrap_or("idle");
    if n.unknown || n.status.is_null() || stage == "unsupported" {
        return vec![];
    }
    let running = active(stage);
    let free = n.request.is_none() && !restarting(n);
    let mut out = vec![];
    if !attached && matches!(stage, "syncing" | "synced") {
        out.push(srow(
            app,
            tk,
            t("onboarding:node.notAttached"),
            desc(tk, t("onboarding:node.scope")),
            vec![action(
                tk,
                "node-attach",
                "onboarding:node.attach",
                free,
                attach,
            )],
        ));
    }
    if running && let Some(index) = index_row(app, tk, attached) {
        out.push(index);
    }
    if running {
        // Kassiber cannot see an external drive go: keep the reminder in sight.
        if n.status["location_id"].is_string() {
            out.push(storage(n, tk));
        }
        return out;
    }
    if stage == "drive" {
        out.push(storage(n, tk));
        return out;
    }
    let open = n.more;
    let more = button(
        tk,
        "node-more",
        Variant::Link,
        Size::Sm,
        Some(if open {
            &I::CHEVRON_DOWN
        } else {
            &I::CHEVRON_RIGHT
        }),
        &t("onboarding:node.more"),
        true,
    )
    .expanded(open)
    .on_press(|a: &mut App| a.onboarding.node.more ^= true);
    out.push(row().w_full().py(tk.r(0.375)).child(more));
    if !open {
        return out;
    }
    out.push(storage(n, tk));
    let mut about = col()
        .w_full()
        .gap(tk.r(0.25))
        .children(desc(tk, t(route_hint(n))));
    if !n.direct {
        about = about.child(row().child(tor_source(n, tk, free)));
    }
    out.push(srow(
        app,
        tk,
        t("onboarding:node.torOnly"),
        Some(about),
        vec![tor_switch(n, tk, free)],
    ));
    out.push(srow(
        app,
        tk,
        t("onboarding:node.keep"),
        desc(tk, t("onboarding:node.keepHint")),
        vec![switch(
            tk,
            "node-keep",
            n.keep_running,
            &t("onboarding:node.keep"),
            free,
            |a, _| toggle_keep(a),
        )],
    ));
    if login_offered(n, false) {
        out.push(srow(
            app,
            tk,
            t("onboarding:node.login"),
            desc(tk, t("onboarding:node.loginHint")),
            vec![switch(
                tk,
                "node-login",
                n.status["autostart"] == true || n.sign_in,
                &t("onboarding:node.login"),
                free,
                |a, _| toggle_login(a),
            )],
        ));
    }
    out
}

fn storage(n: &State, tk: &Tk) -> El {
    row()
        .w_full()
        .py(tk.r(0.875))
        .child(storage_row(n, tk, false))
}

/// The optional transaction index: a question with its cost while it is off, then its progress.
/// Once built it is one word next to the node's state ([`facts`]).
fn index_row(a: &App, tk: &Tk, attached: bool) -> Option<El> {
    let n = &a.onboarding.node;
    let index = t("connections:add.core.transactions");
    let (title, detail, failed) = if restarting(n) {
        (
            t("connections:add.core.indexStarting"),
            "connections:add.core.restarting",
            false,
        )
    } else {
        match n.status["txindex"].as_str() {
            Some("building") => (
                tr("connections:add.core.building", &[("index", &index)]),
                "connections:add.core.indexBackground",
                false,
            ),
            Some("busy") => (index, "connections:add.core.indexBusy", false),
            Some("ready") => return None,
            Some("failed") => (index, "connections:add.core.indexFailed", true),
            _ if n.index_error => (index, "connections:add.core.indexExpired", true),
            // First the book has to use the node; one question at a time.
            _ => return (attached && offer(a).is_some()).then(|| offer_row(a, tk)),
        }
    };
    let mut about = desc(tk, t(detail)).unwrap();
    if failed {
        about = about.color(tk.warn.text);
    }
    Some(srow(a, tk, title, Some(about), vec![]).key("node-index"))
}

fn offer_row(a: &App, tk: &Tk) -> El {
    let n = &a.onboarding.node;
    let minimum = n.status["txindex_min_gb"].to_string();
    let space = match n.status["available_gb"].as_u64() {
        Some(free) => tr(
            "connections:add.core.offerSpace",
            &[
                ("free", &crate::format::count(free as usize)),
                ("gb", &minimum),
            ],
        ),
        None => tr("connections:add.core.offer", &[("gb", &minimum)]),
    };
    let fact = |glyph, words: String| {
        row()
            .min_w(0.)
            .gap(tk.r(0.375))
            .items_start()
            .child(row().h(tk.r(1.125)).center_y().child(crate::ui::ic(
                glyph,
                tk.r(0.875),
                tk.muted_fg,
            )))
            .child(
                text(words)
                    .font(tk.txs(500.).lh(tk.r(1.125)))
                    .color(tk.fg)
                    .min_w(0.)
                    .wrap(),
            )
    };
    let about = col()
        .w_full()
        .gap(tk.r(0.5))
        .children(desc(tk, t("connections:add.core.offerBenefit")))
        .child(
            row()
                .w_full()
                .flex_wrap()
                .gaps(tk.r(0.25), tk.r(1.25))
                .child(fact(&I::HARD_DRIVE, space))
                .child(fact(&I::ROTATE_CCW, t("connections:add.core.offerRestart"))),
        );
    srow(
        a,
        tk,
        t("connections:add.core.offerTitle"),
        Some(about),
        vec![action(
            tk,
            "node-enable-index",
            "connections:add.core.enableIndex",
            n.request.is_none(),
            enable_index,
        )],
    )
    .key("node-index")
}
