//! The files that the window opens and plays, and the graphics device that each of them needs.

use std::path::{Path, PathBuf};

use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW, SetWindowTextW};
use windows::core::{HSTRING, Result, w};

use super::{App, KEEP_PERIOD, KEEP_TIMER, NOTICE};
use crate::folder::{Answer, Request};
use crate::frame;
use crate::layout::{self, Kind};
use crate::memory::Change;
use crate::player::{Session, Settings};
use crate::playlist::{self, Playlist};
use crate::render::{Renderer, kind};
use crate::shell;
use crate::sys::{self, SECOND};
use crate::tracks;
use crate::video::Gpu;
use crate::web;

/// How long the label of a link that opens may stay, in milliseconds. It goes when the link is open.
const LINK_NOTICE: u32 = 600_000;

impl App {
    /// Starts the graphics device and the render thread, unless the ones that run are of the right
    /// kind: a video needs another device than music.
    pub(super) fn start_renderer(&self, video: bool) -> Result<()> {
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
                delay: self.delay.get(),
                folder: self.folder.clone(),
                slow: self.slow,
            };
            let device = video.then_some(&gpu.device);
            let session = Session::start(path, device, self.render_wake.clone(), settings)?;
            renderer.play(Some(session.shared.clone()));
            *self.session.borrow_mut() = Some(session);
        }

        // Notes where the file is, so that a crash or a power cut loses little.
        if self.store.borrow().is_some() {
            self.set_timer(KEEP_TIMER, KEEP_PERIOD);
        }

        self.sessions.set(self.sessions.get() + 1);
        let first = self.fresh.replace(false);
        self.sizing.set(first.then(|| self.sessions.get()));

        self.show_name(&playlist::name(path));

        Ok(())
    }

    /// Names the window after what plays.
    fn show_name(&self, name: &str) {
        let title = HSTRING::from(format!("{name} - Feather Player"));
        // SAFETY: the window is live and the text outlives the call.
        unsafe { SetWindowTextW(self.window, &title).ok() };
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

    pub(super) fn complain(&self, error: &windows::core::Error) {
        let text = HSTRING::from(format!(
            "The graphics device cannot be used.\n{}",
            error.message()
        ));

        // SAFETY: the window is live and the texts outlive the call.
        unsafe { MessageBoxW(Some(self.window), &text, w!("Feather Player"), MB_ICONERROR) };
    }

    /// Plays the file of the playlist at `index`, if there is one.
    pub(super) fn start(&self, index: usize) {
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
            // Takes the label of the last file away.
            self.refresh();

            if web::is_link(&path) {
                self.show_list(false);
                self.label("Opening the link\u{2026}".into(), None, LINK_NOTICE);
                self.opening.set(true);
                self.refresh();
            }
        }
    }

    /// Opens what the user chose: a file, a folder or several files.
    pub(super) fn open(&self, paths: Vec<PathBuf>) {
        if paths.is_empty() || self.testing_a_file() {
            return;
        }

        if let Some(link) = paths.iter().find(|path| web::is_link(path)) {
            self.play_list(vec![link.clone()]);
            return;
        }

        // A subtitle file that is dropped on a video, or chosen for it, is shown with it.
        if let [only] = paths.as_slice()
            && tracks::is_subtitle_file(only)
            && self.playing().0 == Kind::Video
        {
            let path = std::path::absolute(only).unwrap_or(only.clone());
            self.with_session(|session| session.open_subtitle(path));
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
    pub(super) fn play_list(&self, files: Vec<PathBuf>) {
        let only = match files.as_slice() {
            [only] if !web::is_link(only) => Some(only.clone()),
            _ => None,
        };
        *self.playlist.borrow_mut() = Playlist::new(files);
        self.start(0);
        self.go_on();

        match only {
            Some(path) => self.reader.ask(Request::Siblings(path)),
            None => self.reader.forget(),
        }
    }

    pub(super) fn folder_read(&self) {
        match self.reader.take() {
            Some(Answer::Play(files)) => self.play_list(files),
            Some(Answer::Siblings(files)) => {
                let next = self.playlist.borrow_mut().fill(files, self.repeat.get());

                match next.filter(|_| self.completed()) {
                    Some(next) => self.start(next),
                    None => self.refresh(),
                }
            }
            Some(Answer::Nothing(why)) => {
                self.label(why.into(), None, NOTICE);
                self.refresh();
            }
            None => {}
        }
    }

    /// Whether the file played to its own end.
    fn completed(&self) -> bool {
        self.with_session(|session| session.shared.state().completed())
            .unwrap_or(false)
    }

    /// Opens the file again with the graphics card, when its name says music and it has a picture.
    /// Returns whether it did.
    fn give_card(&self) -> bool {
        let file = self.with_session(|session| {
            let state = session.shared.state();
            // Where the user asked to go while the file opened.
            let target = (state.serial > 0).then_some(state.target);

            state
                .needs_card
                .then(|| (session.path.clone(), target, state.paused))
        });
        let Some((path, target, paused)) = file.flatten() else {
            return false;
        };

        // It is still the file that the window started with, if it was before.
        self.fresh
            .set(self.sizing.get() == Some(self.sessions.get()));
        self.play(&path, true);

        self.with_session(|session| {
            if let Some(target) = target {
                session.seek_to(target);
            }

            if paused {
                session.toggle_pause();
            }
        });
        self.refresh();

        true
    }

    /// Draws a file that turned out to have no picture without the graphics driver, as other music.
    fn drop_card(&self) {
        if let Err(error) = self.start_renderer(false) {
            self.complain(&error);
            return;
        }

        if let Some(renderer) = self.renderer.borrow().as_ref() {
            renderer.play(self.with_session(|session| session.shared.clone()));
        }
    }

    /// Shows what a link turned out to be called, and takes the label away when it plays.
    fn link_opened(&self) {
        let found = self.with_session(|session| {
            let state = session.shared.state();

            web::is_link(&session.path).then(|| (state.title.clone(), state.ready || state.failed))
        });
        let Some((title, opened)) = found.flatten() else {
            return;
        };

        if title.is_some() && self.playlist.borrow().title != title {
            self.show_name(title.as_deref().unwrap_or_default());
            self.playlist.borrow_mut().title = title;
        }

        if opened && self.opening.replace(false) {
            self.ui.borrow_mut().label = None;
        }
    }

    /// Plays the link that was copied.
    pub(super) fn paste(&self) {
        let copied = shell::copied_text(self.window).unwrap_or_default();
        let link = PathBuf::from(copied.trim());

        if web::is_link(&link) {
            self.open(vec![link]);
        } else {
            self.label("Copy a link first".into(), None, NOTICE);
        }
    }

    /// Reacts to what the player found out: the kind of the file, its end or its failure.
    pub(super) fn state_changed(&self) {
        if self.give_card() {
            return;
        }

        self.link_opened();

        let found = self.with_session(|session| {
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
            self.label(format!("Resumed at {at}  Home: from start"), None, NOTICE);
        }

        if let Some(notice) = notice {
            self.label(notice.into(), None, NOTICE);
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

        // Playback goes on, but not past a file that stopped early: its message is to be read. The
        // self test plays the one file that it was given.
        if completed && self.test.borrow().is_none() {
            let (current, next) = {
                let mut playlist = self.playlist.borrow_mut();

                (
                    playlist.current,
                    playlist.after_end(self.repeat.get(), kind == Kind::Music),
                )
            };

            match next {
                Some(next) if next == current => {
                    self.with_session(|session| session.seek_to(0.0));
                }
                Some(next) => self.start(next),
                None => {}
            }
        }

        self.refresh();
    }

    /// Builds the device and the playback again after the driver reset the graphics card.
    pub(super) fn recover(&self) {
        self.keep_file();
        let now = sys::now();

        // A device that fails again at once would otherwise be rebuilt for ever.
        let again = self
            .recovered
            .replace(Some(now))
            .is_some_and(|before| now - before < 10 * SECOND as i64);
        let file = self.with_session(|session| {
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

            self.show_overlay();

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

            self.with_session(|session| {
                session.seek_to(position);
                session.shift_subtitles(offset);

                if paused {
                    session.toggle_pause();
                }
            });
        } else if let Err(error) = self.start_renderer(false) {
            self.complain(&error);
        }

        self.refresh();
    }
}
