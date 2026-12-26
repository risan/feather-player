//! The window: its life, the files that it opens, and what it tells the renderer to draw. The mouse
//! is handled in `window/mouse.rs`, and what keys and controls do in `window/commands.rs`.

mod commands;
mod mouse;
mod query;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, BeginPaint, EndPaint, GetStockObject, HBRUSH, PAINTSTRUCT, ScreenToClient,
    UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VIRTUAL_KEY, VK_CONTROL, VK_RETURN, VK_SHIFT,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, Result, w};

use crate::frame;
use crate::input::{self, Command};
use crate::layout::{self, Kind, Layout, Part, Shape};
use crate::paint::{Files, View};
use crate::player::{Session, Settings};
use crate::playlist::{self, Playlist};
use crate::render::{DEVICE_LOST, Renderer, STATE_CHANGED, kind};
use crate::selftest::SelfTest;
use crate::shell;
use crate::sys::{self, SECOND};
use crate::video::Gpu;

/// The message that says that a folder was read.
const FOLDER_READ: u32 = WM_APP + 2;
const TEST_TIMER: usize = 1;
/// Hides the controls of a video.
const IDLE_TIMER: usize = 2;
const TOOLTIP_TIMER: usize = 3;
const LABEL_TIMER: usize = 4;
/// Jumps to where the seek bar was dragged, when the last jump was too recent.
const DRAG_TIMER: usize = 5;
/// Milliseconds between two steps of the self test.
const TEST_PERIOD: u32 = 15;
const WM_MOUSELEAVE: u32 = 0x02a3;

pub struct Options {
    pub file: Option<PathBuf>,
    pub test: Option<SelfTest>,
    /// The speed to play at.
    pub speed: f64,
}

/// What the mouse button is held down on.
#[derive(Clone, Copy)]
enum Grab {
    /// Where the seek bar is dragged to, and when the last jump was.
    Seek {
        fraction: f64,
        sought: i64,
    },
    Volume,
    Button,
    /// The picture, where it was pressed, and whether letting go plays or pauses.
    Picture {
        x: f32,
        y: f32,
        click: bool,
    },
}

#[derive(Default)]
struct Ui {
    list: bool,
    scroll: f32,
    list_hover: Option<usize>,
    list_focus: Option<usize>,
    /// The height of the window before the list made it taller.
    grown_from: Option<i32>,
    hover: Option<Part>,
    pressed: Option<Part>,
    focus: Option<Part>,
    pointer: (f32, f32),
    grab: Option<Grab>,
    /// The mouse moved over the window less than 2 seconds ago.
    moved: bool,
    /// The right click menu is open.
    context: bool,
    menu: Option<usize>,
    tooltip: Option<Part>,
    label: Option<String>,
    time_left: bool,
    /// The controls are wanted, as last told to the renderer.
    shown: bool,
}

/// The folder that was asked for, and its files, once they are read.
type FolderAnswer = Arc<Mutex<Option<(u64, Vec<PathBuf>)>>>;

struct App {
    window: HWND,
    renderer: RefCell<Option<Renderer>>,
    gpu: RefCell<Option<Gpu>>,
    session: RefCell<Option<Session>>,
    playlist: RefCell<Playlist>,
    /// The names of the playlist, as they are drawn.
    files: RefCell<Arc<Files>>,
    /// Counts what was opened, so that a folder that answers late is dropped.
    asked: Cell<u64>,
    answer: FolderAnswer,
    /// The folder that is being read is to be played, not only listed.
    play_folder: Cell<bool>,
    ui: RefCell<Ui>,
    volume: Cell<f32>,
    muted: Cell<bool>,
    speed: Cell<f64>,
    /// The style and place of the window before full screen.
    windowed: Cell<Option<(isize, WINDOWPLACEMENT)>>,
    /// The window has the size that it started with, and may take that of a first video.
    fresh: Cell<bool>,
    /// Windows shows animations.
    animate: Cell<bool>,
    test: RefCell<Option<SelfTest>>,
    recovered: Cell<Option<i64>>,
    exit_code: Cell<i32>,
    /// The number of the message that `scripts/drive.ps1` asks with.
    query: u32,
}

