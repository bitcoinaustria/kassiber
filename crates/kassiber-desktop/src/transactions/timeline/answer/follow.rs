//! "Follow the coins": where a sent payment went after it left the book. The
//! core plans the lookup without sending anything and names the server. The
//! card says so, and only its button starts the lookup.
use super::*;
use crate::ui::address;

pub(super) const TAG: &str = "txs.timeline.answer.follow";
const PLAN: &str = "ui.chain_analysis.follow.plan";
const START: &str = "ui.chain_analysis.follow.start";
const JOB: &str = "ui.chain_analysis.jobs.get";
const CANCEL: &str = "ui.chain_analysis.jobs.cancel";
/// Seconds between two looks at a running lookup.
const PACE: f64 = 0.4;

/// One lookup, from its plan to what it found.
#[derive(Default)]
pub(super) struct Trail {
    ticket: Option<Ticket>,
    /// None: as far as the core looks by default.
    hops: Option<i64>,
    /// Asked for a new look, so the kept answer is not wanted.
    anew: bool,
    plan: Option<Value>,
    /// The lookup under way in the core, and when to ask about it next. It
    /// goes on without the card, and the core keeps what it finds.
    job: Option<(String, f64)>,
    found: Option<Value>,
}

impl Trail {
    fn list(&self, key: &str) -> &[Value] {
        let found = self.found.as_ref().and_then(|f| f[key].as_array());
        found.map_or(&[], Vec::as_slice)
    }

    fn sats(&self, key: &str) -> f64 {
        let found = self.found.as_ref().and_then(|f| f[key].as_f64());
        found.unwrap_or(0.)
    }

    fn status(&self) -> Option<&str> {
        self.found.as_ref()?["status"].as_str()
    }

    fn stopped(&self, reason: &str) -> bool {
        self.list("stopped").iter().any(|r| r == reason)
    }

    /// Where coins still sit, if it is one place.
    fn address(&self) -> Option<&str> {
        match self.list("resting") {
            [only] => only["address"].as_str(),
            _ => None,
        }
    }

    /// Every address on the way that the dialog for a new wallet can start with.
    fn fillable(&self) -> Vec<&str> {
        let all = self.list("addresses").iter().filter_map(Value::as_str);
        all.filter(|at| crate::wallets::add::takes_address(at))
            .collect()
    }

    /// The link that settles it: one receipt that is the whole payment.
    pub(super) fn operation(&self, sent: &str) -> Option<Value> {
        let found = self.found.as_ref().filter(|f| f["whole"] == true)?;
        let mut pair = json!({"type":"pair", "out_transaction_id":sent,
            "in_transaction_id":found["returned"][0]["id"], "pair_kind":"manual",
            "policy":"carrying-value", "reason":"Followed on the timeline"});
        // The card names this cost before it can be confirmed.
        if found["fee_sat"].as_i64().is_some_and(|fee| fee > 0) {
            pair["residual"] = json!("network_fee");
        }
        Some(pair)
    }
}

/// Whether there is a transaction to follow at all.
pub(super) fn can(q: &Question) -> bool {
    q.row.amount_sat < 0. && q.row.asset == "BTC" && q.row.explorer_id.is_some()
}

pub(super) fn open(a: &mut App) {
    plan(a, None, false);
}

fn plan(a: &mut App, hops: Option<i64>, anew: bool) {
    if blocked(a) || a.txs.answers.saving.is_some() {
        return;
    }
    let Some(q) = &a.txs.answers.open else { return };
    let mut args = json!({"transaction":q.row.id, "expected_scope":a.expected_scope()});
    if let Some(hops) = hops {
        args["max_hops"] = json!(hops);
    }
    let ticket = a.send_ticket(PLAN, args, TAG);
    if let Some(q) = &mut a.txs.answers.open {
        q.error = None;
        q.step = Step::Follow;
        q.trail = Trail {
            ticket: Some(ticket),
            hops,
            anew,
            ..Trail::default()
        };
    }
}

