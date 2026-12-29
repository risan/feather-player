//! The update button and the menu items about updates. The work is done by `crate::update`, which a
//! thread waits for.

use std::os::windows::io::AsRawHandle;
use std::process::{Child, Command};
use std::sync::mpsc::{Receiver, Sender};

use windows::Win32::Foundation::{HANDLE, LPARAM, WAIT_FAILED, WAIT_TIMEOUT, WPARAM};
use windows::Win32::System::Threading::{WaitForInputIdle, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::{App, HWND, NOTICE, SETTLE_TIMER, UPDATED};
use crate::memory::{self, Change, Store};
use crate::player::Session;
use crate::shell;
use crate::update::{self, Answer, Version};

/// How often a window that stays open looks whether the daily check is due, in milliseconds.
const LOOK_AGAIN: u32 = 60 * 60 * 1000;
/// How long a check may take to answer, in milliseconds. Its answer takes the place of the label.
const LOOKING: u32 = 60 * 1000;
/// How long the new program may take to show its window, in milliseconds.
const START_LIMIT: u32 = 5000;
/// How long it must then stay, in milliseconds.
const STAY: u32 = 200;

/// What the window knows about a new version, which is what its button shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    None,
    Available(Version),
    /// The version, and how much of it is there in percent.
    Updating(Version, u8),
    /// The new program is in place and runs from the next start.
    Ready(Version),
    Failed(Version),
    /// The user has to get this version by hand: the program's folder cannot be written.
    NoAccess(Version),
}

/// Who asked for what is answered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Task {
    Daily,
    /// A check from the menu.
    Asked,
    Install,
}

/// Both ends of what the threads tell the window.
pub type Answers = (Sender<(Task, Answer)>, Receiver<(Task, Answer)>);

impl State {
    /// The words of the button, and whether it can be pressed.
    pub fn button(self) -> Option<(String, bool)> {
        Some(match self {
            State::None => return None,
            State::Available(version) => (format!("Update to {version}"), true),
            State::Updating(_, percent) => (format!("Updating {percent} %"), false),
            State::Ready(_) => ("Restart to update".into(), true),
            State::Failed(_) => ("Try update again".into(), true),
            State::NoAccess(version) => (format!("Download {version}"), true),
        })
    }

    /// The version that an install has dealt with.
    fn dealt_with(self) -> Option<Version> {
        match self {
            State::Ready(version) | State::Failed(version) | State::NoAccess(version) => {
                Some(version)
            }
            State::None | State::Available(_) | State::Updating(..) => None,
        }
    }

    /// The state after an answer, and what to tell the user. `own` is the version of this window.
    fn after(self, task: Task, answer: Answer, own: Version) -> (State, Option<String>) {
        if let State::Updating(version, _) = self {
            return match (task, answer) {
                (Task::Install, Answer::Percent(percent)) => {
                    (State::Updating(version, percent), None)
                }
                (Task::Install, Answer::Installed(version)) => (State::Ready(version), None),
                (Task::Install, Answer::NoAccess) => (
                    State::NoAccess(version),
                    Some("Feather Player cannot write to its folder".into()),
                ),
                (Task::Install, Answer::Failed(why)) => (State::Failed(version), Some(why)),
                (Task::Install, Answer::Current(on_disk)) if on_disk > own => {
                    (State::Ready(on_disk), None)
                }
                (Task::Install, Answer::Current(_)) => (State::None, Some(up_to_date(own))),
                // A check that ends while the update is under way.
                _ => (self, (task == Task::Asked).then(|| self.answer(own))),
            };
        }

        let asked = task == Task::Asked;
        // A check that began before the install can answer after it, and then knows less.
        let dealt_with = self.dealt_with();
        let state = match answer {
            Answer::Failed(why) => return (self, asked.then_some(why)),
            Answer::Found(version) if dealt_with.is_none_or(|known| version > known) => {
                State::Available(version)
            }
            // Another window has updated the program.
            Answer::Current(on_disk)
                if on_disk > own
                    && (dealt_with.is_none_or(|known| on_disk >= known)
                        || asked && !matches!(self, State::Ready(_))) =>
            {
                State::Ready(on_disk)
            }
            Answer::Current(_) if dealt_with.is_none() => State::None,
            // The user wants to know how it is now, whatever went wrong before.
            Answer::Found(version) if asked && matches!(self, State::Failed(_)) => {
                State::Available(version)
            }
            Answer::Current(_) if asked && !matches!(self, State::Ready(_)) => State::None,
            _ => self,
        };

        (state, asked.then(|| state.answer(own)))
    }

