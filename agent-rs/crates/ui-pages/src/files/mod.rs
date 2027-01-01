//! File manager page: dual-pane navigation state, selection set and quick
//! links (design §8.4).
//!
//! File-system access belongs to `file-engine` / the bridge layer; this module
//! holds the pure UI state: pane paths, entry lists, the active selection and
//! which panel mode is active. The shell feeds entries through
//! [`FilesPage::set_entries`] and translates [`crate::UiAction`]s into bridge
//! calls.

pub mod view;

use std::collections::HashSet;

use crate::render::HitRegion;
use ui_core::gesture::ScrollableState;
use ui_core::Point;

/// Recognized visual file kind for the line icon.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FileKind {
    Folder,
    Code,
    Archive,
    Apk,
    Image,
    Doc,
    Database,
    Terminal,
    Link,
    Audio,
    Video,
    Executable,
    #[default]
    Other,
}

/// One entry in a pane list.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct FileEntry {
    pub name: String,
    pub kind: FileKind,
    /// Byte size (folders: 0 while counting).
    pub size: u64,
    /// Modification time (ms epoch).
    pub modified: i64,
    /// Unix permission string, e.g. `rwxr-xr-x`.
    pub perms: String,
    pub is_link: bool,
    pub link_target: Option<String>,
}

/// A single directory pane.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Pane {
    /// Breadcrumb path segments, root first.
    pub path: Vec<String>,
    pub entries: Vec<FileEntry>,
    pub selected: HashSet<usize>,
    pub scroll: ScrollableState,
}

impl Pane {
    /// Current path as a joined absolute-ish string.
    pub fn path_string(&self) -> String {
        if self.path.is_empty() {
            "/".to_string()
        } else {
            format!("/{}", self.path.join("/"))
        }
    }

    /// Clear the selection set.
    pub fn clear_selection(&mut self) {
        self.selected.clear();
    }

    /// Toggle one entry in the selection set.
    pub fn toggle_select(&mut self, index: usize) {
        if self.selected.contains(&index) {
            self.selected.remove(&index);
        } else {
            self.selected.insert(index);
        }
    }

    /// Number of selected entries.
    pub fn selection_len(&self) -> usize {
        self.selected.len()
    }
}

/// A bookmark / quick-link destination in the top chips row.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct QuickLink {
    pub label: String,
    pub path: String,
}

/// Tap target for the file manager.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum FilesHit {
    /// Breadcrumb segment at depth within the active pane.
    Breadcrumb(usize),
    /// Quick-link bookmark at index.
    QuickLink(usize),
    /// Open an entry (folder navigates, file previews).
    EntryOpen {
        pane: usize,
        index: usize,
    },
    /// Toggle an entry selection.
    EntryToggleSelect {
        pane: usize,
        index: usize,
    },
    NewFile,
    NewFolder,
    NewLink,
    Search,
    TogglePane,
    SelectAll,
    InvertSelection,
    Delete,
    Compress,
    Properties,
    Share,
    HandToAgent,
}

/// File manager page state.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct FilesPage {
    dual_pane: bool,
    active_pane: usize,
    panes: [Pane; 2],
    multi_select: bool,
    search: Option<String>,
    quick_links: Vec<QuickLink>,
    hits: Vec<HitRegion<FilesHit>>,
}

impl FilesPage {
    /// Construct with the requested default pane mode.
    pub fn new(dual_pane: bool) -> Self {
        FilesPage {
            dual_pane,
            active_pane: 0,
            panes: [Pane::default(), Pane::default()],
            multi_select: false,
            search: None,
            quick_links: Vec::new(),
            hits: Vec::new(),
        }
    }

    /// Clear hit regions before a fresh frame.
    pub fn clear_hits(&mut self) {
        self.hits.clear();
    }

    /// Register a hit region for the current frame.
    pub fn add_hit(&mut self, rect: ui_core::geometry::Rect, target: FilesHit) {
        self.hits.push(HitRegion::new(rect, target));
    }

    /// Resolve a tap against the last frame's hit regions.
    pub fn hit(&self, point: Point) -> Option<&FilesHit> {
        crate::render::hit_at(&self.hits, point)
    }

    /// Replace the entries of one pane (host / file-engine feed).
    pub fn set_entries(&mut self, pane: usize, path: Vec<String>, entries: Vec<FileEntry>) {
        let Some(pane) = self.panes.get_mut(pane) else {
            return;
        };
        pane.path = path;
        pane.entries = entries;
        pane.clear_selection();
    }

