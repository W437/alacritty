//! macOS menu bar setup for tab management.

use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSMenu, NSMenuItem};
use objc2_foundation::NSString;

/// Set up the macOS application menu with tab management items.
///
/// Note: Menu items will show keyboard shortcuts. The shortcuts work but clicking
/// menu items won't trigger actions (would require Objective-C target-action setup).
pub fn setup_tab_menu(mtm: MainThreadMarker) {
    let app = NSApplication::sharedApplication(mtm);

    // Get the main menu
    let Some(main_menu) = app.mainMenu() else {
        eprintln!("[DEBUG] No main menu found");
        return;
    };

    // Create the Shortcuts menu
    let tab_menu = NSMenu::new(mtm);
    tab_menu.setTitle(&NSString::from_str("Shortcuts"));

    // Add menu items - shortcuts work via existing keybindings
    add_menu_item(&tab_menu, "New Tab", "t", mtm);
    add_menu_item_no_key(&tab_menu, "Close Tab               ⌘⇧W", mtm);

    tab_menu.addItem(&NSMenuItem::separatorItem(mtm));

    add_menu_item(&tab_menu, "Previous Tab", "1", mtm);
    add_menu_item(&tab_menu, "Next Tab", "2", mtm);

    tab_menu.addItem(&NSMenuItem::separatorItem(mtm));

    add_menu_item_no_key(&tab_menu, "Rename Tab                ⌘⇧R", mtm);

    // Create the Shortcuts menu item and set its submenu
    let tab_menu_item = NSMenuItem::new(mtm);
    tab_menu_item.setTitle(&NSString::from_str("Shortcuts"));
    tab_menu_item.setSubmenu(Some(&tab_menu));

    // Insert after the app menu (index 1)
    let item_count = main_menu.numberOfItems();
    let insert_index = if item_count > 1 { 1 } else { item_count };
    main_menu.insertItem_atIndex(&tab_menu_item, insert_index);

    eprintln!("[DEBUG] Shortcuts menu added to menu bar with {} items", tab_menu.numberOfItems());
}

/// Add a menu item with keyboard shortcut (Cmd+key).
fn add_menu_item(menu: &NSMenu, title: &str, key: &str, mtm: MainThreadMarker) {
    let item = NSMenuItem::new(mtm);
    item.setTitle(&NSString::from_str(title));
    item.setKeyEquivalent(&NSString::from_str(key));
    menu.addItem(&item);
}

/// Add a menu item without keyboard shortcut.
fn add_menu_item_no_key(menu: &NSMenu, title: &str, mtm: MainThreadMarker) {
    let item = NSMenuItem::new(mtm);
    item.setTitle(&NSString::from_str(title));
    menu.addItem(&item);
}

// No longer needed since we're not implementing full action handling
pub fn set_event_proxy(_proxy: winit::event_loop::EventLoopProxy<crate::event::Event>) {
    // Placeholder - full menu action handling would use this
}
