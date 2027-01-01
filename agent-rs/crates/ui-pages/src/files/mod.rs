//! File manager page: dual-pane navigation state, selection set, quick links
//! and the heavy overlay subview stack.
//!
//! File-system access belongs to `file-engine` / the bridge layer; this module
//! holds the pure UI state: pane paths, entry lists, the active selection and
//! which panel / overlay mode is active. The shell feeds entries through
//! [`FilesPage::set_entries`] and translates [`crate::UiAction`]s into bridge
//! calls.

pub mod editor;
pub mod hex;
pub mod models;
pub mod overlay;
pub mod overlay_view;
pub mod view;

use std::collections::HashSet;

use crate::render::HitRegion;
use ui_core::geometry::Rect;
use ui_core::gesture::ScrollableState;
use ui_core::Point;

pub use models::*;
pub use overlay::{FilesOverlay, FilesOverlayHit, FilesOverlayKind, RenameState};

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

/// Tap target for the file manager main surface.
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
    /// Copy the active pane selection to the opposite pane.
    CopyToOpposite,
    /// Move the active pane selection to the opposite pane.
    MoveToOpposite,
}

/// File manager page state.
#[derive(Clone, PartialEq, Debug)]
pub struct FilesPage {
    dual_pane: bool,
    active_pane: usize,
    panes: [Pane; 2],
    multi_select: bool,
    search: Option<String>,
    quick_links: Vec<QuickLink>,
    hits: Vec<HitRegion<FilesHit>>,

    overlay_hits: Vec<HitRegion<FilesOverlayHit>>,
    overlay: FilesOverlay,

    /// A-pane share of the dual-pane width, 0.25..=0.75.
    split_ratio: f32,
    divider_dragging: bool,
    divider_rect: Option<Rect>,

    /// Indices differing between the two panes (only side / mismatch).
    diff_a: HashSet<usize>,
    diff_b: HashSet<usize>,

    /// `fm_show` reveal target: directory path segments, selected names.
    reveal_path: Vec<String>,
    reveal_selected: HashSet<String>,
    reveal_active: bool,

