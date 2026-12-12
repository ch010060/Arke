//! Server groups use only mapping metadata collected by the places worker.
use super::*;

pub(in crate::workspace::sidebar) struct NetworkRow {
    pub(super) path: PathBuf,
    pub(super) unc: PathBuf,
    pub(super) connected: bool,
    pub(super) label: String,
}

impl NetworkRow {
    pub(super) fn host(&self) -> Option<String> {
        use std::path::{Component, Prefix};
        let Component::Prefix(p) = self.unc.components().next()? else {
            return None;
        };
        match p.kind() {
            Prefix::UNC(server, _) | Prefix::VerbatimUNC(server, _) => {
                Some(server.to_string_lossy().into_owned())
            }
            _ => None,
        }
    }
}

pub(super) struct ServerGroup {
    pub(super) key: String,
    title: String,
    ip: String,
    pub(super) rows: Vec<NetworkRow>,
}

pub(super) fn group_row(
    groups: &mut Vec<ServerGroup>,
    row: NetworkRow,
    settings: &crate::settings::Settings,
) {
    let Some(host) = row.host() else {
        return;
    };
    let source = settings
        .network_sources
        .iter()
        .find(|(id, _)| id.eq_ignore_ascii_case(&host))
        .or_else(|| {
            settings.network_sources.iter().find(|(_, s)| {
                s.ip.eq_ignore_ascii_case(&host)
                    || s.aliases.iter().any(|a| a.eq_ignore_ascii_case(&host))
            })
        });
    let (key, title, ip) = match source {
        Some((id, s)) => (
            id.to_lowercase(),
            if s.name.trim().is_empty() {
                id.clone()
            } else {
                s.name.clone()
            },
            s.ip.clone(),
        ),
        None => (host.to_lowercase(), host, String::new()),
    };
    if let Some(group) = groups.iter_mut().find(|g| g.key == key) {
        group.rows.push(row);
    } else {
        groups.push(ServerGroup {
            key,
            title,
            ip,
            rows: vec![row],
        });
    }
}

fn server_menu(key: &str, title: &str) -> Vec<crate::workspace::sidebar::SidebarRow> {
    vec![crate::workspace::sidebar::row(
        t!("menu.rename"),
        SidebarAction::RenameServer(key.to_owned(), title.to_owned()),
    )]
}
impl Sidebar {
    pub(super) fn set_server_closed(&mut self, id: &str, closed: bool, cx: &mut Context<Self>) {
        if SettingsStore::global(cx).read(cx).settings.network_remember {
            SettingsStore::global(cx).update(cx, |store, cx| {
                store.update(
                    |s| {
                        s.network_collapsed.retain(|k| k != id);
                        if closed {
                            s.network_collapsed.push(id.to_owned());
                        }
                    },
                    cx,
                )
            });
        } else if closed {
            self.tree.temporary_closed.insert(id.to_owned());
        } else {
            self.tree.temporary_closed.remove(id);
        }
        cx.notify();
    }

