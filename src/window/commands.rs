//! What the keys and the controls do.

use windows::Win32::Foundation::{LPARAM, LRESULT};
use windows::Win32::System::SystemServices::{
    APPCOMMAND_MEDIA_NEXTTRACK, APPCOMMAND_MEDIA_PAUSE, APPCOMMAND_MEDIA_PLAY,
    APPCOMMAND_MEDIA_PLAY_PAUSE, APPCOMMAND_MEDIA_PREVIOUSTRACK, APPCOMMAND_MEDIA_STOP,
};
use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::{App, KEY_LABEL};
use crate::frame::Windowed;
use crate::input::{self, Arrows, Command};
use crate::layout::{self, Kind, MenuKind, Part, SPEEDS};
use crate::memory::Change;
use crate::player::Session;
use crate::playlist::Previous;
use crate::shell;

fn speed_index(speed: f64) -> usize {
    SPEEDS.iter().position(|one| *one == speed).unwrap_or(2)
}

impl App {
    /// Returns false for a key that means nothing to Feather.
    pub(super) fn key(&self, key: VIRTUAL_KEY, control: bool, shift: bool, repeated: bool) -> bool {
        let (focused, arrows) = {
            let ui = self.ui.borrow();
            let arrows = match ui.focus {
                _ if ui.menu.is_some() => Arrows::Menu,
                Some(Part::Volume) => Arrows::Volume,
                Some(Part::List | Part::Recent(_)) => Arrows::List,
                _ => Arrows::Playback,
            };

            (ui.focus.is_some() || ui.menu.is_some(), arrows)
        };

        let command = input::command(key, control, shift, repeated, focused, arrows);

        if let Some(command) = command {
            self.command(command);
        }

        command.is_some()
    }

    pub(super) fn media_key(&self, lparam: LPARAM) -> Option<LRESULT> {
        let command = match ((lparam.0 >> 16) & 0x0fff) as u32 {
            key if key == APPCOMMAND_MEDIA_PLAY_PAUSE.0 => Command::TogglePlay,
            key if key == APPCOMMAND_MEDIA_PLAY.0 && self.is_stopped() => Command::TogglePlay,
            key if key == APPCOMMAND_MEDIA_PAUSE.0 && !self.is_stopped() => Command::TogglePlay,
            key if key == APPCOMMAND_MEDIA_STOP.0 && !self.is_stopped() => Command::TogglePlay,
            key if key == APPCOMMAND_MEDIA_NEXTTRACK.0 => Command::Next,
            key if key == APPCOMMAND_MEDIA_PREVIOUSTRACK.0 => Command::Previous,
            _ => return None,
        };
        self.command(command);

        Some(LRESULT(1))
    }

    /// The file waits for the user: it is paused or at its end.
    pub(super) fn is_stopped(&self) -> bool {
        self.with_session(|session| {
            let state = session.shared.state();

            state.paused || state.ended
        })
        .unwrap_or(false)
    }

    pub(super) fn set_volume(&self, volume: f32, muted: bool) {
        self.volume.set(volume.clamp(0.0, 1.0));
        self.muted.set(muted);
        self.remember(Change::Volume(self.volume.get(), muted));

        self.with_session(|session| session.set_volume(self.volume.get(), muted));
    }

    pub(super) fn seek_fraction(&self, fraction: f64) {
        if let Some(duration) = self.playing().1 {
            self.with_session(|session| session.seek_to(fraction * duration));
        }
    }

    /// Says what a key did, when the control that shows it is not on a video.
    fn say(&self, text: String, part: Part) {
        self.refresh();

        if self.playing().0 != Kind::Video
            || self.ui.borrow().shown && self.layout().part(part).is_some()
        {
            return;
        }

        self.label(text, Some(part), KEY_LABEL);
    }

    fn volume_text(&self) -> String {
        match self.muted.get() {
            true => "Muted".into(),
            false => format!("Volume {:.0} %", self.volume.get() * 100.0),
        }
    }

