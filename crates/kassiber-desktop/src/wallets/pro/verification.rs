//! Both addresses and every signer come from the same daemon preview.
//! A manual comparison is transient and never becomes signer evidence.
use super::*;
use crate::wallets::{
    address_text::{Comparison, compare, groups},
    signing_rule,
};

#[derive(Default)]
pub(super) struct Check {
    open: [bool; 2],
    entries: [TextEdit; 2],
}

const BRANCHES: [&str; 2] = ["receive", "change"];

impl Check {
    fn status(&self, review: &Value, i: usize) -> Comparison {
        match review[BRANCHES[i]].as_str().filter(|v| !v.is_empty()) {
            Some(address) => compare(&self.entries[i].text, address),
            None => Comparison::Different,
        }
    }

    pub(super) fn ready(&self, review: &Value) -> bool {
        (0..2).all(|i| {
            matches!(
                self.status(review, i),
                Comparison::Empty | Comparison::Equal
            )
        })
    }
}

fn receive_edit(a: &mut App) -> &mut TextEdit {
    &mut a.wallets.pro.comparison.entries[0]
}
fn change_edit(a: &mut App) -> &mut TextEdit {
    &mut a.wallets.pro.comparison.entries[1]
}

fn address(tk: &Tk, check: &Check, review: &Value, i: usize) -> El {
    let branch = BRANCHES[i];
    let value = review[branch].as_str().unwrap_or_default();
    let label = t(&format!("connections:pro.{branch}"));
    let status = check.status(review, i);
    let mut card = ui::card(tk)
        .key(format!("pro-address-{branch}"))
        .gap(tk.r(0.9))
        .padding(tk.r(1.15))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.6))
                .child(ic(
                    if i == 0 {
                        &I::ARROW_DOWN_LEFT
                    } else {
                        &I::UNDO_2
                    },
                    tk.r(1.12),
                    if i == 0 { tk.good.text } else { tk.muted_fg },
                ))
                .child(
                    text(label.clone())
                        .font(tk.tsm(550.))
                        .color(tk.fg)
                        .grow(1.)
                        .w(0.)
                        .wrap(),
                )
                .child(
                    text(format!("…/{i}/0"))
                        .font(tk.txs(500.).mono())
                        .color(tk.muted_fg),
                ),
        )
        .child(groups(tk, value, status));
    let toggle = button(
        tk,
        format!("pro-check-{branch}"),
        Variant::Link,
        Size::Xs,
        Some(if check.open[i] {
            &I::CHEVRON_UP
        } else {
            &I::CHEVRON_DOWN
        }),
        &t("connections:walletTask.compare"),
        true,
    )
    .expanded(check.open[i])
    .label(format!("{} · {label}", t("connections:walletTask.compare")))
    .on_press(move |a: &mut App| {
        let c = &mut a.wallets.pro.comparison;
        c.open[i] = !c.open[i];
    });
    let result = match status {
        Comparison::Empty => None,
        Comparison::Partial(n) => Some(ui::helper(tk, &format!("{n} / {}", value.len()))),
        Comparison::Equal => Some(crate::ui::tag(
            tk,
            tk.good.text,
            Some(&I::CHECK),
            t("connections:draft.compareMatch"),
        )),
        Comparison::Different => Some(crate::ui::error_line(
            tk,
            t("connections:draft.compareMismatch"),
        )),
    };
    card = card.child(row().w_full().child(toggle));
    if check.open[i] {
        let title = t("connections:draft.compareInput");
        card = card.child(ui::address_input(
            tk,
            &format!("pro-compare-{branch}"),
            &check.entries[i],
            &format!("{label} · {title}"),
            if i == 0 { receive_edit } else { change_edit },
        ));
    }
    card.children(result)
}

