//! Keyboard shortcuts that also work while a web page has the keyboard. The interface gets their
//! names in a "shortcut" event, and `runShortcut` in `ui/app.js` carries them out.

use tauri::{AppHandle, Emitter};

fn send(app: &AppHandle, name: &str) {
    let _ = app.emit_to("main", "shortcut", name);
}

/// On a Mac the menu bar has the shortcuts.
#[cfg(target_os = "macos")]
pub fn install(app: &AppHandle) -> tauri::Result<()> {
    use tauri::menu::{
        AboutMetadata, Menu, MenuItem, PredefinedMenuItem as Standard, Submenu, WINDOW_SUBMENU_ID,
    };

    let item = |name: &str, text: &str, keys: &str| {
        MenuItem::with_id(app, name, text, true, Some(keys))
    };
    let line = || Standard::separator(app);
    let info = app.package_info();
    let about = AboutMetadata {
        name: Some(info.name.clone()),
        version: Some(info.version.to_string()),
        ..Default::default()
    };
    let window = Submenu::with_id_and_items(
        app,
        WINDOW_SUBMENU_ID,
        "Window",
        true,
        &[
            &Standard::minimize(app, None)?,
            &Standard::maximize(app, None)?,
            &line()?,
            &item("next-tab", "Next Tab", "Ctrl+Tab")?,
            &item("previous-tab", "Previous Tab", "Ctrl+Shift+Tab")?,
            &line()?,
        ],
    )?;
    for n in 1..=8 {
        window.append(&item(&format!("tab-{n}"), &format!("Tab {n}"), &format!("Cmd+{n}"))?)?;
    }
    window.append(&item("tab-9", "Last Tab", "Cmd+9")?)?;

    let menu = Menu::with_items(
        app,
        &[
            &Submenu::with_items(
                app,
                info.name.clone(),
                true,
                &[
                    &Standard::about(app, None, Some(about))?,
                    &line()?,
                    &Standard::services(app, None)?,
                    &line()?,
                    &Standard::hide(app, None)?,
                    &Standard::hide_others(app, None)?,
                    &line()?,
                    &Standard::quit(app, None)?,
                ],
            )?,
            &Submenu::with_items(
                app,
                "File",
                true,
                &[
                    &item("new-tab", "New Tab", "Cmd+T")?,
                    &item("new-private-tab", "New Private Tab", "Cmd+Shift+N")?,
                    &item("reopen-tab", "Reopen Closed Tab", "Cmd+Shift+T")?,
                    &item("address", "Open Location…", "Cmd+L")?,
                    &item("commands", "Commands…", "Cmd+K")?,
                    &line()?,
                    &item("close-tab", "Close Tab", "Cmd+W")?,
                    &line()?,
                    &item("print", "Print…", "Cmd+P")?,
                ],
            )?,
            &Submenu::with_items(
                app,
                "Edit",
                true,
                &[
                    &Standard::undo(app, None)?,
                    &Standard::redo(app, None)?,
                    &line()?,
                    &Standard::cut(app, None)?,
                    &Standard::copy(app, None)?,
                    &Standard::paste(app, None)?,
                    &Standard::select_all(app, None)?,
                    &line()?,
                    &item("find", "Find…", "Cmd+F")?,
                ],
            )?,
            &Submenu::with_items(
                app,
                "View",
                true,
                &[
                    &item("reload", "Reload This Page", "Cmd+R")?,
                    &line()?,
                    &item("zoom-reset", "Actual Size", "Cmd+0")?,
                    &item("zoom-in", "Zoom In", "Cmd+=")?,
                    &item("zoom-out", "Zoom Out", "Cmd+-")?,
                    &line()?,
                    &Standard::fullscreen(app, None)?,
                ],
            )?,
            &Submenu::with_items(
                app,
                "History",
                true,
                &[
                    &item("back", "Back", "Cmd+[")?,
                    &item("forward", "Forward", "Cmd+]")?,
                    &line()?,
                    &item("history", "Show History", "Cmd+Y")?,
                    &item("bookmark", "Bookmark This Page", "Cmd+D")?,
                ],
            )?,
            &window,
        ],
    )?;
    app.set_menu(menu)?;
    app.on_menu_event(|app, event| send(app, event.id().as_ref()));
    Ok(())
}

