//! Construct both the sizing probe and the final unsigned transaction with
//! BDK. Neither the old signatures nor a size guess enter the new PSBT.
use super::*;
use bdk_wallet::TxOrdering;
use bitcoin::Psbt;
use payment::{Fee, Payment};

impl Parent {
    pub(in crate::draft) fn create(
        self,
        wallet: &mut Wallet,
        args: &Value,
        extra: Option<u64>,
        fresh: &Address,
    ) -> Result<Built> {
        let child = matches!(self.method, Method::Child(_) | Method::Spend(_));
        if let Method::Spend(index) = self.method {
            return self.spend(wallet, args, index, fresh);
        }
        let (destination, payees, inputs, tracked) = match self.method {
            Method::Options | Method::Spend(_) => return Err(invalid()),
            Method::Cancel => {
                let r = self.replacement.as_ref().ok_or_else(unavailable)?;
                if r.inputs.len() > payment::MAX_INPUTS || !wallet.is_mine(fresh.script_pubkey()) {
                    return Err(unavailable());
                }
                (
                    fresh.clone(),
                    vec![(fresh.clone(), Amount::ZERO)],
                    r.inputs.clone(),
                    r.change,
                )
            }
            Method::Child(index) => {
                let coin = self.outputs.get(&index).ok_or_else(unavailable)?;
                let dest = fresh.clone();
                (
                    dest.clone(),
                    vec![(dest, Amount::ZERO)],
                    vec![coin.value.to_sat()],
                    Some(index),
                )
            }
            Method::Replace(additional) => {
                let r = self.replacement.as_ref().ok_or_else(unavailable)?;
                let mut values = r.inputs.clone();
                if let Some(value) = extra {
                    values.push(value);
                }
                if values.len() > payment::MAX_INPUTS {
                    return Err(payment::too_large());
                }
                let destination = match r.change {
                    Some(vout) => self.outputs[&vout].address.clone(),
                    None if additional.is_some() => fresh.clone(),
                    None => return Err(funds()),
                };
                (destination, r.payees.clone(), values, r.change)
            }
        };
        let budget = match args.get("batch_fee_limit_sat") {
            Some(_) if payees.len() > 1 => {
                number(args, "batch_fee_limit_sat", payment::MAX_BATCH_FEE)?
            }
            Some(_) => return Err(invalid()),
            None => payment::DEFAULT_BUDGET,
        };
        let requested = Fee::parse(args, budget)?;
        let total = input_total(&inputs)?;
        let probe = self.build(wallet, &destination, if child { 0 } else { self.fee })?;
        let size = payment::max_vbytes(wallet, &probe)?;
        if size > Transaction::MAX_STANDARD_WEIGHT.to_vbytes_floor() {
            return Err(payment::too_large());
        }
        let fee_sat = self.cost(requested, size, child)?;
        let psbt = self.build(wallet, &destination, fee_sat)?;
        let max_vbytes = payment::max_vbytes(wallet, &psbt)?;
        if max_vbytes != size {
            return Err(funds());
        }
        let tx = &psbt.unsigned_tx;
        if tx.compute_txid() == self.id
            || tx.input.len() != inputs.len()
            || psbt
                .inputs
                .iter()
                .any(|i| !i.partial_sigs.is_empty() || i.final_script_witness.is_some())
            || psbt
                .inputs
                .iter()
                .zip(&inputs)
                .any(|(i, value)| i.witness_utxo.as_ref().map(|p| p.value.to_sat()) != Some(*value))
        {
            return Err(stale());
        }
        let fee = Amount::from_sat(fee_sat);
        let intent = Payment::bump(
            payees,
            child || matches!(self.method, Method::Cancel),
            fee,
            budget,
        );
        let mut amounts = intent.inspect(&psbt, &destination, total, max_vbytes)?;
        self.annotate(&mut amounts, args, requested, max_vbytes, tracked, fee_sat);
        Ok(Built {
            psbt,
            input_values: inputs,
            amounts,
            max_vbytes,
        })
    }

    // A normal single-recipient payment from one explicitly selected mempool
    // output. Never turn a self-only CPFP or replacement into a payment.
    fn spend(
        &self,
        wallet: &mut Wallet,
        args: &Value,
        vout: u32,
        change: &Address,
    ) -> Result<Built> {
        let coin = self.outputs.get(&vout).ok_or_else(unavailable)?;
        let point = OutPoint::new(self.id, vout);
        let mut payment = Payment::parse(args, wallet.network())?;
        let requested = Fee::parse(args, payment::DEFAULT_BUDGET)?;
        let create = |wallet: &mut Wallet, payment: &Payment| {
            payment.create(wallet, &[point], change, &payment::Selection::Manual)
        };
        payment.set_package_fee(0);
        let probe = create(wallet, &payment)?;
        let size = payment::max_vbytes(wallet, &probe)?;
        let fee_sat = self.cost(requested, size, true)?;
        payment.set_package_fee(fee_sat);
        let psbt = create(wallet, &payment)?;
        let max_vbytes = payment::max_vbytes(wallet, &psbt)?;
        if size != max_vbytes
            || psbt.unsigned_tx.input.len() != 1
            || psbt.unsigned_tx.input[0].previous_output != point
            || psbt.inputs.len() != 1
            || psbt.inputs[0].witness_utxo.as_ref() != self.tx.output.get(vout as usize)
        {
            return Err(stale());
        }
        let mut amounts = payment.inspect(&psbt, change, coin.value, max_vbytes)?;
        self.annotate(
            &mut amounts,
            args,
            requested,
            max_vbytes,
            Some(vout),
            fee_sat,
        );
        Ok(Built {
            psbt,
            input_values: vec![coin.value.to_sat()],
            amounts,
            max_vbytes,
        })
    }