fn signers(tk: &Tk, s: &Setup, v: &Value) -> El {
    let rows = v["signers"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let rule = signing_rule(
        v["required"].as_u64().unwrap_or_default() as usize,
        rows.len(),
    );
    let keys = col()
        .w_full()
        .gap(tk.r(0.85))
        .child(workspace::heading(tk, &t("connections:pro.keys")))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.6))
                .child(ic(&I::SHIELD, tk.r(1.15), tk.chart_btc))
                .child(
                    text(rule)
                        .font(tk.tsm(550.))
                        .color(tk.fg)
                        .grow(1.)
                        .w(0.)
                        .wrap(),
                )
                .child(
                    text(
                        v["script_type"]
                            .as_str()
                            .unwrap_or(if rows.len() > 1 { "p2wsh" } else { "p2wpkh" })
                            .to_ascii_uppercase(),
                    )
                    .font(tk.txs(500.).mono())
                    .color(tk.muted_fg),
                ),
        );
    let mut list = col()
        .key("pro-review-signers")
        .w_full()
        .gap(tk.r(0.85))
        .max_h(tk.r(17.))
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        });
    for (i, key) in rows.iter().enumerate() {
        let name = key["name"]
            .as_str()
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| tr("connections:pro.signer", &[("n", &(i + 1).to_string())]));
        let fp = key["fingerprint"].as_str().unwrap_or_default();
        let path = key["path"].as_str().unwrap_or_default();
        list = list.child(workspace::divider(tk)).child(
            row()
                .w_full()
                .gap(tk.r(0.75))
                .center_y()
                .child(
                    s.slots
                        .get(i)
                        .and_then(|slot| slot.lifehash(tk, fp, tk.r(1.7)))
                        .unwrap_or_else(|| view::avatar(tk, fp, &name, false)),
                )
                .child(
                    col()
                        .grow(1.)
                        .w(0.)
                        .gap(tk.r(0.25))
                        .child(
                            row()
                                .w_full()
                                .center_y()
                                .gap(tk.r(0.5))
                                .child(
                                    text(name)
                                        .font(tk.tsm(600.))
                                        .color(tk.fg)
                                        .grow(1.)
                                        .w(0.)
                                        .wrap_anywhere(),
                                )
                                .children((key["bsms_verified"] == true).then(|| {
                                    crate::ui::tag(tk, tk.good.text, Some(&I::CHECK), "BSMS")
                                })),
                        )
                        .child(
                            row()
                                .w_full()
                                .center_y()
                                .gap(tk.r(0.5))
                                .justify_between()
                                .flex_wrap()
                                .child(text(fp.to_owned()).font(tk.tsm(500.).mono()).color(tk.fg))
                                .child(
                                    text(path.to_owned())
                                        .font(tk.txs(450.).mono())
                                        .color(tk.muted_fg)
                                        .wrap_anywhere()
                                        .shrink(),
                                ),
                        ),
                ),
        );
    }
    keys.child(list)
}

/// The Electrum servers this wallet can use, by name.
fn servers<'a>(a: &'a App, s: &Setup) -> Vec<&'a str> {
    options(a)
        .filter(|b| {
            b["kind"] == "electrum"
                && b["chain"]
                    .as_str()
                    .is_none_or(|c| c.is_empty() || c == "bitcoin")
                && (b["network"] == s.network
                    || (s.discovery.is_none() && b["network"].as_str().is_none_or(str::is_empty)))
        })
        .filter_map(|b| b["name"].as_str().filter(|n| !n.is_empty()))
        .collect()
}
fn options(a: &App) -> impl Iterator<Item = &Value> {
    a.read("ui.backends.options")
        .and_then(|v| v["backends"].as_array())
        .into_iter()
        .flatten()
}