/// Asks again what following the coins would take. The core answers it from the book.
fn replan(a: &mut App) -> bool {
    let Some(q) = &mut a.txs.answers.open else {
        return false;
    };
    if !q.moved.again(false) {
        return false;
    }
    let (hops, anew) = (q.trail.hops, q.trail.anew);
    q.trail.ticket = None;
    q.trail.job = None;
    plan(a, hops, anew);
    let q = a.txs.answers.open.as_ref();
    q.is_some_and(|q| q.trail.ticket.is_some())
}

/// The only place that sends anything to the server.
fn look(a: &mut App) {
    let Some(q) = &a.txs.answers.open else { return };
    let idle = q.trail.ticket.is_none() && q.trail.job.is_none();
    let Some(plan) = q.trail.plan.as_ref().filter(|_| idle) else {
        return;
    };
    let args = json!({"transaction":q.row.id, "max_hops":plan["max_hops"],
        "plan_id":plan["plan_id"], "expected_scope":a.expected_scope()});
    let ticket = a.send_ticket(START, args, TAG);
    if let Some(q) = &mut a.txs.answers.open {
        q.error = None;
        q.trail.ticket = Some(ticket);
    }
}

/// Asks how a running lookup is getting on.
pub(super) fn poll(a: &mut App, tx: &mut Tx) {
    let Some(q) = &a.txs.answers.open else { return };
    let Some((job, next)) = &q.trail.job else {
        return;
    };
    if !matches!(q.step, Step::Follow) || q.trail.ticket.is_some() {
        return;
    }
    if a.clock < *next {
        return tx.wake_at(*next);
    }
    let args = json!({"job_id":job, "expected_scope":a.expected_scope()});
    let ticket = a.send_ticket(JOB, args, TAG);
    if let Some(q) = &mut a.txs.answers.open {
        q.trail.ticket = Some(ticket);
    }
}

/// The core stops before its next request. The card does not wait for that.
fn cancel(a: &mut App) {
    let Some(q) = &mut a.txs.answers.open else {
        return;
    };
    let Some((job, _)) = q.trail.job.take() else {
        return;
    };
    q.trail.ticket = None;
    let args = json!({"job_id":job, "expected_scope":a.expected_scope()});
    a.send_ticket(CANCEL, args, "txs.timeline.answer.stopped");
}

pub(super) fn reply(a: &mut App, r: &Reply) {
    let Some(q) = &a.txs.answers.open else { return };
    if !q.trail.ticket.as_ref().is_some_and(|t| t.answers(a)) {
        return;
    }
    // Nothing was looked up: show what is known now, and let the user press again.
    let code = |v: &Value| v["code"] == "chain_analysis_stale";
    if (is_stale(r) || code(&r.error_detail) || code(&r.data["result"])) && replan(a) {
        return;
    }
    let clock = a.clock;
    let receipt = &r.data["result"];
    let refused = if r.error.is_some() {
        Some(refusal(r))
    } else if r.data["status"] == "failed" {
        Some(text_of("open"))
    } else if receipt["status"] == "refused" {
        // The job itself went through. Its server or its book did not.
        let code = receipt["code"].as_str();
        Some(reason(code, receipt["reason"].as_str()).unwrap_or_else(|| text_of("open")))
    } else {
        None
    };
    let Some(q) = &mut a.txs.answers.open else {
        return;
    };
    q.trail.ticket = None;
    let job = q.trail.job.take();
    if let Some(message) = refused {
        // Without a plan there is nothing to press here.
        if q.trail.plan.is_none() {
            q.step = unmatched(q);
        }
        q.error = Some(message);
        return;
    }
    if r.kind == PLAN {
        q.trail.plan = Some(r.data.clone());
        // What the last look found needs no server.
        if r.data["last"].is_object() && !q.trail.anew {
            settle(a, r.data["last"].clone());
        }
        return;
    }
    match r.data["status"].as_str() {
        Some("running") => {
            let id = r.data["job_id"].as_str().map(str::to_owned);
            q.trail.job = id.or(job.map(|(id, _)| id)).map(|id| (id, clock + PACE));
        }
        Some("completed") => settle(a, receipt.clone()),
        _ => {}
    }
}

