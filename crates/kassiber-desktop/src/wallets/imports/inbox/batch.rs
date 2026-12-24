//! The plan is private screen state. The daemon proposes destinations, says what it cannot
//! decide and computes effects; the user picks which whole files to include and, per file, what
//! [`Choice`] holds. Any change asks for a new plan, whose token binds the import.
use super::*;
use crate::app::ToastTone;
use crate::shell::maint;

const PLAN: &str = "ui.wallets.inbox_plan";
const APPLY: &str = "ui.wallets.inbox_apply";
const PLAN_TAG: &str = "wallets.inbox.plan";
const APPLY_TAG: &str = "wallets.inbox.apply";

#[derive(Clone, Deserialize)]
pub(super) struct Entry {
    pub index: usize,
    format: String,
    pub label: String,
    #[serde(default)]
    pub wallet_id: Option<String>,
    pub new_wallet: bool,
    pub save_sync_path: bool,
    #[serde(default)]
    pub export_group: Vec<usize>,
    #[serde(default)]
    pub left_out: Vec<LeftOut>,
    /// Imported rows that wait for review and count nothing yet.
    #[serde(default)]
    pub held: usize,
    #[serde(flatten)]
    pub counts: Counts,
}

impl Entry {
    /// It only adds prices to transactions the book has.
    pub(super) fn prices(&self) -> bool {
        self.wallet_id.is_none() && !self.new_wallet
    }

    fn same_wallet(&self, other: &Self) -> bool {
        self.wallet_id == other.wallet_id
            && self.new_wallet == other.new_wallet
            && self.label == other.label
            && !self.prices()
    }
}

/// Rows the reader knowingly does not book.
#[derive(Clone, Deserialize)]
pub(super) struct LeftOut {
    pub reason: String,
    pub count: usize,
}

#[derive(Clone, Default, Deserialize)]
pub(super) struct Counts {
    pub imported: usize,
    pub updated: usize,
    pub skipped: usize,
}

#[derive(Clone, Deserialize)]
pub(super) struct Wallet {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub format_match: bool,
}

#[derive(Clone, Deserialize)]
pub(super) struct Decision {
    pub index: usize,
    need: String,
    /// The likely wallets, best first.
    #[serde(default)]
    pub wallets: Vec<String>,
    #[serde(default)]
    pub detail: Detail,
}

#[derive(Clone, Default, Deserialize)]
pub(super) struct Detail {
    #[serde(default)]
    pub row: Option<usize>,
    #[serde(default)]
    pub reason: String,
}

impl Decision {
    fn need(&self) -> Need {
        match self.need.as_str() {
            "wallet" => Need::Wallet,
            "timezone" => Need::Timezone,
            "overlap" => Need::Overlap,
            "columns" => Need::Columns,
            "rows" => Need::Rows,
            "review" => Need::Review,
            _ => Need::Setup,
        }
    }
}

#[derive(Deserialize)]
pub(super) struct Plan {
    token: String,
    pub items: Vec<Entry>,
    /// Where a file may go. Absent: this core takes no choices.
    #[serde(default)]
    pub wallets: Option<Vec<Wallet>>,
    #[serde(default)]
    pub decisions: Vec<Decision>,
    #[serde(skip)]
    args: Value,
    /// The files it was asked about.
    #[serde(skip)]
    about: BTreeSet<usize>,
}

/// A plan on its way, and the exact request it answers.
pub(super) struct Asked {
    ticket: Ticket,
    args: Value,
}

pub(super) struct Receipt {
    pub counts: Counts,
    pub held: usize,
    pub warning: bool,
    /// The one wallet everything went to, for its own transactions.
    pub wallet: Option<String>,
}

