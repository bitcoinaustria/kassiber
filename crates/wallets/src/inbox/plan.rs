//! Decides where each file goes and what it still adds. Each accepted file is
//! imported on the private copy before the next one is looked at, so later
//! files are compared with the book as it will be. Rows that move coins the
//! book has stay out, and rows that agree with it only partly are held for
//! review. What Kassiber cannot know becomes a [`Decision`] and leaves the
//! copy untouched.
use super::super::{self as import, database_error, string, Connection};
use super::batch::Choice;
use super::claims::{names_shared, Claims};
use super::gaps::{self, Accounts, Known};
use super::same::Twin;
use super::step::{provider, Destination, Price, Step, REDIRECTED, UNCLEAR_SWAP};
use super::{assets::Scope, issues, target, wait, Format, Normal, Reading, SelectedFile};
use super::{Waiting, OTHER_AMOUNT, REPEATS};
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

    /// The refusal where one file is imported by name and cannot be asked.
    pub(super) fn error(&self) -> AppError {
        if self.need == "rows" && self.reason == "limit" {
            return gaps::comparison_limit();
        }
        if self.need == "overlap" {
            return AppError::new(
                "import_changed_rows",
                "The book has rows of this table under another reading",
            )
            .with_hint("Nothing was imported. Keep the book's version with --changed-rows skip, or roll back the first import (kassiber imports list, then imports rollback) and import the table again.");
        }
        AppError::new(
            "validation",
            format!("This table cannot be imported there ({})", self.reason),
        )
        .with_hint("Nothing was imported. Choose another wallet, or match the columns again.")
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
        if error.code == gaps::COMPARISON_LIMIT {
            Self::Ask(Decision::new("rows", "limit"))
        } else {
            Self::Fail(error)
        }
    }
}

/// Files that together hold everything one file has.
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
        "map_columns" => {
            let known = row["detail"]["reason"].as_str().map(issues::known);
            Decision::new("columns", known.unwrap_or("map_columns"))
        }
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
    found: target::Evidence,
}

/// One export with the wallet it goes to.
struct Prepared {
    file: SelectedFile,
    read: Read,
    destination: Destination,
    how: &'static str,
}

/// The record of the row at one position.
fn record_at(records: &[Normal], at: usize) -> Option<&Normal> {
    (records.binary_search_by_key(&at, |row| row.at).ok()).map(|found| &records[found])
}

/// Row decisions are independent of file selection and destination discovery.
/// A named import has one destination and no other files in its plan.
struct Resolved {
    out: BTreeMap<usize, String>,
    held: BTreeMap<usize, Waiting>,
    holders: BTreeSet<String>,
    elsewhere: BTreeMap<usize, String>,
    unclear: BTreeSet<usize>,
    links: BTreeSet<usize>,
    touched: BTreeSet<String>,
}

impl<'a> Planner<'a> {
    fn new(
        trial: &'a WriteLock<'a>,
        workspace: &'a str,
        profile: &'a str,
        choices: &'a BTreeMap<usize, Choice>,
        native: Option<(Format, &str)>,
    ) -> Result<Self, AppError> {
        Ok(Self {
            conn: trial,
            profile,
            workspace,
            choices,
            claims: Claims::load(trial, profile, native)?,
            created: BTreeMap::new(),
            batches: BTreeMap::new(),
            steps: vec![],
            items: vec![],
            decisions: BTreeMap::new(),
        })
    }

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

    fn read(&self, file: &mut SelectedFile, digest: &str, scope: Scope) -> Result<Read, Hold> {
        let reading = file
            .take_reading(scope)
            .map_err(|error| Hold::Ask(Decision::refused(&error)))?;
        let records = &reading.records;
        let mut found = target::evidence(self.conn, self.profile, file.format, records)?;
        // A filename can change the reporting account or the asset of identical bytes.
        if !matches!(file.format, Format::History(source) if source.uses_filename()) {
            found.wallets.extend(target::same_bytes(
                self.conn,
                self.profile,
                file.format,
                digest,
            )?);
        }
        Ok(Read { reading, found })
    }