    pub(super) fn command(&self, command: Command) {
        let changes_the_test = matches!(
            command,
            Command::Speed(_)
                | Command::Faster(_)
                | Command::Open
                | Command::Tracks
                | Command::NextSound
                | Command::NextSubtitle
                | Command::Shift(_)
        );
        // A file that cannot be played has nothing to start or to run faster.
        let needs_playback = matches!(
            command,
            Command::TogglePlay | Command::Speed(_) | Command::Faster(_)
        );

        if changes_the_test && self.testing_a_file() || needs_playback && self.situation().failed {
            return;
        }

        match command {
            Command::TogglePlay => {
                self.with_session(Session::toggle_pause);
                let text = if self.is_stopped() {
                    "Paused"
                } else {
                    "Playing"
                };
                self.say(text.into(), Part::Play);
            }
            Command::Seek(seconds) => {
                let target = self.with_session(|session| {
                    session.seek_by(seconds);
                    let state = session.shared.state();

                    state.info.map(|_| state.target)
                });

                if let Some(target) = target.flatten() {
                    let time = layout::clock_text(target);
                    self.say(format!("{seconds:+} s  {time}"), Part::Seek);
                }
            }
            Command::Start => {
                self.with_session(|session| session.seek_to(0.0));
                self.say(layout::clock_text(0.0), Part::Seek);
            }
            Command::Volume(step) => {
                // Turning the knob ends mute.
                self.set_volume(self.volume.get() + step, false);
                self.say(self.volume_text(), Part::Volume);
            }
            Command::Mute => {
                self.set_volume(self.volume.get(), !self.muted.get());
                self.say(self.volume_text(), Part::Mute);
            }
            Command::FullScreen => {
                if self.windowed.get().is_some() || self.playing().0 == Kind::Video {
                    self.toggle_full_screen();
                }
            }
            Command::Escape => self.escape(),
            Command::Next => {
                let next = self.playlist.borrow().next();

                if let Some(next) = next {
                    self.start(next);
                }
            }
            Command::Previous => {
                let position = self.situation().position;
                let previous = self.playlist.borrow().previous(position);

                match previous {
                    Some(Previous::File(index)) => self.start(index),
                    Some(Previous::Start) => self.command(Command::Start),
                    None => {}
                }
            }
            Command::Faster(step) => {
                let index = speed_index(self.speed.get()) as i32 + step;
                let index = index.clamp(0, SPEEDS.len() as i32 - 1) as usize;
                self.command(Command::Speed(SPEEDS[index]));
            }
            Command::Speed(speed) => {
                self.speed.set(speed);
                self.with_session(|session| session.set_speed(speed));
                self.say(layout::speed_text(speed), Part::Speed);
            }
            Command::Step(forward) => {
                self.with_session(|session| session.step(forward));
            }
            Command::List => self.toggle_list(),
            Command::Open => {
                let files = shell::choose_files(self.window);
                self.open(files);
            }
            Command::Focus(back) => self.move_focus(back),
            Command::Press => {
                // Rows can have come since the menu was last drawn.
                self.settle_menu(&self.layout());
                let (focus, menu) = {
                    let ui = self.ui.borrow();

                    (ui.focus, ui.menu)
                };

                match (menu, focus) {
                    (Some((_, index)), _) => self.activate(Part::Choice(index)),
                    (None, Some(Part::List)) => {
                        let row = self.ui.borrow().list_focus;

                        if let Some(row) = row {
                            self.start(row);
                        }
                    }
                    (None, Some(Part::Seek)) => self.command(Command::TogglePlay),
                    (None, Some(part)) => self.activate(part),
                    (None, None) => {}
                }
            }
            Command::Move(step) => self.move_in(step),
            Command::Tracks => self.toggle_tracks(),
            Command::NextSound => self.next_sound(),
            Command::NextSubtitle => self.next_subtitle(),
            Command::Shift(seconds) => self.shift_subtitles(seconds),
        }

        self.refresh();
    }

    fn escape(&self) {
        let (menu, list) = {
            let ui = self.ui.borrow();

            (ui.menu.is_some(), ui.list)
        };

        if menu {
            self.ui.borrow_mut().menu = None;
        } else if list {
            self.toggle_list();
        } else if self.windowed.get().is_some() {
            self.toggle_full_screen();
        } else {
            self.ui.borrow_mut().focus = None;
        }
    }

    fn move_focus(&self, back: bool) {
        let layout = self.layout();
        let situation = self.situation();
        let current = self.playlist.borrow().current;
        let row = {
            let mut ui = self.ui.borrow_mut();
            ui.menu = None;
            ui.focus = input::next_focus(&layout, &situation, ui.focus, back);
            ui.list_focus = (ui.focus == Some(Part::List)).then_some(current);

            ui.list_focus
        };

        if let Some(row) = row {
            self.reveal(row);
        }
    }

