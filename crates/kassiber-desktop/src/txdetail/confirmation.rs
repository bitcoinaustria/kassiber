//! An explicit one-entry preview. The PDF stays with this panel until the
//! user chooses a new file, and never enters the shared report or read cache.
use super::{Open, dialogs};
use crate::{
    app::{App, Reply},
    i18n::{lang, t, tr},
    icons as I,
    reports::viewer::{Controls, Viewer, Zoom},
    theme::Tk,
    ui::button::{Size, Variant, button},
};
use rune::{El, Tx, col, row, text};
use serde_json::json;
use std::rc::Rc;

use crate::new_export::{SaveError, write_new};

pub(super) const TAG: &str = "txd.confirmation";
const KIND: &str = "ui.reports.preview_layout";

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum Amounts {
    Original,
    Both,
    Eur,
}

pub(super) struct Preview {
    row: String,
    generation: u64,
    amounts: Amounts,
    eur_available: bool,
    viewer: Viewer,
    pdf: Option<Rc<[u8]>>,
    /// The public labels of its check code, which only a save makes.
    labels: String,
    proof: bool,
    error: Option<&'static str>,
}

pub(super) fn eligible(a: &App, o: &Open) -> bool {
    o.visible_in_book(a)
        && !a.switching()
        && !o.saving
        && o.dirty().count == 0
        && o.record.as_ref().is_some_and(|r| {
            r["conf"].as_f64().is_some_and(|n| n > 0.)
                && r["excluded"] != true
                && r["queueStatus"] == "completed"
                && ["kind", "kindOverride"]
                    .into_iter()
                    .filter_map(|key| r[key].as_str())
                    .all(|kind| {
                        !matches!(kind.trim().to_ascii_lowercase().as_str(), "fee" | "lost" | "stolen")
                    })
                && r["type"] != "Fee"
                // A paired transfer can show only the fee, even zero.
                && (r["pair"].is_object()
                    || r["amountSat"].as_f64().is_some_and(|amount| amount != 0.))
        })
}

fn current<'a>(a: &App, o: &'a Open) -> Option<&'a Preview> {
    let p = o.confirmation.as_ref()?;
    (p.generation == a.book_generation && o.id() == Some(p.row.as_str()) && eligible(a, o))
        .then_some(p)
}

pub(super) fn open(a: &mut App, serial: u64) {
    let Some(o) = a.detail.open.as_deref() else {
        return;
    };
    if o.serial != serial || !eligible(a, o) || o.confirmation.is_some() {
        return;
    }
    let Some(id) = o.id().map(str::to_owned) else {
        return;
    };
    request(a, id, Amounts::Original, Zoom::Fit);
}

fn select_amounts(a: &mut App, amounts: Amounts) {
    let Some(p) = a.detail.open.as_deref().and_then(|o| current(a, o)) else {
        return;
    };
    if p.amounts != amounts && (amounts == Amounts::Original || p.eur_available) {
        request(a, p.row.clone(), amounts, p.viewer.zoom);
    }
}

fn request(a: &mut App, id: String, amounts: Amounts, zoom: Zoom) {
    let mut options = a.expected_scope();
    options["transaction_id"] = json!(id);
    options["language"] = json!(lang().code());
    if amounts != Amounts::Original {
        options["amounts"] = json!(amounts);
    }
    let ticket = a.send_ticket(
        KIND,
        json!({"report":"transaction_confirmation","options":options,"page":1}),
        TAG,
    );
    a.detail.open.as_mut().unwrap().confirmation = Some(Preview {
        row: id,
        generation: a.book_generation,
        amounts,
        eur_available: amounts != Amounts::Original,
        viewer: Viewer::new(1, ticket, zoom, None),
        pdf: None,
        labels: String::new(),
        proof: false,
        error: None,
    });
}

fn close(a: &mut App) {
    if let Some(o) = a.detail.open.as_mut() {
        o.confirmation = None;
    }
}

