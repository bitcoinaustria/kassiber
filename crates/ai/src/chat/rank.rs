//! An answer's amount selection is local evidence, never a provider-supplied
//! assertion. Check it before asking, then check it again under the write lock.
use kassiber_envelope::{dict, get, set, AppError};
use kassiber_pyjson::Value;

use crate::projections::only;
use crate::pyval::{field, s, text, without};

const SELECTION: &str = "ranked_observation";
const TIED_SCOPES: &str = "tied_ranking_scopes";
const RANK_READ: &str = "read_financial_ranking";
pub(super) const CONFIRMED_TARGET: &str = "confirmed_edit_target";
pub(super) const LOCAL_TIES: &str = "local_ranked_choices";
pub(crate) const UPDATE: &str = "ui.transactions.metadata.update";

/// Use the actual structured lookup. A page may be for an ordinal instead.
pub(super) fn side(kind: &str, args: &Value) -> Option<&'static str> {
    if get(args, "limit") != Some(&Value::from(1)) {
        return None;
    }
    match kind {
        "ui.transactions.extremes" => match get(args, "which") {
            Some(Value::Str(v)) if v.is("largest") => Some("largest"),
            Some(Value::Str(v)) if v.is("smallest") => Some("smallest"),
            _ => None,
        },
        "ui.transactions.list" | "ui.transactions.search"
            if get(args, "sort") == Some(&s("amount"))
                && get(args, "cursor").is_none()
                && get(args, "txids").is_none() =>
        {
            Some(if get(args, "order") == Some(&s("asc")) {
                "smallest"
            } else {
                "largest"
            })
        }
        _ => None,
    }
}

/// A singular question needs enough information to choose if several
/// observations tie. Look ahead in the same snapshot. Keep the requested
/// page size and discard unrelated rows before the result leaves the read.
pub(crate) fn extremes(
    book: &mut dyn crate::executor::Book,
    args: &Value,
    state: &mut Value,
) -> Result<Value, crate::ToolError> {
    const TOOL: &str = "ui.transactions.extremes";
    const CHOICES: usize = 3;
    crate::pyval::pop(state, LOCAL_TIES);
    let Some(which) = side(TOOL, args) else {
        return book.read(TOOL, args, "gui");
    };
    let mut query = args.clone();
    set(&mut query, "limit", Value::from(CHOICES + 1));
    let mut data = book.read(TOOL, &query, "gui")?;
    if let Some(Value::List(rows)) = get(&data, which) {
        if get(&data, &format!("{which}Tied")) == Some(&Value::Bool(true)) {
            if let Some(amount) = rows.first().and_then(|row| get(row, "principal")) {
                let mut tied = rows
                    .iter()
                    .take_while(|row| get(row, "principal") == Some(amount));
                let choices: Vec<_> = tied.by_ref().take(CHOICES).collect();
                let more = tied.next().is_some();
                if choices.len() >= 2 {
                    // Private sharing will strip the wallet and pricing from
                    // the choices before preview. Auto can use the recorded price.
                    let local = choices
                        .iter()
                        .map(|row| super::display::ranked_row(row))
                        .collect();
                    set(
                        state,
                        LOCAL_TIES,
                        crate::redact::redact_ai_tool_result(&Value::List(local)),
                    );
                    let compact_choices = choices
                        .into_iter()
                        .map(|row| {
                            compact(
                                super::private::tied_observation(row),
                                which,
                                &Value::Bool(true),
                            )
                        })
                        .collect();
                    set(&mut data, "tied_choices", Value::List(compact_choices));
                    set(&mut data, "more_tied", Value::Bool(more));
                }
            }
        }
    }
    for side in ["largest", "smallest"] {
        if let Some(Value::List(rows)) = get(&data, side) {
            let rows = rows.iter().take(1).cloned().collect();
            set(&mut data, side, Value::List(rows));
        }
    }
    let mut filters = field(&data, "filters").clone();
    set(&mut filters, "limit", Value::from(1));
    set(&mut data, "filters", filters);
    Ok(data)
}

pub(super) use super::private::observation;

pub(super) fn compact(mut out: Value, which: &str, tied: &Value) -> Value {
    set(&mut out, "tied", tied.clone());
    set(&mut out, "rank", s(which));
    out
}

// Kept locally for the approval card and write-lock recheck. Keep the
// original time even for undated rows, as the recheck compares stored fields.
fn edit_target(row: &Value, data: &Value, tied: &Value, query: Value) -> Value {
    let mut target = only(
        row,
        &[
            "id",
            "principal",
            "asset",
            "occurredAt",
            "timeUnknown",
            "direction",
            "account",
        ],
    );
    if let Some(kind) = get(&observation(row), "kind") {
        set(&mut target, "kind", kind.clone());
    }
    set(
        &mut target,
        "inputVersion",
        field(data, "inputVersion").clone(),
    );
    set(&mut target, "tied", tied.clone());
    set(&mut target, "query", query);
    target
}

