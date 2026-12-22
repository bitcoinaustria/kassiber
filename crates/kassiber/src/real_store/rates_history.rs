//! Prices for the coins a book holds, read from Kraken's archive when the
//! user presses for them (docs/reference/price-history.md). The network part
//! runs without the book; storing and recalculating happen here.
use super::{error, exchange_read, map_sqlite_error, RealBook};
use exchange_read::{Grant, Source, Step};
use kassiber_envelope::{dict, get, s, truthy, AppError};
use kassiber_pyjson::Value;
use kassiber_rates::history::{self, Need};
use kassiber_runtime::store::{Book, BookContext};

pub(super) const STATUS: &str = "ui.rates.history.status";
pub(super) const FETCH: &str = "ui.rates.history.fetch";

fn pairs(needs: &[Need]) -> Value {
    Value::List(
        needs
            .iter()
            .map(|need| {
                dict([
                    ("pair", s(need.pair.as_str())),
                    ("transactions", Value::from(need.transactions)),
                    ("available", Value::Bool(need.available())),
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

    /// The press itself is the consent, for this one download. Without `pair`
    /// it covers every coin with an unpriced transaction.
    pub(super) fn history_request(
        &mut self,
        args: &Value,
        expected: Option<&BookContext>,
        journals: bool,
    ) -> Result<Step, AppError> {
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
            None => needs.retain(Need::available),
        }
        if needs.is_empty() {
            return Ok(Step::Ready(dict([
                ("provider", s(history::PROVIDER)),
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
                Ok(client.fetch(&needs, &mut |request, cancel| {
                    grant.mint_request(request, cancel)
                }))
            },
            move |book, fetched| {
                let fetched = fetched?;
                let stored = fetched.histories.iter().any(|coin| !coin.is_empty());
                match fetched.error {
                    Some(error) if !stored => return Err(error),
                    _ => {}
                }
                let lock = kassiber_store::WriteLock::begin(book.conn()?, "price_history")
                    .map_err(|e| error(map_sqlite_error(e)))?;
                let loaded = history::store(lock.conn(), &fetched.histories)?;
                lock.commit().map_err(|e| error(map_sqlite_error(e)))?;
                let journals = if stored && journals {
                    book.recalculated()?
                } else {
                    Value::Null
                };
                Ok(dict([
                    ("provider", s(history::PROVIDER)),
                    ("pairs", loaded),
                    (
                        "error",
                        fetched
                            .error
                            .as_ref()
                            .map_or(Value::Null, super::rates_rebuild::error_payload),
                    ),
                    ("journals", journals),
                ]))
            },
        ))
    }
}
