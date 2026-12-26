//! The window frame: the window draws its own title bar, and Windows keeps doing the rest, with
//! resize edges, shadow, rounded corners, snap layouts and the system menu.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, ScreenToClient,
};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::{ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, APPBARDATA};
use windows::Win32::UI::Shell::{ABM_GETAUTOHIDEBAREX, SHAppBarMessage};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::layout::{Layout, MINIMUM, Part};

/// The thickness of the resize edge, in pixels.
fn edge(window: HWND) -> i32 {
    // SAFETY: plain queries of the window's screen.
    unsafe {
        let dpi = GetDpiForWindow(window);

        GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
    }
}

pub fn monitor(window: HWND) -> MONITORINFO {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };

    // SAFETY: the structure carries its size. A nearest monitor always exists.
    unsafe {
        let nearest = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        let _ = GetMonitorInfoW(nearest, &mut info);
    }

    info
}

/// The size of a window whose client area is `width` by `height` pixels: only the left, right and
/// bottom resize edges are outside of it.
pub fn outer(window: HWND, width: i32, height: i32) -> (i32, i32) {
    let edge = edge(window);

    (width + 2 * edge, height + edge)
}

/// Answers WM_NCCALCSIZE for a window with its usual style.
///
/// # Safety
/// `wparam` and `lparam` must be those of that message, with `wparam` not zero.
pub unsafe fn client_area(window: HWND, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: with a nonzero `wparam`, `lparam` points to the parameters, which may be changed.
    unsafe {
        let parameters = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
        let top = parameters.rgrc[0].top;
        DefWindowProcW(window, WM_NCCALCSIZE, wparam, lparam);
        // Everything above the client area goes: the client area gets the title bar.
        parameters.rgrc[0].top = top;

        if IsZoomed(window).as_bool() {
            // A maximized window reaches past its screen by the resize edge.
            parameters.rgrc[0].top += edge(window);
            leave_room_for_taskbar(window, &mut parameters.rgrc[0]);
        }
    }

    LRESULT(0)
}

/// A taskbar that hides itself only comes back when the mouse reaches the edge of the screen, which
/// a window that covers that edge would take.
fn leave_room_for_taskbar(window: HWND, area: &mut RECT) {
    let screen = monitor(window).rcMonitor;

    for side in [ABE_LEFT, ABE_TOP, ABE_RIGHT, ABE_BOTTOM] {
        let mut bar = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            uEdge: side,
            rc: screen,
            ..Default::default()
        };

        // SAFETY: the structure carries its size.
        if unsafe { SHAppBarMessage(ABM_GETAUTOHIDEBAREX, &mut bar) } == 0 {
            continue;
        }

        match side {
            ABE_LEFT => area.left += 2,
            ABE_TOP => area.top += 2,
            ABE_RIGHT => area.right -= 2,
            _ => area.bottom -= 2,
        }
    }
}

/// Answers WM_NCHITTEST: which part of the window is under the mouse.
pub fn hit(window: HWND, lparam: LPARAM, layout: &Layout, full_screen: bool) -> LRESULT {
    let mut point = POINT {
        x: i32::from(lparam.0 as i16),
        y: i32::from((lparam.0 >> 16) as i16),
    };

    if !full_screen {
        // SAFETY: passes the message on unchanged.
        let usual = unsafe { DefWindowProcW(window, WM_NCHITTEST, WPARAM(0), lparam) };

        if usual.0 != HTCLIENT as isize {
            return usual;
        }
    }

    let mut client = RECT::default();
    // SAFETY: both are writable and the window is live.
    let (dpi, maximized) = unsafe {
        let _ = ScreenToClient(window, &mut point);
        let _ = GetClientRect(window, &mut client);

        (GetDpiForWindow(window) as f32, IsZoomed(window).as_bool())
    };
    let edge = edge(window);

    if !full_screen && !maximized && point.y < edge {
        let code = if point.x < 2 * edge {
            HTTOPLEFT
        } else if point.x >= client.right - 2 * edge {
            HTTOPRIGHT
        } else {
            HTTOP
        };

        return LRESULT(code as isize);
    }

    let (x, y) = (point.x as f32 * 96.0 / dpi, point.y as f32 * 96.0 / dpi);
    let code = match layout.at(x, y) {
        Some(Part::Minimize) => HTMINBUTTON,
        // Tells Windows 11 where to show its snap layouts.
        Some(Part::Maximize) => HTMAXBUTTON,
        Some(Part::Close) => HTCLOSE,
        None if layout.title.contains(x, y) && !full_screen => HTCAPTION,
        _ => HTCLIENT,
    };

    LRESULT(code as isize)
}

/// Keeps the window from getting smaller than its controls need.
///
/// # Safety
/// `lparam` must be that of WM_GETMINMAXINFO.
pub unsafe fn limits(window: HWND, lparam: LPARAM) {
    // SAFETY: for this message `lparam` points to a MINMAXINFO.
    unsafe {
        let scale = GetDpiForWindow(window) as f32 / 96.0;
        let (width, height) = outer(
            window,
            (MINIMUM.0 * scale) as i32,
            (MINIMUM.1 * scale) as i32,
        );
        let limits = &mut *(lparam.0 as *mut MINMAXINFO);
        limits.ptMinTrackSize = POINT {
            x: width,
            y: height,
        };
    }
}

/// The client size that shows a picture of `width` by `height` pixels: its own, made smaller to fit
/// into 80% of `room`, and no smaller than `minimum`.
fn fitting(picture: (u32, u32), room: (i32, i32), minimum: (i32, i32)) -> (i32, i32) {
    let (width, height) = (f64::from(picture.0), f64::from(picture.1));
    let scale = (f64::from(room.0) * 0.8 / width)
        .min(f64::from(room.1) * 0.8 / height)
        .min(1.0);

    (
        ((width * scale).round() as i32).max(minimum.0),
        ((height * scale).round() as i32).max(minimum.1),
    )
}

/// Sizes the window around its middle so that it shows the picture, within the screen.
pub fn fit_picture(window: HWND, picture: (u32, u32)) {
    if picture.0 == 0 || picture.1 == 0 {
        return;
    }

    let work = monitor(window).rcWork;
    let mut now = RECT::default();

    // SAFETY: `now` is writable and the window is live.
    unsafe {
        let _ = GetWindowRect(window, &mut now);
        let scale = GetDpiForWindow(window) as f32 / 96.0;
        let (width, height) = fitting(
            picture,
            (work.right - work.left, work.bottom - work.top),
            ((MINIMUM.0 * scale) as i32, (MINIMUM.1 * scale) as i32),
        );
        let (width, height) = outer(window, width, height);
        let left = ((now.left + now.right - width) / 2)
            .min(work.right - width)
            .max(work.left);
        let top = ((now.top + now.bottom - height) / 2)
            .min(work.bottom - height)
            .max(work.top);

        SetWindowPos(
            window,
            None,
            left,
            top,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_shows_the_picture_at_its_size_or_fits_the_screen() {
        let fit = |width, height| fitting((width, height), (3840, 2100), (540, 300));

        assert_eq!(fit(1920, 1080), (1920, 1080));
        assert_eq!(fit(3840, 2160), (2987, 1680));
        assert_eq!(fit(320, 240), (540, 300));
    }
}
