use super::super::page::tests::{payment, view};
use super::*;
use bitcoin::{Address, Network, ScriptBuf, WPubkeyHash, hashes::Hash};

fn destination(i: u32) -> String {
    let mut raw = [0_u8; 20];
    raw[..4].copy_from_slice(&i.to_be_bytes());
    let script = ScriptBuf::new_p2wpkh(&WPubkeyHash::from_byte_array(raw));
    Address::from_script(&script, Network::Signet)
        .unwrap()
        .to_string()
}

fn rows(n: u32) -> String {
    use std::fmt::Write;
    let mut data = "address,amount_sat,label\r\n".to_owned();
    for i in 1..=n {
        writeln!(data, "{},{},Invoice #{i}", destination(i), 2000 + i).unwrap();
    }
    data
}

#[test]
fn explicit_units_full_precision_and_labels_roundtrip() {
    let a = destination(8);
    let b = destination(9);
    for (delimiter, amount) in [
        (';', "0,00012345"),
        ('\t', "0,00012345"),
        (',', "0.00012345"),
    ] {
        let d = delimiter;
        let s = format!(
            "\u{feff}Address{d}Amount (BTC){d}Label\r\n{}{d}{amount}{d}\"Büro, \"\"Mai\"\"\"\r\n{b}{d}0.00010001\r\n",
            address::grouped(&a)
        );
        let list = parse(&s, true, Network::Signet).unwrap();
        assert_eq!(list.total, 22346);
        assert!(parse(&s, false, Network::Signet).is_err());
        let mut f = Form::default();
        f.payment.btc = true;
        f.payment.replace_rows(list.rows);
        assert_eq!(f.payment.payees[0].label.text, "Büro, \"Mai\"");
        assert_eq!(f.payment.payees[1].label.text, "");
        let body = String::from_utf8(csv(&f.payment).unwrap()).unwrap();
        assert!(body.contains(&format!("{a},12345,")));
        assert!(body.contains(&format!("{b},10001,")));
        assert!(!body.contains(&address::grouped(&a)));
        let copy = parse(&body, false, Network::Signet).unwrap();
        assert_eq!(copy.total, 22346);
        assert_eq!(copy.rows[0].label.text, f.payment.payees[0].label.text);
        f.payment.payees[0].label = TextEdit::new("=SUM(5)");
        assert!(
            String::from_utf8(csv(&f.payment).unwrap())
                .unwrap()
                .contains("'=SUM(5)")
        );
    }
}

#[test]
fn malformed_rows_never_silently_change_amounts_or_apply_partially() {
    let a = destination(1);
    let b = destination(2);
    for (data, btc) in [
        (format!("{a},1,25"), true),
        (format!("{a},0.000300001"), true),
        (format!("{a},300.0"), false),
        (format!("{a},12"), false),
        (format!("{a},+500"), false),
        (format!("{a},500\n{a},600"), false),
        (format!("{a},500\n{},500", a.to_ascii_uppercase()), false),
        (format!("{a},500\n{b},\"5\"00"), false),
        (format!("{a},500\n{b},500,\"unclosed"), false),
        (format!("{a},500,extra,cell"), false),
        (format!("address,amount\n{a},500,name"), false),
        (format!("{a},500,bad\u{202e}name"), false),
        (format!("{a},500,{}", "x".repeat(129)), false),
        (format!("{a},21000000\n{b},0.00001"), true),
        ("x".repeat(MAX_FILE + 1), false),
    ] {
        assert!(parse(&data, btc, Network::Signet).is_err());
    }
    assert!(parse(&format!("{a},500"), false, Network::Bitcoin).is_err());
    let err = parse(
        &format!("address,amount\n{a},300\n{a},400"),
        false,
        Network::Signet,
    )
    .err()
    .unwrap();
    assert_eq!((err.key, err.row), ("connections:draft.csvDuplicate", 3));
}