/// The shortcut for a key by its lower-case name, as in Chrome on Windows and Linux.
#[cfg(any(not(target_os = "macos"), test))]
fn shortcut(ctrl: bool, shift: bool, alt: bool, key: &str) -> Option<String> {
    let name = match (ctrl, shift, alt, key) {
        (true, false, false, "t") => "new-tab",
        (true, true, false, "n") => "new-private-tab",
        (true, true, false, "t") => "reopen-tab",
        (true, false, false, "w" | "f4") => "close-tab",
        (true, false, false, "l") => "address",
        (true, false, false, "k") => "commands",
        (true, false, false, "p") => "print",
        (true, false, false, "f") => "find",
        (true, false, false, "h") => "history",
        (true, false, false, "d") => "bookmark",
        (true, false, false, "r") | (false, false, false, "f5") => "reload",
        (true, false, false, "0") => "zoom-reset",
        (true, _, false, "=" | "+") => "zoom-in",
        (true, _, false, "-") => "zoom-out",
        (true, false, false, "tab") => "next-tab",
        (true, true, false, "tab") => "previous-tab",
        (false, false, true, "left") => "back",
        (false, false, true, "right") => "forward",
        (true, false, false, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9") => {
            return Some(format!("tab-{key}"));
        }
        _ => return None,
    };
    Some(name.into())
}

/// On Linux the window sees each key before the page does.
#[cfg(target_os = "linux")]
pub fn install(app: &AppHandle) -> tauri::Result<()> {
    use gtk::gdk::ModifierType;
    use gtk::prelude::*;
    use tauri::Manager;

    let Some(window) = app.get_window("main") else {
        return Ok(());
    };
    let app = app.clone();
    window.gtk_window()?.connect_key_press_event(move |_, event| {
        let held = event.state();
        let key = event.keyval();
        let key = match key.to_unicode().filter(|c| !c.is_control()) {
            Some(letter) => letter.to_lowercase().to_string(),
            None => match key.name().as_deref() {
                // Shift turns Tab into another key.
                Some("ISO_Left_Tab") => "tab".into(),
                Some(name) => name.to_lowercase(),
                None => return gtk::glib::Propagation::Proceed,
            },
        };
        let name = shortcut(
            held.contains(ModifierType::CONTROL_MASK),
            held.contains(ModifierType::SHIFT_MASK),
            held.contains(ModifierType::MOD1_MASK),
            &key,
        );
        match name {
            Some(name) => {
                send(&app, &name);
                gtk::glib::Propagation::Stop
            }
            None => gtk::glib::Propagation::Proceed,
        }
    });
    Ok(())
}

/// On Windows each page view offers its keys first.
#[cfg(windows)]
pub fn listen(app: &AppHandle, webview: &tauri::Webview) -> tauri::Result<()> {
    use webview2_com::AcceleratorKeyPressedEventHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN, COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyState, VK_CONTROL, VK_F4, VK_F5, VK_LEFT, VK_MENU, VK_OEM_MINUS, VK_OEM_PLUS,
        VK_RIGHT, VK_SHIFT, VK_TAB, VIRTUAL_KEY,
    };

    let app = app.clone();
    webview.with_webview(move |webview| unsafe {
        let handler = AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = Default::default();
            args.KeyEventKind(&mut kind)?;
            if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
            {
                return Ok(());
            }
            let mut code = 0;
            args.VirtualKey(&mut code)?;
            let key = match VIRTUAL_KEY(code as u16) {
                VK_TAB => "tab".into(),
                VK_LEFT => "left".into(),
                VK_RIGHT => "right".into(),
                VK_F4 => "f4".into(),
                VK_F5 => "f5".into(),
                VK_OEM_PLUS => "=".into(),
                VK_OEM_MINUS => "-".into(),
                // The codes of letters and digits are their ASCII codes.
                VIRTUAL_KEY(code @ (0x30..=0x39 | 0x41..=0x5A)) => {
                    (code as u8 as char).to_ascii_lowercase().to_string()
                }
                _ => return Ok(()),
            };
            let held = |key: VIRTUAL_KEY| GetKeyState(key.0 as i32) < 0;
            if let Some(name) = shortcut(held(VK_CONTROL), held(VK_SHIFT), held(VK_MENU), &key) {
                args.SetHandled(true)?;
                send(&app, &name);
            }
            Ok(())
        }));
        let mut token = 0;
        let _ = webview.controller().add_AcceleratorKeyPressed(&handler, &mut token);
    })
}

#[cfg(windows)]
pub fn install(app: &AppHandle) -> tauri::Result<()> {
    use tauri::Manager;
    app.get_webview("main").map_or(Ok(()), |webview| listen(app, &webview))
}

#[cfg(test)]
mod tests {
    use super::shortcut;

    #[test]
    fn knows_the_shortcuts_of_chrome() {
        let name = |ctrl, shift, alt, key| shortcut(ctrl, shift, alt, key);
        assert_eq!(name(true, false, false, "t").as_deref(), Some("new-tab"));
        assert_eq!(name(true, true, false, "t").as_deref(), Some("reopen-tab"));
        assert_eq!(name(true, true, false, "n").as_deref(), Some("new-private-tab"));
        assert_eq!(name(true, false, false, "3").as_deref(), Some("tab-3"));
        assert_eq!(name(true, true, false, "+").as_deref(), Some("zoom-in"));
        // Plain typing and AltGr characters stay with the page.
        assert_eq!(name(false, false, false, "t"), None);
        assert_eq!(name(true, false, true, "l"), None);
    }
}