fn animations() -> bool {
    let mut on = BOOL(1);
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL.
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .ok()
    };

    on.as_bool()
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

    fn maximized(&self) -> bool {
        // SAFETY: the window is live.
        unsafe { IsZoomed(self.window).as_bool() }
    }

    fn set_timer(&self, timer: usize, milliseconds: u32) {
        // SAFETY: the window is live.
        unsafe { SetTimer(Some(self.window), timer, milliseconds, None) };
    }

    fn stop_timer(&self, timer: usize) {
        // SAFETY: the window is live. Fails when the timer does not run.
        unsafe { KillTimer(Some(self.window), timer).ok() };
    }

    /// The kind and length of what plays.
    fn playing(&self) -> (Kind, Option<f64>) {
        match self.session.borrow().as_ref() {
            Some(session) => {
                let state = session.shared.state();

                (kind(&state), state.info.and_then(|info| info.duration))
            }
            None => (Kind::Empty, None),
        }
    }

    /// Where everything is now.
    fn layout(&self) -> Layout {
        let (width, height) = self.size();
        let scale = 96.0 / self.dpi();
        let (kind, duration) = self.playing();

        layout::layout(&Shape {
            width: width as f32 * scale,
            height: height as f32 * scale,
            kind,
            duration,
            list: self.ui.borrow().list,
            full_screen: self.windowed.get().is_some(),
        })
    }

    /// Tells the renderer what to draw.
    fn refresh(&self) {
        let (stopped, video) = match self.session.borrow().as_ref() {
            Some(session) => {
                let state = session.shared.state();
                let video = matches!(kind(&state), Kind::Video | Kind::Opening);

                (state.paused || state.ended, video)
            }
            None => (false, false),
        };
        let playlist = self.playlist.borrow();
        let mut ui = self.ui.borrow_mut();
        let shown = !video
            || stopped
            || ui.moved
            || ui.hover.is_some_and(|part| part != Part::List)
            || ui.grab.is_some()
            || ui.context
            || ui.menu.is_some()
            || ui.focus.is_some();
        let cursor = video && shown != ui.shown;
        ui.shown = shown;

        // The controls say it now.
        if shown && video {
            ui.label = None;
        }

        let view = View {
            name: playlist.current().map(playlist::name).unwrap_or_default(),
            full_screen: self.windowed.get().is_some(),
            maximized: self.maximized(),
            files: self.files.borrow().clone(),
            current: playlist.current,
            list: ui.list,
            scroll: ui.scroll,
            list_hover: ui.list_hover,
            list_focus: ui.list_focus,
            shown,
            fade: self.animate.get(),
            hover: ui.hover,
            pressed: ui.pressed,
            focus: ui.focus,
            pointer: ui.pointer.0,
            drag: match ui.grab {
                Some(Grab::Seek { fraction, .. }) => Some(fraction),
                _ => None,
            },
            menu: ui.menu,
            tooltip: ui.tooltip,
            label: ui.label.clone(),
            time_left: ui.time_left,
            volume: self.volume.get(),
            muted: self.muted.get(),
            speed: self.speed.get(),
        };
        drop(ui);
        drop(playlist);

        if let Some(renderer) = self.renderer.borrow().as_ref() {
            renderer.show(view);
        }

        // The cursor goes and comes with the controls, also while the mouse rests.
        if cursor {
            self.set_cursor_if_over();
        }
    }

    /// Starts the graphics device and the render thread.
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

    fn try_play(&self, path: &Path) -> Result<()> {
        self.start_renderer()?;
        // The old file stops before the new one starts, so that only one plays.
        let old = self.session.borrow_mut().take();
        drop(old);

        {
            let renderer = self.renderer.borrow();
            let gpu = self.gpu.borrow();
            let (Some(renderer), Some(gpu)) = (renderer.as_ref(), gpu.as_ref()) else {
                return Ok(());
            };
            let settings = Settings {
                volume: self.volume.get(),
                muted: self.muted.get(),
                speed: self.speed.get(),
                cover_size: (layout::COVER * self.dpi() / 96.0).round() as u32,
                record: self.test.borrow().is_some(),
            };
            let session = Session::start(path, &gpu.device, renderer.wake(), settings)?;
            renderer.play(Some(session.shared.clone()));
            *self.session.borrow_mut() = Some(session);
        }

        let title = HSTRING::from(format!("{} - Wren", playlist::name(path)));
        // SAFETY: the window is live and the text outlives the call.
        unsafe { SetWindowTextW(self.window, &title).ok() };

        Ok(())
    }

    /// Plays one file, without touching the playlist.
    fn play(&self, path: &Path) {
        let Err(error) = self.try_play(path) else {
            return;
        };

        if self.test.borrow().is_some() {
            println!("message text={}", error.message());
            self.exit_code.set(2);
            self.close();
            return;
        }

        self.complain(&error);
    }

    fn complain(&self, error: &windows::core::Error) {
        let text = HSTRING::from(format!(
            "The graphics device cannot be used.\n{}",
            error.message()
        ));

        // SAFETY: the window is live and the texts outlive the call.
        unsafe { MessageBoxW(Some(self.window), &text, w!("Wren"), MB_ICONERROR) };
    }

    fn close(&self) {
        // SAFETY: the window is live.
        unsafe { PostMessageW(Some(self.window), WM_CLOSE, WPARAM(0), LPARAM(0)).ok() };
    }

    /// Plays the file of the playlist at `index`.
    fn start(&self, index: usize) {
        let path = {
            let mut playlist = self.playlist.borrow_mut();
            playlist.current = index;

            playlist.current().map(Path::to_path_buf)
        };
        let Some(path) = path else {
            return;
        };

        {
            let mut ui = self.ui.borrow_mut();
            ui.tooltip = None;
            ui.menu = None;
            ui.label = None;
        }

        self.play(&path);
        self.name_files();
        self.reveal(index);
        self.refresh();
    }

    /// Opens what the user chose: a file, a folder or several files.
    fn open(&self, mut paths: Vec<PathBuf>) {
        let Some(first) = paths.first() else {
            return;
        };

        // The self test is given a file, and asking whether a pipe is a folder would open it.
        if paths.len() == 1 && self.test.borrow().is_none() && first.is_dir() {
            self.read_folder(first.clone(), true);
            return;
        }

        self.asked.set(self.asked.get() + 1);

        if paths.len() > 1 {
            playlist::sort(&mut paths);
        }

        let folder = match paths.as_slice() {
            [only] => only.parent().map(Path::to_path_buf),
            _ => None,
        };
        *self.playlist.borrow_mut() = Playlist::new(paths);
        self.start(0);

        if let Some(folder) = folder {
            self.read_folder(folder, false);
        }
    }

    fn read_folder(&self, folder: PathBuf, play: bool) {
        let asked = self.asked.get() + 1;
        self.asked.set(asked);
        self.play_folder.set(play);
        let answer = self.answer.clone();
        let window = self.window.0 as isize;

        // A folder on a network can take long.
        std::thread::spawn(move || {
            let files = playlist::read_folder(&folder);
            *answer.lock().unwrap_or_else(PoisonError::into_inner) = Some((asked, files));
            let window = HWND(window as *mut _);
            // SAFETY: posting to a window that is gone only fails.
            unsafe { PostMessageW(Some(window), FOLDER_READ, WPARAM(0), LPARAM(0)).ok() };
        });
    }

    fn folder_read(&self) {
        let answer = self
            .answer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some((_, files)) = answer.filter(|(asked, _)| *asked == self.asked.get()) else {
            return;
        };

        if self.play_folder.get() {
            if !files.is_empty() {
                *self.playlist.borrow_mut() = Playlist::new(files);
                self.start(0);
            }

            return;
        }

        self.playlist.borrow_mut().fill(files);
        self.name_files();
        let current = self.playlist.borrow().current;
        self.reveal(current);
        self.refresh();
    }

    fn name_files(&self) {
        let playlist = self.playlist.borrow();
        let parent = playlist.current().and_then(Path::parent);
        // Files that were opened from different places have no folder to name.
        let folder = parent
            .filter(|parent| {
                playlist
                    .files
                    .iter()
                    .all(|file| file.parent() == Some(*parent))
            })
            .map(playlist::name)
            .unwrap_or_default();
        let names = playlist
            .files
            .iter()
            .map(|file| playlist::name(file))
            .collect();
        *self.files.borrow_mut() = Arc::new(Files { folder, names });
    }

    /// Scrolls the list so that the file at `index` is seen.
    fn reveal(&self, index: usize) {
        let Some(list) = self.layout().list else {
            return;
        };
        let count = self.files.borrow().names.len();
        let mut ui = self.ui.borrow_mut();
        ui.scroll = layout::reveal(list, index, ui.scroll, count);
    }

    /// Reacts to what the player found out: the kind of the file, its end or its failure.
    fn state_changed(&self) {
        let found = self.session.borrow().as_ref().map(|session| {
            let state = session.shared.state();
            let size = state.info.map_or((0, 0), |info| info.size);

            (kind(&state), state.ended, size)
        });
        let Some((kind, ended, size)) = found else {
            return;
        };

        // Only a first file sizes the window.
        if kind != Kind::Opening
            && self.fresh.replace(false)
            && kind == Kind::Video
            && self.windowed.get().is_none()
            && !self.maximized()
        {
            frame::fit_picture(self.window, size);
        }

        if kind == Kind::Music && self.windowed.get().is_some() {
            self.toggle_full_screen();
        }

        // The self test plays the one file that it was given.
        if ended && kind == Kind::Music && self.test.borrow().is_none() {
            let next = self.playlist.borrow().after_end(false);

            if let Some(next) = next {
                self.start(next);
            }
        }

        self.refresh();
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
                self.close();
            }

            return;
        }

        if let Some((path, position, paused)) = file {
            self.play(&path);

            if let Some(session) = self.session.borrow().as_ref() {
                session.seek_to(position);

                if paused {
                    session.toggle_pause();
                }
            }
        } else if let Err(error) = self.start_renderer() {
            self.complain(&error);
        }

        self.refresh();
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

    fn timer(&self, timer: usize) {
        if timer == TEST_TIMER {
            self.test_step();
            return;
        }

        self.stop_timer(timer);

        match timer {
            IDLE_TIMER => self.ui.borrow_mut().moved = false,
            TOOLTIP_TIMER => {
                let mut ui = self.ui.borrow_mut();
                ui.tooltip = ui.hover;
            }
            LABEL_TIMER => self.ui.borrow_mut().label = None,
            DRAG_TIMER => self.drag_seek(),
            _ => return,
        }

        self.refresh();
    }

    fn message(&self, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        let full_screen = self.windowed.get().is_some();

        match message {
            WM_NCCALCSIZE if wparam.0 != 0 && !full_screen => {
                // SAFETY: the parameters are those of this message.
                return Some(unsafe { frame::client_area(self.window, wparam, lparam) });
            }
            WM_NCHITTEST => {
                return Some(frame::hit(self.window, lparam, &self.layout(), full_screen));
            }
            // SAFETY: the parameter is that of this message.
            WM_GETMINMAXINFO => unsafe { frame::limits(self.window, lparam) },
            WM_SIZE => {
                if let Some(renderer) = self.renderer.borrow().as_ref() {
                    renderer.resize(self.size(), self.dpi());
                }

                if wparam.0 == SIZE_MAXIMIZED as usize {
                    self.fresh.set(false);
                }

                self.refresh();
            }
            // Sent while the user drags an edge.
            WM_SIZING => {
                self.fresh.set(false);
                self.ui.borrow_mut().grown_from = None;
                return None;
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
            WM_SETTINGCHANGE => {
                self.animate.set(animations());
                return None;
            }
            WM_KEYDOWN => {
                // SAFETY: reads the key state of this thread.
                let held = |key: VIRTUAL_KEY| unsafe { GetKeyState(i32::from(key.0)) < 0 };
                let repeated = lparam.0 & (1 << 30) != 0;
                let key = VIRTUAL_KEY(wparam.0 as u16);
                self.key(key, held(VK_CONTROL), held(VK_SHIFT), repeated);
            }
            // Alt with Enter. Everything else with Alt stays with Windows.
            WM_SYSKEYDOWN if wparam.0 == usize::from(VK_RETURN.0) => {
                self.command(Command::FullScreen);
            }
            // Without this, Alt+Enter would beep.
            WM_SYSCHAR if wparam.0 == usize::from(VK_RETURN.0) => {}
            WM_CHAR => {
                if let Some(command) = char::from_u32(wparam.0 as u32).and_then(input::character) {
                    self.command(command);
                }
            }
            WM_APPCOMMAND => return self.media_key(lparam),
            WM_MOUSEMOVE => self.mouse_move(lparam),
            WM_LBUTTONDOWN => self.mouse_down(lparam, false),
            WM_LBUTTONDBLCLK => self.mouse_down(lparam, true),
            WM_LBUTTONUP => self.mouse_up(lparam),
            WM_CAPTURECHANGED => self.capture_lost(),
            WM_MOUSELEAVE => self.mouse_left(),
            WM_NCMOUSEMOVE => {
                self.title_move(wparam, lparam);
                return None;
            }
            WM_NCMOUSELEAVE => {
                self.mouse_left();
                return None;
            }
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => return self.title_down(wparam),
            WM_NCLBUTTONUP => return self.title_up(wparam),
            WM_MOUSEWHEEL => self.wheel(wparam, lparam),
            WM_CONTEXTMENU => return self.context_menu(lparam),
            WM_SETCURSOR if self.hides_cursor(lparam) => {
                // SAFETY: no cursor until the next WM_SETCURSOR.
                unsafe { SetCursor(None) };
                return Some(LRESULT(1));
            }
            WM_DROPFILES => {
                // SAFETY: `wparam` is the handle of this drop message.
                let files = unsafe { shell::dropped_files(HDROP(wparam.0 as *mut _)) };
                self.open(files);
            }
            WM_TIMER => self.timer(wparam.0),
            STATE_CHANGED => self.state_changed(),
            FOLDER_READ => self.folder_read(),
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
            _ if message == self.query => return Some(self.answer_query(wparam, lparam)),
            _ => return None,
        }

        Some(LRESULT(0))
    }

    /// The pointer in client pixels, when it is over the window.
    fn pointer_over(&self) -> Option<POINT> {
        let mut point = POINT::default();
        // SAFETY: `point` is writable.
        unsafe {
            GetCursorPos(&mut point).ok()?;

            if WindowFromPoint(point) != self.window {
                return None;
            }

            let _ = ScreenToClient(self.window, &mut point);
        }

        Some(point)
    }
}

