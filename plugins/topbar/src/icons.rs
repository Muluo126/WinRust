//! App icons have different transparent margins. Fit the visible artwork into a
//! common size, preserving aspect ratio; tray icons keep their native sizing.
#![allow(unsafe_op_in_unsafe_fn)]
use std::{cell::RefCell, collections::HashMap, mem::{size_of, zeroed}, ptr::{null, null_mut}};
use windows_sys::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::*};

const EDGE_ALPHA: u8 = 16; // ignore nearly invisible shadows when measuring size
thread_local! { static METRICS: RefCell<HashMap<usize, (usize, usize, usize)>> = RefCell::new(HashMap::new()); }

pub fn clear_metrics() { METRICS.with_borrow_mut(|m| m.clear()); }

fn display_size(canvas: usize, width: usize, height: usize, base: i32, max_width: i32) -> i32 {
    if height == 0 || width <= height { return base.min(max_width).max(1); }
    // Wide wordmarks contain less artwork than square tiles in a square box.
    // They can use a little more horizontal room without exceeding the common
    // visible height or the button's hit target.
    (base * 4 / 3).min((base as f64 * canvas as f64 / height as f64) as i32).min(max_width).max(1)
}

pub unsafe fn draw(dc: HDC, cx: i32, cy: i32, icon: HICON, base: i32, max_width: i32) {
    let (canvas, width, height) = METRICS.with_borrow(|m| m.get(&(icon as usize)).copied()).unwrap_or((base as usize, base as usize, base as usize));
    let size = display_size(canvas, width, height, base, max_width);
    DrawIconEx(dc, cx - size / 2, cy - size / 2, icon, size, size, 0, null_mut(), DI_NORMAL);
}

struct Bitmaps(ICONINFO);
impl Drop for Bitmaps {
    fn drop(&mut self) { unsafe { for b in [self.0.hbmColor, self.0.hbmMask] { if !b.is_null() { DeleteObject(b); } } } }
}

unsafe fn bitmap(bmp: HBITMAP) -> Option<(usize, usize, Vec<u8>)> {
    let mut object: BITMAP = zeroed();
    if GetObjectW(bmp, size_of::<BITMAP>() as i32, &mut object as *mut _ as _) == 0 { return None; }
    let (w, h) = (object.bmWidth, object.bmHeight.abs());
    if !(1..=1024).contains(&w) || !(1..=2048).contains(&h) { return None; }
    let mut info: BITMAPINFO = zeroed();
    info.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..zeroed() };
    let mut pixels = vec![0; (w * h * 4) as usize];
    let dc = GetDC(null_mut());
    let lines = GetDIBits(dc, bmp, 0, h as u32, pixels.as_mut_ptr() as _, &mut info, DIB_RGB_COLORS);
    ReleaseDC(null_mut(), dc);
    (lines == h).then_some((w as usize, h as usize, pixels))
}

fn bounds(pixels: &[u8], w: usize, h: usize) -> Option<(usize, usize, usize, usize)> {
    let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
    for y in 0..h { for x in 0..w {
        if pixels[(y * w + x) * 4 + 3] >= EDGE_ALPHA {
            left = left.min(x); top = top.min(y); right = right.max(x + 1); bottom = bottom.max(y + 1);
        }
    } }
    (left < right && top < bottom).then_some((left, top, right, bottom))
}

fn fit(pixels: &[u8], w: usize, h: usize, size: usize) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || size == 0 || pixels.len() != w.checked_mul(h)?.checked_mul(4)? { return None; }
    let (left, top, right, bottom) = bounds(pixels, w, h)?;
    let (bw, bh) = (right - left, bottom - top);
    let scale = size as f64 / bw.max(bh) as f64;
    let (dw, dh) = (((bw as f64 * scale).round() as usize).max(1), ((bh as f64 * scale).round() as usize).max(1));
    let (ox, oy) = ((size - dw) / 2, (size - dh) / 2);
    let mut output = vec![0; size * size * 4];
    for y in 0..dh { for x in 0..dw {
        let mut sum = [0.0; 4];
        if scale <= 1.0 {
            // Area sampling averages premultiplied BGRA without dark fringes and
            // retains thin strokes when a high-resolution icon is reduced.
            let (x0, x1) = (left as f64 + x as f64 * bw as f64 / dw as f64, left as f64 + (x + 1) as f64 * bw as f64 / dw as f64);
            let (y0, y1) = (top as f64 + y as f64 * bh as f64 / dh as f64, top as f64 + (y + 1) as f64 * bh as f64 / dh as f64);
            let area = (x1 - x0) * (y1 - y0);
            for sy in y0.floor() as usize..(y1.ceil() as usize).min(bottom) {
                for sx in x0.floor() as usize..(x1.ceil() as usize).min(right) {
                    let weight = ((sx + 1) as f64).min(x1) - (sx as f64).max(x0);
                    let weight = weight * (((sy + 1) as f64).min(y1) - (sy as f64).max(y0)) / area;
                    for c in 0..4 { sum[c] += pixels[(sy * w + sx) * 4 + c] as f64 * weight; }
                }
            }
        } else {
            // Window-icon fallbacks may only provide 16 px; interpolate those.
            let sx = (left as f64 + (x as f64 + 0.5) * bw as f64 / dw as f64 - 0.5).clamp(left as f64, (right - 1) as f64);
            let sy = (top as f64 + (y as f64 + 0.5) * bh as f64 / dh as f64 - 0.5).clamp(top as f64, (bottom - 1) as f64);
            let (ix, iy, fx, fy) = (sx as usize, sy as usize, sx.fract(), sy.fract());
            for (px, py, weight) in [(ix, iy, (1.0-fx)*(1.0-fy)), ((ix+1).min(right-1), iy, fx*(1.0-fy)), (ix, (iy+1).min(bottom-1), (1.0-fx)*fy), ((ix+1).min(right-1), (iy+1).min(bottom-1), fx*fy)] {
                for c in 0..4 { sum[c] += pixels[(py * w + px) * 4 + c] as f64 * weight; }
            }
        }
        let offset = ((y + oy) * size + x + ox) * 4;
        for c in 0..4 { output[offset + c] = sum[c].round().clamp(0.0, 255.0) as u8; }
    } }
    Some(output)
}

