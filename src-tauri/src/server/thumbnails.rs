use std::path::PathBuf;

use tauri::http::{Request, Response, StatusCode};
use tauri::{Manager, UriSchemeContext};

use crate::AppState;

pub const SCHEME: &str = "thumb";

// URI forms, size in {256,512,1024}. The frontend builds them with
// `convertFileSrc`, which percent-encodes the slash:
//   macOS, Linux: thumb://localhost/<hash>%2F<size>.jpg
//   Windows:      http://thumb.localhost/<hash>%2F<size>.jpg (WebView2 has no custom schemes)
// The plain thumb://<hash>/<size>.jpg form is accepted too.
pub fn handler<R: tauri::Runtime>(
    ctx: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
) -> Response<Vec<u8>> {
    let state = match ctx.app_handle().try_state::<AppState>() {
        Some(s) => s,
        None => return not_found(),
    };

    let uri = request.uri().to_string();
    let (hash, size) = match parse_uri(&uri) {
        Some(parts) => parts,
        None => return not_found(),
    };

    let path: PathBuf = state.store.thumb_path(&hash, size);
    match std::fs::read(&path) {
        Ok(bytes) => Response::builder()
            .status(StatusCode::OK)
            .header("Content-Type", "image/jpeg")
            .header("Cache-Control", "max-age=86400")
            .body(bytes)
            .unwrap_or_else(|_| not_found()),
        Err(_) => not_found(),
    }
}

fn parse_uri(uri: &str) -> Option<(String, u32)> {
    let (scheme, rest) = uri.split_once("://")?;
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let rest = rest.replace("%2F", "/").replace("%2f", "/");
    let mut parts: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
    match (scheme, parts.first().copied()) {
        ("thumb", Some("localhost")) => {
            parts.remove(0);
        }
        ("http" | "https", Some(host)) if host.starts_with("thumb.localhost") => {
            parts.remove(0);
        }
        ("thumb", _) => {}
        _ => return None,
    }
    let [hash, file] = parts.as_slice() else {
        return None;
    };
    // The hash names a folder in the store; anything but hex could leave it.
    if hash.is_empty() || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let size: u32 = file.strip_suffix(".jpg")?.parse().ok()?;
    if !matches!(size, 256 | 512 | 1024) {
        return None;
    }
    Some((hash.to_string(), size))
}

fn not_found() -> Response<Vec<u8>> {
    Response::builder()
        .status(StatusCode::NOT_FOUND)
        .body(Vec::new())
        .expect("builder")
}

#[cfg(test)]
mod tests {
    use super::parse_uri;

    fn parsed(uri: &str) -> Option<(String, u32)> {
        parse_uri(uri)
    }

    #[test]
    fn reads_the_macos_form_from_convert_file_src() {
        assert_eq!(
            parsed("thumb://localhost/abc123%2F256.jpg"),
            Some(("abc123".into(), 256))
        );
    }

    #[test]
    fn reads_the_windows_form_from_convert_file_src() {
        assert_eq!(
            parsed("http://thumb.localhost/abc123%2F1024.jpg"),
            Some(("abc123".into(), 1024))
        );
        assert_eq!(
            parsed("https://thumb.localhost/abc123%2F512.jpg"),
            Some(("abc123".into(), 512))
        );
    }

    #[test]
    fn reads_unencoded_and_host_style_forms() {
        assert_eq!(
            parsed("thumb://abc123/256.jpg"),
            Some(("abc123".into(), 256))
        );
        assert_eq!(
            parsed("thumb://localhost/abc123/256.jpg"),
            Some(("abc123".into(), 256))
        );
        assert_eq!(
            parsed("http://thumb.localhost/abc123/256.jpg?v=1"),
            Some(("abc123".into(), 256))
        );
    }

    #[test]
    fn refuses_other_hosts_sizes_and_shapes() {
        assert_eq!(parsed("http://evil.localhost/abc123%2F256.jpg"), None);
        assert_eq!(parsed("thumb://localhost/abc123%2F300.jpg"), None);
        assert_eq!(parsed("thumb://localhost/abc123%2F256.png"), None);
        assert_eq!(parsed("thumb://localhost/a/b/256.jpg"), None);
        assert_eq!(parsed("thumb://localhost/..%2F256.jpg"), None);
    }
}
