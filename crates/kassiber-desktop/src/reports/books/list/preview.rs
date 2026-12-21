//! Opt-in desktop design comparison. No changes to the saved preferences or project lifecycle.
use super::*;
use rune::Color;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layout {
    Folders,
    Shelf,
    Table,
}

impl Layout {
    pub fn requested() -> Option<Self> {
        match std::env::var("KASSIBER_BOOKS_PREVIEW").as_deref() {
            Ok("folders") => Some(Self::Folders),
            Ok("shelf") => Some(Self::Shelf),
            Ok("table") => Some(Self::Table),
            _ => None,
        }
    }

    fn switcher(self, tk: &Tk) -> El {
        let mut options = row()
            .gap(tk.r(0.25))
            .center_y()
            .role("group")
            .label(t("onboarding:books.preview.switch"));
        for (layout, key) in [
            (Self::Folders, "folder"),
            (Self::Shelf, "shelf"),
            (Self::Table, "table"),
        ] {
            let style = if layout == self {
                Variant::Outline
            } else {
                Variant::Ghost
            };
            options = options.child(
                button(
                    tk,
                    format!("books-preview-{key}"),
                    style,
                    Size::Xs,
                    None,
                    &t(&format!("onboarding:books.preview.{key}")),
                    true,
                )
                .on_press(move |a: &mut App| {
                    a.reports.books.popup = None;
                    a.book_preview = Some(layout);
                }),
            );
        }
        row().w_full().justify_center().pt(tk.r(1.0)).child(options)
    }
}

/// Other databases only provide their public aliases and encryption flags.
pub(super) struct Set<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub encrypted: bool,
}

pub(super) struct Catalog<'a> {
    pub current: &'a str,
    pub managed: bool,
    pub others: Vec<Set<'a>>,
}

pub(super) struct Page<'a> {
    pub app: &'a App,
    pub tk: &'a Tk,
    pub layout: Layout,
    pub catalog: Catalog<'a>,
    pub width: f32,
    pub profiles: &'a model::Profiles,
}

