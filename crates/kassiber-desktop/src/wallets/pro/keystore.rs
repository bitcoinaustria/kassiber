//! Display-only views of public inputs. The daemon still checks the original
//! records (including BSMS proofs) and derives both addresses at review.
use super::*;
use bitcoin::bip32::{DerivationPath, Fingerprint};

#[derive(Clone, Copy)]
pub(super) enum Via {
    Device,
    Scan,
    File,
    Paste,
}

pub(super) struct Summary {
    via: Via,
    fingerprint: String,
    path: String,
    account: String,
    expanded: bool,
}

impl Summary {
    pub(super) fn collapse(&mut self) {
        self.expanded = false;
    }

    pub(super) fn read(s: &Setup, via: Via) -> Option<Self> {
        let slot = &s.slots[s.index];
        let raw = public_input(&slot.key.text)?;
        let record = if raw.starts_with("BSMS ") {
            raw.lines().nth(2)?
        } else {
            &raw
        };
        let json;
        let default_path;
        let (fingerprint, path, account) = if let Some(record) = record.strip_prefix('[') {
            let (origin, account) = record.split_once(']')?;
            let (fp, path) = origin.split_once('/')?;
            (fp, path, account)
        } else if record.starts_with('{') {
            json = serde_json::from_str(record).ok()?;
            s.script.export_fields(&json)?
        } else {
            default_path = account_path(s)?;
            (slot.fp.text.trim(), default_path.as_str(), record)
        };
        let path = path.parse::<DerivationPath>().ok()?;
        if !s.script.accepts(&path, s.network == "main", slot.custom)
            || (slot.custom && account_path(s)?.parse::<DerivationPath>().ok()? != path)
            || (!slot.fp.text.trim().is_empty()
                && !slot.fp.text.trim().eq_ignore_ascii_case(fingerprint))
        {
            return None;
        }
        Some(Self {
            via,
            fingerprint: fingerprint.parse::<Fingerprint>().ok()?.to_string(),
            path: format!("m/{path}"),
            account: account.to_owned(),
            expanded: false,
        })
    }

    pub(super) fn panel(&self, a: &App, tk: &Tk, layout: workspace::Layout, slot: &Slot) -> El {
        let bsms = slot.key.text.trim().starts_with("BSMS ");
        let method = match self.via {
            Via::Device => "USB".to_owned(),
            Via::Scan => t("connections:pro.qrSource"),
            Via::File => t("connections:pro.fileSource"),
            Via::Paste => t("connections:pro.publicSource"),
        };
        let source = if bsms {
            format!("BSMS 1.0 · {method}")
        } else {
            method
        };
        let name = field(tk, "signerName", &slot.name, |a| {
            &mut a.wallets.pro.signer().name
        });
        let mut title = row()
            .w_full()
            .center_y()
            .gap(tk.r(0.55))
            .child(slot.model.map_or_else(
                || ic(&I::KEY_ROUND, tk.r(1.05), tk.muted_fg),
                |m| usb::logo(a, tk, m.source()),
            ))
            .child(
                text(slot.model.map_or_else(
                    || source.clone(),
                    |model| format!("{} · {source}", model.label()),
                ))
                .font(tk.tsm(600.))
                .color(tk.fg)
                .grow(1.)
                .w(0.)
                .wrap(),
            );
        if slot.source == Source::Public {
            title = title.child(
                button(
                    tk,
                    "pro-key-edit",
                    Variant::Ghost,
                    Size::Sm,
                    Some(&I::SQUARE_PEN),
                    &t("connections:draft.edit"),
                    true,
                )
                .on_press(|a: &mut App| {
                    a.wallets.pro.signer().summary = None;
                }),
            );
        }
        let value = |v: &str| {
            text(v.to_owned())
                .font(tk.tsm(500.).mono())
                .color(tk.fg)
                .wrap_anywhere()
                .min_w(0.)
                .shrink()
        };
        let fingerprint = row()
            .w_full()
            .center_y()
            .gap(tk.r(0.65))
            .children(slot.lifehash(tk, &self.fingerprint, tk.r(2.25)))
            .child(
                col()
                    .gap(tk.r(0.3))
                    .child(ui::label(tk, &t("connections:pro.fingerprint")))
                    .child(value(&self.fingerprint)),
            );
        let path = col()
            .w_full()
            .gap(tk.r(0.3))
            .child(ui::label(tk, &t("connections:pro.path")))
            .child(value(&self.path));
        let account = if self.expanded {
            self.account.clone()
        } else {
            // public_input admits only ASCII extended keys of 100..=120 bytes.
            format!(
                "{}…{}",
                &self.account[..10],
                &self.account[self.account.len() - 8..]
            )
        };
        let toggle = crate::ui::icon_button(
            tk,
            "pro-show-key",
            if self.expanded { &I::EYE_OFF } else { &I::EYE },
            &t(if self.expanded {
                "connections:pro.hideAccountKey"
            } else {
                "connections:pro.showAccountKey"
            }),
        )
        .on_press(|a: &mut App| {
            if let Some(summary) = &mut a.wallets.pro.signer().summary {
                summary.expanded = !summary.expanded;
            }
        });
        let key = row()
            .w_full()
            .center_y()
            .gap(tk.r(0.5))
            .child(
                col()
                    .w(0.)
                    .grow(1.)
                    .gap(tk.r(0.3))
                    .child(ui::label(tk, &t("connections:pro.xpub")))
                    .child(value(&account).w_full()),
            )
            .child(toggle);
        let source = ui::group(
            tk,
            vec![
                ui::label(tk, &t("connections:pro.via")),
                title.min_h(tk.r(2.25)),
            ],
        );
        col()
            .key("pro-key-summary")
            .w_full()
            .gap(tk.r(0.9))
            .child(setup_columns(tk, layout, name, source))
            .child(
                ui::card(tk)
                    .padding(tk.r(0.95))
                    .gap(tk.r(0.85))
                    .child(setup_columns(tk, layout, fingerprint, path))
                    .child(workspace::divider(tk))
                    .child(key),
            )
            .children(bsms.then(|| ui::helper(tk, &t("connections:draft.bsmsPending"))))
    }
}

