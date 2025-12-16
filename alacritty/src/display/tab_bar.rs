//! Tab bar rendering and interaction.

use winit::dpi::PhysicalPosition;

use crate::tab::TabId;

/// Constants for tab bar layout.
pub const TAB_BAR_BASE_HEIGHT: f32 = 36.0;
pub const MIN_TAB_WIDTH: f32 = 120.0;
pub const MAX_TAB_WIDTH: f32 = 250.0;
pub const NEW_TAB_BUTTON_WIDTH: f32 = 40.0;
pub const TAB_PADDING: f32 = 12.0;
pub const DRAG_THRESHOLD: f32 = 5.0;

/// Tab bar state and rendering information.
#[derive(Debug)]
pub struct TabBarState {
    /// Information about each tab for rendering.
    pub tabs: Vec<TabInfo>,

    /// Index of the currently active tab.
    pub active_index: usize,

    /// Current hover state.
    pub hover_state: HoverState,

    /// Current drag state (if dragging).
    pub drag_state: Option<DragState>,

    /// Cached layout information.
    pub layout: TabBarLayout,

    /// Click regions for tabs (updated during rendering).
    pub tab_click_regions: Vec<(usize, usize)>, // (start_col, end_col) for each tab

    /// Click region for [+] button.
    pub plus_button_region: Option<(usize, usize)>,

    /// Scroll offset for when tabs overflow.
    pub scroll_offset: usize,

    /// Click regions for scroll arrows.
    pub left_arrow_region: Option<(usize, usize)>,
    pub right_arrow_region: Option<(usize, usize)>,
}

impl TabBarState {
    /// Create a new tab bar state.
    pub fn new() -> Self {
        Self {
            tabs: Vec::new(),
            active_index: 0,
            hover_state: HoverState::None,
            drag_state: None,
            layout: TabBarLayout::default(),
            tab_click_regions: Vec::new(),
            plus_button_region: None,
            scroll_offset: 0,
            left_arrow_region: None,
            right_arrow_region: None,
        }
    }

    /// Add a tab to the tab bar.
    pub fn add_tab(&mut self, info: TabInfo) {
        self.tabs.push(info);
    }

    /// Remove a tab by index.
    pub fn remove_tab(&mut self, index: usize) -> Option<TabInfo> {
        if index < self.tabs.len() {
            Some(self.tabs.remove(index))
        } else {
            None
        }
    }

    /// Get the number of tabs.
    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    /// Update the hover state.
    pub fn set_hover_state(&mut self, state: HoverState) {
        self.hover_state = state;
    }

    /// Check if currently dragging a tab.
    pub fn is_dragging(&self) -> bool {
        self.drag_state.is_some()
    }
}

impl Default for TabBarState {
    fn default() -> Self {
        Self::new()
    }
}

/// Display information for a single tab.
#[derive(Debug, Clone)]
pub struct TabInfo {
    /// Unique tab identifier.
    pub id: TabId,

    /// Display title for the tab.
    pub title: String,

    /// Whether this tab can be closed.
    pub closeable: bool,

    /// Whether this tab has unseen activity.
    pub has_activity: bool,
}

impl TabInfo {
    /// Create new tab info.
    pub fn new(id: TabId, title: String) -> Self {
        Self { id, title, closeable: true, has_activity: false }
    }

    /// Create new tab info with activity flag.
    pub fn with_activity(id: TabId, title: String, has_activity: bool) -> Self {
        Self { id, title, closeable: true, has_activity }
    }
}

/// Hover state for mouse interactions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HoverState {
    /// Not hovering over any interactive element.
    None,

    /// Hovering over a tab.
    Tab(usize),

    /// Hovering over a tab's close button.
    CloseButton(usize),

    /// Hovering over the new tab button.
    NewTabButton,
}

/// Drag state for tab reordering.
#[derive(Debug, Clone)]
pub struct DragState {
    /// Index of the tab being dragged.
    pub tab_index: usize,

    /// Mouse offset from tab origin when drag started.
    pub drag_offset: (f32, f32),

    /// Current mouse position.
    pub current_position: (f32, f32),

    /// Target drop position.
    pub drop_target: Option<DropTarget>,

    /// Original tab position (for cancellation).
    pub original_position: usize,
}

impl DragState {
    /// Create a new drag state.
    pub fn new(
        tab_index: usize,
        mouse_position: PhysicalPosition<f64>,
        tab_x: f32,
        tab_y: f32,
    ) -> Self {
        let mouse_x = mouse_position.x as f32;
        let mouse_y = mouse_position.y as f32;

        Self {
            tab_index,
            drag_offset: (mouse_x - tab_x, mouse_y - tab_y),
            current_position: (mouse_x, mouse_y),
            drop_target: None,
            original_position: tab_index,
        }
    }

    /// Update the current mouse position.
    pub fn update_position(&mut self, position: PhysicalPosition<f64>) {
        self.current_position = (position.x as f32, position.y as f32);
    }
}

/// Target position for dropping a dragged tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DropTarget {
    /// Drop before this tab index.
    pub before_index: usize,
}

/// Layout information for the tab bar.
#[derive(Debug, Clone)]
pub struct TabBarLayout {
    /// Position and size of each tab.
    pub tab_rects: Vec<TabRect>,

    /// Position and size of the new tab button.
    pub new_tab_button_rect: TabRect,

