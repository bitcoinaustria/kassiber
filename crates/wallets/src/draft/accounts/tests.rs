use super::*;
use bitcoin::bip32::{DerivationPath, Xpriv, Xpub};
use bitcoin::{secp256k1::Secp256k1, Network};

struct Book {
    conn: Connection,
    config: Config,
}

fn signer(seed: u8, path: &str) -> Value {
    let secp = Secp256k1::new();
    let master = Xpriv::new_master(Network::Signet, &[seed; 32]).unwrap();
    let account = master
        .derive_priv(&secp, &path.parse::<DerivationPath>().unwrap())
        .unwrap();
    json!({"fingerprint":master.fingerprint(&secp).to_string(),"path":path,
        "key":Xpub::from_priv(&secp,&account).to_string(),"name":format!("Test {seed}")})
}

impl Book {
    fn seed() -> Self {
        Self::bound(Some("signet"))
    }
    fn bound(network: Option<&str>) -> Self {
        let conn = Connection::open_in_memory().unwrap();
        let schema: Value =
            serde_json::from_str(include_str!("../../../../store/fixtures/creation.json")).unwrap();
        for sql in schema["statements"].as_array().unwrap() {
            conn.execute_batch(sql.as_str().unwrap()).unwrap();
        }
        fixture::seed(&conn, false, network);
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
        book.add("b", fixture::B);
        book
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
    fn call(&self, args: Value) -> Result<Value> {
        signers::configuration(&self.conn, &args, &self.config)
    }
    fn options(&self, id: &str) -> Value {
        self.call(json!({"action":"group_options","wallet":id}))
            .unwrap()
    }
    fn save(&self, id: &str, ids: Value) -> Value {
        json!({"action":"group_save","wallet":id,"members":ids,"label":"Treasury","revision":self.options(id)["revision"]})
    }
    fn group(&self) -> String {
        self.call(self.save("w", json!(["w", "b"]))).unwrap()["group"]
            .as_str()
            .unwrap()
            .to_owned()
    }
    fn summary(&self) -> Value {
        self.call(json!({"action":"group_list"})).unwrap()["groups"][0].clone()
    }
    fn create(&self, id: &str, name: &str, index: u32) -> Value {
        let setup = json!({"signers":[signer(7,&format!("m/84'/1'/{index}'"))],"required":1,"network":"signet"});
        let preview = setup::preview(&self.conn, &setup).unwrap();
        json!({"action":"create","label":name,"backend":"testserver","setup":setup,"material":preview["material"],
            "account_group":{"wallet":id,"revision":self.options(id)["revision"],"label":"Family"}})
    }
    fn count(&self, table: &str) -> i64 {
        self.conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }
    fn tx(&self, id: &str, wallet: &str, txid: &str, direction: &str, amount: i64, fee: i64) {
        self.conn.execute("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,fingerprint,occurred_at,
            direction,asset,amount,fee,created_at) VALUES(?1,'ws','p',?2,?3,'txid',?1,'2026',?4,'BTC',?5,?6,'2026')",
            params![id,wallet,txid,direction,amount,fee]).unwrap();
    }
}

