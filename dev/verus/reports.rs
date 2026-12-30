use vstd::prelude::*;

verus! {

// Database reads are inputs. Counts and versions are independent, including
// the case where a revision changed but the number of transactions did not.
struct Context {
    network_ok: bool, known: bool, austria_ok: bool,
    components: usize, issues: usize, collateral: Option<()>,
    semantics: bool, processed: bool, active: i64, previous: i64,
    inputs: i64, processed_inputs: i64,
}

spec fn current(c: Context, austrian: bool) -> bool {
    &&& c.network_ok && c.known && (!austrian || c.austria_ok)
    &&& c.components == 0 && c.issues == 0 && c.collateral.is_none()
    &&& c.semantics && c.processed
    &&& c.active == c.previous && c.inputs == c.processed_inputs
}

fn check(ok: bool) -> (r: Result<(), ()>)
    ensures r.is_ok() == ok,
{
    if ok { Ok(()) } else { Err(()) }
}

fn require_context(c: &Context, austrian: bool) -> (r: Result<(), ()>)
    ensures r.is_ok() == current(*c, austrian),
{
// @strict
}

// An independent draft result cannot grant strict admission.
fn admit(c: &Context, austrian: bool, draft: bool, draft_ok: bool) -> (r: Result<(), ()>)
    ensures r.is_ok() == if draft { draft_ok } else { current(*c, austrian) },
{
// @admit
}

fn freshness(count: i64, scans: usize) -> (r: Result<(), ()>)
    ensures r.is_ok() == (count == 0 && scans == 0),
{
// @freshness
}

fn ready(blockers: &Vec<u8>) -> (ok: bool)
    ensures ok == (blockers.len() == 0),
{
// @ready
}

// A year handoff must also include earlier quarantines. Future periods
// alone must not block it. position() supplies the ordering relative to year.
fn quarantine(position: i64) -> (blocking: bool)
    ensures blocking == (position <= 0),
{
// @period
}

fn held(position: i64) -> (blocking: bool)
    ensures blocking == (position <= 0),
{
// @held
}
}
