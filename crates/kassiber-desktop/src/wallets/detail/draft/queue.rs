//! Local queue. Only the daemon can reconstitute a review from a saved item.
use super::super::signers;
use super::*;
use crate::i18n::tr;
use crate::ui::button::icon_button;

#[derive(Default)]
pub(in crate::wallets::detail) struct State {
    pub(in crate::wallets::detail) saved: Option<Value>,
    pub(super) pending: Option<(Ticket, Action)>,
    pub(super) removing: bool,
    pub(in crate::wallets::detail) failed: bool,
    pub(in crate::wallets::detail) workspace: Value,
    pub(in crate::wallets::detail) tools: super::organize::Tools,
    items: Vec<Value>,
    pub(in crate::wallets::detail) can_send: std::cell::OnceCell<bool>,
    expanded: bool,
    pub(in crate::wallets::detail) held: Value,
}
impl State {
    /// Menu state is polled every frame. Invalidate on inventory, policy or queue changes.
    pub(in crate::wallets::detail) fn can_send(&self, inv: &Value) -> bool {
        *self
            .can_send
            .get_or_init(|| spendable(inv).any(|(op, _)| !self.blocked(op)))
    }
    pub(in crate::wallets::detail) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    /// Keep a count-only projection even when reopening an older draft.
    /// Names, fingerprints and partial PSBTs belong to the transaction.
    pub(in crate::wallets::detail) fn set_saved(&mut self, r: &Value) {
        self.expanded = false;
        self.failed = false;
        self.items = std::iter::once(r)
            .chain(r["others"].as_array().into_iter().flatten())
            .filter_map(Self::project)
            .take(64)
            .collect();
        self.saved = self.items.first().cloned();
        self.removing = false;
    }
    fn project(r: &Value) -> Option<Value> {
        r["revision"].as_str().map(|revision| {
            let count = r["signed_count"]
                .as_u64()
                .or_else(|| r["signed_by"].as_array().map(|v| v.len() as u64));
            let mut item = json!({"revision":revision, "signed_count":count});
            for key in [
                "required",
                "amount_sat",
                "recipient",
                "recipient_count",
                "extra_fee_sat",
                "observed",
                "conflict",
            ] {
                if let Some(value) = r.get(key) {
                    item[key] = value.clone();
                }
            }
            if let Some(id) = r["proposal_txid"].as_str().and_then(signers::txid) {
                item["proposal_txid"] = json!(id);
            }
            if r["conflict"] == true
                && let Some(ids) = r["conflict_txids"].as_array()
            {
                item["conflict_txids"] = json!(
                    ids.iter()
                        .take(128)
                        .filter_map(|v| signers::txid(v.as_str()?))
                        .collect::<std::collections::BTreeSet<_>>()
                );
            }
            if let Some(bump) = r.get("fee_bump") {
                item["fee_bump"] = json!({"txid":bump["txid"],"method":bump["method"]});
            }
            item
        })
    }

    pub(in crate::wallets::detail) fn blocked(&self, point: &str) -> bool {
        self.held.get(point).is_some() || self.locked(point)
    }
    pub(in crate::wallets::detail) fn locked(&self, point: &str) -> bool {
        let coin = &self.workspace["coin"][point];
        coin["locked"] == true
            || self.workspace["collection"][coin["tag"].as_str().unwrap_or("")]["locked"] == true
    }
    pub(super) fn revision(&self) -> Value {
        self.saved
            .as_ref()
            .map(|r| r["revision"].clone())
            .unwrap_or_default()
    }
}
pub(super) enum Action {
    Save(u64),
    Spend(mempool::Selection),
    Organize,
    Resume,
    Discard,
}