/// What a row shows about its file.
pub(super) enum Status<'a> {
    Planned(&'a Entry),
    Needs(Need, Option<&'a Decision>),
    Waiting,
    /// Nothing to do with it here.
    Out,
}

impl Plan {
    /// A plan that still says something about its files but can no longer be confirmed.
    pub(super) fn current(&self) -> bool {
        !self.args.is_null()
    }

    /// Stands for an answered plan in a snapshot.
    pub(super) fn scene(&mut self, scope: Value) {
        self.about = (1..=super::list::PAGE).collect();
        self.args = json!({"expected_scope": scope});
    }

    /// Files were added: rows keep what they show until the new plan is here.
    pub(super) fn keep(&mut self, old: Option<&Preview>, new: &Preview) {
        let digest = |p: &Preview, i: usize| {
            let item = p.files.iter().find(|f| f.index == i)?;
            item.binding().map(str::to_owned)
        };
        let same = |i: usize| old.is_some_and(|old| digest(old, i) == digest(new, i));
        self.items.retain(|e| same(e.index));
        self.decisions.retain(|d| same(d.index));
        self.about.retain(|i| same(*i));
        self.args = Value::Null;
    }
}

impl State {
    pub(super) fn status(&self, item: &Item) -> Status<'_> {
        if !item.candidate() {
            return Status::Out;
        }
        if let Some(plan) = &self.plan {
            if let Some(entry) = plan.items.iter().find(|e| e.index == item.index) {
                return Status::Planned(entry);
            }
            if let Some(d) = plan.decisions.iter().find(|d| d.index == item.index) {
                return Status::Needs(d.need(), Some(d));
            }
        }
        if let Some(need) = item.apart() {
            return Status::Needs(need, None);
        }
        let waiting = item.binding().is_some()
            && !self.failed
            && !self
                .plan
                .as_ref()
                .is_some_and(|p| p.about.contains(&item.index));
        if waiting {
            Status::Waiting
        } else {
            Status::Needs(Need::Setup, None)
        }
    }

    pub(super) fn chosen(&self, item: &Item) -> Choice {
        self.choices.get(&item.key()).cloned().unwrap_or_default()
    }

    /// The files the plan can import.
    pub(super) fn planned(&self) -> Vec<&Entry> {
        let items = self.plan.iter().flat_map(|p| &p.items);
        items
            .filter(|e| self.item(e.index).is_some_and(|i| !self.done(i)))
            .collect()
    }

    /// Those the import takes.
    pub(super) fn selected(&self) -> Vec<&Entry> {
        let mut planned = self.planned();
        planned.retain(|e| {
            self.item(e.index)
                .is_some_and(|i| !self.off.contains(&i.key()))
        });
        planned
    }

    /// The files confirmed together with this one: they fill one wallet, or one leaves out what
    /// another brings.
    fn linked(&self, index: usize) -> BTreeSet<usize> {
        let items = self.plan.iter().flat_map(|p| &p.items);
        let group = items
            .filter(|e| e.index == index)
            .flat_map(|e| e.export_group.iter().copied());
        group.chain([index]).collect()
    }

    /// Those of them that share its wallet, so a choice is for all of them.
    fn together(&self, index: usize) -> BTreeSet<usize> {
        let entry = |i: usize| {
            let mut items = self.plan.iter().flat_map(|p| &p.items);
            items.find(|e| e.index == i)
        };
        let mut all = self.linked(index);
        all.retain(|i| {
            *i == index
                || matches!((entry(index), entry(*i)), (Some(a), Some(b)) if a.same_wallet(b))
        });
        all
    }

    fn keys(&self, files: BTreeSet<usize>) -> Vec<String> {
        let items = files.into_iter().filter_map(|i| self.item(i));
        items.map(Item::key).collect()
    }
}

fn args(app: &App) -> Option<Value> {
    let inbox = &app.wallets.imports.inbox;
    if !active(app) || app.prefs.hide_sensitive() || inbox.busy() || inbox.paths.is_empty() {
        return None;
    }
    let (mut files, mut choices) = (Vec::new(), Vec::new());
    for item in inbox.rows() {
        let Some(digest) = item.binding() else {
            continue;
        };
        files.push(json!({"index":item.index,"digest":digest}));
        let chosen = inbox.chosen(item);
        if chosen == Choice::default() {
            continue;
        }
        let mut choice = json!({"index":item.index});
        for (key, value) in [
            ("wallet", &chosen.wallet),
            ("label", &chosen.label),
            ("timezone", &chosen.timezone),
        ] {
            if let Some(value) = value {
                choice[key] = json!(value);
            }
        }
        if chosen.overlap {
            choice["overlap"] = json!("import");
        }
        choices.push(choice);
    }
    files.sort_by_key(|f| f["index"].as_u64());
    choices.sort_by_key(|c| c["index"].as_u64());
    if files.is_empty() {
        return None;
    }
    let mut args = json!({"paths":inbox.paths,"files":files,"expected_scope":app.expected_scope()});
    if !choices.is_empty() {
        args["choices"] = json!(choices);
    }
    Some(args)
}

