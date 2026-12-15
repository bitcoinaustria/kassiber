//! An invitation is an address, never authorization. Only an explicit
//! Connect starts the guest, and a separate Share releases the reviewed PSBT.
use super::*;
use crate::reports::diag::activity::transfer::{self, Payload};
use crate::{txdetail::graph::sources::offline, wallets::workspace};
use std::{sync::Arc, time::Duration};

pub(super) const PEER: &str = "ui.wallets.peer";

#[derive(Default)]
pub(super) struct Panel {
    sender: bool,
    alias: TextEdit,
    data: Value,
    pending: Option<Ticket>,
    polling: bool,
    next: f64,
    scan: Option<airgap::Scan>,
    paste: Option<Arc<()>>,
    binding: Option<ImportBinding>,
}
impl Panel {
    fn state(&self) -> &str {
        self.data["state"].as_str().unwrap_or("select")
    }
    fn live(&self) -> bool {
        self.data["session"].is_string() && !matches!(self.state(), "sent" | "received")
    }
    fn read_invitation(&mut self, raw: &str) {
        self.paste = None;
        self.scan = None;
        self.data = match destination(raw.trim()) {
            Some(host) => json!({"state":"connect","host":host,"invitation":raw.trim()}),
            None => json!({"state":"invalid"}),
        };
    }
}

// Preview numeric endpoints locally. The daemon additionally enforces the
// selected interface's subnet and parses the endpoint public key.
fn destination(raw: &str) -> Option<&str> {
    let (host, id) = raw.strip_prefix("kassiber-psbt:1:")?.split_once('/')?;
    let (ip, port) = host.split_once(':')?;
    let addr = ip.parse::<std::net::Ipv4Addr>().ok()?;
    let port = port.parse::<u16>().ok()?;
    (addr.is_private()
        && port >= 1024
        && format!("{addr}:{port}") == host
        && id.len() == 64
        && id.bytes().all(|b| b.is_ascii_hexdigit()))
    .then_some(host)
}
fn panel(a: &mut App) -> Option<&mut Panel> {
    a.wallets.detail.draft.as_mut()?.peer.as_mut()
}
fn visible(a: &App) -> bool {
    a.prefs.experimental_sharing && payment_scope(a) && payment_active(a) && !offline(a)
}
fn call(a: &mut App, action: &str, mut args: Value) {
    if !visible(a) {
        return;
    }
    let Some(p) = panel(a) else { return };
    // A background status read cannot swallow an explicit button press.
    if p.pending.is_some() && !p.polling {
        return;
    }
    if p.live() {
        args["session"] = p.data["session"].clone();
    }
    args["wallet"] = json!(a.wallets.detail.wallet);
    args["action"] = json!(action);
    let ticket = a.send_ticket(PEER, args, TAG);
    if let Some(p) = panel(a) {
        p.polling = action == "poll";
        p.pending = Some(ticket);
    }
}