fn settle(a: &mut App, found: Value) {
    let Some(q) = &mut a.txs.answers.open else {
        return;
    };
    q.trail.found = Some(found);
    let whole = q.trail.operation(&q.row.id).is_some();
    // What was read can complete a way on the board as well.
    a.txs.timeline.paths = None;
    if whole {
        calculate(a, Step::Found);
    }
}

fn refusal(r: &Reply) -> String {
    let detail = &r.error_detail;
    if is_stale(r) {
        return message(r);
    }
    reason(
        detail["code"].as_str(),
        detail["details"]["reason"].as_str(),
    )
    .unwrap_or_else(|| r.error.clone().unwrap_or_default())
}

/// Why a lookup could not be made, in the owner's terms.
fn reason(code: Option<&str>, reason: Option<&str>) -> Option<String> {
    let key = match code? {
        "network_egress_disabled" => "offline",
        "follow_unreachable" | "backend_network_mismatch" => "unreachable",
        "chain_analysis_busy" => "busy",
        "chain_analysis_stale" => return Some(t("transactions:timeline.answer.stale")),
        "follow_unavailable" => match reason {
            Some("no_server" | "network") => "noServer",
            Some("spender_index") => "noIndex",
            Some("unclear_output" | "unclear_amount") => "unclear",
            _ => "noTransaction",
        },
        _ => return None,
    };
    Some(text_of(key))
}

fn text_of(key: &str) -> String {
    t(&format!("transactions:timeline.follow.{key}"))
}

fn with(key: &str, values: &[(&str, &str)]) -> String {
    tr(&format!("transactions:timeline.follow.{key}"), values)
}

fn steps(n: usize) -> String {
    crate::i18n::tc("transactions:timeline.answer.proven", n, &[])
}

fn day(at: &str) -> String {
    Slot::new(&at.replace('T', " "), super::super::Scale::Day).label(super::super::Scale::Day)
}

pub(super) fn title(q: &Question) -> String {
    text_of(match (&q.step, q.trail.status()) {
        (Step::Found(_), _) => "foundTitle",
        (_, Some("returned")) => "partTitle",
        (_, Some("resting")) => "restTitle",
        (_, Some("moved_on")) => "awayTitle",
        (_, Some(_)) => "openTitle",
        _ => "title",
    })
}

/// The payment, and where it is now as far as that is known.
fn way(a: &App, tk: &Tk, q: &Question) -> El {
    let amount = |sats: f64| super::super::board::units(sats, &q.row.asset);
    let sent = (q.wallet.clone(), amount(q.row.amount_sat));
    let trail = &q.trail;
    let mut there: Vec<Named> = trail
        .list("returned")
        .iter()
        .map(|r| {
            let wallet = r["account"].as_str().unwrap_or_default().to_owned();
            (wallet, amount(r["amountSat"].as_f64().unwrap_or(0.)))
        })
        .collect();
    if there.is_empty() && trail.status() == Some("resting") {
        let place = trail.address().map(address::short);
        there.push((
            place.unwrap_or_else(|| text_of("addresses")),
            amount(trail.sats("resting_sat")),
        ));
    }
    if there.is_empty() {
        there.push((text_of("after"), "?".into()));
    }
    let end = if trail.list("returned").is_empty() {
        tk.warn.text
    } else {
        tk.chart_btc
    };
    arrivals(a, tk, sent, there, [tk.chart_btc, end])
}

