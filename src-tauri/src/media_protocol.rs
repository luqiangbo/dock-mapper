use crate::{
    app_state::AppState,
    core::db::Database,
    modules::clipboard::{store as clipboard_store, ClipboardRuntime},
};
use std::borrow::Cow;
use tauri::{
    http::{Request, Response, StatusCode},
    AppHandle, Manager, UriSchemeResponder,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MediaRoute {
    HistoryThumb(String),
    HistoryImage(String),
    ClipboardThumb(String),
}

fn is_valid_media_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && !id.contains('/')
        && !id.contains('\\')
        && !id.contains("..")
        && !id.contains('\0')
}

pub(crate) fn parse_media_route(raw_path: &str) -> Option<MediaRoute> {
    let trimmed = raw_path.trim_start_matches('/');
    if let Some(rest) = trimmed.strip_prefix("history-thumb/") {
        let id = rest.strip_suffix(".png").unwrap_or(rest);
        if is_valid_media_id(id) {
            return Some(MediaRoute::HistoryThumb(id.to_string()));
        }
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("history-image/") {
        let id = rest.strip_suffix(".png").unwrap_or(rest);
        if is_valid_media_id(id) {
            return Some(MediaRoute::HistoryImage(id.to_string()));
        }
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("clipboard-thumb/") {
        let id = rest.strip_suffix(".png").unwrap_or(rest);
        if is_valid_media_id(id) {
            return Some(MediaRoute::ClipboardThumb(id.to_string()));
        }
        return None;
    }
    None
}

fn empty_response(status: StatusCode) -> Response<Cow<'static, [u8]>> {
    Response::builder()
        .status(status)
        .header("Access-Control-Allow-Origin", "*")
        .body(Cow::Owned(Vec::new()))
        .unwrap()
}

fn detect_image_content_type(bytes: &[u8]) -> &'static str {
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else {
        "image/png"
    }
}

fn png_response(bytes: Vec<u8>) -> Response<Cow<'static, [u8]>> {
    let content_type = detect_image_content_type(&bytes);
    Response::builder()
        .status(StatusCode::OK)
        .header("Content-Type", content_type)
        .header("Cache-Control", "public, max-age=31536000, immutable")
        .header("Access-Control-Allow-Origin", "*")
        .body(Cow::Owned(bytes))
        .unwrap()
}

/// Serves history and clipboard thumbnails directly via `http://dockmapper-media.localhost/...`
/// on a background blocking worker so WebView2 can decode and cache images natively without
/// copying binary buffers through IPC -> ArrayBuffer -> Blob -> ObjectURL.
pub fn serve_media_uri(
    app: AppHandle,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let Some(route) = parse_media_route(request.uri().path()) else {
        responder.respond(empty_response(StatusCode::NOT_FOUND));
        return;
    };

    tauri::async_runtime::spawn_blocking(move || {
        let response = match route {
            MediaRoute::HistoryThumb(id) => {
                let Some(state) = app.try_state::<AppState>() else {
                    responder.respond(empty_response(StatusCode::SERVICE_UNAVAILABLE));
                    return;
                };
                match state.history.thumbnail(&id) {
                    Ok(bytes) => png_response(bytes),
                    Err(_) => empty_response(StatusCode::NOT_FOUND),
                }
            }
            MediaRoute::HistoryImage(id) => {
                let Some(state) = app.try_state::<AppState>() else {
                    responder.respond(empty_response(StatusCode::SERVICE_UNAVAILABLE));
                    return;
                };
                match state.history.image(&id) {
                    Ok(bytes) => png_response(bytes),
                    Err(_) => empty_response(StatusCode::NOT_FOUND),
                }
            }
            MediaRoute::ClipboardThumb(id) => {
                let (Some(db), Some(runtime)) = (
                    app.try_state::<Database>(),
                    app.try_state::<ClipboardRuntime>(),
                ) else {
                    responder.respond(empty_response(StatusCode::SERVICE_UNAVAILABLE));
                    return;
                };
                let Ok(media_dir) = runtime.media_dir() else {
                    responder.respond(empty_response(StatusCode::SERVICE_UNAVAILABLE));
                    return;
                };
                match clipboard_store::read_image_bytes(&db, &media_dir, &id, true) {
                    Ok(bytes) => png_response(bytes),
                    Err(_) => empty_response(StatusCode::NOT_FOUND),
                }
            }
        };
        responder.respond(response);
    });
}

#[cfg(test)]
mod tests {
    use super::{parse_media_route, MediaRoute};

    #[test]
    fn parses_history_and_clipboard_thumb_routes() {
        assert_eq!(
            parse_media_route("/history-thumb/shot-123.png"),
            Some(MediaRoute::HistoryThumb("shot-123".to_string()))
        );
        assert_eq!(
            parse_media_route("/history-image/shot-123.png"),
            Some(MediaRoute::HistoryImage("shot-123".to_string()))
        );
        assert_eq!(
            parse_media_route("/clipboard-thumb/clip_abc-1.png"),
            Some(MediaRoute::ClipboardThumb("clip_abc-1".to_string()))
        );
        assert_eq!(
            parse_media_route("history-thumb/no-ext"),
            Some(MediaRoute::HistoryThumb("no-ext".to_string()))
        );
    }

    #[test]
    fn rejects_invalid_or_traversal_media_routes() {
        assert_eq!(parse_media_route("/history-thumb/"), None);
        assert_eq!(parse_media_route("/history-thumb/../secret.png"), None);
        assert_eq!(parse_media_route("/clipboard-thumb/a/b.png"), None);
        assert_eq!(parse_media_route("/clipboard-thumb/a\\b.png"), None);
        assert_eq!(parse_media_route("/unknown/abc.png"), None);
    }
}
