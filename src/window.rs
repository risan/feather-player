//! The window, its keys, full screen and dropped files.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, BeginPaint, EndPaint, GetMonitorInfoW, GetStockObject, HBRUSH,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, PAINTSTRUCT, UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem,
    GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RIGHT, VK_SPACE, VK_UP,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Result, w};

use crate::player::{Session, Settings};
use crate::render::{DEVICE_LOST, Renderer};
use crate::selftest::SelfTest;
use crate::sys::{self, SECOND};
use crate::video::Gpu;

const SEEK_STEP: f64 = 5.0;
const VOLUME_STEP: f32 = 0.05;
const TEST_TIMER: usize = 1;
/// Milliseconds between two steps of the self test.
const TEST_PERIOD: u32 = 15;

pub struct Options {
    pub file: Option<PathBuf>,
    pub test: Option<SelfTest>,
}

struct App {
    window: HWND,
    renderer: RefCell<Option<Renderer>>,
    gpu: RefCell<Option<Gpu>>,
    session: RefCell<Option<Session>>,
    volume: Cell<f32>,
    muted: Cell<bool>,
    /// The style and place of the window before full screen.
    windowed: Cell<Option<(isize, WINDOWPLACEMENT)>>,
    test: RefCell<Option<SelfTest>>,
    recovered: Cell<Option<i64>>,
    exit_code: Cell<i32>,
}

impl App {
    fn size(&self) -> (u32, u32) {
        let mut area = RECT::default();
        // SAFETY: `area` is writable.
        unsafe { GetClientRect(self.window, &mut area).ok() };

        (area.right.max(0) as u32, area.bottom.max(0) as u32)
    }

    fn dpi(&self) -> f32 {
        // SAFETY: the window is live.
        unsafe { GetDpiForWindow(self.window) as f32 }
    }

    /// Starts the graphics device and the render thread when the first file is opened.
    fn start_renderer(&self) -> Result<()> {
        if self.renderer.borrow().is_some() {
            return Ok(());
        }

        let gpu = Gpu::new()?;
        let copy = Gpu {
            device: gpu.device.clone(),
            context: gpu.context.clone(),
        };
        let renderer = Renderer::start(self.window, copy, self.size(), self.dpi())?;
        *self.gpu.borrow_mut() = Some(gpu);
        *self.renderer.borrow_mut() = Some(renderer);

        Ok(())
    }

    fn try_open(&self, path: &Path) -> Result<()> {
        self.start_renderer()?;
        // The old file stops before the new one starts, so that only one plays.
        let old = self.session.borrow_mut().take();
        drop(old);

        let renderer = self.renderer.borrow();
        let gpu = self.gpu.borrow();
        let (Some(renderer), Some(gpu)) = (renderer.as_ref(), gpu.as_ref()) else {
            return Ok(());
        };
        let settings = Settings {
            volume: self.volume.get(),
            muted: self.muted.get(),
            speed: 1.0,
            cover_size: 0,
            record: self.test.borrow().is_some(),
        };
        let session = Session::start(path, &gpu.device, renderer.wake(), settings)?;
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        renderer.play(session.shared.clone(), name.clone());
        *self.session.borrow_mut() = Some(session);

        // SAFETY: the window is live and the text outlives the call.
        unsafe { SetWindowTextW(self.window, &HSTRING::from(format!("{name} - Wren"))).ok() };

        Ok(())
    }

    fn open(&self, path: &Path) {
        let Err(error) = self.try_open(path) else {
            return;
        };

        if self.test.borrow().is_some() {
            println!("message text={}", error.message());
            self.exit_code.set(2);
            // SAFETY: the window is live.
            unsafe { PostMessageW(Some(self.window), WM_CLOSE, WPARAM(0), LPARAM(0)).ok() };
            return;
        }

        // SAFETY: the window is live and the texts outlive the call.
        unsafe {
            MessageBoxW(
                Some(self.window),
                &HSTRING::from(format!(
                    "The graphics device cannot be used.\n{}",
                    error.message()
                )),
                w!("Wren"),
                MB_ICONERROR,
            )
        };
    }

