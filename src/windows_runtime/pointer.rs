//! Keep visible decorations outside of the original mouse and drop geometry.
use super::*;
use crate::windows_assets::Sprite;
use std::collections::HashMap;

struct Hit {
    x: i32,
    y: i32,
    pad: i32,
    sprite: Rc<Sprite>,
}
thread_local! {
    // WindowFromPoint synchronously asks for WM_NCHITTEST during a mutable app tick.
    static HITS: RefCell<HashMap<HWND, Hit>> = RefCell::new(HashMap::new());
    static OWNED: std::cell::Cell<HCURSOR> = const { std::cell::Cell::new(ptr::null_mut()) };
    static HANDS: [HCURSOR; 2] = [hand(false), hand(true)];
}
pub fn forget(hwnd: HWND) {
    HITS.with(|map| map.borrow_mut().remove(&hwnd));
}
pub fn unpad(hwnd: HWND, r: &mut RECT) {
    HITS.with(|map| {
        if let Some(hit) = map.borrow().get(&hwnd) {
            r.left += hit.pad;
            r.right -= hit.pad;
            r.top += hit.pad;
            r.bottom -= hit.pad;
        }
    })
}
pub fn hit(hwnd: HWND, lp: LPARAM) -> bool {
    HITS.with(|map| {
        let map = map.borrow();
        let Some(h) = map.get(&hwnd) else {
            return false;
        };
        let (x, y) = (lp as i16 as i32 - h.x, (lp >> 16) as i16 as i32 - h.y);
        x >= 0
            && y >= 0
            && x < h.sprite.w
            && y < h.sprite.h
            && h.sprite.bgra[((y * h.sprite.w + x) * 4 + 3) as usize] > 8
    })
}
pub unsafe fn draw(hwnd: HWND, s: &Rc<Sprite>, light: DragLight, x: i32, y: i32, alpha: u8) {
    let (pixels, pad) = s.pixels(light);
    if unsafe {
        set_layered_content(
            hwnd,
            pixels,
            s.w + 2 * pad,
            s.h + 2 * pad,
            x - pad,
            y - pad,
            alpha,
        )
    } {
        HITS.with(|map| {
            map.borrow_mut().insert(
                hwnd,
                Hit {
                    x,
                    y,
                    pad,
                    sprite: s.clone(),
                },
            )
        });
    }
    if light != DragLight::Off {
        set(0, light != DragLight::Hover);
    }
}

// User32 supplies a pointing finger, but no open palm. Build two cached
// monochrome masks, scaling the same logical design to the cursor size.
fn hand(closed: bool) -> HCURSOR {
    let w = unsafe { GetSystemMetrics(SM_CXCURSOR) }.max(16);
    let h = unsafe { GetSystemMetrics(SM_CYCURSOR) }.max(16);
    let stride = ((w + 15) / 16 * 2) as usize;
    let mut and = vec![255u8; stride * h as usize];
    let mut xor = vec![0u8; and.len()];
    let inside = |x: i32, y: i32| {
        let palm = (8..=25).contains(&x) && (15..=23).contains(&y)
            || (10..=23).contains(&x) && (23..=26).contains(&y)
            || (12..=21).contains(&x) && (26..=28).contains(&y);
        let fingers = [6, 3, 5, 8].iter().enumerate().any(|(i, top)| {
            let dx = x - (9 + 5 * i as i32);
            let top = if closed { 11 + i as i32 / 2 } else { *top };
            dx.abs() <= if closed { 2 } else { 1 } && (top..=16).contains(&y)
        });
        let thumb = (12..=22).contains(&y) && (x - (y - 6)).abs() <= 2;
        palm || fingers || thumb
    };
    for y in 0..h {
        for x in 0..w {
            let a = x * 32 / w;
            let b = y * 32 / h;
            let index = y as usize * stride + (x / 8) as usize;
            let bit = 128 >> (x % 8);
            if inside(a, b) {
                xor[index] |= bit;
            }
            if (-1..=1).any(|i| (-1..=1).any(|j| inside(a + i, b + j))) {
                and[index] &= !bit;
            }
        }
    }
    unsafe {
        CreateCursor(
            GetModuleHandleW(ptr::null()),
            w / 2,
            h / 2,
            w,
            h,
            and.as_ptr().cast(),
            xor.as_ptr().cast(),
        )
    }
}
pub fn set(edge: u8, held: bool) {
    use crate::vivarium::{EDGE_BOTTOM as B, EDGE_LEFT as L, EDGE_RIGHT as R, EDGE_TOP as T};
    unsafe {
        let id = match edge {
            0 => {
                let h = HANDS.with(|pair| pair[held as usize]);
                if !h.is_null() {
                    OWNED.with(|c| c.set(h));
                    SetCursor(h);
                    return;
                }
                IDC_HAND
            }
            L | R => IDC_SIZEWE,
            T | B => IDC_SIZENS,
            e if e == (L | T) || e == (R | B) => IDC_SIZENWSE,
            _ => IDC_SIZENESW,
        };
        let cursor = LoadCursorW(ptr::null_mut(), id);
        OWNED.with(|c| c.set(cursor));
        SetCursor(cursor);
    }
}

/// A stationary modifier release does not generate WM_SETCURSOR.
pub fn reset_if_idle() {
    OWNED.with(|c| unsafe {
        if !c.get().is_null() && GetAsyncKeyState(VK_CONTROL as i32) >= 0 && GetCapture().is_null()
        {
            if GetCursor() == c.get() {
                SetCursor(LoadCursorW(ptr::null_mut(), IDC_ARROW));
            }
            c.set(ptr::null_mut());
        }
    });
}
