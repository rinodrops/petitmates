//! Display enumeration and the live switch between Explorer and a normal glass window.
use super::*;
use vivarium::wallpaper::Display;

unsafe extern "system" fn collect(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    unsafe {
        let mut info: MONITORINFOEXW = mem::zeroed();
        info.monitorInfo.cbSize = mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(monitor, &mut info.monitorInfo) == 0 {
            return 1;
        }
        let frame = info.monitorInfo.rcMonitor;
        let work = info.monitorInfo.rcWork;
        let width = frame.right - frame.left;
        let height = frame.bottom - frame.top;
        let mut area = mem::zeroed();
        if IntersectRect(&mut area, &frame, &work) == 0 {
            return 1;
        }
        let string = |s: &[u16]| {
            String::from_utf16_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())])
        };
        let mut device: DISPLAY_DEVICEW = mem::zeroed();
        device.cb = mem::size_of::<DISPLAY_DEVICEW>() as u32;
        EnumDisplayDevicesW(
            info.szDevice.as_ptr(),
            0,
            &mut device,
            EDD_GET_DEVICE_INTERFACE_NAME,
        );
        let mut id = string(&device.DeviceID);
        if id.is_empty() {
            id = string(&info.szDevice);
        }
        let name = string(&device.DeviceString);
        let dpi = windows_wm::dpi_at(
            POINT {
                x: frame.left + width / 2,
                y: frame.top + height / 2,
            },
            ptr::null_mut(),
        );
        let list = &mut *(data as *mut Vec<Display>);
        list.push(Display {
            id,
            label: format!("{}  {name} ({width} × {height})", list.len() + 1),
            origin: (frame.left as f64, frame.top as f64),
            size: (width as u32, height as u32),
            work: [
                (area.left - frame.left) as u32,
                (area.top - frame.top) as u32,
                (area.right - area.left) as u32,
                (area.bottom - area.top) as u32,
            ],
            dpi: (dpi as f64 / 96.).max(1.),
        });
    }
    1
}

fn displays() -> Vec<Display> {
    let mut out: Vec<Display> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            ptr::null_mut(),
            ptr::null(),
            Some(collect),
            &mut out as *mut _ as LPARAM,
        );
    }
    out
}

impl Cage {
    pub(in crate::windows_runtime) fn wallpaper_choices(
        &mut self,
        ja: bool,
    ) -> Vec<(String, bool)> {
        let selected = self.wallpaper.selected();
        let mut items = vec![(vivarium::wallpaper::off(ja).to_string(), selected.is_none())];
        self.choices.clear();
        for display in displays() {
            items.push((display.label, selected == Some(display.id.as_str())));
            self.choices.push(display.id);
        }
        items
    }

    pub(in crate::windows_runtime) fn choose_wallpaper(
        &mut self,
        index: usize,
        chars: &mut [CharState],
    ) {
        if self.editing() || index > self.choices.len() {
            return;
        }
        self.restore(chars);
        self.wallpaper
            .select(index.checked_sub(1).map(|i| self.choices[i].clone()));
        self.refresh_wallpaper();
    }

    pub(super) fn refresh_wallpaper(&mut self) {
        if !self.wallpaper.active() && self.wallpaper.selected().is_none() {
            return;
        }
        let frame = self.rect();
        if let Some(next) = self.wallpaper.refresh(
            &mut self.cfg,
            (frame.left as f64, frame.top as f64),
            displays,
        ) {
            self.set_presentation(next);
        }
    }

    pub(super) fn suspend_wallpaper(&mut self) {
        if let Some(origin) = self.wallpaper.suspend(&mut self.cfg) {
            self.set_presentation(origin);
        }
    }

    pub(super) fn set_presentation(&mut self, origin: (f64, f64)) {
        self.layers = None;
        self.residents.cancel();
        self.last_draw = None;
        self.hover = Default::default();
        self.drop_point = None;
        self.next_shell_check = Instant::now();
        let (w, h) = self.wallpaper.screen_size(self.cfg.pixel_size());
        unsafe {
            // Never leave a full-screen visual above Explorer during the switch.
            ShowWindow(self.hwnd, SW_HIDE);
            if self.desktop.take().is_some() {
                let style = GetWindowLongW(self.hwnd, GWL_EXSTYLE);
                SetWindowLongW(self.hwnd, GWL_EXSTYLE, style & !(WS_EX_LAYERED as i32));
                SetWindowLongW(self.hwnd, GWL_EXSTYLE, style);
            }
            let flags = SWP_NOACTIVATE;
            SetWindowPos(
                self.hwnd,
                HWND_NOTOPMOST,
                origin.0 as i32,
                origin.1 as i32,
                w as i32,
                h as i32,
                flags,
            );
            let z = match self.cfg.z_order {
                ZOrder::Normal => HWND_TOP,
                ZOrder::Front => HWND_TOPMOST,
                ZOrder::Desktop => HWND_BOTTOM,
            };
            SetWindowPos(self.hwnd, z, 0, 0, 0, 0, flags | SWP_NOMOVE | SWP_NOSIZE);
            if self.cfg.enabled {
                ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
        }
    }
}
