//! Strata's commands for the native menu. app-kit builds the menu bar from
//! these and the built-in items `menu.toml` switches on (guidance
//! `design/native-apps.md`, rule 1); each item reaches the webview as one
//! `command` event, bound by id in `App.tsx`. Domain menus (Image) sit
//! between View and Window.

use preset_app_kit::{AppKit, Command, MenuName};
use tauri::{AppHandle, Emitter, Manager, Runtime, WebviewUrl, WebviewWindowBuilder};

use crate::history::Curation;

/// Event telling the Settings window to scroll a section into view.
pub const SETTINGS_GOTO: &str = "settings://goto";

/// Image ▸ Describe, and the pause toggle beside it. `App.tsx` binds both.
/// View ▸ Quick Look: opens or closes Quickview on the current image.
pub const QUICK_LOOK: &str = "view.quick_look";

pub const DESCRIBE: &str = "image.describe";
pub const DESCRIBE_PAUSE: &str = "image.describe_pause";

/// Image ▸ Copy Path (the library's copy) and Copy Source Path.
pub const COPY_PATH: &str = "image.copy_path";
pub const COPY_SOURCE_PATH: &str = "image.copy_source_path";

/// The Document menu, for the apps' documents (`documents.rs`). Copy Path
/// stays in Image, where its chord is, and takes documents too.
pub const DOCUMENT_OPEN: &str = "document.open";
pub const DOCUMENT_REVEAL: &str = "document.reveal";
pub const DOCUMENT_REMOVE: &str = "document.remove";

pub const MENU_CONFIG: &str = include_str!("../menu.toml");

/// Show the Settings window, creating it the first time. Same frontend, told
/// apart by `?window=settings`; `@preset.nz/preferences` fills it.
///
/// `section` is a section id (`describe`): an open window is told with
/// `settings://goto`, a new one reads it from the URL, and either scrolls that
/// section into view. The schema has no pages, so a section is the finest
/// address there is.
pub fn open_settings<R: Runtime>(app: &AppHandle<R>, section: Option<&str>) {
    if let Some(w) = app.get_webview_window("settings") {
        let _ = w.show();
        let _ = w.set_focus();
        if let Some(section) = section {
            let _ = app.emit_to("settings", SETTINGS_GOTO, section);
        }
        return;
    }
    let url = match section {
        Some(s) => format!("index.html?window=settings&section={s}"),
        None => "index.html?window=settings".to_string(),
    };
    let url = WebviewUrl::App(url.into());
    let _ = WebviewWindowBuilder::new(app, "settings", url)
        .title("Settings")
        .inner_size(560.0, 520.0)
        .min_inner_size(420.0, 360.0)
        .build();
}

fn commands() -> Vec<Command> {
    vec![
        // The one File command: Strata has no documents (menu.toml), but it
        // makes the work projects the family shares (work-projects.md).
        // No shortcut: none is conventional, and Option+Cmd+N is a global
        // hotkey in some browsers (Arc's Little Arc), which takes it first.
        Command::item("file.new_project", "New Project…")
            .menu(MenuName::File)
            .section(0),
        Command::item("edit.find", "Find…")
            .accelerator("CmdOrCtrl+F")
            .menu(MenuName::Edit)
            .section(2),
        Command::item("edit.save_search", "Save Search…")
            .menu(MenuName::Edit)
            .section(2),
        Command::toggle("view.palette_markers", "Palette Markers")
            .accelerator("CmdOrCtrl+Shift+M")
            .menu(MenuName::View)
            .section(0)
            .unchecked(),
        // Space, like Finder's Quick Look, is a webview key (App.tsx), not this
        // item's accelerator: as an accelerator the webview also scrolled the
        // grid on it, and a held Space toggled Quickview open and shut.
        Command::item(QUICK_LOOK, "Quick Look")
            .menu(MenuName::View)
            .section(0)
            .disabled(),
        Command::toggle("view.hide_empty_properties", "Hide Empty Properties")
            .menu(MenuName::View)
            .section(1)
            .unchecked(),
    ]
    .into_iter()
    .chain(image_commands())
    .chain(document_commands())
    .collect()
}

