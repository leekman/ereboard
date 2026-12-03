//! Port of `src/main/fetchText.ts`: the one place that fetches text over https.
//!
//! Public API: `get_text(url, timeout_ms) -> Result<String, String>` (default 12 s).
//! Blocking (reqwest blocking): call it from `tokio::task::spawn_blocking`, never from inside
//! an async task (reqwest's blocking client panics there).

use std::time::Duration;

pub const DEFAULT_TIMEOUT_MS: u64 = 12000;

/// Follows at most this many redirects (the original followed them without a limit).
const MAX_REDIRECTS: usize = 10;

fn protocol_error(url: &str) -> String {
    let scheme = url.split(':').next().unwrap_or("");
    format!("Protocol \"{scheme}:\" not supported. Expected \"https:\"")
}

/// GET `url` (https only, redirects included) and return the body as UTF-8 text.
/// Non-200 → `HTTP <status>`; a stall past `timeout_ms` → an error.
pub fn get_text(url: &str, timeout_ms: Option<u64>) -> Result<String, String> {
    if !url.starts_with("https:") {
        return Err(protocol_error(url));
    }
    let timeout = Duration::from_millis(timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS));
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.url().scheme() != "https" {
            let msg = protocol_error(attempt.url().as_str());
            attempt.error(msg)
        } else if attempt.previous().len() > MAX_REDIRECTS {
            attempt.error("too many redirects")
        } else {
            attempt.follow()
        }
    });
    let client = reqwest::blocking::Client::builder()
        .user_agent("ereboard")
        .redirect(policy)
        .timeout(timeout)
        .build()
        .map_err(|e| e.to_string())?;
    let res = client.get(url).send().map_err(|e| {
        if e.is_timeout() {
            "timed out".to_string()
        } else {
            e.to_string()
        }
    })?;
    let status = res.status().as_u16();
    if status != 200 {
        return Err(format!("HTTP {status}"));
    }
    let bytes = res.bytes().map_err(|e| {
        if e.is_timeout() {
            "timed out".to_string()
        } else {
            e.to_string()
        }
    })?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn https_only() {
        assert_eq!(
            get_text("http://example.com", None).unwrap_err(),
            "Protocol \"http:\" not supported. Expected \"https:\""
        );
    }

    #[test]
    fn unreachable_host_is_an_error() {
        // `.invalid` never resolves (RFC 2606): no network traffic leaves the machine.
        assert!(get_text("https://ereboard.invalid/x", Some(2000)).is_err());
    }
}