    /// Builds the device and the playback again after the driver reset the graphics card.
    fn recover(&self) {
        let now = sys::now();

        // A device that fails again at once would otherwise be rebuilt for ever.
        let again = self
            .recovered
            .replace(Some(now))
            .is_some_and(|before| now - before < 10 * SECOND as i64);
        let file = self.session.borrow().as_ref().map(|session| {
            let state = session.shared.state();
            (session.path.clone(), state.position(), state.paused)
        });

        let session = self.session.borrow_mut().take();
        drop(session);
        let renderer = self.renderer.borrow_mut().take();
        drop(renderer);
        self.gpu.borrow_mut().take();

        if again {
            // SAFETY: the window is live.
            unsafe {
                SetWindowTextW(self.window, w!("The graphics device stopped - Wren")).ok();
            }

            // Nothing plays any more, so a test would wait for ever.
            if let Some(test) = self.test.borrow_mut().as_mut() {
                println!("message text=The graphics device stopped");
                test.closed();
                self.exit_code.set(2);
                // SAFETY: the window is live.
                unsafe { PostMessageW(Some(self.window), WM_CLOSE, WPARAM(0), LPARAM(0)).ok() };
            }

            return;
        }

        if let Some((path, position, paused)) = file {
            self.open(&path);

            if let Some(session) = self.session.borrow().as_ref() {
                session.seek_to(position);

                if paused {
                    session.toggle_pause();
                }
            }
        }
    }

    fn change_volume(&self, step: f32) {
        // Turning the knob ends mute.
        self.volume.set((self.volume.get() + step).clamp(0.0, 1.0));
        self.muted.set(false);
        self.apply_volume();
    }

    fn apply_volume(&self) {
        if let Some(session) = self.session.borrow().as_ref() {
            session.set_volume(self.volume.get(), self.muted.get());
        }
    }

    fn toggle_full_screen(&self) {
        // SAFETY: the window is live, and both structures carry their size.
        unsafe {
            if let Some((style, placement)) = self.windowed.take() {
                SetWindowLongPtrW(self.window, GWL_STYLE, style);
                SetWindowPlacement(self.window, &placement).ok();
                SetWindowPos(
                    self.window,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
                )
                .ok();
                return;
            }

            let mut placement = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            let mut monitor = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let nearest = MonitorFromWindow(self.window, MONITOR_DEFAULTTONEAREST);

            if GetWindowPlacement(self.window, &mut placement).is_err()
                || !GetMonitorInfoW(nearest, &mut monitor).as_bool()
            {
                return;
            }

            let style = GetWindowLongPtrW(self.window, GWL_STYLE);
            self.windowed.set(Some((style, placement)));
            SetWindowLongPtrW(
                self.window,
                GWL_STYLE,
                style & !(WS_OVERLAPPEDWINDOW.0 as isize),
            );
            let area = monitor.rcMonitor;
            SetWindowPos(
                self.window,
                Some(HWND_TOP),
                area.left,
                area.top,
                area.right - area.left,
                area.bottom - area.top,
                SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
            )
            .ok();
        }
    }

    fn key(&self, key: u16, repeated: bool) {
        match key {
            k if k == VK_SPACE.0 && !repeated => {
                if let Some(session) = self.session.borrow().as_ref() {
                    session.toggle_pause();
                }
            }
            k if k == VK_LEFT.0 || k == VK_RIGHT.0 => {
                if let Some(session) = self.session.borrow().as_ref() {
                    let step = if k == VK_LEFT.0 {
                        -SEEK_STEP
                    } else {
                        SEEK_STEP
                    };
                    session.seek_by(step);
                }
            }
            k if k == VK_UP.0 => self.change_volume(VOLUME_STEP),
            k if k == VK_DOWN.0 => self.change_volume(-VOLUME_STEP),
            k if k == u16::from(b'M') && !repeated => {
                self.muted.set(!self.muted.get());
                self.apply_volume();
            }
            k if k == u16::from(b'F') && !repeated => self.toggle_full_screen(),
            k if k == VK_ESCAPE.0 && self.windowed.get().is_some() => self.toggle_full_screen(),
            _ => {}
        }
    }

    fn drop_files(&self, files: HDROP) {
        // SAFETY: `files` is the handle of this drop message, finished once. The second query gets
        // a buffer of the length that the first one returned, plus the NUL.
        let path = unsafe {
            let length = DragQueryFileW(files, 0, None) as usize;
            let mut name = vec![0; length + 1];
            DragQueryFileW(files, 0, Some(&mut name));
            DragFinish(files);
            name.truncate(length);

            PathBuf::from(
                <std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&name),
            )
        };

