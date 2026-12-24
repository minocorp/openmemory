use std::fmt::Write;
use std::sync::LazyLock;

use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::response::IntoResponse;
use sha2::{Digest, Sha256};

const SCRIPT: &str = include_str!("app.js");

// The address changes with the content, so a browser may keep the file for good.
static ADDRESS: LazyLock<String> = LazyLock::new(|| {
    let mut version = String::new();
    for byte in Sha256::digest(SCRIPT.as_bytes()).iter().take(8) {
        write!(version, "{byte:02x}").ok();
    }
    format!("/app.js?v={version}")
});

pub(super) fn script_address() -> &'static str {
    &ADDRESS
}

pub(super) async fn script() -> impl IntoResponse {
    (
        [
            (CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        SCRIPT,
    )
}