impl Page<'_> {
    pub fn render(&self, visible: &[Workspace], filter: El, layer: &mut Vec<El>) -> El {
        let tk = self.tk;
        let mut groups = col().w_full().gap(tk.r(0.75));
        if self.profiles.profile_count() > model::BOOK_FILTER_THRESHOLD {
            groups = groups.child(filter);
        }
        for w in visible {
            let active = &self.profiles.active_profile;
            let grouped = self.profiles.workspaces.len() > 1;
            if self.layout == Layout::Folders || w.profiles.is_empty() {
                groups = groups.child(workspace_section(self.app, tk, active, w, layer, grouped));
            } else {
                groups = groups.child(workspace_heading(self.app, tk, active, w, layer, grouped));
                groups = groups.child(if self.layout == Layout::Shelf {
                    self.shelf(w, layer)
                } else {
                    self.table(w, layer)
                });
            }
        }
        if visible.is_empty() {
            groups = groups.child(
                text(t("onboarding:books.filter.noMatches"))
                    .font(tk.tsm(400.))
                    .color(tk.muted_fg),
            );
        }

        let mut content = col().w_full().gap(tk.r(1.0));
        match self.layout {
            Layout::Folders => {
                let mut top = row().w_full().center_y().gap(tk.r(0.5)).child(
                    text(t("onboarding:books.sets.title"))
                        .font(tk.txl(600.))
                        .color(tk.fg)
                        .grow(1.)
                        .role("heading"),
                );
                if self.catalog.managed {
                    top = top.child(new_set(tk));
                }
                content = content.child(top).child(
                    surface(tk)
                        .w_full()
                        .padding(tk.r(1.))
                        .gap(tk.r(0.5))
                        .child(self.identity(&I::FOLDER_OPEN))
                        .child(
                            col()
                                .w_full()
                                .pl(tk.r(0.875))
                                .border_sides([0., 0., 0., 2.], tk.chart_btc.alpha(0.4))
                                .child(groups),
                        ),
                );
                let mut rest = col().w_full();
                for set in &self.catalog.others {
                    rest = rest.child(self.set_line(set));
                }
                content = content.child(rest);
            }
            Layout::Shelf => {
                let mut top = row().w_full().center_y().gap(tk.r(0.75)).child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(tk.r(0.375))
                        .child(self.picker(layer))
                        .child(self.security()),
                );
                if self.catalog.managed {
                    top = top.child(new_set(tk));
                }
                content = content.child(top).child(groups);
            }
            Layout::Table => {
                let books = col()
                    .gap(tk.r(0.75))
                    .child(self.identity(&I::DATABASE))
                    .child(groups);
                let mut sets = col().gap(tk.r(0.375)).child(
                    text(t("onboarding:books.preview.others"))
                        .font(tk.tsm(600.))
                        .color(tk.fg)
                        .role("heading"),
                );
                for set in &self.catalog.others {
                    sets = sets.child(self.set_line(set));
                }
                if self.catalog.managed {
                    sets = sets
                        .child(el().h(tk.r(0.25)))
                        .child(new_set(tk).w_full())
                        .child(
                            text(t("onboarding:books.sets.hint"))
                                .font(tk.txs(400.))
                                .color(tk.muted_fg)
                                .wrap()
                                .w_full(),
                        );
                }
                content = if !self.catalog.managed {
                    content.child(books.w_full())
                } else if self.split() {
                    content.child(
                        row()
                            .w_full()
                            .gap(tk.r(1.75))
                            .child(books.grow(1.).min_w(0.))
                            .child(
                                sets.w(tk.r(16.))
                                    .pl(tk.r(1.25))
                                    .border_sides([0., 0., 0., 1.], tk.border),
                            ),
                    )
                } else {
                    content.child(books.w_full()).child(sets.w_full())
                };
            }
        }
        if !self.catalog.managed {
            content = content.child(
                text(t("onboarding:books.sets.fixed"))
                    .font(tk.txs(400.))
                    .color(tk.muted_fg)
                    .wrap()
                    .w_full(),
            );
        }
        let max_width = match self.layout {
            Layout::Folders => 54.,
            Layout::Shelf => 68.,
            Layout::Table => 86.,
        };
        col().w_full().items_center().pt(tk.r(0.625)).child(
            content
                .max_w(tk.r(max_width))
                .child(self.layout.switcher(tk)),
        )
    }

    fn split(&self) -> bool {
        self.width >= self.tk.r(61.)
    }

    fn identity(&self, icon: &'static rune::Icon) -> El {
        let tk = self.tk;
        row()
            .w_full()
            .center_y()
            .gap(tk.r(0.875))
            .child(
                row()
                    .size(tk.r(2.875), tk.r(2.875))
                    .center()
                    .radius(tk.r(0.75))
                    .fill(tk.chart_btc.alpha(0.12))
                    .child(ic(
                        icon,
                        tk.r(1.5),
                        if tk.dark { tk.chart_btc } else { tk.warn.text },
                    )),
            )
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(tk.r(0.25))
                    .child(
                        text(self.catalog.current.to_owned())
                            .font(tk.tlg(600.))
                            .color(tk.fg)
                            .truncate()
                            .role("heading"),
                    )
                    .child(self.security()),
            )
    }

    fn security(&self) -> El {
        let tk = self.tk;
        let encrypted = self.app.encrypted;
        row()
            .gap(tk.r(0.375))
            .center_y()
            .w_full()
            .child(ic(
                if encrypted {
                    &I::LOCK_KEYHOLE
                } else {
                    &I::LOCK_OPEN
                },
                tk.r(0.875),
                tk.muted_fg,
            ))
            .child(
                text(t(if encrypted {
                    "onboarding:books.sets.encrypted"
                } else {
                    "onboarding:books.sets.plain"
                }))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .grow(1.)
                .min_w(0.)
                .wrap(),
            )
    }

    fn set_line(&self, set: &Set<'_>) -> El {
        let tk = self.tk;
        let folder = self.layout == Layout::Folders;
        let id = set.id.to_owned();
        let state = t(if set.encrypted {
            "onboarding:import.encrypted"
        } else {
            "onboarding:import.plaintext"
        });
        let mut line = row()
            .w_full()
            .center_y()
            .gap(tk.r(0.625))
            .py(tk.r(if folder { 1. } else { 0.75 }))
            .px(tk.r(if folder { 1. } else { 0.375 }))
            .key(format!("books-project-{id}"))
            .role("button")
            .label(format!("{} · {state}", set.name))
            .hover(tk.row_hover)
            .focus_highlight(tk.accent)
            .focusable(true)
            .on_press(move |app: &mut App| crate::shell::books::select_project(app, &id))
            .child(ic(
                if folder { &I::FOLDER } else { &I::DATABASE },
                tk.r(if folder { 1.25 } else { 1. }),
                tk.muted_fg,
            ))
            .child(
                text(set.name.to_owned())
                    .font(tk.tsm(500.))
                    .color(tk.fg)
                    .truncate()
                    .grow(1.)
                    .min_w(0.),
            );
        if folder {
            line = line
                .border_sides([0., 0., 1., 0.], tk.border)
                .child(text(state).font(tk.txs(400.)).color(tk.muted_fg));
        }
        line.child(ic(
            if set.encrypted {
                &I::LOCK
            } else {
                &I::CHEVRON_RIGHT
            },
            tk.r(0.875),
            tk.muted_fg,
        ))
    }

    fn picker(&self, layer: &mut Vec<El>) -> El {
        let tk = self.tk;
        let key = "books-picker";
        let title = self.catalog.current.to_owned();
        let label = t("onboarding:books.preview.choose");
        let trigger = row().key(key).center_y().gap(tk.r(0.625)).child(
            text(title.clone())
                .font(tk.txl(600.))
                .color(tk.fg)
                .truncate()
                .shrink(),
        );
        if self.catalog.others.is_empty() {
            return trigger.role("heading");
        }
        let open = self.app.reports.books.popup.as_deref() == Some(key);
        if open {
            let items = self
                .catalog
                .others
                .iter()
                .map(|set| {
                    let id = set.id.to_owned();
                    let key = format!("books-project-{id}");
                    let item = kit::menu_item(
                        tk,
                        &key,
                        if set.encrypted {
                            &I::LOCK
                        } else {
                            &I::DATABASE
                        },
                        set.name,
                    )
                    .on_press(move |a: &mut App| {
                        kit::close_popup(a);
                        crate::shell::books::select_project(a, &id);
                    });
                    (item, key, set.name.to_owned())
                })
                .collect();
            kit::dropdown(tk, layer, key, tk.r(17.), Placement::BottomStart, items);
        }
        crate::ui::popup::trigger(
            trigger
                .role("button")
                .focusable(true)
                .label(format!("{label} · {title}"))
                .hover_group()
                .child(ic(&I::CHEVRONS_UP_DOWN, tk.r(1.125), tk.muted_fg).group_opacity(0.8, 1.)),
            crate::ui::popup::Kind::Menu,
            open,
            move |a: &mut App| {
                a.reports.books.popup = (!open).then(|| key.into());
            },
        )
    }

    fn shelf(&self, w: &Workspace, layer: &mut Vec<El>) -> El {
        let tk = self.tk;
        let columns = if self.width >= tk.r(45.) {
            3
        } else if self.width >= tk.r(29.) {
            2
        } else {
            1
        };
        let mut grid = col().w_full().gap(tk.r(0.875));
        for books in w.profiles.chunks(columns) {
            let mut strip = row().w_full().gap(tk.r(0.875));
            for p in books {
                let active = self.profiles.active_profile == p.id;
                let ink = if active {
                    tk.chart_btc
                } else if p.name.bytes().next().unwrap_or_default() % 2 == 0 {
                    tk.chart_basis
                } else {
                    tk.chart_value
                };
                let mut cover = col()
                    .w_full()
                    .padding(tk.r(1.))
                    .gap(tk.r(0.875))
                    .radius(tk.r(0.75))
                    .fill(tk.card)
                    .border(1., if active { ink.alpha(0.65) } else { tk.border })
                    .child(
                        row()
                            .w_full()
                            .gap(tk.r(0.875))
                            .center_y()
                            .child(book_cover(tk, p, ink))
                            .child(
                                col()
                                    .grow(1.)
                                    .min_w(0.)
                                    .gap(tk.r(0.25))
                                    .child(
                                        text(p.name.clone())
                                            .font(tk.tbase(600.))
                                            .color(tk.fg)
                                            .truncate(),
                                    )
                                    .child(
                                        text(format!(
                                            "{} · {}",
                                            model::region_label(p.country()),
                                            p.fiat_currency
                                        ))
                                        .font(tk.txs(400.))
                                        .color(tk.muted_fg)
                                        .truncate(),
                                    ),
                            ),
                    );
                if p.preview {
                    cover = cover.child(preview_badge(tk));
                }
                if let Some(note) = self.note(p) {
                    cover = cover.child(
                        text(note)
                            .font(tk.txs(400.))
                            .color(tk.muted_fg)
                            .wrap()
                            .w_full(),
                    );
                }
                if let Some((tone, label)) = book_status(self.app, p, active) {
                    cover =
                        cover.child(crate::ui::table::chip(tk, tone, None, label).role("status"));
                }
                let wallets = p
                    .wallets
                    .parse::<usize>()
                    .map(|n| tc("chrome:bookSwitcher.wallets", n, &[]))
                    .unwrap_or_default();
                let bottom = row()
                    .w_full()
                    .gap(tk.r(0.375))
                    .center_y()
                    .border_sides([1., 0., 0., 0.], tk.border)
                    .pt(tk.r(0.5))
                    .child(
                        text(wallets)
                            .font(tk.txs(400.))
                            .color(tk.muted_fg)
                            .truncate()
                            .grow(1.)
                            .min_w(0.),
                    )
                    .child(self.action(p))
                    .child(row_menu(self.app, tk, layer, p, w));
                strip = strip.child(
                    self.interactive(cover.child(bottom), p)
                        .w(0.)
                        .grow(1.)
                        .min_w(0.),
                );
            }
            for _ in books.len()..columns {
                strip = strip.child(el().w(0.).grow(1.));
            }
            grid = grid.child(strip);
        }
        grid
    }

    fn note(&self, p: &Profile) -> Option<String> {
        let mut notes = Vec::new();
        if let Some(m) = &p.gains_algorithm {
            notes.push(model::method_label(m));
        }
        if let Some(pool) = p.pool_scope.as_deref().filter(|s| *s != "global") {
            notes.push(model::pool_scope_label(pool));
        }
        if let Some(cal) = calendar_note(self.app, p) {
            notes.push(cal);
        }
        (!notes.is_empty()).then(|| notes.join(" · "))
    }

    fn interactive(&self, line: El, p: &Profile) -> El {
        let line = line.key(format!("books-row-{}", p.id));
        if self.profiles.active_profile == p.id {
            return line.role("group").label(p.name.clone());
        }
        let id = p.id.clone();
        let enabled = self.app.reports.books.pending_open.is_none();
        line.role("button")
            .label(tr(
                "onboarding:books.profileCard.switchTo",
                &[("name", &p.name)],
            ))
            .focusable(enabled)
            .disabled(!enabled)
            .hover(self.tk.row_hover)
            .focus_highlight(self.tk.accent)
            .on_press(move |a: &mut App| open_book(a, &id))
    }

    fn action(&self, p: &Profile) -> El {
        let tk = self.tk;
        if self.app.reports.books.pending_open.as_ref() == Some(&p.id) {
            return spinner(tk, tk.r(1.));
        }
        let active = p.id == self.profiles.active_profile;
        let mut line = row().gap(tk.r(0.375)).center_y();
        if active {
            line = line.child(
                el().size(tk.r(0.375), tk.r(0.375))
                    .radius(tk.r(0.25))
                    .fill(tk.chart_btc),
            );
        }
        line = line.child(
            text(t(if active {
                "onboarding:books.profileCard.currentLabel"
            } else {
                "onboarding:books.row.open"
            }))
            .font(tk.txs(500.))
            .color(if active { tk.fg } else { tk.muted_fg }),
        );
        if !active {
            line = line.child(ic(&I::ARROW_RIGHT, tk.r(0.875), tk.muted_fg));
        }
        line
    }

    fn table(&self, w: &Workspace, layer: &mut Vec<El>) -> El {
        let tk = self.tk;
        let wide = self.width >= tk.r(42.);
        let line = || row().w_full().gap(tk.r(0.875)).center_y().px(tk.r(0.625));
        let label = |s: &str| text(t(s)).font(tk.txs(500.)).color(tk.muted_fg).truncate();
        let mut table = col().w_full().key(format!("books-list-{}", w.id));
        if wide {
            table = table.child(
                line()
                    .py(tk.r(0.5))
                    .child(label("onboarding:books.table.book").grow(1.).min_w(0.))
                    .child(label("onboarding:books.create.regionLabel").w(tk.r(7.)))
                    .child(label("onboarding:books.table.currency").w(tk.r(5.)))
                    .child(label("onboarding:books.profileCard.wallets").w(tk.r(4.)))
                    .child(el().w(tk.r(6.)))
                    .child(el().w(tk.r(1.75))),
            );
        }
        for p in &w.profiles {
            let active = p.id == self.profiles.active_profile;
            let mut title = row()
                .center_y()
                .gap(tk.r(0.5))
                .w_full()
                .child(ic(
                    &I::BOOK_OPEN,
                    tk.r(1.),
                    if active { tk.chart_btc } else { tk.muted_fg },
                ))
                .child(
                    text(p.name.clone())
                        .font(tk.tsm(500.))
                        .color(tk.fg)
                        .truncate()
                        .shrink(),
                );
            if p.preview {
                title = title.child(preview_badge(tk));
            }
            let mut info = col().grow(1.).min_w(0.).gap(tk.r(0.25)).child(title);
            let area = model::region_label(p.country());
            if !wide {
                let wallets = p
                    .wallets
                    .parse::<usize>()
                    .map(|n| tc("chrome:bookSwitcher.wallets", n, &[]))
                    .unwrap_or_default();
                info = info.child(
                    text(format!("{area} · {} · {wallets}", p.fiat_currency))
                        .font(tk.txs(400.))
                        .color(tk.muted_fg)
                        .truncate(),
                );
            }
            if let Some(note) = self.note(p) {
                info = info.child(text(note).font(tk.txs(400.)).color(tk.muted_fg).truncate());
            }
            if let Some((tone, label)) = book_status(self.app, p, active) {
                info = info.child(crate::ui::table::chip(tk, tone, None, label).role("status"));
            }
            let mut entry = line()
                .py(tk.r(0.875))
                .border_sides([1., 0., 0., 0.], tk.border)
                .child(info);
            if active {
                entry = entry.fill(tk.muted.alpha(0.35));
            }
            if wide {
                for (value, width) in [
                    (area, 7.),
                    (p.fiat_currency.clone(), 5.),
                    (p.wallets.clone(), 4.),
                ] {
                    entry = entry.child(
                        text(value)
                            .font(tk.tsm(400.))
                            .color(tk.fg)
                            .w(tk.r(width))
                            .truncate(),
                    );
                }
            }
            entry = entry
                .child(row().w(tk.r(6.)).justify_end().child(self.action(p)))
                .child(row_menu(self.app, tk, layer, p, w));
            table = table.child(self.interactive(entry, p));
        }
        table
    }
}

