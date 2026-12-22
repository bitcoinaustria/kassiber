//! The book network during setup. A book without one offers the network its
//! own records show, and only **Create wallet** makes it permanent. Records
//! that disagree go to Settings; nothing here overrides them.
use super::*;

pub(super) const LOOKUP: &str = "wallets.pro.network";
pub(super) const INVENTORY: &str = "wallets.pro.inventory";
pub(super) const PLAN: &str = "wallets.pro.plan";
pub(super) const BIND: &str = "wallets.pro.bind";

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) enum NetworkIssue {
    Unbound,
    Unavailable,
}

/// The reviewed plan that **Create wallet** applies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Proposal {
    pub environment: String,
    /// Connections without a record of their own network.
    pub undeclared: Vec<String>,
    plan: String,
}

#[cfg(feature = "tooling")]
impl Proposal {
    pub fn scene(environment: &str) -> Self {
        Self {
            environment: environment.into(),
            undeclared: vec!["a".into(), "b".into()],
            plan: String::new(),
        }
    }
}

pub(super) fn request(a: &mut App) {
    let s = &a.wallets.pro;
    if !s.open
        || a.locked
        || a.prefs.hide_sensitive()
        || s.busy.is_some()
        || !s.slots.is_empty()
        || s.generation != a.book_generation
    {
        return;
    }
    a.wallets.pro.network_issue = None;
    a.wallets.pro.busy = Some(a.send_ticket(CONFIG, json!({"action":"network"}), LOOKUP));
}

fn inventory(a: &mut App) {
    a.wallets.pro.busy = Some(a.send_ticket("ui.networks.inventory", json!({}), INVENTORY));
}

/// The one network the book's records show, mainnet when they show none.
/// A local regtest chain has an identity only Settings can confirm.
fn recipe(inventory: &Value) -> Option<Value> {
    let environment = match inventory["environments"].as_array()?.as_slice() {
        [] => "main",
        [one] => one.as_str().filter(|e| *e != "regtest")?,
        _ => return None,
    };
    let undeclared: Vec<_> = inventory["wallets"]
        .as_array()?
        .iter()
        .filter(|w| w["requires_declaration"] == true)
        .filter_map(|w| w["wallet_id"].as_str())
        .collect();
    Some(json!({
        "environment": environment,
        "chain_instance_id": Value::Null,
        "declared_wallet_ids": undeclared,
    }))
}

fn proposal(plan: &Value) -> Option<Proposal> {
    if plan["can_apply"] != true {
        return None;
    }
    Some(Proposal {
        environment: plan["environment"].as_str()?.into(),
        undeclared: plan["declared_wallet_ids"]
            .as_array()?
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        plan: plan["plan_id"].as_str()?.into(),
    })
}

/// Handles the network replies. False leaves the reply to the caller.
pub(super) fn reply(a: &mut App, tag: &str, r: &Reply) -> bool {
    let demo = a.demo.active.is_some();
    let s = &mut a.wallets.pro;
    let failed = r.error.is_some();
    match tag {
        LOOKUP if failed && r.error_detail["code"] == "book_network_unbound" => {
            if demo {
                s.network_issue = Some(NetworkIssue::Unbound);
            } else {
                inventory(a);
            }
        }
        LOOKUP => match r.data["network"].as_str() {
            Some(network @ ("main" | "test" | "testnet4" | "signet" | "regtest")) if !failed => {
                s.proposal = None;
                s.adopt(network);
            }
            _ => s.network_issue = Some(NetworkIssue::Unavailable),
        },
        INVENTORY | PLAN if failed => s.network_lost(NetworkIssue::Unavailable),
        INVENTORY => match recipe(&r.data) {
            Some(recipe) => {
                a.wallets.pro.busy = Some(a.send_ticket("ui.networks.plan", recipe, PLAN));
            }
            None => s.network_lost(NetworkIssue::Unbound),
        },
        PLAN => match proposal(&r.data) {
            // A plan renewed after a change must not move entered keys to
            // another network.
            Some(p) if s.slots.is_empty() || s.network == p.environment => {
                let first = s.slots.is_empty();
                let network = p.environment.clone();
                s.proposal = Some(p);
                if first {
                    s.adopt(&network);
                }
            }
            _ => s.network_lost(NetworkIssue::Unbound),
        },
        BIND if failed => {
            // The book changed after the plan. Show the renewed one first.
            s.proposal = None;
            s.error = Some(t("connections:usb.network.changed"));
            inventory(a);
        }
        BIND => {
            s.proposal = None;
            super::create(a);
        }
        _ => return false,
    }
    true
}

/// Applies the reviewed plan. The wallet follows once the book has a network.
pub(super) fn bind(a: &mut App, p: &Proposal) {
    let args = json!({
        "environment": p.environment,
        "chain_instance_id": Value::Null,
        "declared_wallet_ids": p.undeclared,
        "plan_id": p.plan,
    });
    a.wallets.pro.busy = Some(a.send_ticket("ui.networks.bind", args, BIND));
}

pub(super) fn open_settings(a: &mut App) {
    if visible(a) && a.demo.active.is_none() {
        close(a);
        a.navigate("/settings/bitcoin#bookNetwork");
    }
}

/// What **Create wallet** also does to the book.
pub(super) fn notice(tk: &Tk, p: &Proposal) -> El {
    let network = t(&format!(
        "settings:bookNetwork.environments.{}",
        p.environment
    ));
    let mut message = tr("connections:usb.network.binds", &[("network", &network)]);
    if !p.undeclared.is_empty() {
        message.push(' ');
        message.push_str(&crate::i18n::tc(
            "connections:usb.network.undeclared",
            p.undeclared.len(),
            &[("network", &network)],
        ));
    }
    row()
        .key("pro-network-notice")
        .w_full()
        .gap(tk.r(0.75))
        .center_y()
        .flex_wrap()
        .padding(tk.r(0.9))
        .radius(tk.r(0.5))
        .border(1., tk.border)
        .fill(tk.muted)
        .child(crate::ui::ic(&I::CIRCLE_ALERT, tk.r(1.1), tk.muted_fg))
        .child(
            text(message)
                .font(tk.tsm(400.))
                .color(tk.fg)
                .role("status")
                .wrap()
                .grow(1.)
                .w(0.)
                .min_w(tk.r(16.)),
        )
        .child(
            button(
                tk,
                "pro-other-network",
                Variant::Link,
                Size::Sm,
                None,
                &t("connections:usb.network.other"),
                true,
            )
            .on_press(open_settings),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_records_that_agree_choose_the_network() {
        let wallet =
            |id: &str, unknown: bool| json!({"wallet_id":id,"requires_declaration":unknown});
        let inventory =
            |env: Value| json!({"environments":env,"wallets":[wallet("a",false),wallet("b",true)]});
        let r = recipe(&inventory(json!(["signet"]))).unwrap();
        assert_eq!(r["environment"], "signet");
        assert_eq!(r["declared_wallet_ids"], json!(["b"]));
        assert_eq!(
            recipe(&inventory(json!([]))).unwrap()["environment"],
            "main"
        );
        for env in [json!(["main", "signet"]), json!(["regtest"]), Value::Null] {
            assert!(recipe(&inventory(env)).is_none());
        }
        let mut plan = json!({"can_apply":true,"environment":"main","declared_wallet_ids":["b"],"plan_id":"p"});
        assert_eq!(proposal(&plan).unwrap().undeclared, ["b"]);
        plan["can_apply"] = json!(false);
        assert!(proposal(&plan).is_none());
    }
}
