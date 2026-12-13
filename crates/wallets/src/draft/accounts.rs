//! Explicit, book-local grouping of Bitcoin accounts. The group is never a
//! wallet ID, a sync target, a spending policy or an accounting relationship.
use super::*;
use crate::lifecycle::{projection, uuid};
use kassiber_pyjson::Value as Py;
use kassiber_setup::backends::Config;
use kassiber_store::optional::{self, BITCOIN_ACCOUNTS};
use std::collections::{BTreeMap, BTreeSet};

mod activity;
mod balance;
mod identity;
#[cfg(test)]
mod tests;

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
    let v = signers::name(value).map_err(|_| bad())?;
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

fn memberships(
    conn: &Connection,
    profile: &str,
    group: Option<&str>,
) -> Result<BTreeMap<String, Membership>> {
    if !present(conn)? {
        return Ok(BTreeMap::new());
    }
    let mut statement = conn.prepare(
        "SELECT m.wallet_id,m.group_id,m.label,m.binding,m.revision
         FROM bitcoin_account_memberships m JOIN wallets w ON w.id=m.wallet_id
         AND w.profile_id=m.profile_id WHERE m.profile_id=?1 AND (?2 IS NULL OR m.group_id=?2) ORDER BY m.wallet_id"
    ).map_err(database_error)?;
    let rows = statement
        .query_map(params![profile, group], |row| {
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
    let links = memberships(conn, profile, None)?;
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
        let mut item = json!({"wallet":self.id,"name":self.name,"available":self.info.is_some()});
        if let Some(i) = &self.info {
            item["script"] = json!(i.kind);
            item["index"] = json!(i.index);
            item["path"] = json!(i.path);
            item["required"] = json!(i.required);
            item["total"] = json!(i.total);
        }
        item
    }
}
#[derive(Copy, Clone)]
enum Selection<'a> {
    Editor,
    Linked,
    Activity(&'a str),
}

struct Catalog {
    profile: String,
    workspace: String,
    network: String,
    instance: Option<String>,
    links: BTreeMap<String, Membership>,
    groups: BTreeMap<String, Vec<String>>,
    accounts: BTreeMap<String, Account>,
}
impl Catalog {
    fn load(conn: &Connection, selection: Selection<'_>) -> Result<Self> {
        let context = kassiber_setup::context::snapshot(conn)?;
        let profile = py_str(get(&context, "profile_id").ok_or_else(changed)?);
        let workspace = py_str(get(&context, "workspace_id").ok_or_else(changed)?);
        let all = matches!(selection, Selection::Editor);
        let selected = if let Selection::Activity(group) = selection {
            Some(group)
        } else {
            None
        };
        let links = memberships(conn, &profile, selected)?;
        // The optional table may exist for a different book. A book with
        // no memberships has an empty list even before choosing a network.
        let (network, instance) = match network::binding(conn, &profile)? {
            None if matches!(selection, Selection::Linked) && links.is_empty() => {
                Default::default()
            }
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
                " JOIN bitcoin_account_memberships m ON m.wallet_id=w.id AND m.profile_id=w.profile_id AND (?3 IS NULL OR m.group_id=?3)"
            };
            let mut statement = conn
                .prepare(&format!(
                    "SELECT w.id,w.label,w.kind,w.config_json FROM wallets w{from}
                 JOIN profiles p ON p.id=w.profile_id AND p.workspace_id=w.workspace_id
                 WHERE w.profile_id=?1 AND w.workspace_id=?2 ORDER BY w.id"
                ))
                .map_err(database_error)?;
            let mut rows = if all {
                statement.query(params![profile, workspace])
            } else {
                statement.query(params![profile, workspace, selected])
            }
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
        items.sort_by_key(|a| {
            (
                a.info.as_ref().and_then(|i| i.index).unwrap_or(u32::MAX),
                a.name.to_lowercase(),
            )
        });
        Ok(items)
    }

    // Bind the exact set presented by the editor, including which wallets
    // were free to join. Sync progress and signer names are independent.
    fn revision(&self, anchor: &str, skip: Option<&str>) -> String {
        let rows: Vec<_> = self
            .accounts
            .values()
            .filter(|a| Some(a.id.as_str()) != skip)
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
            anchor,
            rows
        ]))
    }

    fn options(&self, anchor: &str) -> Result<Value> {
        let a = self.accounts.get(anchor).ok_or_else(bad)?;
        let group = self.links.get(anchor);
        let members = match group {
            Some(m) => self.members(&m.group)?,
            None => vec![a],
        };
        let mut options = Vec::new();
        for row in &members {
            let mut entry = row.summary();
            entry["selected"] = json!(true);
            options.push(entry);
        }
        let mut free: Vec<_> = self
            .accounts
            .values()
            .filter(|row| row.id != anchor && !self.links.contains_key(&row.id))
            .collect();
        free.sort_by_key(|a| a.name.to_lowercase());
        options.extend(free.into_iter().map(Account::summary));
        let next = a.info.as_ref().and_then(|policy| {
            if policy.index.is_none() || !matches!(policy.kind, "wpkh" | "wsh") {
                return None;
            }
            members
                .iter()
                .filter_map(|row| row.info.as_ref())
                .filter(|item| item.kind == policy.kind)
                .filter_map(|item| item.index)
                .max()
                .and_then(|n| n.checked_add(1))
                .filter(|n| *n < (1 << 31))
        });
        Ok(
            json!({"wallet":anchor,"group":group.map(|m| &m.group),"label":group.map_or(&a.name, |m| &m.label),
            "network":self.network,"next_index":next,"accounts":options,"revision":self.revision(anchor,None)}),
        )
    }

    fn validate<'a>(&'a self, args: &Value, skip: Option<&str>) -> Result<Option<&'a Membership>> {
        let anchor = args["wallet"].as_str().ok_or_else(bad)?;
        if Some(anchor) == skip
            || !self.accounts.contains_key(anchor)
            || args["revision"] != self.revision(anchor, skip)
        {
            return Err(changed());
        }
        let link = self.links.get(anchor);
        if let Some(m) = link {
            self.members(&m.group)?;
        }
        Ok(link)
    }

    fn save(&self, conn: &Connection, args: &Value, created: Option<&str>) -> Result<Value> {
        let old = self.validate(args, created)?;
        let label = label(&args["label"])?;
        let anchor = args["wallet"].as_str().ok_or_else(bad)?;
        let members = if let Some(id) = created {
            let mut ids = match old {
                Some(m) => self
                    .members(&m.group)?
                    .into_iter()
                    .map(|a| a.id.as_str())
                    .collect(),
                None => vec![anchor],
            };
            ids.push(id);
            ids
        } else {
            args["members"]
                .as_array()
                .ok_or_else(bad)?
                .iter()
                .map(|v| v.as_str().ok_or_else(bad))
                .collect::<Result<Vec<_>>>()?
        };
        if !(2..=256).contains(&members.len()) || (old.is_none() && !members.contains(&anchor)) {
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
        Ok(json!({"group":group,"wallet":created.unwrap_or(anchor)}))
    }

    fn remove(&self, conn: &Connection, m: &Membership) -> Result<()> {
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

pub(super) fn attach_created(conn: &Connection, args: &Value, new_id: &str) -> Result<Value> {
    fields(args, &["wallet", "revision", "label"])?;
    if conn.is_autocommit() {
        return Err(changed());
    }
    Catalog::load(conn, Selection::Editor)?.save(conn, args, Some(new_id))
}

pub(super) fn dispatch(conn: &Connection, args: &Value, backends: &Config) -> Result<Value> {
    let action = args["action"].as_str().ok_or_else(bad)?;
    let allowed: &[&str] = match action {
        "group_list" => &["action"],
        "group_options" => &["action", "wallet"],
        "group_save" => &["action", "wallet", "revision", "label", "members"],
        "group_dissolve" => &["action", "wallet", "revision"],
        "group_activity" => &["action", "group", "page", "version"],
        _ => return Err(bad()),
    };
    fields(args, allowed)?;
    if matches!(action, "group_save" | "group_dissolve") {
        let tx = kassiber_store::write_transaction(conn).map_err(database_error)?;
        let catalog = Catalog::load(&tx, Selection::Editor)?;
        let result = if action == "group_save" {
            catalog.save(&tx, args, None)?
        } else {
            let old = catalog.validate(args, None)?.ok_or_else(changed)?;
            catalog.remove(&tx, old)?;
            json!({"dissolved":true,"wallet":args["wallet"]})
        };
        tx.commit().map_err(database_error)?;
        return Ok(result);
    }
    kassiber_setup::networks::read_snapshot(conn, || {
        if action == "group_list" && !present(conn)? {
            return Ok(json!({"groups":[]}));
        }
        let selection = match action {
            "group_options" => Selection::Editor,
            "group_activity" => Selection::Activity(args["group"].as_str().ok_or_else(bad)?),
            _ => Selection::Linked,
        };
        let catalog = Catalog::load(conn, selection)?;
        match action {
            "group_list" => balance::groups(conn, &catalog, backends),
            "group_activity" => activity::page(conn, &catalog, args),
            _ => catalog.options(args["wallet"].as_str().ok_or_else(bad)?),
        }
    })
}