unsafe fn create(pixels: &[u8], size: i32) -> HICON {
    let mut info: BITMAPINFO = zeroed();
    info.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: size, biHeight: -size, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..zeroed() };
    let mut bits = null_mut();
    let color = CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if color.is_null() { return null_mut(); }
    std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
    let mask = CreateBitmap(size, size, 1, 1, null());
    let handles = Bitmaps(ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color });
    if mask.is_null() { return null_mut(); }
    CreateIconIndirect(&handles.0)
}

/// Returns a new owned icon; the caller retains ownership of the source.
/// A null result leaves the original icon usable as a fallback.
pub unsafe fn normalize(icon: HICON, px: i32) -> HICON {
    if icon.is_null() || !(1..=512).contains(&px) { return null_mut(); }
    let mut ii: ICONINFO = zeroed();
    if GetIconInfo(icon, &mut ii) == 0 { return null_mut(); }
    let handles = Bitmaps(ii);
    if handles.0.hbmColor.is_null() { return null_mut(); } // monochrome XOR icons retain native rendering
    let Some((w, h, mut pixels)) = bitmap(handles.0.hbmColor) else { return null_mut() };
    if !pixels.chunks_exact(4).any(|p| p[3] != 0) {
        // Legacy colour icons use the 1-bit AND mask instead of alpha.
        let Some((mw, mh, mask)) = bitmap(handles.0.hbmMask) else { return null_mut() };
        if mw != w || mh < h { return null_mut(); }
        for (p, m) in pixels.chunks_exact_mut(4).zip(mask.chunks_exact(4)) {
            p[3] = if m[0] == 0 { 255 } else { 0 };
            if p[3] == 0 { p[..3].fill(0); }
        }
    }
    let Some((left, top, right, bottom)) = bounds(&pixels,w,h) else { return null_mut() };
    let size = display_size((right-left).max(bottom-top),right-left,bottom-top,px,px*4/3);
    fit(&pixels, w, h, size as usize).map_or(null_mut(), |p| {
        let icon = create(&p, size);
        if !icon.is_null() {
            let (x, y, w, h) = bounds(&p, size as usize, size as usize).unwrap();
            METRICS.with_borrow_mut(|m| { if m.len() >= 1024 { m.clear(); } m.insert(icon as usize, (size as usize, w - x, h - y)); });
        }
        icon
    })
}

/// Request the taskbar asset at its chosen size. Some Store apps supply a
/// different, heavily padded tile for larger shell-image requests.
pub unsafe fn source(path: &str, px: i32) -> HICON {
    use windows::{core::PCWSTR, Win32::{Foundation::SIZE, UI::Shell::{IShellItem, IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY}}};
    let path: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(path.as_ptr()), None) else { return null_mut() };
    use windows::core::Interface;
    let Ok(factory) = item.cast::<IShellItemImageFactory>() else { return null_mut() };
    let Ok(bmp) = factory.GetImage(SIZE { cx: px, cy: px }, SIIGBF_ICONONLY) else { return null_mut() };
    let handles = Bitmaps(ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: CreateBitmap(px, px, 1, 1, null()), hbmColor: bmp.0 as _ });
    if handles.0.hbmMask.is_null() { return null_mut(); }
    CreateIconIndirect(&handles.0)
}