/// Starts on the server the book's other Bitcoin wallets use most, else the
/// default one. Selecting a server connects to nothing. A choice made here,
/// also **Choose later**, stays.
pub(in crate::wallets) fn suggest_server(a: &mut App) {
    let s = &a.wallets.pro;
    if !s.open || s.server_chosen || s.network.is_empty() {
        return;
    }
    let names = servers(a, s);
    let used = |name: &str| {
        a.read("ui.wallets.list")
            .and_then(|v| v["wallets"].as_array())
            .into_iter()
            .flatten()
            .filter(|w| {
                w["backend"]["name"] == name
                    && w["chain"] == "bitcoin"
                    && w["network"] == s.network
                    && w["deprecated"] != true
            })
            .count()
    };
    let default = |name: &str| options(a).any(|b| b["name"] == name && b["is_default"] == true);
    // max_by_key keeps the last of equals; the list order decides instead.
    let best = names
        .iter()
        .rev()
        .map(|&n| (used(n), default(n), n))
        .filter(|&(used, default, _)| used > 0 || default)
        .max_by_key(|&(used, default, _)| (used, default));
    let server = best.map_or_else(String::new, |(_, _, n)| n.to_owned());
    a.wallets.pro.backend = server;
}

pub(super) fn backend(a: &App, tk: &Tk, s: &Setup) -> El {
    let option = |key: String, name: &str| {
        let selected = s.backend == name;
        let label = if name.is_empty() {
            t("connections:pro.local")
        } else {
            name.to_owned()
        };
        let name = name.to_owned();
        row()
            .key(key)
            .w_full()
            .px(tk.r(0.65))
            .py(tk.r(0.6))
            .center_y()
            .gap(tk.r(0.6))
            .radius(tk.r(0.5))
            .hover(tk.accent)
            .role("radio")
            .checked(selected)
            .label(label.clone())
            .focusable(true)
            .child(ic(
                if selected {
                    &I::CIRCLE_CHECK
                } else {
                    &I::CIRCLE_DASHED
                },
                tk.r(1.),
                if selected { tk.fg } else { tk.muted_fg },
            ))
            .child(
                text(label)
                    .font(tk.tsm(if selected { 550. } else { 400. }))
                    .color(tk.fg)
                    .grow(1.)
                    .w(0.)
                    .wrap_anywhere(),
            )
            .on_press(move |a: &mut App| {
                a.wallets.pro.backend.clone_from(&name);
                a.wallets.pro.server_chosen = true;
            })
    };
    let title = t("connections:pro.server");
    let mut list = col()
        .w_full()
        .gap(tk.r(0.1))
        .role("radiogroup")
        .label(title.clone());
    for (i, name) in servers(a, s).into_iter().enumerate() {
        list = list.child(option(format!("pro-server-{i}"), name));
    }
    let list = list.child(option("pro-offline".into(), ""));
    col()
        .w_full()
        .gap(tk.r(0.45))
        .child(workspace::heading(tk, &title))
        .child(list)
}

fn save_bsms(a: &mut App, tx: &mut Tx) {
    if !visible(a) {
        return;
    }
    let s = &a.wallets.pro;
    let Some(review) = s
        .review
        .as_ref()
        .filter(|v| s.comparison.ready(v) && s.busy.is_none())
    else {
        return;
    };
    let Some(record) = review["bsms"].as_str().map(str::to_owned) else {
        return;
    };
    let token = (a.book_generation, s.serial);
    tx.save_file(
        rune::FileDialogOptions {
            file_name: Some("wallet.bsms".into()),
            ..Default::default()
        },
        move |a: &mut App, result, _| {
            let s = &a.wallets.pro;
            if !visible(a)
                || token != (a.book_generation, s.serial)
                || s.busy.is_some()
                || !s
                    .review
                    .as_ref()
                    .is_some_and(|r| s.comparison.ready(r) && r["bsms"] == record)
            {
                return;
            }
            match result {
                Ok(None) => {}
                Ok(Some(ref path))
                    if crate::wallets::detail::write_new(path, record.as_bytes()).is_ok() =>
                {
                    a.toast(
                        ToastTone::Success,
                        &t("connections:draft.saved"),
                        None,
                        None,
                    )
                }
                _ => a.wallets.pro.error = Some(t("connections:draft.bsmsWriteError")),
            }
        },
    );
}

