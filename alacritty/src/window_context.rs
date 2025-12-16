//! Terminal window context.

use std::error::Error;
use std::fs::File;
use std::io::Write;
use std::mem;
#[cfg(not(windows))]
use std::os::unix::io::{AsRawFd, RawFd};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use glutin::config::Config as GlutinConfig;
use glutin::display::GetGlDisplay;
#[cfg(all(feature = "x11", not(any(target_os = "macos", windows))))]
use glutin::platform::x11::X11GlConfigExt;
use log::{error, info};
use serde_json as json;
use winit::event::{Event as WinitEvent, Modifiers, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::raw_window_handle::HasDisplayHandle;
use winit::window::WindowId;

use alacritty_terminal::event::Event as TerminalEvent;
use alacritty_terminal::event_loop::{EventLoop as PtyEventLoop, Msg, Notifier};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::Direction;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::tty;

use crate::cli::{ParsedOptions, WindowOptions};
use crate::clipboard::Clipboard;
use crate::config::UiConfig;
use crate::display::Display;
use crate::display::tab_bar::TabBarState;
use crate::display::window::Window;
use crate::event::{
    ActionContext, Event, EventProxy, EventType, InlineSearchState, Mouse, SearchState,
    TouchPurpose,
};
#[cfg(unix)]
use crate::logging::LOG_TARGET_IPC_CONFIG;
use crate::message_bar::MessageBuffer;
use crate::scheduler::Scheduler;
use crate::tab::{Tab, TabId, TabOptions};

/// Play a sound notification for tab activity.
#[cfg(target_os = "macos")]
fn play_activity_sound() {
    use objc2::msg_send;
    use objc2_app_kit::NSSound;
    use objc2_foundation::NSString;

    unsafe {
        // Use the system "Ping" sound
        if let Some(sound) = NSSound::soundNamed(&NSString::from_str("Ping")) {
            let _: () = msg_send![&sound, play];
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn play_activity_sound() {
    // Platform-specific sound playback could be added here
    eprintln!("[DEBUG] Activity sound (not implemented on this platform)");
}
use crate::{input, renderer};

/// Event context for one individual Alacritty window.
pub struct WindowContext {
    /// All tabs in this window.
    tabs: Vec<Tab>,

    /// Index of the currently active tab.
    active_tab_index: usize,

    /// Tab bar state for rendering.
    pub tab_bar_state: TabBarState,

    /// Display context (window + OpenGL).
    pub display: Display,

    /// Whether the window needs redrawing.
    pub dirty: bool,

    /// Queued winit events.
    event_queue: Vec<WinitEvent<Event>>,

    /// Queued tab actions (processed after input handling).
    tab_action_queue: Vec<crate::event::TabAction>,

    /// Whether cursor blinking has timed out.
    cursor_blink_timed_out: bool,

    /// Timestamp of the last bell command.
    prev_bell_cmd: Option<Instant>,

    /// Current keyboard modifiers state.
    modifiers: Modifiers,

    /// Mouse state.
    mouse: Mouse,

    /// Touch input state.
    touch: TouchPurpose,

    /// Whether the window is occluded.
    occluded: bool,

    /// Whether to preserve the window title.
    preserve_title: bool,

    /// Window configuration overrides.
    window_config: ParsedOptions,

    /// Application configuration.
    config: Rc<UiConfig>,
}

impl WindowContext {
    /// Create initial window context that does bootstrapping the graphics API we're going to use.
    pub fn initial(
        event_loop: &ActiveEventLoop,
        proxy: EventLoopProxy<Event>,
        config: Rc<UiConfig>,
        mut options: WindowOptions,
    ) -> Result<Self, Box<dyn Error>> {
        let raw_display_handle = event_loop.display_handle().unwrap().as_raw();

        let mut identity = config.window.identity.clone();
        options.window_identity.override_identity_config(&mut identity);

        // Windows has different order of GL platform initialization compared to any other platform;
        // it requires the window first.
        #[cfg(windows)]
        let window = Window::new(event_loop, &config, &identity, &mut options)?;
        #[cfg(windows)]
        let raw_window_handle = Some(window.raw_window_handle());

        #[cfg(not(windows))]
        let raw_window_handle = None;

        let gl_display = renderer::platform::create_gl_display(
            raw_display_handle,
            raw_window_handle,
            config.debug.prefer_egl,
        )?;
        let gl_config = renderer::platform::pick_gl_config(&gl_display, raw_window_handle)?;

        #[cfg(not(windows))]
        let window = Window::new(
            event_loop,
            &config,
            &identity,
            &mut options,
            #[cfg(all(feature = "x11", not(any(target_os = "macos", windows))))]
            gl_config.x11_visual(),
        )?;

        // Create context.
        let gl_context =
            renderer::platform::create_gl_context(&gl_display, &gl_config, raw_window_handle)?;

        let display = Display::new(window, gl_context, &config, false)?;

        Self::new(display, config, options, proxy)
    }

    /// Create additional context with the graphics platform other windows are using.
    pub fn additional(
        gl_config: &GlutinConfig,
        event_loop: &ActiveEventLoop,
        proxy: EventLoopProxy<Event>,
        config: Rc<UiConfig>,
        mut options: WindowOptions,
        config_overrides: ParsedOptions,
    ) -> Result<Self, Box<dyn Error>> {
        let gl_display = gl_config.display();

        let mut identity = config.window.identity.clone();
        options.window_identity.override_identity_config(&mut identity);

        // Check if new window will be opened as a tab.
        // This must be done before `Window::new()`, which unsets `window_tabbing_id`.
        #[cfg(target_os = "macos")]
        let tabbed = options.window_tabbing_id.is_some();
        #[cfg(not(target_os = "macos"))]
        let tabbed = false;

        let window = Window::new(
            event_loop,
            &config,
            &identity,
            &mut options,
            #[cfg(all(feature = "x11", not(any(target_os = "macos", windows))))]
            gl_config.x11_visual(),
        )?;

        // Create context.
        let raw_window_handle = window.raw_window_handle();
        let gl_context =
            renderer::platform::create_gl_context(&gl_display, gl_config, Some(raw_window_handle))?;

        let display = Display::new(window, gl_context, &config, tabbed)?;

        let mut window_context = Self::new(display, config, options, proxy)?;

        // Set the config overrides at startup.
        //
        // These are already applied to `config`, so no update is necessary.
        window_context.window_config = config_overrides;

        Ok(window_context)
    }

    /// Create a new terminal window context.
    fn new(
        display: Display,
        config: Rc<UiConfig>,
        options: WindowOptions,
        proxy: EventLoopProxy<Event>,
    ) -> Result<Self, Box<dyn Error>> {
        let preserve_title = options.window_identity.title.is_some();

        // Create the first tab
        let tab = Self::create_tab_internal(&display, &config, &options, proxy.clone())?;

        // Initialize tab bar state
        let mut tab_bar_state = TabBarState::new();
        tab_bar_state.add_tab(crate::display::tab_bar::TabInfo::new(
            tab.id(),
            tab.title.clone(),
        ));

        // Create context for the Alacritty window
        let mut context = WindowContext {
            tabs: vec![tab],
            active_tab_index: 0,
            tab_bar_state,
            preserve_title,
            display,
            config,
            cursor_blink_timed_out: Default::default(),
            prev_bell_cmd: Default::default(),
            window_config: Default::default(),
            event_queue: Default::default(),
            tab_action_queue: Default::default(),
            modifiers: Default::default(),
            occluded: Default::default(),
            mouse: Default::default(),
            touch: Default::default(),
            dirty: Default::default(),
        };

        // Restore saved tabs if persistence is enabled.
        if context.config.tab_bar.persist_tabs {
            context.restore_saved_tabs(proxy);
        }

        Ok(context)
    }

    /// Restore tabs from a saved session.
    fn restore_saved_tabs(&mut self, proxy: EventLoopProxy<Event>) {
        use crate::config::tab_persistence;

        if let Some(session) = tab_persistence::load_session() {
            info!("Restoring {} tabs from saved session", session.tabs.len());

            // Create additional tabs (first one already exists).
            for (i, tab_state) in session.tabs.iter().enumerate().skip(1) {
                let options = TabOptions::new().with_activate(false);
                if let Ok(()) = self.create_tab(proxy.clone(), options) {
                    // Set the title from saved state.
                    let tab_idx = self.tabs.len() - 1;
                    if tab_state.title_is_user_set {
                        self.tabs[tab_idx].set_title(tab_state.title.clone(), true);
                    }
                }
            }

            // Restore active tab index.
            if session.active_index < self.tabs.len() {
                self.switch_to_tab(session.active_index);
            }

            // Sync tab bar state.
            self.sync_tab_bar_state();
        }
    }

    /// Save the current tab session.
    pub fn save_tab_session(&self) {
        use crate::config::tab_persistence::{self, TabSession, TabState};

        if !self.config.tab_bar.persist_tabs {
            return;
        }

        let tabs: Vec<TabState> = self
            .tabs
            .iter()
            .map(|tab| TabState::new(tab.title.clone(), None, tab.title_is_user_set))
            .collect();

        let session = TabSession { tabs, active_index: self.active_tab_index, version: 1 };

        if let Err(e) = tab_persistence::save_session(&session) {
            error!("Failed to save tab session: {}", e);
        }
    }

    /// Internal helper to create a tab.
    fn create_tab_internal(
        display: &Display,
        config: &Rc<UiConfig>,
        options: &WindowOptions,
        proxy: EventLoopProxy<Event>,
    ) -> Result<Tab, Box<dyn Error>> {
        let mut pty_config = config.pty_config();
        options.terminal_options.override_pty_config(&mut pty_config);

        info!(
            "PTY dimensions: {:?} x {:?}",
            display.size_info.screen_lines(),
            display.size_info.columns()
        );

        // Generate TabId first so we can associate it with the EventProxy
        let tab_id = TabId::new();
        let event_proxy = EventProxy::new(proxy, display.window.id(), tab_id);

        // Create the terminal
        let terminal = Term::new(config.term_options(), &display.size_info, event_proxy.clone());
        let terminal = Arc::new(FairMutex::new(terminal));

        // Create the PTY
        let pty = tty::new(&pty_config, display.size_info.into(), display.window.id().into())?;

        #[cfg(not(windows))]
        let master_fd = pty.file().as_raw_fd();
        #[cfg(not(windows))]
        let shell_pid = pty.child().id();

        // Create the pseudoterminal I/O loop
        let event_loop = PtyEventLoop::new(
            Arc::clone(&terminal),
            event_proxy.clone(),
            pty,
            pty_config.drain_on_exit,
            config.debug.ref_test,
        )?;

        let loop_tx = event_loop.channel();

        // Kick off the I/O thread
        let _io_thread = event_loop.spawn();

        // Start cursor blinking, in case `Focused` isn't sent on startup
        if config.cursor.style().blinking {
            event_proxy.send_event(TerminalEvent::CursorBlinkingChange.into());
        }

        // Determine tab title
        let title = options
            .window_identity
            .title
            .clone()
            .unwrap_or_else(|| String::from("Alacritty"));
        let title_is_user_set = options.window_identity.title.is_some();

        // Create tab with the same TabId used for the EventProxy
        Ok(Tab::new(
            tab_id,
            title,
            title_is_user_set,
            terminal,
            Notifier(loop_tx),
            #[cfg(not(windows))]
            master_fd,
            #[cfg(not(windows))]
            shell_pid,
        ))
    }

    /// Get a reference to the active tab.
    #[inline]
    pub fn active_tab(&self) -> &Tab {
        &self.tabs[self.active_tab_index]
    }

    /// Get a mutable reference to the active tab.
    #[inline]
    pub fn active_tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active_tab_index]
    }

    /// Get the number of tabs.
    #[inline]
    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    /// Get the index of the active tab.
    #[inline]
    pub fn active_tab_index(&self) -> usize {
        self.active_tab_index
    }

    /// Create a new tab with the given options.
    pub fn create_tab(
        &mut self,
        proxy: EventLoopProxy<Event>,
        options: TabOptions,
    ) -> Result<(), Box<dyn Error>> {
        eprintln!("[DEBUG] Creating new tab! Current tabs: {}", self.tabs.len());

        // Create the new tab
        let mut tab = Self::create_tab_internal(&self.display, &self.config, &WindowOptions::default(), proxy)?;

        // Set default title to "tabN" format
        let tab_number = self.tabs.len() + 1;
        let default_title = format!("tab{}", tab_number);
        tab.set_title(default_title.clone(), false);

        // Add to tab bar state
        self.tab_bar_state.add_tab(crate::display::tab_bar::TabInfo::new(
            tab.id(),
            default_title,
        ));

        // Add to tabs collection
        self.tabs.push(tab);

        eprintln!("[DEBUG] Tab created! Total tabs now: {}", self.tabs.len());

        // Activate the new tab if requested
        if options.activate {
            self.active_tab_index = self.tabs.len() - 1;
            self.tab_bar_state.active_index = self.tabs.len() - 1;
        }

        // Immediately request redraw to update click regions
        self.dirty = true;
        self.display.window.request_redraw();

        Ok(())
    }

    /// Close a tab by index.
    ///
    /// Returns `true` if the tab was closed, `false` if it's the last tab
    /// or the index is invalid.
    pub fn close_tab(&mut self, index: usize) -> bool {
        // Don't close if it's the last tab
        if self.tabs.len() <= 1 {
            eprintln!("[DEBUG] Cannot close last tab");
            return false;
        }

        // Check index validity
        if index >= self.tabs.len() {
            return false;
        }

        eprintln!("[DEBUG] Closing tab at index {}, total tabs before: {}", index, self.tabs.len());

        // Remove the tab
        let _tab = self.tabs.remove(index);
        // Tab will be dropped here, sending Msg::Shutdown to its PTY

        // Adjust active tab index BEFORE syncing tab bar
        if self.active_tab_index >= self.tabs.len() {
            // Active was last, move to new last
            self.active_tab_index = self.tabs.len() - 1;
        } else if index <= self.active_tab_index {
            // Closed tab was before or at active, shift index left
            self.active_tab_index = self.active_tab_index.saturating_sub(1);
        }

        // Fully sync tab bar state with remaining tabs
        self.sync_tab_bar_state();

        // Update window title to reflect the new active tab
        let active_tab = &self.tabs[self.active_tab_index];
        if self.config.window.dynamic_title {
            let window_title = self.format_window_title(active_tab);
            self.display.window.set_title(window_title);
        }

        eprintln!("[DEBUG] Tab closed. New active: {}, total tabs: {}", self.active_tab_index, self.tabs.len());

        self.dirty = true;
        self.display.window.request_redraw();
        true
    }

    /// Close the current active tab.
    pub fn close_current_tab(&mut self) -> bool {
        self.close_tab(self.active_tab_index)
    }

    /// Switch to a tab by index.
    pub fn switch_to_tab(&mut self, index: usize) {
        if index >= self.tabs.len() || index == self.active_tab_index {
            return;
        }

        // WORKAROUND for event routing bug:
        // Clear activity on all tabs to prevent indicator jumping
        // Proper fix requires tab_id in events to route activity correctly
        for tab in &mut self.tabs {
            tab.has_unseen_activity = false;
        }

        self.active_tab_index = index;
        self.tab_bar_state.active_index = index;

        // Update window title with working directory and tab name
        let active_tab = self.active_tab();
        if self.config.window.dynamic_title {
            let window_title = self.format_window_title(active_tab);
            self.display.window.set_title(window_title);
        }

        // Ensure the active tab is visible (auto-scroll).
        self.ensure_active_tab_visible();

        self.dirty = true;
    }

    /// Switch to the next tab (wraps around).
    pub fn switch_to_next_tab(&mut self) {
        let next_index = (self.active_tab_index + 1) % self.tabs.len();
        self.switch_to_tab(next_index);
    }

    /// Switch to the previous tab (wraps around).
    pub fn switch_to_previous_tab(&mut self) {
        let prev_index = if self.active_tab_index == 0 {
            self.tabs.len() - 1
        } else {
            self.active_tab_index - 1
        };
        self.switch_to_tab(prev_index);
    }

    /// Switch to a tab by number (0-8 for tabs 1-9).
    pub fn switch_to_tab_by_number(&mut self, number: usize) {
        if number < self.tabs.len() {
            self.switch_to_tab(number);
        }
    }

    /// Switch to the last tab.
    pub fn switch_to_last_tab(&mut self) {
        if !self.tabs.is_empty() {
            self.switch_to_tab(self.tabs.len() - 1);
        }
    }

    /// Update the active tab's title.
    pub fn update_active_tab_title(&mut self, title: String) {
        let tab_idx = self.active_tab_index;
        self.tabs[tab_idx].set_title(title.clone(), false);

        // Update in tab bar state for rendering
        if tab_idx < self.tab_bar_state.tabs.len() {
            self.tab_bar_state.tabs[tab_idx].title = title;
        }

        self.dirty = true;
    }

    /// Update a specific tab's title by TabId.
    pub fn update_tab_title_by_id(&mut self, tab_id: TabId, title: String) {
        // Find the tab index by ID.
        if let Some(idx) = self.tabs.iter().position(|t| t.id() == tab_id) {
            // Only update if title is not user-set.
            if !self.tabs[idx].title_is_user_set {
                self.tabs[idx].set_title(title.clone(), false);

                // Update in tab bar state for rendering.
                if idx < self.tab_bar_state.tabs.len() {
                    self.tab_bar_state.tabs[idx].title = title;
                }

                self.dirty = true;
            }
        }
    }

    /// Schedule a debounced activity check for a background tab.
    ///
    /// Updates the tab's last_activity timestamp and schedules a delayed check.
    /// Only marks activity if output has stopped for the configured delay.
    pub fn schedule_activity_check(
        &mut self,
        tab_id: TabId,
        scheduler: &mut crate::scheduler::Scheduler,
        proxy: &winit::event_loop::EventLoopProxy<Event>,
    ) {
        use crate::scheduler::{TimerId, Topic};

        // Only schedule for background tabs.
        let active_tab_id = self.tabs[self.active_tab_index].id();
        if tab_id == active_tab_id {
            return;
        }

        // Find the tab and update its last_activity timestamp.
        if let Some(idx) = self.tabs.iter_mut().position(|t| t.id() == tab_id) {
            self.tabs[idx].last_activity = Some(Instant::now());

            // Schedule a delayed check (this replaces any existing check).
            let delay_ms = self.config.tab_bar.activity_delay_ms;
            let delay = std::time::Duration::from_millis(delay_ms);

            // Use a unique timer ID based on tab_id.
            let timer_id = TimerId::new(Topic::Frame, self.display.window.id());

            let event = Event::new(
                EventType::CheckTabActivity(self.display.window.id(), tab_id),
                self.display.window.id(),
            );

            scheduler.schedule(event, delay, false, timer_id);
        }
    }

    /// Check if enough time has passed since last activity and mark the tab.
    ///
    /// This is called by the delayed activity check timer.
    pub fn check_and_mark_activity(&mut self, tab_id: TabId, config: &UiConfig) {
        use std::time::Duration;

        let active_tab_id = self.tabs[self.active_tab_index].id();
        if tab_id == active_tab_id {
            return; // Tab became active, don't mark activity.
        }

        if let Some(idx) = self.tabs.iter_mut().position(|t| t.id() == tab_id) {
            // Check if enough time has passed since last activity.
            if let Some(last_activity) = self.tabs[idx].last_activity {
                let delay_ms = config.tab_bar.activity_delay_ms;
                let elapsed = last_activity.elapsed();

                if elapsed >= Duration::from_millis(delay_ms) {
                    // Mark activity if not already marked.
                    if !self.tabs[idx].has_unseen_activity {
                        eprintln!("[DEBUG] Marking tab {} with debounced activity after {}ms", idx, elapsed.as_millis());
                        self.tabs[idx].has_unseen_activity = true;

                        // Update tab bar state for rendering.
                        if idx < self.tab_bar_state.tabs.len() {
                            self.tab_bar_state.tabs[idx].has_activity = true;
                        }

                        // Play sound if enabled.
                        if config.tab_bar.activity_sound {
                            play_activity_sound();
                        }

                        self.dirty = true;
                    }

                    // Clear the last_activity timestamp.
                    self.tabs[idx].last_activity = None;
                }
            }
        }
    }

    /// Scroll tabs left (decrease scroll_offset).
    pub fn scroll_tabs_left(&mut self) {
        if self.tab_bar_state.scroll_offset > 0 {
            self.tab_bar_state.scroll_offset -= 1;
            self.dirty = true;
            eprintln!("[DEBUG] Scrolled tabs left, offset={}", self.tab_bar_state.scroll_offset);
        }
    }

    /// Scroll tabs right (increase scroll_offset).
    pub fn scroll_tabs_right(&mut self) {
        let max_offset = self.tabs.len().saturating_sub(1);
        if self.tab_bar_state.scroll_offset < max_offset {
            self.tab_bar_state.scroll_offset += 1;
            self.dirty = true;
            eprintln!("[DEBUG] Scrolled tabs right, offset={}", self.tab_bar_state.scroll_offset);
        }
    }

    /// Ensure the active tab is visible (scroll if needed).
    pub fn ensure_active_tab_visible(&mut self) {
        let active_idx = self.active_tab_index;

        // If active tab is before visible range, scroll left.
        if active_idx < self.tab_bar_state.scroll_offset {
            self.tab_bar_state.scroll_offset = active_idx;
            self.dirty = true;
            return;
        }

        // Estimate how many tabs can be visible.
        // This is approximate since exact calculation happens during rendering.
        let num_cols = self.display.size_info.columns();
        let side_padding = 4; // 2 chars each side
        let plus_button = 3;
        let arrow_space = 4; // Both arrows
        let avg_tab_width = 15; // Estimate: [title] + separator

        let available_cols = num_cols.saturating_sub(side_padding + plus_button + arrow_space);
        let estimated_visible_tabs = (available_cols / avg_tab_width).max(1);

        // If active tab is beyond visible range, scroll right.
        let last_visible_idx = self.tab_bar_state.scroll_offset + estimated_visible_tabs;
        if active_idx >= last_visible_idx {
            // Scroll so active tab is the last visible one.
            self.tab_bar_state.scroll_offset = active_idx.saturating_sub(estimated_visible_tabs - 1);
            self.dirty = true;
        }
    }

    /// Start rename mode - shows an input prompt for interactive renaming.
    pub fn start_rename_mode(&mut self) {
        use crate::message_bar::{Message, MessageType};

        let tab = &mut self.tabs[self.active_tab_index];
        let current_title = tab.title.clone();

        // Initialize rename input with empty string (user can type new name)
        tab.rename_input = Some(String::new());

        let message = Message::new(
            format!("Rename tab (was: {}): ", current_title),
            MessageType::Warning,
        );
        tab.message_buffer.push(message);
        self.dirty = true;
        eprintln!("[DEBUG] Started rename mode for tab: {}", current_title);
    }

    /// Rename the active tab (sets as user-set title).
    fn rename_active_tab(&mut self, name: String) {
        let tab_idx = self.active_tab_index;
        self.tabs[tab_idx].set_title(name.clone(), true);

        // Update tab bar state for rendering.
        if tab_idx < self.tab_bar_state.tabs.len() {
            self.tab_bar_state.tabs[tab_idx].title = name;
        }

        self.dirty = true;
        eprintln!("[DEBUG] Renamed tab {} to user-set title", tab_idx);
    }

    /// Close all tabs except the current one.
    pub fn close_other_tabs(&mut self) {
        if self.tabs.len() <= 1 {
            return;
        }

        let active_idx = self.active_tab_index;

        // Close tabs in reverse to maintain indices.
        for i in (0..self.tabs.len()).rev() {
            if i != active_idx {
                self.close_tab(i);
            }
        }

        // Active tab is now at index 0.
        self.active_tab_index = 0;
        self.sync_tab_bar_state();
        self.dirty = true;
        eprintln!("[DEBUG] Closed all other tabs");
    }

    /// Close all tabs to the right of the current one.
    pub fn close_tabs_to_right(&mut self) {
        let active_idx = self.active_tab_index;

        if active_idx >= self.tabs.len() - 1 {
            return; // No tabs to the right.
        }

        // Close tabs in reverse to maintain indices.
        for i in (active_idx + 1..self.tabs.len()).rev() {
            self.close_tab(i);
        }

        self.sync_tab_bar_state();
        self.dirty = true;
        eprintln!("[DEBUG] Closed tabs to the right");
    }

    /// Format window title with working directory and tab name.
    fn format_window_title(&self, tab: &Tab) -> String {
        // Working directory retrieval via proc_pidinfo is unreliable on macOS.
        // Just use the tab title for now.
        tab.title.clone()
    }

    /// Update the window title to reflect the active tab.
    pub fn update_window_title(&mut self) {
        if self.config.window.dynamic_title {
            let active_tab = self.active_tab();
            let window_title = self.format_window_title(active_tab);
            self.display.window.set_title(window_title);
        }
    }

    /// Synchronize tab bar state with actual tabs.
    fn sync_tab_bar_state(&mut self) {
        self.tab_bar_state.tabs.clear();
        for tab in &self.tabs {
            self.tab_bar_state.tabs.push(crate::display::tab_bar::TabInfo::with_activity(
                tab.id(),
                tab.title.clone(),
                tab.has_unseen_activity,
            ));
        }
        self.tab_bar_state.active_index = self.active_tab_index;
        self.dirty = true;
    }

    /// Rebuild the tab bar layout based on current window size.
    fn rebuild_tab_bar_layout(&mut self) {
        let scale_factor = self.display.window.scale_factor as f32;
        let tab_bar_height = self.config.tab_bar.scaled_height(scale_factor);
        let window_width = self.display.size_info.width();

        self.tab_bar_state.layout = crate::display::tab_bar::calculate_layout(
            self.tabs.len(),
            window_width,
            scale_factor,
            tab_bar_height,
            self.config.tab_bar.show_close_buttons,
        );
    }

    /// Handle mouse event in tab bar area. Returns true if event was handled.
    pub fn handle_tab_bar_mouse(
        &mut self,
        x: f32,
        y: f32,
        pressed: bool,
        event_proxy: &EventLoopProxy<Event>,
    ) -> bool {
        if !self.config.tab_bar.should_show(self.tabs.len()) {
            return false;
        }

        let scale_factor = self.display.window.scale_factor as f32;
        let tab_bar_height = self.config.tab_bar.scaled_height(scale_factor);

        // Check if mouse is in tab bar area
        if y >= tab_bar_height {
            return false;
        }

        // Determine what was clicked/hovered
        let hover_state = crate::display::tab_bar::determine_hover_target(
            x,
            y,
            &self.tab_bar_state.layout,
            tab_bar_height,
        );

        // Update hover state
        self.tab_bar_state.set_hover_state(hover_state.clone());

        // Handle clicks
        if pressed {
            match hover_state {
                crate::display::tab_bar::HoverState::Tab(index) => {
                    self.switch_to_tab(index);
                },
                crate::display::tab_bar::HoverState::CloseButton(index) => {
                    self.close_tab(index);
                },
                crate::display::tab_bar::HoverState::NewTabButton => {
                    let options = crate::tab::TabOptions::new().with_activate(true);
                    let _ = self.create_tab(event_proxy.clone(), options);
                },
                crate::display::tab_bar::HoverState::None => {},
            }
        }

        self.dirty = true;
        true
    }

    /// Update the terminal window to the latest config.
    pub fn update_config(&mut self, new_config: Rc<UiConfig>) {
        let old_config = mem::replace(&mut self.config, new_config);

        // Apply ipc config if there are overrides.
        self.config = self.window_config.override_config_rc(self.config.clone());

        self.display.update_config(&self.config);

        // Update terminal options for all tabs
        for tab in &mut self.tabs {
            tab.terminal.lock().set_options(self.config.term_options());
        }

        // Reload cursor if its thickness has changed.
        if (old_config.cursor.thickness() - self.config.cursor.thickness()).abs() > f32::EPSILON {
            self.display.pending_update.set_cursor_dirty();
        }

        if old_config.font != self.config.font {
            let scale_factor = self.display.window.scale_factor as f32;
            // Do not update font size if it has been changed at runtime.
            if self.display.font_size == old_config.font.size().scale(scale_factor) {
                self.display.font_size = self.config.font.size().scale(scale_factor);
            }

            let font = self.config.font.clone().with_size(self.display.font_size);
            self.display.pending_update.set_font(font);
        }

        // Always reload the theme to account for auto-theme switching.
        self.display.window.set_theme(self.config.window.theme());

        // Update display if either padding options or resize increments were changed.
        let window_config = &old_config.window;
        if window_config.padding(1.) != self.config.window.padding(1.)
            || window_config.dynamic_padding != self.config.window.dynamic_padding
            || window_config.resize_increments != self.config.window.resize_increments
        {
            self.display.pending_update.dirty = true;
        }

        // Update title on config reload according to the following table.
        //
        // │cli │ dynamic_title │ current_title == old_config ││ set_title │
        // │ Y  │       _       │              _              ││     N     │
        // │ N  │       Y       │              Y              ││     Y     │
        // │ N  │       Y       │              N              ││     N     │
        // │ N  │       N       │              _              ││     Y     │
        if !self.preserve_title
            && (!self.config.window.dynamic_title
                || self.display.window.title() == old_config.window.identity.title)
        {
            self.display.window.set_title(self.config.window.identity.title.clone());
        }

        let opaque = self.config.window_opacity() >= 1.;

        // Disable shadows for transparent windows on macOS.
        #[cfg(target_os = "macos")]
        self.display.window.set_has_shadow(opaque);

        #[cfg(target_os = "macos")]
        self.display.window.set_option_as_alt(self.config.window.option_as_alt());

        // Change opacity and blur state.
        self.display.window.set_transparent(!opaque);
        self.display.window.set_blur(self.config.window.blur);

        // Update hint keys.
        self.display.hint_state.update_alphabet(self.config.hints.alphabet());

        // Update cursor blinking.
        let event = Event::new(TerminalEvent::CursorBlinkingChange.into(), None);
        self.event_queue.push(event.into());

        self.dirty = true;
    }

    /// Get reference to the window's configuration.
    #[cfg(unix)]
    pub fn config(&self) -> &UiConfig {
        &self.config
    }

    /// Clear the window config overrides.
    #[cfg(unix)]
    pub fn reset_window_config(&mut self, config: Rc<UiConfig>) {
        // Clear previous window errors.
        self.active_tab_mut().message_buffer.remove_target(LOG_TARGET_IPC_CONFIG);

        self.window_config.clear();

        // Reload current config to pull new IPC config.
        self.update_config(config);
    }

    /// Add new window config overrides.
    #[cfg(unix)]
    pub fn add_window_config(&mut self, config: Rc<UiConfig>, options: &ParsedOptions) {
        // Clear previous window errors.
        self.active_tab_mut().message_buffer.remove_target(LOG_TARGET_IPC_CONFIG);

        self.window_config.extend_from_slice(options);

        // Reload current config to pull new IPC config.
        self.update_config(config);
    }

    /// Draw the window.
    pub fn draw(&mut self, scheduler: &mut Scheduler) {
        self.display.window.requested_redraw = false;

        if self.occluded {
            return;
        }

        self.dirty = false;

        // Force the display to process any pending display update.
        self.display.process_renderer_update();

        // Request immediate re-draw if visual bell animation is not finished yet.
        if !self.display.visual_bell.completed() {
            // We can get an OS redraw which bypasses alacritty's frame throttling, thus
            // marking the window as dirty when we don't have frame yet.
            if self.display.window.has_frame {
                self.display.window.request_redraw();
            } else {
                self.dirty = true;
            }
        }

        // Rebuild tab bar layout if needed.
        if self.config.tab_bar.should_show(self.tabs.len()) {
            self.rebuild_tab_bar_layout();

            // Sync activity flags from tabs to tab bar state
            for (i, tab) in self.tabs.iter().enumerate() {
                if i < self.tab_bar_state.tabs.len() {
                    self.tab_bar_state.tabs[i].has_activity = tab.has_unseen_activity;
                }
            }
        }

        // Redraw the window.
        // Get mutable reference to active tab to access its fields.
        let tab_idx = self.active_tab_index;
        let tab = &mut self.tabs[tab_idx];
        let terminal = tab.terminal.lock();
        let message_buffer = &tab.message_buffer;
        let search_state = &mut tab.search_state;

        self.display.draw(
            terminal,
            scheduler,
            message_buffer,
            &self.config,
            search_state,
            &mut self.tab_bar_state,
        );
    }

    /// Process events for this terminal window.
    pub fn handle_event(
        &mut self,
        #[cfg(target_os = "macos")] event_loop: &ActiveEventLoop,
        event_proxy: &EventLoopProxy<Event>,
        clipboard: &mut Clipboard,
        scheduler: &mut Scheduler,
        event: WinitEvent<Event>,
    ) {
        match event {
            WinitEvent::AboutToWait
            | WinitEvent::WindowEvent { event: WindowEvent::RedrawRequested, .. } => {
                // Skip further event handling with no staged updates.
                if self.event_queue.is_empty() {
                    return;
                }

                // Continue to process all pending events.
            },
            event => {
                self.event_queue.push(event);
                return;
            },
        }

        // Get active tab and extract references to avoid borrow conflicts.
        let tab_idx = self.active_tab_index;
        let tab = &mut self.tabs[tab_idx];

        #[cfg(not(windows))]
        let master_fd = tab.master_fd;
        #[cfg(not(windows))]
        let shell_pid = tab.shell_pid;

        let old_is_searching = tab.search_state.history_index.is_some();
        let mut terminal = tab.terminal.lock();

        let context = ActionContext {
            cursor_blink_timed_out: &mut self.cursor_blink_timed_out,
            prev_bell_cmd: &mut self.prev_bell_cmd,
            message_buffer: &mut tab.message_buffer,
            inline_search_state: &mut tab.inline_search_state,
            search_state: &mut tab.search_state,
            rename_input: &mut tab.rename_input,
            close_confirmation_pending: &mut tab.close_confirmation_pending,
            modifiers: &mut self.modifiers,
            notifier: &mut tab.notifier,
            display: &mut self.display,
            mouse: &mut self.mouse,
            touch: &mut self.touch,
            dirty: &mut self.dirty,
            occluded: &mut self.occluded,
            terminal: &mut terminal,
            #[cfg(not(windows))]
            master_fd,
            #[cfg(not(windows))]
            shell_pid,
            preserve_title: self.preserve_title,
            config: &self.config,
            event_proxy,
            #[cfg(target_os = "macos")]
            event_loop,
            clipboard,
            scheduler,
            tab_action_queue: &mut self.tab_action_queue,
            tab_click_regions: &self.tab_bar_state.tab_click_regions,
            plus_button_region: &self.tab_bar_state.plus_button_region,
            left_arrow_region: &self.tab_bar_state.left_arrow_region,
            right_arrow_region: &self.tab_bar_state.right_arrow_region,
        };
        let mut processor = input::Processor::new(context);

        for event in self.event_queue.drain(..) {
            processor.handle_event(event);
        }

        // Drop the processor to release borrows
        drop(processor);

        // Drop terminal lock before tab actions
        drop(terminal);

        // Note: Activity marking for background tabs is now handled via tab_id routing
        // in the Wakeup event handler in event.rs. The mark_tab_activity_by_id method
        // is called when a background tab receives output.

        // Drain tab actions into local vec to avoid borrow conflicts
        let tab_actions: Vec<_> = self.tab_action_queue.drain(..).collect();

        // Process queued tab actions
        for action in tab_actions {
            eprintln!("[DEBUG] Processing tab action: {:?}", action);
            match action {
                crate::event::TabAction::Create => {
                    let _ = self.create_tab(event_proxy.clone(), TabOptions::new().with_activate(true));
                },
                crate::event::TabAction::Close => {
                    self.close_current_tab();
                },
                crate::event::TabAction::SelectNext => {
                    self.switch_to_next_tab();
                },
                crate::event::TabAction::SelectPrevious => {
                    self.switch_to_previous_tab();
                },
                crate::event::TabAction::SelectIndex(index) => {
                    self.switch_to_tab_by_number(index);
                },
                crate::event::TabAction::SelectLast => {
                    self.switch_to_last_tab();
                },
                crate::event::TabAction::UpdateTitle(title) => {
                    self.update_active_tab_title(title);
                },
                crate::event::TabAction::ScrollLeft => {
                    self.scroll_tabs_left();
                },
                crate::event::TabAction::ScrollRight => {
                    self.scroll_tabs_right();
                },
                crate::event::TabAction::StartRename => {
                    self.start_rename_mode();
                },
                crate::event::TabAction::Rename(name) => {
                    self.rename_active_tab(name);
                },
                crate::event::TabAction::CloseOtherTabs => {
                    self.close_other_tabs();
                },
                crate::event::TabAction::CloseTabsToRight => {
                    self.close_tabs_to_right();
                },
            }
        }

        // Re-lock terminal for DisplayUpdate
        let tab_idx = self.active_tab_index;

        // Process DisplayUpdate events.
        if self.display.pending_update.dirty {
            let tab = &mut self.tabs[tab_idx];
            let mut terminal = tab.terminal.lock();
            Self::submit_display_update(
                &mut terminal,
                &mut self.display,
                &mut tab.notifier,
                &tab.message_buffer,
                &mut tab.search_state,
                old_is_searching,
                &self.config,
            );
            self.dirty = true;
        }

        // Re-borrow tab for hint highlighting
        if self.dirty || self.mouse.hint_highlight_dirty {
            let terminal = self.tabs[tab_idx].terminal.lock();
            self.dirty |= self.display.update_highlighted_hints(
                &terminal,
                &self.config,
                &self.mouse,
                self.modifiers.state(),
            );
            self.mouse.hint_highlight_dirty = false;
        }

        // Don't call `request_redraw` when event is `RedrawRequested` since the `dirty` flag
        // represents the current frame, but redraw is for the next frame.
        if self.dirty
            && self.display.window.has_frame
            && !self.occluded
            && !matches!(event, WinitEvent::WindowEvent { event: WindowEvent::RedrawRequested, .. })
        {
            self.display.window.request_redraw();
        }
    }

    /// ID of this terminal context.
    pub fn id(&self) -> WindowId {
        self.display.window.id()
    }

    /// Write the ref test results to the disk.
    pub fn write_ref_test_results(&self) {
        // Dump grid state.
        let mut grid = self.active_tab().terminal.lock().grid().clone();
        grid.initialize_all();
        grid.truncate();

        let serialized_grid = json::to_string(&grid).expect("serialize grid");

        let size_info = &self.display.size_info;
        let size = TermSize::new(size_info.columns(), size_info.screen_lines());
        let serialized_size = json::to_string(&size).expect("serialize size");

        let serialized_config = format!("{{\"history_size\":{}}}", grid.history_size());

        File::create("./grid.json")
            .and_then(|mut f| f.write_all(serialized_grid.as_bytes()))
            .expect("write grid.json");

        File::create("./size.json")
            .and_then(|mut f| f.write_all(serialized_size.as_bytes()))
            .expect("write size.json");

        File::create("./config.json")
            .and_then(|mut f| f.write_all(serialized_config.as_bytes()))
            .expect("write config.json");
    }

    /// Submit the pending changes to the `Display`.
    fn submit_display_update(
        terminal: &mut Term<EventProxy>,
        display: &mut Display,
        notifier: &mut Notifier,
        message_buffer: &MessageBuffer,
        search_state: &mut SearchState,
        old_is_searching: bool,
        config: &UiConfig,
    ) {
        // Compute cursor positions before resize.
        let num_lines = terminal.screen_lines();
        let cursor_at_bottom = terminal.grid().cursor.point.line + 1 == num_lines;
        let origin_at_bottom = if terminal.mode().contains(TermMode::VI) {
            terminal.vi_mode_cursor.point.line == num_lines - 1
        } else {
            search_state.direction == Direction::Left
        };

        display.handle_update(terminal, notifier, message_buffer, search_state, config);

        let new_is_searching = search_state.history_index.is_some();
        if !old_is_searching && new_is_searching {
            // Scroll on search start to make sure origin is visible with minimal viewport motion.
            let display_offset = terminal.grid().display_offset();
            if display_offset == 0 && cursor_at_bottom && !origin_at_bottom {
                terminal.scroll_display(Scroll::Delta(1));
            } else if display_offset != 0 && origin_at_bottom {
                terminal.scroll_display(Scroll::Delta(-1));
            }
        }
    }
}

impl Drop for WindowContext {
    fn drop(&mut self) {
        // Save tab session before closing.
        self.save_tab_session();

        // Shutdown all tabs' PTYs.
        for tab in &mut self.tabs {
            let _ = tab.notifier.0.send(Msg::Shutdown);
        }
    }
}
