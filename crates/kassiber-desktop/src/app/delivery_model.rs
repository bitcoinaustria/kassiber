//! Bounded model check of daemon-answer delivery: every answer reaches only
//! the screen that still wants it, at most once, in send order within a
//! queue. A ticket for a different wallet can finish independently.
//! It drives the real `App`, not a copy of its rules, through every
//! sequence of up to `DEPTH` steps over `REQUESTS` requests, two tags and one
//! book reset, and reports the shortest sequence that breaks the promise.
//!
//! Read a failure as a story. `Send(tag)` sends the next request (numbered
//! from 0) under a book-scoped tag (`BOOK_TAG`, which a reset orphans) or a
//! tag `kept_tag` keeps (`KEPT_TAG`); `Drop(i)` is the screen dropping request
//! i's ticket; `Answer(i)` is the daemon answering request i; `Reset` is a
//! book switch through `reset_book_state`. To tell a product bug from a
//! modeling error, replay the trace in `app.rs`'s tests with `quiet_app`,
//! `inject_ticket`, `reset_book_state`, `answer` and `pump`. Fix `app.rs`
//! unless the change in behavior is intended; only then change the model, and
//! say so in the pull request.
//!
//! Not covered: `stale_context` rereads, daemon restarts, the locked-book
//! path, error answers, streams and unsolicited events, and screens that still
//! use plain `App::send`. After adding a rule, break it in `app.rs` on purpose
//! and confirm this test fails with a readable trace.

use std::collections::{BTreeSet, HashMap};

use super::tests::{answer, inject_ticket, quiet_app};
use super::{App, Ticket};

const DEPTH: usize = 8;
const REQUESTS: usize = 3;
const BOOK_TAG: &str = "model.book";
const KEPT_TAG: &str = "reports.diag.model";

#[derive(Clone, Copy, Debug)]
enum Step {
    Send(&'static str),
    Independent,
    Drop(usize),
    Answer(usize),
    Reset,
}

struct Run {
    app: App,
    tickets: Vec<Option<Ticket>>,
    ids: Vec<String>,
    tags: Vec<&'static str>,
    independent: BTreeSet<usize>,
    answered: Vec<bool>,
    dropped_at: HashMap<usize, usize>,
    orphaned: BTreeSet<usize>,
    delivered: Vec<usize>,
}

impl Run {
    fn new() -> Self {
        Self {
            app: quiet_app(),
            tickets: Vec::new(),
            ids: Vec::new(),
            tags: Vec::new(),
            independent: BTreeSet::new(),
            answered: Vec::new(),
            dropped_at: HashMap::new(),
            orphaned: BTreeSet::new(),
            delivered: Vec::new(),
        }
    }