pub(super) fn receive(a: &mut App) {
    if !a.prefs.experimental_sharing {
        return;
    }
    let Some(binding) = ImportBinding::current(a) else {
        return;
    };
    if let Some(f) = &mut a.wallets.detail.draft {
        f.error = None;
        f.peer = Some(Panel {
            binding: Some(binding),
            ..Default::default()
        });
    }
}
pub(super) fn send(a: &mut App) {
    if !a.prefs.experimental_sharing || !payment_scope(a) || !payment_active(a) {
        return;
    }
    let blocked = offline(a);
    let Some(f) = &mut a.wallets.detail.draft else {
        return;
    };
    if !f.exporting
        || f.review.is_none()
        || f.pending.is_some()
        || f.qr.is_some()
        || f.peer.is_some()
        || f.leaving.is_some()
        || f.usb.is_some()
    {
        return;
    }
    f.error = None;
    f.peer = Some(Panel {
        sender: true,
        data: if blocked {
            json!({"state":"offline"})
        } else {
            Value::Null
        },
        ..Default::default()
    });
    call(a, "networks", json!({}));
}
fn invite(a: &mut App, ip: &str) {
    let Some(f) = &a.wallets.detail.draft else {
        return;
    };
    let (Some(p), Some(review)) = (&f.peer, &f.review) else {
        return;
    };
    if p.sender
        && f.exporting
        && p.data["networks"]
            .as_array()
            .is_some_and(|list| list.iter().any(|entry| entry == ip))
    {
        call(
            a,
            "invite",
            json!({"local":ip,"review_id":review["review_id"]}),
        );
    }
}
fn connect(a: &mut App) {
    let Some(p) = panel(a).filter(|p| !p.sender && p.state() == "connect") else {
        return;
    };
    let invitation = p.data["invitation"].clone();
    call(a, "join", json!({"invitation":invitation}));
}
fn confirm(a: &mut App, shown: &str) {
    if panel(a).is_some_and(|p| p.state() == "compare" && p.data["code"] == shown && p.live()) {
        call(a, "confirm", json!({"code":shown}));
    }
}
pub(super) fn share(a: &mut App, args: Value) {
    if let Some(f) = &a.wallets.detail.draft
        && f.exporting
        && f.peer
            .as_ref()
            .is_some_and(|p| p.sender && p.state() == "ready" && p.live())
    {
        call(a, "share", args);
    }
}
fn inspect(a: &mut App) {
    if !visible(a) {
        return;
    }
    let Some(f) = &mut a.wallets.detail.draft else {
        return;
    };
    if !f
        .peer
        .as_ref()
        .is_some_and(|p| !p.sender && p.state() == "received")
    {
        return;
    }
    if let Some(p) = f.peer.take()
        && let Some(binding) = p.binding
    {
        binding.finish(a, || exchange::decode_text(p.data["psbt"].as_str()?));
    }
}
pub(super) fn dismiss(a: &mut App) -> bool {
    let Some(p) = a.wallets.detail.draft.as_mut().and_then(|f| f.peer.take()) else {
        return false;
    };
    if p.live() && payment_scope(a) {
        a.send_ticket(
            PEER,
            json!({"action":"cancel","wallet":a.wallets.detail.wallet,"session":p.data["session"]}),
            TAG,
        );
    }
    true
}
pub(super) fn reply(a: &mut App, r: &Reply) -> bool {
    if !a
        .wallets
        .detail
        .draft
        .as_ref()
        .and_then(|f| f.peer.as_ref())
        .and_then(|p| p.pending.as_ref())
        .is_some_and(|ticket| ticket.answers(a))
    {
        return false;
    }
    if !visible(a) {
        dismiss(a);
        return true;
    }
    let valid = r.kind == PEER && r.error.is_none() && r.data["wallet"] == a.wallets.detail.wallet;
    let next = a.clock + 0.4;
    if let Some(p) = panel(a) {
        p.pending = None;
        p.polling = false;
        p.next = next;
        if valid && (!p.live() || p.data["session"] == r.data["session"]) {
            let event = Payload::Psbt.completed(
                p.state(),
                r.data["state"].as_str().unwrap_or_default(),
                &p.alias.text,
            );
            p.data = r.data.clone();
            if let Some(event) = event {
                transfer::record(a, event);
            }
        } else {
            p.data = json!({"state":"failed"});
        }
    }
    true
}
pub(super) fn poll(a: &mut App, tx: &mut Tx) -> bool {
    if !a.prefs.experimental_sharing || !payment_scope(a) || !payment_active(a) {
        return dismiss(a);
    }
    let now = a.clock;
    let blocked = offline(a);
    let Some(p) = panel(a) else { return false };
    if blocked {
        if p.live() || p.pending.is_some() || p.scan.is_some() {
            return dismiss(a);
        }
        return false;
    }
    if let Some(scan) = &mut p.scan {
        let (changed, bytes) = scan.poll(airgap::Purpose::Invitation);
        if let Some(raw) = bytes {
            p.read_invitation(std::str::from_utf8(&raw).unwrap_or_default());
        }
        return changed;
    }
    if p.live() {
        tx.wake_after(Duration::from_millis(410));
        if now >= p.next && p.pending.is_none() {
            call(a, "poll", json!({}));
        }
    }
    false
}
fn paste(a: &mut App, tx: &mut Tx) {
    if !visible(a) {
        return;
    }
    let Some(p) = panel(a).filter(|p| !p.sender && matches!(p.state(), "select" | "invalid"))
    else {
        return;
    };
    let token = Arc::new(());
    p.paste = Some(token.clone());
    tx.read_clipboard(move |a: &mut App, data, _| {
        if visible(a)
            && let Some(p) = panel(a)
            && p.paste.as_ref().is_some_and(|v| Arc::ptr_eq(v, &token))
        {
            p.read_invitation(data.text());
        }
    });
}
fn scan(a: &mut App) {
    if visible(a)
        && let Some(p) = panel(a).filter(|p| !p.sender && matches!(p.state(), "select" | "invalid"))
    {
        p.paste = None;
        p.scan = Some(airgap::Scan::start());
    }
}
fn copy(a: &mut App, tx: &mut Tx) {
    if visible(a)
        && let Some(p) = panel(a).filter(|p| p.state() == "inviting")
        && let Some(raw) = p.data["invitation"].as_str()
    {
        let value = raw.to_owned();
        crate::osleaks::clipboard::copy(a, tx, value);
        a.toast(
            ToastTone::Success,
            &t("connections:peer.copied"),
            None,
            None,
        );
    }
}