unsafe extern "system" fn window_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: the pointer is null or the App that `run` set, which lives until after the message
    // loop. Every field that changes is in a Cell, RefCell or Mutex, so a shared reference is enough
    // even when a message arrives while another is handled.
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

        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("Wren"),
            w!("Wren"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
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
    // SAFETY: the name is a static string.
    let query = unsafe { RegisterWindowMessageW(w!("Wren.Query")) };
    let app = Box::new(App {
        window,
        renderer: RefCell::new(None),
        gpu: RefCell::new(None),
        session: RefCell::new(None),
        playlist: RefCell::default(),
        files: RefCell::default(),
        asked: Cell::new(0),
        answer: Arc::default(),
        play_folder: Cell::new(false),
        ui: RefCell::default(),
        volume: Cell::new(1.0),
        // The self test plays at no volume, without touching the volume that Windows remembers.
        muted: Cell::new(testing),
        speed: Cell::new(options.speed),
        windowed: Cell::new(None),
        fresh: Cell::new(true),
        animate: Cell::new(animations()),
        test: RefCell::new(options.test),
        recovered: Cell::new(None),
        // A test that does not get to its end has failed.
        exit_code: Cell::new(i32::from(testing)),
        query,
    });

    // SAFETY: `app` outlives the window: it is dropped after the message loop has ended.
    unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, &raw const *app as isize) };
    let scale = app.dpi() / 96.0;
    let (width, height) = frame::outer(
        window,
        (layout::SMALL.0 * scale).round() as i32,
        (layout::SMALL.1 * scale).round() as i32,
    );

    // SAFETY: the window is live.
    unsafe {
        // Also makes Windows ask again for the client area, which now has the title bar.
        SetWindowPos(
            window,
            None,
            0,
            0,
            width,
            height,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        )?;
        DragAcceptFiles(window, true);
        // The self test must not take the focus from the user.
        let show = if testing {
            SW_SHOWNOACTIVATE
        } else {
            SW_SHOWDEFAULT
        };
        let _ = ShowWindow(window, show);
    }

    // The renderer draws the empty window too.
    app.start_renderer()?;
    app.refresh();
    // SAFETY: the window is live.
    let _ = unsafe { UpdateWindow(window) };

    if testing {
        app.set_timer(TEST_TIMER, TEST_PERIOD);
    }

    if let Some(file) = options.file {
        app.open(vec![file]);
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
