use super::*;

const OWN: &str = "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa";
const KEY: &str = "tpubD6NzVbkrYhZ4YNMyR58196b7FMyx5eXHTt7rzpoicpbcr3t1iwGbvm2HNfVHDbmGx9XNVHv7NxJoqago4HyeuuQAeen37uT6K3juYEJzjF6";

fn book() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    let schema: Value =
        serde_json::from_str(include_str!("../../../store/fixtures/creation.json")).unwrap();
    for sql in schema["statements"].as_array().unwrap() {
        conn.execute_batch(sql.as_str().unwrap()).unwrap();
    }
    let keys = json!({"descriptor":format!("wpkh({KEY}/0/*)"),
        "change_descriptor":format!("wpkh({KEY}/1/*)"),"network":"signet","chain":"bitcoin"});
    conn.execute_batch(&format!(
        "INSERT INTO workspaces(id,label,created_at) VALUES('ws','Set','2026');
        INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p','ws','Book','2026'),('q','ws','Other','2026');
        INSERT INTO settings VALUES('context_workspace','ws'),('context_profile','p');
        INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
        ('one','ws','p','One','address','{{\"addresses\":[\"{OWN}\"]}}','2026'),
        ('keys','ws','p','Keys','descriptor','{keys}','2026');
        INSERT INTO wallet_utxos(id,workspace_id,profile_id,wallet_id,backend_name,backend_kind,chain,network,
        txid,vout,outpoint,asset,amount,confirmation_status,first_seen_at,last_seen_at,spent_at)
        VALUES('u','ws','p','one','b','electrum','bitcoin','main','aa','1','aa:1','BTC',1000,'confirmed','2026','2026','2026');
        INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,occurred_at,
        direction,asset,amount,fee,created_at) VALUES('row','ws','p','one','aa','f','2026','inbound','BTC',1000,0,'2026');"
    ))
    .unwrap();
    conn.execute("INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,acknowledgements_json,inventory_digest,created_at)
        VALUES('p','network','signet','{}','{}','test','2026')",[]).unwrap();
    conn
}

/// Address `index` of a branch of the key `keys` uses; it only watches branches 0 and 1.
fn derived(branch: u32, index: u32) -> String {
    use bitcoin::bip32::{ChildNumber, Xpub};
    let key: Xpub = KEY.parse().unwrap();
    let path = [branch, index].map(|index| ChildNumber::Normal { index });
    let key = key
        .derive_pub(&bitcoin::secp256k1::Secp256k1::new(), &path)
        .unwrap();
    bitcoin::Address::p2wpkh(&key.to_pub(), bitcoin::KnownHrp::Testnets).to_string()
}

fn label(conn: &Connection, profile: &str, kind: &str, reference: &str, text: &str) {
    conn.execute(
        "INSERT INTO bip329_labels(id,workspace_id,profile_id,record_type,ref,label,data_json,created_at)
         VALUES(?1||?2||?3,'ws',?1,?2,?3,?4,'{}','2026')",
        [profile, kind, reference, text],
    )
    .unwrap();
}

#[test]
fn only_the_asked_references_of_the_open_book_are_answered() {
    let conn = book();
    label(&conn, "p", "addr", OWN, "  Rent\n\u{202e}March ");
    label(&conn, "p", "output", "aa:1", "Deposit");
    label(&conn, "p", "addr", "empty", " \u{202e} ");
    label(&conn, "p", "tx", "aa", "A transaction label");
    label(&conn, "q", "addr", "foreign", "Another book");
    let before = conn.total_changes();
    let read = read(
        &conn,
        &json!({"refs":[OWN,"aa:1","aa","empty","foreign","unknown"]}),
    );
    assert_eq!(
        read.unwrap(),
        json!({"labels":[{"ref":OWN,"label":"Rent March"},{"ref":"aa:1","label":"Deposit"}]})
    );
    assert_eq!(conn.total_changes(), before);
}