/// Everything the lookup proved, in the owner's terms.
fn findings(q: &Question) -> Vec<String> {
    let trail = &q.trail;
    let amount = |key: &str| super::super::board::units(trail.sats(key), &q.row.asset);
    let mut found = vec![];
    if let Some(first) = trail.list("returned").first() {
        let at = first["occurredAt"].as_str().unwrap_or_default();
        found.push(tr(
            "transactions:timeline.answer.cameBack",
            &[("date", &day(at))],
        ));
        found.push(steps(first["hops"].as_u64().unwrap_or(1) as usize));
        if trail.sats("resting_sat") > 0. {
            found.push(with("rest", &[("amount", &amount("resting_sat"))]));
        }
        if trail.sats("moved_on_sat") > 0. {
            found.push(with("onward", &[("amount", &amount("moved_on_sat"))]));
        }
    } else if trail.status() == Some("resting") {
        let hops = trail
            .list("resting")
            .iter()
            .filter_map(|r| r["hops"].as_u64());
        match hops.max().unwrap_or(0) {
            0 => found.push(with("still", &[("date", &day(&q.row.timeline_at))])),
            n => {
                found.push(steps(n as usize));
                found.push(text_of("since"));
            }
        }
    }
    let all = trail.list("returned").iter().chain(trail.list("resting"));
    if all.into_iter().any(|r| r["mixed"] == true) {
        found.push(text_of("mixed"));
    }
    found
}

fn undecided(tk: &Tk, enabled: bool) -> El {
    let el = button(
        tk,
        "history-answer-back",
        Variant::Link,
        Size::Sm,
        None,
        &t("transactions:timeline.answer.back"),
        enabled,
    );
    if !enabled {
        return el;
    }
    el.on_press(|a: &mut App| {
        if let Some(q) = &a.txs.answers.open {
            let back = unmatched(q);
            step(a, back);
            // A lookup that was just started ends on its own, and is kept.
            if let Some(q) = &mut a.txs.answers.open {
                q.trail.ticket = None;
            }
        }
    })
}

/// Before and during the lookup, and every answer that is no link by itself.
pub(super) fn card(a: &App, tk: &Tk, body: El, q: &Question) -> El {
    let body = body.child(way(a, tk, q));
    if q.trail.found.is_some() {
        return answered(a, tk, body, q);
    }
    let Some(plan) = &q.trail.plan else {
        return body.child(note(tk, text_of("planning")).role("status"));
    };
    let busy = q.trail.ticket.is_some() || q.trail.job.is_some();
    let host = plan["server"]["host"].as_str().unwrap_or_default();
    let mut body = body.child(note(tk, with("ask", &[("server", host)])));
    if plan["server"]["wallet_syncs_here"] == false {
        body = body.child(note(tk, with("other", &[("wallet", &q.wallet)])));
    }
    if busy {
        body = body.child(note(tk, text_of("looking")).role("status"));
    }
    let go = ui::button::button_busy(
        tk,
        format!("history-follow-look-{}", q.row.id),
        Variant::Default,
        Size::Sm,
        busy,
        None,
        &text_of("look"),
        !busy,
    );
    body.child(
        row()
            .center_y()
            .gap(tk.r(0.5))
            .child(if busy { go } else { go.on_press(look) })
            .child(if q.trail.job.is_some() {
                button(
                    tk,
                    "history-follow-cancel",
                    Variant::Link,
                    Size::Sm,
                    None,
                    &t("common:actions.cancel"),
                    true,
                )
                .on_press(cancel)
            } else {
                undecided(tk, true)
            }),
    )
}

