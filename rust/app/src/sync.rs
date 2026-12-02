//! `ipcRenderer.sendSync` over a custom protocol (ADR-008): the bridge issues a
//! synchronous XHR to `ereboard-sync://localhost/<channel>` and gets JSON back.

use tauri::http::{Request, Response, StatusCode};
use tauri::{Runtime, UriSchemeContext};

pub const SCHEME: &str = "ereboard-sync";

pub fn handle<R: Runtime>(
    ctx: UriSchemeContext<'_, R>,
    req: Request<Vec<u8>>,
) -> Response<Vec<u8>> {
    let label = ctx.webview_label().to_string();
    let channel = req.uri().path().trim_start_matches('/').to_string();
    let channel = percent_decode(&channel);
    let value = crate::main_process::handle_sync(ctx.app_handle(), &label, &channel);
    let body = serde_json::to_vec(&value).unwrap_or_else(|_| b"null".to_vec());
    Response::builder()
        .status(StatusCode::OK)
        .header("Content-Type", "application/json")
        .header("Access-Control-Allow-Origin", "*")
        .body(body)
        .unwrap_or_else(|_| Response::new(b"null".to_vec()))
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Some(b) = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
