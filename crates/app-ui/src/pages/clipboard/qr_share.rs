use super::*;
use gpui_kit::gpui::{Bounds, canvas, fill, point, size};
use qrcodegen::{QrCode, QrCodeEcc, QrSegment};

const TOO_LONG: &str = "内容超出单张二维码容量，请复制较短的文本后再分享。";

fn encode(text: &str) -> Result<QrCode, &'static str> {
    if text.is_empty() {
        return Err("没有可分享的文字");
    }
    // Version 40-L holds at most 7089 numeric digits. Avoid allocating segments
    // for arbitrarily large clipboard records.
    if text.len() > 7089 {
        return Err(TOO_LONG);
    }
    let mut segments = QrSegment::make_segments(text);
    if !text.is_ascii() {
        segments.insert(0, QrSegment::make_eci(26)); // UTF-8
    }
    if let Ok(code) = QrCode::encode_segments(&segments, QrCodeEcc::Low) {
        return Ok(code);
    }
    // Long digit runs can still fit alongside ordinary text in separate modes.
    let mut mixed = compact_segments(text);
    if !text.is_ascii() {
        mixed.insert(0, QrSegment::make_eci(26));
        if let Ok(code) = QrCode::encode_segments(&mixed, QrCodeEcc::Low) {
            return Ok(code);
        }
        // At the capacity boundary retain every UTF-8 byte, without the optional ECI.
        mixed.remove(0);
    }
    QrCode::encode_segments(&mixed, QrCodeEcc::Low).map_err(|_| TOO_LONG)
}

// Find the shortest encoding for version 40. In sixths of a bit, each digit
// costs 20, each QR alphanumeric character 33 and each byte 48. Round up only
// when closing a segment. The count fields use 14, 13 and 16 bits respectively.
fn compact_segments(text: &str) -> Vec<QrSegment> {
    let mut best = vec![(0usize, 0usize, 0usize); text.len() + 1];
    let mut active = [(usize::MAX, 0usize); 3];
    for (i, ch) in text.char_indices() {
        let end = i + ch.len_utf8();
        let mut choice = (usize::MAX, 0, 0);
        let costs = [
            (ch.is_ascii_digit(), 18, 20),
            (QrSegment::is_alphanumeric(&text[i..end]), 17, 33),
            (true, 20, 48 * ch.len_utf8()),
        ];
        for (mode, (allowed, header, cost)) in costs.into_iter().enumerate() {
            if !allowed {
                active[mode].0 = usize::MAX;
                continue;
            }
            let (bits, start) = active[mode].min(((best[i].0 + header) * 6, i));
            active[mode] = (bits + cost, start);
            choice = choice.min(((bits + cost).div_ceil(6), start, mode));
        }
        best[end] = choice;
    }
    let mut result = Vec::new();
    let mut end = text.len();
    while end > 0 {
        let (_, start, mode) = best[end];
        let part = &text[start..end];
        result.push(match mode {
            0 => QrSegment::make_numeric(part),
            1 => QrSegment::make_alphanumeric(part),
            _ => QrSegment::make_bytes(part.as_bytes()),
        });
        end = start;
    }
    result.reverse();
    result
}

struct ShareView {
    result: Option<Result<Arc<QrCode>, &'static str>>,
}

impl Render for ShareView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = v_flex().w_full().items_center().gap_3();
        match &self.result {
            None => body.child("正在生成二维码…"),
            Some(Err(message)) => body.child(*message),
            Some(Ok(code)) => {
                let code = Arc::clone(code);
                let viewport = window.viewport_size();
                let side = (f32::from(viewport.width) - 72.0)
                    .min(f32::from(viewport.height) - 164.0)
                    .clamp(185.0, 380.0);
                body.child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            // Integer device pixels and a four-module white quiet zone on all sides.
                            let scale = window.scale_factor();
                            let n = code.size();
                            let width = f32::from(bounds.size.width) * scale;
                            let pitch = (width / (n + 8) as f32).floor().max(1.0);
                            let pad = (width - pitch * n as f32) / 2.0;
                            let x0 = (f32::from(bounds.origin.x) * scale + pad).round();
                            let y0 = (f32::from(bounds.origin.y) * scale + pad).round();
                            window.paint_quad(fill(bounds, rgb(0xffffff)));
                            for y in 0..n {
                                let mut x = 0;
                                while x < n {
                                    if !code.get_module(x, y) {
                                        x += 1;
                                        continue;
                                    }
                                    let start = x;
                                    while x < n && code.get_module(x, y) {
                                        x += 1;
                                    }
                                    let rect = Bounds::new(
                                        point(
                                            px((x0 + start as f32 * pitch) / scale),
                                            px((y0 + y as f32 * pitch) / scale),
                                        ),
                                        size(
                                            px((x - start) as f32 * pitch / scale),
                                            px(pitch / scale),
                                        ),
                                    );
                                    window.paint_quad(fill(rect, rgb(0)));
                                }
                            }
                        },
                    )
                    .w(px(side))
                    .h(px(side))
                    .flex_shrink_0(),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("用手机扫码读取原文 · 仅在本机生成"),
                )
            }
        }
    }
}

impl ClipboardPage {
    pub(super) fn share_qr(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.iter().find(|item| item.id == id) else {
            window.push_notification(Notification::error("记录已失效，请刷新后重试"), cx);
            return;
        };
        if classify_clipboard_card(item) == ClipboardCardKind::Image {
            return;
        }
        let content = item.content.clone();
        let view = cx.new(|cx: &mut Context<ShareView>| {
            cx.spawn(async move |view, cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move { encode(&content).map(Arc::new) })
                    .await;
                if let Err(error) = view.update(cx, |view, cx| {
                    view.result = Some(result);
                    cx.notify();
                }) {
                    tracing::debug!(?error, "二维码窗口已关闭");
                }
            })
            .detach();
            ShareView { result: None }
        });
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title("二维码分享")
                .width(px(432.0))
                .centered()
                .overlay_closable(true)
                .keyboard(true)
                .child(view.clone())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_preserves_original_text() {
        for text in [
            "  中文 😃\n第二行  ",
            "https://example.org/?q=123&n=1",
            "fn main() {}\r\n",
            "#AABBCC",
            "   ",
        ] {
            let code = encode(text).unwrap();
            let side = (code.size() as u32 + 8) * 5;
            let pixels = image::GrayImage::from_fn(side, side, |x, y| {
                let dark = code.get_module((x / 5) as i32 - 4, (y / 5) as i32 - 4);
                image::Luma([if dark { 0 } else { 255 }])
            });
            let mut image = rqrr::PreparedImage::prepare(pixels);
            let grids = image.detect_grids();
            assert_eq!(grids[0].decode().unwrap().1, text);
        }
    }

    #[test]
    fn capacity_depends_on_encoding_mode() {
        assert!(encode("").is_err());
        assert!(encode(&"a".repeat(2953)).is_ok());
        assert!(encode(&"a".repeat(2954)).is_err());
        assert!(encode(&"9".repeat(7089)).is_ok());
        assert!(encode(&format!("中文{}", "1".repeat(6000))).is_ok());
        assert!(encode(&"9".repeat(7090)).is_err());
    }
}
