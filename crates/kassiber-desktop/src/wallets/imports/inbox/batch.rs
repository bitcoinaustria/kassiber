//! A plan is private screen state. The daemon selects destinations and
//! computes effects. The only edit here is which whole files to include.
use super::*;
use crate::app::ToastTone;
use crate::shell::maint;
use serde_json::Value;
use std::collections::BTreeSet;

const PLAN: &str = "ui.wallets.inbox_plan";
const APPLY: &str = "ui.wallets.inbox_apply";
const PLAN_TAG: &str = "wallets.inbox.plan";
const APPLY_TAG: &str = "wallets.inbox.apply";

#[derive(Deserialize)]
struct Entry {
    index: usize,
    format: String,
    label: String,
    new_wallet: bool,
    save_sync_path: bool,
    crypto: bool,
    #[serde(default)]
    export_group: Vec<usize>,
    #[serde(flatten)]
    counts: Counts,
}

#[derive(Default, Deserialize)]
struct Counts {
    imported: usize,
    updated: usize,
    skipped: usize,
}

impl Counts {
    fn detail(&self) -> String {
        let mut parts = Vec::new();
        if self.imported > 0 || (self.updated == 0 && self.skipped == 0) {
            parts.push(tc("connections:inbox.batch.new", self.imported, &[]));
        }
        if self.updated > 0 {
            parts.push(tc("connections:inbox.batch.updated", self.updated, &[]));
        }
        if self.skipped > 0 {
            parts.push(tc("connections:inbox.batch.skipped", self.skipped, &[]));
        }
        parts.join(" · ")
    }
}

#[derive(Deserialize)]
pub(super) struct Plan {
    token: String,
    items: Vec<Entry>,
    #[serde(skip)]
    selected: BTreeSet<usize>,
    #[serde(skip)]
    pub(super) page: usize,
    #[serde(skip)]
    scope: Value,
}

pub(super) struct Receipt {
    counts: Counts,
    warning: bool,
}

impl Receipt {
    pub(super) fn view(&self, tk: &Tk) -> El {
        let mut line = row()
            .w_full()
            .center_y()
            .flex_wrap()
            .gap(tk.r(0.5))
            .role("status")
            .child(tag(
                tk,
                tk.good.text,
                Some(&I::CIRCLE_CHECK),
                t("connections:inbox.batch.finished"),
            ))
            .child(
                text(self.counts.detail())
                    .font(tk.tsm(500.))
                    .color(tk.fg)
                    .wrap(),
            );
        if self.warning {
            line = line.child(
                text(t("connections:inbox.batch.journal"))
                    .font(tk.tsm(500.))
                    .color(tk.warn.text)
                    .wrap(),
            );
        }
        line
    }
}

fn candidates<'a>(preview: &'a Preview, completed: &'a [usize]) -> impl Iterator<Item = &'a Item> {
    preview.files.iter().filter(|item| {
        item.status == "ready" && item.binding().is_some() && !completed.contains(&item.index)
    })
}

fn args(app: &App) -> Option<Value> {
    let inbox = &app.wallets.imports.inbox;
    let preview = inbox.preview.as_ref()?;
    if !active(app)
        || app.prefs.hide_sensitive()
        || inbox.busy()
        || preview.truncated
        || inbox.paths.is_empty()
    {
        return None;
    }
    let files = candidates(preview, &inbox.completed)
        .map(|item| json!({"index":item.index,"digest":item.digest}))
        .collect::<Vec<_>>();
    (!files.is_empty())
        .then(|| json!({"paths":inbox.paths,"files":files,"expected_scope":app.expected_scope()}))
}

pub(super) fn action(app: &App, tk: &Tk, preview: &Preview) -> Option<El> {
    let inbox = &app.wallets.imports.inbox;
    if app.prefs.hide_sensitive()
        || inbox.busy()
        || preview.truncated
        || !candidates(preview, &inbox.completed).any(|item| {
            !item.alternative()
                && (item.overlaps.is_empty()
                    || item.suggested_source.is_some()
                    || !item.suggested_sources.is_empty()
                    || !item.export_group.is_empty())
        })
    {
        return None;
    }
    Some(
        button(
            tk,
            "inbox-plan",
            Variant::Default,
            Size::Sm,
            Some(&I::ARROW_RIGHT),
            &t("connections:inbox.batch.plan"),
            true,
        )
        .on_press(request),
    )
}