#[test]
fn thousands_of_outputs_are_paged_searched_and_still_sent_in_source_order() {
    let mut a = payment();
    super::super::scene(&mut a, 0);
    let mut data = rows(3000);
    let imported = parse(&data, false, Network::Signet).unwrap();
    assert_eq!(imported.total, 10_501_500);
    let f = a.wallets.detail.draft.as_mut().unwrap();
    f.payment.replace_rows(imported.rows);
    f.batch.table = true;
    let first = window(f, 3000);
    assert_eq!(first.indices, (0..PAGE).collect::<Vec<_>>());
    f.batch.search = TextEdit::new("#2999");
    assert_eq!(window(f, 3000).indices, [2998]);
    assert_eq!(quote::subtotal(f), Some(10_501_500));
    for query in ["#0", "#3001"] {
        f.batch.search = TextEdit::new(query);
        assert!(window(f, 3000).indices.is_empty());
        assert_eq!(quote::subtotal(f), Some(10_501_500));
    }
    f.batch.search = TextEdit::new(address::grouped(&destination(2500)));
    assert_eq!(window(f, 3000).indices, [2499]);
    f.batch.search = TextEdit::new("invoice #3000");
    assert_eq!(window(f, 3000).indices, [2999]);
    let args = f.payment.fields("w").unwrap();
    let outputs = args["recipients"].as_array().unwrap();
    assert_eq!(outputs.len(), 3000);
    assert_eq!(
        outputs[2999],
        json!({"recipient":destination(3000),"amount_sat":"5000"})
    );
    assert!(!args.to_string().contains("Invoice"));
    super::super::reveal_output(&mut a, 2993);
    let f = a.wallets.detail.draft.as_mut().unwrap();
    assert!(f.batch.search.text.is_empty());
    assert_eq!(window(f, 3000).indices, (2988..2994).collect::<Vec<_>>());
    assert_eq!(f.batch.editing, Some(f.payment.payees[2993].id));
    f.payment.payees[2999].address = TextEdit::new("tb1q");
    assert!(!f.payment.complete());
    data.push_str(&rows(3000));
    assert!(parse(&data, false, Network::Signet).is_err());
}

#[test]
fn large_native_editor_keeps_only_one_page_of_elements_mounted() {
    let size = (1440., 960.);
    let mut rt = rune::App::new(rune::AppSpec::new("large-batch", size, payment, view))
        .headless_runtime(size, rune::Env::new(true, 1.));
    rt.update(|a, _| {
        super::super::scene(a, 0);
        let f = a.wallets.detail.draft.as_mut().unwrap();
        f.payment
            .replace_rows(parse(&rows(3000), false, Network::Signet).unwrap().rows);
        f.quote = quote::Quote::default();
        f.batch.page = 499;
    });
    for _ in 0..3 {
        rt.frame(1. / 60.);
    }
    let els = rt.elements();
    let keys = els
        .iter()
        .filter_map(|e| e.key.as_deref())
        .collect::<Vec<_>>();
    assert_eq!(
        keys.iter()
            .filter(|k| k.starts_with("output:payee-"))
            .count(),
        PAGE
    );
    assert!(keys.contains(&"output:payee-2999") && !keys.contains(&"output:payee-0"));
    assert!(keys.contains(&"wd-batch-search-field") && keys.contains(&"wd-draft-review"));
    let subtotal = els
        .iter()
        .find(|e| e.key.as_deref() == Some("wd-batch-subtotal"))
        .unwrap();
    assert_eq!(subtotal.text.as_deref(), Some(sats(10_501_500).as_str()));
    assert!(els.len() < 650, "{} mounted elements", els.len());
}

#[test]
fn subtotal_tracks_every_amount_before_a_quote_and_after_an_edit() {
    let mut f = Form::default();
    f.payment
        .replace_rows(parse(&rows(7), false, Network::Signet).unwrap().rows);
    quote::scene(&mut f, "w");
    f.batch.search = TextEdit::new("#1");
    assert_eq!(quote::subtotal(&f), Some(14_028));
    f.payment.payees[6].amount = TextEdit::new("3007");
    assert_eq!(quote::subtotal(&f), Some(15_028));
    assert!(f.payment.switch(true));
    assert_eq!(quote::subtotal(&f), Some(15_028));
    for raw in ["", "0.000000001", "21000000"] {
        f.payment.payees[6].amount = TextEdit::new(raw);
        assert_eq!(quote::subtotal(&f), None);
    }
}