fn preview_mut(a: &mut App) -> Option<&mut Preview> {
    a.detail.open.as_mut()?.confirmation.as_mut()
}

pub(crate) fn poll(a: &mut App, tx: &mut Tx) -> bool {
    let Some(o) = a
        .detail
        .open
        .as_deref()
        .filter(|o| o.confirmation.is_some())
    else {
        return false;
    };
    if current(a, o).is_none() {
        close(a);
        return true;
    }
    preview_mut(a).is_some_and(|p| p.viewer.poll(tx))
}

fn decode_pdf(hex: &str) -> Option<Vec<u8>> {
    if hex.len() > 4 * 1024 * 1024
        || !hex.len().is_multiple_of(2)
        || !hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect::<Option<Vec<_>>>()?;
    bytes.starts_with(b"%PDF-").then_some(bytes)
}

pub(super) fn reply(a: &mut App, r: &Reply) {
    let Some(p) = a.detail.open.as_deref().and_then(|o| current(a, o)) else {
        return;
    };
    let Some(viewer) = p.viewer.response(a, r) else {
        return;
    };
    let pdf = r.data["pdf_hex"]
        .as_str()
        .filter(|_| viewer.pages() == Some(1))
        .and_then(decode_pdf);
    let Some(p) = preview_mut(a) else { return };
    p.labels = r.data["verify_labels"].as_str().unwrap_or("|||").to_owned();
    p.eur_available = r.data["eur_available"] == true;
    p.error = pdf.is_none().then_some(
        if r.error_detail["code"] == "transaction_confirmation_unsplit_debit" {
            "transactions:confirmation.unsplitDebit"
        } else {
            "transactions:confirmation.failed"
        },
    );
    p.pdf = pdf.map(Rc::from);
    p.viewer = viewer;
}

fn save(a: &mut App, tx: &mut Tx) {
    let Some(p) = a.detail.open.as_deref().and_then(|o| current(a, o)) else {
        return;
    };
    let Some(bytes) = p.pdf.as_ref().filter(|_| p.viewer.ready()) else {
        return;
    };
    // A native picker can outlive a closed or replaced preview.
    let requested = Rc::downgrade(bytes);
    let proof = p.proof;
    let dialog = rune::FileDialogOptions {
        title: t("transactions:confirmation.title"),
        file_name: Some(format!("{}.pdf", t("transactions:confirmation.title"))),
        ..Default::default()
    }
    .filter("PDF", &["pdf"]);
    tx.save_file(dialog, move |a: &mut App, result, _| {
        let Some(p) = a.detail.open.as_deref().and_then(|o| current(a, o)) else {
            return;
        };
        let Some(bytes) = p
            .pdf
            .as_ref()
            .filter(|v| requested.ptr_eq(&Rc::downgrade(v)))
        else {
            return;
        };
        let error = match result {
            Ok(None) => return,
            Ok(Some(path))
                if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("pdf")) =>
            {
                let (bytes, labels) = (bytes.clone(), p.labels.clone());
                match write(a, &path, &bytes, &labels, proof) {
                    Ok(()) => return,
                    Err(key) => key,
                }
            }
            _ => "transactions:confirmation.writeFailed",
        };
        if let Some(p) = preview_mut(a) {
            p.error = Some(error);
        }
    });
}

/// Writes the previewed bytes, then makes their check code: the preview itself has none.
fn write(
    a: &mut App,
    path: &std::path::Path,
    bytes: &[u8],
    labels: &str,
    proof: bool,
) -> Result<(), &'static str> {
    write_new(path, bytes).map_err(|error| match error {
        SaveError::NotSaved(std::io::ErrorKind::AlreadyExists) => {
            "transactions:confirmation.exists"
        }
        SaveError::DirectorySync => "transactions:confirmation.syncFailed",
        SaveError::NotSaved(_) => "transactions:confirmation.writeFailed",
    })?;
    close(a);
    crate::verify_qr::issue(a, path, bytes, labels, proof);
    Ok(())
}

