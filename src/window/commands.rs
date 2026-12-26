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
use crate::layout::{self, Action, Kind, Layout, MenuKind, Part, Row, SPEEDS};
use crate::memory::Change;
use crate::playlist::Previous;
use crate::shell::{self, Chosen, MenuState, RecentChoice};

/// Milliseconds that the label of a key stays.
const LABEL: u32 = 1000;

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
        self.remember(Change::Volume(self.volume.get(), muted));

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

    /// The rows of the tracks menu, as the file is now.
    pub(super) fn rows(&self) -> Vec<Row> {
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

    /// Keeps the highlight and the scroll of the tracks menu on its rows, which can come while it
    /// is open. Returns them.
    pub(super) fn settle_menu(&self, layout: &Layout) -> Vec<Row> {
        let open = matches!(self.ui.borrow().menu, Some((MenuKind::Tracks, _)));
        let (true, Some(button)) = (open, layout.part(Part::Tracks)) else {
            return Vec::new();
        };
        let rows = self.rows();
        let menu = layout::tracks_menu(button, layout.stage.bottom, &rows);
        let mut ui = self.ui.borrow_mut();

        let changed = ui.menu_rows != rows.len();

        if changed {
            ui.menu_rows = rows.len();
            // What the mouse held may be another row now.
            ui.hover = ui.hover.filter(|part| !matches!(part, Part::Choice(_)));
            ui.pressed = ui.pressed.filter(|part| !matches!(part, Part::Choice(_)));
        }

        ui.keep_highlight(&rows);
        ui.menu_scroll = match ui.menu {
            // The highlight stays in view when rows come.
            Some((_, at)) if changed => layout::reveal_row(menu, &rows, at, ui.menu_scroll),
            _ => layout::clamp_menu_scroll(menu, &rows, ui.menu_scroll),
        };

        rows
    }

    /// Opens the menu of sound and subtitles on the subtitles that are on, or closes it.
    fn toggle_tracks(&self) {
        let layout = self.layout();
        let Some(button) = layout.part(Part::Tracks) else {
            return;
        };
        let rows = self.rows();
        let menu = layout::tracks_menu(button, layout.stage.bottom, &rows);
        let on = |row: &Row| matches!(row, Row::Item { on: true, .. });
        let at = rows.iter().rposition(on).unwrap_or(0);
        let at = layout::next_choice(&rows, at, 0);
        let mut ui = self.ui.borrow_mut();
        ui.tooltip = None;

        if matches!(ui.menu, Some((MenuKind::Tracks, _))) {
            ui.menu = None;
            return;
        }

        ui.highlight(&rows, at);
        ui.menu_rows = rows.len();
        ui.menu_scroll = layout::reveal_row(menu, &rows, at, 0.0);
    }

    /// A choice of the tracks menu or of the right click menu.
    fn choose(&self, action: Action) {
        match action {
            Action::Sound(index) => {
                if let Some(session) = self.session.borrow().as_ref() {
                    session.choose_sound(index);
                }
            }
            Action::Subtitle(index) => {
                if let Some(session) = self.session.borrow().as_ref() {
                    session.choose_subtitle(index);
                }
            }
            Action::OpenSubtitle => {
                let file = self.sessions.get();
                // Runs its own message loop, so nothing is borrowed here, and the file may change.
                let chosen = shell::choose_subtitle(self.window);

                if let Some(path) = chosen.filter(|_| self.sessions.get() == file)
                    && let Some(session) = self.session.borrow().as_ref()
                {
                    session.open_subtitle(path);
                }
            }
        }

        self.keep_file();
    }

    /// A label that says what a key did to the tracks, which no control shows.
    fn announce(&self, text: String) {
        self.ui.borrow_mut().label = Some((text, None));
        self.set_timer(LABEL_TIMER, LABEL);
    }

    fn next_sound(&self) {
        let next = self.session.borrow().as_ref().and_then(|session| {
            let state = session.shared.state();
            let count = state.sounds.list.len();

            (count > 1).then(|| {
                let next = state.sounds.on.map_or(0, |on| (on + 1) % count);

                (next, state.sounds.list[next].name.clone())
            })
        });

        if let Some((next, name)) = next {
            self.choose(Action::Sound(next));
            self.announce(format!("Sound: {name}"));
        }
    }

    fn next_subtitle(&self) {
        let next = self.session.borrow().as_ref().and_then(|session| {
            let state = session.shared.state();
            state.info.filter(|info| info.has_video)?;
            let next = state.subtitles.next();
            let name = next.map(|next| state.subtitles.list[next].name.clone());

            Some((next, name, state.subtitles.list.is_empty()))
        });
        let Some((next, name, none)) = next else {
            return;
        };

        if none {
            self.announce("No subtitles".into());
            return;
        }

        self.choose(Action::Subtitle(next));
        self.announce(match name {
            Some(name) => format!("Subtitles: {name}"),
            None => "Subtitles off".into(),
        });
    }

    fn shift_subtitles(&self, seconds: f64) {
        let offset = self.session.borrow().as_ref().and_then(|session| {
            let video = session
                .shared
                .state()
                .info
                .is_some_and(|info| info.has_video);

            video.then(|| session.shift_subtitles(seconds))
        });

        if let Some(offset) = offset {
            self.announce(format!("Subtitles {offset:+.1} s"));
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

    /// Moves the highlight of the menu or of the list, or the focus along the recent files.
    fn move_in(&self, step: i32) {
        let count = self.playlist.borrow().files.len();
        let layout = self.layout();
        let rows = self.settle_menu(&layout);
        let row = {
            let mut ui = self.ui.borrow_mut();

            match ui.menu {
                Some((MenuKind::Speed, index)) => {
                    let index = (index as i32 + step).clamp(0, SPEEDS.len() as i32 - 1);
                    ui.menu = Some((MenuKind::Speed, index as usize));
                    return;
                }
                Some((MenuKind::Tracks, index)) => {
                    let index = layout::next_choice(&rows, index, step);
                    ui.highlight(&rows, index);

                    if let Some(button) = layout.part(Part::Tracks) {
                        let menu = layout::tracks_menu(button, layout.stage.bottom, &rows);
                        ui.menu_scroll = layout::reveal_row(menu, &rows, index, ui.menu_scroll);
                    }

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
                let Some((kind, _)) = self.ui.borrow_mut().menu.take() else {
                    return;
                };

                match kind {
                    MenuKind::Speed => self.command(Command::Speed(SPEEDS[index])),
                    MenuKind::Tracks => {
                        if let Some(Row::Item {
                            action,
                            enabled: true,
                            ..
                        }) = self.rows().get(index)
                        {
                            self.choose(*action);
                        }
                    }
                }
            }
            Part::Recent(index) => {
                let path = self
                    .memory
                    .borrow()
                    .files
                    .get(index)
                    .map(|entry| entry.path.clone());

                if let Some(path) = path {
                    self.play_list(vec![path]);
                }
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

    /// Removes a recent file, or all of them, as the user chooses in a small menu.
    fn recent_menu(&self, index: usize, point: POINT) {
        let path = self
            .memory
            .borrow()
            .files
            .get(index)
            .map(|entry| entry.path.clone());
        let Some(path) = path else {
            return;
        };

        // Runs its own message loop until it is closed, so nothing is borrowed here.
        match shell::recent_menu(self.window, point.x, point.y) {
            Some(RecentChoice::Remove) => self.remember(Change::Remove(path)),
            Some(RecentChoice::Clear) => self.remember(Change::Clear),
            None => {}
        }

        self.refresh();
    }

    /// The menu of a right click, or of the menu key. None leaves the message to Windows, which
    /// shows the window's own menu for the title bar.
    pub(super) fn context_menu(&self, lparam: LPARAM) -> Option<LRESULT> {
        let mut point = POINT {
            x: i32::from(lparam.0 as i16),
            y: i32::from((lparam.0 >> 16) as i16),
        };

        let layout = self.layout();
        let scale = 96.0 / self.dpi();
        let focus = self.ui.borrow().focus;
        let under;

        // SAFETY: the points are writable and the window is live.
        unsafe {
            // The menu key gives no place: the focused recent file, or the middle of the window.
            if point.x == -1 && point.y == -1 {
                let (width, height) = self.size();
                point = POINT {
                    x: width as i32 / 2,
                    y: height as i32 / 2,
                };
                under = focus.filter(|part| matches!(part, Part::Recent(_)));

                if let Some(row) = under.and_then(|part| layout.part(part)) {
                    point = POINT {
                        x: ((row.left + 10.0) / scale) as i32,
                        y: (row.bottom / scale) as i32,
                    };
                }

                let _ = ClientToScreen(self.window, &mut point);
            } else {
                let mut client = point;
                let _ = ScreenToClient(self.window, &mut client);
                let (x, y) = (client.x as f32 * scale, client.y as f32 * scale);

                if layout.title.bottom > y {
                    return None;
                }

                under = layout.at(x, y);
            }
        }

        if let Some(Part::Recent(index)) = under {
            self.recent_menu(index, point);
            return Some(LRESULT(0));
        }

        let (kind, _) = self.playing();
        let situation = self.situation();
        let offered = self.update.get();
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
                tracks: self.rows(),
                update: offered.button(),
                can_check: !self.checking.get(),
                daily: self.memory.borrow().updates,
            }
        };
        {
            let mut ui = self.ui.borrow_mut();
            ui.context = true;
            ui.menu = None;
            ui.tooltip = None;
        }
        self.refresh();
        let file = self.sessions.get();
        // Runs its own message loop until it is closed, so nothing is borrowed here, and the file
        // may change.
        let chosen = shell::context_menu(self.window, point.x, point.y, &state);
        self.ui.borrow_mut().context = false;

        match chosen {
            Some(Chosen::Command(command)) => self.command(command),
            Some(Chosen::Track(action)) if self.sessions.get() == file => self.choose(action),
            Some(Chosen::ShowInExplorer) => {
                if let Some(path) = self.playlist.borrow().current() {
                    shell::show_in_explorer(path);
                }
            }
            Some(Chosen::Update) => self.press_update(offered),
            Some(Chosen::CheckForUpdates) => self.check_for_updates(),
            Some(Chosen::CheckDaily) => self.toggle_daily(),
            Some(Chosen::Track(_)) | None => {}
        }

        self.refresh();

        Some(LRESULT(0))
    }
}
