use super::*;
const A: &str = "tpubD6NzVbkrYhZ4YNMyR58196b7FMyx5eXHTt7rzpoicpbcr3t1iwGbvm2HNfVHDbmGx9XNVHv7NxJoqago4HyeuuQAeen37uT6K3juYEJzjF6";
const B: &str = "tpubDCdXCCt6F9BvmsPk8R6rmZLiFz6jYKcgSNEGvmV7U44XTBe46A6kHMCrRg45ZoiQ3aPCFWczELYvhq66vp2GXRLZEXaTTJ4XcZiT21Uvy92";
const C: &str = "tpubDCeNbbPT93BKAKCc1Zq4DrPxx8HQBT6LELe6byhsDELifQjgmwsgtm1SYBRjiw8QD5SDLu4D9rgU2Jzqxp3FQSiSxESGTx8U4Et4US15AbV";
struct Book {
    conn: Connection,
    config: Config,
}
impl Book {
    fn seed() -> Self {
        Self::bound(Some("signet"))
    }
    fn bound(network: Option<&str>) -> Self {
        let conn = Connection::open_in_memory().unwrap();
        let schema: Value =
            serde_json::from_str(include_str!("../../../store/fixtures/creation.json")).unwrap();
        for sql in schema["statements"].as_array().unwrap() {
            conn.execute_batch(sql.as_str().unwrap()).unwrap();
        }
        conn.execute_batch("INSERT INTO workspaces(id,label,created_at) VALUES('ws','Workspace','2026');
        INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p','ws','Book','2026');
        INSERT INTO settings VALUES('context_workspace','ws'),('context_profile','p');
        INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,created_at) VALUES('a','ws','p','treasury','Treasury','asset','2026');
        INSERT INTO freshness_source_states(profile_id,source_key,source_type,source_label,last_success_at,updated_at)
        VALUES('p','onchain_wallet:w','onchain_wallet','Test','2026','2026');").unwrap();
        if let Some(network_id) = network {
            conn.execute("INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,acknowledgements_json,inventory_digest,created_at) VALUES('p','network',?,'{}','{}','test','2026')",[network_id]).unwrap();
        }
        let env = [
            ("KASSIBER_BACKEND_TESTSERVER_KIND", "electrum"),
            (
                "KASSIBER_BACKEND_TESTSERVER_URL",
                "ssl://example.test:50002",
            ),
            ("KASSIBER_BACKEND_TESTSERVER_NETWORK", "signet"),
            ("KASSIBER_BACKEND_TESTSERVER_CHAIN", "bitcoin"),
        ]
        .map(|(k, v)| (k.into(), v.into()))
        .into_iter()
        .collect();
        let mut config =
            Config::load_with_env(&std::env::temp_dir().join(uuid(&conn).unwrap()), &env).unwrap();
        config.merge(&conn).unwrap();
        let book = Self { conn, config };
        book.add("w", A);
        book.add("b", B);
        book.conn.execute("INSERT INTO wallet_utxo_refreshes(wallet_id,workspace_id,profile_id,backend_name,backend_kind,chain,network,observed_count,active_count,last_seen_at)
        VALUES('w','ws','p','testserver','electrum','bitcoin','signet',2,2,'2026')", []).unwrap();
        book.conn.execute("INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,backend_name,backend_kind,chain,network,asset,amount,txid,vout,outpoint,confirmation_status,block_height,script_pubkey,first_seen_at,last_seen_at)
        VALUES('u','ws','p','w','testserver','electrum','bitcoin','signet','BTC',?,?,0,?,'confirmed',100,?,'2026','2026')",
        params![200000000,"ab".repeat(32),format!("{}:0","ab".repeat(32)),""]).unwrap();
        book.conn.execute("INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,backend_name,backend_kind,chain,network,asset,amount,txid,vout,outpoint,confirmation_status,block_height,script_pubkey,first_seen_at,last_seen_at)
        VALUES('u2','ws','p','w','testserver','electrum','bitcoin','signet','BTC',50000000,?,1,?,'confirmed',100,?,'2026','2026')",
        params!["ab".repeat(32),format!("{}:1","ab".repeat(32)),""]).unwrap();

        book
    }
    fn tx(&self, id: &str, wallet: &str, txid: &str, direction: &str, amount: i64, fee: i64) {
        self.conn.execute("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,fingerprint,occurred_at,
            direction,asset,amount,fee,created_at) VALUES(?1,'ws','p',?2,?3,'txid',?1,'2026',?4,'BTC',?5,?6,'2026')",
            params![id,wallet,txid,direction,amount,fee]).unwrap();
    }
    fn add(&self, id: &str, key: &str) {
        let config = json!({"descriptor":format!("wpkh({key}/<0;1>/*)"),"chain":"bitcoin","network":"signet","backend":"testserver"});
        self.conn
            .execute(
                "INSERT INTO wallets VALUES(?1,'ws','p','a',?1,'descriptor',?2,'2026')",
                params![id, config.to_string()],
            )
            .unwrap();
    }

