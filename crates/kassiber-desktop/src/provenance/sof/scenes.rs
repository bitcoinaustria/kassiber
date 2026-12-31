//! Headless scenes for the source-of-funds journey (parity/scenes.d/sof.json). The case targets
//! are demo-book fixtures (parity/fixtures.json): `sof_blocked` is an outgoing Merchant 2022
//! payment whose history stops at a missing-history blocker after auto-assembly; `full` is the
//! exportable case, seeded on a temporary copy of the book (`sof-seeded`: an assembled hop
//! covered by a reviewed fiat-purchase root source, and a recipient).

use super::{Stage, model};
use crate::app::{App, ThemeMode};
use crate::i18n::Lang;

fn a_tx() -> &'static str {
    crate::fixtures::id("sof_blocked")
}

fn b_tx() -> &'static str {
    crate::fixtures::id("full")
}

fn open(a: &mut App, route: &str) {
    a.prefs.developer_tools = true;
    a.navigate(route);
    super::prime(a);
}

fn with(a: &mut App, f: impl FnOnce(&mut super::Case)) {
    if let Some(c) = a.provenance.sof.case.as_mut() {
        f(c);
    }
    super::prime(a);
}

fn trace(a: &mut App, tx: &str) {
    open(a, &format!("/source-of-funds?tx={tx}"));
    super::go_stage(a, Stage::Trace);
    super::prime(a);
}

/// The isolated regtest books in tests/integration/coinjoin_story.py. The
/// deposit is the cold wallet's last outgoing transaction. A user-specified
/// row lets the same scenes inspect another book without a hard-coded UUID.
fn story_target(a: &mut App) -> Option<String> {
    if let Some(tx) = crate::app::flag(rune::extra_args(), "--tx") {
        return Some(tx);
    }
    a.navigate("/source-of-funds");
    super::prime(a);
    // This fixture deliberately exercises the sending side as well.
    with(a, |c| c.filters.flow = "all".into());
    let rows = &a.provenance.sof.case.as_ref()?.pages;
    rows.iter().find(|r| {
        r["pair"]["outWallet"] == "cold"
            || (model::tx_wallet(r) == "cold" && model::tx_flow(r) == "outgoing")
    })?["id"]
        .as_str()
        .map(str::to_owned)
}

fn story(a: &mut App) {
    if let Some(tx) = story_target(a) {
        super::trace_target(a, &tx);
        super::prime(a);
    }
}

fn proof_options(a: &mut App) {
    story(a);
    super::forward(a);
    // A proof names the deposit's transaction ID.
    with(a, |c| c.summary_target_id = true);
    super::forward(a);
    super::prime(a);
}

fn disclose(a: &mut App, tx: &str) {
    // The exportable case is seeded on a copy of the book (the blocked one needs no seed).
    if tx == b_tx() {
        crate::fixtures::use_book(a, "sof-seeded");
    }
    trace(a, tx);
    super::forward(a);
    super::prime(a);
}

fn select_upstream(a: &mut App) {
    let id = super::report(a).and_then(|r| {
        model::arr(&r["simplified_flow"], "levels")
            .iter()
            .find(|l| model::s(l, "role") == "upstream")
            .and_then(|l| l["nodes"][0]["id"].as_str().map(str::to_owned))
    });
    if let (Some(id), Some(c)) = (id, a.provenance.sof.case.as_mut()) {
        c.graph.entry("trace").or_default().selected = Some((true, id));
    }
}

/// Scene-only: the picker's wallet names made long (the real name kept as the distinguishing
/// end) and its counterparties removed, so bare txids and long wallets show how they cut.
fn lengthen_rows(a: &mut App) {
    if let Some(c) = a.provenance.sof.case.as_mut() {
        for (i, r) in c.pages.iter_mut().enumerate() {
            for k in ["wallet", "account"] {
                if let Some(w) = r.get(k).and_then(|w| w.as_str()) {
                    let long =
                        format!("Familie Huber Langzeit-Kaltspeicher Tresor Wien Hauptbank {w}");
                    r[k] = long.into();
                }
            }
            if i % 2 == 0 {
                for k in ["counter", "description", "note"] {
                    r[k] = "".into();
                }
            }
        }
    }
}

