//! Cacheable coverage masks from the platform UI font, in physical pixels.
#[cfg(target_os = "macos")]
pub(super) fn glass_text(text: &str, size: u32) -> (u32, u32, Vec<u8>) {
    use objc2::{
        msg_send,
        rc::Retained,
        runtime::{AnyClass, AnyObject},
    };
    use objc2_app_kit::NSFont;
    use objc2_foundation::{NSPoint, NSSize, NSString};
    use std::ptr;
    unsafe {
        let string = NSString::from_str(text);
        let font = NSFont::systemFontOfSize(size as f64);
        let attrs: *mut AnyObject = msg_send![AnyClass::get(c"NSDictionary").unwrap(),
            dictionaryWithObject:&*font, forKey:&*NSString::from_str("NSFont")];
        let bounds: NSSize = msg_send![&*string,sizeWithAttributes:attrs];
        let (w, h) = (
            bounds.width.ceil() as u32 + 4,
            bounds.height.ceil() as u32 + 4,
        );
        let bitmap: *mut AnyObject = msg_send![AnyClass::get(c"NSBitmapImageRep").unwrap(), alloc];
        let planes: *mut *mut u8 = ptr::null_mut();
        let bitmap: *mut AnyObject = msg_send![bitmap,initWithBitmapDataPlanes:planes, pixelsWide:w as isize,
            pixelsHigh:h as isize, bitsPerSample:8isize, samplesPerPixel:4isize, hasAlpha:true, isPlanar:false,
            colorSpaceName:&*NSString::from_str("NSCalibratedRGBColorSpace"), bytesPerRow:(w*4) as isize,
            bitsPerPixel:32isize];
        let Some(bitmap) = Retained::from_raw(bitmap) else {
            return Default::default();
        };
        let data: *mut u8 = msg_send![&*bitmap, bitmapData];
        if data.is_null() {
            return Default::default();
        }
        let len = (w * h * 4) as usize;
        ptr::write_bytes(data, 0, len);
        let ns = AnyClass::get(c"NSGraphicsContext").unwrap();
        let ctx: *mut AnyObject = msg_send![ns,graphicsContextWithBitmapImageRep:&*bitmap];
        if ctx.is_null() {
            return Default::default();
        }
        let _: () = msg_send![ns, saveGraphicsState];
        let _: () = msg_send![ns,setCurrentContext:ctx];
        let _: () = msg_send![&*string, drawAtPoint:NSPoint::new(2.,2.), withAttributes:attrs];
        let _: () = msg_send![ns, restoreGraphicsState];
        (
            w,
            h,
            std::slice::from_raw_parts(data, len)
                .chunks_exact(4)
                .map(|p| p[3])
                .collect(),
        )
    }
}

#[cfg(windows)]
pub(super) fn glass_text(text: &str, size: u32) -> (u32, u32, Vec<u8>) {
    use std::{mem, ptr};
    use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*};
    let family = if matches!(text, "☀" | "☾") {
        "Segoe UI Symbol"
    } else if text.is_ascii() {
        "Segoe UI"
    } else {
        "Meiryo"
    };
    let face = family.encode_utf16().chain([0]).collect::<Vec<_>>();
    let wide = text.encode_utf16().collect::<Vec<_>>();
    unsafe {
        let dc = CreateCompatibleDC(ptr::null_mut());
        if dc.is_null() {
            return Default::default();
        }
        let font = CreateFontW(
            -(size as i32),
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            ANTIALIASED_QUALITY as u32,
            0,
            face.as_ptr(),
        );
        let previous = SelectObject(dc, font);
        let mut r: RECT = mem::zeroed();
        DrawTextW(
            dc,
            wide.as_ptr(),
            wide.len() as i32,
            &mut r,
            DT_SINGLELINE | DT_CALCRECT,
        );
        let mut info: BITMAPINFO = mem::zeroed();
        info.bmiHeader.biWidth = r.right.max(1);
        info.bmiHeader.biHeight = -r.bottom.max(1);
        info.bmiHeader.biSize = mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = ptr::null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
        let mut mask = Vec::new();
        if !bitmap.is_null() && !bits.is_null() {
            let old = SelectObject(dc, bitmap);
            SetTextColor(dc, 0xffffff);
            SetBkColor(dc, 0);
            let len = (r.right * r.bottom * 4) as usize;
            ptr::write_bytes(bits.cast::<u8>(), 0, len);
            DrawTextW(dc, wide.as_ptr(), wide.len() as i32, &mut r, DT_SINGLELINE);
            GdiFlush();
            mask = std::slice::from_raw_parts(bits.cast::<u8>(), len)
                .chunks_exact(4)
                .map(|p| p[1])
                .collect();
            SelectObject(dc, old);
        }
        SelectObject(dc, previous);
        DeleteObject(bitmap);
        DeleteObject(font);
        DeleteDC(dc);
        (r.right as u32, r.bottom as u32, mask)
    }
}
