//! Adding a watch-only wallet for a key a workbook names (`K3`).
//!
//! `plan` reads; `apply` recomputes the plan under the write lock and, when
//! it is the plan the caller was shown, creates each wallet through the same
//! core path as adding a wallet by hand (`lifecycle::Operation::Create`, with
//! the configuration `material::normalize` builds, so the same validation and
//! the same network-scope checks run). The key is resolved from the file by
//! its reference here, server-side: it never reaches a caller, a plan, a
//! receipt or an error. Nothing is synced and nothing is contacted: a new
//! wallet has no transactions until it is synced, which asks the user again.
//!
//! Refused: a key a wallet of the book already watches (the plan names it),
//! signing material (it never becomes a reference), a key of another
//! network than the book's, and a bare xpub whose script type neither the
//! caller nor the file's addresses state.
use super::artifacts::Artifacts;
use super::keys::{self, BookKeys, Key};
use super::{Access, Book, Workbook};
use crate::file_import::attachment::{digest as canonical_digest, input_version};
use crate::{config, database_error, descriptors, lifecycle, network};
use kassiber_envelope::{get, py_str, AppError};
use kassiber_pyjson::Value as Py;
use kassiber_store::WriteLock;
use serde_json::{json, Map, Value as Json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub const PLAN_SCHEMA_VERSION: u64 = 2;
/// The assistant tool a refusal sends the caller back to.
pub const PLAN_TOOL: &str = "ui_chat_files_wallets_plan";
/// Wallets one plan may add.
pub const MAX_WALLETS: usize = 20;
const MAX_LABEL_CHARS: usize = 120;
const MAX_SHEET_NAME_CHARS: usize = 40;
const SAVEPOINT: &str = "chat_file_wallets";
/// The wallet kind a descriptor or extended-key wallet is created as, as the
/// desktop's own wallet-add does.
const WALLET_KIND: &str = "descriptor";
const ESTABLISHES: [&str; 1] = ["watch_only_wallet"];
const DOES_NOT_ESTABLISH: [&str; 6] = [
    "transactions",
    "balances",
    "ownership_of_other_addresses",
    "cost_basis",
    "tax_classification",
    "custody",
];
const READING: &str = "Each wallet is created watch-only from a key in the attached file, resolved on this computer by its ref; the key itself never leaves it. Creating a wallet contacts nothing and imports nothing: it has no transactions until it is synced, and sync is a separate network action. A wallet in the book makes the addresses its key derives the user's own for every later match, identify and journal run.";
const WITHHELD: &str = "Labels, sheet names, cells, wallets, addresses and key origins are withheld from this provider; refs, forms, script types, states and counts are shown.";
const RESTRICTED_KEYS: [&str; 9] = [
    "account",
    "resolved_account",
    "wallet_id",
    "label",
    "wallet",
    "sheet",
    "cell",
    "address",
    "fingerprint",
];
const PLAN_KEYS: [&str; 1] = ["wallets"];
const BINDING_KEYS: [&str; 3] = [
    "plan_digest",
    "expected_content_sha256",
    "expected_input_version",
];
const ENTRY_KEYS: [&str; 4] = ["key", "label", "script_types", "account"];

type Result<T> = std::result::Result<T, AppError>;

fn invalid(message: impl Into<String>, hint: &str) -> AppError {
    AppError::new("validation", message).with_hint(hint)
}
fn internal(error: impl std::fmt::Display) -> AppError {
    AppError::new("internal_error", error.to_string())
}
fn to_py(value: &Json) -> Result<Py> {
    kassiber_pytext::loads(&value.to_string()).map_err(internal)
}
fn sha256(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// One wallet the caller asks for.
struct Wanted {
    key: String,
    label: Option<String>,
    script_types: Option<Vec<String>>,
    account: Option<String>,
}

fn object<'a>(args: &'a Json, allowed: &[&[&str]]) -> Result<&'a Map<String, Json>> {
    let map = args
        .as_object()
        .ok_or_else(|| invalid("arguments must be an object", "Pass an object."))?;
    if let Some(unknown) = map
        .keys()
        .find(|key| !allowed.iter().any(|group| group.contains(&key.as_str())))
    {
        return Err(invalid(
            format!("Unknown argument {unknown}"),
            "Pass wallets: [{key, label, script_types, account}] and, to apply, the plan's apply_with.",
        ));
    }
    Ok(map)
}

