//! An explicit, ephemeral comparison. Keep this inventory apart from the Mirror
//! payload, its reusable cache and every assistant handoff.
use super::{ROUTE, st};
use crate::app::{App, Reply, Ticket, moved::Moved};
use crate::custody::model::msat_sats;
use crate::i18n::{t, tr};
use crate::settings::controls::checkbox;
use crate::ui::{
    button::{Size, Variant, button},
    ic, surface,
};
use crate::{icons as I, theme::Tk};
use rune::{El, col, row, text};
use serde::Deserialize;
use serde_json::{Value, json};

#[cfg(test)]
mod tests;

pub(super) const TAG: &str = "provenance.mirror.origins";
const KIND: &str = "ui.reports.private_origins";
const PAGE: usize = 5;

#[derive(Deserialize)]
struct Coin {
    outpoint: String,
    wallet_id: String,
    amount_msat: String,
}

#[derive(Deserialize)]
struct Inventory {
    snapshot: String,
    network: Option<String>,
    holdings: Vec<Coin>,
    omitted_inventory_rows: usize,
}

#[derive(Deserialize)]
struct Pair {
    inputs: [String; 2],
    public_observer: String,
    owner_history: String,
}

struct Pick {
    index: usize,
    verification: Option<&'static str>,
    exposed: bool,
}

#[derive(Default)]
pub(super) struct Session {
    scope: Value,
    generation: u64,
    ticket: Option<Ticket>,
    inventory: Option<Inventory>,
    page: usize,
    details: Option<usize>,
    picks: Vec<Pick>,
    collaborative: bool,
    outcome: Option<Pair>,
    failed: bool,
    /// The coins picked before the book changed, to pick again in the new list.
    carry: Vec<(String, Option<&'static str>, bool)>,
    /// They were being compared.
    recompare: bool,
    moved: Moved,
}

fn available(app: &App) -> bool {
    !app.provenance.mirror.loading && allowed(app)
}

/// An open comparison stays while the report above it is read again.
fn allowed(app: &App) -> bool {
    app.route.path() == ROUTE
        && !app.locked
        && !app.busy.syncing
        && !app.switching()
        && !app.prefs.hide_sensitive()
        && app.read("ui.profiles.snapshot").is_some()
}

pub(super) fn discard_if_stale(app: &mut App) {
    let Some(s) = &app.provenance.mirror.origins else {
        return;
    };
    if !allowed(app) || app.expected_scope() != s.scope {
        close(app);
    } else if app.book_generation != s.generation {
        reread(app);
    }
}

/// Reads the coins of the changed book, with what the user picked and answered kept.
fn reread(app: &mut App) {
    let Some(old) = st(app).origins.take() else {
        return;
    };
    ask(app);
    let Some(s) = &mut st(app).origins else {
        return;
    };
    s.recompare = old.recompare || old.outcome.is_some() || old.comparing();
    s.collaborative = old.collaborative;
    s.moved = old.moved;
    s.carry = old.carry;
    if let Some(inv) = old.inventory {
        let coin = |p: Pick| {
            (
                inv.holdings[p.index].outpoint.clone(),
                p.verification,
                p.exposed,
            )
        };
        s.carry = old.picks.into_iter().map(coin).collect();
    }
}

fn close(app: &mut App) {
    st(app).discard_origins();
}

fn inspect(app: &mut App) {
    if available(app) {
        ask(app);
    }
}

fn ask(app: &mut App) {
    let scope = app.expected_scope();
    if !scope["workspace_id"].is_string() || !scope["profile_id"].is_string() {
        return;
    }
    let ticket = app.send_ticket(KIND, json!({"expected_scope": scope}), TAG);
    st(app).origins = Some(Session {
        scope,
        generation: app.book_generation,
        ticket: Some(ticket),
        ..Session::default()
    });
}

impl Session {
    fn comparing(&self) -> bool {
        self.inventory.is_some() && self.ticket.is_some()
    }

    /// Picks the kept coins in the list just read; a coin that is gone cannot be picked.
    fn pick_again(&mut self) {
        let Some(inv) = &self.inventory else { return };
        for (outpoint, verification, exposed) in std::mem::take(&mut self.carry) {
            if let Some(index) = inv.holdings.iter().position(|c| c.outpoint == outpoint) {
                self.picks.push(Pick {
                    index,
                    verification,
                    exposed,
                });
            }
        }
    }

    fn toggle(&mut self, index: usize) {
        self.details = None;
        if let Some(i) = self.picks.iter().position(|p| p.index == index) {
            self.picks.remove(i);
        } else if self.picks.len() < 2
            && self
                .inventory
                .as_ref()
                .is_some_and(|inv| index < inv.holdings.len())
        {
            self.picks.push(Pick {
                index,
                verification: None,
                exposed: false,
            });
        }
    }

