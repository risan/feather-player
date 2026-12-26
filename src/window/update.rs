//! The update button and the menu items about updates. The work is done by `crate::update`, which a
//! thread waits for.

use std::process::Command;
use std::sync::mpsc::{Receiver, Sender};

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::{App, HWND, UPDATED};
use crate::memory::{Change, Store};
use crate::shell;
use crate::update::{self, Answer, Version};

/// What the window knows about a new version, which is what its button shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    None,
    Available(Version),
    /// The version, and how much of it is there in percent.
    Updating(Version, u8),
    /// The new program is in place and runs from the next start.
    Ready,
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
            State::Ready => ("Restart to update".into(), true),
            State::Failed(_) => ("Try update again".into(), true),
            State::NoAccess(version) => (format!("Download {version}"), true),
        })
    }

    /// The state after an answer, and what to tell the user. `own` is the version of this window.
    fn after(self, task: Task, answer: Answer, own: Version) -> (State, Option<String>) {
        if let State::Updating(version, _) = self {
            return match (task, answer) {
                (Task::Install, Answer::Percent(percent)) => {
                    (State::Updating(version, percent), None)
                }
                (Task::Install, Answer::Installed(_)) => (State::Ready, None),
                (Task::Install, Answer::NoAccess) => (
                    State::NoAccess(version),
                    Some("Feather Player cannot write to its folder".into()),
                ),
                (Task::Install, Answer::Failed(why)) => (State::Failed(version), Some(why)),
                (Task::Install, Answer::Current(on_disk)) if on_disk > own => (State::Ready, None),
                (Task::Install, Answer::Current(_)) => (State::None, Some(up_to_date(own))),
                // A check that ends while the update is under way.
                _ => (self, None),
            };
        }

        match answer {
            Answer::Found(version) => (State::Available(version), None),
            // Another window has updated the program.
            Answer::Current(on_disk) if on_disk > own => (State::Ready, None),
            Answer::Current(_) => (State::None, (task == Task::Asked).then(|| up_to_date(own))),
            Answer::Failed(why) => (self, (task == Task::Asked).then_some(why)),
            _ => (self, None),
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

    /// Cleans up after the last update, and looks for the next one if it is time. Called once, when
    /// the window has been up for a while, which also proves that the program before this one is
    /// not needed any more.
    pub(super) fn settled(&self) {
        let folder = self.folder.clone().filter(|_| self.memory.borrow().updates);

        self.wait_for(Task::Daily, |tell| {
            update::remove_old();

            if let Some(folder) = folder {
                update::check_daily(&folder, tell);
            }
        });
    }

    pub(super) fn check_for_updates(&self) {
        let folder = self.folder.clone();
        self.checking.set(true);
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
                self.notify(text);
            }

            if shown || !progress {
                self.refresh();
            }
        }
    }

    /// Does what the button says.
    pub(super) fn press_update(&self) {
        match self.update.get() {
            State::Available(version) | State::Failed(version) => {
                self.update.set(State::Updating(version, 0));
                // Why it failed before.
                self.ui.borrow_mut().label = None;
                self.wait_for(Task::Install, |tell| update::install(tell));
            }
            State::Ready => self.restart(),
            State::NoAccess(_) => shell::open_page(update::page()),
            State::None | State::Updating(..) => {}
        }
    }

    pub(super) fn toggle_daily(&self) {
        let on = !self.memory.borrow().updates;
        self.remember(Change::Updates(on));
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

        if started.is_ok() {
            self.close();
            return;
        }

        // Something took the program away. This one goes on.
        if let Some(folder) = self.folder.clone() {
            *self.store.borrow_mut() = Some(Store::open(folder).0);
        }

        if let Some(session) = self.session.borrow().as_ref().filter(|_| stopped) {
            session.toggle_pause();
        }

        self.notify("The new version could not be started".into());
    }

    /// Goes on where the program before this one was.
    pub(super) fn go_on(&self) {
        let Some(resume) = self.resume.take() else {
            return;
        };

        if let Some(session) = self.session.borrow().as_ref() {
            if let Some(position) = resume.position {
                session.seek_to(position);
            }

            if resume.paused {
                session.toggle_pause();
            }
        }
    }
}

#[cfg(test)]
mod tests {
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
        assert_eq!(after(Task::Asked, Answer::Current(own)), (updating, None));
        assert_eq!(after(Task::Daily, Answer::Found(new)), (updating, None));
    }

    #[test]
    fn a_program_that_another_window_has_updated_only_needs_a_restart() {
        let (own, new) = (version("0.1.0"), version("0.2.0"));

        for (state, task) in [
            (State::None, Task::Asked),
            (State::Ready, Task::Asked),
            (State::Updating(new, 0), Task::Install),
        ] {
            let after = state.after(task, Answer::Current(new), own);
            assert_eq!(after, (State::Ready, None));
        }
    }

    #[test]
    fn a_restart_hands_on_the_place_the_speed_and_the_pause() {
        for resume in [
            Resume {
                position: Some(12.345),
                paused: true,
                speed: 1.25,
            },
            Resume {
                position: None,
                paused: false,
                speed: 1.0,
            },
        ] {
            let [name, position, mode, speed] = resume.arguments();
            assert_eq!(name, "--resume");
            assert_eq!(Resume::parse(&position, &mode, &speed), Some(resume));
        }

        assert_eq!(Resume::parse("inf", "paused", "1"), None);
        assert_eq!(Resume::parse("1", "paused", "9"), None);
    }
}