pub(super) fn view(a: &App, tk: &Tk, p: &Panel) -> El {
    use crate::ui::ic;
    let data = &p.data;
    let state = if p.pending.is_some() && !p.polling {
        if p.state() == "ready" {
            "sending"
        } else {
            "starting"
        }
    } else {
        p.state()
    };
    let mut bar = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.6))
        .child(ic(&I::NETWORK, tk.r(1.1), tk.chart_btc))
        .child(
            workspace::heading(
                tk,
                &t(if p.sender {
                    "connections:peer.invite"
                } else {
                    "connections:peer.receive"
                }),
            )
            .grow(1.)
            .w(0.),
        );
    if let Some(n) = data["seconds"]
        .as_u64()
        .filter(|_| !matches!(state, "received" | "sent"))
    {
        bar = bar.child(
            text(format!("{}:{:02}", n / 60, n % 60))
                .font(tk.tsm(550.).mono())
                .color(tk.muted_fg),
        );
    }
    let mut card = ui::card(tk).padding(tk.r(1.1)).gap(tk.r(0.9)).child(bar);
    if let Some(book) = a
        .snapshot()
        .and_then(|s| s.status.as_ref())
        .and_then(|status| status.profile.as_ref())
    {
        card = card.child(ui::helper(
            tk,
            &format!("{} · {}", t("connections:peer.book"), book),
        ));
    }
    card = card.child(workspace::divider(tk));
    let help = |key| ui::helper(tk, &t(key));
    let action = |key: &str, icon, title| {
        button(
            tk,
            key,
            Variant::Default,
            Size::Sm,
            Some(icon),
            &t(title),
            true,
        )
        .w_full()
    };
    if state == "offline" || offline(a) && data["seconds"].is_null() {
        return card.child(help("connections:peer.offline"));
    }
    if let Some(scan) = &p.scan {
        return card.child(scan.panel(tk));
    }
    match state {
        "select" if p.sender => {
            let Some(list) = data["networks"].as_array() else {
                return card.child(help("connections:peer.starting"));
            };
            if list.is_empty() {
                return card.child(help("connections:peer.noLan"));
            }
            card = card.child(help("connections:peer.select"));
            for (i, ip) in list.iter().filter_map(Value::as_str).enumerate() {
                let value = ip.to_owned();
                card = card.child(
                    page::choice(
                        tk,
                        format!("wd-peer-net-{i}"),
                        &I::WIFI,
                        &t("connections:peer.create"),
                        ip,
                    )
                    .on_press(move |a: &mut App| invite(a, &value)),
                );
            }
            card
        }
        "select" | "invalid" => {
            if state == "invalid" {
                card = card.child(crate::ui::error_line(tk, t("connections:peer.invalid")));
            }
            card.child(help("connections:peer.get"))
                .child(
                    page::choice(
                        tk,
                        "wd-peer-scan".into(),
                        &I::SCAN_LINE,
                        &t("connections:peer.scan"),
                        "QR",
                    )
                    .on_press(scan),
                )
                .child(
                    page::choice(
                        tk,
                        "wd-peer-paste".into(),
                        &I::CLIPBOARD_LIST,
                        &t("connections:peer.paste"),
                        "",
                    )
                    .on_press(paste),
                )
        }
        "connect" => card
            .child(help("connections:peer.destination"))
            .child(
                text(data["host"].as_str().unwrap_or_default().to_owned())
                    .font(tk.tlg(550.).mono())
                    .color(tk.fg),
            )
            .child(
                action("wd-peer-join", &I::LINK_2, "connections:peer.connect").on_press(connect),
            ),
        "inviting" => {
            if let Some(raw) = data["invitation"].as_str()
                && let Some(qr) = exchange::Frames::address(tk, raw)
            {
                card = card.child(row().w_full().center().child(qr));
            }
            card.child(help("connections:peer.instructions")).child(
                button(
                    tk,
                    "wd-peer-copy",
                    Variant::Outline,
                    Size::Sm,
                    Some(&I::COPY),
                    &t("connections:peer.copy"),
                    true,
                )
                .w_full()
                .on_press(copy),
            )
        }
        "compare" => {
            let shown = data["code"].as_str().unwrap_or_default().to_owned();
            card = card.child(workspace::heading(tk, &t("connections:peer.compare")));
            let mut digits = row().w_full().center().gap(tk.r(0.5)).py(tk.r(0.45));
            for group in shown.split_whitespace() {
                digits = digits.child(
                    col()
                        .fill(tk.muted)
                        .radius(tk.r(0.5))
                        .padding(tk.r(0.65))
                        .child(
                            text(group.to_owned())
                                .font(tk.txl(600.).mono())
                                .color(tk.fg),
                        ),
                );
            }
            card = card.child(digits).child(help("connections:peer.match"));
            if !a.prefs.hide_sensitive() {
                let label = t("review:activity.deviceName");
                card = card
                    .child(
                        ui::field_frame(tk, "wd-peer-alias")
                            .h(tk.r(2.25))
                            .center_y()
                            .child(
                                rune::text_input(&p.alias, tk.tsm(400.))
                                    .key("wd-peer-alias-field")
                                    .single_line()
                                    .px(tk.r(0.75))
                                    .min_w(0.)
                                    .grow(1.)
                                    .color(tk.fg)
                                    .caret(tk.fg, tk.primary.alpha(0.3))
                                    .label(label.clone())
                                    .placeholder(label, tk.muted_fg)
                                    .on_edit_opt(|a: &mut App| {
                                        Some(
                                            &mut panel(a).filter(|p| p.state() == "compare")?.alias,
                                        )
                                    }),
                            ),
                    )
                    .child(help("review:activity.nameHint"));
            }
            card.child(
                action(
                    "wd-peer-confirm",
                    &I::SHIELD_CHECK,
                    "connections:peer.confirm",
                )
                .on_press(move |a: &mut App| confirm(a, &shown)),
            )
            .child(
                button(
                    tk,
                    "wd-peer-reject",
                    Variant::Outline,
                    Size::Sm,
                    Some(&I::LINK_2_OFF),
                    &t("connections:peer.reject"),
                    true,
                )
                .w_full()
                .on_press(back),
            )
        }
        "ready" => card.child(help("connections:peer.ready")).child(
            action(
                "wd-peer-share",
                &I::ARROW_UP_RIGHT,
                "connections:peer.share",
            )
            .on_press(|a: &mut App| request(a, Action::Share)),
        ),
        "received" => card.child(help("connections:peer.received")).child(
            action(
                "wd-peer-inspect",
                &I::SHIELD_CHECK,
                if p.binding.as_ref().is_some_and(|b| !b.id.is_empty()) {
                    "connections:peer.merge"
                } else {
                    "connections:peer.inspect"
                },
            )
            .on_press(inspect),
        ),
        "sent" => card
            .child(workspace::heading(tk, &t("connections:peer.sent")))
            .child(help("connections:peer.delivered")),
        "waiting" | "sending" | "starting" => card.child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.7))
                .child(crate::ui::loading(tk.r(1.2), tk.muted_fg))
                .child(
                    help(match state {
                        "waiting" if p.sender => "connections:peer.waitOther",
                        "waiting" => "connections:peer.waitFile",
                        "sending" => "connections:peer.sending",
                        _ => "connections:peer.starting",
                    })
                    .w(0.)
                    .grow(1.),
                ),
        ),
        _ => card.child(crate::ui::error_line(tk, t("connections:peer.failed"))),
    }
}

