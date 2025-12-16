//! Tab management for Alacritty.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

#[cfg(not(windows))]
use std::os::unix::io::RawFd;

use alacritty_terminal::event_loop::Notifier;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::Term;

use crate::event::{EventProxy, InlineSearchState, SearchState};
use crate::message_bar::MessageBuffer;

/// Unique identifier for a tab within a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TabId(usize);

impl TabId {
    /// Create a new unique tab ID.
    pub fn new() -> Self {
        static NEXT_ID: AtomicUsize = AtomicUsize::new(0);
        Self(NEXT_ID.fetch_add(1, Ordering::Relaxed))
    }
}

impl Default for TabId {
    fn default() -> Self {
        Self::new()
    }
}

/// A single tab within an Alacritty window.
///
/// Each tab contains its own terminal, PTY connection, and per-tab state
/// like search state and message buffer.
pub struct Tab {
    /// Unique identifier for this tab.
    id: TabId,

    /// Display title for this tab.
    pub title: String,

    /// Whether the title was explicitly set by the user.
    ///
    /// When false, the title can be updated by PTY escape sequences.
    pub title_is_user_set: bool,

    /// Terminal state for this tab.
    pub terminal: Arc<FairMutex<Term<EventProxy>>>,

    /// Notifier for sending messages to this tab's PTY event loop.
    pub notifier: Notifier,

    /// Search state for this tab.
    pub search_state: SearchState,

    /// Inline search state (for vi mode) for this tab.
    pub inline_search_state: InlineSearchState,

    /// Message buffer for displaying notifications in this tab.
    pub message_buffer: MessageBuffer,

    /// PTY master file descriptor (Unix only).
    #[cfg(not(windows))]
    pub master_fd: RawFd,

    /// Shell process ID (Unix only).
    #[cfg(not(windows))]
    pub shell_pid: u32,

    /// Timestamp when this tab was created.
    pub created_at: Instant,

    /// Whether this tab needs to be redrawn.
    pub dirty: bool,

    /// Whether this tab has unseen output (when in background).
    pub has_unseen_activity: bool,

    /// Current rename input (Some when in rename mode).
    pub rename_input: Option<String>,

    /// Whether waiting for close confirmation.
    pub close_confirmation_pending: bool,

    /// Timestamp of last activity (for debounced notifications).
    pub last_activity: Option<Instant>,
}

impl Tab {
    /// Create a new tab with the given ID.
    ///
    /// The `TabId` is generated externally to allow associating it with the
    /// `EventProxy` before the tab is created.
    pub fn new(
        id: TabId,
        title: String,
        title_is_user_set: bool,
        terminal: Arc<FairMutex<Term<EventProxy>>>,
        notifier: Notifier,
        #[cfg(not(windows))] master_fd: RawFd,
        #[cfg(not(windows))] shell_pid: u32,
    ) -> Self {
        Self {
            id,
            title,
            title_is_user_set,
            terminal,
            notifier,
            search_state: Default::default(),
            inline_search_state: Default::default(),
            message_buffer: Default::default(),
            #[cfg(not(windows))]
            master_fd,
            #[cfg(not(windows))]
            shell_pid,
            created_at: Instant::now(),
            dirty: true,
            has_unseen_activity: false,
            rename_input: None,
            close_confirmation_pending: false,
            last_activity: None,
        }
    }

    /// Get the unique ID of this tab.
    pub fn id(&self) -> TabId {
        self.id
    }

    /// Set the tab title.
    pub fn set_title(&mut self, title: String, user_set: bool) {
        self.title = title;
        self.title_is_user_set = user_set;
    }

    /// Get the working directory of the shell running in this tab.
    #[cfg(target_os = "macos")]
    pub fn working_directory(&self) -> Option<String> {
        use crate::macos::proc;

        eprintln!("[DEBUG] Getting working directory for shell_pid: {}", self.shell_pid);
        match proc::cwd(self.shell_pid as i32) {
            Ok(path) => {
                let path_str = path.to_str().map(|s| s.to_string());
                eprintln!("[DEBUG] Working directory found: {:?}", path_str);
                path_str
            },
            Err(e) => {
                eprintln!("[DEBUG] Failed to get working directory: {}", e);
                None
            },
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub fn working_directory(&self) -> Option<String> {
        // Could implement for Linux using /proc/<pid>/cwd
        None
    }

    /// Mark this tab as dirty (needs redraw).
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }
}

/// Options for creating a new tab.
#[derive(Debug, Clone, Default)]
pub struct TabOptions {
    /// Optional title for the tab.
    pub title: Option<String>,

    /// Whether to activate the tab immediately after creation.
    pub activate: bool,

    /// Optional working directory for the tab's shell.
    pub working_directory: Option<String>,

    /// Optional command to run instead of the default shell.
    pub command: Option<Vec<String>>,
}

impl TabOptions {
    /// Create tab options with default settings.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the tab title.
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Set whether to activate the tab immediately.
    pub fn with_activate(mut self, activate: bool) -> Self {
        self.activate = activate;
        self
    }

    /// Set the working directory.
    pub fn with_working_directory(mut self, dir: impl Into<String>) -> Self {
        self.working_directory = Some(dir.into());
        self
    }
}