    /// What a check that the user asked for says.
    fn answer(self, own: Version) -> String {
        match self {
            State::None => up_to_date(own),
            State::Updating(version, _) => format!("Updating to {version}"),
            State::Ready(version) => format!("Restart to update to {version}"),
            State::Available(version) | State::Failed(version) | State::NoAccess(version) => {
                format!("Feather Player {version} is available")
            }
        }
    }

    /// What pressing the button does, for its tooltip.
    pub fn hint(self) -> &'static str {
        match self {
            State::None | State::Updating(..) => "",
            State::Available(_) | State::Failed(_) => "Installs while you go on",
            State::Ready(_) => "Starts the new version at the same place",
            State::NoAccess(_) => "Opens the download page",
        }
    }
}

fn up_to_date(own: Version) -> String {
    format!("Feather Player {own} is up to date")
}

/// What a restarted player goes on with. `Resume::arguments` and `Resume::parse` belong to two
/// versions of Feather, so these arguments must keep their meaning.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resume {
    /// Seconds. None when the file was not open yet.
    pub position: Option<f64>,
    pub paused: bool,
    pub speed: f64,
}

impl Resume {
    fn arguments(self) -> [String; 4] {
        [
            "--resume".into(),
            self.position
                .map_or("-".into(), |position| position.to_string()),
            if self.paused { "paused" } else { "playing" }.into(),
            self.speed.to_string(),
        ]
    }

    /// Reads what follows `--resume`.
    pub fn parse(position: &str, mode: &str, speed: &str) -> Option<Resume> {
        let position = match position {
            "-" => None,
            position => Some(
                position
                    .parse()
                    .ok()
                    .filter(|position: &f64| position.is_finite() && *position >= 0.0)?,
            ),
        };

        Some(Resume {
            position,
            paused: mode == "paused",
            speed: speed
                .parse()
                .ok()
                .filter(|speed| (0.5..=2.0).contains(speed))?,
        })
    }
}

/// Whether the daily check is on, and what was chosen here and is not in the file yet. The file may
/// be busy or broken for long, and must not undo the choice.
fn daily(chosen: Option<bool>, in_file: bool) -> (bool, Option<bool>) {
    match chosen.filter(|chosen| *chosen != in_file) {
        Some(chosen) => (chosen, Some(chosen)),
        None => (in_file, None),
    }
}

/// Waits until the program waits for its user. One that ends before that did not start.
fn is_up(program: Child) -> bool {
    let handle = HANDLE(program.as_raw_handle());

    // A program that is about to end counts as waiting too, so it must also go on for a moment. One
    // that is only slow is there.
    // SAFETY: the handle is open as long as `program` is there.
    unsafe {
        WaitForInputIdle(handle, START_LIMIT) != WAIT_FAILED.0
            && WaitForSingleObject(handle, STAY) == WAIT_TIMEOUT
    }
}

impl App {
    /// Does `work` on a thread. It hands its answers to the window.
    fn wait_for(&self, task: Task, work: impl FnOnce(&mut dyn FnMut(Answer)) + Send + 'static) {
        let answers = self.answers.0.clone();
        let window = self.window.0 as isize;

        std::thread::spawn(move || {
            work(&mut |answer| {
                answers.send((task, answer)).ok();
                // SAFETY: posting to a window that is gone only fails.
                unsafe {
                    PostMessageW(Some(HWND(window as *mut _)), UPDATED, WPARAM(0), LPARAM(0)).ok()
                };
            });
        });
    }