    /// Set the quick-link bookmark row.
    pub fn set_quick_links(&mut self, links: Vec<QuickLink>) {
        self.quick_links = links;
    }

    /// Toggle single / dual pane mode.
    pub fn toggle_dual_pane(&mut self) {
        self.dual_pane = !self.dual_pane;
    }

    pub fn dual_pane(&self) -> bool {
        self.dual_pane
    }
    pub fn active_pane(&self) -> usize {
        self.active_pane
    }
    pub fn panes(&self) -> &[Pane; 2] {
        &self.panes
    }
    pub fn pane(&self, index: usize) -> Option<&Pane> {
        self.panes.get(index)
    }
    pub fn multi_select(&self) -> bool {
        self.multi_select
    }
    pub fn quick_links(&self) -> &[QuickLink] {
        &self.quick_links
    }
    pub fn search(&self) -> Option<&str> {
        self.search.as_deref()
    }

    /// Focus a pane (tap inside its list).
    pub fn focus_pane(&mut self, index: usize) {
        if index < self.panes.len() {
            self.active_pane = index;
        }
    }

    /// Toggle an entry selection in the active pane, entering multi-select mode.
    pub fn toggle_entry(&mut self, index: usize) {
        let Some(pane) = self.panes.get_mut(self.active_pane) else {
            return;
        };
        if index >= pane.entries.len() {
            return;
        }
        pane.toggle_select(index);
        self.multi_select = pane.selection_len() > 1;
    }

    /// Tap an entry in the given pane: folder navigates, file previews.
    pub fn open_entry(&mut self, pane: usize, index: usize) -> Option<&FileEntry> {
        self.panes.get(pane)?.entries.get(index)
    }

    /// Enter / leave multi-select mode, clearing selection on exit.
    pub fn set_multi_select(&mut self, on: bool) {
        self.multi_select = on;
        if !on {
            for pane in &mut self.panes {
                pane.clear_selection();
            }
        }
    }

    /// Select all entries in the active pane.
    pub fn select_all(&mut self) {
        self.select_all_in_pane(self.active_pane);
    }

    /// Select all entries in the given pane.
    pub fn select_all_in_pane(&mut self, pane: usize) {
        let Some(pane) = self.panes.get_mut(pane) else {
            return;
        };
        pane.selected = (0..pane.entries.len()).collect();
        self.multi_select = true;
    }

    /// Invert the selection in the active pane.
    pub fn invert_selection(&mut self) {
        self.invert_in_pane(self.active_pane);
    }

    /// Invert the selection in the given pane.
    pub fn invert_in_pane(&mut self, pane: usize) {
        let Some(pane) = self.panes.get_mut(pane) else {
            return;
        };
        pane.selected = (0..pane.entries.len())
            .filter(|i| !pane.selected.contains(i))
            .collect();
    }

    /// Clear the selection in the given pane.
    pub fn clear_selection_in_pane(&mut self, pane: usize) {
        if let Some(pane) = self.panes.get_mut(pane) {
            pane.clear_selection();
        }
    }

    /// Set a pane's scroll metrics and return its current offset (dp).
    pub fn scroll_metrics(&mut self, index: usize, viewport: f32, content: f32) -> f32 {
        if let Some(p) = self.panes.get_mut(index) {
            p.scroll.viewport = viewport;
            p.scroll.content = content;
            p.scroll.offset
        } else {
            0.0
        }
    }

    /// Apply a drag delta (dp) to the active pane list. Horizontal movement is
    /// absorbed by the file page so the outer pager does not advance.
    pub fn pan(&mut self, _dx: f32, dy: f32) {
        if let Some(pane) = self.panes.get_mut(self.active_pane) {
            pane.scroll.apply_delta(dy);
        }
    }

    /// Toggle the search bar visibility.
    pub fn toggle_search(&mut self) {
        self.search = if self.search.is_some() {
            None
        } else {
            Some(String::new())
        };
    }

    /// Update the active search filter text.
    pub fn set_search(&mut self, text: String) {
        self.search = Some(text);
    }

    /// Set the search filter text; `None` closes the search bar.
    pub fn set_search_opt(&mut self, text: Option<String>) {
        self.search = text;
    }
}
