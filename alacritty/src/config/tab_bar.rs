//! Tab bar configuration.

use serde::{Deserialize, Serialize};

use alacritty_config_derive::ConfigDeserialize;

use crate::display::color::Rgb;

/// Tab bar configuration.
#[derive(ConfigDeserialize, Serialize, Debug, Clone, PartialEq)]
pub struct TabBarConfig {
    /// Enable tab bar display.
    pub enabled: bool,

    /// Tab bar height in pixels (scaled by DPI).
    pub height: f32,

    /// Show close buttons on tabs.
    pub show_close_buttons: bool,

    /// Hide tab bar when only one tab is open.
    pub hide_single_tab: bool,

    /// Persist tabs across sessions.
    pub persist_tabs: bool,

    /// Activity notification delay in milliseconds (debounce).
    /// Shows indicator only after output stops for this duration.
    pub activity_delay_ms: u64,

    /// Play sound when tab activity is detected.
    pub activity_sound: bool,

    /// Tab bar colors.
    #[config(flatten)]
    pub colors: TabBarColors,
}

impl Default for TabBarConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            height: 36.0,
            show_close_buttons: true,
            hide_single_tab: false,
            persist_tabs: false,
            activity_delay_ms: 1500, // 1.5 seconds default
            activity_sound: true,
            colors: TabBarColors::default(),
        }
    }
}

impl TabBarConfig {
    /// Get the tab bar height scaled by DPI.
    pub fn scaled_height(&self, scale_factor: f32) -> f32 {
        (self.height * scale_factor).floor()
    }

    /// Check if tab bar should be shown given the number of tabs.
    pub fn should_show(&self, num_tabs: usize) -> bool {
        self.enabled && (!self.hide_single_tab || num_tabs > 1)
    }
}

/// Tab bar color configuration.
#[derive(ConfigDeserialize, Serialize, Debug, Clone, PartialEq)]
pub struct TabBarColors {
    /// Active tab background color.
    pub active_background: Rgb,

    /// Active tab foreground color.
    pub active_foreground: Rgb,

    /// Inactive tab background color.
    pub inactive_background: Rgb,

    /// Inactive tab foreground color.
    pub inactive_foreground: Rgb,

    /// Hover state background color.
    pub hover_background: Rgb,

    /// Separator color between tabs.
    pub separator_color: Rgb,

    /// Drop indicator color during drag.
    pub drop_indicator_color: Rgb,

    /// Close button foreground color.
    pub close_button_foreground: Rgb,

    /// Close button hover foreground color.
    pub close_button_hover_foreground: Rgb,

    /// Close button hover background color.
    pub close_button_hover_background: Rgb,
}

impl Default for TabBarColors {
    fn default() -> Self {
        Self {
            // Active tab - bright blue for visibility
            active_background: Rgb::new(0, 120, 215),
            active_foreground: Rgb::new(255, 255, 255),

            // Inactive tabs - darker gray
            inactive_background: Rgb::new(50, 50, 50),
            inactive_foreground: Rgb::new(200, 200, 200),

            // Hover state
            hover_background: Rgb::new(50, 50, 50),

            // Separators and indicators
            separator_color: Rgb::new(80, 80, 80),
            drop_indicator_color: Rgb::new(0, 120, 215),

            // Close button
            close_button_foreground: Rgb::new(180, 180, 180),
            close_button_hover_foreground: Rgb::new(255, 255, 255),
            close_button_hover_background: Rgb::new(200, 50, 50),
        }
    }
}