    /// Wallets of this provider the export may go to, when none of its
    /// records is in the book: fed by the same kind of export, or of the
    /// provider's own kind.
    fn candidates(&self, file: &SelectedFile, records: &[Normal]) -> Result<Vec<String>, AppError> {
        let (_, kind) = provider(file.format);
        let mut found = Vec::new();
        // A table says nothing of whose it is.
        if file.format == Format::Ledger {
            return Ok(found);
        }
        let open = wallets(self.conn, self.profile)?;
        if file.format.migration() {
            // One taxpayer, one tool: all its files share a wallet, and only
            // two that it already fed leave a question.
            let fed = |wallet: &Wallet| wallet.formats.contains(file.format.name());
            let own = || open.iter().filter(|wallet| wallet.kind == kind);
            let mut fits: Vec<_> = own().filter(|wallet| fed(wallet)).collect();
            if fits.is_empty() {
                fits.extend(own().next());
            }
            return Ok(fits.into_iter().map(|wallet| wallet.id.clone()).collect());
        }
        let mut identified = Vec::new();
        for wallet in open {
            let fits = wallet.formats.contains(file.format.name())
                || wallet.kind == kind
                    && kind != "custom"
                    // Bull Bitcoin's orders and wallet history, and Binance's
                    // two exports, do not share a wallet by kind alone.
                    && (wallet.formats.is_empty()
                        || !matches!(kind, "bullbitcoin" | "binance"));
            if fits {
                match target::account(self.conn, &wallet.id, file.format, records)? {
                    target::Account::Same => identified.push(wallet.id),
                    target::Account::Unknown => found.push(wallet.id),
                    target::Account::Different => {}
                }
            }
        }
        Ok(if identified.is_empty() {
            found
        } else {
            identified
        })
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
        records: &[Normal],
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

    /// The tax tool wallets among these that read a file again by themselves.
    fn synced(&self, wallets: BTreeSet<String>) -> Result<Vec<String>, AppError> {
        let mut found = Vec::new();
        for id in wallets {
            let saved: bool = self
                .conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM wallets WHERE id=?
                       AND kind IN ('cointracking','blockpit') AND json_valid(config_json)
                       AND COALESCE(json_extract(config_json,'$.source_file'),'')<>'')",
                    [&id],
                    |r| r.get(0),
                )
                .map_err(database_error)?;
            // A wallet of this very plan keeps no path once files are linked.
            if saved && !self.is_new(&id) {
                found.push(id);
            }
        }
        Ok(found)
    }

    fn wallet_id(&self, destination: &Destination) -> Option<String> {
        match destination {
            Destination::Existing(id) => Some(id.clone()),
            Destination::New(label) => self.created.get(label).cloned(),
            Destination::Book => None,
        }
    }

    /// Reads one file and finds its wallet.
    fn prepare(
        &self,
        mut file: SelectedFile,
        digest: &str,
        choice: &Choice,
    ) -> Result<Prepared, Hold> {
        let own = if file.crypto {
            Scope::Crypto
        } else {
            Scope::Bitcoin
        };
        let mut read = self.read(&mut file, digest, own)?;
        // The layout is book-wide. A repeated row from a run with that exact
        // mapping must also identify a single wallet, even on a folder drop.
        if let Some(mapping) = file.stored_plan().filter(|_| choice.columns.is_none()) {
            let found = &read.found;
            let ask = || Decision::new("columns", "map_columns");
            let wallet = found
                .wallets
                .first()
                .filter(|_| found.wallets.len() == 1)
                .ok_or_else(ask)?;
            if found.incomplete
                || !found.conflicts.is_empty()
                || choice.wallet.as_ref().is_some_and(|id| id != wallet)
                || !target::continues_table(
                    self.conn,
                    self.profile,
                    &mapping,
                    &read.reading.records,
                    wallet,
                )?
            {
                return Err(ask().into());
            }
        }
        let (destination, how) =
            self.destination(&file, &read.reading.records, &read.found, choice)?;
        // A wallet that keeps only bitcoin takes the bitcoin of the export.
        if let Destination::Existing(id) = &destination {
            let scope = Scope::of_wallet(self.conn, id)?;
            if file.matched.is_some() && scope == Scope::Bitcoin && own == Scope::Crypto {
                return Err(Decision::new("wallet", "asset_scope").into());
            }
            if scope != own && file.format.scoped() {
                read = self
                    .read(&mut file, digest, scope)
                    .map_err(|hold| match hold {
                        Hold::Ask(_) if scope == Scope::Bitcoin => {
                            Decision::new("wallet", "asset_scope").into()
                        }
                        hold => hold,
                    })?;
            }
            if read.reading.records.is_empty() {
                return Err(Decision::new("wallet", "asset_scope").into());
            }
        }
        Ok(Prepared {
            file,
            read,
            destination,
            how,
        })
    }

    /// Checks one file against the book and the files before it, and runs its
    /// import on the private copy.
    fn plan(&mut self, index: usize, file: SelectedFile, digest: &str) -> Result<(), Hold> {
        let choice = self.choices.get(&index).cloned().unwrap_or_default();
        if file.format.evidence() {
            return self.plan_evidence(index, file, digest, &choice);
        }
        let prepared = self.prepare(file, digest, &choice)?;
        self.finish(index, prepared, &choice, None)
    }

    /// All files of one tax tool. Which accounts the book has is decided from
    /// all of them together, before the first is imported.
    fn plan_tool(&mut self, files: Vec<(usize, SelectedFile, String)>) -> Result<(), AppError> {
        let mut groups = BTreeMap::<Destination, (Accounts, Vec<_>)>::new();
        let mut first = true;
        for (index, file, digest) in files {
            let choice = self.choices.get(&index).cloned().unwrap_or_default();
            match self.prepare(file, &digest, &choice) {
                Ok(mut prepared) => {
                    let (accounts, files) = match groups.entry(prepared.destination.clone()) {
                        std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                        std::collections::btree_map::Entry::Vacant(e) => {
                            e.insert((Accounts::new(self.conn, self.profile)?, vec![]))
                        }
                    };
                    accounts.add(index, &prepared.read.reading.records)?;
                    // Beyond the kept rows a file is read again in its turn.
                    if !std::mem::take(&mut first) && !prepared.file.keep {
                        prepared.read.reading.rows = vec![];
                        prepared.read.reading.records = vec![];
                    }
                    files.push((index, prepared, digest, choice));
                }
                Err(Hold::Fail(error)) => return Err(error),
                Err(Hold::Ask(decision)) => {
                    self.decisions.insert(index, decision);
                }
            }
        }
        // One file still meets the book it was prepared for. The others are
        // compared again with what the files before them brought.
        let mut same_book = groups.len() == 1;
        for (destination, (accounts, files)) in groups {
            let own = self.wallet_id(&destination).unwrap_or_default();
            let known = accounts.known(self.conn, self.profile, &own, true)?;
            for (index, mut prepared, digest, choice) in files {
                if !std::mem::take(&mut same_book) {
                    let mut file = prepared.file;
                    file.reading = file.keep.then_some(prepared.read.reading);
                    prepared = match self.prepare(file, &digest, &choice) {
                        Ok(prepared) => prepared,
                        Err(Hold::Fail(error)) => return Err(error),
                        Err(Hold::Ask(decision)) => {
                            self.decisions.insert(index, decision);
                            continue;
                        }
                    };
                }
                match self.finish(index, prepared, &choice, Some(&known)) {
                    Ok(()) => {}
                    Err(Hold::Fail(error)) => return Err(error),
                    Err(Hold::Ask(decision)) => {
                        self.decisions.insert(index, decision);
                    }
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn reconcile(
        &self,
        wallet: &str,
        format: Format,
        rows: &[import::csv::Row],
        records: &[Normal],
        found: &target::Evidence,
        known: Option<&Known>,
        decided: bool,
    ) -> Result<Resolved, Hold> {
        let fields: Vec<_> = records
            .iter()
            .map(|row| (row.at, &row.record.fields))
            .collect();
        let ask = |reason, wallets: Vec<String>, files: BTreeSet<usize>| -> Hold {
            Decision::new("overlap", reason)
                .wallets(wallets)
                .files(files)
                .into()
        };
        let mut links = BTreeSet::new();
        // The rows that stay out, with the wallet that has them, and the rows
        // that are only stored for review.
        let (mut out, mut holders) = match known {
            Some(known) => known.held(records),
            None => Default::default(),
        };
        let mut elsewhere = out.clone();
        let mut held = BTreeMap::<usize, Waiting>::new();
        for conflict in &found.conflicts {
            let at = conflict.at;
            let here = conflict.wallets.is_empty() || conflict.wallets.contains(wallet);
            // What the user excluded in one wallet does not come back in
            // another.
            let excluded = conflict.reason == "excluded";
            if out.contains_key(&at) || !here && !excluded {
                continue;
            }
            let holder = || {
                let holder = conflict.wallets.first().cloned();
                holder.unwrap_or_else(|| wallet.to_owned())
            };
            // The importer leaves a row it finds in its own wallet alone.
            let stored = conflict.reason == "changed" && (conflict.same_coins || decided);
            if excluded && here || stored {
                continue;
            }
            if excluded || conflict.same_coins {
                links.extend(self.sources(&conflict.wallets));
                out.insert(at, holder());
            } else if decided {
                continue;
            } else if matches!(conflict.reason, "changed" | "reference") {
                let wallets: BTreeSet<_> = [holder()].into();
                let files = self.sources(&wallets);
                return Err(ask(conflict.reason, self.known(wallets), files));
            } else {
                let like = conflict.like.iter().map(|id| Twin::of(self.conn, id));
                let like = like.collect::<Result<_, _>>()?;
                wait(&mut held, at, Waiting::new(OTHER_AMOUNT, like));
            }
        }
        let twins = |ids: &[String]| -> Result<Vec<Twin>, AppError> {
            ids.iter().map(|id| Twin::of(self.conn, id)).collect()
        };
        // What another source told before, by its own clock: a tax tool the
        // account's rows, or this very wallet the tool's.
        let mut touched = BTreeSet::new();
        let mut told = if !format.migration() {
            let kind = (!matches!(format, Format::Ledger | Format::History(_)))
                .then(|| provider(format).1);
            let heard = gaps::told(self.conn, self.profile, kind, wallet, &fields)?;
            touched.extend(heard.tools);
            heard.rows
        } else if wallet.is_empty() {
            BTreeMap::new()
        } else {
            for (at, id) in target::redated(self.conn, wallet, format, records)? {
                wait(&mut held, at, Waiting::new(REPEATS, twins(&[id])?));
            }
            gaps::shifted(self.conn, wallet, &fields)?
        };
        let repeats = self.claims.repeats(wallet, format, records, decided);
        links.extend(repeats.files);
        for (at, holder) in repeats.rows {
            if holder != wallet {
                elsewhere.entry(at).or_insert_with(|| holder.clone());
                holders.insert(holder.clone());
            }
            out.entry(at).or_insert(holder);
        }
        for (at, waiting) in repeats.partly {
            wait(&mut held, at, waiting);
        }
        told.retain(|at, _| !out.contains_key(at));
        touched.remove(wallet);
        for (&at, told) in &told {
            if told.same_withdrawal && !held.contains_key(&at) {
                out.insert(at, told.wallet.to_owned());
                elsewhere.insert(at, told.wallet.to_owned());
                holders.insert(told.wallet.to_owned());
            } else {
                wait(
                    &mut held,
                    at,
                    Waiting::new(told.reason, twins(&told.repeats)?),
                );
            }
        }
        held.retain(|at, _| !out.contains_key(at));
        links.extend(self.sources(&touched));
        let before = out.len();
        let unclear = gaps::settle_swaps(rows, &fields, &mut out, &mut held, &told);
        if out.len() > before {
            for (at, told) in &told {
                if out
                    .get(at)
                    .is_some_and(|holder| *holder == told.wallet && holder != wallet)
                {
                    elsewhere.insert(*at, told.wallet.to_owned());
                    holders.insert(told.wallet.to_owned());
                }
            }
        }
        // Bull Bitcoin's and Wasabi's readers route rows by what the book
        // holds, so a position names no stored row there.
        let mut unsafe_to_hold = matches!(format, Format::BullWallet | Format::Wasabi);
        for &at in held.keys() {
            if let Some(row) = record_at(records, at).filter(|_| !unsafe_to_hold) {
                unsafe_to_hold = names_shared(self.conn, self.profile, row)?;
            }
        }
        if unsafe_to_hold && !held.is_empty() {
            let files = self.sources(&holders);
            return Err(ask("partly_booked", self.known(holders), files));
        }
        elsewhere.retain(|at, _| out.contains_key(at));
        links.extend(self.sources(&holders));

        Ok(Resolved {
            out,
            held,
            holders,
            elsewhere,
            unclear,
            links,
            touched,
        })
    }

    fn finish(
        &mut self,
        index: usize,
        prepared: Prepared,
        choice: &Choice,
        known: Option<&Known>,
    ) -> Result<(), Hold> {
        let Prepared {
            mut file,
            read: Read { reading, found },
            mut destination,
            mut how,
        } = prepared;
        let records = &reading.records;
        let decided = choice.overlap == Some(true);
        let wallet = self.wallet_id(&destination).unwrap_or_default();
        let Resolved {
            out,
            held,
            holders,
            elsewhere,
            unclear,
            mut links,
            mut touched,
        } = self.reconcile(
            &wallet,
            file.format,
            &reading.rows,
            records,
            &found,
            known,
            decided,
        )?;
        let nothing = !records.is_empty() && out.len() + unclear.len() == records.len();
        if nothing {
            // No wallet and no run for a file that brings nothing.
            let mut votes = BTreeMap::<&String, usize>::new();
            for holder in out.values().filter(|holder| !holder.is_empty()) {
                *votes.entry(holder).or_default() += 1;
            }
            // By label where they tie: an id made in this plan orders nothing.
            let mut named = Vec::new();
            for (holder, rows) in votes {
                let label = super::step::wallet_label(self.conn, holder)?;
                named.push((std::cmp::Reverse(rows), label, holder));
            }
            if let Some((.., holder)) = named.into_iter().min() {
                destination = self.existing(holder);
                how = "matched";
            }
        }
        let mut prices = Vec::new();
        for (at, id) in known.map(|known| known.prices(index)).unwrap_or_default() {
            if let Some(row) = record_at(records, at).filter(|_| out.contains_key(&at)) {
                links.extend(self.file_of(&id)?);
                prices.push(Price::new(self.conn, &id, row.record.clone())?);
            }
        }
        // A later refresh of the tool's file would read it whole.
        if known.is_some() && !elsewhere.is_empty() {
            touched.insert(wallet.clone());
        }
        let labels = holders
            .iter()
            .map(|id| super::step::wallet_label(self.conn, id))
            .collect::<Result<BTreeSet<_>, _>>()?;
        let mut left_out = reading.left_out.clone();
        if !unclear.is_empty() {
            left_out.insert(UNCLEAR_SWAP, unclear.len() as i64);
        }
        file.repeats = out.into_keys().chain(unclear).collect();
        file.held = held;
        let save_sync_path = matches!(destination, Destination::New(_))
            && file.native
            && !file.crypto
            && file.repeats.is_empty()
            && file.held.is_empty()
            && !decided
            && super::repeatable(file.directly_selected, &file.bytes)
            && file.format != Format::Wasabi;
        let mut step = Step {
            index,
            companion: None,
            destination,
            how,
            timezone: file.clock.name(),
            decided,
            enrich: false,
            nothing,
            in_book: (elsewhere.len(), labels.into_iter().collect()),
            stop_sync: self.synced(touched)?,
            prices,
            left_out,
            save_sync_path,
            links,
            file,
        };
        step.file.reading = Some(reading);
        self.accept(step)
    }

    /// Bull Bitcoin, Coinfinity, Pocket and Binance's supplemental export
    /// prove prices and orders. Rows that match a transaction of the book
    /// complete it; only the others are kept, held for review.
    fn plan_evidence(
        &mut self,
        index: usize,
        mut file: SelectedFile,
        digest: &str,
        choice: &Choice,
    ) -> Result<(), Hold> {
        let asks = |error: AppError| Hold::Ask(Decision::refused(&error));
        let scope = if file.crypto {
            Scope::Crypto
        } else {
            Scope::Bitcoin
        };
        let mut reading = file.take_reading(scope).map_err(asks)?;
        let mut links = BTreeSet::new();
        let mut matched = 0;
        for Normal { record, .. } in &reading.records {
            let (stored, status) =
                import::exchange::find_profile(self.conn, self.profile, record, None)
                    .map_err(asks)?;
            matched += usize::from(status == "matched");
            if let Some(stored) = stored {
                links.extend(self.file_of(&string(&stored, "id"))?);
            }
        }
        let (destination, how) = if matched == reading.records.len() && choice.wallet.is_none() {
            (Destination::Book, "matched")
        } else {
            let found = target::Evidence {
                wallets: target::same_bytes(self.conn, self.profile, file.format, digest)?,
                ..Default::default()
            };
            self.destination(&file, &reading.records, &found, choice)?
        };
        if let Destination::Existing(id) = &destination {
            let kept = Scope::of_wallet(self.conn, id)?;
            if kept != scope {
                reading = file
                    .take_reading(kept)
                    .map_err(|_| Decision::new("wallet", "asset_scope"))?;
            }
        }
        let mut step = Step {
            index,
            companion: None,
            destination,
            how,
            timezone: None,
            decided: choice.overlap == Some(true),
            enrich: matched > 0,
            nothing: false,
            in_book: Default::default(),
            stop_sync: vec![],
            prices: vec![],
            left_out: reading.left_out.clone(),
            save_sync_path: false,
            links,
            file,
        };
        step.file.reading = Some(reading);
        self.accept(step)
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
        if matches!((&choice.timezone, &second.timezone), (Some(a), Some(b)) if a != b) {
            ask(self, "timezone", "other_timezone");
            return Ok(());
        }
        choice.timezone = choice.timezone.or(second.timezone);
        choice.wallet = choice.wallet.or(second.wallet);
        choice.label = choice.label.or(second.label);
        if choice.timezone.is_none() {
            choice.timezone = import::bisq::default_zone(
                self.conn,
                self.profile,
                &import::csv::rows(file.text()?)?,
            )?;
        }
        if choice.timezone.is_none() {
            ask(self, "timezone", "choose_timezone");
            return Ok(());
        }
        // The escrow is dated by the on-chain rows the book has.
        let links = self.claims.files_named_in(other.text()?);
        file.companion = Some(other.text()?.to_owned());
        file.paired_original = Some((other.path, other.bytes));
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
                nothing: false,
                in_book: Default::default(),
                stop_sync: vec![],
                prices: vec![],
                left_out: BTreeMap::new(),
                save_sync_path: false,
                links,
                file,
            };
            self.accept(step)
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
    fn accept(&mut self, mut step: Step) -> Result<(), Hold> {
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
                        let records = step.file.reading.as_ref().map_or(&[][..], |r| &r.records);
                        let fitting = self.candidates(&step.file, records)?;
                        decision = decision.wallets(self.known(fitting));
                    } else {
                        decision = decision.wallets(self.known(wallet));
                    }
                    return Err(decision.files(files).into());
                }
            }
        };
        if let Some(batch) = effect.batch.as_deref().filter(|_| {
            !step.file.format.evidence()
                && !step.nothing
                && step.file.reading.is_some()
                && effect.item["imported"].as_u64().unwrap_or_default() > 0
        }) {
            self.claims
                .read_counted(self.conn, self.profile, Some((batch, step.index)), None)?;
        }
        if !step.file.keep {
            step.file.reading = None;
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
    let mut planner = Planner::new(trial, workspace, profile, choices, None)?;
    let skipped =
        |index: &usize| choices.get(index).and_then(|choice| choice.overlap) == Some(false);
    ready.retain(|index, _| !skipped(index));
    for (at, row) in files.iter().enumerate() {
        let index = at + 1;
        if let Some(decision) = own_review(row).filter(|_| !skipped(&index)) {
            if row["reason"] != "choose_timezone" {
                planner.decisions.insert(index, decision);
            } else if ready
                .get(&index)
                .is_some_and(|file| matches!(file.format, Format::History(_)))
            {
                ready.remove(&index);
                planner
                    .decisions
                    .insert(index, Decision::new("timezone", "choose_timezone"));
            }
        }
    }
    let planned: BTreeSet<usize> = ready.keys().copied().collect();
    let sources: BTreeSet<usize> = planned
        .iter()
        .filter_map(|&index| covered_by(&files[index - 1], index, &planned))
        .flatten()
        .collect();
    let mut bisq = Vec::new();
    let mut tools = BTreeMap::<&'static str, Vec<_>>::new();
    let mut evidence = Vec::new();
    let mut order: Vec<_> = ready.into_iter().collect();
    // Exports that cover others first.
    order.sort_by_key(|(index, _)| (!sources.contains(index), *index));
    let digest = |index: usize| {
        let digest = files[index - 1]["digest"].as_str();
        digest.unwrap_or_default().to_owned()
    };
    // The accounts' own exports, then the tax tools that fill what is missing,
    // then the orders that complete what the others brought.
    // A table names no source, so what the others say of it comes first.
    let mut accounts = Vec::new();
    let mut tables = Vec::new();
    for (index, file) in order {
        let format = file.format;
        if format == Format::Bisq {
            bisq.push((index, file));
        } else if format.migration() {
            let tool = tools.entry(format.name()).or_default();
            tool.push((index, file, digest(index)));
        } else if format.evidence() {
            evidence.push((index, file));
        } else if matches!(format, Format::Ledger | Format::History(_)) {
            tables.push((index, file));
        } else {
            accounts.push((index, file));
        }
    }
    let one = |planner: &mut Planner<'_>, index: usize, file| match planner.plan(
        index,
        file,
        &digest(index),
    ) {
        Ok(()) => Ok(()),
        Err(Hold::Fail(error)) => Err(error),
        Err(Hold::Ask(decision)) => {
            planner.decisions.insert(index, decision);
            Ok(())
        }
    };
    for (index, file) in accounts {
        one(&mut planner, index, file)?;
    }
    for files in tools.into_values() {
        planner.plan_tool(files)?;
    }
    for (index, file) in tables.into_iter().chain(evidence) {
        one(&mut planner, index, file)?;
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

/// Direct file imports already know the destination and have normalized the
/// records with its scope. Reuse exactly the batch comparison under the writer
/// lock, without reopening the file or changing an explicit wallet selection.
pub(in crate::file_import) fn direct(
    lock: &WriteLock<'_>,
    request: &import::Request,
    wallet: &str,
    rows: &mut Vec<import::csv::Row>,
    records: &mut Vec<import::Record>,
) -> Result<Direct, AppError> {
    let profile = &request.profile_id;
    let format = request.format;
    let choices = BTreeMap::new();
    let workspace: String = lock
        .query_row(
            "SELECT workspace_id FROM profiles WHERE id=?",
            [profile],
            |row| row.get(0),
        )
        .map_err(database_error)?;
    let planner = Planner::new(lock, &workspace, profile, &choices, Some((format, wallet)))?;
    let normal: Vec<_> = std::mem::take(records)
        .into_iter()
        .enumerate()
        .map(|(at, record)| {
            let (proof, account) = import::repeat::receipt(format, &record.fields);
            Normal {
                at,
                record,
                proof,
                account,
            }
        })
        .collect();
    let found = target::evidence(lock, profile, format, &normal)?;
    if found.incomplete {
        return Err(gaps::comparison_limit());
    }
    let known = if format.migration() {
        let mut accounts = Accounts::new(lock, profile)?;
        accounts.add(1, &normal)?;
        Some(accounts.known(lock, profile, wallet, false)?)
    } else {
        None
    };
    // A changed source ID in the named wallet still goes through the file
    // importer's own correction check, including its bound interactive answer.
    let mut found = found;
    found
        .conflicts
        .retain(|c| c.reason == "excluded" && !c.wallets.contains(wallet));
    let mut resolved = planner
        .reconcile(wallet, format, rows, &normal, &found, known.as_ref(), false)
        .map_err(|why| match why {
            Hold::Fail(error) => error,
            Hold::Ask(d) if d.need == "overlap" => AppError::new(
                "import_overlap",
                "This export needs a decision about overlapping transactions",
            )
            .with_hint("Open the file in Smart Import to review the overlap."),
            Hold::Ask(d) => d.error(),
        })?;
    // Same-wallet rows must still pass through the provider's idempotent
    // update path to learn corrected fees, markers and prices.
    resolved.out.retain(|_, holder| holder != wallet);
    let mut prices = Vec::new();
    if let Some(known) = known {
        for (at, id) in known.prices(1) {
            if resolved.out.contains_key(&at) {
                let record = &normal[at].record;
                let changed = import::exchange::price_stored(lock, profile, record, &id)?;
                prices.push(import::evidence::MatchedPayment::new(id, record, changed));
            }
        }
        if !resolved.elsewhere.is_empty() {
            gaps::stop_reading(lock, wallet)?;
        }
    }
    for id in resolved.touched {
        gaps::stop_reading(lock, &id)?;
    }
    let keep = |at: &usize| !resolved.out.contains_key(at) && !resolved.unclear.contains(at);
    let mut at = 0;
    rows.retain(|_| {
        let kept = keep(&at);
        at += 1;
        kept
    });
    let mut taken = BTreeSet::new();
    for mut row in normal.into_iter().filter(|row| keep(&row.at)) {
        if let Some(waiting) = resolved.held.get(&row.at) {
            waiting.mark(lock, profile, &mut row.record, &mut taken)?;
        }
        records.push(row.record);
    }
    Ok(Direct {
        review: !resolved.held.is_empty(),
        skipped: resolved.out.len(),
        unclear: resolved.unclear.len(),
        prices,
    })
}

#[derive(Default)]
pub(in crate::file_import) struct Direct {
    pub review: bool,
    pub skipped: usize,
    pub unclear: usize,
    pub prices: Vec<import::evidence::MatchedPayment>,
}
