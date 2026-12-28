//! The connections dropdown's list and the card beside it. A few connections are listed one by
//! one, many as one line per kind, so the list never grows past the window. Resting the pointer
//! on a line opens a card next to it with everything known about its servers; the list itself
//! never moves under the pointer. Selected Core nodes also show their current chain progress.

use std::time::Duration;

use rune::{Color, El, Key, KeyEvent, Tx, col, row, text};
use rune_kit::Placement;

use super::Probe;
use super::exposure::{exposed, fact, open};
use super::network::{demo, entry, offline};
use crate::app::App;
use crate::i18n::{t, tc};
use crate::icons as I;
use crate::settings::model::{Backend, Net, protocol_label};
use crate::theme::Tk;
use crate::ui::oneline::{Cut, revealed};
use crate::ui::{dot, ic};
use crate::wallets::checks::masked_name;

/// The kinds of connection, in the order the dropdown lists them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Bitcoin,
    Liquid,
    Lightning,
    BtcPay,
    Exchange,
    Prices,
}
const KINDS: [Kind; 6] = [
    Kind::Bitcoin,
    Kind::Liquid,
    Kind::Lightning,
    Kind::BtcPay,
    Kind::Exchange,
    Kind::Prices,
];
impl Kind {
    fn of(b: &Backend) -> Self {
        let kind = b.kind.as_deref().unwrap_or("").to_lowercase();
        match b.net_kind {
            _ if exchange(&kind) => Self::Exchange,
            _ if kind == "btcpay" => Self::BtcPay,
            Net::Btc => Self::Bitcoin,
            Net::Liquid => Self::Liquid,
            Net::Ln => Self::Lightning,
            Net::Fx => Self::Prices,
        }
    }
    /// Glyph, name, and settings section.
    fn parts(self) -> (&'static rune::Icon, &'static str, &'static str) {
        match self {
            Self::Bitcoin => (&I::BITCOIN, "bitcoin", "bitcoin"),
            Self::Liquid => (&I::DROPLETS, "liquid", "liquid"),
            Self::Lightning => (&I::ZAP, "lightning", "lightning"),
            Self::BtcPay => (&I::RECEIPT, "btcpay", "bitcoin"),
            Self::Exchange => (&I::ARROW_LEFT_RIGHT, "exchange", "bitcoin"),
            Self::Prices => (&I::CHART_LINE, "prices", "market"),
        }
    }
}
/// An exchange account's API. It knows the account, not the wallets.
pub(super) fn exchange(kind: &str) -> bool {
    matches!(
        kind,
        "kraken"
            | "coinbase"
            | "binance"
            | "bitpanda"
            | "bitvavo"
            | "bitstamp"
            | "bitfinex"
            | "bitcoinde"
            | "coinos"
    )
}

/// Up to this many connections are listed one by one.
const FEW: usize = 5;
/// Up to this many wallets are named in the card.
const NAMED: usize = 4;
/// The dropdown's width in rem while its card opens beside it.
const LIST: f32 = 17.0;
/// How long the pointer rests on a line before its card opens. Crossing the next line on the
/// way to the card is shorter and keeps the card.
const REST: Duration = Duration::from_millis(110);

/// One line of the list and the servers its card describes.
struct Line {
    key: String,
    kind: Kind,
    /// Whether the line stands for its kind and not for one server.
    group: bool,
    servers: Vec<Backend>,
}

fn probe<'a>(app: &'a App, b: &Backend) -> Option<&'a Probe> {
    let mut probes = app.shell.probes.iter();
    probes
        .find(|(name, _)| *name == b.id)
        .map(|(_, probe)| probe)
}
fn failed(app: &App, b: &Backend) -> bool {
    matches!(probe(app, b), Some(Probe::Failed(_))) && !offline(app)
}

