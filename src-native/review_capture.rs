//! Ignored review-only harness: renders one deterministic scene (query + 5 rows + selected
//! row) into premultiplied ULW frames for the finish screenshot matrix. Never runs in
//! normal `cargo test` or release builds. Post-processing into annotated PNGs is done by
//! Python/Pillow (see `target/review_visual/`).

use std::collections::HashMap;

use serde_json::json;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, SetWindowPos, WS_EX_LAYERED, WS_POPUP, SWP_NOZORDER,
};

use crate::edit::EditBuffer;
use crate::render::{edge_thickness_px, PresentParams, Renderer};
use xon_core::finish::{FinishTier, FinishTokens};
use xon_core::layout::{logical_height, px, window_px, WINDOW_CORNER_RADIUS_DIP, WIN_W};
use xon_core::theme::{resolved_colors, ThemeAppearance, ThemeColors, ThemeMode};
use xon_core::view::{AvatarSpec, FooterView, ViewAction, ViewRow};

const REVIEW_OPACITY: f32 = 0.95;

fn scene_rows() -> Vec<ViewRow> {
    let items = [
        ("微信", "WeChat · 社交通讯", "微"),
        ("企业微信", "WeCom · 企业办公", "企"),
        ("微信小程序开发者工具", "WeChat DevTools", "开"),
        ("微信输入法", "WeType · 输入法", "输"),
        ("微信读书", "WeRead · 阅读", "读"),
    ];
    items
        .iter()
        .enumerate()
        .map(|(i, (name, sub, ch))| ViewRow {
            idx: i,
            name: name.to_string(),
            sub: Some(sub.to_string()),
            sub_current: false,
            selected: i == 0,
            hover: false,
            avatar: Some(AvatarSpec::Letter(ch.to_string())),
            is_note: false,
            action: ViewAction::None,
        })
        .collect()
}

struct Job {
    stem: String,
    tier: FinishTier,
    theme: ThemeMode,
    acrylic: bool,
    bg: &'static str, // "solid" | "wallpaper"
}

