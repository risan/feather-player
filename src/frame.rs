//! The window frame: the window draws its own title bar, and Windows keeps doing the rest, with
//! resize edges, shadow, rounded corners, snap layouts and the system menu.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO,
    MonitorFromPoint, MonitorFromWindow, ScreenToClient,
};
use windows::Win32::System::Threading::{GetStartupInfoW, STARTF_USESHOWWINDOW, STARTUPINFOW};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::{ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, APPBARDATA};
use windows::Win32::UI::Shell::{ABM_GETAUTOHIDEBAREX, SHAppBarMessage};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::layout::{Layout, MINIMUM, Part, TITLE_HEIGHT};
use crate::memory::Place;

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

/// The point in the two halves of the parameter of a mouse message.
pub fn point(lparam: LPARAM) -> POINT {
    POINT {
        x: i32::from(lparam.0 as i16),
        y: i32::from((lparam.0 >> 16) as i16),
    }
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

/// Whether the window stays above the others.
pub fn is_on_top(window: HWND) -> bool {
    // SAFETY: the window is live.
    let style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) };

    style as u32 & WS_EX_TOPMOST.0 != 0
}

pub fn set_on_top(window: HWND, on: bool) {
    let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };

    // SAFETY: the window is live.
    unsafe {
        SetWindowPos(
            window,
            Some(after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
        .ok()
    };
}

/// Answers WM_NCHITTEST: which part of the window is under the mouse.
pub fn hit(window: HWND, lparam: LPARAM, layout: &Layout, full_screen: bool) -> LRESULT {
    let mut point = point(lparam);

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

fn placement(window: HWND) -> Option<WINDOWPLACEMENT> {
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: the structure carries its size.
    unsafe { GetWindowPlacement(window, &mut placement) }.ok()?;

    Some(placement)
}

/// The style and the place of a window before it filled the screen.
#[derive(Clone, Copy)]
pub struct Windowed {
    style: isize,
    placement: WINDOWPLACEMENT,
}

impl Windowed {
    pub fn of(window: HWND) -> Option<Windowed> {
        Some(Windowed {
            // SAFETY: the window is live.
            style: unsafe { GetWindowLongPtrW(window, GWL_STYLE) },
            placement: placement(window)?,
        })
    }

    /// Fills the screen with the window, which looked like this. It sends messages to the window.
    pub fn fill_screen(&self, window: HWND) {
        let area = monitor(window).rcMonitor;

        // SAFETY: the window is live.
        unsafe {
            SetWindowLongPtrW(
                window,
                GWL_STYLE,
                self.style & !(WS_OVERLAPPEDWINDOW.0 as isize),
            );
            SetWindowPos(
                window,
                Some(HWND_TOP),
                area.left,
                area.top,
                area.right - area.left,
                area.bottom - area.top,
                SWP_NOOWNERZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )
            .ok();
        }
    }

    /// Makes the window what it was. It sends messages to the window.
    pub fn restore(&self, window: HWND) {
        // SAFETY: the window is live, and the structure carries its size.
        unsafe {
            SetWindowLongPtrW(window, GWL_STYLE, self.style);
            SetWindowPlacement(window, &self.placement).ok();
            SetWindowPos(
                window,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )
            .ok();
        }
    }
}

/// Where the window is when it is not maximized or full screen. `windowed` is how it was before
/// full screen.
pub fn place(window: HWND, windowed: Option<Windowed>) -> Option<Place> {
    let placement = match windowed {
        Some(windowed) => windowed.placement,
        None => placement(window)?,
    };
    let area = placement.rcNormalPosition;
    let command = placement.showCmd;
    // A minimized window remembers that it was maximized before.
    let maximized = command == SW_SHOWMAXIMIZED.0 as u32
        || command == SW_SHOWMINIMIZED.0 as u32 && placement.flags.contains(WPF_RESTORETOMAXIMIZED);

    Some(Place {
        left: area.left,
        top: area.top,
        width: area.right - area.left,
        height: area.bottom - area.top,
        sized: false,
        maximized,
    })
}

/// Puts a hidden window where it was, unless its title bar would be on no screen now. Without a size
/// of the user's own, its middle goes where the middle was.
pub fn restore(window: HWND, place: Place) {
    // A screen with another scaling changes the size as the window gets there, so it is set again.
    for _ in 0..2 {
        let mut now = RECT::default();
        // SAFETY: `now` is writable and the window is live.
        let (scale, _) = unsafe {
            (
                GetDpiForWindow(window) as f32 / 96.0,
                GetWindowRect(window, &mut now),
            )
        };
        let (width, height) = match place.sized {
            true => (place.width, place.height),
            false => (now.right - now.left, now.bottom - now.top),
        };
        let left = place.left + (place.width - width) / 2;
        let top = place.top + (place.height - height) / 2;
        let title = POINT {
            x: left + width / 2,
            y: top + (TITLE_HEIGHT * scale / 2.0) as i32,
        };
        let placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            showCmd: SW_HIDE.0 as u32,
            rcNormalPosition: RECT {
                left,
                top,
                right: left + width,
                bottom: top + height,
            },
            ..Default::default()
        };

        // SAFETY: the window is live and the structure carries its size.
        unsafe {
            if MonitorFromPoint(title, MONITOR_DEFAULTTONULL).is_invalid() {
                return;
            }

            SetWindowPlacement(window, &placement).ok();
        }
    }
}

/// Whether whoever started the process left it to the window how to show itself. One that asked for
/// a window without the focus, or a minimized one, gets no maximized one.
pub fn may_maximize() -> bool {
    let mut startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: the structure carries its size.
    unsafe { GetStartupInfoW(&mut startup) };
    let asked = SHOW_WINDOW_CMD(i32::from(startup.wShowWindow));

    !startup.dwFlags.contains(STARTF_USESHOWWINDOW)
        || [SW_SHOWNORMAL, SW_SHOWDEFAULT, SW_SHOWMAXIMIZED].contains(&asked)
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