pub(super) fn send(a: &mut App, args: Value, action: Action) {
    if !payment_scope(a) || a.wallets.detail.queue.pending.is_some() {
        return;
    }
    let ticket = if matches!(action, Action::Resume)
        && a.prefs.experimental_sharing
        && a.wallets.inbox.complete(&args["revision"])
    {
        let mut args = args;
        args["purpose"] = json!("queue");
        a.send_ticket(peer::PEER, args, TAG)
    } else {
        a.send_ticket(pro::SIGNERS, args, TAG)
    };
    let queue = &mut a.wallets.detail.queue;
    queue.pending = Some((ticket, action));
    queue.removing = false;
    queue.failed = false;
}
impl State {
    pub(in crate::wallets::detail) fn collapse(&mut self) -> bool {
        if self.busy() || !self.expanded {
            return false;
        }
        self.removing = false;
        self.expanded = false;
        self.failed = false;
        true
    }
    fn selected(&self, revision: &str) -> bool {
        self.expanded
            && self
                .saved
                .as_ref()
                .is_some_and(|v| v["revision"] == revision)
    }
}

/// A notification may target any of 64 rows. Bring that revision to the
/// start without changing the order when interacting with the list itself.
pub(in crate::wallets::detail) fn focus(a: &mut App, revision: &str) {
    let q = &mut a.wallets.detail.queue;
    if q.busy() {
        return;
    }
    q.removing = false;
    if let Some(i) = q.items.iter().position(|v| v["revision"] == revision) {
        q.items[..=i].rotate_right(1);
        q.saved = Some(q.items[0].clone());
        q.expanded = true;
        q.failed = false;
    } else {
        q.collapse();
        q.failed = true;
        a.wallets.inbox.invalidate();
        a.toast(
            ToastTone::Warning,
            &t("connections:draft.queueFailed"),
            None,
            None,
        );
    }
}

fn toggle(a: &mut App, revision: &str) {
    if !payment_scope(a) || a.wallets.detail.draft.is_some() {
        return;
    }
    let q = &mut a.wallets.detail.queue;
    if q.busy() {
        return;
    }
    if q.selected(revision) {
        q.collapse();
    } else if let Some(item) = q.items.iter().find(|r| r["revision"] == revision) {
        q.saved = Some(item.clone());
        q.failed = false;
        q.removing = false;
        q.expanded = true;
    }
}

fn resume(a: &mut App, revision: &str) {
    let d = &a.wallets.detail;
    if d.draft.is_some()
        || !d.queue.selected(revision)
        || d.queue.removing
        || d.queue.saved.as_ref().is_none_or(|v| v["conflict"] == true)
    {
        return;
    }
    send(
        a,
        json!({"wallet":d.wallet,"action":"resume","revision":d.queue.revision()}),
        Action::Resume,
    );
}
pub(super) fn discard(a: &mut App, expected: Option<&str>) {
    let d = &a.wallets.detail;
    let rev = if let Some(f) = &d.draft {
        if expected.is_some() || f.outcome != Some(true) || f.saved_revision.is_null() {
            return;
        }
        f.saved_revision.clone()
    } else {
        let rev = d.queue.revision();
        if !d.queue.removing || expected.is_none() || rev.as_str() != expected {
            return;
        }
        rev
    };
    send(
        a,
        json!({"wallet":d.wallet,"action":"discard","revision":rev}),
        Action::Discard,
    );
}

pub(super) fn restore(review: &Value, serial: u64) -> Option<Form> {
    let points = review["outpoints"].as_array()?;
    let amounts = review["input_values_sat"].as_array()?;
    if points.len() != amounts.len()
        || !(1..=MAX_INPUTS).contains(&points.len())
        || !review["review_id"].is_string()
        || (review["confirmation"].is_string() && review["external"] != true)
    {
        return None;
    }
    let selected = points
        .iter()
        .zip(amounts)
        .map(|(op, value)| Some((op.as_str()?.to_owned(), value.as_u64()?)))
        .collect::<Option<std::collections::BTreeMap<_, _>>>()?;
    if selected.len() != points.len() {
        return None;
    }
    let form = Form {
        serial,
        saved_revision: review["revision"].clone(),
        selected,
        resumed_signers: review["signed_by"].clone(),
        review: Some(review.clone()),
        payment: intent::Payment::restore(review)?,
        graph: crate::txdetail::graph::Proposal::from_review(review),
        ..Default::default()
    };
    if form.payment.bump.is_some() && (!same_inputs(&form, review) || form.graph.is_none()) {
        return None;
    }
    Some(form)
}

