//! The menu of sound and subtitles, and the right click menus.

use std::path::PathBuf;

use windows::Win32::Foundation::{LPARAM, LRESULT, POINT};
use windows::Win32::Graphics::Gdi::ClientToScreen;

use super::{App, KEY_LABEL, NOTICE};
use crate::chapters;
use crate::frame;
use crate::input::Command;
use crate::layout::{self, Action, Kind, Layout, Part, Row};
use crate::memory::Change;
use crate::openwith;
use crate::shell::{self, Chosen, MenuState, RecentChoice};
use crate::web;

impl App {
    /// The rows of the tracks menu, as the file is now.
    fn rows(&self) -> Vec<Row> {
        let session = self.session.borrow();
        let Some(session) = session.as_ref() else {
            return Vec::new();
        };
        let state = session.shared.state();
        let item = |text: &str, action, on, enabled| Row::Item {
            text: text.into(),
            action,
            on,
            enabled,
        };
        let mut rows = Vec::new();

        if state.sounds.list.len() > 1 {
            rows.push(Row::Heading("Sound"));

            for (index, sound) in state.sounds.list.iter().enumerate() {
                let on = state.sounds.on == Some(index);
                rows.push(item(&sound.name, Action::Sound(index), on, true));
            }
        }

        if state.info.is_some_and(|info| info.has_video) {
            if !rows.is_empty() {
                rows.push(Row::Separator);
            }

            let subtitles = &state.subtitles;
            rows.push(Row::Heading("Subtitles"));
            let off = Action::Subtitle(None);
            rows.push(item("Off", off, subtitles.on.is_none(), true));

            for (index, subtitle) in subtitles.list.iter().enumerate() {
                let action = Action::Subtitle(Some(index));
                let on = subtitles.on == Some(index);
                rows.push(item(&subtitle.name, action, on, subtitle.supported));
            }

            rows.push(item(
                "Open a file\u{2026}",
                Action::OpenSubtitle,
                false,
                true,
            ));
        }

        rows
    }

    /// Gives the tracks menu its rows as they are now: some can come while it is open.
    pub(super) fn settle_menu(&self, layout: &Layout) {
        if self.ui.borrow().in_tracks() {
            let rows = self.rows();
            self.ui.borrow_mut().take_rows(layout, rows);
        }
    }

    /// Opens the menu of sound and subtitles on the subtitles that are on, or closes it.
    pub(super) fn toggle_tracks(&self) {
        let layout = self.layout();

        if layout.part(Part::Tracks).is_none() {
            return;
        }

        let rows = self.rows();
        let mut ui = self.ui.borrow_mut();
        ui.tooltip = None;

        if ui.in_tracks() {
            ui.menu = None;
        } else {
            ui.open_tracks(&layout, rows);
        }
    }

    /// A choice of the tracks menu or of the right click menu.
    pub(super) fn choose(&self, action: Action) {
        match action {
            Action::Sound(index) => {
                self.with_session(|session| session.choose_sound(index));
            }
            Action::Subtitle(index) => {
                self.with_session(|session| session.choose_subtitle(index));
            }
            Action::OpenSubtitle => {
                let file = self.sessions.get();
                // Runs its own message loop, so nothing is borrowed here, and the file may change.
                let chosen = shell::choose_subtitle(self.window);

                if let Some(path) = chosen.filter(|_| self.sessions.get() == file) {
                    self.with_session(|session| session.open_subtitle(path));
                }
            }
        }

        self.keep_file();
    }

    pub(super) fn next_sound(&self) {
        let next = self.with_session(|session| {
            let state = session.shared.state();
            let count = state.sounds.list.len();

            (count > 1).then(|| {
                let next = state.sounds.on.map_or(0, |on| (on + 1) % count);

                (next, state.sounds.list[next].name.clone())
            })
        });

        if let Some((next, name)) = next.flatten() {
            self.choose(Action::Sound(next));
            self.label(format!("Sound: {name}"), None, KEY_LABEL);
        }
    }

    pub(super) fn next_subtitle(&self) {
        let next = self.with_session(|session| {
            let state = session.shared.state();
            state.info.filter(|info| info.has_video)?;
            let next = state.subtitles.next();
            let name = next.map(|next| state.subtitles.list[next].name.clone());

            Some((next, name, state.subtitles.list.is_empty()))
        });
        let Some((next, name, none)) = next.flatten() else {
            return;
        };

        if none {
            self.label("No subtitles".into(), None, KEY_LABEL);
            return;
        }

        self.choose(Action::Subtitle(next));
        let text = match name {
            Some(name) => format!("Subtitles: {name}"),
            None => "Subtitles off".into(),
        };
        self.label(text, None, KEY_LABEL);
    }

    pub(super) fn shift_subtitles(&self, seconds: f64) {
        if self.playing().0 != Kind::Video {
            return;
        }

        if let Some(offset) = self.with_session(|session| session.shift_subtitles(seconds)) {
            self.label(format!("Subtitles {offset:+.1} s"), None, KEY_LABEL);
        }
    }

    pub(super) fn shift_sound(&self, seconds: f64) {
        let delay = self.with_session(|session| session.shift_sound(seconds));

        if let Some(delay) = delay.flatten() {
            // The next films play on the same speakers.
            self.delay.set(delay);
            self.label(format!("Sound {delay:+.2} s"), None, KEY_LABEL);
        }
    }

    fn recent_path(&self, index: usize) -> Option<PathBuf> {
        let memory = self.memory.borrow();

        memory.files.get(index).map(|entry| entry.path.clone())
    }

