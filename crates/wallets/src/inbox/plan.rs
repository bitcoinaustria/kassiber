//! Decides where each file goes and what it still adds. Each accepted file is
//! imported on the private copy before the next one is looked at, so later
//! files are compared with the book as it will be. What Kassiber cannot know
//! becomes a [`Decision`] and leaves the copy untouched.
use super::super::{
    self as import, database_error, normalize, string, tax_platform::Target, Connection, Record,
};
use super::batch::Choice;
use super::claims::Claims;
use super::step::{provider, Destination, Step, REDIRECTED};
use super::{assets::Scope, issues, target, Format, Reading, SelectedFile};
use kassiber_custody::codec::to_json;
use kassiber_envelope::{get, AppError};
use kassiber_store::rusqlite::OptionalExtension;
use kassiber_store::WriteLock;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// One file the user has to decide about.
pub(super) struct Decision {
    need: &'static str,
    reason: &'static str,
    row: Option<usize>,
    wallets: Vec<String>,
    files: BTreeSet<usize>,
}

impl Decision {
    fn new(need: &'static str, reason: &'static str) -> Self {
        Self {
            need,
            reason,
            row: None,
            wallets: vec![],
            files: BTreeSet::new(),
        }
    }

    fn wallets(mut self, wallets: impl IntoIterator<Item = String>) -> Self {
        self.wallets.extend(wallets);
        self
    }

    fn files(mut self, files: impl IntoIterator<Item = usize>) -> Self {
        self.files.extend(files);
        self
    }

    fn refused(error: &AppError) -> Self {
        let (need, reason) = issues::need(error);
        let row = issues::named(&error.message).filter(|_| need == "rows");
        Self {
            row,
            ..Self::new(need, reason)
        }
    }

    pub(super) fn json(&self, index: usize) -> Value {
        let mut item = json!({
            "index": index,
            "need": self.need,
            "detail": issues::detail(self.row, self.reason),
        });
        if !self.wallets.is_empty() {
            item["wallets"] = json!(self.wallets);
        }
        if !self.files.is_empty() {
            item["files"] = json!(self.files);
        }
        item
    }
}

/// Why a file is not in the plan: the user decides, or the whole plan fails.
enum Hold {
    Ask(Decision),
    Fail(AppError),
}
impl From<Decision> for Hold {
    fn from(decision: Decision) -> Self {
        Self::Ask(decision)
    }
}
impl From<AppError> for Hold {
    fn from(error: AppError) -> Self {
        Self::Fail(error)
    }
}

/// The rows an import may store, with their position among the read rows.
fn normalized(reading: &Reading) -> Result<Vec<(usize, Record)>, AppError> {
    reading
        .rows
        .iter()
        .enumerate()
        .filter(|(_, row)| Reading::is_bookable(row))
        .map(|(at, row)| Ok((at, normalize(row)?)))
        .collect()
}

/// Files another file of the selection already covers completely.
fn covered_by(row: &Value, index: usize, planned: &BTreeSet<usize>) -> Option<BTreeSet<usize>> {
    let single = row["suggested_source"].as_u64().map(|n| vec![n]);
    let sources = single.or_else(|| {
        row["suggested_sources"]
            .as_array()
            .map(|items| items.iter().filter_map(Value::as_u64).collect())
    })?;
    let sources: BTreeSet<usize> = sources.into_iter().map(|n| n as usize).collect();
    (!sources.contains(&index) && sources.is_subset(planned)).then_some(sources)
}

/// What a file that has no batch import still needs, by its preview row.
fn own_review(row: &Value) -> Option<Decision> {
    if row["status"] != "needs_input" {
        return None;
    }
    let mut decision = match row["reason"].as_str()? {
        "map_columns" => Decision::new("columns", "map_columns"),
        "ambiguous" => Decision::new("columns", "ambiguous"),
        "review_rows" => match row["detail"]["reason"].as_str() {
            Some("other_account") => Decision::new("review", "several_accounts"),
            Some("companion") => Decision::new("review", "companion"),
            Some("limit") => Decision::new("review", "limit"),
            Some("nothing_to_import" | "empty") => Decision::new("review", "nothing_to_import"),
            Some(reason) => Decision::new("rows", issues::known(reason)),
            None => Decision::new("rows", "quotes"),
        },
        reason => Decision::new("review", issues::known(reason)),
    };
    decision.row = row["detail"]["row"].as_u64().map(|n| n as usize);
    Some(decision)
}