#[test]
fn import_preview_is_bound_to_book_and_returns_only_public_checks() {
    let b = Book::seed();
    let before = b.count("wallets");
    let single = signer(21, "m/84'/1'/0'");
    let key = single["key"].as_str().unwrap();
    let fp = single["fingerprint"].as_str().unwrap();
    let descriptor = format!("wpkh([{fp}/84'/1'/0']{key}/<0;1>/*)");
    let args = json!({"action":"import_preview","wallet_material":descriptor});
    let view = b.call(args.clone()).unwrap();
    assert_eq!(view["network"], "signet");
    assert!(!view.to_string().contains(key));
    let rows = view["addresses"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0]["address"], rows[1]["address"]);
    for row in rows {
        assert_eq!(row["script"], "P2WPKH");
        assert_eq!(
            row["origins"],
            json!([{"fingerprint":fp,"path":"m/84'/1'/0'"}])
        );
        assert_eq!(row["policy"], json!({"required":1,"total":1}));
    }
    assert!(Book::bound(Some("main")).call(args).is_err());
    assert!(b
        .call(json!({"action":"import_preview","wallet_material":key}))
        .is_err());
    let bare = b
        .call(json!({"action":"import_preview","wallet_material":key,"script_types":["p2wpkh"]}))
        .unwrap();
    assert_eq!(bare["addresses"][0]["origins"], json!([]));
    assert_eq!(bare["addresses"][0]["address"], rows[0]["address"]);
    assert!(b
        .call(
            json!({"action":"import_preview","wallet_material":descriptor,"backend":"testserver"})
        )
        .is_err());
    assert_eq!(b.count("wallets"), before);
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
    let wrong = b.save("w", json!(["w", "w"]));
    assert!(b.call(wrong).is_err());
    assert_eq!(
        b.call(json!({"action":"group_list"})).unwrap(),
        json!({"groups":[]})
    );
    assert!(!present(&b.conn).unwrap());
    assert!(b
        .call(json!({"action":"group_options","wallet":"w","export":true}))
        .is_err());
    let original = b.save("w", json!(["w", "b"]));
    let g = b.group();
    assert!(b.call(original).is_err());
    let mut rename = b.save("b", json!(["w", "b"]));
    rename["label"] = json!("Cold storage");
    assert_eq!(b.call(rename).unwrap()["group"], g);
    let list = crate::snapshot(&b.conn, None, &BTreeMap::new()).unwrap();
    let text = kassiber_pyjson::dumps(&list, &Default::default()).unwrap();
    assert!(text.contains("Cold storage") && text.contains("wallet_group"));
    for field in ["binding", "revision", "tpub", "fingerprint", "path"] {
        assert!(!text.contains(field), "{field}");
    }
    let opts = b.options("w");
    assert_eq!(opts["accounts"].as_array().unwrap().len(), 2);
    assert!(opts["next_index"].is_null());
    let dissolve = json!({"action":"group_dissolve","wallet":"w","revision":opts["revision"]});
    b.call(dissolve.clone()).unwrap();
    assert!(b.call(dissolve).is_err());
    assert_eq!(b.count("bitcoin_account_memberships"), 0);
    assert_eq!(b.count("wallets"), 2);
    assert_eq!(b.count("wallet_utxos"), 2);
    assert_eq!(version(), old);
}