impl Slot {
    pub(super) fn fingerprint(&self) -> &str {
        if let Some(summary) = &self.summary {
            return &summary.fingerprint;
        }
        let value = self.fp.text.trim();
        if value.parse::<Fingerprint>().is_ok() {
            value
        } else {
            ""
        }
    }

    // One cached image per slot, discarded with the setup. The input is the
    // four fingerprint bytes, not their hex spelling or the account xpub.
    pub(super) fn lifehash(&self, tk: &Tk, value: &str, size: f32) -> Option<El> {
        let fp = value.parse::<Fingerprint>().ok()?;
        let mut cache = self.image.borrow_mut();
        if cache.as_ref().is_none_or(|(last, _)| *last != fp) {
            let image =
                bc_lifehash::make_from_data(fp.as_bytes(), bc_lifehash::Version::Version2, 1, true);
            *cache = Some((
                fp,
                rune::Pixels::from_rgba(image.width as u32, image.height as u32, image.colors),
            ));
        }
        Some(
            rune::el()
                .pixels(&cache.as_ref()?.1)
                .size(size, size)
                .radius(size * 0.15)
                .border(1., tk.fg.alpha(0.16))
                .inert()
                .a11y_hidden(),
        )
    }
}

pub(super) fn policy(tk: &Tk, s: &Setup) -> El {
    let aliases = s
        .slots
        .iter()
        .enumerate()
        .map(|(i, slot)| {
            let label = slot.name.text.trim();
            if label.is_empty()
                || label.chars().count() > 40
                || !label
                    .chars()
                    .all(|c| c.is_alphanumeric() || " ._-'’".contains(c))
            {
                format!("#{}", i + 1)
            } else {
                label.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let summary = s.script.policy_text(s.k, &aliases);
    row()
        .key("pro-policy-summary")
        .w_full()
        .center_y()
        .gap(tk.r(0.6))
        .child(ic(&I::WORKFLOW, tk.r(1.), tk.muted_fg))
        .child(
            text(summary.clone())
                .font(tk.tsm(500.).mono())
                .color(tk.fg)
                .w(0.)
                .grow(1.)
                .help_when_truncated(summary)
                .truncate(),
        )
}

#[cfg(all(test, feature = "tooling"))]
mod tests {
    use super::*;

    #[test]
    fn summary_follows_the_selected_account_and_hides_it_again_on_navigation() {
        let mut s = Setup {
            network: "signet".into(),
            ..Default::default()
        };
        s.resize(3);
        s.select(0);
        let (fp, key) = simulation::account(usb::Device::BitBox, Script::Wsh).unwrap();
        let (_, other) = simulation::account(usb::Device::BitBox, Script::Wpkh).unwrap();
        let export = json!({
            "xfp": fp.to_string().to_uppercase(),
            "bip84": {"xpub": other.to_string(), "deriv": "m/84'/1'/0'"},
            "bip48_2": {"xpub": key.to_string(), "deriv": "m/48'/1'/0'/2'"},
            "notes": "private"
        });
        accept(&mut s, Some(export.to_string()), Via::File);
        assert!(!s.signer().key.text.contains("private"));
        let summary = s.signer().summary.as_mut().unwrap();
        assert_eq!(summary.account, key.to_string());
        assert_eq!(summary.path, "m/48'/1'/0'/2'");
        assert_eq!(summary.fingerprint, fp.to_string());
        summary.expanded = true;
        s.select(1);
        assert!(s.signer().fingerprint().is_empty());
        s.select(0);
        assert!(!s.signer().summary.as_ref().unwrap().expanded);
        s.switch_script(Script::ShWsh);
        assert!(s.signer().summary.is_none() && s.signer().fingerprint().is_empty());
    }

    #[test]
    fn pasted_origins_do_not_hide_conflicting_manual_values_or_replace_bsms_proofs() {
        let mut s = Setup {
            network: "signet".into(),
            ..Default::default()
        };
        s.resize(2);
        s.select(0);
        let (fp, key) = simulation::account(usb::Device::Trezor, Script::Wsh).unwrap();
        let origin = format!("[{fp}/48'/1'/0'/2']{key}");
        s.signer().source = Source::Public;
        s.signer().key = TextEdit::new(&origin);
        s.signer().fp = TextEdit::new("12345678");
        assert!(Summary::read(&s, Via::Paste).is_none());
        s.signer().fp = TextEdit::default();
        s.signer().custom = true;
        s.signer().path = TextEdit::new("m/48'/1'/7'/2'");
        assert!(Summary::read(&s, Via::Paste).is_none());
        s.signer().custom = false;
        let record = format!("BSMS 1.0\n00\n{origin}\nBackup\n{}", "A".repeat(88));
        accept(&mut s, Some(record.clone()), Via::Scan);
        assert_eq!(s.signer().fingerprint(), fp.to_string());
        assert_eq!(s.signer().key.text, record);
        assert!(s.review.is_none());
    }
}
