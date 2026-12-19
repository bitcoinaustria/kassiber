//! Independent, device-local permissions. None of these actions starts a session.
use super::{
    controls::{amber, group, muted, srow_a, switch},
    *,
};
use crate::{
    persist,
    ui::button::{Size, Variant, button},
};

pub(super) fn view(app: &App, tk: &Tk) -> El {
    let busy = crate::wallets::detail::pro_busy(app);
    let mut list = group().title(t("settings:groups.localFeatures"));
    type Toggle = (&'static str, &'static str, bool, bool, fn(&mut App, bool));
    let options: [Toggle; 3] = [
        (
            "experimentalPro",
            "pro",
            app.prefs.experimental_pro,
            busy,
            persist::set_pro,
        ),
        (
            "experimentalSync",
            "sync",
            app.prefs.experimental_sync,
            false,
            persist::set_sync,
        ),
        (
            "experimentalSharing",
            "sharing",
            app.prefs.experimental_sharing,
            busy,
            persist::set_sharing,
        ),
    ];
    for (name, key, on, blocked, set) in options {
        let label = t(&format!("settings:{name}.title"));
        let mut detail = col()
            .gap(tk.r(0.25))
            .child(muted(tk, t(&format!("settings:{name}.description"))));
        if key == "pro" || blocked {
            detail = detail.child(
                text(t(if blocked {
                    "settings:experimentalPro.busy"
                } else {
                    "settings:experimentalPro.warning"
                }))
                .font(tk.txs(500.))
                .color(amber(tk))
                .wrap(),
            );
        }
        let mut actions = vec![];
        if key == "sync" && on {
            actions.push(
                button(
                    tk,
                    "set-device-open",
                    Variant::Outline,
                    Size::Sm,
                    Some(&I::NETWORK),
                    &t("settings:nav.section.sync.label"),
                    true,
                )
                .on_press(|a: &mut App| {
                    super::open_index(a, SYNC);
                }),
            );
        }
        actions.push(switch(
            tk,
            format!("set-experimental-{key}"),
            on,
            &label,
            !blocked && !app.locked,
            set,
        ));
        list = list.row(srow_a(app, tk, &label, Some(detail), actions, Some(name)));
    }
    list.footer(t("settings:experimentalSync.note"))
        .build(app, tk)
}
