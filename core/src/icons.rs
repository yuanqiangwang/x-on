//! Native icon extraction (Windows) — port of `src-tauri/src/icons.rs` plus high-DPI extraction.

use std::os::windows::ffi::OsStrExt;

use base64::Engine as _;
use windows::Win32::UI::WindowsAndMessaging::HICON;

/// 32px PNG data URI for a launch path (`store:` handled via AppsFolder PIDL).
pub fn icon_data_uri(path: &str) -> Result<Option<String>, String> {
    if crate::store::is_store_launch_path(path) {
        let Some(hicon) = crate::store::hicon_for_aumid(crate::store::strip_launch_prefix(path)) else {
            return Ok(None);
        };
        return icon_data_uri_from_hicon(hicon);
    }

    let wide: Vec<u16> = std::ffi::OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
        use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_FLAGS};
        let mut info: SHFILEINFOW = std::mem::zeroed();
        let ok = SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info as *mut SHFILEINFOW),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_FLAGS(0x110), // SHGFI_ICON | SHGFI_LARGEICON
        );
        if ok == 0 || info.hIcon.0.is_null() {
            return Ok(None);
        }
        icon_data_uri_from_hicon(info.hIcon)
    }
}

/// High-DPI crisp icon extraction: returns top-down straight RGBA pixels at exact `target_px`
/// physical pixels so the renderer can draw 1:1 without GDI `AlphaBlend` stretch blur.
/// Uses `IShellItemImageFactory::GetImage` (`SIIGBF_ICONONLY`, no shortcut arrow overlay or white
/// backing square) and falls back to `SHDefExtractIconW`/`SHGetFileInfoW` drawn into exact-size DIB.
pub fn extract_icon_rgba(path: &str, target_px: u32) -> Option<(Vec<u8>, u32, u32)> {
    let target_px = target_px.max(16);
    let _com = crate::store::ComGuard::apartment();
    unsafe {
        if crate::store::is_store_launch_path(path) {
            let hicon = crate::store::hicon_for_aumid(crate::store::strip_launch_prefix(path))?;
            return hicon_to_rgba_sized(hicon, target_px);
        }

        if let Some(v) = getimage_icon_rgba(path, target_px) {
            return Some(v);
        }

        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
        use windows::Win32::UI::Shell::{SHDefExtractIconW, SHGetFileInfoW, SHFILEINFOW, SHGFI_FLAGS};
        use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;

        let wide: Vec<u16> = std::ffi::OsStr::new(path)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        let mut hlarge = HICON::default();
        let mut hsmall = HICON::default();
        let hr = SHDefExtractIconW(
            PCWSTR(wide.as_ptr()),
            0,
            0,
            Some(&mut hlarge),
            Some(&mut hsmall),
            target_px,
        );
        if hr.is_ok() {
            let chosen = if !hlarge.0.is_null() { hlarge } else { hsmall };
            let other = if !hlarge.0.is_null() { hsmall } else { hlarge };
            if !chosen.0.is_null() {
                let res = hicon_to_rgba_sized(chosen, target_px);
                if !other.0.is_null() {
                    let _ = DestroyIcon(other);
                }
                if let Some(pixels) = res {
                    return Some(pixels);
                }
            } else if !other.0.is_null() {
                let res = hicon_to_rgba_sized(other, target_px);
                if let Some(pixels) = res {
                    return Some(pixels);
                }
            }
        }

        let mut info: SHFILEINFOW = std::mem::zeroed();
        let ok = SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info as *mut SHFILEINFOW),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_FLAGS(0x100), // SHGFI_ICON | SHGFI_LARGEICON (real file lookup, not USEFILEATTRIBUTES)
        );
        if ok == 0 || info.hIcon.0.is_null() {
            return None;
        }
        hicon_to_rgba_sized(info.hIcon, target_px)
    }
}