        self.open(&path);
    }

    fn test_step(&self) {
        let done = {
            let session = self.session.borrow();

            match (self.test.borrow_mut().as_mut(), session.as_ref()) {
                (Some(test), Some(session)) => test.step(session),
                _ => None,
            }
        };

        if let Some(code) = done {
            self.exit_code.set(code);
            // SAFETY: the window is live.
            unsafe { DestroyWindow(self.window).ok() };
        }
    }

    fn message(&self, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match message {
            WM_SIZE => {
                if let Some(renderer) = self.renderer.borrow().as_ref() {
                    renderer.resize(self.size(), self.dpi());
                }
            }
            // The renderer draws the whole window, so erasing it first would only flicker.
            WM_ERASEBKGND if self.renderer.borrow().is_some() => return Some(LRESULT(1)),
            WM_PAINT => {
                let renderer = self.renderer.borrow();
                let renderer = renderer.as_ref()?;
                let mut paint = PAINTSTRUCT::default();
                // SAFETY: the window is live. The pair only marks it as painted.
                unsafe {
                    BeginPaint(self.window, &mut paint);
                    EndPaint(self.window, &paint).ok().ok();
                }
                renderer.redraw();
            }
            WM_DPICHANGED => {
                // SAFETY: for this message `lparam` points to the RECT that Windows suggests.
                unsafe {
                    let area = *(lparam.0 as *const RECT);
                    SetWindowPos(
                        self.window,
                        None,
                        area.left,
                        area.top,
                        area.right - area.left,
                        area.bottom - area.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    )
                    .ok();
                }
            }
            WM_KEYDOWN => self.key(wparam.0 as u16, lparam.0 & (1 << 30) != 0),
            WM_LBUTTONDBLCLK => self.toggle_full_screen(),
            WM_DROPFILES => self.drop_files(HDROP(wparam.0 as *mut _)),
            WM_TIMER if wparam.0 == TEST_TIMER => self.test_step(),
            DEVICE_LOST => self.recover(),
            WM_DESTROY => {
                // Says so when the test is not over.
                if let Some(test) = self.test.borrow_mut().as_mut() {
                    test.closed();
                }

                // The threads stop while the window still exists, because the renderer draws in it.
                let session = self.session.borrow_mut().take();
                drop(session);
                let renderer = self.renderer.borrow_mut().take();
                drop(renderer);
                // SAFETY: ends the message loop of this thread.
                unsafe { PostQuitMessage(0) };
            }
            _ => return None,
        }

        Some(LRESULT(0))
    }
}

unsafe extern "system" fn window_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: the pointer is null or the App that `run` set, which lives until after the message
    // loop. Every field that changes is in a Cell or RefCell, so a shared reference is enough even
    // when a message arrives while another is handled.
    let app = unsafe { (GetWindowLongPtrW(window, GWLP_USERDATA) as *const App).as_ref() };

    if let Some(result) = app.and_then(|app| app.message(message, wparam, lparam)) {
        return result;
    }

    // SAFETY: passes the message on unchanged.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

fn create_window() -> Result<HWND> {
    // SAFETY: the class name and the procedure stay valid for the life of the process.
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).ok();
        let instance = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(window_procedure),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            lpszClassName: w!("Wren"),
            ..Default::default()
        };
        RegisterClassW(&class);

        let dpi = GetDpiForSystem();
        let mut area = RECT {
            left: 0,
            top: 0,
            right: (960 * dpi / 96) as i32,
            bottom: (540 * dpi / 96) as i32,
        };
        AdjustWindowRectExForDpi(
            &mut area,
            WS_OVERLAPPEDWINDOW,
            false,
            WINDOW_EX_STYLE(0),
            dpi,
        )?;

        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("Wren"),
            w!("Wren"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            area.right - area.left,
            area.bottom - area.top,
            None,
            None,
            Some(instance),
            None,
        )
    }
}

/// Runs the player until its window closes, and returns the exit code of the process.
pub fn run(options: Options) -> Result<i32> {
    let window = create_window()?;
    let testing = options.test.is_some();
    let app = Box::new(App {
        window,
        renderer: RefCell::new(None),
        gpu: RefCell::new(None),
        session: RefCell::new(None),
        volume: Cell::new(1.0),
        // The self test plays at no volume, without touching the volume that Windows remembers.
        muted: Cell::new(testing),
        windowed: Cell::new(None),
        test: RefCell::new(options.test),
        recovered: Cell::new(None),
        // A test that does not get to its end has failed.
        exit_code: Cell::new(i32::from(testing)),
    });

    // SAFETY: `app` outlives the window: it is dropped after the message loop has ended.
    unsafe {
        SetWindowLongPtrW(window, GWLP_USERDATA, &raw const *app as isize);
        DragAcceptFiles(window, true);
        // The self test must not take the focus from the user.
        let show = if testing {
            SW_SHOWNOACTIVATE
        } else {
            SW_SHOWDEFAULT
        };
        let _ = ShowWindow(window, show);
        let _ = UpdateWindow(window);
    }

    if testing {
        // SAFETY: the window is live.
        unsafe { SetTimer(Some(window), TEST_TIMER, TEST_PERIOD, None) };
    }

    if let Some(file) = &options.file {
        app.open(file);
    }

    let mut message = MSG::default();

    // SAFETY: `message` is writable.
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }

    Ok(app.exit_code.get())
}