#[test]
fn only_explicit_eligible_public_accounts_can_join() {
    let b = Book::seed();
    b.add("twin", &format!("[ab00cd11/84'/1'/0']{}", fixture::A));
    let twin = b.save("w", json!(["w", "twin"]));
    assert_eq!(b.call(twin).unwrap_err().code, "wallet_accounts_duplicate");
    for (n, field) in [
        json!({"network":"testnet4"}),
        json!({"deprecated":true}),
        json!({"sync_source":"btcpay"}),
        json!({"chain":"liquid"}),
        json!({"btcpay_provenance":[{"backend":"b"}]}),
        json!({"samourai":{"wallet":"bad"}}),
        json!({"change_descriptor":format!("wpkh({}/1/*)",fixture::A)}),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("bad-{n}");
        b.add(&id, fixture::B);
        b.conn
            .execute(
                "UPDATE wallets SET config_json=json_patch(config_json,?) WHERE id=?",
                params![field.to_string(), id],
            )
            .unwrap();
        assert!(
            b.call(json!({"action":"group_options","wallet":id}))
                .is_err(),
            "{field}"
        );
    }
    b.conn.execute_batch("INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('other','ws','Elsewhere','2026');
        UPDATE wallets SET profile_id='other' WHERE id='twin'").unwrap();
    assert!(b.call(b.save("w", json!(["w", "twin"]))).is_err());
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
    assert!(b
        .call(json!({"action":"group_activity","group":group,"page":0}))
        .is_err());
    b.call(json!({"action":"group_dissolve","wallet":"w","revision":b.options("w")["revision"]}))
        .unwrap();
}

#[test]
fn create_next_account_and_signer_labels_commit_together_or_not_at_all() {
    let b = Book::seed();
    let created = b.call(b.create("w", "Operations", 2)).unwrap();
    let id = created["wallet"].as_str().unwrap();
    let options = b.options(id);
    assert_eq!(options["next_index"], 3);
    assert!(
        b.options("w")["next_index"].is_null(),
        "an unlabelled origin cannot imply the new account path"
    );
    assert_eq!(options["accounts"][0]["path"], "m/84'/1'/2'");
    assert_eq!(b.count("bitcoin_signer_events"), 1);
    let second = b.create(id, "Reserve", 3);
    for mut bad in [second.clone(), b.create(id, "Duplicate", 2)] {
        if bad["label"] == "Reserve" {
            bad["account_group"]["revision"] = json!("stale");
        }
        assert!(b.call(bad).is_err());
        assert_eq!(b.count("bitcoin_signer_events"), 1);
        assert_eq!(b.count("wallets"), 3);
        assert_eq!(b.count("bitcoin_account_memberships"), 2);
    }
    assert_eq!(b.call(second).unwrap()["group"], created["group"]);
    assert_eq!(b.count("bitcoin_signer_events"), 2);
    assert_eq!(b.count("bitcoin_account_memberships"), 3);
    assert_eq!(b.options(id)["next_index"], 4);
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
    assert_eq!(b.summary()["overlap"], true);
    assert!(b.summary()["balance_msat"].is_null());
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
fn separate_groups_use_only_their_own_accounts_and_unbound_books_stay_empty() {
    let b = Book::seed();
    let first = b.group();
    for (id, index) in [("north", 4), ("south", 5)] {
        b.add(
            id,
            signer(7, &format!("m/84'/1'/{index}'"))["key"]
                .as_str()
                .unwrap(),
        );
    }
    let mut args = b.save("north", json!(["north", "south"]));
    assert!(
        b.call(args.clone()).is_err(),
        "an existing group name is ambiguous"
    );
    args["label"] = json!("Second");
    let second = b.call(args).unwrap()["group"].clone();
    assert_eq!(
        b.call(json!({"action":"group_list"})).unwrap()["groups"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    b.tx("only", "north", &"11".repeat(32), "inbound", 15000, 0);
    for (id, n) in [(json!(first), 0), (second, 1)] {
        let c = Catalog::load(&b.conn, Selection::Activity(id.as_str().unwrap())).unwrap();
        assert_eq!(c.links.len(), 2);
        assert_eq!(c.accounts.len(), 2);
        assert_eq!(c.groups.len(), 1);
        assert_eq!(
            b.call(json!({"action":"group_activity","group":id,"page":0}))
                .unwrap()["total"],
            n
        );
    }
    let b = Book::bound(None);
    let tx = kassiber_store::write_transaction(&b.conn).unwrap();
    optional::ensure(&tx, BITCOIN_ACCOUNTS).unwrap();
    tx.commit().unwrap();
    assert_eq!(
        b.call(json!({"action":"group_list"})).unwrap(),
        json!({"groups":[]})
    );
    assert!(b
        .call(json!({"action":"group_options","wallet":"w"}))
        .is_err());
}

#[test]
fn a_payment_keeps_the_strongest_local_evidence_across_pages_and_imports() {
    let b = Book::seed();
    let txid = "c3".repeat(32);
    let other = "dd".repeat(32);
    let read = |args: &Value| signers::inspection(&b.conn, args).unwrap();
    // Five keys can sign in enough different combinations to fill two pages
    // without duplicating any receipt. The sixth can sign another version.
    let signers = (7..=12)
        .map(|key| signer(key, "m/48'/1'/0'/2'"))
        .collect::<Vec<_>>();
    let setup = json!({"network":"signet","required":5,"signers":signers});
    let preview = setup::preview(&b.conn, &setup).unwrap();
    let created=b.call(json!({"action":"create","label":"Committee","setup":setup,"material":preview["material"],"backend":"testserver"})).unwrap();
    let id = created["wallet"].as_str().unwrap();
    let history = json!({"action":"transactions","wallet":id});
    let wallet = read(&history);
    let policy = wallet["policy"].as_str().unwrap();
    let names = wallet["names"].as_object().unwrap();
    let keys = names.keys().collect::<Vec<_>>();
    b.tx("outsider", "w", &txid, "outbound", 1000000, 2000);
    b.tx("paid", id, &txid, "outbound", 1000000, 2000);
    let evidence = |id: &str, kind: &str, mask: usize| {
        let signed = keys
            .iter()
            .enumerate()
            .filter_map(|(i, k)| (mask & (1 << i) != 0).then_some(*k))
            .collect::<Vec<_>>();
        let wtxid = (kind == "witness").then(|| "b4".repeat(32));
        json!([id, wtxid, signed]).to_string()
    };
    let add = |txid: &str, kind: &str, mask: usize, number: i64| {
        let mut labels = json!({});
        for (i, k) in keys.iter().enumerate() {
            if mask & (1 << i) != 0 {
                labels[*k] = json!(format!("Key {k} at {number}"));
            }
        }
        b.conn.execute("INSERT INTO bitcoin_signer_events(profile_id,wallet_id,policy,kind,evidence,txid,names_json,recorded_at)
            VALUES('p',?1,?2,?3,?4,?5,?6,'2026')",params![id,policy,kind,evidence(txid,kind,mask),txid,labels.to_string()]).unwrap();
        labels
    };
    let statuses = json!({"action":"statuses","wallet":id,"rows":["paid","outsider"]});
    let detail = json!({"action":"transaction","row":"paid","txid":txid});
    let full = add(&txid, "psbt", 31, 1);
    add(&txid, "psbt", 16, 2);
    assert_eq!(read(&detail)["representative"]["names"], full);
    assert_eq!(read(&statuses)["rows"]["paid"]["verified"], 5);
    let signed = add(&txid, "witness", 31, 3);
    add(&other, "psbt", 16, 4);
    // The witness is older than a full page of distinct proposals.
    for mask in 1..=15 {
        add(&txid, "psbt", mask, mask as i64 + 4);
    }
    let page = read(&detail);
    assert_eq!(page["events"].as_array().unwrap().len(), 10);
    assert_eq!(page["checks"], 18);
    assert_eq!(page["representative"]["names"], signed);
    assert_eq!(page["representative"], read(&history)["events"][0]);
    assert_eq!(
        read(&statuses)["rows"],
        json!({"paid":{"txid":txid,"source":"witness","verified":5,"required":5}})
    );
    let mut next = detail.clone();
    next["through"] = page["next"].clone();
    assert_eq!(read(&next)["events"].as_array().unwrap().len(), 8);
    assert_eq!(read(&next)["representative"], page["representative"]);
    // Different labels, and a proposal signed by a subset of the final keys,
    // do not indicate that a different signing key was used.
    assert!(page["representative"].get("other_signers").is_none());
    // Use identical labels for a different key in an old proposal. The
    // visible page contains neither this proposal nor the witness.
    let replaced = json!({ (keys[5]):full[keys[0]] });
    let replace_key = |payment: &str| {
        b.conn
            .execute(
                "UPDATE bitcoin_signer_events SET names_json=?1, evidence=?6
             WHERE wallet_id=?2 AND policy=?3 AND txid=?4 AND kind='psbt' AND evidence=?5",
                params![
                    replaced.to_string(),
                    id,
                    policy,
                    payment,
                    evidence(payment, "psbt", 16),
                    evidence(payment, "psbt", 32)
                ],
            )
            .unwrap()
    };
    assert_eq!(replace_key(&other), 1);
    assert!(read(&detail)["representative"]
        .get("other_signers")
        .is_none());
    assert_eq!(replace_key(&txid), 1);
    let changed = read(&detail);
    assert_eq!(changed["representative"]["other_signers"], "psbt");
    assert_eq!(changed["representative"]["names"], signed);
    assert_eq!(read(&next)["representative"], changed["representative"]);
    assert_eq!(read(&history)["events"][0], changed["representative"]);
    assert_eq!(changed["events"], page["events"]);
    b.conn.execute_batch("PRAGMA query_only=ON").unwrap();
    for request in [
        history,
        detail,
        statuses,
        json!({"wallet":id,"action":"list","txid":txid}),
    ] {
        assert!(!read(&request).is_null());
    }
}

#[test]
fn shared_activity_has_one_native_identity_and_no_guessed_fee() {
    let b = Book::seed();
    let group = b.group();
    let args = json!({"action":"group_activity","group":group,"page":0});
    b.tx("a", "w", &"aa".repeat(32), "outbound", 100000, 5000);
    b.tx("b", "b", &"AA".repeat(32), "inbound", 100000, 0);
    let first = b.call(args.clone()).unwrap();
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
    let dupe = b.call(args.clone()).unwrap();
    assert_eq!(dupe["total"], 1);
    let leg = &dupe["entries"][0]["observations"][1];
    assert_eq!(leg["wallet"], "w");
    assert_eq!(leg["count"], 2);
    assert!(leg["id"].is_null() && leg["delta_msat"].is_null());
    assert!(dupe["entries"][0]["delta_msat"].is_null());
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
            b.call(args.clone()).unwrap()["entries"][0]["delta_msat"].is_null(),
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
        b.call(args.clone()).unwrap()["entries"][0]["delta_msat"],
        -5000
    );
    b.conn
        .execute_batch("UPDATE transactions SET direction='outbound' WHERE id='b'")
        .unwrap();
    assert!(b.call(args.clone()).unwrap()["entries"][0]["delta_msat"].is_null());
    b.conn
        .execute_batch("UPDATE transactions SET external_id_kind=NULL WHERE id='b'")
        .unwrap();
    assert_eq!(b.call(args.clone()).unwrap()["total"], 2);
    b.conn
        .execute_batch("UPDATE transactions SET excluded=1 WHERE id='a'")
        .unwrap();
    assert_eq!(b.call(args).unwrap()["total"], 1);
}

#[test]
fn large_activity_is_paged_stable_and_invalidated_by_changes() {
    let b = Book::seed();
    let group = b.group();
    b.conn.execute_batch("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<10000)
        INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,fingerprint,occurred_at,direction,asset,amount,created_at)
        SELECT CAST(i AS TEXT),'ws','p','w',printf('%064x',i),'txid',CAST(i AS TEXT),'2026','inbound','BTC',i*1000,'2026' FROM n").unwrap();
    let mut args = json!({"action":"group_activity","group":group,"page":0});
    let first = b.call(args.clone()).unwrap();
    assert_eq!(first["total"], 10000);
    assert_eq!(first["entries"].as_array().unwrap().len(), 25);
    args["page"] = json!(1);
    assert!(b.call(args.clone()).is_err());
    args["version"] = first["version"].clone();
    assert_eq!(
        b.call(args.clone()).unwrap()["entries"][0]["delta_msat"],
        9975000
    );
    args["page"] = json!(399);
    let last = b.call(args.clone()).unwrap();
    assert_eq!(last["entries"][24]["delta_msat"], 1000);
    assert_eq!(last["more"], false);
    b.conn
        .execute_batch("UPDATE profiles SET journal_input_version=journal_input_version+1")
        .unwrap();
    assert!(b.call(args).is_err());
}

#[test]
fn one_activity_row_per_payment_and_only_exact_native_transactions_have_receipts() {
    let b = Book::seed();
    let txid = "ab".repeat(32);
    let list = |args: &Value| signers::inspection(&b.conn, args);
    let request = json!({"action":"transaction","row":"payment","txid":txid});
    assert_eq!(list(&request).unwrap()["supported"], false);
    b.tx("payment", "w", &txid, "outbound", 1000000, 15000);
    b.tx("received", "b", &txid, "inbound", 1000000, 0);
    let page = list(&request).unwrap();
    assert_eq!(page["supported"], true);
    assert_eq!(page["wallet"], "w");
    assert_eq!(page["events"], json!([]));
    assert!(page.get("names").is_none());
    assert!(!optional::present(&b.conn, optional::BITCOIN_SIGNERS).unwrap());
    assert_eq!(
        list(&json!({"action":"transaction","row":"received","txid":txid})).unwrap()["supported"],
        false
    );
    assert_eq!(
        list(&json!({"action":"transaction","row":"payment","txid":"00".repeat(32)})).unwrap()
            ["supported"],
        false
    );
    assert!(
        list(&json!({"action":"transaction","row":"payment","txid":txid,"wallet":"b"})).is_err()
    );
    let tx = kassiber_store::write_transaction(&b.conn).unwrap();
    optional::ensure(&tx, optional::BITCOIN_SIGNERS).unwrap();
    let names = list(&json!({"wallet":"w","action":"list"})).unwrap()["names"].clone();
    let fp = names.as_object().unwrap().keys().next().unwrap();
    for (n, kind) in ["witness", "witness", "psbt"].iter().enumerate() {
        let wtxid = (*kind == "witness").then(|| format!("{:064x}", n + 1));
        let evidence = json!([txid, wtxid, [fp]]).to_string();
        tx.execute("INSERT INTO bitcoin_signer_events(profile_id,wallet_id,policy,kind,evidence,txid,names_json,recorded_at)
            VALUES('p','w',?1,?2,?3,?4,?5,'2026')",
            params![page["policy"].as_str().unwrap(),kind,evidence,txid,json!({fp:format!("Name {n}")}).to_string()]).unwrap();
    }
    tx.commit().unwrap();
    let history = list(&json!({"action":"transactions","wallet":"w"})).unwrap();
    assert_eq!(history["events"].as_array().unwrap().len(), 1);
    assert_eq!(history["events"][0]["source"], "witness");
    assert_eq!(history["events"][0]["names"][fp], "Name 1");
    assert_eq!(history["events"][0]["checks"], 3);
    assert_eq!(history["events"][0]["row"], "payment");
    let linked_row = || {
        list(&json!({"action":"transactions","wallet":"w"})).unwrap()["events"][0]["row"].clone()
    };
    b.tx("another-wallet", "b", &txid, "outbound", 1000000, 0);
    b.tx("same-wallet-incoming", "w", &txid, "inbound", 1000000, 0);
    assert_eq!(linked_row(), "payment");
    b.tx(
        "duplicate",
        "w",
        &txid.to_uppercase(),
        "outbound",
        1000000,
        0,
    );
    assert_eq!(linked_row(), Value::Null);
    b.conn
        .execute_batch("UPDATE transactions SET excluded=1 WHERE id='payment'")
        .unwrap();
    assert_eq!(linked_row(), "duplicate");
    b.conn
        .execute_batch("UPDATE transactions SET external_id_kind=NULL WHERE id='duplicate'")
        .unwrap();
    assert_eq!(linked_row(), Value::Null);
    b.conn
        .execute_batch("UPDATE transactions SET excluded=0 WHERE id='payment'")
        .unwrap();
    let detail = list(&request).unwrap();
    assert_eq!(detail["events"].as_array().unwrap().len(), 3);
    assert!(detail["events"][0].get("wtxid").is_none());
    assert_eq!(detail["events"][1]["wtxid"], format!("{:064x}", 2));
    assert_eq!(detail["events"][2]["wtxid"], format!("{:064x}", 1));
    assert_eq!(detail["representative"], history["events"][0]);
    let statuses = json!({"action":"statuses","wallet":"w","rows":["received","other","payment"]});
    let summary = list(&statuses).unwrap();
    assert_eq!(
        summary,
        json!({"wallet":"w","rows":{"payment":{"verified":1,"required":1,"source":"witness","txid":txid}}})
    );
    for rows in [
        json!([]),
        json!(["payment", "payment"]),
        json!(["payment", 0]),
        json!((0..101).map(|i| i.to_string()).collect::<Vec<_>>()),
    ] {
        assert!(list(&json!({"action":"statuses","wallet":"w","rows":rows})).is_err());
    }
    assert!(
        list(&json!({"action":"statuses","wallet":"w","rows":["payment"],"keys":true})).is_err()
    );
    for (wallet, policy) in [
        ("w", "stale"),
        ("b", page["policy"].as_str().unwrap()),
        ("w", page["policy"].as_str().unwrap()),
    ] {
        assert!(list(&json!({"action":"verify_transaction","row":"payment","txid":txid,"policy":policy,"wallet":wallet})).is_err());
    }
    b.conn
        .execute_batch("UPDATE freshness_source_states SET paused=1")
        .unwrap();
    assert_eq!(list(&json!({"action":"verify_transaction","row":"payment","txid":txid,"policy":page["policy"],"wallet":"w"})).unwrap_err().code,
        "signature_sync_required");
    assert_eq!(
        list(&request).unwrap()["representative"],
        history["events"][0]
    );
    assert_eq!(b.count("bitcoin_signer_events"), 3);
    for broken in [
        json!([txid, "invalid", [fp]]),
        json!([txid, null, [fp]]),
        json!(["5a".repeat(32), "b7".repeat(32), [fp]]),
        json!([txid, "b7".repeat(32), ["different"]]),
        json!([txid, "b7".repeat(32), [fp, fp]]),
    ] {
        b.conn.execute_batch("SAVEPOINT inconsistent").unwrap();
        b.conn.execute("UPDATE bitcoin_signer_events SET evidence=? WHERE id=(SELECT MAX(id) FROM bitcoin_signer_events WHERE kind='witness')",[broken.to_string()]).unwrap();
        assert!(list(&statuses).is_err());
        assert!(list(&request).is_err());
        assert!(list(&json!({"action":"transactions","wallet":"w"})).is_err());
        b.conn
            .execute_batch("ROLLBACK TO inconsistent; RELEASE inconsistent")
            .unwrap();
    }
    b.conn
        .execute_batch("UPDATE bitcoin_signer_events SET names_json='{}' WHERE kind='witness'")
        .unwrap();
    assert!(list(&statuses).is_err());
    assert!(list(&request).is_err());
    b.conn
        .execute_batch("UPDATE transactions SET external_id_kind=NULL WHERE id='payment'")
        .unwrap();
    assert_eq!(list(&request).unwrap()["supported"], false);
}

#[test]
fn mixed_origins_never_imply_a_common_index_and_regtest_never_crosses_instances() {
    let b = Book::seed();
    let multi = |second: u32| {
        let first = signer(9, "m/48'/1'/8'/2'");
        let second = signer(11, &format!("m/48'/1'/{second}'/2'"));
        setup::preview(
            &b.conn,
            &json!({"network":"signet","signers":[first,second],"required":2}),
        )
        .unwrap()
    };
    for (n, id) in [(8, "shared"), (7, "mixed")] {
        let v = multi(n);
        let (r, c) = v["material"].as_str().unwrap().split_once('\n').unwrap();
        let config =
            json!({"descriptor":r,"change_descriptor":c,"chain":"bitcoin","network":"signet"});
        b.conn
            .execute(
                "INSERT INTO wallets VALUES(?1,'ws','p','a',?1,'descriptor',?2,'2026')",
                params![id, config.to_string()],
            )
            .unwrap();
    }
    assert_eq!(b.options("shared")["next_index"], 9);
    assert_eq!(b.options("shared")["accounts"][0]["path"], "m/48'/1'/8'/2'");
    assert!(b.options("mixed")["next_index"].is_null());
    let old = b.save("w", json!(["w", "b"]));
    // Bind an independent test book. Production bindings are immutable.
    let b = Book::bound(None);
    b.add("shared", signer(8, "m/84'/1'/2'")["key"].as_str().unwrap());
    b.conn.execute_batch("INSERT INTO book_network_bindings(profile_id,environment_id,environment,chain_instance_id,domains_json,acknowledgements_json,inventory_digest,created_at)
        VALUES('p','network','regtest','one','{}','{}','test','2026');
        UPDATE wallets SET config_json=json_set(config_json,'$.network','regtest','$.chain_instance_id','one');
        UPDATE wallets SET config_json=json_set(config_json,'$.chain_instance_id','two') WHERE id='b'").unwrap();
    assert!(b.call(old).is_err());
    assert!(b.call(b.save("w", json!(["w", "b"]))).is_err());
    let ids = b.options("w")["accounts"].as_array().unwrap().clone();
    assert!(ids.iter().all(|c| c["wallet"] != "b"));
    b.call(b.save("w", json!(["w", "shared"]))).unwrap();
    b.conn
        .execute_batch(
            "UPDATE wallets SET config_json=json_set(config_json,'$.chain_instance_id','two')",
        )
        .unwrap();
    assert!(b.summary()["balance_msat"].is_null());
    assert!(b.summary()["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .all(|a| a["available"] == false));
}

#[test]
fn public_account_inspection_and_index_suggestions_cover_legacy_nested_and_taproot() {
    let b = Book::seed();
    for (purpose, pattern) in [(86, "tr(KEY)"), (49, "sh(wpkh(KEY))"), (44, "pkh(KEY)")] {
        let id = format!("type{purpose}");
        let k = signer(22, &format!("m/{purpose}'/1'/4'"));
        let origin = format!(
            "[{}/{purpose}'/1'/4']{}/<0;1>/*",
            k["fingerprint"].as_str().unwrap(),
            k["key"].as_str().unwrap()
        );
        let config = json!({"chain":"bitcoin","network":"signet","descriptor":pattern.replace("KEY",&origin)});
        b.conn
            .execute(
                "INSERT INTO wallets VALUES(?1,'ws','p','a',?1,'descriptor',?2,'2026')",
                params![id, config.to_string()],
            )
            .unwrap();
        let o = b.options(&id);
        assert_eq!(o["accounts"][0]["index"], 4);
        assert_eq!(o["accounts"][0]["path"], format!("m/{purpose}'/1'/4'"));
        assert_eq!(o["next_index"], 5);
        let info = signers::inspection(&b.conn, &json!({"action":"summary","wallet":id}));
        if purpose == 86 {
            assert_eq!(
                info.unwrap(),
                json!({"wallet":id,"required":1,"total":1,"taproot":true})
            );
        } else {
            let info = info.unwrap();
            assert_eq!(
                info,
                json!({"wallet":id,"required":1,"total":1,"watch_script":if purpose==49 {"P2SH-P2WPKH"} else {"P2PKH"}})
            );
            #[cfg(feature = "pro")]
            {
                assert_eq!(signers::summary(&b.conn, &id, false, true).unwrap(), info);
                assert!(signers::summary(&b.conn, &id, false, false).is_err());
            }
            assert!(policy(
                &pattern.replace("KEY", &origin.replace("/<0;1>/*", "/0/*")),
                0
            )
            .is_err());
        }
    }
    b.call(b.save("w", json!(["w", "type86", "type49", "type44"])))
        .unwrap();
    assert_eq!(b.count("bitcoin_account_memberships"), 4);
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
    assert_eq!(summary["utxos"], 10002);
    assert_eq!(summary["balance_msat"], 50255000000i64);
    assert!(summary.to_string().len() < 2048);
}

#[test]
fn groups_are_mutually_exclusive_even_under_concurrent_edits() {
    let b = Book::seed();
    b.add("c", signer(5, "m/84'/1'/3'")["key"].as_str().unwrap());
    b.add("d", signer(5, "m/84'/1'/4'")["key"].as_str().unwrap());
    let stale = b.save("c", json!(["c", "w"]));
    b.group();
    assert_eq!(b.call(stale).unwrap_err().code, "wallet_accounts_changed");
    assert!(b.call(b.save("c", json!(["c", "w"]))).is_err());
    let mut second = b.save("c", json!(["c", "d"]));
    assert!(b.call(second.clone()).is_err());
    second["label"] = json!("Family");
    b.call(second).unwrap();
    assert!(b.call(b.save("w", json!(["w", "c"]))).is_err());
    assert_eq!(b.count("bitcoin_account_memberships"), 4);
    b.conn
        .execute_batch("PRAGMA foreign_keys=ON; DELETE FROM wallets WHERE id='d'")
        .unwrap();
    assert_eq!(b.count("bitcoin_account_memberships"), 3);
    assert_eq!(b.options("c")["label"], "Family");
}

#[test]
fn setup_checks_and_persists_each_script_and_both_address_branches() {
    let b = Book::seed();
    for (script, path, prefix, wrapper, multi) in [
        ("p2pkh", "m/44'/1'/0'", "m", "pkh(", false),
        ("p2sh-p2wpkh", "m/49'/1'/0'", "2", "sh(wpkh(", false),
        ("p2wpkh", "m/84'/1'/0'", "tb1q", "wpkh(", false),
        ("p2tr", "m/86'/1'/0'", "tb1p", "tr(", false),
        ("p2sh", "m/45'", "2", "sh(sortedmulti(", true),
        (
            "p2sh-p2wsh",
            "m/48'/1'/0'/1'",
            "2",
            "sh(wsh(sortedmulti(",
            true,
        ),
        ("p2wsh", "m/48'/1'/0'/2'", "tb1q", "wsh(sortedmulti(", true),
    ] {
        let mut signers = vec![signer(7, path)];
        if multi {
            signers.push(signer(8, path));
        }
        let mut setup = json!({"action":"preview","script_type":script,"network":"signet","required":signers.len(),"signers":signers});
        let preview = b
            .call(setup.clone())
            .unwrap_or_else(|e| panic!("{script}: {e:?}"));
        assert_eq!(preview["script_type"], script);
        assert!(preview["material"]
            .as_str()
            .unwrap()
            .lines()
            .all(|l| l.starts_with(wrapper)));
        assert_ne!(preview["receive"], preview["change"]);
        for k in ["receive", "change"] {
            let addr = preview[k].as_str().unwrap();
            assert!(addr.starts_with(prefix) || script == "p2pkh" && addr.starts_with('n'));
        }
        let created=b.call(json!({"action":"create","label":script,"setup":setup,"material":preview["material"]})).unwrap();
        let id = &created["wallet"];
        let page = signers::inspection(&b.conn, &json!({"action":"list","wallet":id})).unwrap();
        assert_eq!(page["names"].as_object().unwrap().len(), signers.len());
        let export = b
            .call(json!({"action":"export","wallet":id,"policy":page["policy"]}))
            .unwrap();
        assert_eq!(export["first"], preview["receive"]);
        assert_eq!(export["change"], preview["change"]);
        assert_eq!(export["bsms"].is_string(), multi);
        setup["script_type"] = json!(if multi { "p2wpkh" } else { "p2wsh" });
        assert!(b.call(setup.clone()).is_err());
        setup["script_type"] = json!("invalid");
        assert!(b.call(setup).is_err());
    }
}

#[test]
fn explicit_custom_origin_never_reinterprets_another_standard_path() {
    let b = Book::seed();
    let mut setup = json!({"action":"preview","network":"signet","required":1,"script_type":"p2tr","signers":[signer(9,"m/101'/1'/7'")]});
    assert!(b.call(setup.clone()).is_err());
    setup["signers"][0]["custom_path"] = json!(true);
    let review = b.call(setup.clone()).unwrap();
    setup["script_type"] = json!("p2wpkh");
    assert!(b.call(json!({"action":"create","label":"Wrong script","setup":setup,"material":review["material"]})).is_err());
    for path in ["m/84'/0'/7'", "m/49'/1'/7'", "m/101'/1'/7"] {
        setup["signers"][0] = signer(9, path);
        setup["signers"][0]["custom_path"] = json!(true);
        assert!(b.call(setup.clone()).is_err());
    }
}

#[test]
fn signer_limits_follow_the_redeem_script_and_survive_export() {
    let b = Book::seed();
    for (script, path, max) in [
        ("p2sh", "m/45'", 15),
        ("p2sh-p2wsh", "m/48'/1'/0'/1'", 16),
        ("p2wsh", "m/48'/1'/0'/2'", 16),
    ] {
        let keys: Vec<_> = (1..=max + 1).map(|i| signer(i, path)).collect();
        let mut setup = json!({"action":"preview","script_type":script,"network":"signet","required":max,"signers":keys});
        assert!(b.call(setup.clone()).is_err());
        setup["signers"].as_array_mut().unwrap().pop();
        let checked = b.call(setup.clone()).unwrap();
        let created=b.call(json!({"action":"create","label":script,"setup":setup,"material":checked["material"]})).unwrap();
        let id = &created["wallet"];
        let page = signers::inspection(&b.conn, &json!({"action":"list","wallet":id})).unwrap();
        assert_eq!(page["names"].as_object().unwrap().len(), usize::from(max));
        assert_eq!(page["required"], max);
        let export = b
            .call(json!({"action":"export","wallet":id,"policy":page["policy"]}))
            .unwrap();
        let recovered = b
            .call(json!({"action":"import_preview","wallet_material":export["combined"]}))
            .unwrap();
        assert_eq!(recovered["addresses"][0]["address"], checked["receive"]);
        assert_eq!(recovered["addresses"][1]["address"], checked["change"]);
    }
}