pub(super) fn mount(a: &App, tk: &Tk, o: &Open, layer: &mut Vec<El>) {
    let Some(p) = current(a, o) else { return };
    let controls = Controls {
        close,
        request: |_, _| {},
        visible: |_, _| {},
        zoom: |a, z| {
            if let Some(p) = preview_mut(a) {
                p.viewer.set_zoom(z);
            }
        },
    };
    let width = tk.r(46.).min(if a.shell.window_w > 0. {
        a.shell.window_w - tk.r(2.)
    } else {
        tk.r(46.)
    });
    let height = (crate::shell::dialog_max_h(tk, crate::shell::window_h(a)) - tk.r(11.))
        .clamp(tk.r(14.), tk.r(62.));
    let asset = match o.record.as_ref().and_then(|r| r["asset"].as_str()) {
        Some("LBTC") => "L-BTC".to_owned(),
        Some(code) if !code.is_empty() => code.to_owned(),
        _ => t("transactions:confirmation.original"),
    };
    let choices = [
        (
            Amounts::Original,
            "txd-confirmation-original",
            asset.clone(),
        ),
        (
            Amounts::Both,
            "txd-confirmation-both",
            tr("transactions:confirmation.both", &[("asset", &asset)]),
        ),
        (
            Amounts::Eur,
            "txd-confirmation-eur",
            t("transactions:confirmation.euro"),
        ),
    ]
    .into_iter()
    .map(|(mode, key, label)| {
        crate::ui::segment(tk, key, label, mode == p.amounts)
            .disabled(mode != Amounts::Original && !p.eur_available)
            .on_press(move |a: &mut App| select_amounts(a, mode))
    })
    .collect();
    let mut content = col()
        .w_full()
        .gap(tk.r(0.75))
        .child(
            text(t("transactions:confirmation.title"))
                .font(tk.tlg(600.))
                .color(tk.fg)
                .role("heading")
                .level(2),
        )
        .child(row().child(
            crate::ui::segmented(tk, choices).label(t("transactions:confirmation.amounts")),
        ));
    if p.error.is_none() || p.pdf.is_some() {
        content = content.child(p.viewer.embedded(
            tk,
            controls,
            (width - tk.r(2.5) - 2.).max(1.),
            height,
        ));
    }
    if let Some(key) = p.error {
        content = content.child(crate::ui::error_box(tk, t(key)));
    }
    content = content.children(crate::verify_qr::choice(
        a,
        tk,
        "txd-confirmation-proof",
        p.proof,
        |a| {
            if let Some(p) = preview_mut(a) {
                p.proof = !p.proof;
            }
        },
    ));
    let ready = p.pdf.is_some() && p.viewer.ready();
    let export = button(
        tk,
        "txd-confirmation-save",
        Variant::Default,
        Size::Sm,
        Some(&I::FILE_DOWN),
        &t("transactions:confirmation.save"),
        ready,
    )
    .help(t("transactions:confirmation.disclosure"));
    content = content.child(
        row()
            .w_full()
            .justify_end()
            .gap(tk.r(0.5))
            .child(
                crate::ui::outline_button(
                    tk,
                    "txd-confirmation-cancel",
                    None,
                    &t("common:actions.close"),
                )
                .on_press(close),
            )
            .child(if ready { export.on_press(save) } else { export }),
    );
    dialogs::dialog_capped(
        tk,
        layer,
        "txd-confirmation-dialog",
        width,
        width,
        content,
        close,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Privacy,
        tests::{answer, drop_answers, quiet_app},
    };
    use crate::txdetail::Tab;

    #[test]
    fn interrupted_save_leaves_no_partial_receipt_and_allows_retry() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("confirmation.pdf");
        let failed = crate::new_export::publish_new(
            &path,
            |file| {
                file.write_all(b"%PDF-")?;
                assert!(!path.exists());
                Err(std::io::ErrorKind::StorageFull.into())
            },
            |_| panic!("no directory sync before publication"),
        );
        assert_eq!(
            failed,
            Err(SaveError::NotSaved(std::io::ErrorKind::StorageFull))
        );
        assert!(dir.path().read_dir().unwrap().next().is_none());
        write_new(&path, b"%PDF-complete").unwrap();
        assert_eq!(std::fs::read(path).unwrap(), b"%PDF-complete");
    }

    #[test]
    fn save_preserves_the_preview_bytes_and_refuses_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("confirmation.pdf");
        let pdf = decode_pdf("255044462d312e370a00ff").unwrap();
        write_new(&path, &pdf).unwrap();
        assert!(write_new(&path, b"other").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"%PDF-1.7\n\x00\xff");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
        }
    }

    fn setup() -> App {
        let mut a = quiet_app();
        a.prefs.privacy = Privacy::Normal;
        a.reads.insert(
            "ui.profiles.snapshot".into(),
            Reply {
                kind: "ui.profiles.snapshot".into(),
                data: json!({"activeProfileId":"p","activeWorkspaceId":"w"}),
                error: None,
                error_detail: serde_json::Value::Null,
                elapsed: Default::default(),
            },
        );
        let mut o = Open::new("row", Tab::Details, vec![]);
        o.scope = Some(a.expected_scope());
        o.generation = Some(a.book_generation);
        o.loading = false;
        o.record = Some(
            json!({"id":"row","conf":1,"queueStatus":"completed","asset":"BTC","amountSat":-1500,"note":"Private","externalId":"ab".repeat(32)}),
        );
        a.detail.open = Some(Box::new(o));
        a
    }

    #[test]
    fn only_a_current_confirmed_payment_can_request_a_sheet() {
        for case in [
            "incoming",
            "outgoing",
            "paired",
            "unconfirmed",
            "excluded",
            "review",
            "dirty",
            "saving",
            "failed",
            "fee",
            "lost",
            "stolen",
            "override-fee",
            "override-lost",
            "override-stolen",
            "wrong-book",
            "hidden",
            "locked",
        ] {
            let mut a = setup();
            let o = a.detail.open.as_mut().unwrap();
            let r = o.record.as_mut().unwrap();
            match case {
                "incoming" => r["amountSat"] = json!(20),
                "outgoing" => {}
                "paired" => {
                    r["amountSat"] = json!(0);
                    r["pair"] = json!({"type":"transfer"});
                }
                "unconfirmed" => r["conf"] = json!(0),
                "excluded" => r["excluded"] = json!(true),
                "review" | "failed" => r["queueStatus"] = json!(case),
                "dirty" => o.draft.excluded = true,
                "saving" => o.saving = true,
                "fee" | "lost" | "stolen" => r["kind"] = json!(case),
                "override-fee" | "override-lost" | "override-stolen" => {
                    r["kind"] = json!("withdrawal");
                    r["kindOverride"] = json!(case.strip_prefix("override-").unwrap());
                }
                "wrong-book" => o.scope = None,
                "hidden" => a.prefs.privacy = Privacy::HideAmounts,
                "locked" => a.locked = true,
                _ => unreachable!(),
            }
            let serial = o.serial;
            let allowed = matches!(case, "incoming" | "outgoing" | "paired");
            assert_eq!(
                eligible(&a, a.detail.open.as_ref().unwrap()),
                allowed,
                "{case}"
            );
            assert!(a.sent.is_empty());
            open(&mut a, serial);
            assert_eq!(a.sent.len(), usize::from(allowed));
            if allowed {
                assert_eq!(
                    a.sent[0],
                    (
                        KIND.to_owned(),
                        json!({"report":"transaction_confirmation","page":1,
                    "options":{"transaction_id":"row","profile_id":"p","workspace_id":"w","language":lang().code()}})
                    )
                );
            }
        }
    }

    #[test]
    fn receipt_opens_above_the_sheet_and_dock_from_every_tab() {
        for width in [820., 1320.] {
            let size = (width, 800.);
            let spec = rune::AppSpec::new("receipt", size, setup, |a: &App, cx| {
                let mut layer = vec![];
                let dock = crate::txdetail::dock(a, cx, &a.tk(), &mut layer);
                row().w_full().h_full().children(dock).children(layer)
            });
            let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
            rt.state.shell.window_w = width;
            rt.state.shell.window_h = size.1;
            for tab in Tab::ALL {
                rt.update(|a, _| a.detail.open.as_mut().unwrap().tab = tab);
                rt.frame(1. / 60.);
                assert!(rt.find("txd-footer").is_none());
                let elements = rt.elements();
                let bounds = |key: &str| {
                    elements
                        .iter()
                        .find(|e| e.key.as_deref() == Some(key))
                        .unwrap()
                        .target
                };
                let [_, y, _, h] = bounds("txd-timestamp");
                let [x, top, w, height] = bounds("txd-export");
                assert!(top >= y + h && w == height);
                assert!(x + w <= bounds("txd-more")[0]);
                let before = rt.state.sent.len();
                rt.click("txd-export");
                rt.frame(1. / 60.);
                assert_eq!(
                    rt.state.sent.len(),
                    before,
                    "opening Export only lists options"
                );
                rt.click("txd-confirmation");
                rt.update(|a, _| preview_mut(a).unwrap().eur_available = true);
                rt.frame(1. / 60.);
                rt.click("txd-confirmation-eur");
                assert!(preview_mut(&mut rt.state).unwrap().amounts == Amounts::Eur);
                rt.frame(1. / 60.);
                rt.click("txd-confirmation-cancel");
                assert!(preview_mut(&mut rt.state).is_none());
            }
        }
    }

    #[test]
    fn changing_the_euro_option_replaces_the_file_and_preserves_zoom() {
        let mut a = setup();
        let serial = a.detail.open.as_ref().unwrap().serial;
        open(&mut a, serial);
        select_amounts(&mut a, Amounts::Eur);
        assert_eq!(a.sent.len(), 1);
        for (mode, expected) in [
            (Amounts::Both, json!("both")),
            (Amounts::Eur, json!("eur")),
            (Amounts::Original, json!(null)),
        ] {
            let p = preview_mut(&mut a).unwrap();
            p.eur_available = true;
            p.pdf = Some(Rc::from(&b"%PDF-old"[..]));
            p.viewer.set_zoom(Zoom::Width);
            select_amounts(&mut a, mode);
            let p = preview_mut(&mut a).unwrap();
            assert!(p.pdf.is_none());
            assert!(p.viewer.zoom == Zoom::Width);
            assert!(p.amounts == mode);
            assert_eq!(a.sent.last().unwrap().1["options"]["amounts"], expected);
        }
    }

    #[test]
    fn an_unsplit_debit_explains_why_no_receipt_can_be_saved() {
        let mut a = setup();
        let serial = a.detail.open.as_ref().unwrap().serial;
        open(&mut a, serial);
        let id = a
            .pending
            .iter()
            .find(|(_, (tag, _, _))| *tag == TAG)
            .unwrap()
            .0
            .clone();
        drop_answers(&mut a);
        crate::app::tests::refuse(&mut a, &id, "transaction_confirmation_unsplit_debit");
        a.pump();
        let p = preview_mut(&mut a).unwrap();
        assert_eq!(p.error, Some("transactions:confirmation.unsplitDebit"));
        assert!(p.pdf.is_none() && !p.eur_available);
    }

    #[test]
    fn only_a_save_makes_the_check_code_and_the_previewed_bytes_stay_exact() {
        let issued = || crate::check_image::ISSUED.with(std::cell::Cell::get);
        let mut a = setup();
        let serial = a.detail.open.as_ref().unwrap().serial;
        open(&mut a, serial);
        let tag = |(id, (tag, _, _)): (&String, &(&str, _, _))| (*tag == TAG).then(|| id.clone());
        let id = a.pending.iter().find_map(tag).unwrap();
        drop_answers(&mut a);
        answer(
            &mut a,
            &id,
            KIND,
            json!({"pages":1,"language":"en","pdf_hex":"255044462d312e370a00ff",
            "verify_labels":"|transaction-confirmation|1.2.3|abc1234",
            "sheets":[{"page":1,"svg":r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 595 842"><rect width="100" height="100"/></svg>"#}]}),
        );
        a.pump();
        assert_eq!(issued(), 0, "the preview made a code");
        let p = preview_mut(&mut a).unwrap();
        let (bytes, labels) = (p.pdf.clone().unwrap(), p.labels.clone());

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("confirmation.pdf");
        write(
            &mut a,
            &path,
            &bytes,
            &labels,
            crate::check_image::proving(),
        )
        .unwrap();
        assert_eq!(a.detail.confirmation_codes.len(), 1);
        assert!(
            a.toasts
                .iter()
                .all(|t| t.key != Some("txd-confirmation-saved"))
        );
        a.detail.confirmation_codes.pop().unwrap().complete(&mut a);
        let saved = a.toasts.last().unwrap();
        assert_eq!(saved.key, Some("txd-confirmation-saved"));
        assert!(saved.actions.iter().any(|action| action.id == "open"));
        assert!(saved.actions.iter().any(|action| action.id == "code"));
        assert_eq!(std::fs::read(&path).unwrap(), b"%PDF-1.7\n\x00\xff");
        let code = dir.path().join("confirmation.pdf.verify-qr.png");
        let png = std::fs::read(&code).unwrap();
        assert!(png.starts_with(b"\x89PNG"));
        let receipt = kassiber_verify::carried::export_png_receipt(&png).unwrap();
        if crate::check_image::proving() {
            let verified = kassiber_verify::ledger::verify_export(&receipt).unwrap();
            let data: serde_json::Value = serde_json::from_str(&verified).unwrap();
            kassiber_verify::local::compare_code(data["report"]["code"].as_str().unwrap(), &path)
                .unwrap();
        } else {
            assert!(receipt.is_empty());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(code.metadata().unwrap().permissions().mode() & 0o077, 0);
        }
        // A refused name leaves the file, and starts no code.
        assert!(write(&mut a, &path, b"%PDF-other", &labels, false).is_err());
        assert!(a.detail.confirmation_codes.is_empty());
        assert_eq!(dir.path().read_dir().unwrap().count(), 2);
    }

    #[test]
    fn a_preview_does_not_survive_masking_refresh_or_a_different_entry() {
        for case in ["shown", "hidden", "refresh", "switch", "closed"] {
            let mut a = setup();
            let serial = a.detail.open.as_ref().unwrap().serial;
            open(&mut a, serial);
            let id = a
                .pending
                .iter()
                .find(|(_, (tag, _, _))| *tag == TAG)
                .unwrap()
                .0
                .clone();
            drop_answers(&mut a);
            match case {
                "hidden" => a.prefs.privacy = Privacy::HideAmounts,
                "refresh" => a.book_generation += 1,
                "switch" => {
                    a.detail.open.as_mut().unwrap().record.as_mut().unwrap()["id"] = json!("other")
                }
                "closed" => close(&mut a),
                _ => {}
            }
            answer(
                &mut a,
                &id,
                KIND,
                json!({"pages":1,"language":"en","pdf_hex":"255044462d",
                "sheets":[{"page":1,"svg":r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 595 842"><rect width="100" height="100"/></svg>"#}]}),
            );
            a.pump();
            let o = a.detail.open.as_ref().unwrap();
            assert_eq!(
                o.confirmation.as_ref().is_some_and(|p| p.pdf.is_some()),
                case == "shown",
                "{case}"
            );
            assert!(a.read(KIND).is_none());
            let mut layer = Vec::new();
            dialogs::mount(&a, &a.tk(), o, &mut layer);
            assert_eq!(!layer.is_empty(), case == "shown");
        }
    }
}