/// The list's lines: each server while there are few, else one line per kind, those with a
/// failure first.
fn lines(app: &App, list: Vec<Backend>) -> Vec<Line> {
    if list.len() <= FEW {
        let line = |b: Backend| Line {
            key: format!("sh-net-row-{}", b.id),
            kind: Kind::of(&b),
            group: false,
            servers: vec![b],
        };
        return list.into_iter().map(line).collect();
    }
    let mut lines: Vec<Line> = KINDS
        .into_iter()
        .map(|kind| Line {
            key: format!("sh-net-g-{}", kind.parts().1),
            kind,
            group: true,
            servers: list
                .iter()
                .filter(|b| Kind::of(b) == kind)
                .cloned()
                .collect(),
        })
        .filter(|line| !line.servers.is_empty())
        .collect();
    lines.sort_by_key(|line| !line.servers.iter().any(|b| failed(app, b)));
    lines
}

/// How the last check went. Nothing before one: there is no state to show then.
fn mark(app: &App, tk: &Tk, b: &Backend) -> Option<(Color, String)> {
    if offline(app) || demo(app) {
        return None;
    }
    let (color, name) = match probe(app, b)? {
        Probe::Ok if crate::core_status::summary(app, &b.id).is_some() => return None,
        Probe::Ok => (tk.good.text, "healthy"),
        Probe::Failed(_) => (tk.alert.text, "failed"),
        Probe::Waiting | Probe::Running => (tk.muted_fg, "checking"),
    };
    Some((color, t(&format!("chrome:network.health.{name}"))))
}
fn light(tk: &Tk, color: Color) -> El {
    dot(tk.r(0.4375), color)
}
fn small(tk: &Tk, words: String, ink: Color) -> El {
    text(words).font(tk.txs(400.0)).color(ink)
}

fn card_width(tk: &Tk) -> f32 {
    tk.r(22.0)
}
/// The dropdown's width: a name and a dot need little, the card's content under a line more.
pub(super) fn width(app: &App, tk: &Tk) -> f32 {
    let window = app.shell.window_w;
    if beside(app, tk) {
        tk.r(LIST)
    } else {
        tk.r(25.0).min(window - tk.rem)
    }
}
/// Whether the window has room for a card left of the dropdown. Without it (large text in a
/// small window) a press opens the card's content under its line. Before the first layout the
/// window's width is unknown (0).
fn beside(app: &App, tk: &Tk) -> bool {
    let window = app.shell.window_w;
    window <= 0.0 || window >= tk.r(LIST + 4.0) + card_width(tk)
}

/// The dropdown's list, and the card of the line that is open.
pub(super) fn view(app: &App, tk: &Tk, list: Vec<Backend>) -> El {
    let mut out = col().w_full().max_h(tk.r(28.0)).scroll(rune::ScrollSpec {
        stick_bottom: false,
    });
    let beside = beside(app, tk);
    for line in lines(app, list) {
        out = out.child(line.view(app, tk, beside));
        if !beside && line.is_open(app) {
            out = out.child(line.card(app, tk).pl(tk.r(1.5)));
        }
    }
    out
}
/// Mounts the open line's card beside the dropdown, which stays live under it.
pub(super) fn mount(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    if !beside(app, tk) {
        return;
    }
    let lines = lines(app, super::exposure::list(app));
    let Some(line) = lines.into_iter().find(|line| line.is_open(app)) else {
        return;
    };
    let card = line
        .card(app, tk)
        .key("sh-net-card")
        .w(card_width(tk))
        .max_h(tk.r(32.0))
        .padding(super::menu_pad(tk))
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .role("group")
        .label(line.title());
    let card = super::glass_surface(tk, card);
    // Past the dropdown's inset and border, then a small gap.
    let gap = super::menu_pad(tk) + 1.0 + tk.r(0.375);
    layer.push(super::anchored(
        tk,
        card,
        &line.key,
        Placement::LeftStart,
        gap,
    ));
}

impl Line {
    fn is_open(&self, app: &App) -> bool {
        app.shell.net_line.as_deref() == Some(self.key.as_str())
    }
    fn title(&self) -> String {
        match self.servers.as_slice() {
            [only] if !self.group => only.label(),
            _ => t(&format!("chrome:network.kinds.{}", self.kind.parts().1)),
        }
    }

