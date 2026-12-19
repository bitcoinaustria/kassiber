use vstd::prelude::*;

verus! {

// Four eligible text values. Other covers unknown strings and null.
#[derive(PartialEq, Eq, Structural, Copy, Clone)]
enum State { Verified, Reviewed, Confirmed, Presumed, Suspense, Conflict, Other }
use State::*;

spec fn resolved(state: State) -> bool {
    state == Verified || state == Reviewed || state == Confirmed || state == Presumed
}

fn residual(suspense: bool) -> (state: State)
    ensures state == if suspense { Suspense } else { Presumed },
{
// @residual
}

fn winner(count: usize, selected: State) -> (state: State)
    ensures state == if count == 1 { selected } else { Conflict },
{
// @winner
    selected
}

fn unblocked(state: State) -> (ok: bool)
    ensures ok == resolved(state),
{
// @unblocked
}

// Order is (timestamp, remaining event key). At the boundary, equality
// of the timestamp alone does not establish equality of the event.
fn eligible(state: State, direct: bool, barrier: Option<(i64, u64)>, o: (i64, u64))
    -> (ok: bool)
    ensures ok == (resolved(state) && !direct && match barrier {
        None => true,
        Some(b) => o.0 < b.0 || (o.0 == b.0 && o.1 == b.1),
    }),
{
// @eligible
    true
}

// Admission guards before creating any move or external disposition.
fn project(source_blocked: bool, target_blocked: bool, eligible: bool) -> (ok: bool)
    ensures ok == (!source_blocked && !target_blocked && eligible),
{
// @project
    true
}

fn external(state: State) -> (ok: bool)
    ensures ok == (state == Confirmed || state == Presumed),
{
// @external
    true
}

// Neither the no-issues fast path nor an equal-time barrier exception
// can turn a suspended residual or a disputed claim into a disposition.
fn disputed(selected: State, count: usize, direct: bool, barrier: Option<(i64, u64)>,
            event: (i64, u64), source_blocked: bool, target_blocked: bool)
    requires count != 1,
{
    let conflict = winner(count, selected);
    let suspended = residual(true);
    let fast = unblocked(conflict) || unblocked(suspended);
    let disposition = external(conflict) || external(suspended);
    let allowed = eligible(conflict, direct, barrier, event) || eligible(suspended, direct, barrier, event);
    let projected = project(source_blocked, target_blocked, allowed);
    assert(!fast && !disposition && !projected);
}

fn receipt(non_event: bool, held: bool, blocked: bool, anchor_issue: bool) -> (ok: bool)
    ensures ok == (!non_event && !held && !blocked && !anchor_issue),
{
// @receipt
    true
}

fn fee_only(outbound: bool, positive: bool, projected: bool, blocked: bool,
            non_event: bool, held: bool) -> (ok: bool)
    ensures ok == (outbound && positive && !projected && !blocked && !non_event && !held),
{
// @fee_only
}

// A held leg removes the pair before the normalizer dispatches either row.
fn pair(out: Option<u8>, inbound: Option<u8>) -> (ok: bool)
    ensures ok == (out.is_none() && inbound.is_none()),
{
// @pair
    true
}

enum Action { Quarantine, Transfer, AlreadyHandled, Event }
fn dispatch(hold: Option<u8>, paired: bool, first: bool) -> (action: Action)
    ensures
        hold.is_some() ==> action == Action::Quarantine,
        hold.is_none() && paired ==> action == if first { Action::Transfer } else { Action::AlreadyHandled },
        (action == Action::Event) == (hold.is_none() && !paired),
{
// @dispatch
}
}