fn answered(a: &App, tk: &Tk, body: El, q: &Question) -> El {
    let trail = &q.trail;
    let working = a.txs.answers.saving.as_ref().map(|s| s.kind);
    let enabled = working.is_none();
    let status = trail.status().unwrap_or("unknown");
    let number = |key: &str| trail.found.as_ref().and_then(|f| f[key].as_i64());
    let (hops, furthest) = (
        number("max_hops").unwrap_or(0),
        number("furthest_hops").unwrap_or(0),
    );
    let further = trail.stopped("hops") && hops < furthest;
    let mut lines = vec![];
    match status {
        "returned" => lines.push(text_of("part")),
        "resting" => lines.push(text_of("yours")),
        "moved_on" => {
            // Looked at as far as asked, or the way ended before that.
            if trail.stopped("hops") {
                let count = hops.max(1) as usize;
                lines.push(crate::i18n::tc(
                    "transactions:timeline.follow.away",
                    count,
                    &[],
                ));
            }
            if trail.stopped("many_people") || trail.stopped("busy_address") {
                lines.push(text_of("crowd"));
            }
        }
        _ => lines.push(text_of("open")),
    }
    let mut list = col()
        .key("history-answer-choices")
        .role("group")
        .w_full()
        .gap(tk.r(0.375));
    let mut choice = |key: &str, label: &str, hint: String, run: fn(&mut App), busy: bool| {
        let id = format!("history-follow-{key}-{}", q.row.id);
        let el = option(tk, id, label, hint, busy, enabled);
        let el = if enabled { el.on_press(run) } else { el };
        list = std::mem::replace(&mut list, col()).child(el);
    };
    if further || status == "unknown" {
        let hint = match status {
            "unknown" => text_of("againHint"),
            _ => crate::i18n::tc(
                "transactions:timeline.follow.furtherHint",
                furthest as usize,
                &[],
            ),
        };
        let label = if status == "unknown" {
            "again"
        } else {
            "further"
        };
        choice(
            "more",
            &format!("transactions:timeline.follow.{label}"),
            hint,
            more,
            false,
        );
    }
    let hint = match trail.fillable().len() {
        0 => t("transactions:timeline.answer.addWalletHint"),
        n => crate::i18n::tc("transactions:timeline.follow.filled", n, &[]),
    };
    // Only coins that still sit somewhere ask whose address that is.
    let [mine, paid] = if status == "resting" {
        [
            "transactions:timeline.answer.addWallet",
            "transactions:timeline.answer.wasPaid",
        ]
    } else {
        [
            "transactions:timeline.answer.ownConnect",
            "transactions:timeline.follow.paid",
        ]
    };
    choice("add", mine, hint, add, false);
    choice(
        "spend",
        paid,
        t("transactions:timeline.answer.stays"),
        |a| choose(a, "spend"),
        working == Some("spend"),
    );
    let kept = trail
        .found
        .as_ref()
        .and_then(|f| f["looked_up_at"].as_str());
    if let Some(at) = kept.filter(|_| !further && status != "unknown") {
        let hint = with("refreshHint", &[("date", &day(at))]);
        let label = "transactions:timeline.follow.refresh";
        choice("anew", label, hint, look_anew, false);
    }
    let mut body = body;
    let found = findings(q);
    if !found.is_empty() {
        body = body.child(facts(tk, found));
    }
    for line in lines {
        body = body.child(note(tk, line));
    }
    body.child(list).child(row().child(undecided(tk, enabled)))
}

/// Looks again, as far as the core allows. The server is named once more.
fn more(a: &mut App) {
    let Some(q) = &a.txs.answers.open else { return };
    let hops = match q.trail.status() {
        Some("unknown") => q.trail.hops,
        _ => q
            .trail
            .found
            .as_ref()
            .and_then(|f| f["furthest_hops"].as_i64()),
    };
    plan(a, hops, false);
}

/// Asks the server again about a kept answer, and as far as that one went.
fn look_anew(a: &mut App) {
    let Some(q) = &a.txs.answers.open else { return };
    let went = q.trail.found.as_ref().and_then(|f| f["max_hops"].as_i64());
    plan(a, went, true);
}

