//! The connections dropdown's list and the card beside it. A few connections are listed one by
//! one, many as one line per kind, so the list never grows past the window. Resting the pointer
//! on a line opens a card next to it with everything known about its servers; the list itself
//! never moves under the pointer. All of it is read from saved settings and the last check.

use std::time::Duration;

use rune::{Color, El, Key, KeyEvent, Tx, col, row, text};
use rune_kit::Placement;

use super::Probe;
use super::exposure::{fact, open};
use super::network::{demo, entry, offline};
use crate::app::App;
use crate::i18n::{t, tc};
use crate::icons as I;
use crate::settings::model::{Backend, Net, protocol_label};
use crate::theme::Tk;
use crate::ui::oneline::{Cut, revealed};
use crate::ui::{dot, ic};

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
            Self::Lightning => (&I::ZAP, "lightning", "bitcoin"),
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
/// Up to this many servers of a kind show a dot each. More share one dot and a count.
const DOTS: usize = 2;
/// Up to this many wallets are named in the card.
const NAMED: usize = 4;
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
/// Whether the window has room for a card left of the dropdown. Without it (large text in a
/// small window) a press opens the card's content under its line.
fn beside(app: &App, tk: &Tk) -> bool {
    let window = app.shell.window_w;
    window <= 0.0 || window >= tk.r(25.0 + 4.0) + card_width(tk)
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
            out = out.child(line.card(app, tk).pl(tk.r(1.625)));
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
            [only] if !self.group => only.name.clone(),
            _ => t(&format!("chrome:network.kinds.{}", self.kind.parts().1)),
        }
    }

    /// What the line says beside or under its title, and whether that is a warning.
    fn caption(&self, app: &App) -> (String, bool) {
        let foreign = self.servers.iter().filter(|b| fact(app, b).1).count();
        match self.servers.as_slice() {
            [only] if !self.group => fact(app, only),
            _ if foreign > 0 => (tc("chrome:network.exposure.among", foreign, &[]), true),
            // The failure takes the names' place.
            servers if servers.iter().any(|b| failed(app, b)) => (String::new(), false),
            servers => {
                let names: Vec<&str> = servers.iter().map(|b| b.name.as_str()).collect();
                (names.join(", "), false)
            }
        }
    }

    /// The dots at the line's end, the worst state first so that no failure hides, and how many
    /// more servers the only dot of a long line stands for.
    fn dots(&self, app: &App, tk: &Tk) -> (Vec<Color>, usize) {
        let mut servers: Vec<&Backend> = self.servers.iter().collect();
        servers.sort_by_key(|b| match probe(app, b) {
            Some(Probe::Failed(_)) => 0,
            Some(Probe::Ok) => 2,
            _ => 1,
        });
        let marks = servers.into_iter().filter_map(|b| mark(app, tk, b));
        let mut dots: Vec<Color> = marks.map(|(color, _)| color).collect();
        let all = dots.len();
        if all > DOTS {
            dots.truncate(1);
        }
        let more = all - dots.len();
        (dots, more)
    }

    /// The states at the line's end: words only for what is not as it should be.
    fn states(&self, app: &App, tk: &Tk) -> (Vec<El>, String) {
        let marks: Vec<(Color, String)> = self
            .servers
            .iter()
            .filter_map(|b| mark(app, tk, b))
            .collect();
        let bad = self.servers.iter().filter(|b| failed(app, b)).count();
        let words = match (bad, marks.first()) {
            (0, Some((_, state))) if !self.group => state.clone(),
            (0, _) => String::new(),
            _ if !self.group => t("chrome:network.health.failed"),
            (n, _) => tc("chrome:network.checked.unreachable", n, &[]),
        };
        let mut out = Vec::new();
        let healthy = |b: &Backend| probe(app, b) == Some(&Probe::Ok);
        if !words.is_empty() && !self.servers.iter().all(healthy) {
            let ink = if bad > 0 { tk.alert.text } else { tk.muted_fg };
            out.push(small(tk, words.clone(), ink));
        }
        if marks.len() == self.servers.len() {
            let (dots, more) = self.dots(app, tk);
            let dots = dots.into_iter().map(|color| light(tk, color));
            let mut group = row().gap(tk.r(0.25)).center_y().children(dots);
            if more > 0 {
                let more = format!("+{}", crate::format::count(more));
                group = group.child(small(tk, more, tk.muted_fg));
            }
            out.push(group);
        } else if self.servers.len() > 1 {
            let count = crate::format::count(self.servers.len());
            out.push(small(tk, count, tk.muted_fg));
        }
        (out, words)
    }

    fn view(&self, app: &App, tk: &Tk, beside: bool) -> El {
        let (glyph, _, section) = self.kind.parts();
        let is_open = self.is_open(app);
        let title = self.title();
        let (caption, warns) = self.caption(app);
        let (states, state) = self.states(app, tk);
        let label: Vec<String> = [title.clone(), caption.clone(), state]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect();
        let ink = if warns { tk.warn.text } else { tk.muted_fg };
        let mut out = entry(tk, self.key.clone()).child(ic(glyph, tk.r(1.0), tk.muted_fg));
        out = if self.group {
            out.child(text(title).font(tk.tsm(500.0)).color(tk.fg).single_line())
                .child(small(tk, caption, ink).truncate().w(0.0).grow(1.0))
        } else {
            out.child(
                col()
                    .w(0.0)
                    .grow(1.0)
                    .gap(tk.r(0.125))
                    .child(
                        revealed(title, Cut::Middle)
                            .font(tk.tsm(500.0))
                            .color(tk.fg),
                    )
                    .child(small(tk, caption, ink).truncate()),
            )
        };
        if is_open {
            out = out.fill(tk.muted.alpha(0.5));
        }
        let chevron = if beside || !is_open {
            &I::CHEVRON_RIGHT
        } else {
            &I::CHEVRON_DOWN
        };
        let key = self.key.clone();
        let first = card_key(&self.servers[0]);
        // A press opens a server's settings; a kind has several, so it opens the card.
        let settings = beside && !self.group && !demo(app);
        let hovered = key.clone();
        let focused = key.clone();
        let pressed = key.clone();
        out = out
            .children(states)
            .child(ic(chevron, tk.r(0.875), tk.muted_fg))
            .role("button")
            .label(label.join(", "))
            .expanded(is_open)
            .focusable(true)
            .on_press(move |a: &mut App| {
                if settings {
                    open(a, section);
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

    fn card(&self, app: &App, tk: &Tk) -> El {
        let mut out = col().w_full();
        for (i, b) in self.servers.iter().enumerate() {
            let key = card_key(b);
            let near = |i: Option<usize>| i.and_then(|i| self.servers.get(i)).map(card_key);
            let (up, down) = (near(i.checked_sub(1)), near(Some(i + 1)));
            let line = self.key.clone();
            let mut one = server(app, tk, b).key(key);
            if !demo(app) {
                let (_, _, section) = self.kind.parts();
                one = one
                    .role("button")
                    .hover(tk.muted.alpha(0.5))
                    .on_press(move |a: &mut App| open(a, section));
            }
            out = out.child(one.focusable(true).on_key(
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
/// first few of many.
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
        .map(|name| name.strip_prefix(&book).unwrap_or(name).to_owned())
        .collect();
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
    let (whose, warns) = fact(app, b);
    let state = mark(app, tk, b);
    let protocol = match protocol_label(b) {
        "Endpoint" | "Rate provider" => None,
        known => Some(known.to_owned()),
    };
    let proxy = b.proxy.as_ref().and_then(Option::as_ref);
    let proxy = proxy.map(|p| match (p.redacted, p.port.as_str()) {
        (true, _) | (_, "") => p.host.clone(),
        (_, port) => format!("{}:{port}", p.host),
    });
    let error = match probe(app, b) {
        Some(Probe::Failed(error)) if !offline(app) => Some(error.clone()),
        _ => None,
    };
    let ink = if warns { tk.warn.text } else { tk.fg };
    let facts = [
        ("server", Some(whose), ink, false),
        ("address", Some(b.url.clone()), tk.fg, true),
        ("protocol", protocol, tk.fg, false),
        ("proxy", proxy.filter(|p| !p.is_empty()), tk.fg, true),
        ("wallets", wallets(app, b), tk.fg, false),
        ("error", error, tk.alert.text, false),
    ];
    let mut label = vec![b.name.clone()];
    let mut head = row().w_full().gap(tk.r(0.5)).center_y().child(
        col().w(0.0).grow(1.0).child(
            revealed(b.name.clone(), Cut::Middle)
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
        let (_, words) = first.states(&app, &Tk::new(true, 1.0));
        assert_eq!(words, tc("chrome:network.checked.unreachable", 1, &[]));
    }

    /// A line never shows more than two dots: a longer one shows its worst state and a count.
    #[test]
    fn a_line_shows_two_dots_at_most_and_the_worst_state_first() {
        let app = &mut with(&[]);
        let tk = Tk::new(true, 1.0);
        let names: Vec<String> = (0..10).map(|n| format!("s{n}")).collect();
        let servers: Vec<_> = names
            .iter()
            .map(|n| (n.as_str(), "electrum", "bitcoin"))
            .collect();
        let list = super::super::exposure::list(&with(&servers));
        let line = |n: usize| Line {
            key: String::new(),
            kind: Kind::Bitcoin,
            group: true,
            servers: list[..n].to_vec(),
        };
        assert_eq!(line(10).dots(app, &tk), (vec![], 0));
        app.shell.probes = names.iter().map(|n| (n.clone(), Probe::Ok)).collect();
        let good = tk.good.text;
        assert_eq!(line(1).dots(app, &tk), (vec![good], 0));
        assert_eq!(line(2).dots(app, &tk), (vec![good, good], 0));
        assert_eq!(line(3).dots(app, &tk), (vec![good], 2));
        assert_eq!(line(10).dots(app, &tk), (vec![good], 9));
        app.shell.probes[1].1 = Probe::Failed("no answer".into());
        assert_eq!(line(2).dots(app, &tk), (vec![tk.alert.text, good], 0));
        assert_eq!(line(10).dots(app, &tk), (vec![tk.alert.text], 9));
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
        let app = with(&MANY[..1]);
        let mut b = super::super::exposure::list(&app).remove(0);
        assert_eq!(wallets(&app, &b), None);
        b.wallet_refs = (0..9).map(|n| format!("x/y/w{n}")).collect();
        assert_eq!(
            wallets(&app, &b).unwrap(),
            "x/y/w0, x/y/w1, x/y/w2, x/y/w3, +5"
        );
        b.wallet_refs.clear();
        b.is_default = true;
        assert_eq!(wallets(&app, &b), Some(t("chrome:network.card.default")));
    }
}
