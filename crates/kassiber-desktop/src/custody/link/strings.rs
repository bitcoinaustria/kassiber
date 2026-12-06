//! Copy for the "Link several" flow, backed by `review:transfersPage.linkSeveral.*`.

use crate::i18n::{t, tc, tr};

pub fn toggle() -> String {
    t("review:transfersPage.linkSeveral.toggle")
}

pub fn toggle_hint() -> String {
    t("review:transfersPage.linkSeveral.toggleHint")
}

pub fn start_from() -> String {
    t("review:transfersPage.linkSeveral.startFrom")
}

pub fn one_send() -> String {
    t("review:transfersPage.linkSeveral.oneSend")
}

pub fn one_send_hint() -> String {
    t("review:transfersPage.linkSeveral.oneSendHint")
}

pub fn one_receipt() -> String {
    t("review:transfersPage.linkSeveral.oneReceipt")
}

pub fn one_receipt_hint() -> String {
    t("review:transfersPage.linkSeveral.oneReceiptHint")
}

pub fn title() -> String {
    t("review:transfersPage.linkSeveral.title")
}

pub fn subtitle() -> String {
    t("review:transfersPage.linkSeveral.subtitle")
}

pub fn subtitle_check() -> String {
    t("review:transfersPage.linkSeveral.subtitleCheck")
}

pub fn slot_tick(receipts: bool) -> String {
    if receipts {
        t("review:transfersPage.linkSeveral.slotTickReceipts")
    } else {
        t("review:transfersPage.linkSeveral.slotTickSends")
    }
}

pub fn ticked(n: usize) -> String {
    let count = n.to_string();
    tr(
        "review:transfersPage.linkSeveral.ticked",
        &[("count", &count)],
    )
}

pub fn several_label(receipts: bool) -> String {
    if receipts {
        t("review:transfersPage.linkSeveral.severalLabelReceipts")
    } else {
        t("review:transfersPage.linkSeveral.severalLabelSends")
    }
}

/// A row that cannot be ticked: why.
pub fn only_one_to_one() -> String {
    t("review:transfersPage.linkSeveral.onlyOneToOne")
}

pub fn swaps_note() -> String {
    t("review:transfersPage.linkSeveral.swapsNote")
}

pub fn diff_none() -> String {
    t("review:transfersPage.linkSeveral.diffNone")
}

pub fn diff_fee(fee: &str) -> String {
    tr("review:transfersPage.linkSeveral.diffFee", &[("fee", fee)])
}

pub fn diff_rest(fee: Option<&str>, rest: &str) -> String {
    match fee {
        Some(f) => tr(
            "review:transfersPage.linkSeveral.diffRestWithFee",
            &[("rest", rest), ("fee", f)],
        ),
        None => tr(
            "review:transfersPage.linkSeveral.diffRest",
            &[("rest", rest)],
        ),
    }
}

pub fn diff_more(amount: &str) -> String {
    tr(
        "review:transfersPage.linkSeveral.diffMore",
        &[("amount", amount)],
    )
}

pub fn review(n: usize) -> String {
    tc("review:transfersPage.linkSeveral.review", n, &[])
}

pub fn confirm(n: usize) -> String {
    tc("review:transfersPage.linkSeveral.confirm", n, &[])
}

pub fn limit(n: usize) -> String {
    let count = n.to_string();
    tr(
        "review:transfersPage.linkSeveral.limit",
        &[("count", &count)],
    )
}

pub fn links_title() -> String {
    t("review:transfersPage.linkSeveral.linksTitle")
}

pub fn plan_title() -> String {
    t("review:transfersPage.linkSeveral.planTitle")
}

pub fn plan_bound(version: &str) -> String {
    tr(
        "review:transfersPage.linkSeveral.planBound",
        &[("version", version)],
    )
}

pub fn plan_counts() -> String {
    t("review:transfersPage.linkSeveral.planCounts")
}

pub fn several_warn_before() -> String {
    t("review:transfersPage.linkSeveral.warnBefore")
}

pub fn several_warn_same_wallet() -> String {
    t("review:transfersPage.linkSeveral.warnSameWallet")
}

/// The core could not give every ticked transaction a part of the other side.
pub fn refused_fit(into_receipt: bool) -> String {
    if into_receipt {
        t("review:transfersPage.linkSeveral.refusedFitIntoReceipt")
    } else {
        t("review:transfersPage.linkSeveral.refusedFitFromSend")
    }
}