    /// Cleans up after the last update, and looks for the next one if it is time. Called when the
    /// window has been up for a while, which also proves that the program before this one is not
    /// needed any more, and then again and again.
    pub(super) fn settled(&self) {
        self.set_timer(SETTLE_TIMER, LOOK_AGAIN);
        self.read_daily();
        // What the user has just chosen here may not be written yet.
        let folder = self.folder.clone().filter(|_| self.memory.borrow().updates);

        self.wait_for(Task::Daily, |tell| {
            update::remove_old();

            // Another window may have turned the daily check off as well.
            if let Some(folder) = folder
                && memory::read(&folder).is_ok_and(|memory| memory.updates)
            {
                update::check_daily(&folder, tell);
            }
        });
    }

    pub(super) fn check_for_updates(&self) {
        let folder = self.folder.clone();
        self.checking.set(true);
        self.label("Looking for updates\u{2026}".into(), None, LOOKING);
        self.wait_for(Task::Asked, move |tell| {
            update::check(folder.as_deref(), tell);
        });
    }

    pub(super) fn updated(&self) {
        while let Ok((task, answer)) = self.answers.1.try_recv() {
            let progress = matches!(answer, Answer::Percent(_));
            let (state, text) = self.update.get().after(task, answer, Version::current());
            self.update.set(state);

            if task == Task::Asked {
                self.checking.set(false);
            }

            let shown = self.ui.borrow().shown;

            // A film whose controls are away is not disturbed, unless the user has just asked. The
            // button says that something went wrong, once it is seen.
            if let Some(text) = text.filter(|_| shown || task == Task::Asked) {
                self.label(text, None, NOTICE);
            }

            if shown || !progress {
                self.refresh();
            }
        }
    }

    /// Does what the button said when the user chose it. An answer can have changed it since.
    pub(super) fn press_update(&self, seen: State) {
        if self.update.get() != seen {
            return;
        }

        match seen {
            State::Available(version) | State::Failed(version) => {
                self.update.set(State::Updating(version, 0));
                // Why it failed before.
                self.ui.borrow_mut().label = None;
                self.wait_for(Task::Install, |tell| update::install(tell));
            }
            State::Ready(_) => self.restart(),
            State::NoAccess(_) => shell::open_page(update::page()),
            State::None | State::Updating(..) => {}
        }
    }

    pub(super) fn toggle_daily(&self) {
        let on = !self.memory.borrow().updates;
        self.remember(Change::Updates(on));
        self.daily_chosen.set(Some(on));
    }

    /// Takes over whether the daily check is on: another window may have changed it.
    pub(super) fn read_daily(&self) {
        if let Some(folder) = &self.folder
            && let Ok(memory) = memory::read(folder)
        {
            let (on, waiting) = daily(self.daily_chosen.get(), memory.updates);
            self.memory.borrow_mut().updates = on;
            self.daily_chosen.set(waiting);
        }
    }

    /// Starts the new program with what plays now, and closes this window. The new one starts while
    /// this window is still there, because Windows then lets it come to the front.
    fn restart(&self) {
        let mut resume = Resume {
            position: None,
            paused: false,
            speed: self.speed.get(),
        };
        let mut file = None;
        let mut stopped = false;

        if let Some(session) = self.session.borrow().as_ref() {
            let (paused, ended) = {
                let state = session.shared.state();

                (state.paused, state.ended)
            };
            stopped = !paused && !ended;

            // Two windows must not be heard at once.
            if stopped {
                session.toggle_pause();
            }

            let state = session.shared.state();
            file = Some(session.path.clone());
            resume.paused = paused;
            // Just before the end of a file that has ended, so that it ends again.
            resume.position = state.info.map(|info| {
                let last = info.duration.map_or(f64::MAX, |duration| duration - 0.1);

                state.position().min(last).max(0.0)
            });
        }

        // The new program reads at its start what this one remembers.
        self.finish();
        let started = std::env::current_exe().and_then(|exe| {
            Command::new(exe)
                .args(resume.arguments())
                .args(file)
                .spawn()
        });

        if started.is_ok_and(is_up) {
            self.close();
            return;
        }

        // Something took the program away, or broke it. This one goes on.
        if let Some(folder) = self.folder.clone() {
            *self.store.borrow_mut() = Some(Store::open(folder).0);
        }

        if stopped {
            self.with_session(Session::toggle_pause);
        }

        self.label("The new version could not be started".into(), None, NOTICE);
    }