fn wanted(map: &Map<String, Json>) -> Result<Vec<Wanted>> {
    let hint =
        "Pass wallets: [{key: \"K1\", label, script_types}] with key refs from ui_chat_files_keys.";
    let items = map
        .get("wallets")
        .and_then(Json::as_array)
        .filter(|items| !items.is_empty())
        .ok_or_else(|| invalid("wallets is required", hint))?;
    if items.len() > MAX_WALLETS {
        return Err(invalid(
            format!("At most {MAX_WALLETS} wallets per plan"),
            "Plan the rest in another call.",
        ));
    }
    items
        .iter()
        .map(|item| {
            let entry = item
                .as_object()
                .ok_or_else(|| invalid("each wallet must be an object", hint))?;
            if entry.keys().any(|key| !ENTRY_KEYS.contains(&key.as_str())) {
                return Err(invalid("a wallet has an unknown field", hint));
            }
            let text = |name: &str| -> Result<Option<String>> {
                match entry.get(name) {
                    None | Some(Json::Null) => Ok(None),
                    Some(Json::String(text)) => {
                        Ok(Some(kassiber_pytext::strip(text).to_owned()).filter(|t| !t.is_empty()))
                    }
                    Some(_) => Err(invalid(format!("{name} must be a string"), hint)),
                }
            };
            let key = text("key")?.ok_or_else(|| invalid("each wallet needs key", hint))?;
            let label = text("label")?;
            if label.as_deref().is_some_and(|label| {
                !keys::scan(label).is_empty() || label.chars().any(char::is_control)
            }) {
                return Err(invalid(
                    "Use a plain wallet label without key material.",
                    hint,
                ));
            }
            if label
                .as_ref()
                .is_some_and(|label| label.chars().count() > MAX_LABEL_CHARS)
            {
                return Err(invalid(
                    format!("label must be at most {MAX_LABEL_CHARS} characters"),
                    hint,
                ));
            }
            let script_types = match entry.get("script_types") {
                None | Some(Json::Null) => None,
                Some(Json::Array(kinds)) => Some(
                    kinds
                        .iter()
                        .map(|kind| {
                            kind.as_str()
                                .map(|kind| kassiber_pytext::strip(kind).to_lowercase())
                                .ok_or_else(|| invalid("script_types must be strings", hint))
                        })
                        .collect::<Result<Vec<_>>>()?,
                ),
                Some(_) => return Err(invalid("script_types must be a list", hint)),
            };
            Ok(Wanted {
                key,
                label,
                script_types,
                account: text("account")?,
            })
        })
        .collect()
}

/// What one planned wallet writes.
struct Work {
    label: String,
    account: Option<String>,
    config: Json,
}

struct Computed {
    content: Json,
    digest: String,
    version: i64,
    ready: bool,
    work: Vec<Work>,
    /// Matching settings establish current coverage, not which operation created it.
    covered: bool,
}

fn blocker(code: &str, message: &str) -> Json {
    json!({"code": code, "message": message})
}

fn sheet_name(workbook: &Workbook, found: &Artifacts, key: &Key) -> Option<String> {
    let source = key.sources.first()?;
    let sheet = workbook.sheet(source.sheet_index)?;
    let name = super::view::shown(&sheet.name, found, MAX_SHEET_NAME_CHARS).0;
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(name)
}

fn cell_of(key: &Key) -> Option<String> {
    key.sources.first().map(|source| source.range.a1())
}

/// The network a new wallet takes: the book's, where the book is bound to
/// one, else the key's own family.
fn book_network(book: &Book<'_>) -> Result<Option<String>> {
    Ok(keys::target_network(book.conn, book.profile_id)?.map(str::to_owned))
}

fn label_taken(book: &Book<'_>, label: &str) -> Result<Option<String>> {
    let rows = crate::identify::rows(
        book.conn,
        "SELECT id FROM wallets WHERE profile_id = ? AND label = ?",
        &[book.profile_id, label],
    )?;
    Ok(rows.first().map(|row| py_str(&row[0])))
}