pub(super) fn request(app: &mut App) {
    if app.wallets.imports.inbox.plan.is_some() {
        return;
    }
    let Some(args) = args(app) else { return };
    app.wallets.imports.inbox.plan_scope = Some(args["expected_scope"].clone());
    let ticket = app.send_ticket(PLAN, args, PLAN_TAG);
    let st = &mut app.wallets.imports.inbox;
    st.failed = false;
    st.receipt = None;
    st.ticket = Some(ticket);
}

pub(super) fn apply(app: &mut App) {
    let Some(mut req) = args(app) else { return };
    let Some(plan) = &app.wallets.imports.inbox.plan else {
        return;
    };
    if plan.selected.is_empty()
        || plan.scope != req["expected_scope"]
        || plan.items.iter().any(|e| source(app, &e.format).is_none())
    {
        return;
    }
    req["selected"] = json!(plan.selected);
    req["token"] = json!(plan.token);
    req["confirm"] = json!(true);
    let ticket = app.send_ticket(APPLY, req, APPLY_TAG);
    let st = &mut app.wallets.imports.inbox;
    // Consume on dispatch. A refusal or lost response always needs a new review.
    st.plan = None;
    st.applying = Some(ticket);
}

fn checked_plan(app: &App, r: &Reply) -> Option<Plan> {
    if !active(app) || app.prefs.hide_sensitive() || r.kind != PLAN || r.error.is_some() {
        return None;
    }
    let mut plan = Plan::deserialize(&r.data).ok()?;
    let inbox = &app.wallets.imports.inbox;
    let preview = inbox.preview.as_ref()?;
    if plan.token.is_empty() && !plan.items.is_empty() {
        return None;
    }
    for entry in &plan.items {
        let original = candidates(preview, &inbox.completed).find(|f| f.index == entry.index)?;
        if entry.format != original.format
            || entry.label.trim().is_empty()
            || entry.export_group != original.export_group
            || (!entry.export_group.is_empty() && !entry.export_group.contains(&entry.index))
            || !plan.selected.insert(entry.index)
            || source(app, &entry.format).is_none()
        {
            return None;
        }
    }
    for entry in &plan.items {
        for index in &entry.export_group {
            let other = plan.items.iter().find(|e| e.index == *index)?;
            if other.export_group != entry.export_group
                || other.format != entry.format
                || other.label != entry.label
                || other.crypto != entry.crypto
                || other.new_wallet != entry.new_wallet
                || other.save_sync_path
            {
                return None;
            }
        }
    }
    plan.scope = inbox.plan_scope.clone()?;
    if plan.scope != app.expected_scope() {
        return None;
    }
    Some(plan)
}

pub(super) fn reply(app: &mut App, tag: &str, r: &Reply) -> bool {
    let st = &app.wallets.imports.inbox;
    match tag {
        PLAN_TAG if st.ticket.as_ref().is_some_and(|ticket| ticket.answers(app)) => {
            let plan = checked_plan(app, r);
            let st = &mut app.wallets.imports.inbox;
            st.ticket = None;
            st.plan_scope = None;
            st.failed = plan.is_none() && !app.prefs.hide_sensitive();
            st.plan = plan;
        }
        APPLY_TAG
            if st
                .applying
                .as_ref()
                .is_some_and(|ticket| ticket.answers(app)) =>
        {
            app.wallets.imports.inbox.applying = None;
            if r.error.is_some() || r.kind != APPLY {
                app.wallets.imports.inbox = State::default();
                app.toast(
                    ToastTone::Error,
                    &t("connections:inbox.batch.failed"),
                    None,
                    Some("inbox-batch"),
                );
                return true;
            }
            if let Some(journals) = r.data.get("journals") {
                maint::record_journal_step(app, journals);
            }
            let receipt = Counts::deserialize(&r.data).ok().map(|counts| Receipt {
                counts,
                warning: maint::journal_step_needs_attention(&r.data["journals"]),
            });
            if app.wallets.imports.inbox.preview.is_some()
                && let Some(items) = r.data["items"].as_array()
            {
                for item in items {
                    if let Some(index) = item["index"].as_u64() {
                        completed(app, index as usize);
                    }
                }
                let st = &mut app.wallets.imports.inbox;
                st.receipt = receipt;
                st.page = 0;
            } else {
                app.toast(
                    ToastTone::Success,
                    &t("connections:inbox.batch.finished"),
                    None,
                    Some("inbox-batch"),
                );
            }
            app.wallets.imports_done += 1;
            app.refresh_reads_only();
        }
        _ => return false,
    }
    true
}