/// Whether a Bisq export is the trade history rather than its companion.
fn bisq_trades(file: &SelectedFile) -> Result<bool, AppError> {
    let text = file.text()?.to_lowercase();
    let heading = text.lines().next().unwrap_or_default();
    Ok(["buyer deposit", "käufer-kaution"]
        .iter()
        .any(|name| heading.contains(name)))
}

struct Planner<'a> {
    conn: &'a WriteLock<'a>,
    profile: &'a str,
    workspace: &'a str,
    choices: &'a BTreeMap<usize, Choice>,
    claims: Claims,
    /// Wallets of this plan: label and id on the private copy.
    created: BTreeMap<String, String>,
    /// The file behind each import run of this plan.
    batches: BTreeMap<String, usize>,
    steps: Vec<Step>,
    items: Vec<Value>,
    decisions: BTreeMap<usize, Decision>,
}

/// One export read under the scope of the wallet it goes to.
struct Read {
    reading: Reading,
    records: Vec<(usize, Record)>,
    found: target::Evidence,
}

impl Planner<'_> {
    fn is_new(&self, wallet: &str) -> bool {
        self.created.values().any(|id| id == wallet)
    }

    fn known(&self, wallets: impl IntoIterator<Item = String>) -> Vec<String> {
        wallets.into_iter().filter(|id| !self.is_new(id)).collect()
    }

    /// The files of this plan that fill a wallet of this plan.
    fn sources(&self, wallets: &BTreeSet<String>) -> BTreeSet<usize> {
        self.steps
            .iter()
            .filter(|step| match &step.destination {
                Destination::New(label) => self
                    .created
                    .get(label)
                    .is_some_and(|id| wallets.contains(id)),
                Destination::Existing(id) => wallets.contains(id),
                Destination::Book => false,
            })
            .map(|step| step.index)
            .collect()
    }

    fn read(&self, file: &SelectedFile, digest: &str, scope: Scope) -> Result<Read, Hold> {
        let target = Target { scope, wallet: "" };
        let asks = |error: AppError| Hold::Ask(Decision::refused(&error));
        let reading = file.read(Some(target)).map_err(asks)?;
        let records = normalized(&reading).map_err(asks)?;
        let found = target::evidence(self.conn, self.profile, file.format, digest, &records)?;
        Ok(Read {
            reading,
            records,
            found,
        })
    }

    /// Wallets of this provider the export may go to, when none of its
    /// records is in the book: fed by the same kind of export, or of the
    /// provider's own kind.
    fn candidates(
        &self,
        file: &SelectedFile,
        records: &[(usize, Record)],
    ) -> Result<Vec<String>, AppError> {
        let (_, kind) = provider(file.format);
        let mut found = Vec::new();
        for wallet in wallets(self.conn, self.profile)? {
            let fits = wallet.formats.contains(file.format.name())
                || wallet.kind == kind
                    && kind != "custom"
                    // Bull Bitcoin's orders and wallet history, and Binance's
                    // two exports, do not share a wallet by kind alone.
                    && (wallet.formats.is_empty()
                        || !matches!(kind, "bullbitcoin" | "binance"));
            if fits && !target::another_account(self.conn, &wallet.id, file.format, records)? {
                found.push(wallet.id);
            }
        }
        Ok(found)
    }

    /// A free name for a new wallet. An explicit name can join a wallet this
    /// plan already creates for the same provider.
    fn label(&self, file: &SelectedFile, choice: &Choice) -> Result<String, AppError> {
        let (name, _) = provider(file.format);
        let name = choice.label.as_deref().unwrap_or(name);
        if choice.label.is_some() {
            let shared = self.steps.iter().find_map(|step| match &step.destination {
                Destination::New(label)
                    if label.to_lowercase() == name.to_lowercase()
                        && provider(step.file.format) == provider(file.format) =>
                {
                    Some(label.clone())
                }
                _ => None,
            });
            if let Some(label) = shared {
                return Ok(label);
            }
        }
        let taken: BTreeSet<String> = self
            .conn
            .prepare("SELECT lower(label) FROM wallets WHERE profile_id=?")
            .and_then(|mut statement| statement.query_map([self.profile], |r| r.get(0))?.collect())
            .map_err(database_error)?;
        let free = |label: &String| !taken.contains(&label.to_lowercase());
        Ok(std::iter::once(name.to_owned())
            .chain((2..).map(|n| format!("{name} {n}")))
            .find(free)
            .expect("a free name"))
    }

    fn existing(&self, id: &str) -> Destination {
        match self.created.iter().find(|(_, created)| *created == id) {
            Some((label, _)) => Destination::New(label.clone()),
            None => Destination::Existing(id.to_owned()),
        }
    }

    fn destination(
        &self,
        file: &SelectedFile,
        records: &[(usize, Record)],
        found: &target::Evidence,
        choice: &Choice,
    ) -> Result<(Destination, &'static str), Hold> {
        let open = wallets(self.conn, self.profile)?;
        let usable = |id: &String| open.iter().any(|wallet| wallet.id == *id);
        match choice.wallet.as_deref() {
            Some("new") => return Ok((Destination::New(self.label(file, choice)?), "chosen")),
            Some(id) if self.is_new(id) || !usable(&id.to_owned()) => {
                return Err(Decision::new("wallet", "unknown_wallet").into())
            }
            Some(id) => return Ok((Destination::Existing(id.to_owned()), "chosen")),
            None => {}
        }
        if found.incomplete {
            return Err(Decision::new("wallet", "limit")
                .wallets(self.known(self.candidates(file, records)?))
                .into());
        }
        let mut holding = found.wallets.clone();
        if holding.is_empty() {
            for conflict in &found.conflicts {
                holding.extend(conflict.wallets.iter().cloned());
            }
        }
        if !holding.is_empty() {
            let several = holding.len() > 1;
            let files = self.sources(&holding);
            let (open, archived): (Vec<_>, Vec<_>) = holding.into_iter().partition(usable);
            return match open.as_slice() {
                [id] if !several => {
                    let destination = self.existing(id);
                    let how = match destination {
                        Destination::New(_) => "new",
                        _ => "matched",
                    };
                    Ok((destination, how))
                }
                [] if !archived.is_empty() => Err(Decision::new("wallet", "archived")
                    .wallets(self.known(self.candidates(file, records)?))
                    .into()),
                _ => Err(Decision::new("wallet", "several")
                    .wallets(self.known(open))
                    .files(files)
                    .into()),
            };
        }
        let mut fitting = self.candidates(file, records)?;
        // A name of its own asks for a wallet of its own, where no wallet of
        // the book fits.
        if choice.label.is_some() && fitting.iter().all(|id| self.is_new(id)) {
            fitting.clear();
        }
        match fitting.as_slice() {
            [] => Ok((Destination::New(self.label(file, choice)?), "new")),
            [id] => {
                let destination = self.existing(id);
                let how = match destination {
                    Destination::New(_) => "new",
                    _ => "suggested",
                };
                Ok((destination, how))
            }
            _ => Err(Decision::new("wallet", "several")
                .wallets(self.known(fitting))
                .into()),
        }
    }

    fn wallet_id(&self, destination: &Destination) -> Option<String> {
        match destination {
            Destination::Existing(id) => Some(id.clone()),
            Destination::New(label) => self.created.get(label).cloned(),
            Destination::Book => None,
        }
    }

    /// Checks one file against the book and the files before it, and runs its
    /// import on the private copy.
    fn plan(&mut self, index: usize, mut file: SelectedFile, digest: &str) -> Result<(), Hold> {
        let choice = self.choices.get(&index).cloned().unwrap_or_default();
        if file.format.evidence() {
            return self.plan_evidence(index, file, digest, &choice);
        }
        let own = if file.crypto {
            Scope::Crypto
        } else {
            Scope::Bitcoin
        };
        let mut read = self.read(&file, digest, own)?;
        let (destination, how) = self.destination(&file, &read.records, &read.found, &choice)?;
        // A wallet that keeps only bitcoin takes the bitcoin of the export.
        if let Destination::Existing(id) = &destination {
            let scope = Scope::of_wallet(self.conn, id)?;
            if scope != own && file.format.scoped() {
                read = self.read(&file, digest, scope).map_err(|hold| match hold {
                    Hold::Ask(_) if scope == Scope::Bitcoin => {
                        Decision::new("wallet", "asset_scope").into()
                    }
                    hold => hold,
                })?;
            }
            if read.records.is_empty() {
                return Err(Decision::new("wallet", "asset_scope").into());
            }
        }
        let decided = choice.overlap == Some(true);
        let wallet = self.wallet_id(&destination).unwrap_or_default();
        let ask = |reason, wallets: Vec<String>, files: BTreeSet<usize>| -> Hold {
            Decision::new("overlap", reason)
                .wallets(wallets)
                .files(files)
                .into()
        };
        let mut links = BTreeSet::new();
        for conflict in &read.found.conflicts {
            let here = conflict.wallets.is_empty() || conflict.wallets.contains(&wallet);
            // What the user excluded in one wallet does not come back in
            // another without a word.
            let excluded = conflict.reason == "excluded";
            if !here && !excluded {
                continue;
            }
            if !decided {
                let holders: BTreeSet<_> = if conflict.wallets.is_empty() {
                    [wallet.clone()].into()
                } else {
                    conflict.wallets.clone()
                };
                let files = self.sources(&holders);
                return Err(ask(conflict.reason, self.known(holders), files));
            }
            if conflict.same_coins || !here {
                file.repeats.insert(conflict.at);
            }
        }
        if !wallet.is_empty() {
            let moved = target::redated(self.conn, &wallet, file.format, &read.records)?;
            if !moved.is_empty() && !decided {
                let files = self.sources(&[wallet.clone()].into());
                return Err(ask("dates", self.known([wallet]), files));
            }
            file.repeats.extend(moved);
        }
        let repeats = self.claims.repeats(
            &wallet,
            file.format,
            &read.reading.rows,
            &read.records,
            decided,
        );
        if !repeats.undecided.is_empty() {
            return Err(ask(
                "partly_booked",
                self.known(repeats.undecided),
                repeats.files,
            ));
        }
        if repeats.rows.len() == read.records.len() && !decided {
            return Err(ask("covered", self.known(repeats.holders), repeats.files));
        }
        links.extend(repeats.files);
        file.repeats.extend(repeats.rows);
        let save_sync_path = matches!(destination, Destination::New(_))
            && file.native
            && file.repeats.is_empty()
            && !decided
            && super::repeatable(file.directly_selected, &file.bytes)
            && file.format != Format::Wasabi;
        let step = Step {
            index,
            companion: None,
            destination,
            how,
            timezone: None,
            decided,
            enrich: false,
            left_out: read.reading.left_out,
            save_sync_path,
            links,
            file,
        };
        self.accept(step, &read.records)
    }

    /// Bull Bitcoin, Coinfinity, Pocket and Binance's supplemental export
    /// prove prices and orders. Rows that match a transaction of the book
    /// complete it; only the others are kept, held for review.
    fn plan_evidence(
        &mut self,
        index: usize,
        file: SelectedFile,
        digest: &str,
        choice: &Choice,
    ) -> Result<(), Hold> {
        let asks = |error: AppError| Hold::Ask(Decision::refused(&error));
        let scope = if file.crypto {
            Scope::Crypto
        } else {
            Scope::Bitcoin
        };
        let target = Target { scope, wallet: "" };
        let mut reading = file.read(Some(target)).map_err(asks)?;
        let records = normalized(&reading).map_err(asks)?;
        let mut links = BTreeSet::new();
        let mut matched = 0;
        for (_, record) in &records {
            let (stored, status) =
                import::exchange::find_profile(self.conn, self.profile, record, None)
                    .map_err(asks)?;
            matched += usize::from(status == "matched");
            if let Some(stored) = stored {
                links.extend(self.file_of(&string(&stored, "id"))?);
            }
        }
        let (destination, how) = if matched == records.len() && choice.wallet.is_none() {
            (Destination::Book, "matched")
        } else {
            let found = target::Evidence {
                wallets: target::same_bytes(self.conn, self.profile, file.format, digest)?,
                ..Default::default()
            };
            self.destination(&file, &records, &found, choice)?
        };
        if let Destination::Existing(id) = &destination {
            let kept = Scope::of_wallet(self.conn, id)?;
            if kept != scope {
                let target = Target {
                    scope: kept,
                    wallet: "",
                };
                reading = file
                    .read(Some(target))
                    .map_err(|_| Decision::new("wallet", "asset_scope"))?;
            }
        }
        let step = Step {
            index,
            companion: None,
            destination,
            how,
            timezone: None,
            decided: choice.overlap == Some(true),
            enrich: matched > 0,
            left_out: reading.left_out,
            save_sync_path: false,
            links,
            file,
        };
        self.accept(step, &[])
    }

    /// Bisq's trade history with its transactions export.
    fn plan_bisq(&mut self, files: Vec<(usize, SelectedFile)>) -> Result<(), AppError> {
        let indices: BTreeSet<usize> = files.iter().map(|(index, _)| *index).collect();
        let (mut trades, mut others) = (Vec::new(), Vec::new());
        for (index, file) in files {
            if bisq_trades(&file)? {
                trades.push((index, file));
            } else {
                others.push((index, file));
            }
        }
        let ask = |planner: &mut Self, need, reason| {
            for &index in &indices {
                let decision = Decision::new(need, reason).files(indices.clone());
                planner.decisions.insert(index, decision);
            }
        };
        let (Some((index, mut file)), None, Some((companion, other)), None) =
            (trades.pop(), trades.pop(), others.pop(), others.pop())
        else {
            ask(self, "review", "companion");
            return Ok(());
        };
        let mut choice = self.choices.get(&index).cloned().unwrap_or_default();
        let second = self.choices.get(&companion).cloned().unwrap_or_default();
        choice.timezone = choice.timezone.or(second.timezone);
        choice.wallet = choice.wallet.or(second.wallet);
        choice.label = choice.label.or(second.label);
        if choice.timezone.is_none() {
            ask(self, "timezone", "choose_timezone");
            return Ok(());
        }
        // The escrow is dated by the on-chain rows the book has.
        let links = self.claims.files_named_in(other.text()?);
        file.companion = Some(other.text()?.to_owned());
        let planned = (|| {
            let (destination, how) =
                self.destination(&file, &[], &target::Evidence::default(), &choice)?;
            let step = Step {
                index,
                companion: Some(companion),
                destination,
                how,
                timezone: choice.timezone,
                decided: choice.overlap == Some(true),
                enrich: false,
                left_out: BTreeMap::new(),
                save_sync_path: false,
                links,
                file,
            };
            self.accept(step, &[])
        })();
        match planned {
            Ok(()) => Ok(()),
            Err(Hold::Fail(error)) => Err(error),
            Err(Hold::Ask(decision)) => {
                let decision = if decision.reason == "date" && decision.row.is_none() {
                    Decision::new("timezone", "other_timezone")
                } else {
                    decision
                };
                ask(self, decision.need, decision.reason);
                for index in &indices {
                    if let Some(stored) = self.decisions.get_mut(index) {
                        stored.wallets.clone_from(&decision.wallets);
                    }
                }
                Ok(())
            }
        }
    }

    /// The file of this plan that brought a transaction, if one did.
    fn file_of(&self, transaction: &str) -> Result<Option<usize>, AppError> {
        let batch: Option<String> = self
            .conn
            .query_row(
                "SELECT batch_id FROM import_batch_transactions WHERE transaction_id=? LIMIT 1",
                [transaction],
                |r| r.get(0),
            )
            .optional()
            .map_err(database_error)?;
        Ok(batch.and_then(|batch| self.batches.get(&batch).copied()))
    }

    /// Runs a step on the private copy; a refused one leaves no trace there.
    fn accept(&mut self, mut step: Step, records: &[(usize, Record)]) -> Result<(), Hold> {
        let mut redirected = false;
        let effect = loop {
            let mut created = self.created.clone();
            let trial = WriteLock::begin(self.conn, "inbox_file").map_err(database_error)?;
            match step.run(&trial, (self.workspace, self.profile), &mut created) {
                Ok(effect) => {
                    trial.commit().map_err(database_error)?;
                    self.created = created;
                    break effect;
                }
                Err(error) => {
                    trial.rollback().map_err(database_error)?;
                    // The account's rows live in another wallet: they go
                    // there, whichever wallet was named.
                    let holder = (error.code == REDIRECTED && !redirected)
                        .then(|| error.details.as_ref().and_then(|d| get(d, "wallet_id")))
                        .flatten()
                        .map(to_json);
                    if let Some(Value::String(id)) = holder {
                        redirected = true;
                        step.destination = self.existing(&id);
                        step.how = "matched";
                        step.save_sync_path = false;
                        continue;
                    }
                    let mut decision = Decision::refused(&error);
                    if step.decided && decision.need == "overlap" {
                        decision = Decision::new("review", "conflict");
                    }
                    let wallet = self.wallet_id(&step.destination);
                    let files = self.sources(&wallet.iter().cloned().collect());
                    if decision.need == "wallet" {
                        let fitting = self.candidates(&step.file, records)?;
                        decision = decision.wallets(self.known(fitting));
                    } else {
                        decision = decision.wallets(self.known(wallet));
                    }
                    return Err(decision.files(files).into());
                }
            }
        };
        if let Some(wallet) = &effect.wallet {
            self.claims.extend(
                wallet,
                step.index,
                step.file.format,
                records,
                &step.file.repeats,
            );
        }
        if let Some(batch) = effect.batch {
            self.batches.entry(batch).or_insert(step.index);
        }
        self.items.push(effect.item);
        self.steps.push(step);
        Ok(())
    }

    /// Files whose effects depend on each other are confirmed together: they
    /// fill one wallet, or one leaves out what the other brings.
    fn link(&mut self) -> Vec<BTreeSet<usize>> {
        let mut groups: Vec<BTreeSet<usize>> = Vec::new();
        for (at, step) in self.steps.iter().enumerate() {
            let mut group: BTreeSet<usize> = [at].into();
            for (earlier, other) in self.steps[..at].iter().enumerate() {
                let same =
                    step.destination == other.destination && step.destination != Destination::Book;
                if same || step.links.contains(&other.index) {
                    group.insert(earlier);
                }
            }
            let (joined, apart): (Vec<_>, Vec<_>) = groups
                .into_iter()
                .partition(|other| !other.is_disjoint(&group));
            group.extend(joined.into_iter().flatten());
            groups = apart;
            groups.push(group);
        }
        let mut linked = Vec::new();
        for group in groups {
            let mut files: BTreeSet<usize> = BTreeSet::new();
            for &at in &group {
                files.insert(self.steps[at].index);
                files.extend(self.steps[at].companion);
            }
            for &at in &group {
                // No single path stands for a wallet several files feed.
                if group.len() > 1 {
                    self.steps[at].save_sync_path = false;
                    self.items[at]["save_sync_path"] = json!(false);
                }
                if files.len() > 1 {
                    self.items[at]["export_group"] = json!(files);
                }
            }
            linked.push(files);
        }
        linked
    }
}