// Offline scenes have neither a live session nor an actionable challenge.
pub(in crate::wallets::detail) fn scene_peer(a: &mut App, compare: bool) {
    if let Some(f) = &mut a.wallets.detail.draft {
        f.peer = Some(Panel {
            sender: true,
            data: if compare {
                json!({"state":"compare","code":"E8F2 7BC4 131A","seconds":256})
            } else {
                json!({"state":"inviting","invitation":format!("kassiber-psbt:1:192.168.10.24:52731/{}","ab".repeat(32)),"seconds":276})
            },
            ..Default::default()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use page::tests::{offline as go_offline, payment};

    #[test]
    fn pro_alone_cannot_open_an_exchange() {
        let mut a = payment();
        super::super::scene(&mut a, 4);
        a.prefs.experimental_sharing = false;
        send(&mut a);
        receive(&mut a);
        assert!(panel(&mut a).is_none() && a.pending.is_empty());
    }
    #[test]
    fn opening_export_and_receiving_an_invitation_do_not_connect() {
        let mut a = payment();
        super::super::scene(&mut a, 4);
        let mut items = Vec::new();
        exchange::menu(
            &a.tk(),
            a.wallets.detail.draft.as_ref().unwrap(),
            true,
            &mut items,
            &mut Vec::new(),
        );
        assert!(a.pending.is_empty());
        back(&mut a);
        receive(&mut a);
        assert!(ImportBinding::current(&a).is_none());
        let ticket = format!("kassiber-psbt:1:192.168.10.2:40000/{}", "ab".repeat(32));
        let raw = airgap::Collector::default()
            .push(&ticket, airgap::Purpose::Invitation)
            .unwrap()
            .unwrap();
        panel(&mut a)
            .unwrap()
            .read_invitation(std::str::from_utf8(&raw).unwrap());
        assert_eq!(panel(&mut a).unwrap().state(), "connect");
        assert!(a.pending.is_empty());
        connect(&mut a);
        assert_eq!(a.pending.len(), 1);
        back(&mut a);
        assert!(panel(&mut a).is_none());
        assert!(ImportBinding::current(&a).is_some());
    }

    #[test]
    fn replies_are_owned_by_the_visible_exchange_and_not_cached() {
        use crate::app::tests::{answer, inject_ticket};
        let mut a = payment();
        receive(&mut a);
        let (id, ticket) = inject_ticket(&mut a, PEER, TAG);
        panel(&mut a).unwrap().pending = Some(ticket);
        answer(
            &mut a,
            &id,
            PEER,
            json!({"wallet":"w","session":"a","state":"compare","code":"E8F2 7BC4 131A"}),
        );
        a.pump();
        assert_eq!(panel(&mut a).unwrap().state(), "compare");
        assert!(!a.reads.contains_key(PEER));
        let (id, ticket) = inject_ticket(&mut a, PEER, TAG);
        panel(&mut a).unwrap().pending = Some(ticket);
        answer(
            &mut a,
            &id,
            PEER,
            json!({"wallet":"w","session":"other","state":"received","psbt":"rejected"}),
        );
        a.pump();
        assert_eq!(panel(&mut a).unwrap().state(), "failed");
        assert!(!a.reads.contains_key(PEER));
        back(&mut a);
        receive(&mut a);
        let (id, ticket) = inject_ticket(&mut a, PEER, TAG);
        panel(&mut a).unwrap().pending = Some(ticket);
        back(&mut a);
        receive(&mut a);
        answer(
            &mut a,
            &id,
            PEER,
            json!({"wallet":"w","session":"a","state":"received","psbt":"stale"}),
        );
        a.pump();
        assert_eq!(panel(&mut a).unwrap().state(), "select");
        assert!(!a.reads.contains_key(PEER));
        assert_eq!(transfer::recent(&a).count(), 0);
        let (id, ticket) = inject_ticket(&mut a, PEER, TAG);
        let p = panel(&mut a).unwrap();
        p.pending = Some(ticket);
        p.data = json!({"state":"waiting","session":"current"});
        answer(
            &mut a,
            &id,
            PEER,
            json!({"wallet":"w","session":"current","state":"received","psbt":"test"}),
        );
        a.pump();
        assert_eq!(transfer::recent(&a).count(), 1);
        assert!(!a.reads.contains_key(PEER));
    }

    #[test]
    fn joining_never_resolves_urls_or_public_hosts_and_respects_offline() {
        let mut a = payment();
        receive(&mut a);
        for host in [
            "example.org:4555",
            "192.168.1.1:80",
            "8.8.8.8:1234",
            "127.0.0.1:1234",
            "10.0.0.2:04000",
            "10.0.0.2:1234/path",
        ] {
            panel(&mut a)
                .unwrap()
                .read_invitation(&format!("kassiber-psbt:1:{host}/{}", "ad".repeat(32)));
            assert_eq!(panel(&mut a).unwrap().state(), "invalid");
            connect(&mut a);
        }
        go_offline(&mut a);
        back(&mut a);
        super::super::scene(&mut a, 4);
        send(&mut a);
        assert!(a.pending.is_empty());
    }
    #[test]
    fn a_changed_book_or_challenge_cannot_confirm_or_release_a_proposal() {
        let mut a = payment();
        super::super::scene(&mut a, 4);
        scene_peer(&mut a, true);
        panel(&mut a).unwrap().data["session"] = json!("first");
        confirm(&mut a, "different");
        share(&mut a, json!({}));
        assert!(a.pending.is_empty());
        a.book_generation += 1;
        confirm(&mut a, "E8F2 7BC4 131A");
        panel(&mut a).unwrap().data["state"] = json!("ready");
        share(&mut a, json!({}));
        assert!(a.pending.is_empty());
    }

    #[test]
    fn only_a_current_import_can_consume_the_incoming_bytes() {
        let mut a = payment();
        receive(&mut a);
        panel(&mut a).unwrap().data = json!({"state":"received","psbt":"invalid"});
        a.wallets.detail.draft.as_mut().unwrap().serial += 1;
        inspect(&mut a);
        assert!(a.wallets.detail.draft.as_ref().unwrap().error.is_none());
        receive(&mut a);
        panel(&mut a).unwrap().data = json!({"state":"received","psbt":"invalid"});
        inspect(&mut a);
        assert!(a.wallets.detail.draft.as_ref().unwrap().error.is_some());
        assert!(a.pending.is_empty());
    }
}