    /// The line's one dot: the last check's worst state, so that a failure never hides. Whose
    /// the servers are is for the card to say.
    fn mark(&self, app: &App, tk: &Tk) -> Option<(Color, String)> {
        let marks = self.servers.iter().filter_map(|b| {
            let rank = match probe(app, b) {
                Some(Probe::Failed(_)) => 0,
                Some(Probe::Ok) => 2,
                _ => 1,
            };
            mark(app, tk, b).map(|mark| (rank, mark))
        });
        marks.min_by_key(|(rank, _)| *rank).map(|(_, mark)| mark)
    }

    /// What the dot means, in words for a screen reader.
    fn says(&self, app: &App, tk: &Tk) -> String {
        let bad = self.servers.iter().filter(|b| failed(app, b)).count();
        let mut parts = vec![self.title()];
        parts.push(match self.servers.as_slice() {
            [only] => fact(app, only),
            servers => crate::format::count(servers.len()),
        });
        if bad > 0 && self.servers.len() > 1 {
            parts.push(tc("chrome:network.checked.unreachable", bad, &[]));
        } else {
            parts.extend(self.mark(app, tk).map(|(_, state)| state));
        }
        if let [b] = self.servers.as_slice() {
            parts.extend(crate::core_status::summary(app, &b.id));
        }
        parts.join(", ")
    }

    fn view(&self, app: &App, tk: &Tk, beside: bool) -> El {
        let (glyph, _, section) = self.kind.parts();
        let is_open = self.is_open(app);
        let mut title = col().w(0.0).grow(1.0).child(
            revealed(self.title(), Cut::Middle)
                .font(tk.tsm(400.0))
                .color(tk.fg),
        );
        if let [b] = self.servers.as_slice()
            && let Some(s) = crate::core_status::summary(app, &b.id)
        {
            title = title.child(small(tk, s, tk.muted_fg).truncate());
        }
        let mut out = entry(tk, self.key.clone())
            .child(ic(glyph, tk.r(1.0), tk.muted_fg))
            .child(title);
        let more = self.servers.len() - 1;
        if more > 0 {
            let more = format!("+{}", crate::format::count(more));
            out = out.child(small(tk, more, tk.muted_fg));
        }
        out = out.children(self.mark(app, tk).map(|(color, _)| light(tk, color)));
        if is_open {
            out = out.fill(tk.muted.alpha(0.5));
        }
        // Only a line that unfolds in place says so.
        if !beside {
            let chevron = if is_open {
                &I::CHEVRON_DOWN
            } else {
                &I::CHEVRON_RIGHT
            };
            out = out.child(ic(chevron, tk.r(0.875), tk.muted_fg));
        }
        let key = self.key.clone();
        let first = card_key(&self.servers[0]);
        // A press opens a server's settings; a kind has several, so it opens the card.
        let settings = (beside && !self.group && !demo(app)).then(|| self.servers[0].clone());
        let hovered = key.clone();
        let focused = key.clone();
        let pressed = key.clone();
        out = out
            .role("button")
            .label(self.says(app, tk))
            .expanded(is_open)
            .focusable(true)
            .on_press(move |a: &mut App| {
                if let Some(b) = &settings {
                    open(a, section, b);
                } else if !beside && a.shell.net_line.as_ref() == Some(&pressed) {
                    a.shell.net_line = None;
                } else {
                    a.shell.net_line = Some(pressed.clone());
                }
            })
            .on_key(move |a: &mut App, ev: &KeyEvent, tx: &mut Tx| {
                if !matches!(ev.key, Key::Right | Key::Left) || !beside {
                    return false;
                }
                a.shell.net_line = Some(key.clone());
                tx.focus(first.clone(), true);
                true
            });
        if !beside {
            return out;
        }
        out.hover_delays(REST, Duration::ZERO)
            .on_hover_change(move |a: &mut App, inside, _: &mut Tx| {
                if inside {
                    a.shell.net_line = Some(hovered.clone());
                }
            })
            .on_focus_change(move |a: &mut App, inside, tx: &mut Tx| {
                if inside && tx.focus_visible() {
                    a.shell.net_line = Some(focused.clone());
                }
            })
    }