fn document_commands() -> Vec<Command> {
    let item = |id: &str, title: &str, section| {
        Command::item(id, title)
            .domain("Document")
            .section(section)
            .disabled()
    };
    vec![
        // Cmd+O opens the selection, as in the Finder.
        item(DOCUMENT_OPEN, "Open", 0).accelerator("CmdOrCtrl+O"),
        item(DOCUMENT_REVEAL, "Show in Finder", 0),
        item(DOCUMENT_REMOVE, "Remove from Strata", 1),
    ]
}

/// The Image menu: curation of the selected image, and collections. Bare keys, as Lightroom and
/// Photos do: F hearts, 1 to 7 label, 0 clears. The webview disables them while
/// a text field has focus, so typing an "f" never hearts anything.
fn image_commands() -> Vec<Command> {
    let mut commands = vec![Command::toggle("image.favourite", "Favourite")
        .accelerator("F")
        .domain("Image")
        .section(0)
        .unchecked()
        .disabled()];
    let labels = crate::curation::LABELS
        .iter()
        .enumerate()
        .map(|(i, label)| {
            let title = format!("{}{}", label[..1].to_uppercase(), &label[1..]);
            Command::item(&format!("image.label.{label}"), &title)
                .accelerator(&(i + 1).to_string())
                .domain("Image")
                .submenu("Colour Label")
                .section(1)
                .disabled()
        });
    commands.extend(labels);
    commands.push(
        Command::item("image.new_collection", "New Collection…")
            .accelerator("CmdOrCtrl+Shift+N")
            .domain("Image")
            .section(2),
    );
    commands.push(
        Command::item("image.remove_from_collection", "Remove from Collection")
            .domain("Image")
            .section(2)
            .disabled(),
    );
    commands.push(
        Command::item("image.label.none", "No Label")
            .accelerator("0")
            .domain("Image")
            .submenu("Colour Label")
            .section(1)
            .category("clear")
            .disabled(),
    );
    // Describe: no accelerators, an overnight job doesn't need one. Pause is
    // a check toggle (checked while paused) because a native item can't
    // swap its title to Resume.
    commands.push(
        Command::item(DESCRIBE, "Describe")
            .domain("Image")
            .section(3)
            .disabled(),
    );
    commands.push(
        Command::toggle(DESCRIBE_PAUSE, "Pause Describing")
            .domain("Image")
            .section(3)
            .unchecked()
            .disabled(),
    );
    // Option+Cmd+C is the Finder's Copy as Pathname.
    commands.push(
        Command::item(COPY_PATH, "Copy Path")
            .accelerator("CmdOrCtrl+Alt+C")
            .domain("Image")
            .section(4)
            .disabled(),
    );
    commands.push(
        Command::item(COPY_SOURCE_PATH, "Copy Source Path")
            .domain("Image")
            .section(4)
            .disabled(),
    );
    commands
}

pub fn install<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    AppKit::<R>::new("Strata")
        .menu_config(MENU_CONFIG)
        .commands(commands())
        .on_command(|app, id| match id {
            "app.settings" => {
                open_settings(app, None);
                true
            }
            _ => false,
        })
        .install_history::<Curation>(app)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_config_parses_and_has_no_document_slots() {
        let config = preset_app_kit::MenuConfig::parse(MENU_CONFIG).unwrap();
        assert!(config.file.document_slots_on().is_empty());
        assert!(!config.file.close);
        assert!(config.app.settings);
    }

    #[test]
    fn describe_is_in_the_image_menu_with_a_pause_toggle_and_no_accelerator() {
        let all = commands();
        let ids: Vec<String> = all.iter().map(|c| format!("{c:?}")).collect();
        for id in [DESCRIBE, DESCRIBE_PAUSE] {
            let one: Vec<_> = ids
                .iter()
                .filter(|d| d.contains(&format!("\"{id}\"")))
                .collect();
            assert_eq!(one.len(), 1, "{id}");
            assert!(!one[0].contains("accelerator: Some"), "{id}: {}", one[0]);
        }
        assert!(!ids.iter().any(|d| d.contains("describe_resume")));
    }
}