#[test]
fn filtering_a_batch_keeps_totals_visible_beside_or_above_the_recipient_list() {
    let size = (1440., 962.);
    let mut rt = rune::App::new(rune::AppSpec::new("batch-review", size, payment, view))
        .headless_runtime(size, rune::Env::new(true, 1.));
    rt.update(|a, _| {
        a.shell.window_w = size.0;
        super::super::scene(a, 1);
        let f = a.wallets.detail.draft.as_mut().unwrap();
        let review = f.review.as_mut().unwrap();
        let recipients = (1..=25)
            .map(|i| json!({"recipient":destination(i),"amount_sat":5000}))
            .collect::<Vec<_>>();
        review["recipients"] = Value::Array(recipients);
        f.payment = intent::Payment::restore(review).unwrap();
        f.graph = crate::txdetail::graph::Proposal::from_review(review);
    });
    for (signing, query, index) in [(false, "", 0), (true, "#25", 24), (true, "#26", 25)] {
        rt.update(|a, _| {
            let f = a.wallets.detail.draft.as_mut().unwrap();
            f.signing = signing;
            f.batch.search = TextEdit::new(query);
        });
        for _ in 0..4 {
            rt.frame(1. / 60.);
        }
        let els = rt.elements();
        let rect = |k: &str| {
            els.iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(k))
                .map(|e| e.rect)
        };
        let list = rect("wd-review-recipients").unwrap();
        for key in ["wd-bdk-preview", "output:change", "payment-inputs"] {
            let [x, y, w, h] = rect(key).unwrap();
            let beside = x + w <= list[0] && y + h <= rect("wallet-task-actions").unwrap()[1];
            assert!(
                y > 0. && if signing { y + h <= list[1] } else { beside },
                "{query} {key}"
            );
        }
        assert!(list[1] < rect("wallet-task-actions").unwrap()[1]);
        assert_eq!(rect(&format!("output:payee-{index}")).is_some(), index < 25);
        assert_eq!(rect("output:payee-0").is_some(), query.is_empty());
        assert_eq!(rect("wd-import").is_some(), signing);
        assert!(rect("wd-send").is_none());
    }
}

#[test]
fn append_is_atomic_preserves_values_and_requires_explicit_replacement() {
    let size = (1440., 960.);
    let mut rt = rune::App::new(rune::AppSpec::new(
        "batch-merge",
        size,
        payment,
        |_: &App, _: &mut rune::Cx<App>| rune::el(),
    ))
    .headless_runtime(size, rune::Env::new(true, 1.));
    rt.update(|a, tx| {
        super::super::scene(a, 0);
        let p = &mut a.wallets.detail.draft.as_mut().unwrap().payment;
        p.replace_rows(parse(&rows(2), false, Network::Signet).unwrap().rows);
        assert!(p.switch(true));
        let original_ids = [p.payees[0].id, p.payees[1].id];
        let old = p.fields("w").unwrap();
        import::begin(a, tx);
        for bad in [
            format!(
                "{},0.000002\n{},0.00001000",
                destination(99),
                destination(3)
            ),
            format!("{},0.00001234", destination(2).to_ascii_uppercase()),
        ] {
            import::stage(a, Some(bad));
            import::apply(a);
            let f = a.wallets.detail.draft.as_ref().unwrap();
            assert!(f.batch.importing());
            assert_eq!(f.payment.fields("w").unwrap(), old);
        }
        let f = a.wallets.detail.draft.as_mut().unwrap();
        f.batch.upload.as_mut().unwrap().btc = false;
        import::stage(a, Some(format!("{},1234", destination(3))));
        import::apply(a);
        let f = a.wallets.detail.draft.as_ref().unwrap();
        assert!(!f.batch.importing() && !f.payment.btc);
        let actual = f.payment.fields("w").unwrap();
        assert_eq!(actual["recipients"].as_array().unwrap().len(), 3);
        assert_eq!(actual["recipients"][0], old["recipients"][0]);
        assert_eq!(actual["recipients"][1], old["recipients"][1]);
        assert_eq!(actual["recipients"][2]["amount_sat"], "1234");
        assert_eq!(f.payment.payees[0].label.text, "Invoice #1");
        assert!(
            f.payment
                .payees
                .iter()
                .all(|p| !original_ids.contains(&p.id))
        );
        import::begin(a, tx);
        import::stage(a, Some(rows(1)));
        a.wallets
            .detail
            .draft
            .as_mut()
            .unwrap()
            .batch
            .upload
            .as_mut()
            .unwrap()
            .replace = true;
        import::apply(a);
        assert_eq!(
            a.wallets
                .detail
                .draft
                .as_ref()
                .unwrap()
                .payment
                .payees
                .len(),
            1
        );
    });
}