    /// Cached parameters used to calculate this layout.
    pub cached_params: LayoutParams,
}

impl Default for TabBarLayout {
    fn default() -> Self {
        Self {
            tab_rects: Vec::new(),
            new_tab_button_rect: TabRect::default(),
            cached_params: LayoutParams::default(),
        }
    }
}

/// Parameters used to calculate tab bar layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutParams {
    /// Total window width.
    pub window_width: f32,

    /// Number of tabs.
    pub num_tabs: usize,

    /// DPI scale factor.
    pub scale_factor: f32,
}

impl Default for LayoutParams {
    fn default() -> Self {
        Self { window_width: 0.0, num_tabs: 0, scale_factor: 1.0 }
    }
}

/// Rectangle defining position and size of a tab element.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TabRect {
    /// X position.
    pub x: f32,

    /// Y position.
    pub y: f32,

    /// Width.
    pub width: f32,

    /// Height.
    pub height: f32,

    /// Close button bounds (if present).
    pub close_button_rect: Option<CloseButtonRect>,
}

impl Default for TabRect {
    fn default() -> Self {
        Self { x: 0.0, y: 0.0, width: 0.0, height: 0.0, close_button_rect: None }
    }
}

impl TabRect {
    /// Check if a point is inside this rectangle.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }
}

/// Close button bounds within a tab.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CloseButtonRect {
    /// X position (relative to tab).
    pub x: f32,

    /// Y position (relative to tab).
    pub y: f32,

    /// Width.
    pub width: f32,

    /// Height.
    pub height: f32,
}

impl CloseButtonRect {
    /// Check if a point is inside this close button (absolute coordinates).
    pub fn contains_absolute(&self, x: f32, y: f32, tab_x: f32, tab_y: f32) -> bool {
        let abs_x = tab_x + self.x;
        let abs_y = tab_y + self.y;
        x >= abs_x && x < abs_x + self.width && y >= abs_y && y < abs_y + self.height
    }
}

/// Calculate tab bar layout based on current parameters.
pub fn calculate_layout(
    num_tabs: usize,
    window_width: f32,
    scale_factor: f32,
    tab_bar_height: f32,
    show_close_buttons: bool,
) -> TabBarLayout {
    let mut tab_rects = Vec::with_capacity(num_tabs);

    if num_tabs == 0 {
        return TabBarLayout {
            tab_rects,
            new_tab_button_rect: TabRect::default(),
            cached_params: LayoutParams { window_width, num_tabs, scale_factor },
        };
    }

    // Calculate tab width
    let new_button_width = NEW_TAB_BUTTON_WIDTH * scale_factor;
    let available_width = window_width - new_button_width;
    let min_width = MIN_TAB_WIDTH * scale_factor;
    let max_width = MAX_TAB_WIDTH * scale_factor;

    let equal_width = available_width / num_tabs as f32;
    let tab_width = equal_width.clamp(min_width, max_width).floor();

    // Calculate close button dimensions
    let close_button_size = 16.0 * scale_factor;
    let close_button_padding = 8.0 * scale_factor;

    // Create tab rectangles
    for i in 0..num_tabs {
        let x = i as f32 * tab_width;

        let close_button_rect = if show_close_buttons {
            Some(CloseButtonRect {
                x: tab_width - close_button_size - close_button_padding,
                y: (tab_bar_height - close_button_size) / 2.0,
                width: close_button_size,
                height: close_button_size,
            })
        } else {
            None
        };

        tab_rects.push(TabRect {
            x,
            y: 0.0,
            width: tab_width,
            height: tab_bar_height,
            close_button_rect,
        });
    }

    // New tab button
    let new_tab_button_x = num_tabs as f32 * tab_width;
    let new_tab_button_rect = TabRect {
        x: new_tab_button_x,
        y: 0.0,
        width: new_button_width,
        height: tab_bar_height,
        close_button_rect: None,
    };

    TabBarLayout {
        tab_rects,
        new_tab_button_rect,
        cached_params: LayoutParams { window_width, num_tabs, scale_factor },
    }
}

/// Determine what element the mouse is hovering over.
pub fn determine_hover_target(
    mouse_x: f32,
    mouse_y: f32,
    layout: &TabBarLayout,
    tab_bar_height: f32,
) -> HoverState {
    // Check if mouse is within tab bar height
    if mouse_y < 0.0 || mouse_y >= tab_bar_height {
        return HoverState::None;
    }

    // Check new tab button
    if layout.new_tab_button_rect.contains(mouse_x, mouse_y) {
        return HoverState::NewTabButton;
    }

    // Check each tab
    for (i, tab_rect) in layout.tab_rects.iter().enumerate() {
        if tab_rect.contains(mouse_x, mouse_y) {
            // Check close button within tab
            if let Some(close_rect) = &tab_rect.close_button_rect {
                if close_rect.contains_absolute(mouse_x, mouse_y, tab_rect.x, tab_rect.y) {
                    return HoverState::CloseButton(i);
                }
            }

            return HoverState::Tab(i);
        }
    }

    HoverState::None
}

/// Truncate a tab title to fit within a given width.
pub fn truncate_title(title: &str, max_chars: usize) -> String {
    if title.chars().count() <= max_chars {
        return title.to_string();
    }

    let truncated: String = title.chars().take(max_chars.saturating_sub(1)).collect();
    truncated + "…"
}