#[test]
#[ignore]
fn review_visual_matrix() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let out_dir = root.join("target").join("review_visual");
    let raw_dir = out_dir.join("raw");
    std::fs::create_dir_all(&raw_dir).unwrap();

    let dpi = 96.0f32;
    let logical_h = logical_height(true, 5);
    let (pw, ph) = window_px(dpi, logical_h);
    unsafe {
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED,
            windows::core::w!("STATIC"),
            windows::core::w!("xon_review_capture"),
            WS_POPUP,
            0,
            0,
            pw,
            ph,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let _ = SetWindowPos(hwnd, None, 0, 0, pw, ph, SWP_NOZORDER);

        let mut jobs = Vec::new();
        // 1. Baseline (all finish layers off), dark + opaque.
        jobs.push(Job {
            stem: "00_baseline_dark_opaque".into(),
            tier: FinishTier::Off,
            theme: ThemeMode::Dark,
            acrylic: false,
            bg: "solid",
        });
        // 2. 3 tiers x dark/light x opaque/acrylic (acrylic over solid background here).
        for tier in [FinishTier::Conservative, FinishTier::Balanced, FinishTier::Strong] {
            for theme in [ThemeMode::Dark, ThemeMode::Light] {
                for acrylic in [false, true] {
                    let mat = if acrylic { "acrylic" } else { "opaque" };
                    jobs.push(Job {
                        stem: format!("{}_{}_{}", tier.as_str(), theme.as_str(), mat),
                        tier,
                        theme,
                        acrylic,
                        bg: "solid",
                    });
                }
            }
        }
        // 3. Acrylic groups over a busy wallpaper (solid-background acrylic already above).
        for tier in [FinishTier::Conservative, FinishTier::Balanced, FinishTier::Strong] {
            for theme in [ThemeMode::Dark, ThemeMode::Light] {
                jobs.push(Job {
                    stem: format!("{}_{}_acrylic_wallpaper", tier.as_str(), theme.as_str()),
                    tier,
                    theme,
                    acrylic: true,
                    bg: "wallpaper",
                });
            }
        }

        let mut manifest_jobs = Vec::new();
        let mut edit = EditBuffer::new();
        edit.insert_str("weixin");
        let footer = FooterView {
            show_list: true,
            has_valid_selection: true,
            ..Default::default()
        };
        let rows = scene_rows();

        for job in &jobs {
            let app = ThemeAppearance { theme: job.theme, colors: ThemeColors::new() };
            let colors = resolved_colors(&app);
            let dark = job.theme == ThemeMode::Dark;
            let mut r = Renderer::new(hwnd, dpi, "Microsoft YaHei", colors).unwrap();
            r.set_material_mode(job.acrylic, dark);
            r.set_acrylic_opacity(None, Some(REVIEW_OPACITY));
            let tokens: FinishTokens = xon_core::finish::resolve_finish(&app, job.tier);
            r.set_finish(tokens);
            let pp = PresentParams { window_alpha: 255, dst_pos: None };
            r.render(hwnd, &edit, &rows, true, &footer, &HashMap::new(), None, &|_| 255, pp).unwrap();
            let frame = r.ulw_frame().to_vec();

            // Convert premultiplied 0xAARRGGBB -> R,G,B,A byte order for Python.
            let mut rgba = Vec::with_capacity(frame.len() * 4);
            for &p in &frame {
                rgba.push(((p >> 16) & 0xff) as u8);
                rgba.push(((p >> 8) & 0xff) as u8);
                rgba.push((p & 0xff) as u8);
                rgba.push(((p >> 24) & 0xff) as u8);
            }
            let raw_rel = format!("raw/{}.raw", job.stem);
            std::fs::write(out_dir.join(&raw_rel), &rgba).unwrap();
            r.release_buffer();

            let hl = tokens.highlight(job.acrylic);
            let hair = tokens.hairline(job.acrylic);
            let noise = tokens.noise_dark(job.acrylic);
            manifest_jobs.push(json!({
                "file": job.stem,
                "tier": job.tier.as_str(),
                "tier_label": match job.tier {
                    FinishTier::Off => "现状基线",
                    FinishTier::Conservative => "保守",
                    FinishTier::Balanced => "适中",
                    FinishTier::Strong => "明显",
                },
                "theme": job.theme.as_str(),
                "theme_label": if dark { "深色" } else { "浅色" },
                "material": if job.acrylic { "acrylic" } else { "opaque" },
                "material_label": if job.acrylic { format!("微透 {:.0}%", REVIEW_OPACITY * 100.0) } else { "不透明".into() },
                "bg": job.bg,
                "bg_label": if job.bg == "wallpaper" { "繁杂壁纸" } else { "纯色背景" },
                "width": pw,
                "height": ph,
                "dpi": dpi,
                "radius_px": px(WINDOW_CORNER_RADIUS_DIP, dpi / 96.0),
                "thickness_px": edge_thickness_px(dpi),
                "raw": raw_rel,
                "hairline_alpha": hair[3],
                "highlight_alpha": hl[3],
                "noise_alpha": noise[3],
                "highlight_fade": tokens.highlight_fade_ratio,
            }));
        }
        let _ = DestroyWindow(hwnd);

        let manifest = json!({
            "scene": "query='weixin' + 5 rows + row 1 selected",
            "window_logical_w": WIN_W,
            "window_logical_h": logical_h,
            "acrylic_opacity": REVIEW_OPACITY,
            "jobs": manifest_jobs,
        });
        std::fs::write(out_dir.join("manifest.json"), serde_json::to_string_pretty(&manifest).unwrap()).unwrap();
        eprintln!("review capture wrote {} raw frames to {}", jobs.len(), out_dir.display());
    }
}
