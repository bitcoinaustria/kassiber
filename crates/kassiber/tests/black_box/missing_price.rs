//! One receipt without a price explains the sales after it: the case list, the
//! Review badge, the cause groups and the quarantine page all count one open
//! question, and any doubt keeps every sale open.

use serde_json::{json, Value};

use crate::support::Sandbox;

fn book() -> Sandbox {
    let mut book = Sandbox::book(
        "INSERT INTO workspaces(id,label,created_at) VALUES('w','Main','2025-01-01');
         INSERT INTO profiles(id,workspace_id,label,fiat_currency,created_at)
           VALUES('p','w','Book','EUR','2025-01-01');
         INSERT INTO settings(key,value) VALUES('context_workspace','w'),('context_profile','p');
         INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
           ('a','w','p','First','custom','{}','2025-01-01'),
           ('b','w','p','Second','custom','{}','2025-01-01');
         INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,
             amount,fee,occurred_at,kind,fiat_currency,fiat_rate_exact,fiat_value_exact,created_at) VALUES
           ('receipt','w','p','a','r','BTC','inbound',300003000,0,'2025-03-03T11:00:00Z','deposit',NULL,NULL,NULL,'2025-03-03'),
           ('sale1','w','p','a','s1','BTC','outbound',100000000,1000,'2025-06-01T00:00:00Z','sell','EUR','65000','65','2025-12-01'),
           ('sale2','w','p','a','s2','BTC','outbound',100000000,1000,'2025-06-02T00:00:00Z','sell','EUR','65000','65','2025-12-01'),
           ('sale3','w','p','a','s3','BTC','outbound',100000000,1000,'2025-06-03T00:00:00Z','sell','EUR','65000','65','2025-12-01');",
    );
    book.journal_clock("2026-03-04T05:06:07Z");
    book
}

fn read(book: &Sandbox, kind: &str, args: Value) -> Value {
    let lines = book.daemon(&[json!({"request_id":"read","kind":kind,"args":args})]);
    let reply: Value = serde_json::from_str(&lines[0]).unwrap();
    assert_eq!(reply["kind"], kind, "{reply}");
    reply["data"].clone()
}

fn waiting(book: &Sandbox) -> Value {
    book.machine(&["review", "cases"]).json()["data"]["waiting_count"].clone()
}

#[test]
fn one_missing_price_is_one_question_on_every_surface() {
    let book = book();
    let live = &book.machine(&["review", "cases"]).json()["data"];
    assert_eq!(live["cases"].as_array().unwrap().len(), 1, "{live}");
    assert_eq!(live["cases"][0]["transaction_id"], "receipt");
    assert_eq!(live["cases"][0]["waiting_count"], 3);

    book.machine(&["journals", "process"]).json();
    let badges = read(&book, "ui.review.badges", json!({}));
    assert_eq!(badges["quarantine"], 4, "{badges}");
    assert_eq!(badges["quarantine_attention"], 1);
    let page = read(&book, "ui.journals.quarantine", json!({"scope":"waiting"}));
    assert_eq!(page["summary"]["attention_count"], 1, "{page}");
    assert_eq!(page["summary"]["group_count"], 1);
    let sale = &page["items"][0];
    assert_eq!(sale["reason"], "insufficient_lots");
    assert_eq!(sale["root"]["transaction_id"], "receipt");
    assert_eq!(
        sale["actions"],
        json!([{"kind":"resolve_root","transaction_id":"receipt"}])
    );
    let groups = &book.machine(&["journals", "quarantine", "groups"]).json()["data"];
    assert_eq!(groups["root_group_count"], 1, "{groups}");
    assert_eq!(groups["by_root"][0]["dependent_count"], 3);

    // The answer clears them all, as the grouping said it would.
    let resolve = "journals quarantine resolve price-override --group-id root:receipt --fiat-value 150 --reprocess";
    let resolved = book.machine(&resolve.split(' ').collect::<Vec<_>>()).json();
    assert_eq!(
        resolved["data"]["dependents_cleared"]["count"], 3,
        "{resolved}"
    );
    let badges = read(&book, "ui.review.badges", json!({}));
    assert_eq!(badges["quarantine"], 0, "{badges}");
}

#[test]
fn any_doubt_about_the_missing_price_keeps_every_sale_open() {
    // Stored holds of an outdated journal run no longer name the price.
    let stale = book();
    stale.machine(&["journals", "process"]).json();
    stale.sql("UPDATE profiles SET journal_input_version=journal_input_version+1");
    let badges = read(&stale, "ui.review.badges", json!({}));
    assert_eq!(badges["quarantine_attention"], 4, "{badges}");

    let book = book();
    for (change, back) in [
        // One msat short, counting the fees.
        (
            "UPDATE transactions SET amount=300002999 WHERE id='receipt'",
            "UPDATE transactions SET amount=300003000 WHERE id='receipt'",
        ),
        (
            "UPDATE transactions SET wallet_id='b' WHERE id='receipt'",
            "UPDATE transactions SET wallet_id='a' WHERE id='receipt'",
        ),
        (
            "UPDATE transactions SET occurred_at='2025-06-01T12:00:00Z' WHERE id='receipt'",
            "UPDATE transactions SET occurred_at='2025-03-03T11:00:00Z' WHERE id='receipt'",
        ),
        // A send nobody classified may be a transfer, not a sale.
        (
            "UPDATE transactions SET kind='withdrawal' WHERE id='sale1'",
            "UPDATE transactions SET kind='sell' WHERE id='sale1'",
        ),
        // A sale the owner put on older coins needs older coins.
        (
            "UPDATE transactions SET at_regime_override='alt' WHERE id='sale1'",
            "UPDATE transactions SET at_regime_override=NULL WHERE id='sale1'",
        ),
        // Two receipts without a price are two questions.
        (
            "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,occurred_at,kind,created_at)
             VALUES('other','w','p','a','o','BTC','inbound',300003000,'2025-03-04T11:00:00Z','buy','2025-03-04')",
            "DELETE FROM transactions WHERE id='other'",
        ),
    ] {
        book.sql(change);
        assert_eq!(waiting(&book), 0, "{change}");
        book.sql(back);
        assert_eq!(waiting(&book), 3, "{back}");
    }
}
