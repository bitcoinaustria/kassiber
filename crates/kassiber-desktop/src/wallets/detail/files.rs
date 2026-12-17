//! Local receipts belong to the wallet or to a single draft. Neither paths nor actions go
//! into notifications, the wallet's optional check history or daemon requests.
use super::{App, El, I, Tk, col, row, signers, t, text};
use crate::{toastopen, ui};
use std::path::Path;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Addresses,
    SignedAddresses,
    Configuration,
    Descriptor,
    #[cfg(feature = "pro")]
    Message,
    #[cfg(feature = "pro")]
    Payment,
    #[cfg(feature = "pro")]
    ReceiptPdf,
    #[cfg(feature = "pro")]
    Recipients,
}

pub(super) struct Receipt {
    kind: Kind,
    target: toastopen::Saved,
    collapsed: bool,
}

impl Receipt {
    fn actions(&self) -> Vec<toastopen::ToastAction> {
        // A text extension alone does not make a descriptor or Base64 PSBT
        // suitable for handing to an external application.
        let ext = self
            .target
            .path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        let open = match self.kind {
            Kind::Addresses | Kind::SignedAddresses => ext.eq_ignore_ascii_case("csv"),
            #[cfg(feature = "pro")]
            Kind::Recipients => ext.eq_ignore_ascii_case("csv"),
            #[cfg(feature = "pro")]
            Kind::ReceiptPdf => ext.eq_ignore_ascii_case("pdf"),
            _ => false,
        };
        let mut actions = toastopen::actions(Some(self.target.clone()));
        actions.retain(|a| open || a.id != "open");
        actions
    }
}

fn slot(a: &mut App) -> &mut Option<Receipt> {
    let d = &mut a.wallets.detail;
    #[cfg(feature = "pro")]
    if let Some(f) = &mut d.draft {
        return &mut f.saved;
    }
    &mut d.saved
}

fn current(a: &App) -> Option<&Receipt> {
    let d = &a.wallets.detail;
    #[cfg(feature = "pro")]
    if let Some(f) = &d.draft {
        return f.saved.as_ref();
    }
    d.saved.as_ref()
}

pub(super) fn saved(a: &mut App, path: &Path, kind: Kind) {
    let target = toastopen::Saved::from_path(path, false);
    *slot(a) = target.filter(|s| !s.dir).map(|target| Receipt {
        kind,
        target,
        collapsed: false,
    });
    if current(a).is_none() {
        a.toast(crate::app::ToastTone::Success, &t(title(kind)), None, None);
    }
}

fn title(kind: Kind) -> &'static str {
    if kind == Kind::SignedAddresses {
        "connections:explorer.signedSaved"
    } else {
        "connections:draft.saved"
    }
}

pub(super) fn card(a: &App, tk: &Tk, kinds: &[Kind]) -> Option<El> {
    let receipt = current(a)?;
    if !signers::visible(a) || !kinds.contains(&receipt.kind) {
        return None;
    }
    let expanded = !receipt.collapsed;
    let summary = format!("{} · {}", t(title(receipt.kind)), receipt.target.name());
    let mut body = col()
        .key("wd-saved")
        .role("status")
        .instant_changes()
        .w_full()
        .padding(tk.r(0.65))
        .gap(tk.r(0.35))
        .radius(tk.r(0.55))
        .fill(tk.good.solid.alpha(0.075))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.45))
                .child(ui::ic(&I::CIRCLE_CHECK, tk.r(1.), tk.good.text))
                .child(
                    text(summary)
                        .font(tk.tsm(550.))
                        .color(tk.fg)
                        .w(0.)
                        .grow(1.)
                        .wrap_anywhere(),
                )
                .child(
                    ui::icon_button(
                        tk,
                        "wd-file-toggle",
                        if expanded {
                            &I::CHEVRON_UP
                        } else {
                            &I::CHEVRON_DOWN
                        },
                        &t(if expanded {
                            "reports:print.collapse"
                        } else {
                            "reports:print.expand"
                        }),
                    )
                    .expanded(expanded)
                    .on_press(|a: &mut App| {
                        if let Some(r) = slot(a) {
                            r.collapsed = !r.collapsed;
                        }
                    }),
                )
                .child(
                    ui::icon_button(tk, "wd-file-close", &I::X, &t("common:actions.close"))
                        .on_press(|a: &mut App| *slot(a) = None),
                ),
        );
    if expanded && let Some(folder) = receipt.target.path.parent() {
        body = body.child(
            row()
                .w_full()
                .gap(tk.r(0.5))
                .center_y()
                .flex_wrap()
                .child(
                    text(folder.display().to_string())
                        .font(tk.txs(400.))
                        .color(tk.muted_fg)
                        .min_w(tk.r(9.))
                        .grow(1.)
                        .wrap_anywhere(),
                )
                .child(toastopen::buttons(tk, &receipt.actions(), "wd-file", None)),
        );
    }
    Some(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Privacy;

    #[cfg(feature = "pro")]
    #[test]
    fn replacing_a_draft_drops_its_export_receipt() {
        let mut a = super::super::menu::test_wallet();
        let dir = crate::persist::file::temp_dir("draft-receipt");
        let path = dir.join("payment.psbt");
        std::fs::write(&path, "demo").unwrap();
        a.wallets.detail.draft = Some(Default::default());
        saved(&mut a, &path, Kind::Payment);
        assert!(current(&a).is_some());
        a.wallets.detail.draft = None;
        assert!(current(&a).is_none());
        a.wallets.detail.draft = Some(Default::default());
        assert!(current(&a).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_a_document_gets_open_and_private_views_drop_the_path() {
        let mut a = super::super::menu::test_wallet();
        let dir = crate::persist::file::temp_dir("wallet-receipt");
        let path = dir.join("wallet.csv");
        std::fs::write(&path, "demo").unwrap();
        let tk = Tk::new(true, 1.);
        for kind in [Kind::Addresses, Kind::Configuration, Kind::Descriptor] {
            saved(&mut a, &path, kind);
            let actions = a.wallets.detail.saved.as_ref().unwrap().actions();
            assert!(actions.iter().any(|a| a.id == "reveal"));
            assert_eq!(
                actions.iter().any(|a| a.id == "open"),
                kind == Kind::Addresses
            );
            assert!(card(&a, &tk, &[kind]).is_some());
        }
        let kinds = [Kind::Descriptor];
        a.prefs.privacy = Privacy::HideAll;
        assert!(card(&a, &tk, &kinds).is_none());
        super::super::poll(&mut a, &mut rune::Tx::default());
        assert!(a.wallets.detail.saved.is_none());
        a.prefs.privacy = Privacy::Normal;
        saved(&mut a, &path, Kind::Descriptor);
        a.book_generation += 1;
        assert!(card(&a, &tk, &kinds).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