    /// Goes on where the program before this one was.
    pub(super) fn go_on(&self) {
        let Some(resume) = self.resume.take() else {
            return;
        };

        self.with_session(|session| {
            if let Some(position) = resume.position {
                session.seek_to(position);
            }

            if resume.paused {
                session.toggle_pause();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::process::Stdio;

    use super::*;

    fn version(text: &str) -> Version {
        match Answer::parse(&format!("found {text}")) {
            Some(Answer::Found(version)) => version,
            _ => panic!("{text}"),
        }
    }

    #[test]
    fn the_button_goes_from_an_update_to_a_restart() {
        let (own, new) = (version("0.1.0"), version("0.2.0"));
        let mut state = State::None;
        let mut words = Vec::new();

        for (task, answer) in [
            (Task::Daily, Answer::Found(new)),
            (Task::Install, Answer::Percent(42)),
            (Task::Install, Answer::Installed(new)),
        ] {
            // The button was pressed.
            if task == Task::Install && state == State::Available(new) {
                state = State::Updating(new, 0);
            }

            let (after, said) = state.after(task, answer, own);
            state = after;
            words.push(state.button().unwrap().0);
            assert_eq!(said, None);
        }

        assert_eq!(
            words,
            ["Update to 0.2.0", "Updating 42 %", "Restart to update"]
        );
    }

    #[test]
    fn a_daily_check_says_nothing_and_one_from_the_menu_answers() {
        let (own, new) = (version("0.1.0"), version("0.2.0"));
        let offline = || Answer::Failed("Could not reach GitHub".into());
        let after = |state: State, task, answer| state.after(task, answer, own);

        assert_eq!(
            after(State::None, Task::Daily, offline()),
            (State::None, None)
        );
        assert_eq!(
            after(State::None, Task::Daily, Answer::Current(own)),
            (State::None, None)
        );
        assert_eq!(
            after(State::None, Task::Asked, offline()),
            (State::None, Some("Could not reach GitHub".into()))
        );
        assert_eq!(
            after(State::None, Task::Asked, Answer::Current(own)),
            (
                State::None,
                Some("Feather Player 0.1.0 is up to date".into())
            )
        );
        // A release that was taken back.
        assert_eq!(
            after(State::Available(new), Task::Daily, Answer::Current(own)),
            (State::None, None)
        );
    }

    #[test]
    fn a_failure_can_be_tried_again_and_a_check_never_interrupts_an_update() {
        let (own, new) = (version("0.1.0"), version("0.2.0"));
        let updating = State::Updating(new, 7);
        let after = |task, answer| updating.after(task, answer, own);

        assert_eq!(
            after(Task::Install, Answer::Failed("no".into())),
            (State::Failed(new), Some("no".into()))
        );
        assert_eq!(
            after(Task::Install, Answer::NoAccess).0,
            State::NoAccess(new)
        );
        assert_eq!(
            after(Task::Asked, Answer::Current(own)),
            (updating, Some("Updating to 0.2.0".into()))
        );
        assert_eq!(after(Task::Daily, Answer::Found(new)), (updating, None));
    }

    #[test]
    fn a_late_answer_only_counts_after_an_install_when_it_is_newer() {
        let (own, new, newer) = (version("0.1.0"), version("0.2.0"), version("0.3.0"));

        for (state, answer) in [
            (State::Ready(new), Answer::Installed(new)),
            (State::Failed(new), Answer::Failed("no".into())),
            (State::NoAccess(new), Answer::NoAccess),
        ] {
            for late in [Answer::Found(new), Answer::Current(own)] {
                // The check answers before the install does, and after it.
                let updating = State::Updating(new, 7);
                let (before, _) = updating.after(Task::Daily, late.clone(), own);
                assert_eq!(before.after(Task::Install, answer.clone(), own).0, state);
                assert_eq!(state.after(Task::Daily, late, own), (state, None));
            }

            let found = state.after(Task::Daily, Answer::Found(newer), own);
            assert_eq!(found, (State::Available(newer), None));
        }

        // Two installs, and a check from between them.
        let ready = State::Ready(newer);
        assert_eq!(ready.after(Task::Daily, Answer::Current(new), own).0, ready);
    }

    #[test]
    fn a_program_that_another_window_has_updated_only_needs_a_restart() {
        let (own, new) = (version("0.1.0"), version("0.2.0"));

        for (state, task) in [
            (State::None, Task::Asked),
            (State::Ready(new), Task::Asked),
            (State::Failed(new), Task::Daily),
            (State::Updating(new, 0), Task::Install),
        ] {
            let after = state.after(task, Answer::Current(new), own);
            assert_eq!(after.0, State::Ready(new));
        }
    }

    #[test]
    fn a_check_from_the_menu_always_answers() {
        let (own, new) = (version("0.1.0"), version("0.2.0"));
        let says = |state: State, answer| {
            let (state, text) = state.after(Task::Asked, answer, own);

            (state, text.unwrap())
        };
        let available = "Feather Player 0.2.0 is available".to_string();

        // An update that failed can be found again, and then starts afresh.
        for before in [State::None, State::Failed(new)] {
            let after = says(before, Answer::Found(new));
            assert_eq!(after, (State::Available(new), available.clone()));
        }

        let after = says(State::NoAccess(new), Answer::Found(new));
        assert_eq!(after, (State::NoAccess(new), available));

        // Another window put an older one in place than the one that failed here.
        let between = version("0.1.5");
        let after = says(State::Failed(new), Answer::Current(between));
        let restart = "Restart to update to 0.1.5".into();
        assert_eq!(after, (State::Ready(between), restart));

        let after = says(State::Failed(new), Answer::Current(own));
        let none = "Feather Player 0.1.0 is up to date".into();
        assert_eq!(after, (State::None, none));

        // The one that is in place already, also when the check began before it was.
        for answer in [
            Answer::Found(new),
            Answer::Current(new),
            Answer::Current(own),
        ] {
            let after = says(State::Ready(new), answer);
            let restart = "Restart to update to 0.2.0".into();
            assert_eq!(after, (State::Ready(new), restart));
        }
    }

    #[test]
    fn a_program_that_ends_at_once_did_not_start() {
        let system = std::env::var("SystemRoot").unwrap();
        // One that never has a window, and one that could have.
        for program in ["whoami.exe", "rundll32.exe"] {
            let child = Command::new(format!("{system}\\System32\\{program}"))
                .stdout(Stdio::null())
                .spawn()
                .unwrap();

            assert!(!is_up(child), "{program}");
        }
    }

    #[test]
    fn a_choice_of_the_daily_check_stays_until_the_file_has_it() {
        assert_eq!(daily(Some(false), true), (false, Some(false)));
        assert_eq!(daily(Some(false), false), (false, None));
        // From then on, another window may change it.
        assert_eq!(daily(None, true), (true, None));
    }

    /// Word by word, because 0.1.0 is one end of it on the PCs of users.
    #[test]
    fn a_restart_hands_on_the_place_the_speed_and_the_pause() {
        for (arguments, resume) in [
            (
                ["--resume", "12.345", "paused", "1.25"],
                Resume {
                    position: Some(12.345),
                    paused: true,
                    speed: 1.25,
                },
            ),
            (
                ["--resume", "-", "playing", "1"],
                Resume {
                    position: None,
                    paused: false,
                    speed: 1.0,
                },
            ),
        ] {
            assert_eq!(resume.arguments(), arguments);
            let [_, position, mode, speed] = arguments;
            assert_eq!(Resume::parse(position, mode, speed), Some(resume));
        }

        assert_eq!(Resume::parse("inf", "paused", "1"), None);
        assert_eq!(Resume::parse("1", "paused", "9"), None);
    }
}