    fn review(&self) -> Option<Value> {
        let inv = self.inventory.as_ref()?;
        if self.picks.len() != 2 || inv.network.is_none() {
            return None;
        }
        let mut selected = vec![];
        let mut changes = vec![];
        for pick in &self.picks {
            let point = &inv.holdings.get(pick.index)?.outpoint;
            selected.push(point);
            if pick.verification.is_some() || pick.exposed {
                let verification = pick.verification.unwrap_or("unknown");
                changes.push(
                    json!({"subject":point, "action":"confirm", "verification":verification,
                    "payment":"unknown", "method":"unknown", "other_exposure":pick.exposed}),
                );
            }
        }
        let mut review = json!({"schema_version":1,"snapshot":inv.snapshot,"network":inv.network,
            "selected":selected,"collaborative":self.collaborative});
        if !changes.is_empty() {
            review["batches"] = json!([{"revision":1,"author_ref":"owner","changes":changes}]);
        }
        Some(review)
    }

    fn accept(&mut self, data: &Value) -> Option<()> {
        if data["schema_version"] != 1 {
            return None;
        }
        if let Some(inv) = &self.inventory {
            let comparison = &data["comparison"];
            if data["snapshot"] != inv.snapshot
                || data["network"] != json!(inv.network)
                || comparison["collaborative"] != self.collaborative
            {
                return None;
            }
            let [pair] = comparison["pairs"].as_array()?.as_slice() else {
                return None;
            };
            let pair = Pair::deserialize(pair).ok()?;
            if self.picks.len() != 2
                || pair.inputs[0] == pair.inputs[1]
                || !self
                    .picks
                    .iter()
                    .all(|p| pair.inputs.contains(&inv.holdings[p.index].outpoint))
            {
                return None;
            }
            self.outcome = Some(pair);
        } else {
            let inv = Inventory::deserialize(data).ok()?;
            if inv.snapshot.is_empty() || (!inv.holdings.is_empty() && inv.network.is_none()) {
                return None;
            }
            self.inventory = Some(inv);
        }
        Some(())
    }
}

fn compare(app: &mut App) {
    discard_if_stale(app);
    let Some(s) = &app.provenance.mirror.origins else {
        return;
    };
    if s.ticket.is_some() || s.failed {
        return;
    }
    let Some(review) = s.review() else { return };
    let args = json!({"expected_scope":s.scope, "review": review});
    let ticket = app.send_ticket(KIND, args, TAG);
    if let Some(s) = &mut st(app).origins {
        s.ticket = Some(ticket);
        s.outcome = None;
    }
}

pub(super) fn on_reply(app: &mut App, r: &Reply) {
    discard_if_stale(app);
    if !app
        .provenance
        .mirror
        .origins
        .as_ref()
        .and_then(|s| s.ticket.as_ref())
        .is_some_and(|t| t.answers(app))
    {
        return;
    }
    let Some(s) = &mut st(app).origins else {
        return;
    };
    let compared = s.comparing();
    s.ticket = None;
    let refused = r.kind != KIND || r.error.is_some() || s.accept(&r.data).is_none();
    // The list the picks came from is gone. Read the new one.
    if refused && compared && s.moved.again(false) {
        s.recompare = true;
        return reread(app);
    }
    if !refused && !compared {
        s.pick_again();
        if std::mem::take(&mut s.recompare) && s.picks.len() == 2 {
            return compare(app);
        }
        return;
    }
    if let Some(s) = &mut st(app).origins {
        if refused {
            s.failed = true;
            s.inventory = None;
            s.picks.clear();
            s.outcome = None;
        } else if s.outcome.is_some() {
            st(app).reveal = Some("pm-origins-result".into());
        }
    }
}

fn edit(app: &mut App, f: impl FnOnce(&mut Session)) {
    discard_if_stale(app);
    if let Some(s) = &mut st(app).origins {
        // Dropping the ticket invalidates any comparison of the old selection.
        s.ticket = None;
        s.outcome = None;
        f(s);
    }
}

fn label(key: &str) -> String {
    t(&format!("privacyMirror:origins.{key}"))
}

fn line(tk: &Tk, message: String) -> El {
    text(message)
        .font(tk.tsm(400.0))
        .color(tk.muted_fg)
        .wrap()
        .min_w(0.0)
}

fn actions(tk: &Tk) -> El {
    row().w_full().gap(tk.r(0.5)).flex_wrap().center_y()
}

fn amount(coin: &Coin) -> String {
    coin.amount_msat
        .parse::<i128>()
        .map(msat_sats)
        .unwrap_or_else(|_| "—".into())
}

fn coin_title(app: &App, coin: &Coin) -> String {
    let name = app
        .read("ui.wallets.list")
        .and_then(|v| v["wallets"].as_array())
        .and_then(|wallets| wallets.iter().find(|w| w["id"] == coin.wallet_id))
        .and_then(|w| w["label"].as_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| crate::provenance::chain::model::short_id(&coin.wallet_id, 16));
    format!(
        "{name} · {}",
        crate::provenance::chain::model::short_id(&coin.outpoint, 16)
    )
}

/// One rendering of a coin, whether it is still in the picker or in the pair.
/// Opening a reference is local presentation state, not an edit to the comparison.
fn coin_row(app: &App, tk: &Tk, coin: &Coin, index: usize, picked: bool, expanded: bool) -> El {
    let title = coin_title(app, coin);
    let name = amount(coin);
    let caption = label(if picked { "remove" } else { "add" });
    let display = col()
        .min_w(0.)
        .grow(1.)
        .child(text(name.clone()).font(tk.tlg(600.)).color(tk.fg).wrap())
        .child(
            text(title.clone())
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .single_line()
                .truncate()
                .min_w(0.),
        );
    let mut item = col().w_full().gap(tk.r(0.375)).child(
        row()
            .w_full()
            .center_y()
            .gap(tk.r(0.5))
            .child(
                row()
                    .center()
                    .size(tk.r(2.1), tk.r(2.1))
                    .radius(tk.r(1.05))
                    .fill(tk.chart_btc)
                    .child(ic(&I::BITCOIN, tk.r(1.3), rune::Color::WHITE).a11y_hidden()),
            )
            .child(display)
            .child(
                crate::ui::icon_button(
                    tk,
                    &format!("pm-details-{index}"),
                    if expanded {
                        &I::CHEVRON_UP
                    } else {
                        &I::CHEVRON_DOWN
                    },
                    &format!("{} · {title}", label("details")),
                )
                .expanded(expanded)
                .on_press(move |app: &mut App| {
                    if let Some(s) = &mut st(app).origins {
                        s.details = (s.details != Some(index)).then_some(index);
                    }
                }),
            )
            .child(
                button(
                    tk,
                    format!("pm-pick-{index}"),
                    if picked {
                        Variant::Ghost
                    } else {
                        Variant::Outline
                    },
                    Size::Xs,
                    Some(if picked { &I::X } else { &I::PLUS }),
                    &caption,
                    true,
                )
                .label(format!("{caption} · {name} · {title}"))
                .on_press(move |app: &mut App| edit(app, |s| s.toggle(index))),
            ),
    );
    if expanded {
        for id in [&coin.wallet_id, &coin.outpoint] {
            item = item.child(
                text(id.clone())
                    .font(tk.txs(400.))
                    .color(tk.muted_fg)
                    .wrap()
                    .min_w(0.),
            );
        }
    }
    item
}

fn owner(app: &App, tk: &Tk, inv: &Inventory, pick: &Pick, expanded: bool) -> El {
    let index = pick.index;
    let mut choices = actions(tk);
    for (code, key) in [
        (None, "unset"),
        (Some("full"), "own"),
        (Some("third_party"), "third"),
        (Some("none"), "none"),
    ] {
        let active = pick.verification == code;
        choices = choices.child(
            button(
                tk,
                format!("pm-owner-{index}-{key}"),
                if active {
                    Variant::Default
                } else {
                    Variant::Outline
                },
                Size::Xs,
                None,
                &label(key),
                true,
            )
            .checked(active)
            .on_press(move |app: &mut App| {
                edit(app, |s| {
                    if let Some(p) = s.picks.iter_mut().find(|p| p.index == index) {
                        p.verification = code;
                    }
                })
            }),
        );
    }
    let body = col()
        .key(format!("pm-coin-{index}"))
        .min_w(0.)
        .padding(tk.r(0.875))
        .radius(tk.r(0.75))
        .border(1., tk.border)
        .border_layout()
        .fill(tk.background)
        .gap(tk.r(0.625))
        .child(coin_row(
            app,
            tk,
            &inv.holdings[index],
            index,
            true,
            expanded,
        ))
        .child(
            row()
                .center_y()
                .gap(tk.r(0.375))
                .child(ic(&I::FINGERPRINT, tk.r(1.), tk.sky.text).a11y_hidden())
                .child(
                    text(label("verification"))
                        .font(tk.tsm(500.))
                        .color(tk.fg)
                        .wrap()
                        .min_w(0.),
                ),
        )
        .child(choices);
    // Independent evidence can identify someone even when the answer about
    // identity verification is unknown.
    let msg = label("other");
    body.child(
        actions(tk)
            .child(checkbox(
                tk,
                &format!("pm-other-{index}"),
                pick.exposed,
                &msg,
                move |app: &mut App| {
                    edit(app, |s| {
                        if let Some(p) = s.picks.iter_mut().find(|p| p.index == index) {
                            p.exposed = !p.exposed;
                        }
                    })
                },
            ))
            .child(line(tk, msg).grow(1.)),
    )
}

fn result(tk: &Tk, pair: &Pair, collaborative: bool) -> El {
    let public = match pair.public_observer.as_str() {
        "new_link_possible" => "new",
        "already_linked" => "linked",
        _ => "publicMissing",
    };
    let private = match pair.owner_history.as_str() {
        "shared_origin_observed" => "shared",
        "different_identity_exposure" => "different",
        "distinct_reviewed_origins" => "distinct",
        _ => "ownerMissing",
    };
    let tone = if public == "new" { tk.warn } else { tk.sky };
    row()
        .key("pm-origins-result")
        .role("status")
        .w_full()
        .gap(tk.r(0.75))
        .padding(tk.r(0.875))
        .radius(tk.r(0.625))
        .fill(tone.bg)
        .border(1., tone.border)
        .border_layout()
        .child(ic(&I::EYE, tk.r(1.4), tone.text).a11y_hidden())
        .child(
            col()
                .min_w(0.)
                .grow(1.)
                .gap(tk.r(0.25))
                .child(
                    text(label(public))
                        .font(tk.tbase(600.))
                        .color(tone.text)
                        .wrap(),
                )
                .child(text(label(private)).font(tk.tsm(450.)).color(tk.fg).wrap())
                .child(
                    text(label(if collaborative { "jointLimit" } else { "limit" }))
                        .font(tk.txs(400.))
                        .color(tk.muted_fg)
                        .wrap(),
                ),
        )
}

fn pair(app: &App, tk: &Tk, inv: &Inventory, s: &Session, wide: bool) -> El {
    let coin = |pick: &Pick| owner(app, tk, inv, pick, s.details == Some(pick.index));
    let tone = if s
        .outcome
        .as_ref()
        .is_some_and(|p| p.public_observer == "new_link_possible")
    {
        tk.warn
    } else {
        tk.sky
    };
    let link = row()
        .size(tk.r(2.4), tk.r(2.4))
        .center()
        .radius(tk.r(1.2))
        .fill(tone.bg)
        .border(1., tone.border)
        .child(ic(&I::LINK_2, tk.r(1.25), tone.text).a11y_hidden());
    if wide {
        let wire = || rune::el().w(tk.r(1.5)).h(2.).fill(tone.border);
        row()
            .w_full()
            .center_y()
            .child(coin(&s.picks[0]).w(0.).grow(1.))
            .child(wire())
            .child(link)
            .child(wire())
            .child(coin(&s.picks[1]).w(0.).grow(1.))
    } else {
        col()
            .w_full()
            .child(coin(&s.picks[0]).w_full())
            .child(row().w_full().center().py(tk.r(0.25)).child(link))
            .child(coin(&s.picks[1]).w_full())
    }
}

pub(super) fn panel(app: &App, tk: &Tk, wide: bool) -> Option<El> {
    if !available(app) {
        return None;
    }
    let Some(s) = app
        .provenance
        .mirror
        .origins
        .as_ref()
        .filter(|s| s.generation == app.book_generation && s.scope == app.expected_scope())
    else {
        // The watch-only inventory is read separately from the graph summary.
        // Leave the action available even when graph coverage is incomplete.
        return Some(
            actions(tk)
                .key("pm-origins")
                .child(
                    button(
                        tk,
                        "pm-inspect",
                        Variant::Outline,
                        Size::Sm,
                        Some(&I::LINK_2),
                        &label("inspect"),
                        true,
                    )
                    .help(label("title"))
                    .on_press(inspect),
                )
                .child(line(tk, label("intro"))),
        );
    };
    let mut card = surface(tk)
        .key("pm-origins")
        .padding(tk.r(1.))
        .w_full()
        .gap(tk.r(0.75));
    let head = actions(tk).justify_between().child(
        text(label("title"))
            .font(tk.tlg(600.))
            .color(tk.fg)
            .wrap()
            .role("heading")
            .level(2),
    );
    card = card.child(
        head.child(
            button(
                tk,
                "pm-close-origins",
                Variant::Ghost,
                Size::Sm,
                None,
                &label("close"),
                true,
            )
            .on_press(close),
        ),
    );
    if s.failed {
        return Some(
            card.child(line(tk, label("failed"))).child(
                actions(tk).child(
                    button(
                        tk,
                        "pm-reread",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &label("inspect"),
                        true,
                    )
                    .on_press(inspect),
                ),
            ),
        );
    }
    let Some(inv) = &s.inventory else {
        return Some(card.child(line(tk, label("loading"))));
    };
    if inv.omitted_inventory_rows > 0 {
        card = card.child(line(
            tk,
            tr(
                "privacyMirror:origins.omitted",
                &[("count", &inv.omitted_inventory_rows.to_string())],
            ),
        ));
    }
    if inv.holdings.len() < 2 {
        return Some(card.child(line(tk, label("empty"))));
    }
    card = card.child(line(
        tk,
        tr(
            "privacyMirror:origins.population",
            &[
                ("network", inv.network.as_deref().unwrap_or_default()),
                ("total", &inv.holdings.len().to_string()),
                ("selected", &s.picks.len().to_string()),
            ],
        ),
    ));
    if s.picks.len() == 2 {
        if let Some(outcome) = &s.outcome {
            card = card.child(result(tk, outcome, s.collaborative));
        }
        card = card.child(pair(app, tk, inv, s, wide));
        let joint = label("joint");
        let mut footer = actions(tk)
            .child(checkbox(
                tk,
                "pm-joint",
                s.collaborative,
                &joint,
                |app: &mut App| edit(app, |s| s.collaborative = !s.collaborative),
            ))
            .child(line(tk, joint))
            .child(rune::el().grow(1.))
            .child(crate::ui::tag(
                tk,
                tk.muted_fg,
                Some(&I::LOCK_KEYHOLE),
                label("local"),
            ));
        if s.outcome.is_none() {
            footer = footer.child(
                button(
                    tk,
                    "pm-compare",
                    Variant::Default,
                    Size::Sm,
                    Some(&I::EYE),
                    &label(if s.ticket.is_some() {
                        "loading"
                    } else {
                        "compare"
                    }),
                    s.ticket.is_none(),
                )
                .on_press(compare),
            );
        }
        return Some(card.child(footer));
    }
    let first = s.page * PAGE;
    for (index, coin) in inv.holdings.iter().enumerate().skip(first).take(PAGE) {
        let picked = s.picks.iter().any(|p| p.index == index);
        card = card.child(coin_row(
            app,
            tk,
            coin,
            index,
            picked,
            s.details == Some(index),
        ));
    }
    if inv.holdings.len() > PAGE {
        let pages = inv.holdings.len().div_ceil(PAGE);
        let mut pager = actions(tk);
        for (dir, page) in [
            ("previous", s.page.checked_sub(1)),
            ("next", (s.page + 1 < pages).then_some(s.page + 1)),
        ] {
            pager = pager.child(
                button(
                    tk,
                    format!("pm-{dir}"),
                    Variant::Ghost,
                    Size::Xs,
                    None,
                    &label(dir),
                    page.is_some(),
                )
                .on_press(move |app: &mut App| {
                    if let (Some(s), Some(page)) = (&mut st(app).origins, page) {
                        s.page = page;
                    }
                }),
            );
        }
        card = card.child(pager.child(line(tk, format!("{} / {pages}", s.page + 1))));
    }
    Some(card)
}

pub(super) fn scene(app: &mut App) {
    let a = format!("{}:0", "a".repeat(64));
    let b = format!("{}:1", "b".repeat(64));
    let mut session = Session {
        scope: app.expected_scope(),
        generation: app.book_generation,
        ..Default::default()
    };
    session.accept(&json!({"schema_version":1,"snapshot":"fixture","network":"main","omitted_inventory_rows":0,
        "holdings":[{"outpoint":a,"wallet_id":"A","amount_msat":"30000000000"},{"outpoint":b,"wallet_id":"B","amount_msat":"20000000000"}]})).expect("fixture inventory");
    session.toggle(0);
    session.toggle(1);
    session.picks[0].verification = Some("full");
    session.picks[1].verification = Some("none");
    session.accept(&json!({"schema_version":1,"snapshot":"fixture","network":"main",
        "comparison":{"collaborative":false,"pairs":[{"inputs":[a,b],"public_observer":"new_link_possible","owner_history":"different_identity_exposure"}]}})).expect("fixture pair");
    st(app).origins = Some(session);
    st(app).reveal = Some("pm-origins-result".into());
}