/// The missing wallet, with the addresses the coins went through filled in.
fn add(a: &mut App) {
    let open = a.txs.answers.open.as_ref();
    let addresses = open.map_or(vec![], |q| q.trail.fillable()).join("\n");
    if addresses.is_empty() {
        connect(a);
    } else if !blocked(a) {
        a.txs.answers.close();
        crate::wallets::add::open_addresses(a, &addresses);
    }
}

/// The whole payment came back: one press links both ends.
pub(super) fn link(a: &App, tk: &Tk, body: El, q: &Question, plan: &Plan) -> El {
    let saving = a.txs.answers.saving.is_some();
    let ready = plan.artifact.is_some() && !saving;
    let mut body = body
        .child(way(a, tk, q))
        .child(facts(tk, findings(q)))
        .child(note(tk, text_of("between")));
    let fee = q.trail.sats("fee_sat");
    if fee > 0. {
        body = body.child(note(
            tk,
            tr(
                "transactions:timeline.answer.bridgeFee",
                &[("amount", &super::super::board::units(fee, &q.row.asset))],
            ),
        ));
    }
    let yes = ui::button::button_busy(
        tk,
        format!("history-follow-join-{}", q.row.id),
        Variant::Default,
        Size::Sm,
        saving || (plan.ticket.is_some() && plan.artifact.is_none()),
        None,
        &t("transactions:timeline.answer.join"),
        ready,
    );
    body.child(ui::hairline(tk.border))
        .child(outcome(tk, plan))
        .child(
            row()
                .center_y()
                .gap(tk.r(0.5))
                .child(if ready { yes.on_press(apply) } else { yes })
                .child(undecided(tk, !saving)),
        )
}

// SYNTHETIC. The local timeline scene with a payment whose coins were followed.
pub(in crate::transactions) fn scene(a: &mut App, status: &str) {
    super::scene(a);
    a.txs.answers.close();
    let slot = Slot::new("2024-01-01", super::super::Scale::Month);
    let found = |row: &Row| row.id == "old-2024-1";
    let Some(mut payment) = a.txs.rows.iter().find(|r| found(r)).cloned() else {
        return;
    };
    payment.amount_sat = -3_400_000.;
    payment.flow = Flow::Outgoing;
    payment.explorer_id = Some("ab".repeat(32));
    let mut trail = Trail {
        plan: Some(json!({"plan_id":"p","max_hops":3,
            "server":{"host":"mempool.example","wallet_syncs_here":true}})),
        ..Trail::default()
    };
    let back = json!({"id":"b","account":"Sparrow","occurredAt":"2024-06-20T10:00:00Z",
        "amountSat":3_000_000,"hops":2,"mixed":false});
    let rest = json!({"address":"bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq",
        "amountSat":399_000,"hops":1,"mixed":false});
    let (returned, resting) = match status {
        "returned" => (vec![back], vec![rest]),
        "resting" => (vec![], vec![rest]),
        _ => (vec![], vec![]),
    };
    let stops = json!([
        "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq",
        "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4"
    ]);
    if status != "ask" {
        let sum =
            |list: &[Value]| -> i64 { list.iter().filter_map(|r| r["amountSat"].as_i64()).sum() };
        let stopped = if status == "moved_on" {
            json!(["hops", "many_people"])
        } else {
            json!([])
        };
        trail.found = Some(
            json!({"status":status,"whole":false,"max_hops":3,"furthest_hops":6,
            "returned_sat":sum(&returned),"resting_sat":sum(&resting),"moved_on_sat":0,
            "returned":returned,"resting":resting,"stopped":stopped,"addresses":stops}),
        );
    }
    let wallet = payment.wallet.clone();
    a.txs.timeline.jump(slot);
    a.txs.timeline.selected = Some((slot, wallet.clone()));
    a.txs.answers.open = Some(Box::new(Question {
        slot,
        wallet,
        row: payment,
        detour: None,
        trail,
        step: Step::Follow,
        error: None,
        since: a.clock,
        again: None,
        moved: crate::app::moved::Moved::default(),
    }));
}

#[cfg(test)]
mod tests;
