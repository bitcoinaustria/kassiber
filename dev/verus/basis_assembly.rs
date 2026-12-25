use super::{insert, section, source, unique};

// Translate successful Decimal calls to uninterpreted functions, retaining
// every operation and its operand order. Local lets model sequential writes.
fn expression(code: &str) -> String {
    code.replace(['&', '?'], "")
        .replace("gt13(self.qty, zero())", "positive(qty)")
        .replace("gt13(self.quantity(from), zero())", "positive(quantity)")
        .replace("self.cost.get(from).unwrap_or(zero())", "source")
        .replace("self.qty = ", "let qty = ")
        .replace("self.cost = ", "let cost = ")
        .replace("self.qty", "qty")
        .replace("self.cost", "cost")
        .replace("Ok(zero())", "0")
        .replace("zero()", "0")
        .replace("state.basis(lots, lot)", "basis")
        .replace("view.crypto_in", "original")
}

pub(super) fn build() -> String {
    let mut proof = include_str!("basis.rs").to_owned();
    let pool = source("tax-engine/core/src/pool.rs");
    let wallets = source("tax-engine/core/src/wallets.rs");
    let route = section(&pool, "impl LotMethod for MovingAverageAt {", "\n    }");
    let route = unique(route, "        let pool = pool_id(&event.notes)?;\n").1;
    let lookup = "let alt = self.find(lots, state, bound, Regime::Alt, None)?.is_some();
                let neu = self
                    .find(lots, state, bound, Regime::Neu, Some(&pool))?
                    .is_some();";
    unique(route, lookup);
    let diagnostic = section(route, "return Err(EngineError::value(format!(", ")));");
    insert(
        &mut proof,
        "route",
        &route
            .replace("regime_from_notes(&event.notes)?", "marker")
            .replace(lookup, "")
            .replace(&format!("EngineError::value(format!({diagnostic}))"), "()")
            .replace("self.seek_alt(lots, state, bound)", "Ok(Regime::Alt)")
            .replace(
                "self.seek_neu(lots, state, bound, needed, event, &pool)",
                "Ok(Regime::Neu)",
            ),
    );
    // The local contracts below rely on these call sites. Force a review
    // when the ordering, pool, recipient, lot id or amount changes.
    let refund = section(
        &pool,
        "        let taken = consumed(needed, &amount)?;
        let average = if event.country.returned {\n",
        "
        } else {
            self.pool_average(pool)?
        };
        self.pools
            .entry(pool.to_owned())
            .or_default()
            .deduct(&taken, &average)?;
        state.partial[lot] = Some(zero());",
    );
    insert(
        &mut proof,
        "refund",
        &expression(refund)
            .replace("event.fiat_taxable_amount()", "value")
            .replace("event.crypto_balance_change()", "units")
            .replace(
                "self.pools.entry(pool.to_owned()).or_default().cost",
                "cost",
            )
            .replace("gt13(", "above("),
    );
    unique(
        &wallets,
        "let taken = holdings.take(from, crypto_fee, entry)?;
                    holdings.move_cost(from, None, &unit, &taken)?;",
    );
    unique(
        &wallets,
        "if from != to && gt13(crypto_received, &zero())? {
                        let unit = holdings.average(from)?;
                        let taken = holdings.take(from, crypto_received, entry)?;
                        for (lot, amount) in &taken {
                            holdings.put(to, *lot, amount.clone())?;
                        }
                        holdings.move_cost(from, Some(to), &unit, &taken)?;",
    );
    let avg = section(
        &pool,
        "    fn average(&self) -> EngineResult<Decimal> {\n",
        "\n    }",
    );
    insert(&mut proof, "average", &expression(avg));
    let deduct = section(
        &pool,
        "    fn deduct(&mut self, amount: &Decimal, average: &Decimal) -> EngineResult<()> {\n",
        "        Ok(())",
    );
    insert(&mut proof, "deduct", &expression(deduct));
    let sync = section(
        &pool,
        "            let remaining = state.partial[lot].as_ref().unwrap_or(&view.crypto_in);\n",
        "\n        }\n        self.last_synced = Some(upper);",
    );
    insert(&mut proof, "sync", &expression(sync));
    let include = section(
        &pool,
        "        target.sync(lots, state, bound, |lot| {\n",
        "\n        })",
    );
    insert(
        &mut proof,
        "include",
        &(include
            .replace("regimes[lot].clone()? != Regime::Neu", "!neu")
            .replace(
                "return Ok(false);\n            }\n            Ok(",
                "false\n            } else { ",
            )
            .replace(
                "lot_pools[lot].as_deref().map_err(Clone::clone)?",
                "lot_pool",
            )
            .strip_suffix(')')
            .unwrap()
            .to_owned()
            + " }"),
    );
    let moved = section(
        &wallets,
        "        let mut moved = zero();\n        for (_, amount) in taken {\n            moved = ",
        ";\n        }",
    );
    insert(&mut proof, "accumulate", &expression(moved));
    let debit = section(
        &wallets,
        "        let left = if gt13(&self.quantity(from)?, &zero())? {",
        ";\n        self.cost.insert(from, left);",
    );
    insert(
        &mut proof,
        "debit",
        &expression(&format!(
            "if gt13(&self.quantity(from)?, &zero())? {{{debit}"
        )),
    );
    let credit = section(&wallets, "        if let Some(to) = to {\n            let cost = self.cost.entry(to).or_insert_with(zero);\n            *cost = ", ";\n        }");
    insert(&mut proof, "credit", &expression(credit));
    proof
}
