//! Looks at the file system for the window, which must not wait for it: a folder on a network can
//! take long. One thread does the work, and only the newest request counts.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use crate::playlist;

#[derive(Debug, PartialEq)]
pub enum Request {
    /// What was chosen, when it cannot be played as it is: several files, a folder, or a name that
    /// does not say what it is.
    Open(Vec<PathBuf>),
    /// The folder of the one file that plays.
    Siblings(PathBuf),
}

#[derive(Debug, PartialEq)]
pub enum Answer {
    /// Play these, from the first.
    Play(Vec<PathBuf>),
    /// The folder of the file that plays.
    Siblings(Vec<PathBuf>),
    /// Nothing to play, and why.
    Nothing(&'static str),
}

fn folder(path: &Path) -> Answer {
    match playlist::read_folder(path) {
        Ok(files) if files.is_empty() => Answer::Nothing("This folder has no video or music files"),
        Ok(files) => Answer::Play(files),
        Err(_) => Answer::Nothing("Feather Player cannot open this folder"),
    }
}

/// Whether the path is a folder, which can be named like a file. What its own folder says about it
/// costs no look at the path itself, which for a pipe would open it.
fn is_folder(path: &Path) -> bool {
    let Some(Ok(mut entries)) = path.parent().map(std::fs::read_dir) else {
        return false;
    };

    entries.any(|entry| {
        entry.is_ok_and(|entry| {
            playlist::same_name(Path::new(&entry.file_name()), path)
                && entry.file_type().is_ok_and(|kind| kind.is_dir())
        })
    })
}

fn answer(request: Request) -> Option<Answer> {
    match request {
        Request::Open(mut paths) => Some(match paths.as_slice() {
            [only] if only.is_dir() => folder(only),
            _ => {
                playlist::sort(&mut paths);
                Answer::Play(paths)
            }
        }),
        Request::Siblings(path) => {
            let parent = path.parent()?;
            let files = playlist::read_folder(parent).ok()?;

            if !files.iter().any(|file| playlist::same_name(file, &path)) && is_folder(&path) {
                return Some(folder(&path));
            }

            Some(Answer::Siblings(files))
        }
    }
}

#[derive(Default)]
struct Slots {
    /// Counts the requests.
    asked: u64,
    request: Option<Request>,
    answer: Option<(u64, Answer)>,
}

#[derive(Default)]
struct Link {
    slots: Mutex<Slots>,
    wake: Condvar,
}

impl Link {
    fn slots(&self) -> MutexGuard<'_, Slots> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Reader(Arc<Link>);

impl Reader {
    /// `answered` runs on the reader's thread when there is an answer to take.
    pub fn new(answered: impl Fn() + Send + 'static) -> Reader {
        let link = Arc::new(Link::default());
        let worker = link.clone();

        // It ends with the process: a read of a lost network folder cannot be cut short.
        std::thread::spawn(move || {
            loop {
                let (asked, request) = {
                    let mut slots = worker
                        .wake
                        .wait_while(worker.slots(), |slots| slots.request.is_none())
                        .unwrap_or_else(PoisonError::into_inner);

                    (slots.asked, slots.request.take().unwrap())
                };

                if let Some(answer) = answer(request) {
                    worker.slots().answer = Some((asked, answer));
                    answered();
                }
            }
        });

        Reader(link)
    }

    /// Asks. What waited to be read is dropped, and so is the answer to anything asked before.
    pub fn ask(&self, request: Request) {
        let mut slots = self.0.slots();
        slots.asked += 1;
        slots.request = Some(request);
        drop(slots);
        self.0.wake.notify_one();
    }

    /// Nobody waits for an answer any longer.
    pub fn forget(&self) {
        let mut slots = self.0.slots();
        slots.asked += 1;
        slots.request = None;
    }

    /// The answer to the latest request, once.
    pub fn take(&self) -> Option<Answer> {
        let mut slots = self.0.slots();
        let asked = slots.asked;

        slots
            .answer
            .take()
            .filter(|(of, _)| *of == asked)
            .map(|(_, answer)| answer)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;
    use std::time::Duration;

    use super::*;

    fn open(name: &str) -> Request {
        Request::Open(vec![name.into()])
    }

    #[test]
    fn only_the_newest_request_is_read_and_answered() {
        let (tell, told) = channel();
        let (go, wait) = channel::<()>();
        let reader = Reader::new(move || {
            tell.send(()).unwrap();
            wait.recv().unwrap();
        });
        let next = || told.recv_timeout(Duration::from_secs(5));

        reader.ask(open("a"));
        next().unwrap();
        // The thread is busy: two more requests come.
        reader.ask(open("b"));
        reader.ask(open("c"));
        assert_eq!(reader.take(), None, "the answer to a is out of date");
        go.send(()).unwrap();

        next().unwrap();
        reader.forget();
        assert_eq!(reader.take(), None, "nobody waits for c");
        go.send(()).unwrap();

        reader.ask(open("d"));
        next().unwrap();
        assert_eq!(reader.take(), Some(Answer::Play(vec!["d".into()])));
        assert_eq!(reader.take(), None);
        go.send(()).unwrap();
        assert!(
            told.recv_timeout(Duration::from_millis(100)).is_err(),
            "b was read"
        );
    }

    #[test]
    fn a_folder_is_told_apart_from_a_file_and_from_one_that_cannot_be_read() {
        let folder = std::env::temp_dir().join(format!("feather-reader-{}", std::process::id()));
        let inside = folder.join("Album.mp3");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::write(inside.join("1.mp3"), "").unwrap();
        let song = vec![inside.join("1.mp3")];

        // A folder that is named like a file.
        let named = answer(Request::Siblings(inside.clone()));
        let dropped = answer(Request::Open(vec![inside.clone()]));
        let siblings = answer(Request::Siblings(inside.join("1.mp3")));
        std::fs::remove_file(inside.join("1.mp3")).unwrap();
        let empty = answer(Request::Open(vec![inside.clone()]));
        std::fs::remove_dir_all(&folder).unwrap();

        assert_eq!(named, Some(Answer::Play(song.clone())));
        assert_eq!(dropped, Some(Answer::Play(song.clone())));
        assert_eq!(siblings, Some(Answer::Siblings(song)));
        assert_eq!(
            empty,
            Some(Answer::Nothing("This folder has no video or music files"))
        );
    }
}