pub(super) fn toggle(app: &mut App, index: Option<usize>) {
    if !active(app) || app.prefs.hide_sensitive() {
        return;
    }
    let Some(plan) = &mut app.wallets.imports.inbox.plan else {
        return;
    };
    if let Some(i) = index {
        let Some(entry) = plan.items.iter().find(|e| e.index == i) else {
            return;
        };
        let removing = plan.selected.contains(&i);
        // Keep the simulated counts valid when the files share a wallet.
        for &index in std::iter::once(&i).chain(&entry.export_group) {
            if removing {
                plan.selected.remove(&index);
            } else {
                plan.selected.insert(index);
            }
        }
    } else if plan.selected.len() == plan.items.len() {
        plan.selected.clear();
    } else {
        plan.selected = plan.items.iter().map(|e| e.index).collect();
    }
}

fn line(app: &App, cx: &Cx<App>, tk: &Tk, entry: &Entry, on: bool) -> El {
    let index = entry.index;
    let Some(src) = source(app, &entry.format) else {
        return row();
    };
    let file = tr("connections:inbox.number", &[("index", &index.to_string())]);
    let target = t(if entry.save_sync_path {
        "connections:inbox.batch.createSync"
    } else if entry.new_wallet {
        "connections:inbox.batch.create"
    } else {
        "connections:inbox.batch.existing"
    });
    let assets = t(if entry.crypto {
        "connections:inbox.batch.crypto"
    } else {
        "connections:inbox.batch.btc"
    });
    let effect = entry.counts.detail();
    let file = if entry.export_group.is_empty() {
        file
    } else {
        format!(
            "{file} · {}",
            tr(
                "connections:inbox.linkedFiles",
                &[("indices", &file_numbers(&entry.export_group))]
            )
        )
    };
    let label = format!(
        "{file} · {} · {target} · {} · {assets} · {effect}",
        src.title(),
        entry.label
    );
    let destination = if entry.label == src.title() {
        target
    } else {
        format!("{target} · {}", entry.label)
    };
    let pair = |a: String, b: String| {
        col()
            .w(tk.r(12.))
            .min_w(0.)
            .grow(1.)
            .shrink()
            .gap(tk.r(0.25))
            .child(text(a).font(tk.tsm(600.)).color(tk.fg).wrap())
            .child(text(b).font(tk.txs(400.)).color(tk.muted_fg).wrap())
    };
    row()
        .key(format!("inbox-plan-file-{index}"))
        .w_full()
        .center_y()
        .gap(tk.r(0.75))
        .padding(tk.r(0.875))
        .role("checkbox")
        .checked(on)
        .label(label)
        .focusable(true)
        .focus_highlight(tk.row_active)
        .hover(tk.row_hover)
        .cursor(rune::Cursor::Pointer)
        .on_press(move |a: &mut App| toggle(a, Some(index)))
        .child(crate::wallets::detail::ui::checkbox_box(tk, on, true).a11y_hidden())
        .child(super::super::artwork(app, cx, tk, src).a11y_hidden())
        .child(
            row()
                .grow(1.)
                .min_w(0.)
                .center_y()
                .flex_wrap()
                .gap(tk.r(0.75))
                .opacity(if on { 1. } else { 0.6 })
                .child(pair(src.title(), format!("{file} · {assets}")))
                .child(
                    text(destination)
                        .font(tk.tsm(500.))
                        .color(tk.fg)
                        .wrap()
                        .w(tk.r(12.))
                        .grow(1.)
                        .shrink(),
                )
                .child(
                    row()
                        .w(tk.r(17.))
                        .min_w(0.)
                        .grow(1.)
                        .shrink()
                        .justify_end()
                        .child(
                            text(effect)
                                .font(tk.txs(500.))
                                .color(tk.muted_fg)
                                .wrap()
                                .shrink(),
                        ),
                ),
        )
}

