pub mod app;
pub mod commands;
pub mod db;
pub mod logging;
pub mod settings;

use app::{App, Sink};
use bakuapi_core::secrets::SecretStore;
use serde_json::Value;
use std::{path::PathBuf, sync::Arc, time::Duration};
use tauri::{AppHandle, Emitter, Manager, RunEvent, Runtime};

struct Window<R: Runtime>(AppHandle<R>);
impl<R: Runtime> Sink for Window<R> {
    fn emit(&self, event: &str, payload: Value) {
        if let Err(e) = self.0.emit(event, payload) {
            log::warn!("Could not deliver {event}: {e}");
        }
    }
}

/// Everything except the runtime and the window, so tests can host the same application.
pub fn configure<R: Runtime>(builder: tauri::Builder<R>, store: Arc<dyn SecretStore>, data_dir: Option<PathBuf>) -> tauri::Builder<R> {
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            commands::pick_folder,
            commands::pick_file,
            commands::app_state,
            commands::settings_save,
            commands::layout_save,
            commands::globals_get,
            commands::globals_save,
            commands::workspace_create,
            commands::workspace_open,
            commands::workspace_load,
            commands::workspaces_list,
            commands::workspace_save,
            commands::workspace_remove,
            commands::secrets_missing,
            commands::item_add,
            commands::item_save,
            commands::item_move,
            commands::item_duplicate,
            commands::item_delete,
            commands::favorite_set,
            commands::environment_save,
            commands::environment_delete,
            commands::send,
            commands::cancel,
            commands::preview,
            commands::scripts_pending,
            commands::scripts_approve,
            commands::body_text,
            commands::body_base64,
            commands::body_save,
            commands::stream_open,
            commands::stream_send,
            commands::stream_close,
            commands::graphql_schema,
            commands::grpc_describe,
            commands::oauth_authorize,
            commands::oauth_status,
            commands::session_get,
            commands::session_clear,
            commands::history_list,
            commands::history_request,
            commands::history_delete,
            commands::run_preview,
            commands::data_file,
            commands::run_start,
            commands::runs_list,
            commands::run_get,
            commands::run_export,
            commands::mock_save,
            commands::mock_delete,
            commands::mock_routes,
            commands::mock_start,
            commands::mock_stop,
            commands::mocks_running,
            commands::import_read,
            commands::import_apply,
            commands::curl_parse,
            commands::export_bundle,
            commands::export_openapi,
            commands::codegen_make,
            commands::text_save,
            commands::spec_read,
            commands::spec_from_collection,
            commands::spec_delete,
            commands::spec_generate,
            commands::monitors_list,
            commands::monitor_save,
            commands::monitor_delete,
        ])
        .setup(move |handle| {
            let dir = match data_dir {
                Some(d) => d,
                None => handle.path().app_data_dir()?,
            };
            std::fs::create_dir_all(&dir)?;
            logging::init(&dir.join("logs"), "info");
            log::info!("BakuAPI {} started on {}", env!("CARGO_PKG_VERSION"), std::env::consts::OS);
            let db = db::Db::open(&dir.join("bakuapi.sqlite"))?;
            let app = App::new(db, store, dir, Arc::new(Window(handle.handle().clone())))?;
            handle.manage(app.clone());
            tauri::async_runtime::spawn(app.watch());
            Ok(())
        })
}

pub fn run() {
    let builder = tauri::Builder::default().plugin(tauri_plugin_single_instance::init(|app, _, _| {
        // Two copies would work on the same files and database.
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.unminimize();
            let _ = w.set_focus();
        }
    }));
    let store = Arc::new(bakuapi_core::secrets::keychain::Keychain::open());
    let app = match configure(builder, store, None).build(tauri::generate_context!()) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("BakuAPI could not start: {e}");
            std::process::exit(1);
        }
    };
    app.run(|handle, event| {
        if let RunEvent::Exit = event
            && let Some(app) = handle.try_state::<Arc<App>>()
        {
            // Ends requests, streams and monitors, then gives connections a moment to close.
            app.shutdown.cancel();
            let app = app.inner().clone();
            tauri::async_runtime::block_on(async move {
                app.mocks.lock().await.clear();
                tokio::time::sleep(Duration::from_millis(100)).await;
            });
            log::info!("BakuAPI stopped");
        }
    });
}
