use image::RgbaImage;

#[allow(dead_code)]
pub const MAX_LONG_SCREENSHOT_HEIGHT: u32 = 16_384;

/// Stitch `next` vertically below `accumulated` when the user scrolls down.
/// Uses a two-stage coarse-to-fine interior anchor strip match (avoiding sticky headers)
/// and raw row-slice copying for minimal latency.
#[allow(dead_code)]
pub fn stitch_vertical(accumulated: &RgbaImage, next: &RgbaImage) -> Option<RgbaImage> {
    if accumulated.width() != next.width() || accumulated.width() == 0 {
        return None;
    }
    let width = accumulated.width();
    let top_h = accumulated.height();
    let bot_h = next.height();
    if top_h < bot_h || bot_h < 48 {
        return None;
    }

    let sample_step_x = (width / 64).max(1) as usize;
    let row_bytes = (width as usize) * 4;
    let acc_raw = accumulated.as_raw();
    let next_raw = next.as_raw();
    let base_y = (top_h - bot_h) as usize;

    // 1. Fast identical-frame check directly on raw RGBA slices.
    {
        let mut diff = 0u64;
        let mut count = 0u64;
        let step_y = (bot_h / 24).max(1) as usize;
        let mut y = 0usize;
        while y < bot_h as usize {
            let row1 = &acc_raw[(base_y + y) * row_bytes..(base_y + y + 1) * row_bytes];
            let row2 = &next_raw[y * row_bytes..(y + 1) * row_bytes];
            let mut x = 0usize;
            while x < width as usize {
                let idx = x * 4;
                diff += (row1[idx].abs_diff(row2[idx]) as u64)
                    + (row1[idx + 1].abs_diff(row2[idx + 1]) as u64)
                    + (row1[idx + 2].abs_diff(row2[idx + 2]) as u64);
                count += 3;
                x += sample_step_x;
            }
            y += step_y;
        }
        if diff / count.max(1) <= 2 {
            return None;
        }
    }

    // 2. Two-stage coarse-to-fine interior anchor strip match.
    let anchor_y = (bot_h / 5).min(48) as usize;
    let band_h = 32usize.min((bot_h / 3) as usize);
    let min_delta = 8usize;
    let max_delta = (bot_h as usize).saturating_sub(anchor_y + band_h);
    if max_delta < min_delta {
        return None;
    }

    let score_delta = |delta: usize, dy_step: usize| -> u64 {
        let mut sad = 0u64;
        let mut samples = 0u64;
        let mut dy = 0usize;
        while dy < band_h {
            let y1 = base_y + anchor_y + delta + dy;
            let y2 = anchor_y + dy;
            let row1 = &acc_raw[y1 * row_bytes..(y1 + 1) * row_bytes];
            let row2 = &next_raw[y2 * row_bytes..(y2 + 1) * row_bytes];
            let mut x = 0usize;
            while x < width as usize {
                let idx = x * 4;
                sad += (row1[idx].abs_diff(row2[idx]) as u64)
                    + (row1[idx + 1].abs_diff(row2[idx + 1]) as u64)
                    + (row1[idx + 2].abs_diff(row2[idx + 2]) as u64);
                samples += 3;
                x += sample_step_x;
            }
            dy += dy_step;
        }
        sad / samples.max(1)
    };

    // Stage 1: Coarse sweep (step 4 vertically, step 2 inside band) keeping top 3 candidates.
    let coarse_step = 4usize;
    let mut top_candidates: [(usize, u64); 3] = [(0, u64::MAX); 3];
    let mut delta = min_delta;
    while delta <= max_delta {
        let avg = score_delta(delta, 2);
        if avg < top_candidates[2].1 {
            top_candidates[2] = (delta, avg);
            top_candidates.sort_by_key(|&(_, score)| score);
        }
        delta += coarse_step;
    }

    // Stage 2: Fine 1px refinement around top coarse candidates.
    let mut best_delta = 0usize;
    let mut best_score = u64::MAX;
    for &(center, score) in &top_candidates {
        if score == u64::MAX {
            continue;
        }
        let lo = center.saturating_sub(coarse_step).max(min_delta);
        let hi = (center + coarse_step).min(max_delta);
        for d in lo..=hi {
            let avg = score_delta(d, 1);
            if avg < best_score {
                best_score = avg;
                best_delta = d;
            }
        }
    }

    if best_delta < min_delta || best_score > 22 {
        return None;
    }

    let best_delta_u32 = best_delta as u32;
    let final_h = (top_h + best_delta_u32).min(MAX_LONG_SCREENSHOT_HEIGHT);
    let copy_h = final_h.saturating_sub(top_h) as usize;
    if copy_h == 0 {
        return None;
    }

    // 3. Fast bulk slice copy into combined RGBA buffer.
    let mut combined_raw = vec![0u8; (final_h as usize) * row_bytes];
    let acc_bytes = (top_h as usize) * row_bytes;
    combined_raw[..acc_bytes].copy_from_slice(acc_raw);
    let src_start_y = (bot_h - best_delta_u32) as usize;
    let src_offset = src_start_y * row_bytes;
    let append_bytes = copy_h * row_bytes;
    combined_raw[acc_bytes..acc_bytes + append_bytes]
        .copy_from_slice(&next_raw[src_offset..src_offset + append_bytes]);

    RgbaImage::from_raw(width, final_h, combined_raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn stitches_overlapping_scroll_frames_and_ignores_identical_frames() {
        let width = 80;
        let total = 220;
        let mut full = RgbaImage::new(width, total);
        for y in 0..total {
            for x in 0..width {
                let r = ((y * 7 + x * 3) % 256) as u8;
                let g = ((y * 13 + x) % 256) as u8;
                let b = ((y * 5 + x * 11) % 256) as u8;
                full.put_pixel(x, y, Rgba([r, g, b, 255]));
            }
        }
        let frame1 = image::imageops::crop_imm(&full, 0, 0, width, 120).to_image();
        assert!(stitch_vertical(&frame1, &frame1).is_none());

        let frame2 = image::imageops::crop_imm(&full, 0, 40, width, 120).to_image();
        let stitched = stitch_vertical(&frame1, &frame2).expect("should stitch overlapping frames");
        assert_eq!(stitched.height(), 160);
        assert_eq!(stitched.get_pixel(10, 150), full.get_pixel(10, 150));
    }
}
