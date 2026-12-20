//! Explicit, book-local grouping of Bitcoin accounts. The group is never a
//! wallet ID, a sync target, a spending policy or an accounting relationship.
use crate::lifecycle::{projection, uuid};
use crate::{config, database_error, descriptors, network};
use kassiber_envelope::{get, py_str, AppError};
use kassiber_pyjson::Value as Py;
use kassiber_setup::backends::Config;
use kassiber_store::optional::{self, BITCOIN_ACCOUNTS};
use kassiber_store::{
    rusqlite::{params, Connection, OptionalExtension},
    WriteLock,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, AppError>;

mod activity;
mod balance;
mod identity;
#[cfg(test)]
mod tests;

fn checked_config(
    conn: &Connection,
    profile: &str,
    raw: &str,
    network_id: &str,
    instance: Option<&str>,
) -> Result<Value> {
    let config: Value = serde_json::from_str(raw).map_err(|_| bad())?;
    network::guard(conn, profile, &config, None)?;
    if config::boolean(config.get("deprecated"))?
        || config.get("samourai").is_some()
        || config.get("sync_source").is_some_and(descriptors::truthy)
        || (network_id == "regtest"
            && (instance.is_none_or(str::is_empty)
                || config["chain_instance_id"].as_str() != instance))
    {
        return Err(unsupported());
    }
    Ok(config)
}

fn unsupported() -> AppError {
    AppError::new(
        "wallet_accounts_unsupported",
        "Use eligible Bitcoin accounts in a network-bound book.",
    )
}

fn max_msat() -> i64 {
    bitcoin::Amount::MAX_MONEY.to_sat() as i64 * 1000
}

fn bad() -> AppError {
    AppError::new(
        "wallet_accounts",
        "Select distinct Bitcoin accounts and a wallet name.",
    )
}
fn changed() -> AppError {
    AppError::new(
        "wallet_accounts_changed",
        "Reload the wallet and review the accounts again.",
    )
}
fn duplicate() -> AppError {
    AppError::new(
        "wallet_accounts_duplicate",
        "Two accounts cover the same Bitcoin scripts.",
    )
}
fn digest(data: &Value) -> String {
    Sha256::digest(data.to_string())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn label(value: &Value) -> Result<String> {
    let v = value.as_str().ok_or_else(bad)?;
    if v.chars().count() > 40
        || v.chars()
            .any(|c| !(c.is_alphanumeric() || " .,'’-_/()&".contains(c)))
    {
        return Err(bad());
    }
    let v = v.trim().to_owned();
    if v.is_empty() {
        return Err(bad());
    }
    Ok(v)
}
fn present(conn: &Connection) -> Result<bool> {
    optional::present(conn, BITCOIN_ACCOUNTS).map_err(|e| AppError::new(e.code, e.message))
}

struct Membership {
    group: String,
    label: String,
    binding: String,
    revision: String,
}

fn memberships(conn: &Connection, profile: &str) -> Result<BTreeMap<String, Membership>> {
    let mut statement = conn
        .prepare(
            "SELECT m.wallet_id,m.group_id,m.label,m.binding,m.revision
         FROM bitcoin_account_memberships m JOIN wallets w ON w.id=m.wallet_id
         AND w.profile_id=m.profile_id WHERE m.profile_id=?1 ORDER BY m.wallet_id",
        )
        .map_err(database_error)?;
    let rows = statement
        .query_map([profile], |row| {
            Ok((
                row.get(0)?,
                Membership {
                    group: row.get(1)?,
                    label: row.get(2)?,
                    binding: row.get(3)?,
                    revision: row.get(4)?,
                },
            ))
        })
        .map_err(database_error)?;
    rows.collect::<std::result::Result<_, _>>()
        .map_err(database_error)
}

// Keep the shared CLI, desktop and AI list free of keys, derivation paths,
// signing data and configuration. Old books retain exactly their old shape.
pub(crate) fn annotate(conn: &Connection, profile: &str, rows: &mut [Py]) -> Result<()> {
    if !present(conn)? {
        return Ok(());
    }
    let links = memberships(conn, profile)?;
    if links.is_empty() {
        return Ok(());
    }
    for row in rows {
        let Some(m) = get(row, "id").and_then(|v| links.get(&py_str(v))) else {
            continue;
        };
        if let Py::Dict(fields) = row {
            fields.push((
                kassiber_pyjson::Key::Str("wallet_group".into()),
                projection(&json!({"id":m.group,"label":m.label})),
            ));
        }
    }
    Ok(())
}

struct Account {
    id: String,
    name: String,
    config: Value,
    info: Option<identity::Identity>,
}
impl Account {
    fn summary(&self) -> Value {
        json!({"wallet":self.id,"name":self.name,"available":self.info.is_some()})
    }
}

struct Catalog {
    version: i64,
    activates_group_schema: bool,
    profile: String,
    workspace: String,
    network: String,
    instance: Option<String>,
    links: BTreeMap<String, Membership>,
    groups: BTreeMap<String, Vec<String>>,
    accounts: BTreeMap<String, Account>,
}
impl Catalog {
    fn load(conn: &Connection, all: bool) -> Result<Self> {
        let context = kassiber_setup::context::snapshot(conn)?;
        let profile = py_str(get(&context, "profile_id").ok_or_else(changed)?);
        let workspace = py_str(get(&context, "workspace_id").ok_or_else(changed)?);
        // The schema belongs to the project database, even if this book
        // has no memberships or its last group has already been dissolved.
        let activates_group_schema = !present(conn)?;
        let links = if activates_group_schema {
            BTreeMap::new()
        } else {
            memberships(conn, &profile)?
        };
        let version = conn
            .query_row(
                "SELECT journal_input_version FROM profiles WHERE id=? AND workspace_id=?",
                params![profile, workspace],
                |r| r.get(0),
            )
            .map_err(database_error)?;
        // The optional table may exist for a different book. A book with
        // no memberships has an empty list even before choosing a network.
        let (network, instance) = match network::binding(conn, &profile)? {
            None if !all && links.is_empty() => Default::default(),
            Some((network, instance))
                if matches!(
                    network.as_str(),
                    "main" | "regtest" | "signet" | "testnet4" | "test"
                ) && (network != "regtest"
                    || instance.as_deref().is_some_and(|id| !id.is_empty())) =>
            {
                (network, instance)
            }
            _ => return Err(unsupported()),
        };
        let mut groups = BTreeMap::<String, Vec<String>>::new();
        let mut accounts = BTreeMap::new();
        if all || !links.is_empty() {
            let from = if all {
                ""
            } else {
                " JOIN bitcoin_account_memberships m ON m.wallet_id=w.id AND m.profile_id=w.profile_id"
            };
            let mut statement = conn
                .prepare(&format!(
                    "SELECT w.id,w.label,w.kind,w.config_json FROM wallets w{from}
                 JOIN profiles p ON p.id=w.profile_id AND p.workspace_id=w.workspace_id
                 WHERE w.profile_id=?1 AND w.workspace_id=?2 ORDER BY w.id"
                ))
                .map_err(database_error)?;
            let mut rows = statement
                .query(params![profile, workspace])
                .map_err(database_error)?;
            while let Some(row) = rows.next().map_err(database_error)? {
                let id: String = row.get(0).map_err(database_error)?;
                let link = links.get(&id);
                let kind: String = row.get(2).map_err(database_error)?;
                let mut config = Value::Null;
                let mut info = None;
                if matches!(kind.as_str(), "descriptor" | "xpub") {
                    let raw: String = row.get(3).map_err(database_error)?;
                    if let Ok(c) =
                        checked_config(conn, &profile, &raw, &network, instance.as_deref())
                    {
                        info = identity::identify(&c, &network, instance.as_deref())
                            .ok()
                            .filter(|i| link.is_none_or(|m| m.binding == i.binding));
                        config = c;
                    }
                }
                if info.is_some() || link.is_some() {
                    let name = row.get(1).map_err(database_error)?;
                    accounts.insert(
                        id.clone(),
                        Account {
                            id,
                            name,
                            config,
                            info,
                        },
                    );
                }
            }
        }
        for (id, m) in &links {
            if !accounts.contains_key(id)
                || m.group.is_empty()
                || m.revision.is_empty()
                || label(&json!(m.label)).as_ref().ok() != Some(&m.label)
            {
                return Err(changed());
            }
            let entries = groups.entry(m.group.clone()).or_default();
            if entries.len() >= 256 {
                return Err(changed());
            }
            entries.push(id.clone());
        }
        Ok(Self {
            version,
            activates_group_schema,
            profile,
            workspace,
            network,
            instance,
            links,
            accounts,
            groups,
        })
    }

    fn members(&self, group: &str) -> Result<Vec<&Account>> {
        let mut items = Vec::new();
        let mut identity = None;
        for id in self.groups.get(group).ok_or_else(changed)? {
            let m = &self.links[id];
            if identity
                .replace((&m.revision, &m.label))
                .is_some_and(|p| p != (&m.revision, &m.label))
            {
                return Err(changed());
            }
            items.push(self.accounts.get(id).ok_or_else(changed)?);
        }
        if items.is_empty() {
            return Err(changed());
        }
        items.sort_by_key(|a| a.name.to_lowercase());
        Ok(items)
    }

    // Bind the exact set presented by the editor, including which wallets
    // were free to join. A sync that changes journal inputs also invalidates the edit.
    fn revision(&self, group: Option<&str>) -> String {
        let rows: Vec<_> = self
            .accounts
            .values()
            .map(|a| {
                json!([
                    a.id,
                    a.name,
                    a.info.as_ref().map(|i| &i.binding),
                    self.links
                        .get(&a.id)
                        .map(|m| (&m.group, &m.label, &m.revision))
                ])
            })
            .collect();
        digest(&json!([
            self.workspace,
            self.profile,
            self.network,
            self.instance,
            group,
            self.version,
            self.activates_group_schema,
            rows
        ]))
    }

    fn options(&self, group: Option<&str>) -> Result<Value> {
        let mut options = Vec::new();
        let mut label = "";
        if let Some(id) = group {
            for member in self.members(id)? {
                label = &self.links[&member.id].label;
                let mut entry = member.summary();
                entry["selected"] = json!(true);
                options.push(entry);
            }
        }
        let mut free: Vec<_> = self
            .accounts
            .values()
            .filter(|row| !self.links.contains_key(&row.id))
            .collect();
        free.sort_by_key(|a| a.name.to_lowercase());
        options.extend(free.into_iter().map(Account::summary));
        Ok(json!({"group": group, "label":label, "accounts":options,
            "activates_group_schema":self.activates_group_schema,
            "input_version": self.version, "revision":self.revision(group)}))
    }

    fn validate(&self, args: &Value) -> Result<Option<&Membership>> {
        let group = group_id(args)?;
        if args["expected_input_version"] != self.version
            || args["revision"] != self.revision(group)
        {
            return Err(changed());
        }
        match group {
            None => Ok(None),
            Some(id) => Ok(Some(&self.links[&self.members(id)?[0].id])),
        }
    }

    fn save(&self, conn: &WriteLock<'_>, args: &Value) -> Result<Value> {
        let old = self.validate(args)?;
        let label = label(&args["label"])?;
        let members = args["members"]
            .as_array()
            .ok_or_else(bad)?
            .iter()
            .map(|v| v.as_str().ok_or_else(bad))
            .collect::<Result<Vec<_>>>()?;
        if !(2..=256).contains(&members.len()) {
            return Err(bad());
        }
        let mut unique = BTreeSet::new();
        let mut scripts = BTreeSet::new();
        for id in &members {
            let policy = self
                .accounts
                .get(*id)
                .and_then(|a| a.info.as_ref())
                .ok_or_else(changed)?;
            if !unique.insert(*id)
                || self
                    .links
                    .get(*id)
                    .is_some_and(|m| Some(&m.group) != old.map(|o| &o.group))
            {
                return Err(bad());
            }
            if !scripts.insert(&policy.scripts) {
                return Err(duplicate());
            }
        }
        if self.links.values().any(|m| {
            old.is_none_or(|o| o.group != m.group) && m.label.to_lowercase() == label.to_lowercase()
        }) {
            return Err(bad());
        }
        optional::ensure(conn, BITCOIN_ACCOUNTS).map_err(|e| AppError::new(e.code, e.message))?;
        let group = if let Some(m) = old {
            self.remove(conn, m)?;
            m.group.clone()
        } else {
            uuid(conn)?
        };
        let revision = uuid(conn)?;
        for id in members {
            let policy = self.accounts[id].info.as_ref().ok_or_else(changed)?;
            conn.execute("INSERT INTO bitcoin_account_memberships(wallet_id,profile_id,group_id,label,binding,revision)
                VALUES(?,?,?,?,?,?)", params![id,self.profile,group,label,policy.binding,revision]).map_err(database_error)?;
        }
        Ok(json!({"group":group}))
    }

    fn remove(&self, conn: &WriteLock<'_>, m: &Membership) -> Result<()> {
        let count = conn.execute("DELETE FROM bitcoin_account_memberships WHERE profile_id=? AND group_id=? AND revision=?",
            params![self.profile,m.group,m.revision]).map_err(database_error)?;
        if count != self.members(&m.group)?.len() {
            return Err(changed());
        }
        Ok(())
    }
}

fn fields(args: &Value, allowed: &[&str]) -> Result<()> {
    let map = args.as_object().ok_or_else(bad)?;
    if map.keys().any(|k| !allowed.contains(&k.as_str())) {
        return Err(bad());
    }
    Ok(())
}

fn group_id(args: &Value) -> Result<Option<&str>> {
    args.get("group")
        .map(|v| v.as_str().filter(|id| !id.is_empty()).ok_or_else(bad))
        .transpose()
}

pub const KINDS: &[&str] = &[
    "ui.wallets.groups.activity",
    "ui.wallets.groups.list",
    "ui.wallets.groups.options",
    "ui.wallets.groups.save",
    "ui.wallets.groups.dissolve",
];

/// The same narrow, local response is used by the desktop and agent tools.
pub fn execute(conn: &Connection, kind: &str, args: &Py, backends: &Config) -> Result<Py> {
    let args = kassiber_custody::codec::to_json(args);
    let action = kind.strip_prefix("ui.wallets.groups.").ok_or_else(bad)?;
    dispatch(conn, action, &args, backends).map(|result| projection(&result))
}

fn dispatch(conn: &Connection, action: &str, args: &Value, backends: &Config) -> Result<Value> {
    let allowed: &[&str] = match action {
        "list" => &[],
        "activity" => &["group", "page", "version"],
        "options" => &["group"],
        "save" => &[
            "group",
            "revision",
            "expected_input_version",
            "label",
            "members",
        ],
        "dissolve" => &["group", "revision", "expected_input_version"],
        _ => return Err(bad()),
    };
    fields(args, allowed)?;
    if matches!(action, "save" | "dissolve") {
        let tx = WriteLock::begin(conn, "account_groups").map_err(database_error)?;
        let catalog = Catalog::load(&tx, true)?;
        let result = if action == "save" {
            catalog.save(&tx, args)?
        } else {
            let old = catalog.validate(args)?.ok_or_else(changed)?;
            catalog.remove(&tx, old)?;
            json!({"dissolved":true})
        };
        tx.commit().map_err(database_error)?;
        return Ok(result);
    }
    kassiber_setup::networks::read_snapshot(conn, || {
        if action == "activity" {
            activity::page(conn, &Catalog::load(conn, false)?, &args)
        } else if action == "list" {
            if !present(conn)? {
                return Ok(json!({"groups":[]}));
            }
            balance::groups(conn, &Catalog::load(conn, false)?, backends)
        } else {
            Catalog::load(conn, true)?.options(group_id(args)?)
        }
    })
}
