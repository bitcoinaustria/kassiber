use super::*;
// Stable persisted codes. Append new choices, never reorder or reuse a code.
const DEVICES: &[&str] = &[
    "",
    "BitBox02",
    "Trezor One",
    "Trezor Model T",
    "Trezor Safe 3",
    "Trezor Safe 5",
    "Ledger Nano S Plus",
    "Ledger Nano X",
    "COLDCARD Mk4",
    "COLDCARD Q",
    "Jade",
    "Passport",
    "Specter DIY",
];
const ROLES: &[&str] = &[
    "none",
    "personal",
    "management",
    "finance",
    "operations",
    "external",
];
const LABELS: &[&str] = &["none", "primary", "secondary", "reserve", "temporary"];

impl Metadata {
    pub(super) fn valid(&self) -> bool {
        (self.device as usize) < DEVICES.len()
            && (self.role as usize) < ROLES.len()
            && (self.label as usize) < LABELS.len()
    }
    pub(super) fn summary(&self) -> Vec<String> {
        let mut v = vec![];
        if self.device > 0 {
            v.push(DEVICES[self.device as usize].into());
        }
        if self.role > 0 {
            v.push(label(ROLES[self.role as usize]));
        }
        if self.label > 0 {
            v.push(label(LABELS[self.label as usize]));
        }
        v
    }
}

pub(in crate::wallets::detail) fn metadata(a: &App, fp: &str) -> Option<Metadata> {
    let id = key(bound(a)?, fp)?;
    Some(
        a.wallets
            .detail
            .local
            .log
            .as_ref()
            .and_then(|l| l.metadata.get(&id))
            .copied()
            .unwrap_or_default(),
    )
}

pub(in crate::wallets::detail) fn editor(
    a: &App,
    tk: &Tk,
    fp: &str,
    draft: Metadata,
) -> Option<El> {
    metadata(a, fp)?;
    if a.wallets.detail.local.failed {
        return Some(ui::helper(tk, &label("failed")));
    }
    let mut panel = col()
        .w_full()
        .gap(tk.r(0.45))
        .child(ui::label(tk, &label("metadata")));
    for (field, choices, selected) in [
        ("device", DEVICES, draft.device),
        ("role", ROLES, draft.role),
        ("tag", LABELS, draft.label),
    ] {
        let open = a.wallets.detail.signers.as_ref()?.field == Some(field);
        let value = if selected == 0 {
            label("none")
        } else if field == "device" {
            choices[selected as usize].into()
        } else {
            label(choices[selected as usize])
        };
        let title = label(field);
        panel = panel.child(
            ui::select_trigger(
                tk,
                &format!("meta-{field}"),
                &title,
                &format!("{title} · {value}"),
                crate::ui::oneline::Cut::End,
                open,
            )
            .on_press(move |a: &mut App| {
                if let Some(h) = &mut a.wallets.detail.signers {
                    h.field = (!open).then_some(field);
                }
            }),
        );
        if !open {
            continue;
        }
        let mut line = row().w_full().flex_wrap().gap(tk.r(0.25));
        for (i, k) in choices.iter().enumerate() {
            let name = if i == 0 {
                label("none")
            } else if field == "device" {
                k.to_string()
            } else {
                label(k)
            };
            let pick = button(
                tk,
                format!("local-{field}-{i}"),
                if i == selected as usize {
                    Variant::Default
                } else {
                    Variant::Outline
                },
                Size::Sm,
                None,
                &name,
                true,
            )
            .on_press(move |a: &mut App| {
                if let Some(h) = &mut a.wallets.detail.signers {
                    h.field = None;
                    match field {
                        "device" => h.metadata.device = i as u8,
                        "role" => h.metadata.role = i as u8,
                        _ => h.metadata.label = i as u8,
                    }
                }
            });
            line = line.child(pick);
        }
        panel = panel.child(line);
    }
    Some(panel)
}

pub(in crate::wallets::detail) fn save_metadata(a: &mut App, fp: &str, m: Metadata) -> bool {
    let Some(old) = metadata(a, fp) else {
        return true;
    };
    if old == m {
        return true;
    }
    let Some(k) = bound(a).and_then(|v| key(v, fp)) else {
        return false;
    };
    if a.wallets
        .detail
        .local
        .change(|log| {
            if m == Metadata::default() {
                log.metadata.remove(&k);
            } else {
                log.metadata.insert(k, m);
            }
        })
        .is_err()
    {
        failed(a);
        return false;
    }
    true
}
