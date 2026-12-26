//! What the keys, the controls and the right click menu do.

use windows::Win32::Foundation::{LPARAM, LRESULT, POINT};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    ScreenToClient,
};
use windows::Win32::System::SystemServices::{
    APPCOMMAND_MEDIA_NEXTTRACK, APPCOMMAND_MEDIA_PAUSE, APPCOMMAND_MEDIA_PLAY,
    APPCOMMAND_MEDIA_PLAY_PAUSE, APPCOMMAND_MEDIA_PREVIOUSTRACK, APPCOMMAND_MEDIA_STOP,
};
use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::{App, LABEL_TIMER};
use crate::input::{self, Arrows, Command};
use crate::layout::{self, Kind, Part, SPEEDS};
use crate::playlist::Previous;
use crate::shell::{self, Chosen, MenuState};

/// Milliseconds that the label of a key stays.
const LABEL: u32 = 1000;

fn speed_index(speed: f64) -> usize {
    SPEEDS.iter().position(|one| *one == speed).unwrap_or(2)
}

impl App {
    /// Returns false for a key that means nothing to Wren.
    pub(super) fn key(&self, key: VIRTUAL_KEY, control: bool, shift: bool, repeated: bool) -> bool {
        let (focused, arrows) = {
            let ui = self.ui.borrow();
            let arrows = match ui.focus {
                _ if ui.menu.is_some() => Arrows::Menu,
                Some(Part::Volume) => Arrows::Volume,
                Some(Part::List) => Arrows::List,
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

    fn is_stopped(&self) -> bool {
        self.session.borrow().as_ref().is_some_and(|session| {
            let state = session.shared.state();

            state.paused || state.ended
        })
    }

    fn position(&self) -> f64 {
        self.session
            .borrow()
            .as_ref()
            .map_or(0.0, |session| session.shared.state().position())
    }

    pub(super) fn set_volume(&self, volume: f32, muted: bool) {
        self.volume.set(volume.clamp(0.0, 1.0));
        self.muted.set(muted);

        if let Some(session) = self.session.borrow().as_ref() {
            session.set_volume(self.volume.get(), muted);
        }
    }

    fn set_speed(&self, speed: f64) {
        self.speed.set(speed);

        if let Some(session) = self.session.borrow().as_ref() {
            session.set_speed(speed);
        }
    }

    pub(super) fn seek_fraction(&self, fraction: f64) {
        let Some(duration) = self.playing().1 else {
            return;
        };

        if let Some(session) = self.session.borrow().as_ref() {
            session.seek_to(fraction * duration);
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

        self.ui.borrow_mut().label = Some((text, Some(part)));
        self.set_timer(LABEL_TIMER, LABEL);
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
            Command::Speed(_) | Command::Faster(_) | Command::Open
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
                if let Some(session) = self.session.borrow().as_ref() {
                    session.toggle_pause();
                }

                let text = if self.is_stopped() {
                    "Paused"
                } else {
                    "Playing"
                };
                self.say(text.into(), Part::Play);
            }
            Command::Seek(seconds) => {
                let target = self.session.borrow().as_ref().and_then(|session| {
                    session.seek_by(seconds);
                    let state = session.shared.state();

                    state.info.map(|_| state.target)
                });

                if let Some(target) = target {
                    let time = layout::clock_text(target);
                    self.say(format!("{seconds:+} s  {time}"), Part::Seek);
                }
            }
            Command::Start => {
                if let Some(session) = self.session.borrow().as_ref() {
                    session.seek_to(0.0);
                }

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
                let previous = self.playlist.borrow().previous(self.position());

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
                self.set_speed(speed);
                self.say(layout::speed_text(speed), Part::Speed);
            }
            Command::Step(forward) => {
                if let Some(session) = self.session.borrow().as_ref() {
                    session.step(forward);
                }
            }
            Command::List => self.toggle_list(),
            Command::Open => {
                let files = shell::choose_files(self.window);
                self.open(files);
            }
            Command::Focus(back) => self.move_focus(back),
            Command::Press => {
                let (focus, menu) = {
                    let ui = self.ui.borrow();

                    (ui.focus, ui.menu)
                };

                match (menu, focus) {
                    (Some(index), _) => self.activate(Part::Choice(index)),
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

    /// Moves the highlight of the menu or of the list.
    fn move_in(&self, step: i32) {
        let count = self.playlist.borrow().files.len();
        let row = {
            let mut ui = self.ui.borrow_mut();

            if let Some(index) = ui.menu {
                let index = (index as i32 + step).clamp(0, SPEEDS.len() as i32 - 1);
                ui.menu = Some(index as usize);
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
                    Some(_) => None,
                    None => Some(speed_index(speed)),
                };
                ui.tooltip = None;
            }
            Part::Choice(index) => {
                self.ui.borrow_mut().menu = None;
                self.command(Command::Speed(SPEEDS[index]));
            }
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

    pub(super) fn toggle_full_screen(&self) {
        // SAFETY: the window is live, and both structures carry their size. No borrow is held while
        // the calls send messages back.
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
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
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
                SWP_NOOWNERZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )
            .ok();
        }
    }

    /// The menu of a right click, or of the menu key. None leaves the message to Windows, which
    /// shows the window's own menu for the title bar.
    pub(super) fn context_menu(&self, lparam: LPARAM) -> Option<LRESULT> {
        let mut point = POINT {
            x: i32::from(lparam.0 as i16),
            y: i32::from((lparam.0 >> 16) as i16),
        };

        // SAFETY: the points are writable and the window is live.
        unsafe {
            // The menu key gives no place.
            if point.x == -1 && point.y == -1 {
                let (width, height) = self.size();
                point = POINT {
                    x: width as i32 / 2,
                    y: height as i32 / 2,
                };
                let _ = ClientToScreen(self.window, &mut point);
            } else {
                let mut client = point;
                let _ = ScreenToClient(self.window, &mut client);
                let y = client.y as f32 * 96.0 / self.dpi();

                if self.layout().title.bottom > y {
                    return None;
                }
            }
        }

        let (kind, _) = self.playing();
        let situation = self.situation();
        let state = {
            MenuState {
                file: kind != Kind::Empty,
                playing: kind != Kind::Empty && !self.is_stopped(),
                playable: kind != Kind::Empty && !situation.failed,
                video: kind == Kind::Video,
                previous: kind != Kind::Empty && layout::usable(Part::Previous, &situation),
                next: layout::usable(Part::Next, &situation),
                list: self.ui.borrow().list,
                full_screen: self.windowed.get().is_some(),
                speed: self.speed.get(),
            }
        };
        {
            let mut ui = self.ui.borrow_mut();
            ui.context = true;
            ui.menu = None;
            ui.tooltip = None;
        }
        self.refresh();
        // Runs its own message loop until it is closed, so nothing is borrowed here.
        let chosen = shell::context_menu(self.window, point.x, point.y, &state);
        self.ui.borrow_mut().context = false;

        match chosen {
            Some(Chosen::Command(command)) => self.command(command),
            Some(Chosen::ShowInExplorer) => {
                if let Some(path) = self.playlist.borrow().current() {
                    shell::show_in_explorer(path);
                }
            }
            None => {}
        }

        self.refresh();

        Some(LRESULT(0))
    }
}