pub(super) fn on_reply(a: &mut App, r: &Reply) -> bool {
    if !a
        .wallets
        .detail
        .queue
        .pending
        .as_ref()
        .is_some_and(|(t, _)| t.answers(a))
    {
        return false;
    }
    if !payment_scope(a) {
        a.wallets.detail.queue = State::default();
        return true;
    }
    let d = &mut a.wallets.detail;
    let Some((_, action)) = d.queue.pending.take() else {
        return false;
    };
    if let Action::Spend(selection) = action {
        selection.finish(a, r);
        return true;
    }
    if r.error.is_none() && r.data["wallet"] == d.wallet {
        d.queue.can_send.take();
        match action {
            Action::Organize if r.data["workspace"]["revision"].is_i64() => {
                d.queue.workspace = r.data["workspace"].clone();
                d.queue.tools = Default::default();
                d.selected.retain(|p, _| !d.queue.blocked(p));
                if let Some(f) = &mut d.draft {
                    if f.receiving
                        && let Some(r) = &mut f.review
                    {
                        let key = format!("{}/{}", r["branch"], r["index"]);
                        r["label"] = d.queue.workspace["address"][key]["label"].clone();
                    }
                    f.clear_restriction = false;
                    f.own = Default::default();
                    f.quote = Default::default();
                    f.error = None;
                }
                return true;
            }
            Action::Save(serial) if r.data["queued"]["revision"].is_string() => {
                d.queue.set_saved(&r.data["queued"]);
                d.queue.held = r.data["held"].clone();
                if d.draft.as_ref().is_some_and(|f| f.serial == serial) {
                    d.draft = None;
                }
                a.wallets.inbox.invalidate();
                crate::txdetail::proposal_changed(a);
                return true;
            }
            Action::Resume
                if r.data["revision"].is_string()
                    && r.data["revision"] == d.queue.revision()
                    && d.draft.is_none()
                    && !r.data["confirmation"].is_string() =>
            {
                d.dialogs += 1;
                d.draft = restore(&r.data, d.dialogs);

                if d.draft.is_some() {
                    return true;
                }
            }
            Action::Discard if r.data["discarded"] == true => {
                d.queue.set_saved(&r.data["queued"]);
                d.queue.held = r.data["held"].clone();
                a.wallets.inbox.invalidate();
                crate::txdetail::proposal_changed(a);
                return true;
            }
            _ => {}
        }
    }
    if let Action::Save(serial) = action
        && let Some(f) = &mut d.draft
        && f.serial == serial
    {
        f.error = Some(t("connections:draft.queueFailed"));
    }
    if matches!(action, Action::Organize)
        && let Some(f) = &mut d.draft
    {
        f.error = Some(t("connections:advanced.failed"));
    }
    d.queue.failed = true;
    true
}

/// A display-only row. Never insert a proposal into the ledger or its cursor window.
pub(in crate::wallets::detail) struct Entry<'a> {
    item: &'a Value,
    revision: &'a str,
    pub(in crate::wallets::detail) destination: String,
    pub(in crate::wallets::detail) amount: String,
    pub(in crate::wallets::detail) progress: String,
    pub(in crate::wallets::detail) status: String,
    pub(in crate::wallets::detail) expanded: bool,
}

