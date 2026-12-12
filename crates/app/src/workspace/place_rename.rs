//! Renaming a mapped network drive, network place or saved remote location in place, in the
//! sidebar or on Home. The name is kept in Arke's settings (`place_names.rs`) and nothing in
//! Windows changes.

use std::path::{Path, PathBuf};

use gpui::{AppContext as _, Context, Entity, Focusable as _, Subscription, Window};

use super::Workspace;
use crate::settings::SettingsStore;
use crate::text_input::{InputEvent, TextInput};

/// The place being renamed and the box it is typed in.
pub(super) struct PlaceRename {
    target: RenameTarget,
    /// The name without a custom one; typing it (or nothing) brings it back.
    default: String,
    pub(super) input: Entity<TextInput>,
    _subscriptions: [Subscription; 2],
}

enum RenameTarget {
    Place(PathBuf),
    Server(String),
}
impl PlaceRename {
    pub(super) fn path(&self) -> Option<&Path> {
        match &self.target {
            RenameTarget::Place(p) => Some(p),
            RenameTarget::Server(_) => None,
        }
    }
    pub(super) fn is_server(&self, key: &str) -> bool {
        matches!(&self.target,RenameTarget::Server(id) if id==key)
    }
}
impl Workspace {
    pub(super) fn start_server_rename(
        &mut self,
        key: String,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_place_edit(RenameTarget::Server(key.clone()), key, title, window, cx)
    }

    /// Starts renaming `path` if it is a place that can be (mapped drive, network place, saved
    /// remote location); anything else is left alone.
    pub(super) fn start_place_rename(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = &SettingsStore::global(cx).read(cx).settings;
        // The box is drawn in the sidebar or on Home, so one of them has to show.
        if settings.sidebar_collapsed && !self.home_open() {
            return;
        }
        let places = std::sync::Arc::clone(&self.active_view().read(cx).places);
        let Some(default) = super::sidebar::place_default_name(settings, &places, path) else {
            return;
        };
        let text = settings
            .place_name(path)
            .map_or_else(|| default.clone(), str::to_owned);
        self.begin_place_edit(
            RenameTarget::Place(path.to_owned()),
            default,
            text,
            window,
            cx,
        )
    }
    fn begin_place_edit(
        &mut self,
        target: RenameTarget,
        default: String,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| {
            let mut input = TextInput::new("", cx);
            input.set_text(text, cx);
            input.select_all_text(cx);
            input
        });
        let focus = input.read(cx).focus_handle(cx);
        let subscriptions =
            [
                cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                    match event {
                        InputEvent::Confirm => this.commit_place_rename(window, cx),
                        InputEvent::Cancel => this.cancel_place_rename(window, cx),
                        InputEvent::Changed => {}
                    }
                }),
                // Clicking elsewhere keeps what was typed, like renaming a file.
                cx.on_blur(&focus, window, |this, window, cx| {
                    this.commit_place_rename(window, cx);
                }),
            ];
        self.sidebar.update(cx, |s, _| {
            s.place_rename = Some(PlaceRename {
                target,
                default,
                input,
                _subscriptions: subscriptions,
            });
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    fn commit_place_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.sidebar.update(cx, |s, _| s.place_rename.take()) else {
            return;
        };
        let typed = rename.input.read(cx).committed_text();
        SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(
                |st| match &rename.target {
                    RenameTarget::Place(path) => st.rename_place(path, &typed, &rename.default),
                    RenameTarget::Server(key) => {
                        let id = st
                            .network_sources
                            .keys()
                            .find(|id| id.to_lowercase() == *key)
                            .cloned()
                            .unwrap_or_else(|| key.clone());
                        let source = st.network_sources.entry(id).or_default();
                        source.name = typed.trim().to_owned();
                    }
                },
                cx,
            );
        });
        self.focus_active(window, cx);
        cx.notify();
    }

    fn cancel_place_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .sidebar
            .update(cx, |s, _| s.place_rename.take().is_some())
        {
            self.focus_active(window, cx);
            cx.notify();
        }
    }
}