/// Confirm the overview on a disposable book. Cancel the native Save As
/// prompt after the managed PDF has been written.
fn save_overview(a: &mut App) {
    // Headless scene setup runs before the first frame sets the UI language.
    crate::i18n::set_lang(a.prefs.lang);
    super::confirm_pdf(a, &super::recipe_key(a));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while a.provenance.sof.pending_save.is_none()
        && a.provenance
            .sof
            .case
            .as_ref()
            .is_some_and(|c| c.exporting.is_some())
        && std::time::Instant::now() < deadline
    {
        a.pump();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    if let Some(w) = a.provenance.sof.pending_save.take() {
        super::finish(a, &w, Ok(None));
    }
}

pub const SCENES: &[crate::app::Scene] = &[
    ("provenance-sof-story-entry", |a| {
        if let Some(tx) = story_target(a) {
            a.navigate("/transactions?period=all");
            crate::transactions::prime(a, true);
            crate::txdetail::open(a, &tx, "details");
            crate::txdetail::settle(a);
        }
    }),
    ("provenance-sof-story-selected", |a| {
        if let Some(tx) = story_target(a) {
            open(a, &format!("/source-of-funds?tx={tx}"));
        }
    }),
    ("provenance-sof-story", story),
    ("provenance-sof-story-batch", |a| {
        story(a);
        super::questions::scene_batch(a, false);
    }),
    // A path only this book's wallets paid, held since before the day its tax rules name.
    ("provenance-sof-story-signature", |a| {
        proof_options(a);
        super::held::scene(a, false);
    }),
    ("provenance-sof-story-wallet-history", |a| {
        proof_options(a);
        super::held::scene(a, true);
    }),
    ("provenance-sof-story-preview", |a| {
        story(a);
        super::questions::scene_batch(a, true);
        super::prime(a);
    }),
    ("provenance-sof-story-legend", |a| {
        story(a);
        with(a, |c| {
            c.open.insert("trace-all".into());
            c.open.insert("flow-limits-trace".into());
        });
    }),
    ("provenance-sof-story-origin", |a| {
        story(a);
        if let Some(gap) = super::report(a).and_then(|r| {
            model::arr(&r["explain_gates"], "blockers")
                .iter()
                .find(|f| model::origin_gap(f))
                .cloned()
        }) {
            super::gap_action(a, "open_source_creator", &gap);
            super::prime(a);
        }
    }),
    ("provenance-sof-story-tools", |a| {
        story(a);
        with(a, |c| {
            c.open.insert("trace-tools".into());
        });
    }),
    ("provenance-sof-story-history", |a| {
        story(a);
        with(a, |c| {
            c.open.insert("sof-history-trace".into());
        });
    }),
    ("provenance-sof-story-review", |a| {
        story(a);
        super::forward(a);
        super::prime(a);
    }),
    ("provenance-sof-story-partial", |a| {
        story(a);
        super::forward(a);
        with(a, |c| {
            c.open.insert("amount".into());
            c.amount = rune::TextEdit::new(super::statement::number("0.01", false));
        });
    }),
    ("provenance-sof-story-records", |a| {
        story(a);
        super::forward(a);
        with(a, |c| {
            c.open.insert("records".into());
        });
    }),
    ("provenance-sof-story-path", |a| {
        story(a);
        super::forward(a);
        with(a, |c| {
            c.change_edition(super::Edition::PaymentPath);
            c.open.insert("path-options".into());
        });
        super::prime(a);
    }),
    ("provenance-sof-story-layout", |a| {
        story(a);
        super::forward(a);
        with(a, |c| {
            c.change_edition(super::Edition::Technical);
            c.open.insert("report-options".into());
        });
    }),
    ("provenance-sof-story-saved", |a| {
        story(a);
        super::forward(a);
        super::prime(a);
        save_overview(a);
    }),
    ("provenance-sof-story-export", proof_options),
    ("provenance-sof-target", |a| open(a, "/source-of-funds")),
    ("provenance-sof-target-light", |a| {
        a.prefs.theme = ThemeMode::Light;
        open(a, "/source-of-funds");
    }),
    ("provenance-sof-target-de", |a| {
        a.prefs.lang = Lang::De;
        open(a, "/source-of-funds");
    }),
    ("provenance-sof-target-long-names", |a| {
        open(a, "/source-of-funds");
        lengthen_rows(a);
    }),
    ("provenance-sof-target-long-names-de", |a| {
        a.prefs.lang = Lang::De;
        open(a, "/source-of-funds");
        lengthen_rows(a);
    }),
    ("provenance-sof-loading", |a| {
        a.prefs.developer_tools = true;
        a.navigate("/source-of-funds");
    }),
    ("provenance-sof-filters", |a| {
        open(a, "/source-of-funds");
        a.provenance.sof.popup = Some(super::Popup::Filters(None));
    }),
    ("provenance-sof-filter-menu", |a| {
        open(a, "/source-of-funds");
        a.provenance.sof.popup = Some(super::Popup::Filters(Some("date")));
    }),
    ("provenance-sof-empty", |a| {
        open(a, "/source-of-funds");
        with(a, |c| {
            c.search = rune::TextEdit::new("no-such-transaction-zz")
        });
    }),
    ("provenance-sof-options", |a| {
        open(a, "/source-of-funds");
        with(a, |c| {
            c.open.insert("target-options".into());
        });
    }),
    ("provenance-sof-planned", |a| {
        open(a, "/source-of-funds");
        with(a, |c| {
            c.open.insert("target-options".into());
            c.purpose = "planned_exchange_sale".into();
        });
    }),
    ("provenance-sof-coverage", |a| {
        open(a, "/source-of-funds");
        with(a, |c| c.show_coverage = true);
    }),
    ("provenance-sof-selected", |a| {
        open(a, &format!("/source-of-funds?tx={}", a_tx()))
    }),
    ("provenance-sof-trace", |a| trace(a, a_tx())),
    ("provenance-sof-trace-light", |a| {
        a.prefs.theme = ThemeMode::Light;
        trace(a, a_tx());
    }),
    ("provenance-sof-trace-de", |a| {
        a.prefs.lang = Lang::De;
        trace(a, a_tx());
    }),
    ("provenance-sof-trace-advanced", |a| {
        trace(a, a_tx());
        with(a, |c| c.open_editor());
    }),
    ("provenance-sof-trace-brief", |a| {
        trace(a, a_tx());
        with(a, |c| {
            c.open_editor();
            c.open.insert("evidence".into());
        });
    }),
    ("provenance-sof-trace-gap", |a| {
        trace(a, a_tx());
        let f = super::report(a)
            .and_then(|r| model::arr(&r["explain_gates"], "blockers").first().cloned());
        if let Some(f) = f {
            super::gap_action(a, "open_source_creator", &f);
        }
        super::prime(a);
    }),
    ("provenance-sof-trace-node", |a| {
        trace(a, a_tx());
        select_upstream(a);
    }),
    ("provenance-sof-disclose", |a| disclose(a, b_tx())),
    ("provenance-sof-disclose-de", |a| {
        a.prefs.lang = Lang::De;
        disclose(a, b_tx());
    }),
    ("provenance-sof-disclose-details", |a| {
        disclose(a, b_tx());
        with(a, |c| {
            c.change_edition(super::Edition::Technical);
            c.open.insert("preview-details".into());
        });
    }),
    ("provenance-sof-disclose-options", |a| {
        disclose(a, b_tx());
        with(a, |c| {
            c.change_edition(super::Edition::Technical);
            c.open.insert("report-options".into());
        });
    }),
    ("provenance-sof-disclose-recipient", |a| {
        disclose(a, b_tx());
        let id = a.provenance.sof.recipients.data().and_then(|d| {
            model::arr(d, "recipients")
                .first()
                .map(|r| model::s(r, "id").to_owned())
        });
        with(a, |c| {
            c.change_edition(super::Edition::Technical);
            c.open.insert("report-options".into());
            if let Some(id) = id {
                c.recipient = id;
            }
        });
    }),
    ("provenance-sof-disclose-graphics", |a| {
        disclose(a, b_tx());
        with(a, |c| {
            c.change_edition(super::Edition::Technical);
            c.open.insert("print-graphics".into());
        });
    }),
    ("provenance-sof-disclose-blocked", |a| disclose(a, a_tx())),
    ("provenance-sof-export", |a| {
        disclose(a, b_tx());
        with(a, |c| c.summary_target_id = true);
        super::forward(a);
        super::prime(a);
    }),
    ("provenance-sof-export-light", |a| {
        a.prefs.theme = ThemeMode::Light;
        disclose(a, b_tx());
        with(a, |c| c.summary_target_id = true);
        super::forward(a);
        super::prime(a);
    }),
    // Writes the PDF into the disposable book's exports folder and answers the Save As with
    // "cancel" (the managed file stays).
    ("provenance-sof-exported", |a| {
        disclose(a, b_tx());
        save_overview(a);
    }),
];