pub(super) struct Wallet {
    pub(super) id: String,
    pub(super) label: String,
    kind: String,
    /// The kinds of export that fed it.
    pub(super) formats: BTreeSet<String>,
}

/// The wallets an import may go to: every active one that files can feed.
pub(super) fn wallets(conn: &Connection, profile: &str) -> Result<Vec<Wallet>, AppError> {
    let mut found = Vec::new();
    for row in import::query_fields(
        conn,
        "SELECT w.id,w.label,w.kind,w.config_json,
            (SELECT json_group_array(DISTINCT b.source_format) FROM import_batches b
               WHERE b.wallet_id=w.id) AS formats
         FROM wallets w WHERE w.profile_id=? ORDER BY lower(w.label),w.id",
        [profile],
    )? {
        let config: Value =
            serde_json::from_str(&string(&row, "config_json")).unwrap_or(Value::Null);
        let kind = string(&row, "kind");
        if import::exchange::API_ONLY_KINDS.contains(&kind.as_str())
            || crate::config::boolean(config.get("deprecated")).unwrap_or(true)
        {
            continue;
        }
        let mut formats: BTreeSet<String> =
            serde_json::from_str(&string(&row, "formats")).unwrap_or_default();
        formats.extend(config["source_format"].as_str().map(str::to_owned));
        found.push(Wallet {
            id: string(&row, "id"),
            label: string(&row, "label"),
            kind,
            formats,
        });
    }
    Ok(found)
}