pub(super) fn view(app: &App, cx: &Cx<App>, tk: &Tk) -> Option<El> {
    let st = &app.wallets.imports.inbox;
    if st.applying.is_some() {
        return Some(
            text(t("connections:inbox.batch.running"))
                .role("status")
                .font(tk.tsm(500.))
                .color(tk.fg),
        );
    }
    let plan = st.plan.as_ref()?;
    let mut body = col()
        .key("inbox-plan-review")
        .w_full()
        .gap(tk.r(0.875))
        .instant_changes()
        .transition(rune::Transition::none());
    let back = button(
        tk,
        "inbox-plan-back",
        Variant::Ghost,
        Size::Sm,
        Some(&I::ARROW_LEFT),
        &t("common:actions.back"),
        true,
    )
    .on_press(|a: &mut App| {
        dismiss(a);
    });
    let mut head = row()
        .center_y()
        .flex_wrap()
        .gap(tk.r(0.5))
        .w_full()
        .child(back)
        .child(
            text(t("connections:inbox.batch.plan"))
                .font(tk.tbase(600.))
                .color(tk.fg)
                .role("heading"),
        );
    if app.prefs.hide_sensitive() {
        return Some(
            body.child(head).child(
                text(t("connections:inbox.batch.hidden"))
                    .font(tk.tsm(400.))
                    .color(tk.muted_fg),
            ),
        );
    }
    if plan.items.is_empty() {
        return Some(
            body.child(head).child(
                text(t("connections:inbox.batch.empty"))
                    .font(tk.tsm(400.))
                    .color(tk.muted_fg)
                    .wrap(),
            ),
        );
    }
    let selected = plan.selected.len();
    let all = selected == plan.items.len();
    let mut totals = Counts::default();
    for e in plan
        .items
        .iter()
        .filter(|e| plan.selected.contains(&e.index))
    {
        totals.imported += e.counts.imported;
        totals.updated += e.counts.updated;
        totals.skipped += e.counts.skipped;
    }
    head = head.child(row().grow(1.)).child(
        button(
            tk,
            "inbox-plan-all",
            Variant::Outline,
            Size::Sm,
            None,
            &t(if all {
                "connections:inbox.batch.none"
            } else {
                "connections:inbox.batch.all"
            }),
            true,
        )
        .on_press(|a: &mut App| toggle(a, None)),
    );
    let mut panel = crate::ui::surface(tk).w_full();
    for (i, e) in plan
        .items
        .iter()
        .skip(plan.page * PAGE)
        .take(PAGE)
        .enumerate()
    {
        if i > 0 {
            panel = panel.child(row().w_full().h(1.).fill(tk.border));
        }
        panel = panel.child(line(app, cx, tk, e, plan.selected.contains(&e.index)));
    }
    body = body.child(head).child(panel);
    if plan.items.len() > PAGE {
        body = body.child(pager(tk, plan.page, plan.items.len(), true));
    }
    let left = st
        .preview
        .as_ref()?
        .files
        .iter()
        .filter(|item| {
            item.candidate()
                && !st.completed.contains(&item.index)
                && !plan.selected.contains(&item.index)
        })
        .count();
    let mut summary = col()
        .gap(tk.r(0.25))
        .grow(1.)
        .min_w(0.)
        .child(text(totals.detail()).font(tk.tsm(600.)).color(tk.fg).wrap());
    if left > 0 {
        summary = summary.child(
            text(tc("connections:inbox.batch.left", left, &[]))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap(),
        );
    }
    let mut confirm = button(
        tk,
        "inbox-plan-apply",
        Variant::Default,
        Size::Sm,
        Some(&I::CHECK),
        &tc("connections:inbox.batch.confirm", selected, &[]),
        selected > 0,
    );
    if selected > 0 {
        confirm = confirm.on_press(apply);
    }
    Some(
        body.child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(1.))
                .child(summary)
                .child(confirm),
        ),
    )
}

pub(super) fn scene(app: &mut App) {
    let st = &mut app.wallets.imports.inbox;
    let mut plan: Plan = serde_json::from_value(json!({"token":"example","items":[
        {"index":1,"format":"cointracking_csv","label":"CoinTracking","new_wallet":true,"save_sync_path":false,"crypto":false,"imported":362,"updated":0,"skipped":0},
        {"index":3,"format":"bitstamp_csv","label":"Bitstamp","new_wallet":false,"save_sync_path":false,"crypto":false,"imported":123,"updated":4,"skipped":416},
        {"index":4,"format":"bitvavo_csv","label":"Bitvavo","new_wallet":true,"save_sync_path":true,"crypto":true,"imported":107,"updated":0,"skipped":0}
    ]})).expect("synthetic plan");
    plan.selected = [1, 3, 4].into();
    st.plan = Some(plan);
}