/// Extract an icon-only bitmap of exact pixel size via IShellItemImageFactory (high-quality
/// resampling done inside the shell from the source icon group).
fn getimage_icon_rgba(path: &str, target_px: u32) -> Option<(Vec<u8>, u32, u32)> {
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::Foundation::{SIZE, HWND};
    use windows::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
    };
    use windows::Win32::System::Com::IBindCtx;
    use windows::Win32::UI::Shell::{IShellItem, IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY};

    unsafe {
        let wide: Vec<u16> = std::ffi::OsStr::new(path)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let item: IShellItem =
            SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), Option::<&IBindCtx>::None).ok()?;
        let factory: IShellItemImageFactory = item.cast().ok()?;
        let sz = target_px as i32;
        let hbmp = factory.GetImage(SIZE { cx: sz, cy: sz }, SIIGBF_ICONONLY).ok()?;

        let mut bm: BITMAP = std::mem::zeroed();
        if GetObjectW(HGDIOBJ(hbmp.0), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut BITMAP as *mut std::ffi::c_void)) == 0 {
            let _ = DeleteObject(HGDIOBJ(hbmp.0));
            return None;
        }
        let w = bm.bmWidth.max(1) as u32;
        let h = bm.bmHeight.max(1) as u32;
        let hdc = GetDC(Some(HWND(std::ptr::null_mut())));
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w as i32;
        bi.bmiHeader.biHeight = -(h as i32); // top-down
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB.0;
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let got = GetDIBits(hdc, hbmp, 0, h, Some(buf.as_mut_ptr() as *mut std::ffi::c_void), &mut bi, DIB_RGB_COLORS);
        let _ = ReleaseDC(Some(HWND(std::ptr::null_mut())), hdc);
        let _ = DeleteObject(HGDIOBJ(hbmp.0));
        if got == 0 {
            return None;
        }
        let rgba = bgra_premul_to_rgba(&buf, w as usize * h as usize);
        Some((rgba, w, h))
    }
}