// Only exact, mutually exclusive filters can establish independence.
// A new wallet, date or search term can merely narrow the earlier tie.
fn ranking_scope(data: &Value) -> Value {
    // The transaction reader already normalized the filters for its SQL.
    let filters = field(data, "filters");
    let mut scope = only(filters, &["asset", "direction"]);
    match crate::pyval::text(field(filters, "flow")).as_deref() {
        Some("incoming") => set(&mut scope, "direction", s("inbound")),
        Some("outgoing") => set(&mut scope, "direction", s("outbound")),
        _ => {}
    }
    scope
}

fn overlaps(left: &Value, right: &Value) -> bool {
    ["direction", "asset"].iter().all(|key| {
        !matches!((get(left, key), get(right, key)), (Some(Value::Str(a)), Some(Value::Str(b))) if a != b)
    })
}

pub(crate) fn observe(state: &mut Value, kind: &str, args: &Value, data: &Value) {
    // A ranking read binds later edits to the local selection.
    // This state belongs to chat and never affects an MCP session.
    if get(state, crate::failures::STATE_CHAT_TURN).is_none() {
        return;
    }
    let sorted = matches!(kind, "ui.transactions.list" | "ui.transactions.search")
        && matches!(get(args, "sort"), Some(Value::Str(v)) if matches!(v.as_str(), Some("amount" | "fee" | "fiat-value")))
        && get(data, "txs").is_some();
    if kind != "ui.transactions.extremes" && !sorted {
        return;
    }
    set(state, RANK_READ, Value::Bool(true));
    let scope = ranking_scope(data);
    let tied = |key| get(data, key) == Some(&Value::Bool(true));
    if sorted && tied("firstTied")
        || kind == "ui.transactions.extremes"
            && (tied("largestTied") && get(args, "which") != Some(&s("smallest"))
                || tied("smallestTied") && get(args, "which") != Some(&s("largest")))
    {
        let mut scopes = match crate::pyval::pop(state, TIED_SCOPES) {
            Value::List(items) => items,
            _ => Vec::new(),
        };
        if !scopes.contains(&scope) {
            scopes.push(scope.clone());
        }
        set(state, TIED_SCOPES, Value::List(scopes));
    }
    if matches!(get(state, TIED_SCOPES), Some(Value::List(scopes)) if scopes.iter().any(|prior| overlaps(prior, &scope)))
    {
        set(
            state,
            SELECTION,
            kassiber_envelope::dict([("tied", Value::Bool(true))]),
        );
        return;
    }
    let Some(side) = side(kind, args) else { return };
    let order = if side == "largest" { "desc" } else { "asc" };
    let (key, tied) = if kind == "ui.transactions.extremes" {
        (side, field(data, &format!("{side}Tied")))
    } else {
        ("txs", field(data, "firstTied"))
    };
    // A user picking one day after a tie can ask for that day ranked
    // again. Ordinary date lookups can independently select many edits.
    let day =
        |key| crate::pyval::text(field(args, key)).and_then(|v| v.get(..10).map(str::to_owned));
    let chosen_day = get(data, "total") == Some(&Value::from(1))
        && day("since").is_some_and(|date| Some(date) == day("until"));
    let mut selection = only(data, &["inputVersion"]);
    set(&mut selection, "tied", tied.clone());
    if let Some(Value::List(rows)) = get(data, key) {
        if let Some(row) = rows.first() {
            let mut query = without(args, &["which", "limit", "sort", "view"]);
            set(&mut query, "order", s(order));
            selection = edit_target(row, data, tied, query);
            if chosen_day {
                set(&mut selection, "chosenByDate", Value::Bool(true));
            }
        }
    }
    set(state, SELECTION, selection);
}

/// A search for the record ID itself trivially ranks that record first.
/// A model-produced search term or wallet must come from the user's visible
/// request before it can establish the target of an edit. Other filters
/// remain visible in the local confirmation and are rechecked under lock.
pub(crate) fn check_scope(selection: &Value, messages: &[Value]) -> Result<(), AppError> {
    let query = field(selection, "query");
    let mentioned = |term: &str| {
        let term = term.to_lowercase();
        messages.iter().any(|message| {
            get(message, "role") == Some(&s("user"))
                && crate::pyval::text(field(message, "content"))
                    .is_some_and(|content| content.to_lowercase().contains(&term))
        })
    };
    if let Some(term) = crate::pyval::text(field(query, "query")) {
        if field(query, "query") == field(selection, "id") || !mentioned(&term) {
            return Err(AppError::new("rank_required","Rank the user's requested set, without searching by an inferred transaction or keyword."));
        }
    }
    if let Some(wallet) = crate::pyval::text(field(query, "wallet")) {
        if !mentioned(&wallet)
            && !crate::pyval::text(field(selection, "account"))
                .is_some_and(|label| mentioned(&label))
        {
            return Err(AppError::new(
                "rank_required",
                "Use only a wallet the user named, or rank the whole book.",
            ));
        }
    }
    Ok(())
}

pub(super) fn selection(state: &Value) -> Option<&Value> {
    get(state, SELECTION)
}