pub unsafe fn load(path: &str, px: i32) -> HICON {
    let original = source(path, px);
    let icon = normalize(original, px);
    if icon.is_null() { return original; }
    DestroyIcon(original);
    let size = METRICS.with_borrow(|m| m.get(&(icon as usize)).map_or(px,|v| v.0 as i32));
    if size > px {
        // Ask the shell for the wider wordmark's actual drawing size, avoiding
        // a low-resolution icon stretched by DrawIconEx at paint time.
        let larger = source(path,size);
        let sharp = normalize(larger,px);
        if !larger.is_null() { DestroyIcon(larger); }
        if !sharp.is_null() { DestroyIcon(icon); return sharp; }
    }
    icon
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rectangle(w: usize, h: usize, rect: (usize, usize, usize, usize)) -> Vec<u8> {
        let mut p = vec![0; w*h*4];
        for y in rect.1..rect.3 { for x in rect.0..rect.2 { p[(y*w+x)*4..(y*w+x+1)*4].copy_from_slice(&[32, 64, 128, 255]); } }
        p
    }
    #[test]
    fn different_margins_produce_the_same_visible_size() {
        for rect in [(0,0,72,72), (12,12,60,60), (24,24,48,48)] {
            let p = fit(&rectangle(72,72,rect),72,72,24).unwrap();
            assert_eq!(bounds(&p,24,24),Some((0,0,24,24)));
            assert!(p.chunks_exact(4).all(|p| p == [32,64,128,255]));
        }
    }
    #[test]
    fn rectangular_artwork_keeps_its_aspect_and_is_centered() {
        let wide = fit(&rectangle(72,72,(6,21,66,51)),72,72,24).unwrap();
        assert_eq!(bounds(&wide,24,24),Some((0,6,24,18)));
        let tall = fit(&rectangle(72,72,(21,6,51,66)),72,72,24).unwrap();
        assert_eq!(bounds(&tall,24,24),Some((6,0,18,24)));
        assert!(fit(&[0;64],4,4,24).is_none());
    }
    #[test]
    fn faint_shadow_does_not_shrink_the_actual_symbol() {
        let mut p=rectangle(72,72,(24,24,48,48)); p[3]=2;
        assert_eq!(bounds(&fit(&p,72,72,24).unwrap(),24,24),Some((0,0,24,24)));
    }
    #[test]
    fn wide_symbols_use_spare_width_without_exceeding_the_common_height() {
        assert_eq!(display_size(24,24,16,24,38),32);
        assert_eq!(display_size(24,24,20,24,38),28);
        assert_eq!(display_size(24,24,24,24,38),24);
        assert_eq!(display_size(24,18,24,24,38),24);
        assert_eq!(display_size(24,24,16,24,26),26);
    }
    #[test]
    fn native_icon_round_trip_preserves_alpha_and_source_ownership() {
        unsafe {
            let original=create(&rectangle(48,48,(12,12,36,36)),48);
            assert!(!original.is_null());
            let result=normalize(original,24); assert!(!result.is_null());
            let mut ii: ICONINFO=zeroed(); assert_ne!(GetIconInfo(result,&mut ii),0);
            let handles=Bitmaps(ii); let (w,h,p)=bitmap(handles.0.hbmColor).unwrap();
            assert_eq!((w,h,bounds(&p,w,h)),(24,24,Some((0,0,24,24))));
            DestroyIcon(result);
            let mut src: ICONINFO=zeroed(); assert_ne!(GetIconInfo(original,&mut src),0); let _source_handles=Bitmaps(src);
            DestroyIcon(original);
        }
    }
    #[test]
    fn legacy_and_mask_is_used_when_the_colour_bitmap_has_no_alpha() {
        unsafe {
            let mut p=rectangle(32,32,(8,8,24,24));
            for pixel in p.chunks_exact_mut(4) { pixel[3]=0; }
            let temporary=create(&p,32);
            let mut ii:ICONINFO=zeroed(); assert_ne!(GetIconInfo(temporary,&mut ii),0);
            DestroyIcon(temporary); DeleteObject(ii.hbmMask);
            let mut mask=vec![255u8;32*4];
            for y in 8..24 { for x in 8..24 { mask[y*4+x/8]&=!(0x80>>(x%8)); } }
            ii.hbmMask=CreateBitmap(32,32,1,1,mask.as_ptr() as _);
            let handles=Bitmaps(ii); let legacy=CreateIconIndirect(&handles.0);
            let result=normalize(legacy,24); assert!(!result.is_null());
            let mut out:ICONINFO=zeroed(); assert_ne!(GetIconInfo(result,&mut out),0);
            let out=Bitmaps(out); let (w,h,p)=bitmap(out.0.hbmColor).unwrap();
            assert_eq!(bounds(&p,w,h),Some((0,0,24,24)));
            assert!(p.chunks_exact(4).all(|p| p[3]==255));
            DestroyIcon(result);DestroyIcon(legacy);
        }
    }
}