    /// The settings section for adding a server of the user's own, where that would keep their
    /// addresses from someone else.
    fn own(&self, app: &App) -> Option<&'static str> {
        let add = match self.kind {
            Kind::Bitcoin => "bitcoin",
            Kind::Liquid => "liquid",
            _ => return None,
        };
        (!demo(app) && self.servers.iter().any(exposed)).then_some(add)
    }

    fn card(&self, app: &App, tk: &Tk) -> El {
        let (_, _, section) = self.kind.parts();
        let mut items: Vec<(String, El)> = Vec::new();
        for b in &self.servers {
            let mut one = server(app, tk, b);
            if !demo(app) {
                let b = b.clone();
                one = one
                    .role("button")
                    .hover(tk.muted.alpha(0.5))
                    .on_press(move |a: &mut App| open(a, section, &b));
            }
            items.push((card_key(b), one));
        }
        if let Some(add) = self.own(app) {
            let words = t("chrome:network.card.own");
            let key = "sh-net-card-own".to_owned();
            let one = entry(tk, key.clone())
                .child(ic(&I::PLUS, tk.r(0.875), tk.fg))
                .child(text(words.clone()).font(tk.tsm(400.0)).color(tk.fg))
                .role("button")
                .label(words)
                .on_press(move |a: &mut App| {
                    a.shell.popup = None;
                    crate::settings::add_own_server(a, add);
                });
            items.push((key, one));
        }
        let keys: Vec<String> = items.iter().map(|(key, _)| key.clone()).collect();
        let mut out = col().w_full();
        for (i, (key, one)) in items.into_iter().enumerate() {
            let near = |i: Option<usize>| i.and_then(|i| keys.get(i)).cloned();
            let (up, down) = (near(i.checked_sub(1)), near(Some(i + 1)));
            let line = self.key.clone();
            out = out.child(one.key(key).focusable(true).on_key(
                move |_: &mut App, ev: &KeyEvent, tx: &mut Tx| {
                    let to = match ev.key {
                        Key::Left | Key::Right => Some(&line),
                        Key::Up => up.as_ref(),
                        Key::Down => down.as_ref(),
                        _ => return false,
                    };
                    if let Some(to) = to {
                        tx.scroll_into_view(to.clone());
                        tx.focus(to.clone(), true);
                    }
                    true
                },
            ));
        }
        out
    }
}

fn card_key(b: &Backend) -> String {
    format!("sh-net-card-{}", b.id)
}

/// The wallets that ask this server: those of the open book by their name alone, and only the
/// first few of many. The privacy mode hides them as it does elsewhere.
fn wallets(app: &App, b: &Backend) -> Option<String> {
    let status = app.snapshot().and_then(|s| s.status.as_ref());
    let book = status
        .and_then(|s| {
            Some(format!(
                "{}/{}/",
                s.workspace.as_ref()?,
                s.profile.as_ref()?
            ))
        })
        .unwrap_or_default();
    let mut names: Vec<String> = b
        .wallet_refs
        .iter()
        .take(NAMED)
        .map(|name| name.strip_prefix(&book).unwrap_or(name))
        .map(|name| masked_name(name, app.prefs.privacy))
        .collect();
    names.dedup();
    let more = b.wallet_refs.len().saturating_sub(NAMED);
    if more > 0 {
        names.push(format!("+{}", crate::format::count(more)));
    }
    if b.is_default {
        names.push(t("chrome:network.card.default"));
    }
    (!names.is_empty()).then(|| names.join(", "))
}