    /// Scrolls the list so that the file at `index` is seen.
    fn reveal(&self, index: usize) {
        if let Some(list) = self.layout().list {
            let count = self.playlist.borrow().files.len();
            let mut ui = self.ui.borrow_mut();
            ui.scroll = layout::reveal(list, index, ui.scroll, count);
        }
    }

    /// Moves the highlight of the menu or of the list, or the focus along the recent files.
    fn move_in(&self, step: i32) {
        let count = self.playlist.borrow().files.len();
        let layout = self.layout();
        self.settle_menu(&layout);
        let row = {
            let mut ui = self.ui.borrow_mut();

            match ui.menu {
                Some((MenuKind::Speed, index)) => {
                    let index = (index as i32 + step).clamp(0, SPEEDS.len() as i32 - 1);
                    ui.menu = Some((MenuKind::Speed, index as usize));
                    return;
                }
                Some((MenuKind::Tracks, index)) => {
                    let index = layout::next_choice(&ui.rows, index, step);
                    ui.highlight(MenuKind::Tracks, index);
                    ui.reveal_highlight(&layout);
                    return;
                }
                None => {}
            }

            if let Some(Part::Recent(index)) = ui.focus {
                let next = Part::Recent((index as i32 + step).max(0) as usize);
                ui.focus = Some(next)
                    .filter(|next| layout.part(*next).is_some())
                    .or(ui.focus);
                return;
            }

            let Some(row) = ui.list_focus else {
                return;
            };
            let row = (row as i32 + step).clamp(0, count.saturating_sub(1) as i32) as usize;
            ui.list_focus = Some(row);

            row
        };
        self.reveal(row);
    }

    /// Uses a control, as a click or Space on it does.
    pub(super) fn activate(&self, part: Part) {
        if !layout::usable(part, &self.situation()) {
            return;
        }

        match part {
            Part::Play => self.command(Command::TogglePlay),
            Part::Previous => self.command(Command::Previous),
            Part::Next => self.command(Command::Next),
            Part::Mute => self.command(Command::Mute),
            Part::FullScreen => self.command(Command::FullScreen),
            Part::Files => self.command(Command::List),
            Part::Open => self.command(Command::Open),
            Part::Time => {
                let mut ui = self.ui.borrow_mut();
                ui.time_left = !ui.time_left;
            }
            Part::Speed => {
                let speed = self.speed.get();
                let mut ui = self.ui.borrow_mut();
                ui.menu = match ui.menu {
                    Some((MenuKind::Speed, _)) => None,
                    _ => Some((MenuKind::Speed, speed_index(speed))),
                };
                ui.tooltip = None;
            }
            Part::Tracks => self.command(Command::Tracks),
            Part::Update => self.press_update(self.update.get()),
            Part::Choice(index) => {
                let (menu, action) = {
                    let mut ui = self.ui.borrow_mut();

                    (ui.menu.take(), ui.action(index))
                };

                match (menu, action) {
                    (Some((MenuKind::Speed, _)), _) => {
                        self.command(Command::Speed(SPEEDS[index]));
                    }
                    (Some((MenuKind::Tracks, _)), Some(action)) => self.choose(action),
                    _ => {}
                }
            }
            Part::Recent(index) => self.open_recent(index),
            // SAFETY: the window is live, for this and the next two.
            Part::Minimize => unsafe {
                let _ = ShowWindow(self.window, SW_MINIMIZE);
            },
            Part::Maximize if self.windowed.get().is_some() => self.toggle_full_screen(),
            Part::Maximize => {
                let command = if self.maximized() {
                    SW_RESTORE
                } else {
                    SW_MAXIMIZE
                };
                // SAFETY: see above.
                let _ = unsafe { ShowWindow(self.window, command) };
            }
            Part::Close => self.close(),
            Part::Seek | Part::Volume | Part::List => {}
        }
    }

    fn toggle_list(&self) {
        if self.playing().0 == Kind::Empty {
            return;
        }

        let mut ui = self.ui.borrow_mut();
        ui.list = !ui.list;
        ui.list_hover = None;
        ui.list_focus = None;

        if ui.focus == Some(Part::List) {
            ui.focus = None;
        }
    }

    /// The window sends messages while it changes, and these ask `windowed` what it is by then.
    pub(super) fn toggle_full_screen(&self) {
        if let Some(before) = self.windowed.take() {
            before.restore(self.window);
            return;
        }

        self.windowed.set(Windowed::of(self.window));

        if let Some(before) = self.windowed.get() {
            before.fill_screen(self.window);
        }
    }
}
