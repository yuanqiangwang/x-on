//! Pure window layout geometry in DIP coordinates plus DPI scaling helpers.
//!
//! Single source of truth for the window size, row geometry, icon slot and hit
//! regions shared by `main.rs` (hit-testing / resizing) and `render.rs` (drawing).

pub const WIN_W: f32 = 640.0;
pub const CHROME_H: f32 = 94.0;
pub const ROW_H: f32 = 38.0;
pub const GAP: f32 = 8.0;
pub const INPUT_X: f32 = 40.0;
pub const INPUT_RIGHT: f32 = WIN_W - 16.0;
pub const LIST_TOP: f32 = 61.0;

/// Bottom edge (DIP) of the input hit region; clicks/moves above it edit text.
pub const INPUT_HIT_BOTTOM: f32 = 56.0;
/// DWM rounded-corner radius (`DWMWCP_ROUND`) in DIP; hairline/highlight follow it.
pub const WINDOW_CORNER_RADIUS_DIP: f32 = 8.0;
/// Icon slot edge in DIP; physical pixel size follows `icon_px`.
pub const ICON_SLOT_DIP: f32 = 24.0;
pub const ICON_MIN_PX: u32 = 16;

/// Row highlight rectangle geometry in DIP.
pub const ROW_PAD_X: f32 = 18.0;
pub const ROW_VISUAL_H: f32 = 36.0;

pub fn scale(dpi: f32) -> f32 {
    dpi / 96.0
}

pub fn px(v_dip: f32, scale: f32) -> i32 {
    (v_dip * scale).round() as i32
}

pub fn logical_height(show_list: bool, visible_rows: usize) -> f32 {
    CHROME_H
        + if show_list {
            GAP + visible_rows.max(1) as f32 * ROW_H
        } else {
            0.0
        }
}

/// Window client size in physical pixels for a given DPI and logical height.
pub fn window_px(dpi: f32, logical_h: f32) -> (i32, i32) {
    let s = scale(dpi);
    (px(WIN_W, s), px(logical_h, s))
}

/// Required physical pixel size of extracted icon bitmaps (never below 16 px).
pub fn icon_px(dpi: f32) -> u32 {
    (ICON_SLOT_DIP * scale(dpi)).round().max(ICON_MIN_PX as f32) as u32
}

/// Whether a DIP y coordinate is inside the input hit region.
pub fn input_hit(y_dip: f32) -> bool {
    y_dip < INPUT_HIT_BOTTOM
}

/// Row index under a DIP y coordinate, ignoring list bounds (callers clamp).
pub fn row_index_at(y_dip: f32) -> Option<usize> {
    if y_dip < LIST_TOP {
        return None;
    }
    Some(((y_dip - LIST_TOP) / ROW_H).floor().max(0.0) as usize)
}

/// Highlight rectangle of row `i` in physical pixels: (left, top, right, bottom).
pub fn row_rect(i: usize, dpi: f32) -> (i32, i32, i32, i32) {
    let s = scale(dpi);
    let y = LIST_TOP + i as f32 * ROW_H;
    (
        px(ROW_PAD_X, s),
        px(y, s),
        px(WIN_W - ROW_PAD_X, s),
        px(y + ROW_VISUAL_H, s),
    )
}

/// Baseline-top DIP y of the footer hint row.
pub fn footer_text_y(show_list: bool, rows_count: usize) -> f32 {
    if show_list {
        78.0 + (rows_count.max(1) as f32) * ROW_H
    } else {
        70.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logical_height_flattens_to_chrome_and_grows_by_rows() {
        assert_eq!(logical_height(false, 0), 94.0);
        assert_eq!(logical_height(false, 5), 94.0);
        assert_eq!(logical_height(true, 0), 140.0); // one minimum row
        assert_eq!(logical_height(true, 3), 216.0);
        assert_eq!(logical_height(true, 6), 330.0);
    }

    #[test]
    fn icon_px_tracks_dpi_with_floor() {
        assert_eq!(icon_px(96.0), 24);
        assert_eq!(icon_px(120.0), 30);
        assert_eq!(icon_px(144.0), 36);
        assert_eq!(icon_px(192.0), 48);
        assert_eq!(icon_px(48.0), 16);
        assert_eq!(icon_px(72.0), 18);
    }

    #[test]
    fn window_px_matches_dpi_scaling() {
        assert_eq!(window_px(96.0, CHROME_H), (640, 94));
        assert_eq!(window_px(120.0, CHROME_H), (800, 118));
        assert_eq!(window_px(144.0, CHROME_H), (960, 141));
        assert_eq!(window_px(192.0, CHROME_H), (1280, 188));

        let lh = logical_height(true, 6);
        assert_eq!(window_px(96.0, lh), (640, 330));
        assert_eq!(window_px(120.0, lh), (800, 413));
        assert_eq!(window_px(144.0, lh), (960, 495));
        assert_eq!(window_px(192.0, lh), (1280, 660));
    }

    #[test]
    fn window_corner_radius_scales_with_dpi() {
        assert_eq!(px(WINDOW_CORNER_RADIUS_DIP, scale(96.0)), 8);
        assert_eq!(px(WINDOW_CORNER_RADIUS_DIP, scale(144.0)), 12);
        assert_eq!(px(WINDOW_CORNER_RADIUS_DIP, scale(192.0)), 16);
    }

    #[test]
    fn input_hit_region_ends_before_list() {
        assert!(input_hit(0.0));
        assert!(input_hit(55.9));
        assert!(!input_hit(56.0));
        assert!(!input_hit(LIST_TOP));
        assert!(!input_hit(100.0));
    }

    #[test]
    fn row_index_at_maps_list_rows() {
        assert_eq!(row_index_at(0.0), None);
        assert_eq!(row_index_at(60.99), None);
        assert_eq!(row_index_at(LIST_TOP), Some(0));
        assert_eq!(row_index_at(LIST_TOP + ROW_H - 0.01), Some(0));
        assert_eq!(row_index_at(LIST_TOP + ROW_H), Some(1));
        assert_eq!(row_index_at(LIST_TOP + 3.5 * ROW_H), Some(3));
    }

    #[test]
    fn row_rect_scales_each_edge_independently() {
        assert_eq!(row_rect(0, 96.0), (18, 61, 622, 97));
        assert_eq!(row_rect(2, 96.0), (18, 137, 622, 173));
        assert_eq!(row_rect(0, 120.0), (23, 76, 778, 121));
        assert_eq!(row_rect(1, 144.0), (27, 149, 933, 203));
        assert_eq!(row_rect(5, 192.0), (36, 502, 1244, 574));
    }

    #[test]
    fn footer_text_y_follows_list_height() {
        assert_eq!(footer_text_y(false, 0), 70.0);
        assert_eq!(footer_text_y(true, 0), 116.0);
        assert_eq!(footer_text_y(true, 5), 268.0);
    }
}
