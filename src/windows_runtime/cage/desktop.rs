//! Render behind Explorer's icon view. A separate click-through popup routes Ctrl-drag.
use super::*;
use windows::Win32::{
    Foundation::HWND as ComHwnd,
    System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
    UI::Accessibility::{AccessibleObjectFromWindow, IAccessible},
};
use windows::core::Interface;

pub(super) struct Desktop {
    pub visual: HWND,
    view: HWND,
    list: HWND,
    accessibility: Option<IAccessible>,
    initialized_com: bool,
}

unsafe extern "system" fn find_view(hwnd: HWND, result: LPARAM) -> BOOL {
    unsafe {
        // Explorer folder windows also contain a DefView. Only the shell's
        // desktop hosts have the Progman or WorkerW class.
        let mut class = [0u16; 32];
        let length = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        let name = &class[..length as usize];
        if !name.iter().copied().eq("Progman".encode_utf16())
            && !name.iter().copied().eq("WorkerW".encode_utf16())
        {
            return 1;
        }
        let view = FindWindowExW(
            hwnd,
            ptr::null_mut(),
            to_wide("SHELLDLL_DefView").as_ptr(),
            ptr::null(),
        );
        if !view.is_null() && IsWindowVisible(view) != 0 {
            *(result as *mut HWND) = view;
            return 0;
        }
        1
    }
}

impl Desktop {
    pub fn open() -> Option<Self> {
        unsafe {
            let mut view: HWND = ptr::null_mut();
            EnumWindows(Some(find_view), (&mut view as *mut HWND) as isize);
            if view.is_null() {
                return None;
            }
            let list = FindWindowExW(
                view,
                ptr::null_mut(),
                to_wide("SysListView32").as_ptr(),
                ptr::null(),
            );
            if list.is_null() {
                return None;
            }
            let visual = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
                to_wide("STATIC").as_ptr(),
                ptr::null(),
                WS_CHILD | WS_VISIBLE,
                0,
                0,
                1,
                1,
                view,
                ptr::null_mut(),
                GetModuleHandleW(ptr::null()),
                ptr::null(),
            );
            if visual.is_null() {
                return None;
            }
            SetWindowPos(
                visual,
                list,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            let initialized_com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            let mut raw = ptr::null_mut();
            let accessibility = AccessibleObjectFromWindow(
                ComHwnd(list),
                OBJID_CLIENT as u32,
                &IAccessible::IID,
                &mut raw,
            )
            .ok()
            .map(|_| IAccessible::from_raw(raw));
            Some(Self {
                visual,
                view,
                list,
                accessibility,
                initialized_com,
            })
        }
    }

    pub fn attached(&self) -> bool {
        unsafe {
            GetWindowThreadProcessId(self.visual, ptr::null_mut())
                == windows_sys::Win32::System::Threading::GetCurrentThreadId()
                && GetParent(self.visual) == self.view
                && GetParent(self.list) == self.view
        }
    }

    // Both SetWindowPos and UpdateLayeredWindow place this child relative
    // to Explorer's view, whose origin can be on a secondary monitor.
    pub fn client_point(&self, x: i32, y: i32) -> POINT {
        let mut point = POINT { x, y };
        unsafe { ScreenToClient(self.view, &mut point); }
        point
    }

    pub fn move_to(&self, rect: &RECT) {
        let origin = self.client_point(rect.left, rect.top);
        unsafe {
            SetWindowPos(
                self.visual,
                ptr::null_mut(),
                origin.x,
                origin.y,
                0,
                0,
                SWP_NOZORDER | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    pub fn empty_at(&self, pt: POINT) -> bool {
        unsafe {
            if IsWindowVisible(self.list) == 0 {
                return true;
            }
            self.accessibility
                .as_ref()
                .and_then(|a| a.accHitTest(pt.x, pt.y).ok())
                .and_then(|v| i32::try_from(&v).ok())
                == Some(0)
        }
    }

    pub fn order_input(&self, hwnd: HWND) {
        unsafe {
            let host = GetAncestor(self.view, GA_ROOT);
            if host.is_null() {
                return;
            }
            let above = GetWindow(host, GW_HWNDPREV);
            if above != hwnd {
                SetWindowPos(
                    hwnd,
                    above,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        self.accessibility.take();
        unsafe {
            if GetWindowThreadProcessId(self.visual, ptr::null_mut())
                == windows_sys::Win32::System::Threading::GetCurrentThreadId()
            {
                DestroyWindow(self.visual);
            }
            if self.initialized_com {
                CoUninitialize();
            }
        }
    }
}