/// Convert premultiplied BGRA bytes to straight RGBA, handling icons that report alpha=0.
fn bgra_premul_to_rgba(buf: &[u8], npix: usize) -> Vec<u8> {
    let mut rgba = vec![0u8; npix * 4];
    let mut nonzero_alpha = 0usize;
    for (i, px) in buf.chunks_exact(4).enumerate() {
        rgba[i * 4] = px[2];
        rgba[i * 4 + 1] = px[1];
        rgba[i * 4 + 2] = px[0];
        rgba[i * 4 + 3] = px[3];
        if px[3] > 0 {
            nonzero_alpha += 1;
        }
    }
    if nonzero_alpha * 20 < npix.max(1) {
        for px in rgba.chunks_exact_mut(4) {
            px[3] = if px[0] != 0 || px[1] != 0 || px[2] != 0 { 255 } else { 0 };
        }
    } else {
        for px in rgba.chunks_exact_mut(4) {
            let a = px[3] as u32;
            if a > 0 && a < 255 {
                for c in 0..3 {
                    px[c] = ((px[c] as u32 * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
    }
    rgba
}

/// Render an HICON into an exact-size 32bpp top-down DIB via DrawIconEx (destroys `hicon`).
fn hicon_to_rgba_sized(hicon: HICON, target_px: u32) -> Option<(Vec<u8>, u32, u32)> {
    use std::ffi::c_void;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
    };
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, DrawIconEx, DI_NORMAL};

    unsafe {
        if hicon.0.is_null() {
            return None;
        }
        let size_px = target_px as i32;
        let screen = GetDC(Some(HWND(std::ptr::null_mut())));
        let mdc = CreateCompatibleDC(Some(screen));
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = size_px;
        bmi.bmiHeader.biHeight = -size_px;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0;
        let mut bits: *mut c_void = std::ptr::null_mut();
        let hbmp = CreateDIBSection(Some(mdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0);
        let Ok(hbmp) = hbmp else {
            let _ = DeleteDC(mdc);
            let _ = ReleaseDC(Some(HWND(std::ptr::null_mut())), screen);
            let _ = DestroyIcon(hicon);
            return None;
        };
        let old = SelectObject(mdc, HGDIOBJ(hbmp.0));
        // Clear DIB to transparent (all zeros) before drawing.
        std::ptr::write_bytes(bits as *mut u8, 0, (target_px * target_px * 4) as usize);
        let drawn = DrawIconEx(mdc, 0, 0, hicon, size_px, size_px, 0, None, DI_NORMAL).is_ok();
        SelectObject(mdc, old);
        let _ = DeleteDC(mdc);
        let _ = ReleaseDC(Some(HWND(std::ptr::null_mut())), screen);
        let _ = DestroyIcon(hicon);
        if !drawn || bits.is_null() {
            let _ = DeleteObject(HGDIOBJ(hbmp.0));
            return None;
        }
        let raw = std::slice::from_raw_parts(bits as *const u8, (target_px * target_px * 4) as usize);
        let rgba = bgra_premul_to_rgba(raw, (target_px * target_px) as usize);
        let _ = DeleteObject(HGDIOBJ(hbmp.0));
        Some((rgba, target_px, target_px))
    }
}

/// Decode a `data:image/png;base64,...` URI into top-down RGBA pixels (`w`, `h`).
/// Supports 8-bit non-interlaced RGBA (color type 6) and RGB (type 2) with all PNG filters.
pub fn decode_png_data_uri(uri: &str) -> Option<(Vec<u8>, u32, u32)> {
    let b64 = uri.strip_prefix("data:image/png;base64,")?;
    let png = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    decode_png(&png)
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

fn write_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let crc_start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[crc_start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn decode_png(png: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    if png.len() < 8 || &png[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let mut pos = 8usize;
    let mut w = 0usize;
    let mut h = 0usize;
    let mut bit_depth = 0u8;
    let mut color_type = 0u8;
    let mut interlace = 0u8;
    let mut idat = Vec::new();
    while pos + 8 <= png.len() {
        let len = u32::from_be_bytes(png[pos..pos + 4].try_into().ok()?) as usize;
        if pos + 12 + len > png.len() {
            return None;
        }
        let kind = &png[pos + 4..pos + 8];
        let body = &png[pos + 8..pos + 8 + len];
        if kind == b"IHDR" && len >= 13 {
            w = u32::from_be_bytes(body[0..4].try_into().ok()?) as usize;
            h = u32::from_be_bytes(body[4..8].try_into().ok()?) as usize;
            bit_depth = body[8];
            color_type = body[9];
            interlace = body[12];
        } else if kind == b"IDAT" {
            idat.extend_from_slice(body);
        } else if kind == b"IEND" {
            break;
        }
        pos += 12 + len;
    }
    if w == 0 || h == 0 || w > 4096 || h > 4096 || bit_depth != 8 || interlace != 0 {
        return None;
    }
    let bpp = match color_type {
        6 => 4usize,
        2 => 3usize,
        _ => return None,
    };
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&idat).ok()?;
    let stride = w * bpp;
    if raw.len() < (stride + 1) * h {
        return None;
    }
    let mut pixels = vec![0u8; stride * h];
    for y in 0..h {
        let ftype = raw[y * (stride + 1)];
        let src_row = &raw[y * (stride + 1) + 1..y * (stride + 1) + 1 + stride];
        for x in 0..stride {
            let a = if x >= bpp { pixels[y * stride + x - bpp] } else { 0 };
            let b = if y > 0 { pixels[(y - 1) * stride + x] } else { 0 };
            let c = if x >= bpp && y > 0 { pixels[(y - 1) * stride + x - bpp] } else { 0 };
            let pred = match ftype {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((a as u16 + b as u16) / 2) as u8,
                4 => paeth(a, b, c),
                _ => return None,
            };
            pixels[y * stride + x] = src_row[x].wrapping_add(pred);
        }
    }
    if bpp == 4 {
        Some((pixels, w as u32, h as u32))
    } else {
        let mut rgba = Vec::with_capacity(w * h * 4);
        for p in pixels.chunks_exact(3) {
            rgba.extend_from_slice(&[p[0], p[1], p[2], 255]);
        }
        Some((rgba, w as u32, h as u32))
    }
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = a as i32 + b as i32 - c as i32;
    let pa = (p - a as i32).abs();
    let pb = (p - b as i32).abs();
    let pc = (p - c as i32).abs();
    if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c }
}

pub fn encode_png_data_uri(rgba: &[u8], w: u32, h: u32) -> Result<String, String> {
    let png = encode_png(rgba, w, h)?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
    Ok(format!("data:image/png;base64,{b64}"))
}

pub fn icon_data_uri_from_hicon(hicon: HICON) -> Result<Option<String>, String> {
    let Some((rgba, w, h)) = hicon_to_rgba(hicon)? else {
        return Ok(None);
    };
    encode_png_data_uri(&rgba, w as u32, h as u32).map(Some)
}

/// Pull an `HICON`'s pixels as top-down RGBA (destroys `hicon` exactly once).
pub fn hicon_to_rgba(hicon: HICON) -> Result<Option<(Vec<u8>, usize, usize)>, String> {
    use std::ffi::c_void;

    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
    };
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO};

    unsafe fn release_all(hbm: HGDIOBJ, mask: HBITMAP, hicon: HICON) {
        let _ = DeleteObject(hbm);
        if !mask.0.is_null() {
            let _ = DeleteObject(HGDIOBJ(mask.0));
        }
        let _ = DestroyIcon(hicon);
    }

    unsafe {
        if hicon.0.is_null() {
            return Ok(None);
        }
        let mut iconinfo: ICONINFO = std::mem::zeroed();
        if GetIconInfo(hicon, &mut iconinfo).is_err() {
            return Ok(None);
        }
        let hbm_color = iconinfo.hbmColor;
        let hbm = HGDIOBJ(hbm_color.0);
        let hbm_mask = iconinfo.hbmMask;

        let mut bm: BITMAP = std::mem::zeroed();
        let got = GetObjectW(hbm, std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut BITMAP as *mut c_void));
        if got == 0 {
            release_all(hbm, hbm_mask, hicon);
            return Ok(None);
        }
        let w = bm.bmWidth as usize;
        let h = bm.bmHeight as usize;
        if w == 0 || h == 0 || bm.bmBitsPixel == 0 {
            release_all(hbm, hbm_mask, hicon);
            return Ok(None);
        }
        let opaque = bm.bmBitsPixel < 32;

        let screen = HWND(std::ptr::null_mut());
        let hdc = GetDC(Some(screen));
        if hdc.0.is_null() {
            release_all(hbm, hbm_mask, hicon);
            return Ok(None);
        }

        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w as i32;
        bi.bmiHeader.biHeight = h as i32; // bottom-up
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB.0;

        let mut buf = vec![0u8; w * h * 4];
        let copied = GetDIBits(hdc, hbm_color, 0, h as u32, Some(buf.as_mut_ptr() as *mut c_void), &mut bi, DIB_RGB_COLORS);
        let _ = windows::Win32::Graphics::Gdi::ReleaseDC(Some(screen), hdc);
        if copied == 0 {
            release_all(hbm, hbm_mask, hicon);
            return Ok(None);
        }

        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..h {
            let src_y = h - 1 - y;
            for x in 0..w {
                let i = (src_y * w + x) * 4;
                let o = (y * w + x) * 4;
                rgba[o] = buf[i + 2];
                rgba[o + 1] = buf[i + 1];
                rgba[o + 2] = buf[i];
                rgba[o + 3] = if opaque { 255 } else { buf[i + 3] };
            }
        }

        release_all(hbm, hbm_mask, hicon);
        Ok(Some((rgba, w, h)))
    }
}

fn encode_png(rgba: &[u8], w: u32, h: u32) -> Result<Vec<u8>, String> {
    if w == 0 || h == 0 || rgba.len() != (w as usize) * (h as usize) * 4 {
        return Err("invalid RGBA dimensions".to_string());
    }
    let mut out = Vec::with_capacity(rgba.len() / 3 + 256);
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA, non-interlaced
    write_chunk(&mut out, b"IHDR", &ihdr);

    let stride = (w as usize) * 4;
    let mut raw = Vec::with_capacity((stride + 1) * h as usize);
    for y in 0..h as usize {
        raw.push(0); // filter None (icons compress fine and stay tiny)
        raw.extend_from_slice(&rgba[y * stride..(y + 1) * stride]);
    }
    let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
    write_chunk(&mut out, b"IDAT", &compressed);
    write_chunk(&mut out, b"IEND", &[]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_roundtrip_rgba() {
        let mut rgba = Vec::new();
        for y in 0..16u32 {
            for x in 0..16u32 {
                rgba.extend_from_slice(&[(x * 15) as u8, (y * 15) as u8, 128, if x % 2 == 0 { 255 } else { 64 }]);
            }
        }
        let uri = encode_png_data_uri(&rgba, 16, 16).unwrap();
        let (back, w, h) = decode_png_data_uri(&uri).unwrap();
        assert_eq!((w, h), (16, 16));
        assert_eq!(back, rgba);
    }

    #[test]
    fn decode_existing_tauri_icon_cache_entries() {
        let Some(appdata) = std::env::var_os("APPDATA") else { return };
        let p = std::path::PathBuf::from(appdata).join("com.xon.launcher/icon-cache.json");
        let Ok(text) = std::fs::read_to_string(&p) else { return };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return };
        let Some(entries) = v.get("entries").and_then(|e| e.as_object()) else { return };
        let mut checked = 0;
        for (_, e) in entries {
            if let Some(uri) = e.get("uri").and_then(|u| u.as_str()) {
                if let Some((rgba, w, h)) = decode_png_data_uri(uri) {
                    assert_eq!(rgba.len(), (w as usize) * (h as usize) * 4);
                    assert!(w > 0 && h > 0);
                    checked += 1;
                }
            }
        }
        eprintln!("decoded {checked} existing cache icons");
        assert!(checked > 0, "expected at least one decodable cached icon");
    }
}