#[test]
fn a_search_finds_labels_of_own_addresses_and_coins_with_their_wallet() {
    let conn = book();
    // An address no transaction has used yet is found through the wallet's keys.
    let unused = derived(0, 3);
    label(&conn, "p", "addr", OWN, "Miete März");
    label(&conn, "p", "addr", &unused, "Miete April");
    label(&conn, "p", "output", "aa:1", "Miete Kaution");
    label(
        &conn,
        "p",
        "addr",
        "1BoatSLRHtKNngkdXEeobR76b53LETtpyT",
        "Miete fremd",
    );
    label(&conn, "q", "addr", OWN, "Miete anderes Buch");
    let search = |query: &str| {
        read(&conn, &json!({ "query": query })).unwrap()["matches"]
            .as_array()
            .unwrap()
            .clone()
    };
    let all = search("miete");
    assert_eq!(all.len(), 3, "{all:?}");
    let hit = |label: &str| all.iter().find(|m| m["label"] == label).unwrap();
    assert_eq!(hit("Miete April")["wallet"], "keys");
    assert_eq!(hit("Miete April")["index"], 3);
    assert_eq!(hit("Miete Kaution")["wallet"], "one");
    // A spent coin still leads to the transaction that created it.
    assert_eq!(hit("Miete Kaution")["transaction"], "row");
    assert_eq!(search("MÄRZ miete")[0]["ref"], OWN);
    assert!(search("fremd").is_empty() && search("nothing").is_empty());
}

#[test]
fn capitals_name_the_same_bech32_address_and_transaction_but_not_a_base58_one() {
    let conn = book();
    let address = derived(0, 1);
    label(
        &conn,
        "p",
        "addr",
        &address.to_uppercase(),
        "From a QR code",
    );
    label(&conn, "p", "output", "AA:1", "Deposit");
    label(&conn, "p", "addr", &OWN.to_uppercase(), "Not this address");
    let asked = json!({"refs":[address,"aa:1",OWN]});
    assert_eq!(
        read(&conn, &asked).unwrap(),
        json!({"labels":[{"ref":address,"label":"From a QR code"},{"ref":"aa:1","label":"Deposit"}]})
    );
    // The label spelled like the wallet's own address wins.
    label(&conn, "p", "addr", &address, "Exact");
    assert_eq!(read(&conn, &asked).unwrap()["labels"][0]["label"], "Exact");
}

#[test]
fn labels_of_foreign_addresses_never_crowd_out_an_own_one() {
    let conn = book();
    for i in 0..60 {
        label(&conn, "p", "addr", &format!("a-foreign-{i:03}"), "Rent");
    }
    label(&conn, "p", "addr", &derived(0, 2), "Rent of mine");
    let found = read(&conn, &json!({"query":"rent"})).unwrap();
    assert_eq!(found["matches"].as_array().unwrap().len(), 1);
    assert_eq!(found["matches"][0]["label"], "Rent of mine");
}

#[test]
fn only_an_address_in_the_current_list_offers_its_index() {
    let conn = book();
    let (current, change, retired) = (derived(0, 4), derived(1, 4), derived(7, 4));
    let old = json!({"descriptor":format!("wpkh({KEY}/7/*)"),
        "change_descriptor":format!("wpkh({KEY}/8/*)"),"network":"signet","chain":"bitcoin"});
    conn.execute(
        "INSERT INTO wallet_policy_epochs(id,workspace_id,profile_id,wallet_id,chain,network,status,
         private_material_json,created_at,retired_at)
         VALUES('old','ws','p','keys','bitcoin','signet','retired',?1,'2025','2026')",
        [old.to_string()],
    )
    .unwrap();
    for (address, text) in [
        (&current, "current"),
        (&change, "change"),
        (&retired, "retired"),
    ] {
        label(&conn, "p", "addr", address, text);
    }
    label(&conn, "p", "addr", OWN, "listed");
    let index = |query: &str| {
        let found = read(&conn, &json!({ "query": query })).unwrap();
        assert_eq!(found["matches"].as_array().unwrap().len(), 1, "{query}");
        found["matches"][0]["index"].clone()
    };
    assert_eq!((index("current"), index("change")), (json!(4), json!(4)));
    // Same wallet and index, but another address stands there today.
    assert_eq!(
        (index("retired"), index("listed")),
        (json!(null), json!(null))
    );
}

#[test]
fn malformed_requests_are_refused() {
    let conn = book();
    for args in [
        json!({}),
        json!({"refs":[]}),
        json!({"refs":[1]}),
        json!({"refs":vec!["a"; REFS + 1]}),
        json!({"query":"  "}),
        json!({"query":"a","refs":["a"]}),
        json!({"path":"a"}),
    ] {
        assert_eq!(read(&conn, &args).unwrap_err().code, "validation", "{args}");
    }
}
