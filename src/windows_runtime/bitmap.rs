//! Top-down premultiplied BGRA storage owned by a memory DC.
use super::*;

pub(super) struct LayeredBitmap {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u8,
    len: usize,
    size: SIZE,
}

impl LayeredBitmap {
    pub(super) fn new(w: u32, h: u32) -> Option<Self> {
        let size = SIZE {
            cx: w.try_into().ok()?,
            cy: h.try_into().ok()?,
        };
        let len = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
        if len == 0 || len > isize::MAX as usize {
            return None;
        }
        unsafe {
            let dc = CreateCompatibleDC(ptr::null_mut());
            if dc.is_null() {
                return None;
            }
            let mut info: BITMAPINFO = mem::zeroed();
            info.bmiHeader.biSize = mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = size.cx;
            info.bmiHeader.biHeight = -size.cy;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            let mut bits = ptr::null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
            let previous = if bitmap.is_null() || bits.is_null() {
                ptr::null_mut()
            } else {
                SelectObject(dc, bitmap)
            };
            if previous.is_null() {
                if !bitmap.is_null() {
                    DeleteObject(bitmap);
                }
                DeleteDC(dc);
                return None;
            }
            Some(Self {
                dc,
                bitmap,
                previous,
                bits: bits.cast(),
                len,
                size,
            })
        }
    }

    pub(super) fn fits(&self, w: u32, h: u32) -> bool {
        (self.size.cx as u32, self.size.cy as u32) == (w, h)
    }

    pub(super) fn pixels(&mut self) -> &mut [u8] {
        // The selected DIB is private and its 32-bit rows have no padding.
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, self.len)
        }
    }

    pub(super) unsafe fn present(
        &self,
        hwnd: HWND,
        dst: POINT,
        alpha: u8,
        dirty: Option<RECT>,
    ) -> bool {
        let src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            if let Some(area) = dirty {
                let info = UPDATELAYEREDWINDOWINFO {
                    cbSize: mem::size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
                    hdcDst: ptr::null_mut(),
                    pptDst: &dst,
                    psize: &self.size,
                    hdcSrc: self.dc,
                    pptSrc: &src,
                    crKey: 0,
                    pblend: &blend,
                    dwFlags: ULW_ALPHA,
                    prcDirty: &area,
                };
                if UpdateLayeredWindowIndirect(hwnd, &info) != 0 {
                    return true;
                }
                // The persistent DIB still contains the entire previous frame.
            }
            UpdateLayeredWindow(
                hwnd,
                ptr::null_mut(),
                &dst,
                &self.size,
                self.dc,
                &src,
                0,
                &blend,
                ULW_ALPHA,
            ) != 0
        }
    }
}

impl Drop for LayeredBitmap {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}
