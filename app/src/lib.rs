//! The reader as an app, for the desktop and Android. The window shows `web/`, and its requests are
//! answered here in the same process, so no port is open to anything else on the device.

mod settings;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use pinax_api::{Api, ApiResponse, Reply};
use serde_json::Value;
use settings::Settings;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use tauri::ipc::Response;
use tauri::{Manager, State, WebviewWindowBuilder};

struct Reader {
    settings: PathBuf,
    data_dir: PathBuf,
    /// Opened by the first request, so that whatever is wrong with it can be shown in the window.
    api: Mutex<Option<Api>>,
}

impl Reader {
    fn open(&self) -> Result<Api, String> {
        let settings = Settings::read(&self.settings)?;
        let store = settings.store(&self.data_dir)?;
        Api::open(store, settings.host).map_err(|err| err.to_string())
    }

    fn answer(&self, method: &str, target: &str, body: &[u8]) -> Result<Reply, String> {
        let mut api = self.api.lock().unwrap_or_else(PoisonError::into_inner);
        let api = match &mut *api {
            Some(api) => api,
            closed => closed.insert(self.open()?),
        };
        Ok(api.answer(method, target, body))
    }
}

/// Answers what `pinax serve` answers over HTTP, and refuses with the same JSON. A picture comes as
/// a `data:` address, which the page can show as it is. The body is in base64, since Android passes on only text: bytes would come as a list of numbers, which for a
/// book takes more memory than a phone may have.
#[tauri::command]
async fn answer(
    method: String,
    target: String,
    body: String,
    reader: State<'_, Reader>,
) -> Result<Response, Value> {
    let refuse = |problem: String| serde_json::json!({ "error": problem });
    let body = BASE64_STANDARD.decode(body).map_err(|err| refuse(err.to_string()))?;
    let reply = reader.answer(&method, &target, &body);
    let ApiResponse { status, body, content_type } = match reply.map_err(refuse)? {
        Reply::Ready(answer) => answer,
        Reply::LookUp(question) => {
            let finished = tauri::async_runtime::spawn_blocking(|| question.finish()).await;
            finished.map_err(|err| refuse(err.to_string()))?
        }
    };
    if status >= 400 {
        return Err(serde_json::from_slice(&body).unwrap_or_else(|err| refuse(err.to_string())));
    }
    if content_type.starts_with("image/") {
        let address = format!("data:{content_type};base64,{}", BASE64_STANDARD.encode(body));
        return Ok(Response::new(Value::from(address).to_string()));
    }
    let json = String::from_utf8(body).map_err(|err| refuse(err.to_string()))?;
    Ok(Response::new(json))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init()) // Links to other sites open in the browser.
        .invoke_handler(tauri::generate_handler![answer])
        .setup(|app| {
            app.manage(Reader {
                settings: app.path().app_config_dir()?.join("settings.json"),
                data_dir: app.path().app_data_dir()?,
                api: Mutex::default(),
            });
            // The page asks for the library at once, so its window waits for the reader.
            for window in &app.config().app.windows {
                WebviewWindowBuilder::from_config(app.handle(), window)?.build()?;
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("the app could not start");
}
