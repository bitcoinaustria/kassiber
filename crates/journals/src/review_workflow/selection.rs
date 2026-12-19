//! Plan-only selectors. The artifact and its locked replay always name
//! explicit transactions. A finding narrows the domain checks, never replaces them.
use super::{
    invalid_input, live_quarantines, review_cases, review_operations, review_simulation, Error,
    Scope, Sources,
};
use kassiber_envelope::{dict, get, s, AppError};
use kassiber_pyjson::{PyStr, Value};
use kassiber_store::rusqlite::Connection;
use std::collections::BTreeSet;

pub(super) enum Batch {
    Explicit(Value),
    Payments(Value),
    Exact {
        limit: usize,
        finding: Option<Finding>,
    },
    Prices {
        reason: Value,
        finding: Finding,
    },
}

pub(super) struct Finding {
    query: Value,
    except: BTreeSet<PyStr>,
}

impl Finding {
    fn resolve(
        self,
        conn: &Connection,
        scope: &Scope<'_>,
        as_of: &str,
    ) -> Result<BTreeSet<PyStr>, Error> {
        let mut members =
            review_cases::finding_members(conn, scope, &self.query, |live, profile| {
                live_quarantines(live, profile, as_of)
            })?;
        for id in self.except {
            if !members.remove(&id) {
                return Err(invalid_input("Every exception must belong to this finding"));
            }
        }
        if members.is_empty() {
            return Err(invalid_input("Select at least one member of the finding"));
        }
        Ok(members)
    }
}

impl Batch {
    pub(super) fn parse(operations: &Value) -> Result<Self, Error> {
        let explicit = || Ok(Self::Explicit(review_operations::normalize(operations)?));
        let Value::List(items) = operations else {
            return explicit();
        };
        let [op] = items.as_slice() else {
            return explicit();
        };
        if get(op, "type") == Some(&s("p2p_batch")) {
            if review_operations::canonical(operations)?.len()
                > review_operations::MAX_ARTIFACT_BYTES
            {
                return Err(invalid_input("P2P selector exceeds the size limit"));
            }
            return Ok(Self::Payments(op.clone()));
        }
        let exact = get(op, "type") == Some(&s("pair_exact"));
        let query = get(op, "investigation");
        let prices = get(op, "type") == Some(&s("accept_coarse_prices")) && query.is_some();
        if !exact && !prices {
            return explicit();
        }
        let Value::Dict(fields) = op else {
            return explicit();
        };
        let except = get(op, "except_transaction_ids");
        // type and limit/reason are mandatory. Never drop a misspelled
        // restriction and silently select the entire book instead.
        if fields.len() != 2 + usize::from(query.is_some()) + usize::from(except.is_some())
            || except.is_some() && query.is_none()
            || review_operations::canonical(operations)?.len()
                > review_operations::MAX_ARTIFACT_BYTES
        {
            return Err(invalid_input("Unsupported review selector fields or size"));
        }
        let mut ids = BTreeSet::new();
        if let Some(except) = except {
            let Value::List(values) = except else {
                return Err(invalid_input("Expected a list of exceptions"));
            };
            if !(1..=250).contains(&values.len()) {
                return Err(invalid_input("Name 1 to 250 transaction IDs to leave out"));
            }
            for value in values {
                let Value::Str(id) = value else {
                    return Err(invalid_input("Expected a transaction ID"));
                };
                if !id
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && s.trim() == s && s.len() <= 300)
                    || !ids.insert(id.clone())
                {
                    return Err(invalid_input(
                        "Each exception must name a distinct transaction",
                    ));
                }
            }
        }
        let finding = query.map(|q| Finding {
            query: q.clone(),
            except: ids,
        });
        if exact {
            let limit = match get(op, "limit") {
                Some(Value::Int(n))
                    if n >= &1.into() && n <= &review_operations::MAX_EXACT_PAIRS.into() =>
                {
                    usize::try_from(n).expect("bounded pair count")
                }
                _ => return Err(invalid_input("pair_exact takes a limit from 1 to 250")),
            };
            Ok(Self::Exact { limit, finding })
        } else {
            let reason = get(op, "reason")
                .ok_or_else(|| invalid_input("Price acceptance requires an audit reason"))?
                .clone();
            Ok(Self::Prices {
                reason,
                finding: finding.expect("checked price selector"),
            })
        }
    }

    pub(super) fn expand(
        self,
        conn: &Connection,
        scope: &Scope<'_>,
        as_of: &str,
        sources: &dyn Sources,
    ) -> Result<Value, Error> {
        let operations = match self {
            Self::Explicit(ops) => return Ok(ops),
            Self::Payments(selector) => {
                let ops = kassiber_transactions::bank_statements::p2p::expand_batch(
                    conn,
                    &kassiber_transactions::Scope {
                        workspace_id: scope.workspace_id,
                        profile_id: scope.profile_id,
                    },
                    &selector,
                )?;
                return Ok(review_operations::normalize(&ops)?);
            }
            Self::Prices { reason, finding } => {
                let ids = finding.resolve(conn, scope, as_of)?;
                vec![dict([
                    ("type", s("accept_coarse_prices")),
                    ("reason", reason),
                    (
                        "transaction_ids",
                        Value::List(ids.into_iter().map(Value::Str).collect()),
                    ),
                ])]
            }
            Self::Exact { limit, finding } => {
                let members = finding.map(|f| f.resolve(conn, scope, as_of)).transpose()?;
                // Match over the entire book FIRST. Filtering candidates before
                // matching can make an ambiguous transfer look unopposed.
                let pairs = review_simulation::exact_pairs(conn, scope, sources)?;
                let ops: Vec<_> = pairs
                    .into_iter()
                    .filter(|(out, incoming, _)| {
                        members
                            .as_ref()
                            .is_none_or(|ids| ids.contains(out) || ids.contains(incoming))
                    })
                    .take(limit)
                    .map(|(out, incoming, kind)| {
                        dict([
                            ("type", s("pair")),
                            ("exact_match", Value::Bool(true)),
                            ("out_transaction_id", Value::Str(out)),
                            ("in_transaction_id", Value::Str(incoming)),
                            ("pair_kind", Value::Str(kind)),
                            ("policy", s("carrying-value")),
                            ("reason", s("Exact transfer match without competing legs")),
                        ])
                    })
                    .collect();
                if ops.is_empty() {
                    return Err(AppError::new(
                        "review_case_changed",
                        "No eligible exact transfers remain in this selection",
                    )
                    .into());
                }
                ops
            }
        };
        Ok(review_operations::normalize(&Value::List(operations))?)
    }
}
