#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod flow;
#[cfg(feature = "test-mic")]
mod test_mic;

use flow::{Command, Flow};
use sotto_core::hotkey::{self, HotkeyEvent};
use sotto_core::models::ModelStore;
use sotto_core::store::Store;
use std::path::{Path, PathBuf};
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder};

/// Passed by the start-at-sign-in entry.
const HIDDEN: &str = "--hidden";

fn main() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show_main(app)))
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec![HIDDEN])))
        .invoke_handler(tauri::generate_handler![
            commands::snapshot,
            commands::save_settings,
            commands::choose_shortcut,
            commands::dictation,
            commands::microphones,
            commands::history,
            commands::edit_entry,
            commands::delete_entry,
            commands::clear_history,
            commands::copy_text,
            commands::terms,
            commands::save_term,
            commands::delete_term,
            commands::download_language,
            commands::remove_language,
            commands::set_api_key,
            commands::test_ai,
        ])
        .setup(|app| setup(app.handle()))
        .build(tauri::generate_context!())
        .expect("the application can be built");

    app.run(|app, event| match event {
        // closing the window leaves Sotto in the tray
        RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(),
        RunEvent::Exit => {
            hotkey::stop();
            if let Some(flow) = app.try_state::<Flow>() {
                flow.shut_down();
            }
        }
        _ => {}
    });
}

fn setup(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let data = match std::env::var_os("SOTTO_DATA_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => app.path().app_local_data_dir()?,
    };
    std::fs::create_dir_all(&data)?;
    start_logging(&data);
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "starting");

    let store = Store::open(&data.join("sotto.db"))?;
    let models = ModelStore::new(data.join("models"));
    models.install_bundled(&app.path().resource_dir()?.join("models"))?;

    let window = WebviewWindowBuilder::new(app, "overlay", WebviewUrl::App("overlay.html".into()))
        .title("Sotto")
        .inner_size(flow::OVERLAY_SIZE.0, flow::OVERLAY_SIZE.1)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .focusable(false)
        .visible(false)
        .build()?;

    let flow = Flow::new(app.clone(), store, models, window);
    let commands = flow.commands();
    app.manage(flow);
    let watching = hotkey::start(move |e| {
        let _ = commands.send(match e {
            HotkeyEvent::Start => Command::Start,
            HotkeyEvent::Stop => Command::Stop,
            HotkeyEvent::Cancel => Command::Cancel,
            HotkeyEvent::Chosen(keys) => Command::Chosen(keys),
        });
    });
    if let Err(e) = watching {
        tracing::error!("keyboard shortcut unavailable: {e}");
    }

    tray(app)?;
    if !std::env::args().any(|a| a == HIDDEN) {
        show_main(app);
    }
    Ok(())
}

fn tray(app: &AppHandle) -> tauri::Result<()> {
    let menu = MenuBuilder::new(app)
        .item(&MenuItemBuilder::with_id("open", "Open Sotto").build(app)?)
        .separator()
        .item(&MenuItemBuilder::with_id("quit", "Quit").build(app)?)
        .build()?;
    TrayIconBuilder::with_id("tray")
        .icon(app.default_window_icon().expect("an icon is bundled").clone())
        .tooltip("Sotto")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, e| match e.id().as_ref() {
            "open" => show_main(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                show_main(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

/// The main window exists only while open, so its memory is free the rest of the time.
fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.set_focus();
        return;
    }
    let app = app.clone();
    // creating a window inside an event handler would deadlock WebView2
    std::thread::spawn(move || {
        let built = WebviewWindowBuilder::new(&app, "main", WebviewUrl::App("index.html".into()))
            .title("Sotto")
            .inner_size(940.0, 660.0)
            .min_inner_size(760.0, 520.0)
            .center()
            .theme(Some(tauri::Theme::Dark))
            .background_color(tauri::window::Color(20, 21, 20, 255))
            .build();
        if let Err(e) = built {
            tracing::error!("main window: {e}");
        }
    });
}

fn start_logging(data: &Path) {
    let file = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("sotto")
        .filename_suffix("log")
        .max_log_files(5)
        .build(data.join("logs"));
    if let Ok(file) = file {
        let _ = tracing_subscriber::fmt().with_ansi(false).with_writer(std::sync::Mutex::new(file)).try_init();
    }
}
