//! An explicit split of a BTC payment. The network fee is outside both parts.
use super::*;
use kassiber_custody::{codec, interpretation};
use kassiber_envelope::set;
use kassiber_store::optional::{self, LOAN_REPAYMENTS};

pub(super) struct Split {
    payment: i64,
    interest: i64,
}

fn invalid() -> AppError {
    AppError::new(
        "validation",
        "Enter interest in whole msat, up to the BTC payment excluding its network fee.",
    )
}

pub(super) fn split(
    conn: &Connection,
    profile: &str,
    id: &str,
    role: &str,
    amount: Option<&str>,
    expected_payment: Option<&str>,
) -> Result<Option<Split>> {
    let full = role == "loan_interest_paid";
    if amount.is_none() && !full && expected_payment.is_none() {
        return Ok(None);
    }
    if (amount.is_some() && role != "loan_principal_repaid")
        || (expected_payment.is_some() && amount.is_none())
    {
        return Err(AppError::new(
            "validation",
            "Only principal-repaid accepts an interest amount.",
        ));
    }
    let row = rows(conn, "SELECT t.amount,t.fee,t.amount_includes_fee,t.direction,t.raw_json,
        (SELECT fee_attribution FROM chain_observation_provenance WHERE transaction_id=t.id) AS observation_fee_attribution
        FROM transactions t WHERE t.id=?1 AND t.profile_id=?2 AND t.asset='BTC'
        AND t.direction='outbound' AND t.excluded=0 AND lower(trim(coalesce(t.kind,'')))!='channel_open'
        AND lower(trim(coalesce(t.review_status,''))) NOT IN ('failed','error')
        AND NOT EXISTS(SELECT 1 FROM transaction_pairs WHERE profile_id=?2 AND deleted_at IS NULL
            AND (in_transaction_id=?1 OR out_transaction_id=?1))
        AND NOT EXISTS(SELECT 1 FROM direct_swap_payouts WHERE profile_id=?2 AND deleted_at IS NULL AND out_transaction_id=?1)
        AND NOT EXISTS(SELECT 1 FROM custody_component_transaction_memberships WHERE profile_id=?2 AND transaction_id=?1)
        AND NOT EXISTS(SELECT 1 FROM custody_component_legs l JOIN custody_components c ON c.id=l.component_id
            WHERE l.profile_id=?2 AND c.state='active' AND coalesce(l.anchor_transaction_id,l.transaction_id)=?1)",
        [id, profile])?.pop().ok_or_else(|| AppError::new("validation", "Choose an active, unlinked outgoing Bitcoin payment."))?;
    let payment = movement_parts(&row)
        .0
        .and_then(|n| i64::try_from(n).ok())
        .ok_or_else(invalid)?;
    if expected_payment.is_some_and(|n| n != payment.to_string()) {
        return Err(AppError::new(
            "stale_context",
            "The payment changed. Reopen it and check the interest.",
        ));
    }
    if interpretation::confirmation_has_unsplit_debit(&codec::to_json(&row)) {
        return Err(AppError::new(
            "validation",
            "Separate the network fee before recording interest.",
        ));
    }
    let interest = match amount {
        None => payment,
        Some(s) if s.bytes().all(|c| c.is_ascii_digit()) => {
            s.parse::<i64>().map_err(|_| invalid())?
        }
        _ => return Err(invalid()),
    };
    if interest > payment {
        return Err(invalid());
    }
    Ok((interest > 0).then_some(Split { payment, interest }))
}

impl Split {
    pub(super) fn interest_only(&self) -> bool {
        self.interest == self.payment
    }

    pub(super) fn save(&self, conn: &Connection, profile: &str, id: &str, leg: &str) -> Result<()> {
        optional::ensure(conn, LOAN_REPAYMENTS).map_err(|e| AppError::new(e.code, e.message))?;
        conn.execute("INSERT INTO loan_repayments(leg_id,profile_id,transaction_id,payment_msat,interest_msat)
            VALUES(?,?,?,?,?)", params![leg, profile, id, self.payment, self.interest]).map_err(error)?;
        Ok(())
    }

    pub(super) fn describe(&self, mark: &mut Value) {
        set(mark, "interest_msat", s(self.interest.to_string()));
        set(
            mark,
            "principal_msat",
            s((self.payment - self.interest).to_string()),
        );
    }
}

/// Join by mark revision. A concurrent correction must never lend its
/// interest to a retired mark. The overview reads only the badge flag.
pub(super) fn marks(conn: &Connection, profile: &str, overview: bool) -> Result<Vec<Value>> {
    let (columns, order) = if overview {
        ("l.transaction_id,l.role", "")
    } else {
        ("l.transaction_id,l.loan_id,l.role,l.note,l.created_at,t.direction,t.asset,t.amount,t.occurred_at,t.description",
         "ORDER BY t.occurred_at DESC,l.created_at DESC")
    };
    let has_splits =
        optional::present(conn, LOAN_REPAYMENTS).map_err(|e| AppError::new(e.code, e.message))?;
    let (extra, join) = if has_splits {
        (if overview { ",r.leg_id IS NOT NULL AS has_interest" } else {
            ",CAST(r.interest_msat AS TEXT) AS interest_msat,CAST(r.payment_msat-r.interest_msat AS TEXT) AS principal_msat"
        }, "LEFT JOIN loan_repayments r ON r.leg_id=l.id AND r.profile_id=l.profile_id AND r.transaction_id=l.transaction_id")
    } else {
        ("", "")
    };
    let mut marks = rows(conn,&format!(
        "SELECT {columns}{extra}
         FROM loan_legs l JOIN transactions t ON t.id=l.transaction_id AND t.profile_id=l.profile_id {join}
         WHERE l.profile_id=? AND l.deleted_at IS NULL {order}"),[profile])?;
    if has_splits {
        for mark in &mut marks {
            if overview && get(mark, "has_interest") == Some(&Value::from(1)) {
                set(mark, "has_interest", Value::Bool(true));
            } else if let Value::Dict(fields) = mark {
                fields.retain(|(k, value)| match k {
                    kassiber_pyjson::Key::Str(key) if key.is("has_interest") => false,
                    kassiber_pyjson::Key::Str(key)
                        if key.is("principal_msat") || key.is("interest_msat") =>
                    {
                        !matches!(value, Value::Null)
                    }
                    _ => true,
                });
            }
        }
    }
    Ok(marks)
}
