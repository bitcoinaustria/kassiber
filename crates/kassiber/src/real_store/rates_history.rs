//! Prices for the coins a book holds, read from Kraken's archive when the
//! user requests them or completes a Smart Import online
//! (docs/reference/price-history.md). The network part
//! runs without the book; storing and recalculating happen here.
use super::{error, exchange_read, map_sqlite_error, RealBook};
use exchange_read::{Grant, Source, Step};
use kassiber_envelope::{dict, get, s, truthy, AppError};
use kassiber_pyjson::Value;
use kassiber_rates::history::{self, approximate, Need};
use kassiber_runtime::store::{Book, BookContext};

pub(super) const STATUS: &str = "ui.rates.history.status";
pub(super) const FETCH: &str = "ui.rates.history.fetch";

enum Download {
    Exact(history::Fetched),
    Approximate(approximate::Approximate),
}

fn pairs(needs: &[Need]) -> Value {
    Value::List(
        needs
            .iter()
            .map(|need| {
                dict([
                    ("pair", s(need.pair.as_str())),
                    ("transactions", Value::from(need.transactions)),
                    ("available", Value::Bool(need.available())),
                    ("approximate", Value::Bool(need.approximate())),
                ])
            })
            .collect(),
    )
}

impl RealBook {
    fn history_needs(&mut self) -> Result<Vec<Need>, AppError> {
        let (_, profile) = self.resolve_scope(None, None)?;
        kassiber_journals::report_blockers::price_needs(self.conn()?, &profile)
    }

    /// Which coins have transactions without a price. Reads the book only.
    pub(super) fn history_status(&mut self) -> Result<Value, AppError> {
        let needs = self.history_needs()?;
        Ok(dict([
            ("provider", s(history::PROVIDER)),
            ("pairs", pairs(&needs)),
        ]))
    }

    /// The caller authorizes the named provider for this download. Without
    /// `pair` it covers every eligible coin with an unpriced transaction.
    pub(super) fn history_request(
        &mut self,
        args: &Value,
        expected: Option<&BookContext>,
        journals: bool,
    ) -> Result<Step, AppError> {
        let provider = match get(args, "provider").or_else(|| get(args, "source")) {
            None | Some(Value::Null) => history::PROVIDER,
            Some(name) => [history::PROVIDER, approximate::PROVIDER]
                .into_iter()
                .find(|known| kassiber_envelope::py_str(name) == *known)
                .ok_or_else(|| {
                    AppError::new("validation", "provider must be kraken or defillama")
                })?,
        };
        let rough = provider == approximate::PROVIDER;
        let source = Source::setup(self, expected)?;
        let mut needs = self.history_needs()?;
        match get(args, "pair").filter(|pair| truthy(pair)) {
            Some(Value::Str(pair)) => {
                let wanted = Need::whole(pair.as_str().unwrap_or(""))?;
                needs.retain(|need| need.pair == wanted.pair);
                if needs.is_empty() {
                    needs.push(wanted);
                }
            }
            Some(_) => return Err(AppError::new("validation", "pair must be a string")),
            None if rough => needs.retain(Need::approximate),
            None => needs.retain(Need::available),
        }
        if needs.is_empty() {
            return Ok(Step::Ready(dict([
                ("provider", s(provider)),
                ("pairs", Value::List(Vec::new())),
                ("error", Value::Null),
                ("journals", Value::Null),
            ])));
        }
        let client = self.rates.history();
        Ok(Step::read(
            source,
            Grant::default(),
            move |grant| {
                let consent = &mut |request: &_, cancel| grant.mint_request(request, cancel);
                Ok(if rough {
                    Download::Approximate(client.approximate(&needs, consent))
                } else {
                    Download::Exact(client.fetch(&needs, consent))
                })
            },
            move |book, fetched| {
                let fetched = fetched?;
                let (stored, failure) = match &fetched {
                    Download::Exact(found) => (
                        found.histories.iter().any(|coin| !coin.is_empty()),
                        &found.error,
                    ),
                    Download::Approximate(found) => (!found.is_empty(), &found.error),
                };
                if let (Some(error), false) = (failure, stored) {
                    return Err(error.clone());
                }
                if rough {
                    // Turns the dollar prices into euro.
                    kassiber_rates::ensure_bundled_seed(book.conn()?, None, false)?;
                }
                let lock = kassiber_store::WriteLock::begin(book.conn()?, "price_history")
                    .map_err(|e| error(map_sqlite_error(e)))?;
                let loaded = match &fetched {
                    Download::Exact(found) => history::store(lock.conn(), &found.histories)?,
                    Download::Approximate(found) => approximate::store(lock.conn(), found)?,
                };
                lock.commit().map_err(|e| error(map_sqlite_error(e)))?;
                let journals = if stored && journals {
                    book.recalculated()?
                } else {
                    Value::Null
                };
                Ok(dict([
                    ("provider", s(provider)),
                    ("pairs", loaded),
                    (
                        "error",
                        failure
                            .as_ref()
                            .map_or(Value::Null, super::rates_rebuild::error_payload),
                    ),
                    ("journals", journals),
                ]))
            },
        ))
    }
}