    pub(super) fn server_heading(
        &self,
        g: &ServerGroup,
        closed: bool,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> SharedString {
        let s = &SettingsStore::global(cx).read(cx).settings;
        let show_ip = s.network_show_ip && !g.ip.is_empty() && g.title != g.ip;
        let count = s.network_show_count;
        let key: SharedString = format!("network-server-{}", g.key).into();
        let click = g.key.clone();
        let access = click.clone();
        let keyboard = click.clone();
        let selector = key.clone();
        let menu_key = g.key.clone();
        let menu_title = g.title.clone();
        let keyboard_title = g.title.clone();
        let editing = self.place_rename.as_ref().filter(|r| r.is_server(&g.key));
        let active = editing.is_none();
        let row = div()
            .id(key.clone())
            .debug_selector(move || selector.to_string())
            .a11y_lazy(gpui::Role::TreeItem, || g.title.clone())
            .aria_level(0)
            .aria_expanded(!closed)
            .a11y_tree_row((!closed).then_some(&key), None)
            .a11y_open_close(!closed, cx.entity().downgrade(), move |this, _, cx| {
                this.set_server_closed(&access, !closed, cx)
            })
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::s_8())
            .px(theme::s_8())
            .h(theme::h_row_side() + if show_ip { theme::s_16() } else { gpui::px(0.) })
            .rounded(theme::r_8())
            .cursor_pointer()
            .hover(|d| d.bg(theme::wash()))
            .child(
                svg()
                    .path(Icon::ChevronRight.path())
                    .size(theme::icon_sm())
                    .text_color(theme::text_subtle())
                    .with_transformation(gpui::Transformation::rotate(gpui::percentage(
                        if closed { 0. } else { 0.25 },
                    ))),
            )
            .child(crate::assets::tinted(
                Icon::NetDrive,
                theme::icon(),
                theme::text_muted(),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(match editing {
                        Some(r) => crate::place_names::rename_box(r.input.clone()),
                        None => div()
                            .truncate()
                            .font_weight(theme::FW_STRONG)
                            .child(g.title.clone())
                            .into_any_element(),
                    })
                    .when(show_ip, |d| {
                        d.child(
                            div()
                                .truncate()
                                .text_size(theme::fs_12())
                                .text_color(theme::text_subtle())
                                .child(g.ip.clone()),
                        )
                    }),
            )
            .when(count, |d| {
                d.child(
                    div()
                        .flex_none()
                        .rounded(theme::r_8())
                        .px(theme::s_8())
                        .bg(theme::wash())
                        .text_size(theme::fs_12())
                        .text_color(theme::text_muted())
                        .child(g.rows.len().to_string()),
                )
            })
            .when(active, |row| {
                row.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |_, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        cx.emit(SidebarEvent::OpenMenu {
                            position: e.position,
                            items: server_menu(&menu_key, &menu_title),
                        });
                    }),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set_server_closed(&click, !closed, cx)
                }))
            });
        let row = self.nav_row(
            row,
            key.clone(),
            false,
            move || {
                let open = keyboard.clone();
                NavRow {
                    depth: 1,
                    expanded: Some(!closed),
                    menu: Some(Rc::new({
                        let id = keyboard.clone();
                        move |_, _| server_menu(&id, &keyboard_title)
                    })),
                    pin: None,
                    section: None,
                    open: Rc::new(move |w, _, cx| {
                        w.sidebar.update(cx, |sidebar, cx| {
                            sidebar.set_server_closed(&open, !closed, cx)
                        })
                    }),
                    expand: Some(Rc::new(move |w, want, cx| {
                        w.sidebar.update(cx, |sidebar, cx| {
                            sidebar.set_server_closed(&keyboard, !want, cx)
                        })
                    })),
                }
            },
            self.workspace.clone(),
        );
        out.push(row.into_any_element());
        key
    }
}

impl Tree {
    // The first frame can precede the places worker. Only consume a navigation
    // once the target is present, then respect manual collapse on later frames.
    pub(super) fn entered_server<'a>(
        &self,
        current: Option<&Path>,
        groups: &'a [ServerGroup],
        auto: bool,
    ) -> Option<&'a str> {
        let mut seen = self.network_location.borrow_mut();
        if !auto || current.is_none() {
            *seen = None;
            return None;
        }
        if seen.as_deref() == current {
            return None;
        }
        *seen = None;
        let path = current?;
        let group = groups.iter().find(|group| {
            group
                .rows
                .iter()
                .any(|row| path.starts_with(&row.path) || path.starts_with(&row.unc))
        })?;
        *seen = Some(path.to_owned());
        Some(&group.key)
    }
}

#[test]
fn network_group_waits_for_places_before_consuming_navigation() {
    let tree = Tree::default();
    let path = Some(Path::new(r"Z:\docs"));
    let groups = [ServerGroup {
        key: "nas".into(),
        title: "NAS".into(),
        ip: String::new(),
        rows: vec![NetworkRow {
            path: r"Z:\".into(),
            unc: r"\\nas\data".into(),
            connected: true,
            label: "data".into(),
        }],
    }];
    assert_eq!(tree.entered_server(path, &[], true), None);
    assert_eq!(tree.entered_server(path, &groups, true), Some("nas"));
    assert_eq!(tree.entered_server(path, &groups, true), None);
    assert_eq!(
        tree.entered_server(Some(Path::new(r"C:\")), &groups, true),
        None
    );
    assert_eq!(tree.entered_server(path, &groups, true), Some("nas"));
}
