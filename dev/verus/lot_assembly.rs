use super::{body, insert, section, source};

pub(super) fn build() -> String {
    let mut proof = include_str!("lots.rs").to_owned();
    let methods = source("tax-engine/core/src/methods.rs");
    let cursor = source("tax-engine/core/src/cursor.rs");
    let pool = source("tax-engine/core/src/pool.rs");
    insert(&mut proof, "available", section(&methods,
        "    fn available(&self, lots: &[LotView], lot: usize) -> EngineResult<Option<Decimal>> {\n", "\n    }"));
    // Omit only the known fiat override calculation. Keep every write to
    // partial, including any added after the reservation.
    let take = section(&methods, "    ) -> EngineResult<Selection> {\n", "\n    }");
    let fiat = "        let basis = self.basis(lots, lot);
        let unit_cost_basis_override = if eq13(basis, &lots[lot].fiat_in_with_fee)? {
            None
        } else {
            Some(div(basis, &lots[lot].crypto_in)?)
        };";
    super::unique(take, fiat);
    insert(
        &mut proof,
        "reserve",
        &take.replace(fiat, "").replace(
            "            unit_cost_basis_override,\n            taxable_event_unit_cost_basis: None,\n",
            "",
        ),
    );
    let restore = section(
        super::unique(&cursor, "        let mut carried: Option<Decimal>").0,
        "        if let Some((lot, amount)) = &self.current {\n",
        "\n        }",
    );
    insert(
        &mut proof,
        "restore",
        &format!("if let Some((lot, amount)) = &self.current {{\n{restore}\n}}")
            .replace("check_non_negative(\"amount\", amount)?;", "")
            .replace("self.state.", "state."),
    );
    let choose = section(
        &cursor,
        "            check_non_negative(\"acquired_lot_amount\", &selection.amount)?;\n",
        "            check_fragment(",
    );
    insert(&mut proof, "choose", choose);
    let update = section(&cursor, "                crypto_amount: amount,\n                unit_cost_basis_override: selection.unit_cost_basis_override,\n                cost_override: None,\n            });\n", "\n        }\n        self.next += 1;");
    insert(
        &mut proof,
        "consume",
        &update.replace("break;", "return Ok((amount, 0));"),
    );
    insert(
        &mut proof,
        "consumed",
        body(
            &pool,
            "fn consumed(needed: &Decimal, available: &Decimal) -> EngineResult<Decimal>",
        ),
    );
    let wallets = source("tax-engine/core/src/wallets.rs");
    let take = section(
        &wallets,
        "            let portion = &mut portions[index];\n",
        "\n        }\n    }",
    );
    insert(
        &mut proof,
        "take",
        &take
            .replace("std::mem::replace(", "replace(")
            .replace("return Ok(taken);", "return Ok((taken, 0));"),
    );
    let put = section(&wallets,  "match portions.iter_mut().find(|portion| portion.lot == lot) {\n            Some(portion) => ", ",\n            None => portions.push(Portion { lot, amount }),");
    insert(&mut proof, "put", &format!("{put};"));
    let seek = section(&methods,
        "        let start = self.from_index;\n        let mut selected = None;\n        for lot in start..=bound.min(lots.len().saturating_sub(1)) {\n",
        "\n        }\n        match selected {");
    insert(&mut proof, "seek", seek);
    let fifo = section(&methods, "impl LotMethod for Fifo {", "\n    }");
    let finish = super::unique(fifo, "        match selected {").1;
    insert(&mut proof, "finish", &format!("match selected {{{finish}"));
    proof
}
