//! The window: its life, its messages, and what it tells the renderer to draw. The files that it
//! plays are in `window/files.rs`, what keys and controls do in `window/commands.rs`, the menus in
//! `window/menus.rs` and the mouse in `window/mouse.rs`.

mod access;
mod commands;
mod files;
mod menus;
mod mouse;
mod query;
mod ui;
mod update;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::Duration;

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
use windows::core::{BOOL, Result, w};

use crate::folder::Reader;
use crate::frame::{self, Windowed};
use crate::input::{self, Command, MediaKeys};
use crate::layout::{self, Kind, Layout, Part, Shape, Situation};
use crate::memory::{self, Change, Entry, Memory, Store};
use crate::overlay::{About, Now, Overlay};
use crate::paint::{Files, Recent, View};
use crate::player::Session;
use crate::playlist::{self, Playlist, Repeat};
use crate::render::{DEVICE_LOST, Renderer, STATE_CHANGED, has_tracks, kind};
use crate::selftest::SelfTest;
use crate::shell;
use crate::sys::Event;
use crate::video::Gpu;
use crate::web;
use access::Access;
use ui::{Grab, Ui};
pub use update::Resume;
use update::{Answers, State};

/// The message that says that a folder was read.
const FOLDER_READ: u32 = WM_APP + 2;
/// The message that says that there is an answer about updates.
const UPDATED: u32 = WM_APP + 3;
/// The message of a button of the media controls of Windows.
const OVERLAY: u32 = WM_APP + 4;
/// The message that says that a screen reader told a control to do something.
const ACCESS: u32 = WM_APP + 5;
const TEST_TIMER: usize = 1;
/// Hides the controls of a video.
const IDLE_TIMER: usize = 2;
const TOOLTIP_TIMER: usize = 3;
const LABEL_TIMER: usize = 4;
/// Jumps to where the seek bar was dragged, when the last jump was too recent.
const DRAG_TIMER: usize = 5;
/// Notes where the playing file is, so that a crash or a power cut loses little.
const KEEP_TIMER: usize = 6;
const KEEP_PERIOD: u32 = 5000;
/// Runs out when the start is over, and then every hour.
const SETTLE_TIMER: usize = 7;
const SETTLE: u32 = 5000;
/// How much higher the list makes a music window, in DIP.
const LIST_GROWTH: f32 = 220.0;
/// Milliseconds that a label about a file or an update stays, and one that says what a key did.
const NOTICE: u32 = 4000;
const KEY_LABEL: u32 = 1000;
/// Milliseconds between two steps of the self test.
const TEST_PERIOD: u32 = 15;
const WM_MOUSELEAVE: u32 = 0x02a3;

pub struct Options {
    pub file: Option<PathBuf>,
    pub test: Option<SelfTest>,
    /// The speed to play at.
    pub speed: f64,
    /// Makes the picture decoder this much slower, for the self test.
    pub slow: Duration,
    /// Where the program before an update was in the file.
    pub resume: Option<Resume>,
}

/// How much taller a window of `height` DIP gets, or shorter when negative, as the wish for a list
/// below the music comes or goes. `grown` is what the list added before.
fn height_change(wanted: bool, was_wanted: bool, grown: Option<f32>, height: f32) -> f32 {
    match (was_wanted, wanted) {
        (false, true) if height < layout::SMALL.1 + LIST_GROWTH => LIST_GROWTH,
        (true, false) => -grown.unwrap_or(0.0),
        _ => 0.0,
    }
}