/// Asks for the plan when there is none for the list as it is now.
pub(super) fn request(app: &mut App) -> bool {
    let st = &app.wallets.imports.inbox;
    if st.planning.is_some() || st.failed || st.plan.as_ref().is_some_and(Plan::current) {
        return false;
    }
    let Some(args) = args(app) else { return false };
    let ticket = app.send_ticket(PLAN, args.clone(), PLAN_TAG);
    app.wallets.imports.inbox.planning = Some(Asked { ticket, args });
    true
}

/// The plan on screen no longer holds; the rows keep showing it until the next one.
pub(super) fn renew(app: &mut App) {
    let st = &mut app.wallets.imports.inbox;
    st.planning = None;
    st.failed = false;
    if let Some(plan) = &mut st.plan {
        plan.args = Value::Null;
    }
}

/// The plan is for another book.
pub(super) fn moved(app: &App) -> bool {
    let plan = app.wallets.imports.inbox.plan.as_ref();
    plan.is_some_and(|p| p.current() && p.args["expected_scope"] != app.expected_scope())
}

/// Changes a file's choice (and that of the files in the same wallet) and asks again.
pub(super) fn choose(app: &mut App, index: usize, change: impl Fn(&mut Choice)) {
    let st = &app.wallets.imports.inbox;
    if !active(app) || app.prefs.hide_sensitive() || st.busy() {
        return;
    }
    let Some(key) = st.item(index).map(Item::key) else {
        return;
    };
    let linked = st.keys(st.together(index));
    let st = &mut app.wallets.imports.inbox;
    let before = st.choices.clone();
    for key in linked {
        change(st.choices.entry(key).or_default());
    }
    if st.choices == before {
        return;
    }
    st.undo = Some(before);
    st.changed = Some(key);
    renew(app);
    request(app);
}

pub(super) fn apply(app: &mut App) {
    let st = &app.wallets.imports.inbox;
    if !active(app) || app.prefs.hide_sensitive() || st.busy() || st.planning.is_some() {
        return;
    }
    let mut selected: Vec<_> = st.selected().iter().map(|e| e.index).collect();
    selected.sort_unstable();
    let Some(plan) = st.plan.as_ref().filter(|p| p.current()) else {
        return;
    };
    if selected.is_empty() || moved(app) {
        return;
    }
    let mut req = plan.args.clone();
    req["selected"] = json!(selected);
    req["token"] = json!(plan.token);
    req["confirm"] = json!(true);
    let ticket = app.send_ticket(APPLY, req, APPLY_TAG);
    // Consume on dispatch. A refusal or lost response always needs a new plan.
    renew(app);
    let st = &mut app.wallets.imports.inbox;
    st.receipt = None;
    st.applying = Some(ticket);
}

fn checked_plan(app: &App, r: &Reply, args: Value) -> Option<Plan> {
    if r.kind != PLAN || r.error.is_some() || args["expected_scope"] != app.expected_scope() {
        return None;
    }
    let mut plan = Plan::deserialize(&r.data).ok()?;
    if plan.token.is_empty() && !plan.items.is_empty() {
        return None;
    }
    let inbox = &app.wallets.imports.inbox;
    let sent: BTreeSet<_> = args["files"]
        .as_array()?
        .iter()
        .filter_map(|f| usize::try_from(f["index"].as_u64()?).ok())
        .collect();
    let mut seen = BTreeSet::new();
    for entry in &plan.items {
        let original = inbox.item(entry.index)?;
        if !sent.contains(&entry.index)
            || !seen.insert(entry.index)
            || entry.format != original.format
            || entry.label.trim().is_empty()
            || (!entry.export_group.is_empty() && !entry.export_group.contains(&entry.index))
        {
            return None;
        }
        // Linked files are confirmed as one, whichever wallets they fill.
        for index in &entry.export_group {
            let other = plan.items.iter().find(|e| e.index == *index)?;
            if other.export_group != entry.export_group || other.save_sync_path {
                return None;
            }
        }
    }
    plan.args = args;
    plan.about = sent;
    Some(plan)
}

