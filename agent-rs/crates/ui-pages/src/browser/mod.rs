//! Browser page state: the overview panel (design §8.5) and the fullscreen
//! activity top / bottom bars (design §8.6).
//!
//! The real WebView lives in the host service; this module owns tab metadata,
//! the address-bar draft and chrome state, and emits the navigation actions the
//! shell forwards to the browser service.

pub mod view;

/// One browser tab shown on the overview panel.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct BrowserTabView {
    pub id: String,
    pub title: String,
    pub url: String,
    /// Tab was opened / steered by an agent action.
    pub agent_controlled: bool,
    /// Local thumbnail cache path, if any.
    pub thumbnail_path: Option<String>,
}

/// Tap target for the browser overview panel.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum BrowserHit {
    /// Open tab at index in the foreground.
    OpenTab(usize),
    /// Close tab at index.
    CloseTab(usize),
    /// Open a new tab.
    NewTab,
    /// Edit the address bar draft.
    NavigateAddress,
    /// Open a bookmark at index.
    Bookmark(usize),
    /// Release the browser service memory.
    ReleaseMemory,
    /// Open the overflow menu.
    Menu,
}

/// Tap target for a fullscreen browser chrome bar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BarHit {
    Back,
    Forward,
    Reload,
    Bookmarks,
    Menu,
    OpenTabs,
    CloseTab,
}

/// Overview panel state.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct BrowserPanelPage {
    tabs: Vec<BrowserTabView>,
    address_text: String,
    bookmarks: Vec<crate::files::QuickLink>,
    process_alive: bool,
    memory_mb: Option<u64>,
    hits: Vec<crate::render::HitRegion<BrowserHit>>,
}

impl BrowserPanelPage {
    /// Replace the open tab list.
    pub fn set_tabs(&mut self, tabs: Vec<BrowserTabView>) {
        self.tabs = tabs;
    }

    /// Set the address-bar draft text.
    pub fn set_address_text(&mut self, text: String) {
        self.address_text = text;
    }

    /// Set the bookmark / quick-link row.
    pub fn set_bookmarks(&mut self, links: Vec<crate::files::QuickLink>) {
        self.bookmarks = links;
    }

    /// Report the browser service process state and resident memory.
    pub fn set_process_status(&mut self, alive: bool, memory_mb: Option<u64>) {
        self.process_alive = alive;
        self.memory_mb = memory_mb;
    }

    pub fn tabs(&self) -> &[BrowserTabView] {
        &self.tabs
    }
    pub fn address_text(&self) -> &str {
        &self.address_text
    }
    pub fn bookmarks(&self) -> &[crate::files::QuickLink] {
        &self.bookmarks
    }
    pub fn process_alive(&self) -> bool {
        self.process_alive
    }
    pub fn memory_mb(&self) -> Option<u64> {
        self.memory_mb
    }

    /// Look up a tab by id.
    pub fn tab(&self, id: &str) -> Option<&BrowserTabView> {
        self.tabs.iter().find(|t| t.id == id)
    }

    /// Clear hit regions before a fresh frame.
    pub fn clear_hits(&mut self) {
        self.hits.clear();
    }

    /// Register a hit region for the current frame.
    pub fn add_hit(&mut self, rect: ui_core::geometry::Rect, target: BrowserHit) {
        self.hits.push(crate::render::HitRegion::new(rect, target));
    }

    /// Resolve a tap against the last frame's hit regions.
    pub fn hit(&self, point: ui_core::Point) -> Option<&BrowserHit> {
        crate::render::hit_at(&self.hits, point)
    }
}

/// Fullscreen browser chrome (top bar id 40, bottom bar id 41).
#[derive(Clone, PartialEq, Debug, Default)]
pub struct BrowserBarPage {
    url: String,
    title: String,
    secure: bool,
    can_back: bool,
    can_forward: bool,
    active_tab: Option<String>,
    hits: Vec<crate::render::HitRegion<BarHit>>,
}

impl BrowserBarPage {
    /// Push the current page metadata to the chrome bars.
    pub fn set_page(&mut self, url: String, title: String, secure: bool) {
        self.url = url;
        self.title = title;
        self.secure = secure;
    }

    /// Update navigation availability.
    pub fn set_navigable(&mut self, can_back: bool, can_forward: bool) {
        self.can_back = can_back;
        self.can_forward = can_forward;
    }

    /// Mark the active tab id.
    pub fn set_active_tab(&mut self, id: Option<String>) {
        self.active_tab = id;
    }

    pub fn url(&self) -> &str {
        &self.url
    }
    pub fn title(&self) -> &str {
        &self.title
    }
    pub fn secure(&self) -> bool {
        self.secure
    }
    pub fn can_back(&self) -> bool {
        self.can_back
    }
    pub fn can_forward(&self) -> bool {
        self.can_forward
    }
    pub fn active_tab(&self) -> Option<&str> {
        self.active_tab.as_deref()
    }

    /// Clear hit regions before a fresh frame.
    pub fn clear_hits(&mut self) {
        self.hits.clear();
    }

    /// Register a hit region for the current frame.
    pub fn add_hit(&mut self, rect: ui_core::geometry::Rect, target: BarHit) {
        self.hits.push(crate::render::HitRegion::new(rect, target));
    }

    /// Resolve a tap against the last frame's hit regions.
    pub fn hit(&self, point: ui_core::Point) -> Option<&BarHit> {
        crate::render::hit_at(&self.hits, point)
    }
}