fn compute(
    book: &Book<'_>,
    workbook: &Workbook,
    found: &Artifacts,
    entries: &[Wanted],
    previous_version: Option<i64>,
) -> Result<Computed> {
    let version = input_version(book.conn, book.profile_id)?;
    let in_book = BookKeys::load(book.conn, book.profile_id)?;
    let bound = book_network(book)?;
    let mut derivation = None;
    let mut planned = BTreeSet::new();
    let fixed = in_book.fixed_addresses();
    let includes_fixed = entries
        .iter()
        .filter_map(|entry| found.key(&entry.key))
        .any(|key| key.usable() && !key.ranged);
    let mut planned_addresses = BTreeSet::<String>::new();
    let mut index = None;
    let mut labels: BTreeSet<String> = BTreeSet::new();
    let mut shown = vec![];
    let mut work = vec![];
    let mut covered = !entries.is_empty();
    let mut digest_entries = vec![];
    let mut ready = true;
    for entry in entries {
        let mut blockers: Vec<Json> = vec![];
        let mut warnings: Vec<Json> = vec![];
        let Some(key) = found.key(&entry.key) else {
            ready = false;
            covered = false;
            shown.push(json!({
                "key": entry.key,
                "status": "blocked",
                "blockers": [blocker("no_such_key", "The file has no key with this ref; list them with ui_chat_files_keys.")],
            }));
            continue;
        };
        let mut out = keys::shape_json(key);
        out["key"] = json!(key.reference);
        if let Some(map) = out.as_object_mut() {
            map.remove("ref");
        }
        if let Some(problem) = key.problem {
            blockers.push(blocker(
                problem,
                "This key cannot be added as written; see its problem in ui_chat_files_keys.",
            ));
        }
        // The network: the key's family must be the book's.
        let family = key.network;
        let network = match (&bound, family) {
            (Some(bound), Some(family)) if (bound == "main") != (family == "main") => {
                blockers.push(blocker(
                    "other_network",
                    "The key belongs to another Bitcoin network than this book.",
                ));
                bound.clone()
            }
            (Some(bound), _) => bound.clone(),
            (None, Some(family)) => family.to_owned(),
            (None, None) => "main".to_owned(),
        };
        // The script types.
        let stated: Vec<String> = key.script_types.iter().map(|s| (*s).to_owned()).collect();
        let (types, basis): (Vec<String>, &str) = if key.script_type_open() {
            match &entry.script_types {
                Some(asked) if !asked.is_empty() => {
                    if let Some(bad) = asked
                        .iter()
                        .find(|kind| !descriptors::SCRIPT_TYPES.contains(&kind.as_str()))
                    {
                        blockers.push(blocker(
                            "unsupported_script_type",
                            &format!("{bad} is not a script type a bare xpub is watched with: use p2pkh, p2sh-p2wpkh, p2wpkh or p2tr."),
                        ));
                    }
                    (asked.clone(), "requested")
                }
                _ => {
                    let derived = derivation.get_or_insert_with(|| {
                        keys::derive_selected(
                            found,
                            crate::identify::DEFAULT_SCAN_TO_INDEX as u32,
                            bound.as_deref(),
                            |key| {
                                key.script_type_open()
                                    && entries.iter().any(|e| {
                                        e.key == key.reference
                                            && e.script_types.as_ref().is_none_or(Vec::is_empty)
                                    })
                            },
                        )
                    });
                    let at = found
                        .keys
                        .iter()
                        .position(|other| other.reference == key.reference)
                        .unwrap_or(0);
                    let evidenced = keys::evidenced_script_types(derived, at);
                    if derived.skipped.contains(&at) {
                        blockers.push(blocker(
                            "scan_limit",
                            "The scan limit was reached. Check fewer wallets at a time.",
                        ));
                    } else if evidenced.is_empty() {
                        blockers.push(blocker(
                            "script_types_needed",
                            "A bare xpub states no script type and derives none of this file's addresses: ask the user which script types the wallet used (p2pkh, p2sh-p2wpkh, p2wpkh, p2tr) and pass script_types.",
                        ));
                    }
                    (evidenced, "derived_file_addresses")
                }
            }
        } else {
            if let Some(asked) = entry.script_types.as_ref().filter(|a| !a.is_empty()) {
                if *asked != stated {
                    blockers.push(blocker(
                        "script_type_conflict",
                        "The key's encoding or descriptor states its script type; leave script_types out.",
                    ));
                }
            }
            (stated, "stated")
        };
        let kinds: Vec<&str> = types.iter().map(String::as_str).collect();
        let built = key.config(&kinds);
        let branches = built.as_ref().map(keys::branches).unwrap_or_default();
        // Already watched, or twice in this plan.
        let mut already = None;
        if let Some((wallet_id, label)) = in_book.watched(&branches) {
            blockers.push(json!({
                "code": "already_in_book",
                "message": "A wallet of this book already watches this key; nothing to add.",
                "wallet": label,
                "wallet_id": wallet_id,
            }));
            already = Some((wallet_id, label));
        } else if in_book.overlaps(key, &branches) {
            blockers.push(blocker("overlapping_wallet","An existing or retired wallet may cover part of this selection. Review its history and select only missing branches."));
        } else {
            let (_, relations) = in_book.of(key);
            for mut wallet in relations {
                wallet["code"] = json!("shares_keys_with_wallet");
                wallet["message"] = json!("A current or retired wallet shares keys. Check for overlapping addresses and double counting before adding it.");
                warnings.push(wallet);
            }
        }
        // A fixed public key has no derivation path to compare symbolically.
        // Derive only for plans where a fixed address could be involved.
        let mut duplicate = keys::intersect(&planned, &branches);
        if blockers.is_empty() && (includes_fixed || !fixed.is_empty()) {
            if let Ok(config) = &built {
                let mut config = config.clone();
                config["network"] = json!(network);
                if let Some(plan) =
                    descriptors::load(&config).map_err(descriptors::Error::into_app)?
                {
                    let targets = plan
                        .derive(None, 0, crate::identify::DEFAULT_SCAN_TO_INDEX as u32 + 1)
                        .map_err(descriptors::Error::into_app)?;
                    // A fixed key may be inside any watched range. Defer the
                    // book-wide scan until symbolic checks leave such a key.
                    if !key.ranged && index.is_none() {
                        index = Some(
                            crate::identify::prepare(
                                book.conn,
                                book.profile_id,
                                &crate::identify::Inputs {
                                    scan_to_index: crate::identify::DEFAULT_SCAN_TO_INDEX,
                                    ..Default::default()
                                },
                                false,
                            )?
                            .index,
                        );
                    }
                    let mut overlap = false;
                    let mut own = BTreeSet::new();
                    for target in &targets {
                        let Some(address) = target["address"].as_str() else {
                            continue;
                        };
                        overlap |= fixed.contains(address)
                            || (!key.ranged
                                && index.as_ref().is_some_and(|i| i.watches_address(address)));
                        if includes_fixed {
                            duplicate |= planned_addresses.contains(address);
                            own.insert(address.to_owned());
                        }
                    }
                    planned_addresses.extend(own);
                    if overlap {
                        blockers.push(blocker("overlapping_wallet", "A current or retired wallet already watches an address from this selection."));
                    }
                }
            }
        }
        if duplicate {
            blockers.push(blocker(
                "same_wallet_twice",
                "Another wallet in this plan watches an overlapping branch. Keep one wallet.",
            ));
        }
        planned.extend(branches);
        // The label.
        let label = entry.label.clone().unwrap_or_else(|| {
            let place = match (sheet_name(workbook, found, key), cell_of(key)) {
                (Some(sheet), Some(cell)) => format!("{sheet} {cell}"),
                (_, Some(cell)) => cell,
                _ => key.reference.clone(),
            };
            format!("Wallet {place}")
        });
        if !labels.insert(label.clone()) {
            blockers.push(blocker(
                "label_taken",
                "Another wallet of this plan has this label: pass a label per wallet.",
            ));
        } else if let Some(wallet_id) = label_taken(book, &label)? {
            if already.as_ref().is_none_or(|(id, _)| *id != wallet_id) {
                blockers.push(json!({
                    "code": "label_taken",
                    "message": "A wallet of this book already has this label: pass another label.",
                    "wallet_id": wallet_id,
                }));
            }
        }

        // The account the wallet goes to: the one named, else the book's default, as the
        // wallet-add path resolves it.
        let account = entry.account.as_deref().unwrap_or("treasury");
        let account_id = match lifecycle::account(book.conn, book.profile_id, account) {
            Ok(id) => {
                let (code, label): (String, String) = book
                    .conn
                    .query_row(
                        "SELECT code, label FROM accounts WHERE profile_id=? AND id=?",
                        [book.profile_id, &id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .map_err(database_error)?;
                out["resolved_account"] = json!({"code": code, "label": label});
                Some(id)
            }
            Err(error) if error.code == "not_found" => {
                blockers.push(blocker(
                    "unknown_account",
                    "Choose an existing account in this book.",
                ));
                None
            }
            Err(error) if error.code == "validation" => {
                blockers.push(blocker(
                    "ambiguous_account",
                    "Several accounts have this label. Use the account code or ID.",
                ));
                None
            }
            Err(error) => return Err(error),
        };
        // The configuration the wallet-add path builds, checked now as the
        // create will check it.
        let mut config = Json::Null;
        let replay = previous_version.is_some_and(|v| v < version)
            && blockers.len() == 1
            && blockers[0]["code"] == "already_in_book";
        let mut verified = false;
        if blockers.is_empty() || replay {
            match built {
                Ok(mut built) => {
                    built["network"] = json!(network);
                    let checked =
                        network::new_config(book.conn, book.profile_id, WALLET_KIND, built.clone())
                            .and_then(|candidate| {
                                network::guard(book.conn, book.profile_id, &candidate, None)?;
                                let candidate = config::validate(WALLET_KIND, &candidate)?;
                                network::guard(book.conn, book.profile_id, &candidate, None)?;
                                Ok(candidate)
                            });
                    match checked {
                        Ok(candidate) => {
                            out["first_receive_addresses"] = keys::first_addresses(&candidate)
                                .into_iter()
                                .map(|(kind, address)| {
                                    json!({
                                        "script_type": if kind.is_empty() { types.first().cloned().unwrap_or_default() } else { kind },
                                        "address": address,
                                    })
                                })
                                .collect();
                            if let Some((id, _)) = already.as_ref().filter(|_| replay) {
                                // Coverage alone also matches supersets and other accounts.
                                verified = book.conn.query_row(
                                    "SELECT EXISTS(SELECT 1 FROM wallets WHERE profile_id=? AND id=? AND label=? AND kind=? AND account_id=? AND config_json=?)",
                                    kassiber_store::rusqlite::params![book.profile_id, id, label, WALLET_KIND, account_id, config::stored_json(&candidate)],
                                    |r| r.get(0),
                                ).map_err(database_error)?;
                            }
                            config = built;
                        }
                        Err(error) => blockers.push(json!({
                            "code": "wallet_config_refused",
                            "refused_with": error.code,
                            "message": "Kassiber's wallet checks refuse this key as a wallet of this book.",
                        })),
                    }
                }
                Err(error) => blockers.push(json!({
                    "code": "wallet_config_refused",
                    "refused_with": error.code,
                    "message": "Kassiber's wallet checks refuse this key as a wallet.",
                })),
            }
        }
        out["wallet_kind"] = json!(WALLET_KIND);
        out["label"] = json!(label);
        out["network"] = json!(network);
        out["script_types"] = json!(types);
        out["script_types_basis"] = json!(basis);
        out["origins"] = keys::origins_json(key);
        out["found_at"] = json!({
            "sheet": sheet_name(workbook, found, key),
            "sheet_index": key.sources.first().map(|s| s.sheet_index),
            "cell": cell_of(key),
        });
        out["account"] = json!(entry.account);
        let entry_ready = blockers.is_empty();
        ready &= entry_ready;
        out["status"] = json!(if entry_ready { "ready" } else { "blocked" });
        out["blockers"] = Json::Array(blockers);
        out["warnings"] = Json::Array(warnings);
        digest_entries.push(json!({
            "key": key.reference,
            "material_sha256": sha256(key.material()),
            "label": label,
            "account": entry.account,
            "account_id": account_id,
            "requested_label": entry.label,
            "requested_scripts": entry.script_types,
            "script_types": types,
            "network": network,
            "config_sha256": sha256(&config.to_string()),
            "ready": entry_ready || verified,
        }));
        covered &= verified;
        if entry_ready {
            work.push(Work {
                label,
                account: account_id,
                config,
            });
        }
        shown.push(out);
    }
    ready &= !entries.is_empty();
    let digest = canonical_digest(&to_py(&json!({
        "schema_version": PLAN_SCHEMA_VERSION, "workspace": book.workspace_id, "profile": book.profile_id,
        "content_sha256": workbook.sha256,
        "input_version": if covered { previous_version.unwrap_or(version) } else { version },
        "book_network": bound,
        "wallets": digest_entries,
    }))?)?;
    let blocked = shown.iter().filter(|w| w["status"] != "ready").count();
    let content = json!({
        "kind": "chat_file_wallets_plan",
        "schema_version": PLAN_SCHEMA_VERSION,
        "file": {"content_sha256": workbook.sha256, "size_bytes": workbook.size_bytes},
        "wallets": shown,
        "counts": {
            "wallets_to_add": if ready { work.len() } else { 0 },
            "ready": entries.len() - blocked,
            "blocked": blocked,
        },
        "effects": {
            "creates_watch_only_wallets": true,
            "contacted_network": false,
            "synced": false,
            "transactions_imported": 0,
            "journals_invalidated": true,
            "reading": "Creating a wallet marks the journals stale until they are processed again; it imports no transaction until the wallet is synced.",
        },
        "establishes": ESTABLISHES,
        "does_not_establish": DOES_NOT_ESTABLISH,
        "reversible": false,
        "reversal": "A wallet that is not wanted is removed in Wallets; the assistant cannot remove one.",
        "ready": ready,
    });
    Ok(Computed {
        content,
        digest,
        version,
        ready,
        work,
        covered,
    })
}

/// Withholds what a restricted provider may not read, at any depth.
fn restrict(value: &mut Json) {
    match value {
        Json::Object(map) => {
            for key in RESTRICTED_KEYS {
                if let Some(held) = map.get_mut(key) {
                    if !held.is_null() {
                        *held = json!("<withheld>");
                    }
                }
            }
            map.values_mut().for_each(restrict);
        }
        Json::Array(items) => items.iter_mut().for_each(restrict),
        _ => {}
    }
}

fn view(computed: &Computed, access: Access) -> Json {
    let mut out = computed.content.clone();
    out["access"] = json!(if access == Access::Full {
        "full"
    } else {
        "restricted"
    });
    if access == Access::Full {
        out["reading"] = json!(READING);
    } else {
        restrict(&mut out);
        out["reading"] = json!(format!("{READING} {WITHHELD}"));
    }
    out["plan_digest"] = json!(computed.digest);
    out["apply_with"] = json!({
        "plan_digest": computed.digest,
        "expected_content_sha256": computed.content["file"]["content_sha256"],
        "expected_input_version": computed.version,
    });
    out
}

fn read(path: &str) -> Result<(Workbook, Artifacts)> {
    let workbook = Workbook::read(path).map_err(|error| {
        if error.code == "not_found" {
            AppError::new("ai_attachment_missing", "The file can no longer be read")
                .with_hint("Attach the file again.")
        } else {
            error
        }
    })?;
    let found = Artifacts::extract(&workbook);
    Ok((workbook, found))
}

/// The wallets the selected keys would become. Reads only.
///
/// `args`: `wallets` (`[{key, label?, script_types?, account?}]`, at most
/// [`MAX_WALLETS`]).
pub fn plan(book: &Book<'_>, path: &str, args: &Json, access: Access) -> Result<Json> {
    let map = object(args, &[&PLAN_KEYS])?;
    let entries = wanted(map)?;
    let (workbook, found) = read(path)?;
    let computed = kassiber_setup::networks::read_snapshot(book.conn, || {
        compute(book, &workbook, &found, &entries, None)
    })?;
    Ok(view(&computed, access))
}

fn stale(message: &str, extra: Json) -> AppError {
    let mut details = json!({
        "remediation": {"action": "replan", "tool": PLAN_TOOL, "target": {}, "desktop_only": false},
    });
    if let (Json::Object(details), Json::Object(extra)) = (&mut details, extra) {
        details.extend(extra);
    }
    let error = AppError::new("chat_file_wallets_plan_stale", message)
        .with_hint("Plan the wallets again and ask for consent again.");
    match to_py(&details) {
        Ok(details) => error.with_details(details),
        Err(_) => error,
    }
}

fn same_version(expected: &Json, version: i64) -> bool {
    expected.as_i64() == Some(version)
}

fn receipt(created: Vec<Json>, access: Access) -> Json {
    let mut out = json!({
        "kind": "chat_file_wallets_receipt",
        "applied": true,
        "wallets": created,
        "contacted_network": false,
        "synced": false,
        "next": "The wallets are watch-only. Check local matches again. Offer sync separately and explain which backend it would contact.",
    });
    if access != Access::Full {
        restrict(&mut out);
    }
    out
}

/// Creates the wallets the plan says, or refuses. `args` is the plan's
/// `wallets` plus its `apply_with`. The plan is recomputed under the write
/// lock and must give the same digest; every wallet is created in one write
/// transaction or none is.
pub fn apply(book: &Book<'_>, path: &str, args: &Json, access: Access) -> Result<Json> {
    let map = object(args, &[&PLAN_KEYS, &BINDING_KEYS])?;
    let entries = wanted(map)?;
    let hint = "Plan first and pass the plan's apply_with.";
    let expected_digest = map
        .get("plan_digest")
        .and_then(Json::as_str)
        .filter(|digest| digest.len() == 64)
        .ok_or_else(|| invalid("plan_digest is required", hint))?;
    let expected_sha256 = map
        .get("expected_content_sha256")
        .and_then(Json::as_str)
        .ok_or_else(|| invalid("expected_content_sha256 is required", hint))?;
    let expected_version = map
        .get("expected_input_version")
        .filter(|version| version.is_number())
        .ok_or_else(|| invalid("expected_input_version is required", hint))?;
    let (workbook, found) = read(path)?;
    if workbook.sha256 != expected_sha256 {
        return Err(AppError::new(
            "attachment_changed",
            "The file changed since the wallets were planned",
        )
        .with_hint("Plan the wallets again from the current file and ask for consent again.")
        .with_details(to_py(&json!({
            "remediation": {"action": "replan", "tool": PLAN_TOOL, "target": {}, "desktop_only": false},
        }))?));
    }
    let lock = WriteLock::begin(book.conn, SAVEPOINT).map_err(database_error)?;
    let outcome = (|| -> Result<Option<Vec<Json>>> {
        let computed = compute(book, &workbook, &found, &entries, expected_version.as_i64())?;
        if computed.digest == expected_digest && computed.covered {
            return Ok(None);
        }
        if !same_version(expected_version, computed.version) {
            return Err(stale(
                "The book changed since the wallets were planned",
                json!({"expected_input_version": expected_version, "current_input_version": computed.version}),
            ));
        }
        if !computed.ready {
            let blockers: Vec<Json> = computed.content["wallets"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|wallet| json!({"key": wallet["key"], "blockers": wallet["blockers"]}))
                .collect();
            let mut blockers = json!({"blockers": blockers});
            if access != Access::Full {
                restrict(&mut blockers);
            }
            return Err(AppError::new(
                "chat_file_wallets_plan_blocked",
                "These wallets are blocked",
            )
            .with_details(to_py(&blockers)?));
        }
        if computed.digest != expected_digest {
            return Err(stale(
                "The wallets no longer match the approved plan",
                json!({}),
            ));
        }
        let mut created = vec![];
        for (work, shown) in computed
            .work
            .iter()
            .zip(computed.content["wallets"].as_array().into_iter().flatten())
        {
            let wallet = lifecycle::execute(
                book.conn,
                lifecycle::Operation::Create {
                    workspace_id: book.workspace_id.to_owned(),
                    profile_id: book.profile_id.to_owned(),
                    label: work.label.clone(),
                    kind: WALLET_KIND.to_owned(),
                    account: work.account.clone(),
                    config: work.config.clone(),
                },
            )?;
            created.push(json!({
                "key": shown["key"],
                "wallet": get(&wallet, "label").map(py_str),
                "wallet_id": get(&wallet, "id").map(py_str),
                "script_types": shown["script_types"],
                "network": shown["network"],
                "first_receive_addresses": shown["first_receive_addresses"],
            }));
        }
        Ok(Some(created))
    })();
    match outcome {
        Ok(Some(created)) => {
            lock.commit().map_err(database_error)?;
            Ok(receipt(created, access))
        }
        Ok(None) => {
            lock.rollback().map_err(database_error)?;
            Ok(json!({
                "kind": "chat_file_wallets_coverage",
                "applied": false,
                "already_covered": true,
                "contacted_network": false,
                "synced": false,
                "next": "Equivalent wallets currently cover this plan. Their creation history is unverified. Check the current wallets before any follow-up.",
            }))
        }
        Err(error) => {
            let _ = lock.rollback();
            Err(error)
        }
    }
}
