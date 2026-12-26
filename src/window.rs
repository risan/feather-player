//! The window: its life, the files that it opens, and what it tells the renderer to draw. The mouse
//! is handled in `window/mouse.rs`, and what keys and controls do in `window/commands.rs`.

mod commands;
mod mouse;
mod query;
mod ui;
mod update;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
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
    GetKeyState, VIRTUAL_KEY, VK_CONTROL, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_RETURN,
    VK_SHIFT,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, Result, w};

use crate::folder::{Answer, Reader, Request};
use crate::frame;
use crate::input::{self, Command};
use crate::layout::{self, Kind, Layout, Shape, Situation};
use crate::memory::{self, Change, Entry, Memory, Store};
use crate::paint::{Files, View};
use crate::player::{Session, Settings};
use crate::playlist::{self, Playlist};
use crate::render::{DEVICE_LOST, Renderer, STATE_CHANGED, has_tracks, kind};
use crate::selftest::SelfTest;
use crate::shell;
use crate::sys::{self, Event, SECOND};
use crate::tracks;
use crate::video::Gpu;
use ui::{Drag, FirstClick, Grab, Ui};
pub use update::Resume;
use update::{Answers, State};

/// The message that says that a folder was read.
const FOLDER_READ: u32 = WM_APP + 2;
/// The message that says that there is an answer about updates.
const UPDATED: u32 = WM_APP + 3;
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
/// Milliseconds that a notice about what was opened stays.
const NOTICE: u32 = 4000;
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
    playlist: RefCell<Playlist>,
    reader: Reader,
    /// Counts the sessions, to tell one file's playback from the next.
    sessions: Cell<u64>,
    ui: RefCell<Ui>,
    volume: Cell<f32>,
    muted: Cell<bool>,
    speed: Cell<f64>,
    slow: Duration,
    /// What is remembered between runs, and the thread that writes it. The self test has neither a
    /// memory nor a thread.
    memory: RefCell<Memory>,
    store: RefCell<Option<Store>>,
    /// Where that is, unless nothing is remembered.
    folder: Option<PathBuf>,
    update: Cell<State>,
    /// A check from the menu is under way.
    checking: Cell<bool>,
    answers: Answers,
    /// What to go on with after an update, until the file is opened.
    resume: Cell<Option<Resume>>,
    /// The user gave the window its size.
    sized: Cell<bool>,
    /// The style and place of the window before full screen.
    windowed: Cell<Option<(isize, WINDOWPLACEMENT)>>,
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

    fn situation(&self) -> Situation {
        let playlist = self.playlist.borrow();
        let mut situation = Situation {
            current: playlist.current,
            count: playlist.files.len(),
            ..Situation::default()
        };

        if let Some(session) = self.session.borrow().as_ref() {
            let state = session.shared.state();
            situation.position = state.position();
            situation.duration = state.info.and_then(|info| info.duration);
            situation.failed = state.failed;
        }

        situation
    }

    fn remember(&self, change: Change) {
        self.memory.borrow_mut().apply(&change);

        if let Some(store) = self.store.borrow().as_ref() {
            store.change(change);
        }
    }

    /// Notes where the playing file is and what was chosen for it, once it is known what it is.
    fn keep_file(&self) {
        let entry = self.session.borrow().as_ref().and_then(|session| {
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
        let Some(entry) = entry else {
            return;
        };
        let known = self.memory.borrow().files.first() == Some(&entry);

        if !known {
            self.remember(Change::File(entry));
        }
    }

    /// Notes where the window is. A list below music does not count to its size.
    fn keep_place(&self) {
        let windowed = self.windowed.get().map(|(_, placement)| placement);
        let Some(mut place) = frame::place(self.window, windowed) else {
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
    fn recent(&self) -> Vec<(String, String)> {
        self.memory
            .borrow()
            .files
            .iter()
            .map(|entry| {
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
            })
            .collect()
    }

    /// Shows a label that is not of a control, for long enough to read it.
    fn notify(&self, text: String) {
        self.ui.borrow_mut().label = Some((text, None));
        self.set_timer(LABEL_TIMER, NOTICE);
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
        let tracks = self
            .session
            .borrow()
            .as_ref()
            .is_some_and(|session| has_tracks(&session.shared.state()));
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
            tracks,
            recent,
            update: self.update.get() != State::None,
        })
    }

    /// Tells the renderer what to draw. Every change of the file, the list, the window or a menu
    /// ends here, where what the mouse and the keyboard hold is brought in line with it.
    fn refresh(&self) {
        let (stopped, kind) = match self.session.borrow().as_ref() {
            Some(session) => {
                let state = session.shared.state();

                (state.paused || state.ended, kind(&state))
            }
            None => (false, Kind::Empty),
        };
        let video = matches!(kind, Kind::Video | Kind::Opening);
        let layout = self.layout();
        let situation = self.situation();
        let recent = match kind {
            Kind::Empty => self.recent(),
            _ => Vec::new(),
        };
        let rows = self.settle_menu(&layout);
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

        let view = View {
            name: playlist.current().map(playlist::name).unwrap_or_default(),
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
            pointer: ui.pointer.0,
            drag: match ui.grab {
                Some(Grab::Seek(drag)) => Some(drag.fraction),
                _ => None,
            },
            menu: ui.menu,
            rows: Arc::new(rows),
            menu_scroll: ui.menu_scroll,
            recent: Arc::new(recent),
            tooltip: ui.tooltip,
            label: ui.label.as_ref().map(|(text, _)| text.clone()),
            time_left: ui.time_left,
            volume: self.volume.get(),
            muted: self.muted.get(),
            speed: self.speed.get(),
            update: self.update.get().button(),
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
    }

    /// Makes a music window taller for its list, and shorter again. A window that fills the screen
    /// is left as it is, until it is a window again.
    fn make_room(&self, kind: Kind) {
        // SAFETY: the window is live.
        let minimized = unsafe { IsIconic(self.window).as_bool() };

        if kind == Kind::Opening || minimized || self.maximized() || self.windowed.get().is_some() {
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

    /// Starts the graphics device and the render thread, unless the ones that run are of the right
    /// kind: a video needs another device than music.
    fn start_renderer(&self, video: bool) -> Result<()> {
        if self
            .gpu
            .borrow()
            .as_ref()
            .is_some_and(|gpu| gpu.video == video)
        {
            return Ok(());
        }

        self.stop_renderer();
        let gpu = Gpu::new(video)?;
        let wake = self.render_wake.clone();
        let renderer = Renderer::start(self.window, gpu.clone(), wake, self.size(), self.dpi())?;
        *self.gpu.borrow_mut() = Some(gpu);
        *self.renderer.borrow_mut() = Some(renderer);

        Ok(())
    }

    fn stop_renderer(&self) {
        let renderer = self.renderer.borrow_mut().take();
        drop(renderer);
        let gpu = self.gpu.borrow_mut().take();

        // A window takes a new swap chain only once the old one is really gone.
        if let Some(gpu) = gpu {
            gpu.trim();
        }
    }

    fn try_play(&self, path: &Path, video: bool) -> Result<()> {
        self.keep_file();
        // The old file stops before the new one starts, so that only one plays.
        let old = self.session.borrow_mut().take();
        drop(old);
        self.start_renderer(video)?;

        {
            let renderer = self.renderer.borrow();
            let gpu = self.gpu.borrow();
            let (Some(renderer), Some(gpu)) = (renderer.as_ref(), gpu.as_ref()) else {
                return Ok(());
            };
            let remembered = self
                .memory
                .borrow()
                .entry(path)
                .cloned()
                .unwrap_or_default();
            let settings = Settings {
                volume: self.volume.get(),
                muted: self.muted.get(),
                speed: self.speed.get(),
                cover_size: (layout::COVER * self.dpi() / 96.0).round() as u32,
                record: self.test.borrow().is_some(),
                resume: remembered.position,
                sound: remembered.sound,
                subtitle: remembered.subtitle,
                slow: self.slow,
            };
            let device = video.then_some(&gpu.device);
            let session = Session::start(path, device, self.render_wake.clone(), settings)?;
            renderer.play(Some(session.shared.clone()));
            *self.session.borrow_mut() = Some(session);
        }

        self.sessions.set(self.sessions.get() + 1);
        let first = self.fresh.replace(false);
        self.sizing.set(first.then(|| self.sessions.get()));

        let title = HSTRING::from(format!("{} - Feather Player", playlist::name(path)));
        // SAFETY: the window is live and the text outlives the call.
        unsafe { SetWindowTextW(self.window, &title).ok() };

        Ok(())
    }

    /// Plays one file, without touching the playlist. `video` says whether it may have a picture.
    fn play(&self, path: &Path, video: bool) {
        let Err(error) = self.try_play(path, video) else {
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
        unsafe { MessageBoxW(Some(self.window), &text, w!("Feather Player"), MB_ICONERROR) };
    }

    fn close(&self) {
        // SAFETY: the window is live.
        unsafe { PostMessageW(Some(self.window), WM_CLOSE, WPARAM(0), LPARAM(0)).ok() };
    }

    /// Plays the file of the playlist at `index`, if there is one.
    fn start(&self, index: usize) {
        if self.testing_a_file() {
            return;
        }

        let path = self
            .playlist
            .borrow_mut()
            .choose(index)
            .map(Path::to_path_buf);

        if let Some(path) = path {
            self.play(&path, !playlist::is_music(&path));
            self.refresh();
        }
    }

    /// Opens what the user chose: a file, a folder or several files.
    fn open(&self, paths: Vec<PathBuf>) {
        if paths.is_empty() || self.testing_a_file() {
            return;
        }

        // A subtitle file that is dropped on a video, or chosen for it, is shown with it.
        if let [only] = paths.as_slice()
            && tracks::is_subtitle_file(only)
            && self.playing().0 == Kind::Video
        {
            if let Some(session) = self.session.borrow().as_ref() {
                session.open_subtitle(std::path::absolute(only).unwrap_or(only.clone()));
            }

            return;
        }

        // Only the text of the path changes: a relative one gets its folder.
        let paths: Vec<PathBuf> = paths
            .into_iter()
            .map(|path| std::path::absolute(&path).unwrap_or(path))
            .collect();

        match paths.as_slice() {
            // The self test is given a file, whatever its name says.
            [only] if self.test.borrow().is_some() || playlist::can_open(only) => {
                self.play_list(paths);
            }
            _ => self.reader.ask(Request::Open(paths)),
        }
    }

    /// Plays `files` from the first. The folder of a single one is read, for next and previous.
    fn play_list(&self, files: Vec<PathBuf>) {
        let only = match files.as_slice() {
            [only] => Some(only.clone()),
            _ => None,
        };
        *self.playlist.borrow_mut() = Playlist::new(files);
        self.start(0);
        self.go_on();

        if let Some(path) = only {
            self.reader.ask(Request::Siblings(path));
        }
    }

    fn folder_read(&self) {
        match self.reader.take() {
            Some(Answer::Play(files)) => self.play_list(files),
            Some(Answer::Siblings(files)) => {
                let next = self.playlist.borrow_mut().fill(files);

                match next.filter(|_| self.completed()) {
                    Some(next) => self.start(next),
                    None => self.refresh(),
                }
            }
            Some(Answer::Nothing(why)) => {
                self.ui.borrow_mut().label = Some((why.into(), None));
                self.set_timer(LABEL_TIMER, NOTICE);
                self.refresh();
            }
            None => {}
        }
    }

    /// Whether the file played to its own end.
    fn completed(&self) -> bool {
        self.session
            .borrow()
            .as_ref()
            .is_some_and(|session| session.shared.state().completed())
    }

    /// Scrolls the list so that the file at `index` is seen.
    fn reveal(&self, index: usize) {
        let Some(list) = self.layout().list else {
            return;
        };
        let count = self.playlist.borrow().files.len();
        let mut ui = self.ui.borrow_mut();
        ui.scroll = layout::reveal(list, index, ui.scroll, count);
    }

    /// Opens the file again with the graphics card, when its name says music and it has a picture.
    /// Returns whether it did.
    fn give_card(&self) -> bool {
        let file = self.session.borrow().as_ref().and_then(|session| {
            let state = session.shared.state();
            // Where the user asked to go while the file opened.
            let target = (state.serial > 0).then_some(state.target);

            state
                .needs_card
                .then(|| (session.path.clone(), target, state.paused))
        });
        let Some((path, target, paused)) = file else {
            return false;
        };

        // It is still the file that the window started with, if it was before.
        self.fresh
            .set(self.sizing.get() == Some(self.sessions.get()));
        self.play(&path, true);

        if let Some(session) = self.session.borrow().as_ref() {
            if let Some(target) = target {
                session.seek_to(target);
            }

            if paused {
                session.toggle_pause();
            }
        }

        self.refresh();

        true
    }

    /// Draws a file that turned out to have no picture without the graphics driver, as other music.
    fn drop_card(&self) {
        let Some(shared) = self
            .session
            .borrow()
            .as_ref()
            .map(|session| session.shared.clone())
        else {
            return;
        };

        if let Err(error) = self.start_renderer(false) {
            self.complain(&error);
            return;
        }

        if let Some(renderer) = self.renderer.borrow().as_ref() {
            renderer.play(Some(shared));
        }
    }

    /// Reacts to what the player found out: the kind of the file, its end or its failure.
    fn state_changed(&self) {
        if self.give_card() {
            return;
        }

        let found = self.session.borrow().as_ref().map(|session| {
            let mut state = session.shared.state();
            let size = state.info.map_or((0, 0), |info| info.size);
            let notice = state.notice.take();
            let resumed = state.resumed.take();
            let gone = state.missing.then(|| session.path.clone());

            (kind(&state), state.completed(), size, notice, resumed, gone)
        });
        let Some((kind, completed, size, notice, resumed, gone)) = found else {
            return;
        };

        if let Some(at) = resumed {
            let at = layout::clock_text(at);
            self.notify(format!("Resumed at {at}  Home: from start"));
        }

        if let Some(notice) = notice {
            self.notify(notice.into());
        }

        // Its message says that it is gone, and so it leaves the recent files.
        match gone {
            Some(path) => self.remember(Change::Remove(path)),
            None => self.keep_file(),
        }

        // Only a first file sizes the window.
        if kind != Kind::Opening
            && self.sizing.take() == Some(self.sessions.get())
            && kind == Kind::Video
            && self.windowed.get().is_none()
            && !self.maximized()
        {
            frame::fit_picture(self.window, size);
        }

        if kind == Kind::Music && self.gpu.borrow().as_ref().is_some_and(|gpu| gpu.video) {
            self.drop_card();
        }

        if kind == Kind::Music && self.windowed.get().is_some() {
            self.toggle_full_screen();
        }

        // Music goes on, but not past a file that stopped early: its message is to be read. The
        // self test plays the one file that it was given.
        if completed && kind == Kind::Music && self.test.borrow().is_none() {
            let next = self.playlist.borrow_mut().after_end();

            if let Some(next) = next {
                self.start(next);
            }
        }

        self.refresh();
    }

    /// Builds the device and the playback again after the driver reset the graphics card.
    fn recover(&self) {
        self.keep_file();
        let now = sys::now();

        // A device that fails again at once would otherwise be rebuilt for ever.
        let again = self
            .recovered
            .replace(Some(now))
            .is_some_and(|before| now - before < 10 * SECOND as i64);
        let file = self.session.borrow().as_ref().map(|session| {
            let state = session.shared.state();
            let offset = state.subtitles.offset;
            (session.path.clone(), state.position(), state.paused, offset)
        });

        let session = self.session.borrow_mut().take();
        drop(session);
        let video = self.gpu.borrow().as_ref().is_some_and(|gpu| gpu.video);
        self.stop_renderer();

        if again {
            // SAFETY: the window is live.
            unsafe {
                SetWindowTextW(
                    self.window,
                    w!("The graphics device stopped - Feather Player"),
                )
                .ok();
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

        if let Some((path, position, paused, offset)) = file {
            self.play(&path, video);

            if let Some(session) = self.session.borrow().as_ref() {
                session.seek_to(position);
                session.shift_subtitles(offset);

                if paused {
                    session.toggle_pause();
                }
            }
        } else if let Err(error) = self.start_renderer(false) {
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
                ui.tooltip = ui.hover.filter(|_| ui.menu.is_none());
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
                    renderer.resize(self.size(), self.dpi());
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
                let held_media_key =
                    repeated && (VK_MEDIA_NEXT_TRACK.0..=VK_MEDIA_PLAY_PAUSE.0).contains(&key.0);

                // Windows acts on the keys that Feather does not know.
                if !self.key(key, held(VK_CONTROL), held(VK_SHIFT), repeated) && !held_media_key {
                    return None;
                }
            }
            // Alt with Enter. Everything else with Alt stays with Windows.
            WM_SYSKEYDOWN if wparam.0 == usize::from(VK_RETURN.0) => {
                if !repeated {
                    self.command(Command::FullScreen);
                }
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
            UPDATED => self.updated(),
            DEVICE_LOST => self.recover(),
            WM_DESTROY => {
                // Says so when the test is not over.
                if let Some(test) = self.test.borrow_mut().as_mut() {
                    test.closed();
                }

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
        slow: options.slow,
        memory: RefCell::new(memory),
        store: RefCell::new(store),
        folder,
        update: Cell::default(),
        checking: Cell::new(false),
        answers: channel(),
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

    if app.store.borrow().is_some() {
        app.set_timer(KEEP_TIMER, KEEP_PERIOD);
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