/// A follow-up may refer to a position in an earlier answer. Neither its
/// text nor a provider session is a trusted record of the original ordering.
/// The user can still name an exact ID in the current request.
pub(super) fn confirmation_required(state: &Value, messages: &[Value], args: &Value) -> bool {
    if get(state, RANK_READ) == Some(&Value::Bool(true)) {
        return true;
    }
    if !messages
        .iter()
        .any(|m| get(m, "role") == Some(&s("assistant")))
    {
        return false;
    }
    let Some(id) = text(field(args, "transaction")).filter(|v| !v.is_empty()) else {
        return true;
    };
    let named = messages
        .iter()
        .rev()
        .find(|m| get(m, "role") == Some(&s("user")))
        .and_then(|m| text(field(m, "content")))
        .is_some_and(|request| {
            let part = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_');
            request.match_indices(&id).any(|(i, _)| {
                !request[..i].ends_with(part) && !request[i + id.len()..].starts_with(part)
            })
        });
    !named
}

/// Show the actual current observation when no unique amount ranking
/// identifies the proposed edit. Replay the exact ID query and revision
/// under the same write lock as a singular ranking. Never follow a changed
/// ordinal to another transaction or claim this is the current extreme.
pub(super) fn exact_target(
    runtime: &crate::executor::Runtime<'_>,
    host: &mut dyn crate::executor::ReadHost,
    args: &Value,
) -> Result<Value, AppError> {
    let missing = || {
        AppError::new(
            "rank_required",
            "Identify one current transaction by its exact internal ID before editing.",
        )
    };
    let id = get(args, "transaction").ok_or_else(missing)?;
    let query = dict([
        ("txids", Value::List(vec![id.clone()])),
        ("order", s("desc")),
    ]);
    let mut read = query.clone();
    set(&mut read, "limit", Value::from(1));
    set(&mut read, "view", s("observations"));
    let data = host
        .on_request_loop(&mut |book| {
            crate::executor::assert_scope(book, runtime.data_root, runtime.state)?;
            book.read("ui.transactions.list", &read, "gui")
        })
        .map_err(|_| missing())?;
    let Some(Value::List(rows)) = get(&data, "txs") else {
        return Err(missing());
    };
    let row = rows.first().ok_or_else(missing)?;
    if get(&data, "total") != Some(&Value::from(1))
        || !matches!(get(&data, "inputVersion"), Some(Value::Int(_)))
        || get(row, "id") != Some(id)
    {
        return Err(missing());
    }
    Ok(edit_target(row, &data, &Value::Bool(false), query))
}

/// The card and the executor use the same local selection. Direct ID edits cannot
/// silently approve a ranked edit. A user can choose a tied ID in a new turn.
pub(crate) fn guard<'a>(state: &'a Value, args: &Value) -> Result<Option<&'a Value>, AppError> {
    let Some(selection) = selection(state).or_else(|| get(state, CONFIRMED_TARGET)) else {
        return Ok(None);
    };
    if get(selection, "tied") == Some(&Value::Bool(true)) {
        return Err(AppError::new(
            "ambiguous_rank",
            "Several observations tie. Ask the user to select one before editing.",
        ));
    }
    if get(selection, "tied") != Some(&Value::Bool(false))
        || !matches!(get(selection, "inputVersion"), Some(Value::Int(_)))
        || !matches!(get(selection, "id"), Some(Value::Str(_)))
        || get(selection, "id") != get(args, "transaction")
    {
        return Err(AppError::new("rank_required","Read ui.transactions.extremes with the requested filters first. Use the exact unique result ID."));
    }
    Ok(Some(selection))
}

#[test]
fn an_independent_rank_does_not_clear_a_previous_tie() {
    use kassiber_envelope::dict;
    let mut state = dict([(crate::failures::STATE_CHAT_TURN, Value::Bool(true))]);
    let mut rank = |direction: &str, asset: &str, flow: &str, tied: bool| {
        let args = dict([
            ("which", s("largest")),
            ("limit", 1.into()),
            ("direction", s(direction)),
            ("asset", s(asset)),
            ("since", s(if tied { "2024-01-01" } else { "2025-01-01" })),
        ]);
        let data = dict([
            (
                "filters",
                dict([
                    (
                        "asset",
                        if asset.is_empty() {
                            Value::Null
                        } else {
                            s(asset)
                        },
                    ),
                    (
                        "direction",
                        if direction.is_empty() {
                            Value::Null
                        } else {
                            s(direction)
                        },
                    ),
                    ("flow", s(flow)),
                ]),
            ),
            ("largestTied", Value::Bool(tied)),
            ("inputVersion", 1.into()),
            ("largest", Value::List(vec![dict([("id", s("row"))])])),
        ]);
        observe(&mut state, "ui.transactions.extremes", &args, &data);
        guard(&state, &dict([("transaction", s("row"))])).is_ok()
    };
    assert!(!rank("", "BTC", "incoming", true));
    assert!(rank("", "BTC", "outgoing", false));
    assert!(rank("outbound", "BTC", "", false));
    assert!(rank("inbound", "LBTC", "", false));
    assert!(!rank("inbound", "BTC", "", false));
    assert!(!rank("", "", "", false));
}