/// Everything known about one server, as labelled lines.
fn server(app: &App, tk: &Tk, b: &Backend) -> El {
    let state = mark(app, tk, b);
    let protocol = match protocol_label(b) {
        "Endpoint" | "Rate provider" => None,
        known => Some(known.to_owned()),
    };
    let proxy = b.proxy.as_ref().and_then(Option::as_ref);
    let proxy = proxy.map(|p| match (p.redacted_route.is_some(), p.port.as_str()) {
        (true, _) | (_, "") => p.host.clone(),
        (_, port) => format!("{}:{port}", p.host),
    });
    let error = match probe(app, b) {
        Some(Probe::Failed(error)) if !offline(app) => Some(error.clone()),
        _ => None,
    };
    let facts = [
        ("server", Some(fact(app, b)), tk.fg, false),
        ("address", Some(b.url.clone()), tk.fg, true),
        ("protocol", protocol, tk.fg, false),
        ("proxy", proxy.filter(|p| !p.is_empty()), tk.fg, true),
        ("wallets", wallets(app, b), tk.fg, false),
        ("error", error, tk.alert.text, false),
    ];
    let mut label = vec![b.label()];
    let mut head = row().w_full().gap(tk.r(0.5)).center_y().child(
        col().w(0.0).grow(1.0).child(
            revealed(b.label(), Cut::Middle)
                .font(tk.tsm(500.0))
                .color(tk.fg),
        ),
    );
    if let Some((color, state)) = state {
        label.push(state.clone());
        head = head
            .child(small(tk, state, tk.muted_fg))
            .child(light(tk, color));
    }
    let mut out = col()
        .w_full()
        .px(tk.r(0.625))
        .py(tk.r(0.5))
        .gap(tk.r(0.25))
        .radius(tk.r(0.625))
        .child(head);
    if let Some(summary) = crate::core_status::summary(app, &b.id) {
        label.push(summary.clone());
        let status = crate::core_status::status(app, tk, &b.id)
            .unwrap_or_else(|| small(tk, summary, tk.fg).wrap());
        out = out.child(status.py(tk.r(0.375)));
    }
    for (name, value, ink, one_line) in facts {
        let Some(value) = value.filter(|value| !value.is_empty()) else {
            continue;
        };
        let name = t(&format!("chrome:network.card.{name}"));
        label.push(format!("{name}: {value}"));
        let value = if one_line {
            revealed(value, Cut::Middle).font(tk.txs(400.0)).color(ink)
        } else {
            small(tk, value, ink).wrap_anywhere()
        };
        out = out.child(
            row()
                .w_full()
                .gap(tk.r(0.5))
                .child(small(tk, name, tk.muted_fg).w(tk.r(4.5)))
                .child(col().w(0.0).grow(1.0).child(value)),
        );
    }
    out.label(label.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, inject, quiet_app};
    use serde_json::{Value, json};

    fn with(servers: &[(&str, &str, &str)]) -> App {
        let mut app = quiet_app();
        let servers: Vec<Value> = servers
            .iter()
            .map(|(name, kind, chain)| {
                json!({"name": name, "kind": kind, "chain": chain, "url": "https://example.org"})
            })
            .collect();
        let id = inject(&mut app, "ui.backends.settings.list", "app.backends");
        let data = json!({ "backends": servers });
        answer(&mut app, &id, "ui.backends.settings.list", data);
        app.pump();
        app
    }
    const MANY: [(&str, &str, &str); 7] = [
        ("a", "electrum", "bitcoin"),
        ("b", "esplora", "bitcoin"),
        ("c", "liquid-esplora", "liquid"),
        ("d", "lnd", "bitcoin"),
        ("e", "btcpay", "bitcoin"),
        ("f", "kraken", ""),
        ("g", "bitpanda", ""),
    ];

    /// Many connections make one line per kind, and the kind with a failure comes first and
    /// says so.
    #[test]
    fn many_connections_make_one_line_per_kind_and_a_failure_comes_first() {
        let mut app = with(&MANY);
        let shape = |app: &App| -> Vec<(&str, usize)> {
            lines(app, super::super::exposure::list(app))
                .iter()
                .map(|line| (line.kind.parts().1, line.servers.len()))
                .collect()
        };
        assert_eq!(
            shape(&app),
            [
                ("bitcoin", 2),
                ("liquid", 1),
                ("lightning", 1),
                ("btcpay", 1),
                ("exchange", 2),
            ]
        );
        app.shell.probes = vec![
            ("a".into(), Probe::Ok),
            ("g".into(), Probe::Failed("no answer".into())),
        ];
        assert_eq!(shape(&app)[0], ("exchange", 2));
        let first = &lines(&app, super::super::exposure::list(&app))[0];
        let words = first.says(&app, &Tk::new(true, 1.0));
        assert!(words.ends_with(&tc("chrome:network.checked.unreachable", 1, &[])));
    }

    /// A line has one dot, whatever it stands for: a failure before a server still being checked,
    /// that before one that answered, and none before a check.
    #[test]
    fn a_line_shows_one_dot_for_the_state_most_worth_knowing() {
        let tk = Tk::new(true, 1.0);
        let names: Vec<String> = (0..10).map(|n| format!("s{n}")).collect();
        let servers: Vec<_> = names
            .iter()
            .map(|n| (n.as_str(), "electrum", "bitcoin"))
            .collect();
        let mut app = with(&servers);
        let color = |line: &Line, app: &App| line.mark(app, &tk).map(|(color, _)| color);
        let mut line = lines(&app, super::super::exposure::list(&app)).remove(0);
        assert_eq!((line.servers.len(), color(&line, &app)), (10, None));
        app.shell.probes = names.iter().map(|n| (n.clone(), Probe::Ok)).collect();
        assert_eq!(color(&line, &app), Some(tk.good.text));
        assert!(
            line.says(&app, &tk)
                .ends_with(&t("chrome:network.health.healthy"))
        );
        app.shell.probes[7].1 = Probe::Running;
        assert_eq!(color(&line, &app), Some(tk.muted_fg));
        // Someone else's server is no alarm: the card says so and offers to add one's own.
        assert_eq!(line.own(&app), None);
        line.servers[4].wallet_refs = vec!["b/p/w".into()];
        assert_eq!(color(&line, &app), Some(tk.muted_fg));
        assert_eq!(line.own(&app), Some("bitcoin"));
        app.shell.probes[9].1 = Probe::Failed("no answer".into());
        assert_eq!(color(&line, &app), Some(tk.alert.text));
    }

    /// The card opens for the open line alone, contacts nothing, and starts closed each time
    /// the dropdown opens.
    #[test]
    fn the_card_belongs_to_the_open_line_and_contacts_nothing() {
        let mut app = with(&MANY[..2]);
        app.sent.clear();
        let tk = Tk::new(true, 1.0);
        let cards = |app: &App| {
            let mut layer = Vec::new();
            mount(app, &tk, &mut layer);
            layer.len()
        };
        app.shell.toggle(super::super::Popup::Network);
        assert_eq!(cards(&app), 0);
        app.shell.net_line = Some("sh-net-row-b".into());
        assert_eq!(cards(&app), 1);
        app.shell.net_line = Some("sh-net-row-gone".into());
        assert_eq!(cards(&app), 0);
        app.shell.net_line = Some("sh-net-row-b".into());
        // No room beside the dropdown: the content goes under the line instead.
        app.shell.window_w = tk.r(40.0);
        assert_eq!(cards(&app), 0);
        app.shell.window_w = 0.0;
        app.shell.toggle(super::super::Popup::Network);
        app.shell.toggle(super::super::Popup::Network);
        assert_eq!(cards(&app), 0);
        assert!(app.sent.is_empty(), "{:?}", app.sent);
    }

    /// Many wallets stay one short line.
    #[test]
    fn many_wallets_are_counted_not_listed() {
        use crate::theme::MASK;
        let mut app = with(&MANY[..1]);
        let mut b = super::super::exposure::list(&app).remove(0);
        assert_eq!(wallets(&app, &b), None);
        b.wallet_refs = (0..9).map(|n| format!("x/y/w{n}")).collect();
        assert_eq!(
            wallets(&app, &b).unwrap(),
            "x/y/w0, x/y/w1, x/y/w2, x/y/w3, +5"
        );
        // Hidden names stay hidden here too, in the card's text and in its label.
        app.prefs.privacy = crate::app::Privacy::HideAll;
        assert_eq!(wallets(&app, &b).unwrap(), format!("{MASK}, +5"));
        app.prefs.privacy = crate::app::Privacy::HideAmounts;
        b.wallet_refs = vec!["x/y/Shop".into(), "x/y/Loan 2 BTC".into()];
        assert_eq!(wallets(&app, &b).unwrap(), format!("x/y/Shop, {MASK}"));
        b.wallet_refs.clear();
        b.is_default = true;
        assert_eq!(wallets(&app, &b), Some(t("chrome:network.card.default")));
    }
}
