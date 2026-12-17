//! Country reports read the stored journal the way the review figures do:
//! a transaction reviewed as not taxable is on no form, and amounts round
//! from the exact decimals, not their REAL copies.
use kassiber_envelope::{dict, get};
use kassiber_pyjson::Value;
use kassiber_store::Book;

const FIXTURE: &str = include_str!("data/book.sql");

#[test]
fn us_form_8949_respects_reviewed_taxability() {
    let directory = tempfile::tempdir().unwrap();
    let book = Book::create(directory.path(), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(FIXTURE).unwrap();
    conn.execute_batch(
        "DELETE FROM journal_quarantines;
         DELETE FROM journal_entries;
         UPDATE profiles SET tax_country='us', fiat_currency='USD' WHERE id='p';
         UPDATE transactions SET taxability_override=0 WHERE id='no-tax';
         INSERT INTO journal_entries
             (id,workspace_id,profile_id,transaction_id,wallet_id,account_id,occurred_at,
              entry_type,asset,quantity,proceeds,cost_basis,gain_loss,capital_gains_type,created_at)
         VALUES ('hidden','ws','p','no-tax','hot','acct','2025-02-01T00:00:00Z',
                 'disposal','BTC',-100001,100,10,90,'short','fixed');",
    )
    .unwrap();
    let (_, profile) = kassiber_setup::references::scope(conn, &dict::<&str>([])).unwrap();
    let cut = kassiber_reports::tax_years::Cut::of(conn, &profile).unwrap();
    let review = kassiber_reports::review_figures::year_totals(conn, "p", cut).unwrap();
    assert!(review.is_empty());
    let form = kassiber_reports::us_tax::model(conn, &profile, None).unwrap();
    assert_eq!(get(&form, "rows"), Some(&Value::List(vec![])));
}

#[test]
fn austrian_kz_174_rounds_the_exact_stored_gain() {
    let directory = tempfile::tempdir().unwrap();
    let book = Book::create(directory.path(), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(FIXTURE).unwrap();
    conn.execute_batch(
        "DELETE FROM journal_quarantines;
         DELETE FROM journal_entries;
         UPDATE profiles SET tax_country='at', fiat_currency='EUR' WHERE id='p';
         INSERT INTO journal_entries
             (id,workspace_id,profile_id,transaction_id,wallet_id,account_id,occurred_at,
              entry_type,asset,quantity,proceeds,proceeds_exact,cost_basis,cost_basis_exact,
              gain_loss,gain_loss_exact,at_category,created_at)
         VALUES ('fraction','ws','p','out','cold','acct','2025-02-01T00:00:00Z',
                 'disposal','BTC',-1000,1.005,'1.00499999999999999',0,'0',
                 1.005,'1.00499999999999999','neu_gain','fixed');",
    )
    .unwrap();
    let (_, profile) = kassiber_setup::references::scope(conn, &dict::<&str>([])).unwrap();
    let kennzahlen =
        kassiber_reports::review_figures::kennzahl_summary(conn, &profile, 2025).unwrap();
    let (_, cents) = kennzahlen.into_iter().find(|row| row.0 == 174).unwrap();
    assert_eq!(cents, 100.into());
}

#[test]
fn annual_country_figures_follow_the_local_year_and_skip_asset_reads() {
    use kassiber_envelope::s;
    let directory = tempfile::tempdir().unwrap();
    let book = Book::create(directory.path(), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(FIXTURE).unwrap();
    conn.execute_batch(
        "DELETE FROM journal_quarantines;
         UPDATE profiles SET tax_country='de', cost_basis_pool_scope='wallet' WHERE id='p';
         DELETE FROM journal_entries WHERE id NOT IN ('z','a','hidden','income');
         UPDATE journal_entries SET capital_gains_type='long' WHERE id='z';
         UPDATE journal_entries SET capital_gains_type='short',
             gain_loss=1000, gain_loss_exact='999.999' WHERE id='a';",
    )
    .unwrap();
    let read = |year: i64| {
        let reply = kassiber_reports::execute(
            conn,
            "ui.reports.capital_gains",
            &dict([("year", Value::Int(year.into()))]),
        )
        .unwrap();
        get(&reply, "countryFigures").cloned().unwrap()
    };
    // The disposal at 23:30 UTC on 31 December falls in the next Berlin year.
    let de = read(2025);
    assert_eq!(get(&de, "net_gain"), Some(&s("1000.00")), "{de:?}");
    assert_eq!(get(&de, "outside"), Some(&s("2.34")));
    let verdict = get(&de, "p23").unwrap();
    // The threshold test precedes display rounding.
    assert_eq!(get(verdict, "result"), Some(&s("exempt_freigrenze")));
    assert_eq!(get(verdict, "amount"), Some(&s("0.00")));
    assert_eq!(get(&de, "p22_3"), Some(&s("0.12")));
    assert_eq!(get(&read(2024), "status"), Some(&s("empty")));
    let scoped = kassiber_reports::execute(
        conn,
        "ui.reports.capital_gains",
        &dict([("asset", s("BTC"))]),
    )
    .unwrap();
    assert!(get(&scoped, "countryFigures").is_none());

    conn.execute_batch("UPDATE profiles SET tax_country='us',fiat_currency='USD' WHERE id='p'")
        .unwrap();
    let us = read(2024);
    assert_eq!(get(&us, "short_gain"), Some(&s("1000.00")));
    assert_eq!(get(&us, "long_gain"), Some(&s("2.34")));
    assert_eq!(get(&us, "short_box"), Some(&s("C")));
    assert_eq!(get(&us, "long_box"), Some(&s("F")));
    let next = read(2025);
    assert_eq!(get(&next, "short_box"), Some(&s("I")));
    assert_eq!(get(&next, "long_box"), Some(&s("L")));
    assert_eq!(get(&next, "short_gain"), Some(&s("0.00")));
    assert_eq!(get(&next, "ordinary_income"), Some(&s("0.12")));
    conn.execute_batch(
        "UPDATE profiles SET journal_input_version=journal_input_version+1 WHERE id='p'",
    )
    .unwrap();
    assert_eq!(read(2025), dict([("status", s("stale"))]));
}