    fn annotate(
        &self,
        amounts: &mut Value,
        args: &Value,
        requested: Fee,
        max_vbytes: u64,
        tracked: Option<u32>,
        fee_sat: u64,
    ) {
        let child = matches!(self.method, Method::Child(_) | Method::Spend(_));
        if let Fee::Rate(n) = requested {
            if let Some(obj) = amounts.as_object_mut() {
                obj.remove("absolute_fee");
            }
            if n % 10 == 0 {
                amounts["sat_vb"] = json!(n / 10);
            } else {
                amounts["rate_tenths"] = json!(n);
            }
        }
        amounts["fee_bump"] = args["fee_bump"].clone();
        amounts["acceleration"] = json!({
            "parent_wtxid":self.tx.compute_wtxid().to_string(),
            "parent_fee_sat":self.fee, "parent_vbytes":self.size(),
            "tracked_vout":tracked,
            "extra_fee_sat":if child { fee_sat } else { fee_sat-self.fee },
            "total_fee_sat":if child { fee_sat+self.fee } else { fee_sat },
            "total_max_vbytes":if child { max_vbytes+self.size() } else { max_vbytes },
        });
    }

    fn cost(&self, requested: Fee, size: u64, child: bool) -> Result<u64> {
        let original = self.size();
        let fee = match requested {
            Fee::Rate(rate) if child => (rate * (original + size))
                .div_ceil(10)
                .checked_sub(self.fee)
                .ok_or_else(low)?,
            Fee::Rate(rate) => (rate * size).div_ceil(10),
            Fee::Absolute(n) => n.to_sat(),
        };
        // Be conservative about relay policy. A replacement must pay at least
        // 1 sat/vB more on its own size and add at least that much in sats.
        // For CPFP the package rate must improve and the child must relay.
        let scaled = u128::from(self.fee) * u128::from(size);
        let min = if child {
            let at_old = u64::try_from(scaled / u128::from(original)).map_err(|_| low())?;
            size.max(at_old.checked_add(1).ok_or_else(low)?)
        } else {
            let at_old = u64::try_from(scaled.div_ceil(u128::from(original))).map_err(|_| low())?;
            self.fee.max(at_old).checked_add(size).ok_or_else(low)?
        };
        if fee < min {
            return Err(low());
        }
        if fee > size * 100 {
            return Err(AppError::new(
                "bump_high",
                "The new transaction would exceed 100 sat/vB.",
            ));
        }
        Ok(fee)
    }

    fn build(&self, wallet: &mut Wallet, change: &Address, fee: u64) -> Result<Psbt> {
        let mut b = match self.method {
            Method::Options | Method::Spend(_) => return Err(invalid()),
            Method::Cancel => {
                let mut b = wallet.build_fee_bump(self.id).map_err(|_| unavailable())?;
                b.set_recipients(vec![])
                    .nlocktime(self.tx.lock_time)
                    .set_exact_sequence(self.tx.input[0].sequence);
                b
            }
            Method::Replace(extra) => {
                let mut b = wallet.build_fee_bump(self.id).map_err(|_| unavailable())?;
                b.nlocktime(self.tx.lock_time)
                    .set_exact_sequence(self.tx.input[0].sequence);
                if let Some(point) = extra {
                    b.add_utxo(point).map_err(|_| stale())?;
                }
                b
            }
            Method::Child(vout) => {
                let mut b = wallet.build_tx();
                b.add_utxo(OutPoint::new(self.id, vout))
                    .map_err(|_| unavailable())?;
                b
            }
        };
        b.manually_selected_only()
            .ordering(TxOrdering::Untouched)
            .drain_to(change.script_pubkey())
            .fee_absolute(Amount::from_sat(fee));
        let psbt = b.finish().map_err(|_| funds())?;
        let tx = &psbt.unsigned_tx;
        match self.method {
            Method::Child(vout) => {
                if tx.input.len() != 1
                    || tx.input[0].previous_output != OutPoint::new(self.id, vout)
                    || tx.output.len() != 1
                {
                    return Err(stale());
                }
            }
            Method::Cancel => {
                if tx.version != self.tx.version
                    || tx.lock_time != self.tx.lock_time
                    || tx.input.len() != self.tx.input.len()
                    || tx.input.iter().zip(&self.tx.input).any(|(new, old)| {
                        new.previous_output != old.previous_output || new.sequence != old.sequence
                    })
                    || tx.output.len() != 1
                    || tx.output[0].script_pubkey != change.script_pubkey()
                {
                    return Err(stale());
                }
            }
            Method::Replace(extra) => {
                if tx.version != self.tx.version
                    || tx.lock_time != self.tx.lock_time
                    || tx.input.len() != self.tx.input.len() + usize::from(extra.is_some())
                    || tx.input.iter().zip(&self.tx.input).any(|(new, old)| {
                        new.previous_output != old.previous_output || new.sequence != old.sequence
                    })
                    || extra.is_some_and(|p| tx.input.last().is_none_or(|i| i.previous_output != p))
                {
                    return Err(stale());
                }
                let n = self
                    .replacement
                    .as_ref()
                    .ok_or_else(unavailable)?
                    .payees
                    .len();
                if tx.output.len() != n + 1 {
                    return Err(funds());
                }
            }
            Method::Options | Method::Spend(_) => return Err(invalid()),
        }
        Ok(psbt)
    }
}