/// The plan of one selection before it is shown.
pub(super) struct Draft {
    pub(super) steps: Vec<Step>,
    /// What each step does, in the steps' order.
    pub(super) items: Vec<Value>,
    pub(super) decisions: BTreeMap<usize, Decision>,
    /// Files that are confirmed together.
    pub(super) groups: Vec<BTreeSet<usize>>,
}

/// Plans the `ready` files of a scan on the private copy `trial`. `files` are
/// the scan's rows.
pub(super) fn draft(
    trial: &WriteLock<'_>,
    (workspace, profile): (&str, &str),
    choices: &BTreeMap<usize, Choice>,
    files: &[Value],
    mut ready: BTreeMap<usize, SelectedFile>,
) -> Result<Draft, AppError> {
    let mut planner = Planner {
        conn: trial,
        profile,
        workspace,
        choices,
        claims: Claims::load(trial, profile)?,
        created: BTreeMap::new(),
        batches: BTreeMap::new(),
        steps: vec![],
        items: vec![],
        decisions: BTreeMap::new(),
    };
    let skipped =
        |index: &usize| choices.get(index).and_then(|choice| choice.overlap) == Some(false);
    ready.retain(|index, _| !skipped(index));
    for (at, row) in files.iter().enumerate() {
        let index = at + 1;
        if let Some(decision) = own_review(row).filter(|_| !skipped(&index)) {
            if row["reason"] != "choose_timezone" {
                planner.decisions.insert(index, decision);
            }
        }
    }
    let planned: BTreeSet<usize> = ready.keys().copied().collect();
    let covering: BTreeMap<usize, BTreeSet<usize>> = planned
        .iter()
        .filter_map(|&index| {
            let sources = covered_by(&files[index - 1], index, &planned)?;
            Some((index, sources))
        })
        .collect();
    let sources: BTreeSet<usize> = covering.values().flatten().copied().collect();
    let mut bisq = Vec::new();
    let mut order: Vec<_> = ready.into_iter().collect();
    // Exports that cover others first. Evidence completes what the others
    // brought.
    order.sort_by_key(|(index, file)| (file.format.evidence(), !sources.contains(index), *index));
    for (index, file) in order {
        if file.format == Format::Bisq {
            bisq.push((index, file));
            continue;
        }
        let decided = choices.get(&index).and_then(|choice| choice.overlap) == Some(true);
        if let Some(sources) = covering.get(&index).filter(|_| !decided) {
            let decision = Decision::new("overlap", "covered").files(sources.iter().copied());
            planner.decisions.insert(index, decision);
            continue;
        }
        let digest = files[index - 1]["digest"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        match planner.plan(index, file, &digest) {
            Ok(()) => {}
            Err(Hold::Fail(error)) => return Err(error),
            Err(Hold::Ask(decision)) => {
                planner.decisions.insert(index, decision);
            }
        }
    }
    if !bisq.is_empty() {
        planner.plan_bisq(bisq)?;
    }
    let groups = planner.link();
    Ok(Draft {
        steps: planner.steps,
        items: planner.items,
        decisions: planner.decisions,
        groups,
    })
}