    /// Trash overlay selection (entry indices).
    trash_selected: HashSet<usize>,
    /// JADX tree expanded node indices.
    jadx_expanded: HashSet<usize>,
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
            overlay_hits: Vec::new(),
            overlay: FilesOverlay::default(),
            split_ratio: 0.5,
            divider_dragging: false,
            divider_rect: None,
            diff_a: HashSet::new(),
            diff_b: HashSet::new(),
            reveal_path: Vec::new(),
            reveal_selected: HashSet::new(),
            reveal_active: false,
            trash_selected: HashSet::new(),
            jadx_expanded: HashSet::new(),
        }
    }

    /// Clear hit regions before a fresh frame.
    pub fn clear_hits(&mut self) {
        self.hits.clear();
        self.overlay_hits.clear();
    }

    /// Register a main-surface hit region for the current frame.
    pub fn add_hit(&mut self, rect: Rect, target: FilesHit) {
        self.hits.push(HitRegion::new(rect, target));
    }

    /// Register an overlay hit region for the current frame.
    pub fn add_overlay_hit(&mut self, rect: Rect, target: FilesOverlayHit) {
        self.overlay_hits.push(HitRegion::new(rect, target));
    }

    /// Resolve a tap against the last frame's main-surface hit regions.
    pub fn hit(&self, point: Point) -> Option<&FilesHit> {
        crate::render::hit_at(&self.hits, point)
    }

    /// Resolve a tap against the last frame's overlay hit regions.
    pub fn overlay_hit(&self, point: Point) -> Option<&FilesOverlayHit> {
        crate::render::hit_at(&self.overlay_hits, point)
    }

    /// Last frame's overlay hit regions (read-only, for tests / inspection).
    pub fn overlay_hit_regions(&self) -> &[HitRegion<FilesOverlayHit>] {
        &self.overlay_hits
    }

    /// Replace the entries of one pane (host / file-engine feed).
    pub fn set_entries(&mut self, pane: usize, path: Vec<String>, entries: Vec<FileEntry>) {
        let Some(pane) = self.panes.get_mut(pane) else {
            return;
        };
        pane.path = path;
        pane.entries = entries;
        pane.clear_selection();
        self.compute_diffs();
        self.apply_reveal();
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

    /// Apply a drag delta (dp). Horizontal movement on the divider adjusts the
    /// dual-pane split; otherwise the active list scrolls. The file page absorbs
    /// the gesture so the outer pager does not advance.
    pub fn pan(&mut self, dx: f32, dy: f32) {
        if self.divider_dragging {
            self.adjust_split(dx);
            return;
        }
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

    // ---- Overlay stack ----------------------------------------------------------

    /// The open overlay stack.
    pub fn overlay(&self) -> &FilesOverlay {
        &self.overlay
    }

    /// Mutable access to the open overlay stack.
    pub fn overlay_mut(&mut self) -> &mut FilesOverlay {
        &mut self.overlay
    }

    /// Whether an overlay subview is currently open.
    pub fn overlay_open(&self) -> bool {
        !self.overlay.is_none()
    }

    /// System back: pop the topmost overlay. Returns `false` when there was
    /// nothing to pop.
    pub fn back(&mut self) -> bool {
        self.overlay.pop()
    }

    // ---- Dual-pane split --------------------------------------------------------

    /// Current A-pane width share.
    pub fn split_ratio(&self) -> f32 {
        self.split_ratio
    }

    /// Set the A-pane width share, clamped to 0.25..=0.75.
    pub fn set_split_ratio(&mut self, ratio: f32) {
        self.split_ratio = ratio.clamp(0.25, 0.75);
    }

    /// Adjust the split ratio by a horizontal delta in dp against the current
    /// surface width.
    pub fn adjust_split(&mut self, dx: f32) {
        let width = self.divider_rect.map(|r| r.width + 1.0).unwrap_or(360.0);
        if width <= 0.0 {
            return;
        }
        let next = self.split_ratio + dx / width;
        self.set_split_ratio(next);
    }

    /// Register the divider hit rect from the last frame.
    pub fn register_divider(&mut self, rect: Rect) {
        self.divider_rect = Some(rect);
    }

    /// Whether the touch at `point` lands on the divider handle.
    pub fn divider_hit(&self, point: Point) -> bool {
        self.divider_rect
            .map(|rect| rect.contains_point(point))
            .unwrap_or(false)
    }

    /// Start / stop a divider drag.
    pub fn set_divider_dragging(&mut self, dragging: bool) {
        self.divider_dragging = dragging;
    }

    /// Whether the divider is being dragged.
    pub fn divider_dragging(&self) -> bool {
        self.divider_dragging
    }

    // ---- Diff comparison --------------------------------------------------------

    /// Indices in pane `pane` whose entry differs from the other pane.
    pub fn diff_indices(&self, pane: usize) -> Option<&HashSet<usize>> {
        match pane {
            0 => Some(&self.diff_a),
            1 => Some(&self.diff_b),
            _ => None,
        }
    }

    /// Compare the two panes: an entry differs when it is missing on the other
    /// side, or its size / modification time differs.
    pub fn compute_diffs(&mut self) {
        self.diff_a.clear();
        self.diff_b.clear();
        let [a, b] = &self.panes;
        for (i, entry) in a.entries.iter().enumerate() {
            let other = b.entries.iter().find(|e| e.name == entry.name);
            match other {
                Some(other) => {
                    if other.size != entry.size || other.modified != entry.modified {
                        self.diff_a.insert(i);
                    }
                }
                None => {
                    self.diff_a.insert(i);
                }
            }
        }
        for (i, entry) in b.entries.iter().enumerate() {
            let other = a.entries.iter().find(|e| e.name == entry.name);
            match other {
                Some(other) => {
                    if other.size != entry.size || other.modified != entry.modified {
                        self.diff_b.insert(i);
                    }
                }
                None => {
                    self.diff_b.insert(i);
                }
            }
        }
    }

    // ---- Reveal (`fm_show`) -----------------------------------------------------

    /// Prepare a reveal: switch the active pane to the given directory and mark
    /// the selected names. Returns [`true`] when the caller should request a
    /// page switch to the files page.
    pub fn reveal(&mut self, path: Vec<String>, selected: HashSet<String>, focus: bool) {
        self.reveal_path = path;
        self.reveal_selected = selected;
        self.reveal_active = true;
        if focus {
            self.active_pane = 0;
        }
    }

    /// Directory segments the reveal targets.
    pub fn reveal_path(&self) -> &[String] {
        &self.reveal_path
    }

    /// Names the reveal highlights.
    pub fn reveal_selected(&self) -> &HashSet<String> {
        &self.reveal_selected
    }

    /// Consume the pending reveal flag.
    pub fn take_reveal_active(&mut self) -> bool {
        let active = self.reveal_active;
        self.reveal_active = false;
        active
    }

    /// Apply the pending reveal against freshly fed entries: set the active
    /// pane selection to the reveal names.
    fn apply_reveal(&mut self) {
        if !self.reveal_active {
            return;
        }
        let Some(pane) = self.panes.get_mut(self.active_pane) else {
            return;
        };
        pane.selected = pane
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| self.reveal_selected.contains(&e.name))
            .map(|(i, _)| i)
            .collect();
    }

    /// Toggle a trash entry in the selection set.
    pub fn toggle_trash_entry(&mut self, index: usize) {
        if self.trash_selected.contains(&index) {
            self.trash_selected.remove(&index);
        } else {
            self.trash_selected.insert(index);
        }
    }

    /// Trash selection indices.
    pub fn trash_selected(&self) -> &HashSet<usize> {
        &self.trash_selected
    }

    /// Clear the trash selection (e.g. after a successful restore / delete).
    pub fn clear_trash_selection(&mut self) {
        self.trash_selected.clear();
    }

    /// Toggle a JADX tree node expansion state.
    pub fn toggle_jadx_node(&mut self, index: usize) {
        if self.jadx_expanded.contains(&index) {
            self.jadx_expanded.remove(&index);
        } else {
            self.jadx_expanded.insert(index);
        }
    }

    /// Expanded JADX node indices.
    pub fn jadx_expanded(&self) -> &HashSet<usize> {
        &self.jadx_expanded
    }
}

impl Default for FilesPage {
    fn default() -> Self {
        Self::new(false)
    }
}