    fn call(&self, action: &str, args: Value) -> Result<Value> {
        dispatch(&self.conn, action, &args, &self.config)
    }
    fn edit(&self, group: Option<&str>) -> Value {
        let mut args = json!({});
        if let Some(g) = group {
            args["group"] = json!(g);
        }
        let options = self.call("options", args.clone()).unwrap();
        args["revision"] = options["revision"].clone();
        args["expected_input_version"] = options["input_version"].clone();
        args
    }
    fn save(&self, group: Option<&str>, ids: Value) -> Value {
        let mut args = self.edit(group);
        args["label"] = json!("Treasury");
        args["members"] = ids;
        args
    }
    fn group(&self) -> String {
        self.call("save", self.save(None, json!(["w", "b"])))
            .unwrap()["group"]
            .as_str()
            .unwrap()
            .to_owned()
    }
    fn summary(&self) -> Value {
        self.call("list", json!({})).unwrap()["groups"][0].clone()
    }
    fn count(&self, table: &str) -> i64 {
        self.conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }
}

#[test]
fn explicit_edit_is_reversible_scoped_and_free_of_accounting_side_effects() {
    let b = Book::seed();
    let version = || {
        b.conn
            .query_row(
                "SELECT journal_input_version FROM profiles WHERE id='p'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
    };
    let old = version();
    let wrong = b.save(None, json!(["w", "w"]));
    assert!(b.call("save", wrong).is_err());
    assert_eq!(b.call("list", json!({})).unwrap(), json!({"groups":[]}));
    assert!(!present(&b.conn).unwrap());
    assert!(b.call("options", json!({"export":true})).is_err());
    let original = b.save(None, json!(["w", "b"]));
    assert_eq!(
        b.call("options", json!({})).unwrap()["activates_group_schema"],
        true
    );
    let g = b.group();
    assert!(b.call("save", original.clone()).is_err());
    let mut rename = b.save(Some(&g), json!(["w", "b"]));
    rename["label"] = json!("Cold storage");
    assert_eq!(b.call("save", rename).unwrap()["group"], g);
    let list = crate::snapshot(&b.conn, None, &BTreeMap::new()).unwrap();
    let text = kassiber_pyjson::dumps(&list, &Default::default()).unwrap();
    assert!(text.contains("Cold storage") && text.contains("wallet_group"));
    for field in ["binding", "revision", "tpub", "fingerprint", "path"] {
        assert!(!text.contains(field), "{field}");
    }
    let dissolve = b.edit(Some(&g));
    b.call("dissolve", dissolve.clone()).unwrap();
    assert!(b.call("dissolve", dissolve).is_err());
    assert_eq!(b.count("bitcoin_account_memberships"), 0);
    // Same members and journal version, but the reviewed compatibility effect changed.
    assert_eq!(
        b.call("options", json!({})).unwrap()["activates_group_schema"],
        false
    );
    assert_eq!(
        b.call("save", original).unwrap_err().code,
        "wallet_accounts_changed"
    );
    assert_eq!(b.count("wallets"), 2);
    assert_eq!(b.count("wallet_utxos"), 2);
    assert_eq!(version(), old);
}

#[test]
fn only_explicit_eligible_public_accounts_can_join() {
    let b = Book::seed();
    b.add("twin", &format!("[ab00cd11/84'/1'/0']{}", A));
    let twin = b.save(None, json!(["w", "twin"]));
    assert_eq!(
        b.call("save", twin).unwrap_err().code,
        "wallet_accounts_duplicate"
    );
    for (n, field) in [
        json!({"network":"testnet4"}),
        json!({"deprecated":true}),
        json!({"sync_source":"btcpay"}),
        json!({"chain":"liquid"}),
        json!({"btcpay_provenance":[{"backend":"b"}]}),
        json!({"samourai":{"wallet":"bad"}}),
        json!({"change_descriptor":format!("wpkh({}/1/*)",A)}),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("bad-{n}");
        b.add(&id, B);
        b.conn
            .execute(
                "UPDATE wallets SET config_json=json_patch(config_json,?) WHERE id=?",
                params![field.to_string(), id],
            )
            .unwrap();
        assert!(
            b.call("save", b.save(None, json!(["w", id]))).is_err(),
            "{field}"
        );
    }
    b.conn.execute_batch("INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('other','ws','Elsewhere','2026');
        UPDATE wallets SET profile_id='other' WHERE id='twin'").unwrap();
    assert!(b.call("save", b.save(None, json!(["w", "twin"]))).is_err());
    assert!(!present(&b.conn).unwrap());
    let group = b.group();
    b.conn
        .execute_batch(
            "UPDATE wallets SET config_json=json_set(config_json,'$.deprecated',1) WHERE id='b'",
        )
        .unwrap();
    let summary = b.summary();
    assert!(summary["balance_msat"].is_null());
    assert!(summary["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["available"] == false));
    b.call("dissolve", b.edit(Some(&group))).unwrap();
}

#[test]
fn repeated_outpoint_inside_one_member_withholds_its_subtotal_and_count() {
    let b = Book::seed();
    b.group();
    b.conn.execute_batch(
        "INSERT INTO wallet_utxo_refreshes SELECT 'b',workspace_id,profile_id,backend_name,backend_kind,chain,network,0,0,last_seen_at FROM wallet_utxo_refreshes WHERE wallet_id='w';
         UPDATE wallet_utxos SET txid=upper(txid),vout=0,outpoint=upper(txid)||':0' WHERE id='u2'"
    ).unwrap();
    let summary = b.summary();
    assert_eq!(summary["overlap"], false);
    assert!(summary["balance_msat"].is_null() && summary["utxos"].is_null());
    let accounts = summary["accounts"].as_array().unwrap();
    let invalid = accounts.iter().find(|a| a["wallet"] == "w").unwrap();
    assert!(invalid["balance_msat"].is_null() && invalid["utxos"].is_null());
    let empty = accounts.iter().find(|a| a["wallet"] == "b").unwrap();
    assert_eq!(empty["balance_msat"], 0);
    assert_eq!(empty["utxos"], 0);
}

#[test]
fn group_inventory_uses_the_canonical_sync_backend_name() {
    let b = Book::seed();
    b.conn.execute_batch(
        "UPDATE wallets SET config_json=json_set(config_json,'$.backend','TestServer');
         INSERT INTO wallet_utxo_refreshes SELECT 'b',workspace_id,profile_id,backend_name,backend_kind,chain,network,0,0,last_seen_at FROM wallet_utxo_refreshes WHERE wallet_id='w'"
    ).unwrap();
    b.group();
    assert_eq!(b.summary()["balance_msat"], 250000000);
}

#[test]
fn source_bound_exact_inventory_rejects_misleading_totals() {
    let b = Book::seed();
    b.group();
    let first = b.summary();
    assert!(first["balance_msat"].is_null());
    let sql = |text: &str| b.conn.execute_batch(text).unwrap();
    sql("INSERT INTO wallet_utxo_refreshes SELECT 'b',workspace_id,profile_id,backend_name,backend_kind,chain,network,0,0,last_seen_at FROM wallet_utxo_refreshes WHERE wallet_id='w'");
    assert_eq!(b.summary()["balance_msat"], 250000000, "{:?}", b.summary());
    sql("UPDATE wallet_utxo_refreshes SET active_count=1,observed_count=1 WHERE wallet_id='b';
        INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,backend_name,backend_kind,chain,network,asset,amount,txid,vout,outpoint,confirmation_status,first_seen_at,last_seen_at)
        SELECT 'dupe',workspace_id,profile_id,'b',backend_name,backend_kind,chain,network,asset,amount,upper(txid),vout,outpoint,confirmation_status,first_seen_at,last_seen_at FROM wallet_utxos WHERE id='u'");
    let shared = b.summary();
    assert_eq!(shared["overlap"], true);
    assert!(shared["balance_msat"].is_null() && shared["utxos"].is_null());
    let accounts = shared["accounts"].as_array().unwrap();
    for (id, amount, count) in [("w", 250000000, 2), ("b", 200000000, 1)] {
        let account = accounts.iter().find(|a| a["wallet"] == id).unwrap();
        assert_eq!(account["balance_msat"], amount);
        assert_eq!(account["utxos"], count);

        // Reject an incomplete member before comparing outpoints, in either order.
        sql("SAVEPOINT change");
        b.conn.execute(
            "UPDATE wallet_utxo_refreshes SET observed_count=observed_count+1,active_count=active_count+1 WHERE wallet_id=?",
            [id],
        ).unwrap();
        let incomplete = b.summary();
        assert_eq!(incomplete["overlap"], false);
        assert!(incomplete["balance_msat"].is_null());
        sql("ROLLBACK TO change; RELEASE change");
    }
    sql("UPDATE wallet_utxos SET vout=3,outpoint=txid||':3',amount=9007199254741000 WHERE id='dupe'");
    assert_eq!(b.summary()["balance_msat"], 9007199504741000i64);
    sql("SAVEPOINT change;
        UPDATE wallet_utxos SET last_seen_at='old' WHERE id='dupe';
        UPDATE wallet_utxo_refreshes SET active_count=0 WHERE wallet_id='b'");
    assert!(
        b.summary()["balance_msat"].is_null(),
        "an old unspent row is not a refreshed zero"
    );
    sql("ROLLBACK TO change; RELEASE change");
    sql("SAVEPOINT change; UPDATE wallet_utxo_refreshes SET observed_count=0 WHERE wallet_id='b'");
    assert!(b.summary()["balance_msat"].is_null());
    sql("ROLLBACK TO change; RELEASE change");
    sql("SAVEPOINT change; UPDATE wallet_utxos SET amount=2100000000000000000-250000000 WHERE id='dupe'");
    assert_eq!(b.summary()["balance_msat"], 2100000000000000000i64);
    sql("UPDATE wallet_utxos SET amount=amount+1000 WHERE id='dupe'");
    assert!(
        b.summary()["balance_msat"].is_null(),
        "over the monetary bound across accounts"
    );
    sql("ROLLBACK TO change; RELEASE change");
    for bad in [
        "amount=-1000",
        "amount=2100000000000001000",
        "amount=9223372036854775000",
        "amount=1",
        "asset='LBTC'",
        "last_seen_at='old'",
        "network='main'",
        "backend_name='other'",
        "spent_at='2026'",
        "outpoint='bad'",
        "spent_by='foo'",
    ] {
        sql("SAVEPOINT change");
        sql(&format!("UPDATE wallet_utxos SET {bad} WHERE id='dupe'"));
        assert!(b.summary()["balance_msat"].is_null(), "{bad}");
        sql("ROLLBACK TO change; RELEASE change");
    }
    sql("UPDATE wallet_utxo_refreshes SET backend_kind='esplora' WHERE wallet_id='b'");
    assert!(b.summary()["balance_msat"].is_null());
}

#[test]
fn inventory_pins_the_book_before_a_competing_refresh_and_borrows_caller_transactions() {
    let b = Book::seed();
    let dir = std::env::temp_dir().join(format!(
        "kassiber-inventory-{:x}",
        getrandom::u64().unwrap()
    ));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("book.sqlite3");
    b.conn
        .execute("VACUUM INTO ?1", [path.to_str().unwrap()])
        .unwrap();
    let reader = Connection::open(&path).unwrap();
    reader.execute_batch("PRAGMA journal_mode=WAL").unwrap();
    let writer = Connection::open(&path).unwrap();
    let args = projection(&json!({"wallet":"w"}));
    let backend = |name: &str| b.config.configured(name).cloned();
    let read = || {
        let response = crate::utxos::snapshot(&reader, Some(&args), None, &backend).unwrap();
        kassiber_custody::codec::to_json(&response)
    };
    let before = read();
    assert_eq!(before["summary"]["count"], 2);
    assert!(before.get("inventory_page").is_none());
    // The configuration lookup runs after selecting the wallet and before
    // reading its rows. Commit a real second connection at exactly that point.
    let during = crate::utxos::snapshot(&reader, Some(&args), None, &|name| {
        writer
            .execute_batch(
                "BEGIN IMMEDIATE;
            UPDATE wallets SET label='Refreshed' WHERE id='w';
            UPDATE wallet_utxos SET spent_at='2027' WHERE id='u';
            UPDATE wallet_utxos SET last_seen_at='2027' WHERE id='u2';
            UPDATE wallet_utxo_refreshes SET last_seen_at='2027',active_count=1 WHERE wallet_id='w';
            COMMIT",
            )
            .unwrap();
        backend(name)
    })
    .unwrap();
    assert_eq!(kassiber_custody::codec::to_json(&during), before);
    assert!(reader.is_autocommit());
    let after = read();
    assert_eq!(after["wallet"]["label"], "Refreshed");
    assert_eq!(after["utxos"].as_array().unwrap().len(), 1);
    assert_eq!(after["summary"]["count"], 1);
    assert_ne!(after["totals"], before["totals"]);
    assert_eq!(after["freshness"]["last_seen_at"], "2027");

    reader
        .execute_batch("BEGIN IMMEDIATE; UPDATE wallets SET label='Pending' WHERE id='w'")
        .unwrap();
    assert_eq!(read()["wallet"]["label"], "Pending");
    assert!(crate::utxos::snapshot(&reader, None, None, &backend).is_err());
    assert!(!reader.is_autocommit());
    assert_eq!(read()["wallet"]["label"], "Pending");
    reader.execute_batch("ROLLBACK").unwrap();
    assert_eq!(read(), after);
    drop(writer);
    drop(reader);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn ten_thousand_coins_use_exact_totals_and_an_empty_inventory_requires_a_refresh() {
    let b = Book::seed();
    b.group();
    b.conn.execute_batch("INSERT INTO wallet_utxo_refreshes SELECT 'b',workspace_id,profile_id,backend_name,backend_kind,chain,network,10000,10000,last_seen_at FROM wallet_utxo_refreshes WHERE wallet_id='w';
        WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<10000)
        INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,backend_name,backend_kind,chain,network,asset,amount,txid,vout,outpoint,confirmation_status,first_seen_at,last_seen_at)
        SELECT 'i'||i,'ws','p','b','testserver','electrum','bitcoin','signet','BTC',i*1000,printf('%064x',i),0,printf('%064x',i)||':0','confirmed','2026','2026' FROM n").unwrap();
    let summary = b.summary();
    // The local inventory pages retain the same whole-wallet summary.
    let page = |index: i64| {
        let args = projection(&json!({"wallet":"b","inventory_page":index}));
        crate::utxos::snapshot(&b.conn, Some(&args), None, &|name| {
            b.config.configured(name).cloned()
        })
        .map(|v| kassiber_custody::codec::to_json(&v))
    };
    let first = page(0).unwrap();
    let last = page(19).unwrap();
    assert_eq!(first["inventory_page"], 0);
    assert_eq!(last["inventory_page"], 19);
    assert_eq!(first["summary"]["count"], 10000);
    assert_eq!(first["totals"], last["totals"]);
    assert_eq!(first["utxos"][0]["id"], "i1");
    assert_eq!(last["utxos"][499]["id"], "i10000");
    assert_eq!(page(20).unwrap()["utxos"], json!([]));
    assert!(page(-1).is_err() && page(i64::MAX).is_err());
    assert_eq!(summary["utxos"], 10002);
    assert_eq!(summary["balance_msat"], 50255000000i64);
    assert!(summary.to_string().len() < 2048);
}

#[test]
fn edits_bind_scope_input_version_and_other_memberships() {
    let b = Book::seed();
    b.add("c", C);
    let stale = b.save(None, json!(["w", "c"]));
    b.conn
        .execute_batch("UPDATE profiles SET journal_input_version=journal_input_version+1")
        .unwrap();
    assert_eq!(
        b.call("save", stale).unwrap_err().code,
        "wallet_accounts_changed"
    );
    let stale = b.save(None, json!(["w", "c"]));
    let g = b.group();
    assert!(b.call("save", stale).is_err());
    assert!(b.call("save", b.save(None, json!(["c", "w"]))).is_err());
    b.call("save", b.save(Some(&g), json!(["c", "b"]))).unwrap();
    assert_eq!(
        b.call("options", json!({})).unwrap()["accounts"],
        json!([{"wallet":"w","name":"w","available":true}])
    );
    let list = crate::execute(
        &b.conn,
        crate::Operation::List {
            profile_id: "p".into(),
        },
    )
    .unwrap();
    let rows = kassiber_custody::codec::to_json(&list);
    assert_eq!(
        rows.as_array()
            .unwrap()
            .iter()
            .filter(|r| r["wallet_group"]["id"] == g)
            .count(),
        2
    );
    b.conn
        .execute_batch("PRAGMA foreign_keys=ON; DELETE FROM wallets WHERE id='c'")
        .unwrap();
    assert_eq!(b.count("bitcoin_account_memberships"), 1);
    b.call("dissolve", b.edit(Some(&g))).unwrap();
    let b = Book::bound(None);
    assert!(b.call("options", json!({})).is_err());
    assert_eq!(b.call("list", json!({})).unwrap(), json!({"groups":[]}));
}

#[test]
fn existing_memberships_bind_the_original_accounts_and_surface_stale_inventory() {
    let b = Book::seed();
    let tx = WriteLock::begin(&b.conn, "fixture").unwrap();
    optional::ensure(&tx, BITCOIN_ACCOUNTS).unwrap();
    // Existing bitcoin_accounts format, including the public policy binding.
    tx.execute_batch("INSERT INTO bitcoin_account_memberships VALUES
        ('w','p','g','Family','9604f5b3eda5967c2adc84a1b7c712b267dcf2826accc102a12cad682179c701','rev'),
        ('b','p','g','Family','fd2c2c4f82a0d7f5586a203d75ca01dd6f4f94ba6dbb05bef98d3517a6bdde2c','rev');
        INSERT INTO wallet_utxo_refreshes SELECT 'b',workspace_id,profile_id,backend_name,backend_kind,chain,network,0,0,last_seen_at FROM wallet_utxo_refreshes WHERE wallet_id='w'").unwrap();
    tx.commit().unwrap();
    let group = b.summary();
    assert_eq!(group["balance_msat"], 250000000, "{group}");
    assert_eq!(group["stale"], true);
    let stale = b.edit(Some("g"));
    b.add("new", C);
    b.conn.execute_batch("UPDATE wallets SET config_json=(SELECT config_json FROM wallets WHERE id='new') WHERE id='w'; DELETE FROM wallets WHERE id='new'").unwrap();
    assert!(b.summary()["balance_msat"].is_null());
    assert!(b.call("dissolve", stale).is_err());
    b.call("dissolve", b.edit(Some("g"))).unwrap();
}

#[test]
fn shared_activity_has_one_native_identity_and_no_guessed_fee() {
    let b = Book::seed();
    let group = b.group();
    let args = json!({"version":b.summary()["version"],"group":group,"page":0});
    b.tx("a", "w", &"aa".repeat(32), "outbound", 100000, 5000);
    b.tx("b", "b", &"AA".repeat(32), "inbound", 100000, 0);
    let first = b.call("activity", args.clone()).unwrap();
    assert_eq!(first["total"], 1);
    assert_eq!(first["entries"][0]["delta_msat"], -5000);
    assert_eq!(
        first["entries"][0]["observations"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    b.conn.execute_batch("SAVEPOINT duplicate").unwrap();
    b.tx("repeat", "w", &"AA".repeat(32), "outbound", 100000, 5000);
    b.conn
        .execute_batch(
            "UPDATE wallets SET label='Savings' WHERE id='w';
        UPDATE wallets SET label='savings' WHERE id='b'",
        )
        .unwrap();
    let dupe = b.call("activity", args.clone()).unwrap();
    assert_eq!(dupe["total"], 1);
    let leg = &dupe["entries"][0]["observations"][1];
    assert_eq!(leg["wallet"], "w");
    assert_eq!(leg["count"], 2);
    assert_eq!(
        leg["records"],
        json!([
            {"id":"a","time":"2026","delta_msat":-105000},
            {"id":"repeat","time":"2026","delta_msat":-105000}
        ])
    );
    assert_eq!(dupe["entries"][0]["observations"][0]["id"], "b");
    assert!(leg["id"].is_null() && leg["delta_msat"].is_null());
    assert!(dupe["entries"][0]["delta_msat"].is_null());
    for i in 0..23 {
        b.tx(
            &format!("extra{i}"),
            "w",
            &"aa".repeat(32),
            "inbound",
            1000,
            0,
        );
    }
    let large = b.call("activity", args.clone()).unwrap();
    let leg = &large["entries"][0]["observations"][1];
    assert_eq!(leg["count"], 25);
    assert!(leg["records"].is_null() && leg["id"].is_null());
    assert!(large["entries"][0]["delta_msat"].is_null());
    b.conn
        .execute_batch("ROLLBACK TO duplicate; RELEASE duplicate")
        .unwrap();
    for change in [
        "amount=1",
        "amount=-1000",
        "fee=1",
        "amount=2100000000000001000",
        "amount=2100000000000000000",
        "fee=-1000",
    ] {
        b.conn
            .execute_batch(&format!(
                "SAVEPOINT malformed; UPDATE transactions SET {change} WHERE id='a'"
            ))
            .unwrap();
        assert!(
            b.call("activity", args.clone()).unwrap()["entries"][0]["delta_msat"].is_null(),
            "{change}"
        );
        b.conn
            .execute_batch("ROLLBACK TO malformed; RELEASE malformed")
            .unwrap();
    }
    b.conn
        .execute_batch("UPDATE transactions SET amount_includes_fee=1,amount=105000 WHERE id='a'")
        .unwrap();
    assert_eq!(
        b.call("activity", args.clone()).unwrap()["entries"][0]["delta_msat"],
        -5000
    );
    b.conn
        .execute_batch("UPDATE transactions SET direction='outbound' WHERE id='b'")
        .unwrap();
    assert!(b.call("activity", args.clone()).unwrap()["entries"][0]["delta_msat"].is_null());
    b.conn
        .execute_batch("UPDATE transactions SET external_id_kind=NULL WHERE id='b'")
        .unwrap();
    assert_eq!(b.call("activity", args.clone()).unwrap()["total"], 2);
    b.conn
        .execute_batch("UPDATE transactions SET excluded=1 WHERE id='a'")
        .unwrap();
    assert_eq!(b.call("activity", args).unwrap()["total"], 1);
}

#[test]
fn large_activity_is_paged_stable_and_invalidated_by_changes() {
    let b = Book::seed();
    let group = b.group();
    b.conn.execute_batch("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<10000)
        INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,fingerprint,occurred_at,direction,asset,amount,created_at)
        SELECT CAST(i AS TEXT),'ws','p','w',printf('%064x',i),'txid',CAST(i AS TEXT),'2026','inbound','BTC',i*1000,'2026' FROM n").unwrap();
    let mut args = json!({"version":b.summary()["version"],"group":group,"page":0});
    let first = b.call("activity", args.clone()).unwrap();
    assert_eq!(first["total"], 10000);
    assert_eq!(first["entries"].as_array().unwrap().len(), 25);
    args["page"] = json!(1);
    args["version"] = Value::Null;
    assert!(b.call("activity", args.clone()).is_err());
    args["version"] = first["version"].clone();
    assert_eq!(
        b.call("activity", args.clone()).unwrap()["entries"][0]["delta_msat"],
        9975000
    );
    args["page"] = json!(399);
    let last = b.call("activity", args.clone()).unwrap();
    assert_eq!(last["entries"][24]["delta_msat"], 1000);
    assert_eq!(last["more"], false);
    b.conn
        .execute_batch("UPDATE profiles SET journal_input_version=journal_input_version+1")
        .unwrap();
    assert!(b.call("activity", args).is_err());
}

#[test]
fn activity_requires_the_reviewed_group_even_on_the_first_page() {
    let b = Book::seed();
    let group = b.group();
    let args = json!({"group":group,"version":b.summary()["version"],"page":0});
    b.call("activity", args.clone()).unwrap();
    b.add("other", C);
    b.call("save", b.save(Some(&group), json!(["w", "other"])))
        .unwrap();
    assert_eq!(
        b.call("activity", args).unwrap_err().code,
        "wallet_accounts_changed"
    );
}