pub(super) fn reply(app: &mut App, tag: &str, r: &Reply) -> bool {
    let st = &app.wallets.imports.inbox;
    match tag {
        PLAN_TAG if st.planning.as_ref().is_some_and(|p| p.ticket.answers(app)) => {
            let Some(asked) = app.wallets.imports.inbox.planning.take() else {
                return true;
            };
            // Hidden or covered meanwhile: `poll` asks again once the page is back.
            if !active(app) || app.prefs.hide_sensitive() {
                return true;
            }
            if app.wallets.imports.inbox.cut_off(r) {
                request(app);
                return true;
            }
            let plan = checked_plan(app, r, asked.args);
            let st = &mut app.wallets.imports.inbox;
            st.changed = None;
            let undo = st.undo.take();
            match (plan, undo) {
                (Some(plan), _) => st.plan = Some(plan),
                (None, Some(before)) => {
                    st.choices = before;
                    app.toast(
                        ToastTone::Error,
                        &t("connections:inbox.choiceRefused"),
                        None,
                        Some("inbox-choice"),
                    );
                    request(app);
                }
                (None, None) => st.failed = true,
            }
        }
        APPLY_TAG if st.applying.as_ref().is_some_and(|t| t.answers(app)) => applied(app, r),
        _ => return false,
    }
    true
}

fn applied(app: &mut App, r: &Reply) {
    app.wallets.imports.inbox.applying = None;
    if r.error.is_some() || r.kind != APPLY {
        app.toast(
            ToastTone::Error,
            &t("connections:inbox.failed"),
            None,
            Some("inbox-batch"),
        );
        // What the book holds now decides: read the files again for a new plan.
        app.wallets.imports.inbox.plan = None;
        if active(app) && !app.prefs.hide_sensitive() {
            again(app);
        } else {
            app.wallets.imports.inbox.clear();
        }
        return;
    }
    if let Some(journals) = r.data.get("journals") {
        maint::record_journal_step(app, journals);
    }
    let st = &mut app.wallets.imports.inbox;
    let items = r.data["items"].as_array().map_or(&[][..], Vec::as_slice);
    let done: Vec<usize> = items
        .iter()
        .filter_map(|i| usize::try_from(i["index"].as_u64()?).ok())
        .collect();
    if st.preview.is_some() {
        let entries = st.plan.iter().flat_map(|p| &p.items);
        let labels: BTreeSet<_> = entries
            .filter(|e| done.contains(&e.index))
            .map(|e| (!e.prices()).then(|| e.label.clone()))
            .collect();
        let keys: Vec<_> = done
            .iter()
            .filter_map(|i| Some(st.item(*i)?.key()))
            .collect();
        keys.into_iter().for_each(|key| st.complete(key));
        st.receipt = Counts::deserialize(&r.data).ok().map(|counts| Receipt {
            counts,
            held: items
                .iter()
                .filter_map(|i| usize::try_from(i["held"].as_u64()?).ok())
                .sum(),
            warning: maint::journal_step_needs_attention(&r.data["journals"]),
            wallet: (labels.len() == 1)
                .then(|| labels.into_iter().next())
                .flatten()
                .flatten(),
        });
    } else {
        app.toast(
            ToastTone::Success,
            &t("connections:inbox.finished"),
            None,
            Some("inbox-batch"),
        );
    }
    app.wallets.imports_done += 1;
    app.refresh_reads_only();
    request(app);
}

/// Ticks or unticks a file with its linked versions, or (`None`) every file.
pub(super) fn toggle(app: &mut App, index: Option<usize>) {
    let st = &app.wallets.imports.inbox;
    if !active(app) || app.prefs.hide_sensitive() || st.applying.is_some() {
        return;
    }
    let planned = st.planned();
    let on = match index {
        Some(i) => st.selected().iter().any(|e| e.index == i),
        None => st.selected().len() == planned.len(),
    };
    let keys: Vec<String> = match index {
        Some(i) if planned.iter().any(|e| e.index == i) => st.keys(st.linked(i)),
        Some(_) => return,
        None => planned
            .iter()
            .filter_map(|e| Some(st.item(e.index)?.key()))
            .collect(),
    };
    let st = &mut app.wallets.imports.inbox;
    for key in keys {
        if on {
            st.off.insert(key);
        } else {
            st.off.remove(&key);
        }
    }
}