    pub(super) fn open_recent(&self, index: usize) {
        if let Some(path) = self.recent_path(index) {
            self.play_list(vec![path]);
        }
    }

    /// Removes a recent file, or all of them, as the user chooses in a small menu.
    fn recent_menu(&self, index: usize, point: POINT) {
        let Some(path) = self.recent_path(index) else {
            return;
        };

        // Runs its own message loop until it is closed, so nothing is borrowed here.
        match shell::recent_menu(self.window, point) {
            Some(RecentChoice::Remove) => self.remember(Change::Remove(path)),
            Some(RecentChoice::Clear) => self.remember(Change::Clear),
            None => {}
        }

        self.refresh();
    }

    /// Where the menu key opens a menu, in client pixels: below the focused recent file, or else in
    /// the middle of the window.
    fn menu_place(&self, layout: &Layout) -> (POINT, Option<Part>) {
        let focus = self.ui.borrow().focus;
        let row = focus.filter(|part| matches!(part, Part::Recent(_)));
        let scale = self.dpi() / 96.0;

        let point = match row.and_then(|row| layout.part(row)) {
            Some(rect) => POINT {
                x: ((rect.left + 10.0) * scale) as i32,
                y: (rect.bottom * scale) as i32,
            },
            None => {
                let (width, height) = self.size();

                POINT {
                    x: width as i32 / 2,
                    y: height as i32 / 2,
                }
            }
        };

        (point, row)
    }

    /// The menu of a right click, or of the menu key. None leaves the message to Windows, which
    /// shows the window's own menu for the title bar.
    pub(super) fn context_menu(&self, lparam: LPARAM) -> Option<LRESULT> {
        self.ui.borrow_mut().keys = false;
        let layout = self.layout();
        let mut point = frame::point(lparam);
        let under;

        // What the menu key sends.
        if (point.x, point.y) == (-1, -1) {
            (point, under) = self.menu_place(&layout);
            // SAFETY: `point` is writable and the window is live.
            let _ = unsafe { ClientToScreen(self.window, &mut point) };
        } else {
            let (x, y) = self.screen_units(point);

            if y < layout.title.bottom {
                return None;
            }

            under = layout.at(x, y);
        }

        if let Some(Part::Recent(index)) = under {
            self.recent_menu(index, point);
            return Some(LRESULT(0));
        }

        let (kind, _) = self.playing();
        let file = kind != Kind::Empty;
        let situation = self.situation();
        let offered = self.update.get();
        self.read_daily();
        let (chapters, chapter, sound) = self
            .with_session(|session| {
                let state = session.shared.state();
                let now = chapters::at(&state.chapters, state.position());

                (
                    state.chapters.clone(),
                    now,
                    state.info.is_some_and(|info| info.has_audio),
                )
            })
            .unwrap_or_default();
        let state = MenuState {
            file: file
                && !self
                    .with_session(|session| web::is_link(&session.path))
                    .unwrap_or(false),
            playing: file && !self.is_stopped(),
            playable: file && !situation.failed,
            video: kind == Kind::Video,
            previous: file && layout::usable(Part::Previous, &situation),
            next: layout::usable(Part::Next, &situation),
            list: self.ui.borrow().list,
            full_screen: self.windowed.get().is_some(),
            on_top: frame::is_on_top(self.window),
            speed: self.speed.get(),
            repeat: self.repeat.get(),
            tracks: self.rows(),
            sound_delay: (sound && kind == Kind::Video).then(|| self.delay.get()),
            chapters,
            chapter,
            delay: self
                .with_session(|session| session.shared.state().subtitles.offset)
                .unwrap_or(0.0),
            update: offered.button(),
            can_check: !self.checking.get(),
            daily: self.memory.borrow().updates,
            open_with: openwith::is_on(),
        };
        {
            let mut ui = self.ui.borrow_mut();
            ui.context = true;
            ui.menu = None;
            ui.tooltip = None;
        }
        self.refresh();
        let session = self.sessions.get();
        // Runs its own message loop until it is closed, so nothing is borrowed here, and the file
        // may change.
        let chosen = shell::context_menu(self.window, point, &state);
        self.ui.borrow_mut().context = false;

        match chosen {
            // These belong to the file that the menu was made for.
            Some(
                Chosen::Track(_)
                | Chosen::Chapter(_)
                | Chosen::Command(Command::Shift(_) | Command::ShiftSound(_) | Command::SavePicture),
            ) if self.sessions.get() != session => {}
            Some(Chosen::Chapter(index)) => self.go_to_chapter(|_, _| Some(index)),
            Some(Chosen::Track(action)) => self.choose(action),
            Some(Chosen::Command(command)) => self.command(command),
            Some(Chosen::ShowInExplorer) => {
                if let Some(path) = self.playlist.borrow().current() {
                    shell::show_in_explorer(path);
                }
            }
            Some(Chosen::Update) => self.press_update(offered),
            Some(Chosen::CheckForUpdates) => self.check_for_updates(),
            Some(Chosen::CheckDaily) => self.toggle_daily(),
            Some(Chosen::OpenWith) => {
                let on = !state.open_with;
                let text = match (openwith::set(on), on) {
                    (true, true) => "Feather is in \"Open with\" now",
                    (true, false) => "Feather left \"Open with\"",
                    (false, _) => "Windows did not take the change",
                };
                self.label(text.into(), None, NOTICE);
            }
            None => {}
        }

        self.refresh();

        Some(LRESULT(0))
    }
}