    fn apply(&mut self, step: Step, at: usize) -> Result<(), String> {
        match step {
            Step::Send(_) | Step::Independent => {
                let kind = format!("model.{}", self.ids.len());
                let tag = if let Step::Send(tag) = step {
                    tag
                } else {
                    BOOK_TAG
                };
                let (id, ticket) = inject_ticket(&mut self.app, &kind, tag);
                if matches!(step, Step::Independent) {
                    self.independent.insert(self.ids.len());
                    self.app.meta.get_mut(&id).unwrap().independent = true;
                }
                self.ids.push(id);
                self.tickets.push(Some(ticket));
                self.tags.push(tag);
                self.answered.push(false);
            }
            Step::Drop(i) => {
                self.tickets[i] = None;
                self.dropped_at.insert(i, at);
            }
            Step::Answer(i) => {
                self.answered[i] = true;
                answer(
                    &mut self.app,
                    &self.ids[i],
                    &format!("model.{i}"),
                    serde_json::Value::Null,
                );
            }
            Step::Reset => {
                for i in 0..self.ids.len() {
                    if self.tags[i] == BOOK_TAG && !self.delivered.contains(&i) {
                        self.orphaned.insert(i);
                    }
                }
                self.app.reset_book_state();
            }
        }
        self.app.pump();
        let seen: Vec<usize> = self
            .app
            .timings
            .iter()
            .filter_map(|(kind, _)| kind.strip_prefix("model.")?.parse().ok())
            .collect();
        for &i in &seen[self.delivered.len()..] {
            if self.delivered.contains(&i) {
                return Err(format!("request {i} was delivered twice"));
            }
            if self.dropped_at.contains_key(&i) {
                return Err(format!(
                    "request {i} was delivered after its ticket was dropped"
                ));
            }
            if self.orphaned.contains(&i) {
                return Err(format!("request {i} was delivered after a book reset"));
            }
            if let Some(&later) = self.delivered.iter().find(|&&d| {
                self.tags[d] == self.tags[i]
                    && d > i
                    && !self.independent.contains(&i)
                    && !self.independent.contains(&d)
            }) {
                return Err(format!(
                    "request {i} was delivered after the later request {later}"
                ));
            }
            self.delivered.push(i);
        }
        for (i, &answered) in self.answered.iter().enumerate() {
            if answered
                && self.tickets[i].is_some()
                && !self.orphaned.contains(&i)
                && !self.delivered.contains(&i)
                && (self.independent.contains(&i)
                    || (0..i)
                        .all(|j| self.tags[j] != self.tags[i] || self.independent.contains(&j)))
            {
                return Err(format!(
                    "request {i} was parked behind an independent ticket"
                ));
            }
        }
        if self.answered.iter().all(|a| *a) {
            let wanted: Vec<usize> = (0..self.ids.len())
                .filter(|i| self.tickets[*i].is_some() && !self.orphaned.contains(i))
                .filter(|i| !self.delivered.contains(i))
                .collect();
            if !wanted.is_empty() {
                return Err(format!("answered requests {wanted:?} were never delivered"));
            }
        }
        Ok(())
    }
}

fn enabled(prefix: &[Step]) -> Vec<Step> {
    let sent = prefix
        .iter()
        .filter(|s| matches!(s, Step::Send(_) | Step::Independent))
        .count();
    let done = |f: &dyn Fn(&Step) -> bool| prefix.iter().any(f);
    let mut steps = Vec::new();
    // Keep the full three-request search for ordered tags. Add the
    // independent/ordered and independent/independent pairs in both orders.
    if sent < REQUESTS && (sent < 2 || !done(&|s| matches!(s, Step::Independent))) {
        steps.extend([BOOK_TAG, KEPT_TAG].map(Step::Send));
    }
    if sent < 2 {
        steps.push(Step::Independent);
    }
    for i in 0..sent {
        if !done(&|s| matches!(s, Step::Drop(d) if *d == i)) {
            steps.push(Step::Drop(i));
        }
        if !done(&|s| matches!(s, Step::Answer(a) if *a == i)) {
            steps.push(Step::Answer(i));
        }
    }
    if !done(&|s| matches!(s, Step::Reset)) {
        steps.push(Step::Reset);
    }
    steps
}

fn explore() -> Result<usize, String> {
    struct Search {
        runs: usize,
        shortest: Option<(usize, String)>,
    }
    fn walk(prefix: &mut Vec<Step>, search: &mut Search) {
        let next = enabled(prefix);
        if prefix.len() == DEPTH || next.is_empty() {
            search.runs += 1;
            let mut run = Run::new();
            for (at, &step) in prefix.iter().enumerate() {
                if let Err(e) = run.apply(step, at) {
                    if search
                        .shortest
                        .as_ref()
                        .is_none_or(|(len, _)| at + 1 < *len)
                    {
                        search.shortest =
                            Some((at + 1, format!("{e}\n  after {:?}", &prefix[..=at])));
                    }
                    return;
                }
            }
            return;
        }
        for step in next {
            prefix.push(step);
            walk(prefix, search);
            prefix.pop();
        }
    }
    let mut search = Search {
        runs: 0,
        shortest: None,
    };
    walk(&mut Vec::new(), &mut search);
    match search.shortest {
        Some((_, violation)) => Err(violation),
        None => Ok(search.runs),
    }
}

// The exhaustive model uses small answers. A large overview adds a gap between
// the daemon answering and delivery, during which a caller can drop its ticket.
#[test]
fn dropping_a_ticket_during_preparation_releases_the_next_live_answer() {
    use std::sync::{Arc, mpsc};
    use std::time::Duration;
    const KIND: &str = "ui.overview.snapshot";
    let mut app = quiet_app();
    let (wake, ready) = mpsc::channel();
    app.set_waker(Arc::new(move || {
        let _ = wake.send(());
    }));
    let (first, ticket) = inject_ticket(&mut app, KIND, "app.overview");
    let (second, _live) = inject_ticket(&mut app, KIND, "app.overview");
    let rows = vec![serde_json::json!({"id":"old"}); 1024];
    answer(
        &mut app,
        &first,
        KIND,
        serde_json::json!({"activityTxs":rows}),
    );
    answer(&mut app, &second, KIND, serde_json::json!({"priceEur":2}));
    app.pump();
    assert!(app.worker.waiting(&first) && app.parked.contains_key(&second));
    drop(ticket);
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    app.pump();
    assert_eq!(
        app.timings.iter().filter(|(kind, _)| kind == KIND).count(),
        1
    );
    assert_eq!(app.snapshot().unwrap().price_eur, 2.);
    assert!(app.parked.is_empty());
}

#[test]
fn every_interleaving_delivers_answers_only_to_their_live_callers_in_send_order() {
    let runs = explore().unwrap_or_else(|violation| panic!("{violation}"));
    assert!(runs > 10_000, "explored only {runs} sequences");
}