pub(in crate::wallets::detail) fn entries<'a>(
    a: &'a App,
    c: &super::super::Conn,
) -> impl Iterator<Item = Entry<'a>> {
    let q = &a.wallets.detail.queue;
    let visible = super::super::overview::eligible(a, c) && a.wallets.detail.wallet == c.id;
    q.items
        .iter()
        .filter(move |_| visible)
        .filter_map(move |r| {
            let revision = r["revision"].as_str()?;
            let signed = r["signed_count"].as_u64()?;
            let required = r["required"].as_u64()?;
            if !(1..=16).contains(&required) || signed >= required {
                return None;
            }
            let ready = a.prefs.experimental_sharing
                && a.wallets.inbox.complete(&r["revision"])
                && r["conflict"] != true
                && r["observed"] != true;
            let signed = if ready { required } else { signed };
            let progress = if ready {
                t("settings:devices.queueComplete")
            } else {
                tr(
                    "connections:workspace.savedCount",
                    &[
                        ("signed", &signed.to_string()),
                        ("required", &required.to_string()),
                    ],
                )
            };
            let status = if r["conflict"] == true {
                t("connections:workspace.draftConflict")
            } else if r["observed"] == true {
                t("connections:workspace.draftObserved")
            } else {
                let next = t(if ready {
                    "connections:workspace.checkSignatures"
                } else if signed == 0 {
                    "connections:workspace.signDraft"
                } else {
                    "connections:workspace.continueSigning"
                });
                format!("{next} · {signed}/{required}")
            };
            let destination =
                if let Some(bump) = r.get("fee_bump").filter(|b| b["method"] != "spend") {
                    format!(
                        "{} · {}",
                        super::accelerate::method(bump),
                        super::super::txs::short_txid(bump["txid"].as_str()?)
                    )
                } else if let Some(count) = r["recipient_count"].as_u64().filter(|n| *n > 1) {
                    tr(
                        "connections:draft.payeeCount",
                        &[("count", &count.to_string())],
                    )
                } else {
                    crate::ui::address::short(r["recipient"].as_str()?)
                };
            let amount = if let Some(extra) = r["extra_fee_sat"]
                .as_u64()
                .filter(|_| r["fee_bump"]["method"] != "spend")
            {
                format!("+ {}", sats(extra))
            } else {
                let sat = r["amount_sat"].as_u64()?;
                format!("₿ {}.{:08}", sat / 100_000_000, sat % 100_000_000)
            };
            Some(Entry {
                item: r,
                revision,
                destination,
                amount,
                progress,
                status,
                expanded: q.selected(revision),
            })
        })
}