fn new_set(tk: &Tk) -> El {
    button(
        tk,
        "books-new-set",
        Variant::Outline,
        Size::Sm,
        Some(&I::FOLDER_PLUS),
        &t("onboarding:books.newBookSet"),
        true,
    )
    .on_press(crate::onboarding::begin_new_set)
}

/// A small cloth cover with a spine and a stepped foil pattern.
fn book_cover(tk: &Tk, p: &Profile, ink: Color) -> El {
    let edge = tk.r(0.25);
    let mut art = col().gap(tk.r(0.0625)).a11y_hidden();
    for y in 0..5 {
        let mut band = row().gap(tk.r(0.0625));
        for x in 0..9 {
            let depth = (x + 2 * y) % 9;
            band = band.child(
                el().size(edge, edge)
                    .fill(ink.alpha([0.85, 0.65, 0.35, 0.14, 0.06, 0.03, 0., 0., 0.35][depth])),
            );
        }
        art = art.child(band);
    }
    row()
        .a11y_hidden()
        .radius(tk.r(0.3125))
        .fill(ink.alpha(0.12))
        .border(1., ink.alpha(0.25))
        .child(el().w(tk.r(0.375)).h(tk.r(4.5)).fill(ink.alpha(0.32)))
        .child(
            col()
                .h(tk.r(4.5))
                .padding(tk.r(0.375))
                .justify_between()
                .child(
                    text(model::initials(&p.name))
                        .font(tk.tbase(600.))
                        .color(tk.fg),
                )
                .child(art),
        )
}
