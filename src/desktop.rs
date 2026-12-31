//! Finding the place behind the desktop icons, and which screens are covered.

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgnIndirect, DeleteObject, EnumDisplayMonitors, GetMonitorInfoW,
    GetRegionData, HDC, HMONITOR, HRGN, MONITORINFO, RGN_DIFF, RGNDATAHEADER,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GWL_EXSTYLE, GetClassNameW,
    GetLayeredWindowAttributes, GetWindowLongPtrW, IsIconic, IsWindowVisible, LWA_ALPHA,
    LWA_COLORKEY, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WS_EX_LAYERED, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TRANSPARENT,
};
use windows::core::{BOOL, w};

#[derive(Clone, Copy)]
pub struct Host {
    pub parent: HWND,
    /// Set on Windows 11 24H2 and later: the wallpaper goes directly below this.
    pub icons: Option<HWND>,
}

fn ex_style(window: HWND) -> u32 {
    unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 }
}

fn find_host() -> Option<Host> {
    unsafe {
        let progman = FindWindowW(w!("Progman"), None).ok()?;
        let icons = FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None).ok();
        let worker = FindWindowExW(Some(progman), None, w!("WorkerW"), None).ok();
        if ex_style(progman) & WS_EX_NOREDIRECTIONBITMAP.0 != 0
            && icons.is_some()
            && worker.is_some()
        {
            return Some(Host {
                parent: progman,
                icons,
            });
        }
        // Before 24H2: the WorkerW that follows the window holding the icons.
        let mut top = None;
        while let Ok(window) = FindWindowExW(None, top, None, None) {
            if FindWindowExW(Some(window), None, w!("SHELLDLL_DefView"), None).is_ok() {
                let parent = FindWindowExW(None, Some(window), w!("WorkerW"), None).ok()?;
                return Some(Host {
                    parent,
                    icons: None,
                });
            }
            top = Some(window);
        }
        None
    }
}

pub fn host() -> Option<Host> {
    find_host().or_else(|| unsafe {
        // Undocumented, used by all live wallpaper programs: makes Explorer
        // create the layer behind the icons.
        let progman = FindWindowW(w!("Progman"), None).ok()?;
        SendMessageTimeoutW(
            progman,
            0x052C,
            WPARAM(0xD),
            LPARAM(1),
            SMTO_ABORTIFHUNG,
            1000,
            None,
        );
        find_host()
    })
}

#[derive(Clone, Copy)]
pub struct Screen {
    pub area: RECT,
    /// Without the taskbar.
    work: RECT,
}

pub fn screens() -> Vec<Screen> {
    unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            if GetMonitorInfoW(monitor, &mut info).as_bool() {
                (*(out.0 as *mut Vec<Screen>)).push(Screen {
                    area: info.rcMonitor,
                    work: info.rcWork,
                });
            }
        }
        true.into()
    }
    let mut found: Vec<Screen> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(add), LPARAM(&raw mut found as isize));
    }
    // The main screen starts at 0, 0; the order of the others stays the same too.
    found.sort_by_key(|s| {
        let a = s.area;
        ((a.left, a.top) != (0, 0), a.left, a.top)
    });
    found
}

/// Sizes in real pixels, also on scaled screens.
pub fn real_pixels() -> windows::core::Result<()> {
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
}

/// Width and height of each screen, in the order `play` uses them.
pub fn screen_sizes() -> Vec<(usize, usize)> {
    let size = |s: &Screen| {
        let a = s.area;
        ((a.right - a.left) as usize, (a.bottom - a.top) as usize)
    };
    screens().iter().map(size).collect()
}

pub fn print_screens() -> Result<(), Box<dyn std::error::Error>> {
    real_pixels()?;
    for (w, h) in screen_sizes() {
        println!("{w} {h}");
    }
    Ok(())
}

/// True for windows that hide what is behind them.
fn hides(window: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool() {
            return false;
        }
        let style = ex_style(window);
        if style & WS_EX_TRANSPARENT.0 != 0 {
            return false;
        }
        if style & WS_EX_LAYERED.0 != 0 {
            let (mut alpha, mut flags) = (0u8, Default::default());
            if GetLayeredWindowAttributes(window, None, Some(&mut alpha), Some(&mut flags)).is_err()
                || flags & LWA_COLORKEY == LWA_COLORKEY
                || (flags & LWA_ALPHA == LWA_ALPHA && alpha < 255)
            {
                return false;
            }
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
        if cloaked != 0 {
            return false;
        }
        let mut name = [0u16; 32];
        let length = GetClassNameW(window, &mut name).max(0) as usize;
        let name = String::from_utf16_lossy(&name[..length]);
        ![
            "Progman",
            "WorkerW",
            "Shell_TrayWnd",
            "Shell_SecondaryTrayWnd",
        ]
        .contains(&&*name)
    }
}

fn region_area(region: HRGN) -> i64 {
    unsafe {
        let size = GetRegionData(region, 0, None);
        // u32 keeps the buffer aligned for the header and the rectangles.
        let mut buffer = vec![0u32; size.div_ceil(4) as usize];
        if size == 0 || GetRegionData(region, size, Some(buffer.as_mut_ptr().cast())) == 0 {
            return i64::MAX; // unknown counts as visible
        }
        let header = &*buffer.as_ptr().cast::<RGNDATAHEADER>();
        let first = buffer
            .as_ptr()
            .byte_add(size_of::<RGNDATAHEADER>())
            .cast::<RECT>();
        std::slice::from_raw_parts(first, header.nCount as usize)
            .iter()
            .map(area)
            .sum()
    }
}

fn area(r: &RECT) -> i64 {
    i64::from(r.right - r.left) * i64::from(r.bottom - r.top)
}

/// For each screen: is nothing of the desktop visible? Less than 0.5 % left
/// counts as covered, snapped windows leave hairlines between them.
pub fn covered(screens: &[Screen]) -> Vec<bool> {
    unsafe extern "system" fn subtract(window: HWND, regions: LPARAM) -> BOOL {
        unsafe {
            if hides(window) {
                let mut r = RECT::default();
                let size = size_of::<RECT>() as u32;
                let bounds = (&raw mut r).cast();
                if DwmGetWindowAttribute(window, DWMWA_EXTENDED_FRAME_BOUNDS, bounds, size).is_ok()
                {
                    let shape = CreateRectRgnIndirect(&r);
                    for region in &*(regions.0 as *const Vec<HRGN>) {
                        CombineRgn(Some(*region), Some(*region), Some(shape), RGN_DIFF);
                    }
                    let _ = DeleteObject(shape.into());
                }
            }
        }
        true.into()
    }
    unsafe {
        let regions: Vec<HRGN> = screens
            .iter()
            .map(|s| CreateRectRgnIndirect(&s.work))
            .collect();
        let _ = EnumWindows(Some(subtract), LPARAM(&raw const regions as isize));
        let left = regions.into_iter().zip(screens).map(|(region, screen)| {
            let visible = region_area(region);
            let _ = DeleteObject(region.into());
            visible.saturating_mul(200) < area(&screen.work)
        });
        left.collect()
    }
}