impl Entry<'_> {
    pub(in crate::wallets::detail) fn warning(&self) -> bool {
        self.item["conflict"] == true || self.item["observed"] == true
    }
    pub(in crate::wallets::detail) fn row(&self, a: &App, tk: &Tk, index: usize, last: bool) -> El {
        use crate::ui::table as tb;
        let revision = self.revision.to_owned();
        let label = format!(
            "{} · {} · {} · {} · {}",
            t("connections:workspace.savedProposal"),
            self.destination,
            self.amount,
            self.status,
            self.progress
        );
        tb::interactive(tb::tr(tk, last || self.expanded), tk, self.expanded)
            .key(format!("wd-proposal-{index}"))
            .role("button")
            .label(label)
            .focusable(true)
            .expanded(self.expanded)
            .disabled(a.wallets.detail.queue.busy())
            .on_press(move |a: &mut App| toggle(a, &revision))
    }
    pub(in crate::wallets::detail) fn details(&self, a: &App, tk: &Tk) -> Option<El> {
        if !self.expanded {
            return None;
        }
        let q = &a.wallets.detail.queue;
        let r = self.item;
        let mut panel = col()
            .w_full()
            .px(tk.r(1.))
            .py(tk.r(0.65))
            .gap(tk.r(0.45))
            .border_sides([0., 0., 1., 0.], tk.border)
            .border_layout();
        if let Some(txid) = r["fee_bump"]["txid"].as_str() {
            panel = panel
                .child(ui::label(tk, &t("connections:bump.original")))
                .child(signers::transaction_id(a, tk, 129, txid));
        }
        if (r.get("fee_bump").is_none() || r["fee_bump"]["method"] == "spend")
            && r["recipient_count"].as_u64().unwrap_or(1) == 1
        {
            panel = panel.child(
                crate::ui::address::text(r["recipient"].as_str()?)
                    .wrap()
                    .w_full()
                    .font(tk.txs(440.).mono())
                    .color(tk.fg),
            );
        }
        if r["conflict"] == true {
            panel = panel.child(crate::ui::error_line(tk, t("chrome:signing.conflict")));
            if let Some(ids) = r["conflict_txids"].as_array().filter(|v| !v.is_empty()) {
                let mut list = col().w_full().key("wd-queue-conflicts").gap(tk.r(0.35));
                if ids.len() > 3 {
                    list = list.max_h(tk.r(10.)).scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    });
                }
                for (i, id) in ids.iter().enumerate() {
                    list = list.child(signers::transaction_id(a, tk, i, id.as_str()?));
                }
                panel = panel
                    .child(ui::label(tk, &t("connections:safety.spent")))
                    .child(list);
            }
        }
        if let Some(id) = r["proposal_txid"].as_str()
            && (self.warning() || r["fee_bump"].is_object() || q.items.len() > 1)
        {
            panel = panel
                .child(ui::label(tk, &t("connections:safety.proposal")))
                .child(signers::transaction_id(a, tk, 128, id));
        }
        if r["observed"] == true {
            panel = panel.child(
                ui::helper(tk, &t("connections:workspace.savedObserved")).key("wd-queued-observed"),
            );
        }
        if q.failed {
            panel = panel.child(crate::ui::error_line(
                tk,
                t("connections:draft.queueFailed"),
            ));
        }
        if q.removing {
            panel = panel
                .child(ui::helper(tk, &t("connections:draft.queueWarning")))
                .child(
                    ui::dialog_footer(
                        tk,
                        vec![
                            button(
                                tk,
                                "wd-keep",
                                Variant::Outline,
                                Size::Sm,
                                None,
                                &t("common:actions.cancel"),
                                true,
                            )
                            .on_press(|a: &mut App| {
                                a.wallets.detail.queue.removing = false;
                            }),
                            slider::control(a, tk, slider::Target::Remove),
                        ],
                    )
                    .flex_wrap(),
                );
        }
        if !q.removing {
            let mut actions = row()
                .w_full()
                .center_y()
                .gap(tk.r(0.5))
                .flex_wrap()
                .child(
                    text(self.progress.clone())
                        .font(tk.txs(450.))
                        .color(tk.muted_fg),
                )
                .child(rune::el().grow(1.));
            if q.busy() {
                actions = actions.child(ui::helper(tk, &t("connections:draft.pending")));
            } else {
                let rev = self.revision.to_owned();
                actions = actions.child(
                    icon_button(
                        tk,
                        "wd-remove-request",
                        Variant::Ghost,
                        tk.r(2.),
                        &I::TRASH_2,
                        tk.r(1.),
                        t("connections:draft.removeQueued"),
                    )
                    .on_press(move |a: &mut App| {
                        let q = &mut a.wallets.detail.queue;
                        if q.selected(&rev) && !q.busy() {
                            q.removing = true;
                        }
                    }),
                );
                if r["conflict"] != true {
                    let rev = self.revision.to_owned();
                    actions = actions.child(
                        button(
                            tk,
                            "wd-resume",
                            Variant::Default,
                            Size::Sm,
                            Some(&I::ARROW_RIGHT),
                            &t(if r["observed"] == true {
                                "connections:draft.resume"
                            } else if a.prefs.experimental_sharing
                                && a.wallets.inbox.complete(&r["revision"])
                            {
                                "connections:workspace.checkSignatures"
                            } else {
                                "connections:workspace.reviewAndSign"
                            }),
                            true,
                        )
                        .on_press(move |a: &mut App| resume(a, &rev)),
                    );
                }
            }
            panel = panel.child(actions);
        }
        Some(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Privacy, Route,
        tests::{answer, inject_ticket, quiet_app},
    };

    #[test]
    fn multiple_rows_are_private_revision_bound_and_never_ledger_entries() {
        use crate::wallets::detail::{Read, Tab, current, focus_proposal};
        let mut a = page::tests::payment();
        close(&mut a);
        let c = current(&a).unwrap();
        let d = &mut a.wallets.detail;
        d.policy = signers::Policy::Ready {
            required: 2,
            total: 3,
        };
        d.txs = Read::Ready(vec![json!({"id":"ledger"})]);
        d.queue.set_saved(&json!({"revision":"first","amount_sat":1300,"recipient":"test","required":2,"signed_count":1,
            "others":[{"revision":"second","amount_sat":2200,"recipient_count":4,"required":2,"signed_count":0},
            {"revision":"third","amount_sat":1000,"recipient":"test","required":2,"signed_count":1,"conflict":true}]}));
        assert_eq!(entries(&a, &c).count(), 3);
        assert!(entries(&a, &c).all(|r| !r.expanded));
        assert!(focus_proposal(&mut a, "w", "third"));
        assert_eq!(a.wallets.detail.tab, Tab::Transactions);
        assert!(
            entries(&a, &c)
                .next()
                .is_some_and(|r| r.expanded && r.warning() && r.revision == "third")
        );
        resume(&mut a, "third");
        assert!(a.pending.is_empty());
        toggle(&mut a, "second");
        a.wallets.detail.queue.removing = true;
        toggle(&mut a, "first");
        assert!(!a.wallets.detail.queue.removing);
        discard(&mut a, Some("second"));
        resume(&mut a, "second");
        assert!(a.pending.is_empty());
        assert_eq!(a.wallets.detail.txs.ready().unwrap().len(), 1);
        a.wallets.inbox.applied(&json!(["first"]));
        assert!(entries(&a, &c).any(|e| e.revision == "first"
            && e.status == format!("{} · 2/2", t("connections:workspace.checkSignatures"))));
        a.prefs.privacy = Privacy::HideAmounts;
        assert_eq!(entries(&a, &c).count(), 0);
        a.prefs.privacy = Privacy::Normal;
        a.prefs.experimental_pro = false;
        assert_eq!(entries(&a, &c).count(), 0);
    }

    #[test]
    fn synced_quorum_requires_review_before_import_and_never_asks_to_sign_or_send() {
        let mut a = page::tests::payment();
        a.wallets.detail.draft = None;
        a.wallets.inbox.applied(&json!(["rev"]));
        a.wallets.detail.queue.set_saved(&json!({"revision":"rev","signed_count":1,"required":2,"amount_sat":10000,"recipient":"demo"}));
        let peer = "ui.wallets.peer";
        let (id, ticket) = inject_ticket(&mut a, peer, TAG);
        a.wallets.detail.queue.pending = Some((ticket, Action::Resume));
        answer(
            &mut a,
            &id,
            peer,
            json!({"wallet":"w","revision":"rev","review_id":"r","outpoints":["a:0"],"input_values_sat":[12345],"recipient":"demo","amount_sat":10000,"sat_vb":1,"signed_by":["deadbeef"],"psbt":[1],"sync_partial":[2]}),
        );
        a.pump();
        let f = a.wallets.detail.draft.as_ref().unwrap();
        assert_eq!(f.step(), 1);
        assert!(f.pending.is_none() && f.usb.is_none() && f.slider.idle());
        assert!(a.read(peer).is_none());
        begin_signing(&mut a);
        assert!(
            a.pending
                .values()
                .any(|(_, kind, _)| kind == "ui.wallets.signatures")
        );
        assert!(
            !a.pending
                .values()
                .any(|(_, kind, _)| kind == "ui.wallets.broadcast")
        );
        let f = a.wallets.detail.draft.as_ref().unwrap();
        assert!(f.usb.is_none() && f.slider.idle());
    }

    #[test]
    fn late_save_reply_does_not_close_a_new_dialog() {
        let mut a = quiet_app();
        a.prefs.experimental_pro = true;
        a.route = Route("/connections/w".into());
        a.prefs.privacy = Privacy::Normal;
        let (id, ticket) = inject_ticket(&mut a, pro::SIGNERS, TAG);
        let d = &mut a.wallets.detail;
        d.generation = a.book_generation;
        d.wallet = "w".into();
        d.queue.pending = Some((ticket, Action::Save(1)));
        d.draft = Some(Form {
            serial: 2,
            ..Default::default()
        });
        answer(
            &mut a,
            &id,
            pro::SIGNERS,
            json!({"wallet":"w","queued":{"revision":"saved"}}),
        );
        a.pump();
        assert_eq!(a.wallets.detail.queue.revision(), "saved");
        assert_eq!(a.wallets.detail.draft.as_ref().unwrap().serial, 2);
    }
    #[test]
    fn conflicts_only_project_valid_distinct_transaction_ids() {
        let id = "ab".repeat(32);
        let mut r = json!({"revision":"r","conflict":true,"proposal_txid":"malformed","conflict_txids":[id,id,"untrusted",1]});
        let item = State::project(&r).unwrap();
        assert_eq!(item["conflict_txids"], json!([id]));
        assert!(item.get("proposal_txid").is_none());
        r["conflict"] = json!(false);
        assert!(State::project(&r).unwrap().get("conflict_txids").is_none());
    }

    #[test]
    fn queue_keeps_no_signer_identity_and_still_warns_on_a_changed_key() {
        let mut a = quiet_app();
        a.prefs.experimental_pro = true;
        let mut r = json!({"revision":"x","wallet":"w","review_id":"r","outpoints":["a:0"],
            "input_values_sat":[1234],"recipient":"demo","amount_sat":1000,"sat_vb":1,
            "required":2,"signed_by":["deadbeef"],"names":{"deadbeef":"Finance"},
            "fingerprints":["deadbeef"],"psbt":[1,2,3]});
        let d = &mut a.wallets.detail;
        d.queue.set_saved(&r);
        assert_eq!(
            d.queue.saved.as_ref().unwrap(),
            &json!({"revision":"x","signed_count":1,"required":2,"recipient":"demo","amount_sat":1000})
        );
        d.draft = Some(restore(&r, 1).unwrap());
        leave(&mut a, Leave::Close);
        assert!(a.wallets.detail.draft.is_none());
        a.wallets.detail.draft = Some(restore(&r, 2).unwrap());
        r["signed_by"] = json!(["bb00cc11"]);
        a.wallets.detail.draft.as_mut().unwrap().review = Some(r);
        leave(&mut a, Leave::Close);
        assert!(a.wallets.detail.draft.as_ref().unwrap().leaving.is_some());
    }

    #[test]
    fn resume_always_returns_to_review_without_authorizing_signing() {
        for case in ["current", "masked", "stale", "disabled"] {
            let mut a = quiet_app();
            a.prefs.experimental_pro = case != "disabled";
            a.route = Route("/connections/w".into());
            a.prefs.privacy = if case == "masked" {
                Privacy::HideAll
            } else {
                Privacy::Normal
            };
            let (id, ticket) = inject_ticket(&mut a, pro::SIGNERS, TAG);
            let d = &mut a.wallets.detail;
            d.generation = a.book_generation;
            d.wallet = "w".to_string();
            d.queue.saved =
                Some(json!({"revision":if case == "stale" { "newer" } else { "requested" }}));
            d.queue.pending = Some((ticket, Action::Resume));
            answer(
                &mut a,
                &id,
                pro::SIGNERS,
                json!({"wallet":"w","revision":"requested","review_id":"r","outpoints":["a:0"],"input_values_sat":[1234],
                "recipient":"demo","amount_sat":1000,"sat_vb":1,"signed_by":["deadbeef"]}),
            );
            a.pump();
            assert!(a.read(pro::SIGNERS).is_none());
            if case != "current" {
                assert!(a.wallets.detail.draft.is_none());
                continue;
            }
            let f = a.wallets.detail.draft.as_ref().unwrap();
            assert_eq!(f.saved_revision, "requested");
            assert_eq!(f.selected["a:0"], 1234);
            assert_eq!(f.step(), 1);
            assert!(f.slider.idle() && f.pending.is_none() && f.usb.is_none());
        }
    }
}