pub(super) fn panel(a: &App, tk: &Tk, layout: workspace::Layout, v: &Value) -> El {
    let s = &a.wallets.pro;
    let addresses = col()
        .w_full()
        .gap(tk.r(1.))
        .child(address(tk, &s.comparison, v, 0))
        .child(address(tk, &s.comparison, v, 1))
        .child(ui::helper(tk, &t("connections:pro.verify")));
    let mut settings = col()
        .w_full()
        .gap(tk.r(0.9))
        .child(ui::card(tk).padding(tk.r(1.)).child(signers(tk, s, v)));
    if s.slots.len() > 1 {
        settings = settings.child(ui::helper(tk, &t("connections:pro.multisigBackup")));
    }
    if v["bsms"].is_string() {
        let ready = s.comparison.ready(v);
        let mut b = button(
            tk,
            "pro-export-bsms",
            Variant::Outline,
            Size::Sm,
            Some(&I::FILE_DOWN),
            &t("connections:draft.bsmsExport"),
            ready,
        );
        if ready {
            b = b.on_press(save_bsms);
        }
        settings = settings.child(
            col()
                .w_full()
                .gap(tk.r(0.5))
                .child(row().w_full().child(b))
                .child(ui::helper(tk, &t("connections:draft.bsmsShare"))),
        );
    }
    settings = settings.child(ui::card(tk).padding(tk.r(1.)).child(backend(a, tk, s)));
    layout.columns(tk, addresses, settings)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn base58_comparison_preserves_case() {
        let addr = "1BoatSLRHtKNngkdXEeobR76b53LETtpyT";
        assert_eq!(
            compare(&addr.to_ascii_uppercase(), addr),
            Comparison::Different
        );
        assert_eq!(compare("1Boa tSLR", addr), Comparison::Partial(8));
        assert_eq!(compare(addr, addr), Comparison::Equal);
    }
    #[test]
    fn both_branches_must_match_if_checked_even_after_collapsing() {
        let value = json!({"receive":"tb1qabcd01234","change":"tb1q56789012"});
        let mut check = Check::default();
        assert!(check.ready(&value));
        check.open[0] = true;
        check.entries[0] = TextEdit::new("tb1q abcd");
        assert!(!check.ready(&value));
        check.entries[0] = TextEdit::new("TB1Q ABCD 0123 4");
        assert!(check.ready(&value));
        check.entries[1] = TextEdit::new("tb1q abcd 0123 4");
        check.open = [false, false];
        assert!(!check.ready(&value));
        check.entries[1] = TextEdit::new("tb1q 5678 9012");
        assert!(check.ready(&value));
        assert!(!check.ready(&json!({"receive":"tb1qabcd01234"})));
        check.entries[1] = TextEdit::new("Tb1q 5678 9012");
        assert!(!check.ready(&value));
    }

    #[test]
    fn back_preserves_signers_but_discards_comparisons_and_never_creates() {
        let mut a = crate::app::tests::quiet_app();
        a.locked = false;
        a.route = crate::app::Route("/connections".into());
        a.back.push(crate::app::Route("/overview".into()));
        a.prefs.privacy = crate::app::Privacy::Normal;
        let s = &mut a.wallets.pro;
        s.open = true;
        s.generation = a.book_generation;
        s.name = TextEdit::new("Treasury");
        s.network = "signet".into();
        s.resize(2);
        s.select(1);
        s.slots[0].name = TextEdit::new("Alice");
        s.review = Some(json!({"receive":"tb1qabcdefgh","change":"tb1q01234567"}));
        s.comparison.entries[0] = TextEdit::new("tb1q abcd efgi");
        create(&mut a);
        assert!(a.pending.is_empty() && a.wallets.pro.busy.is_none());
        assert!(crate::wallets::focused(&a));
        a.go_back();
        let s = &a.wallets.pro;
        assert!(s.review.is_none() && s.adding && s.comparison.entries[0].text.is_empty());
        assert_eq!(s.slots[0].name.text, "Alice");
        assert_eq!(a.route.path(), "/connections");
        assert_eq!(a.back.len(), 1);
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
        assert!(!crate::wallets::focused(&a));
    }
}