struct App {
    window: HWND,
    renderer: RefCell<Option<Renderer>>,
    /// Wakes the renderer. It outlives it, because the player keeps it for as long as a file plays.
    render_wake: Arc<Event>,
    gpu: RefCell<Option<Gpu>>,
    session: RefCell<Option<Session>>,
    /// The label says that a link opens.
    opening: Cell<bool>,
    playlist: RefCell<Playlist>,
    reader: Reader,
    /// Counts the sessions, to tell one file's playback from the next.
    sessions: Cell<u64>,
    ui: RefCell<Ui>,
    volume: Cell<f32>,
    muted: Cell<bool>,
    speed: Cell<f64>,
    /// Seconds that the sound of films is played later than their files say.
    delay: Cell<f64>,
    repeat: Cell<Repeat>,
    slow: Duration,
    /// What is remembered between runs, and the thread that writes it. The self test has neither a
    /// memory nor a thread.
    memory: RefCell<Memory>,
    /// The recent files as the empty window shows them, until they change.
    recent: RefCell<Option<Arc<Recent>>>,
    store: RefCell<Option<Store>>,
    /// Where that is, unless nothing is remembered.
    folder: Option<PathBuf>,
    update: Cell<State>,
    /// A check from the menu is under way.
    checking: Cell<bool>,
    /// Whether the daily check was turned on or off here, until that is seen in the file.
    daily_chosen: Cell<Option<bool>>,
    answers: Answers,
    access: Access,
    /// From the first file on.
    overlay: Cell<Option<Overlay>>,
    /// The overlay is being told what plays, and whether that has changed since.
    showing: Cell<Option<bool>>,
    media_keys: RefCell<MediaKeys>,
    /// What to go on with after an update, until the file is opened.
    resume: Cell<Option<Resume>>,
    /// The user gave the window its size.
    sized: Cell<bool>,
    /// How the window was before full screen.
    windowed: Cell<Option<Windowed>>,
    /// The window has the size that it started with, and no file was opened yet.
    fresh: Cell<bool>,
    /// The session of the first file, while it may still give the window the size of its picture.
    sizing: Cell<Option<u64>>,
    /// The list is wanted below the music, and what it added to the window's height in DIP.
    list_below: Cell<bool>,
    grown: Cell<Option<f32>>,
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
    /// Does something with the file that plays, if there is one.
    fn with_session<T>(&self, act: impl FnOnce(&Session) -> T) -> Option<T> {
        self.session.borrow().as_ref().map(act)
    }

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
        self.with_session(|session| {
            let state = session.shared.state();

            (kind(&state), state.info.and_then(|info| info.duration))
        })
        .unwrap_or_default()
    }

    fn situation(&self) -> Situation {
        let playlist = self.playlist.borrow();
        let (position, duration, failed) = self
            .with_session(|session| {
                let state = session.shared.state();

                (
                    state.position(),
                    state.info.and_then(|info| info.duration),
                    state.failed,
                )
            })
            .unwrap_or_default();

        Situation {
            current: playlist.current,
            count: playlist.files.len(),
            position,
            duration,
            failed,
        }
    }

    fn remember(&self, change: Change) {
        self.memory.borrow_mut().apply(&change);

        if matches!(change, Change::File(_) | Change::Remove(_) | Change::Clear) {
            self.recent.borrow_mut().take();
        }

        if let Some(store) = self.store.borrow().as_ref() {
            store.change(change);
        }
    }

    /// Notes where the playing file is and what was chosen for it, once it is known what it is.
    fn keep_file(&self) {
        let entry = self.with_session(|session| {
            // The recent files show the names of files, and a link has none.
            if web::is_link(&session.path) {
                return None;
            }

            let state = session.shared.state();
            let info = state.info.filter(|_| !state.failed)?;

            Some(Entry {
                path: session.path.clone(),
                duration: info.duration,
                position: memory::worth_resuming(state.position(), info.duration),
                sound: state.sounds.chosen,
                subtitle: state.subtitles.chosen.clone(),
            })
        });
        let Some(entry) = entry.flatten() else {
            return;
        };
        let known = self.memory.borrow().files.first() == Some(&entry);

        if !known {
            self.remember(Change::File(entry));
        }
    }

    /// Notes where the window is. A list below music does not count to its size.
    fn keep_place(&self) {
        let Some(mut place) = frame::place(self.window, self.windowed.get()) else {
            return;
        };
        let grown = self.grown.get().unwrap_or(0.0);
        place.height -= (grown * self.dpi() / 96.0).round() as i32;
        place.sized = self.sized.get();
        self.remember(Change::Place(place));
    }

    /// Writes what is left to write, before the process ends.
    fn finish(&self) {
        self.keep_file();
        self.keep_place();
        let store = self.store.borrow_mut().take();
        drop(store);
    }

    /// The recent files of the empty window: their names, and where each was left or how long it
    /// is.
    fn recent(&self) -> Arc<Recent> {
        let describe = |entry: &Entry| {
            let time = match (entry.position, entry.duration) {
                (Some(position), Some(duration)) => format!(
                    "{} of {}",
                    layout::clock_text(position),
                    layout::clock_text(duration)
                ),
                (_, Some(duration)) => layout::clock_text(duration),
                _ => String::new(),
            };

            (playlist::name(&entry.path), time)
        };

        self.recent
            .borrow_mut()
            .get_or_insert_with(|| {
                Arc::new(self.memory.borrow().files.iter().map(describe).collect())
            })
            .clone()
    }

    /// Shows a label for some milliseconds. `part` is the control that says the same.
    fn label(&self, text: String, part: Option<Part>, time: u32) {
        // What a control shows too is announced with it.
        if part.is_none() {
            self.announce(&text);
        }

        self.ui.borrow_mut().label = Some((text, part));
        self.opening.set(false);
        self.set_timer(LABEL_TIMER, time);
    }

    /// The self test plays the one file that it was given, at the one speed: nothing changes them.
    fn testing_a_file(&self) -> bool {
        self.test.borrow().is_some() && self.session.borrow().is_some()
    }

    /// Where everything is now.
    fn layout(&self) -> Layout {
        let (width, height) = self.size();
        let scale = 96.0 / self.dpi();
        let (kind, duration) = self.playing();
        let tracks = self.with_session(|session| has_tracks(&session.shared.state()));
        let recent = match kind {
            Kind::Empty => self.memory.borrow().files.len(),
            _ => 0,
        };

        layout::layout(&Shape {
            width: width as f32 * scale,
            height: height as f32 * scale,
            kind,
            duration,
            list: self.ui.borrow().list,
            full_screen: self.windowed.get().is_some(),
            tracks: tracks.unwrap_or(false),
            recent,
            update: self.update.get() != State::None,
        })
    }

    /// Tells the renderer what to draw. Every change of the file, the list, the window or a menu
    /// ends here, where what the mouse and the keyboard hold is brought in line with it.
    fn refresh(&self) {
        self.show_overlay();

        // It has no size now, so what is held and scrolled would be lost. The message that brings it
        // back comes here again.
        // SAFETY: the window is live.
        if unsafe { IsIconic(self.window).as_bool() } {
            return;
        }

        let (kind, _) = self.playing();
        let stopped = self.is_stopped();
        let video = matches!(kind, Kind::Video | Kind::Opening);
        let layout = self.layout();
        let situation = self.situation();
        let recent = match kind {
            Kind::Empty => self.recent(),
            _ => Arc::default(),
        };
        self.settle_menu(&layout);
        let playlist = self.playlist.borrow();
        let mut ui = self.ui.borrow_mut();
        ui.settle(&layout, kind, &situation, self.sessions.get());
        let shown = ui.wants_controls(video, stopped);
        let cursor = video && shown != ui.shown;
        ui.shown = shown;

        // The controls say it now.
        if shown && kind == Kind::Video {
            ui.drop_label_that_shows(&layout);
        }

        let drag = match ui.grab {
            Some(Grab::Seek(drag)) => Some(drag.fraction),
            _ => None,
        };
        // Anywhere else the place of the mouse shows nothing, and must not draw the window again.
        let points = drag.is_some() || ui.hover == Some(Part::Seek);
        let view = View {
            name: playlist.title(),
            full_screen: self.windowed.get().is_some(),
            maximized: self.maximized(),
            files: Files {
                folder: playlist.folder.clone(),
                paths: playlist.files.clone(),
            },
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
            pointer: points.then_some(ui.pointer.0),
            drag,
            menu: ui.menu,
            rows: ui.rows.clone(),
            menu_scroll: ui.menu_scroll,
            keys: ui.keys,
            recent,
            tooltip: ui.tooltip,
            label: ui.label.as_ref().map(|(text, _)| text.clone()),
            time_left: ui.time_left,
            volume: self.volume.get(),
            muted: self.muted.get(),
            speed: self.speed.get(),
            update: self.update.get().button(),
            update_hint: self.update.get().hint(),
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

        self.make_room(kind);
        self.tell();
    }

    /// Shows what plays in the media controls of Windows, which can send the window messages while it
    /// takes that. One that changes what plays or closes the window finds nothing borrowed here.
    fn show_overlay(&self) {
        if self.showing.get().is_some() {
            self.showing.set(Some(true));
            return;
        }

        loop {
            self.showing.set(Some(false));
            let now = self.now().filter(|_| self.test.borrow().is_none());
            let mut overlay = self.overlay.take();

            if now.is_some() && overlay.is_none() {
                overlay = Some(Overlay::new(self.window, OVERLAY));
            }

            if let Some(overlay) = &mut overlay {
                overlay.show(now);
            }

            self.overlay.set(overlay);

            if self.showing.take() != Some(true) {
                return;
            }
        }
    }

    /// What plays, for the media controls of Windows.
    fn now(&self) -> Option<Now> {
        let now = self.with_session(|session| {
            let state = session.shared.state();
            state.info.filter(|_| !state.failed)?;

            Some(Now {
                playing: !(state.paused || state.ended),
                next: self.playlist.borrow().next().is_some(),
                about: About {
                    video: kind(&state) == Kind::Video,
                    name: self.playlist.borrow().title(),
                    tags: state.tags.clone(),
                    cover: state.cover.clone(),
                },
            })
        });

        now.flatten()
    }

    /// Makes a music window taller for its list, and shorter again. A window that fills the screen
    /// is left as it is, until it is a window again.
    fn make_room(&self, kind: Kind) {
        if kind == Kind::Opening || self.maximized() || self.windowed.get().is_some() {
            return;
        }

        let wanted = kind == Kind::Music && self.ui.borrow().list;
        let was_wanted = self.list_below.replace(wanted);
        let scale = self.dpi() / 96.0;
        let height = self.size().1 as f32 / scale;
        let change = height_change(wanted, was_wanted, self.grown.get(), height);

        if was_wanted != wanted {
            self.grown.set(None);
        }

        if change == 0.0 {
            return;
        }

        let work = frame::monitor(self.window).rcWork;
        let mut window = RECT::default();
        // SAFETY: `window` is writable and the window is live.
        let _ = unsafe { GetWindowRect(self.window, &mut window) };
        let before = window.bottom - window.top;
        let after = (before + (change * scale).round() as i32).min(work.bottom - work.top);
        // It stays within the screen as it grows.
        let top = window.top.min(work.bottom - after).max(work.top);

        if change > 0.0 {
            self.grown.set(Some((after - before) as f32 / scale));
        }

        // SAFETY: the window is live. It sends WM_SIZE, which comes back here with nothing to do.
        unsafe {
            SetWindowPos(
                self.window,
                None,
                window.left,
                top,
                window.right - window.left,
                after,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .ok()
        };
    }

    fn close(&self) {
        // SAFETY: the window is live.
        unsafe { PostMessageW(Some(self.window), WM_CLOSE, WPARAM(0), LPARAM(0)).ok() };
    }

    fn test_step(&self) {
        let done = self.with_session(|session| self.test.borrow_mut().as_mut()?.step(session));

        if let Some(code) = done.flatten() {
            self.exit_code.set(code);
            // SAFETY: the window is live.
            unsafe { DestroyWindow(self.window).ok() };
        }
    }

    fn timer(&self, timer: usize) {
        match timer {
            TEST_TIMER => return self.test_step(),
            KEEP_TIMER => return self.keep_file(),
            _ => {}
        }

        self.stop_timer(timer);

        match timer {
            IDLE_TIMER => self.ui.borrow_mut().moved = false,
            TOOLTIP_TIMER => {
                let mut ui = self.ui.borrow_mut();
                // A menu opens over the button that the mouse is still on.
                ui.tooltip = match ui.grab {
                    Some(Grab::Volume) => Some(Part::Volume),
                    _ => ui.hover.filter(|_| ui.menu.is_none() && !ui.keys),
                };
            }
            LABEL_TIMER => self.ui.borrow_mut().label = None,
            DRAG_TIMER => self.drag_seek(),
            SETTLE_TIMER => return self.settled(),
            _ => return,
        }

        self.refresh();
    }

    fn message(&self, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        // Bit 30 of a key message: the key was down before, so it is held.
        let repeated = lparam.0 & (1 << 30) != 0;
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
                    // Nothing is drawn while the window is only in the taskbar.
                    let size = (wparam.0 != SIZE_MINIMIZED as usize).then(|| self.size());
                    renderer.resize(size.unwrap_or_default(), self.dpi());
                }

                if wparam.0 == SIZE_MAXIMIZED as usize {
                    self.fresh.set(false);
                    self.sizing.set(None);
                }

                self.refresh();
            }
            // Sent while the user drags an edge.
            WM_SIZING => {
                self.fresh.set(false);
                self.sizing.set(None);
                self.grown.set(None);
                self.sized.set(true);
                return None;
            }
            // Windows is shutting down or signing out, and may end the process after this.
            WM_ENDSESSION if wparam.0 != 0 => self.finish(),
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
                let key = VIRTUAL_KEY(wparam.0 as u16);
                // A media key that is held would switch over and over, also if Windows made a
                // command of it.
                let media_key = input::media_key(key);
                let held_media_key = repeated && media_key.is_some();

                if !repeated && media_key.is_some_and(|key| self.came_already(key, false, true)) {
                    return Some(LRESULT(0));
                }

                // Windows acts on the keys that Feather does not know.
                if !self.key(key, held(VK_CONTROL), held(VK_SHIFT), repeated) && !held_media_key {
                    return None;
                }
            }
            // Alt with Enter. Everything else with Alt stays with Windows.
            WM_SYSKEYDOWN if wparam.0 == usize::from(VK_RETURN.0) => {
                if !self.close_keys(VK_RETURN, repeated) && !repeated {
                    self.command(Command::FullScreen);
                }
            }
            // Without this, Alt+Enter would beep.
            WM_SYSCHAR if wparam.0 == usize::from(VK_RETURN.0) => {}
            // What the key types that opened or closed the sheet of the keys.
            WM_CHAR if self.ui.borrow().keys || self.ui.borrow().keys_closed => {}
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
            UPDATED => self.updated(),
            DEVICE_LOST => self.recover(),
            OVERLAY => self.overlay_button(wparam),
            ACCESS => self.act(),
            WM_GETOBJECT => return self.access(wparam, lparam),
            WM_DESTROY => {
                // Says so when the test is not over.
                if let Some(test) = self.test.borrow_mut().as_mut() {
                    test.closed();
                }

                self.end_access();
                self.overlay.take();
                self.finish();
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
            // The one that build.rs puts into the program.
            hIcon: LoadIconW(
                Some(instance),
                windows::core::PCWSTR(std::ptr::without_provenance(1)),
            )?,
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            lpszClassName: w!("FeatherPlayer"),
            ..Default::default()
        };
        RegisterClassW(&class);

        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("FeatherPlayer"),
            w!("Feather Player"),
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
    // The self test neither reads nor writes what is remembered.
    let folder = (!testing)
        .then(|| {
            memory::folder(
                std::env::var_os("FEATHER_DATA"),
                std::env::var_os("LOCALAPPDATA"),
            )
        })
        .flatten();
    let (store, memory) = match folder.clone().map(Store::open) {
        Some((store, memory)) => (Some(store), memory),
        None => (None, Memory::default()),
    };
    let place = memory.place;
    let sized = place.is_some_and(|place| place.sized);
    // SAFETY: the name is a static string.
    let query = unsafe { RegisterWindowMessageW(w!("FeatherPlayer.Query")) };
    let handle = window.0 as isize;
    let app = Box::new(App {
        window,
        renderer: RefCell::new(None),
        render_wake: Arc::new(Event::new()?),
        gpu: RefCell::new(None),
        session: RefCell::new(None),
        opening: Cell::new(false),
        playlist: RefCell::default(),
        reader: Reader::new(move || {
            let window = HWND(handle as *mut _);
            // SAFETY: posting to a window that is gone only fails.
            unsafe { PostMessageW(Some(window), FOLDER_READ, WPARAM(0), LPARAM(0)).ok() };
        }),
        sessions: Cell::new(0),
        ui: RefCell::default(),
        volume: Cell::new(memory.volume),
        // The self test plays at no volume, without touching the volume that Windows remembers.
        muted: Cell::new(testing || memory.muted),
        speed: Cell::new(options.speed),
        delay: Cell::default(),
        repeat: Cell::default(),
        slow: options.slow,
        memory: RefCell::new(memory),
        recent: RefCell::default(),
        store: RefCell::new(store),
        folder,
        update: Cell::default(),
        checking: Cell::new(false),
        daily_chosen: Cell::new(None),
        answers: channel(),
        access: Access::default(),
        overlay: Cell::default(),
        showing: Cell::default(),
        media_keys: RefCell::default(),
        resume: Cell::new(options.resume),
        sized: Cell::new(sized),
        windowed: Cell::new(None),
        // A window that has the size that the user gave it keeps it.
        fresh: Cell::new(!sized),
        sizing: Cell::new(None),
        list_below: Cell::new(false),
        grown: Cell::new(None),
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

        if let Some(place) = place {
            frame::restore(window, place);
        }

        // The self test must not take the focus from the user.
        let show = if testing {
            SW_SHOWNOACTIVATE
        } else {
            SW_SHOWDEFAULT
        };
        let _ = ShowWindow(window, show);

        if place.is_some_and(|place| place.maximized) && frame::may_maximize() {
            let _ = ShowWindow(window, SW_MAXIMIZE);
        }
    }

    // The renderer draws the empty window too.
    let video = options
        .file
        .as_ref()
        .is_some_and(|file| !playlist::is_music(file));
    app.start_renderer(video)?;
    app.refresh();
    // SAFETY: the window is live.
    let _ = unsafe { UpdateWindow(window) };

    if testing {
        app.set_timer(TEST_TIMER, TEST_PERIOD);
    } else {
        app.set_timer(SETTLE_TIMER, SETTLE);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_music_window_grows_for_its_list_once_and_shrinks_by_as_much() {
        // The list opens below a small window, and below one of any other height.
        assert_eq!(height_change(true, false, None, 220.0), 220.0);
        assert_eq!(height_change(true, false, None, 300.0), 220.0);
        // There is room already.
        assert_eq!(height_change(true, false, None, 700.0), 0.0);
        // It stays wanted while the user resizes.
        assert_eq!(height_change(true, true, None, 250.0), 0.0);
        // It closes, or a video comes.
        assert_eq!(height_change(false, true, Some(180.0), 400.0), -180.0);
        assert_eq!(height_change(false, true, None, 400.0), 0.0);
    }
}
