//! What Feather remembers between runs: the volume, the window and the files that it played, in one
//! small text file. A thread writes it, so that the window never waits for the disk.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use crate::playlist::same_path;
use crate::sys;

/// The newest files that are remembered.
pub const FILES: usize = 50;
const NAME: &str = "memory.txt";
const HEADER: &str = "feather 1";
/// Far more than 50 long paths take. A larger file is not one that Feather wrote.
const LIMIT: u64 = 8 * 1024 * 1024;
/// A position is kept for files of this length or longer.
const LONG: f64 = 300.0;
/// Changes that follow each other this closely are written together.
const GATHER: Duration = Duration::from_millis(250);
/// How long a write waits for that of another window.
const LOCK_LIMIT: Duration = Duration::from_secs(2);
/// How long closing the window waits for the last write.
const CLOSE_LIMIT: Duration = Duration::from_secs(2);

/// The subtitles that the user chose for a file.
#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    Off,
    /// A track in the file, by the number of its stream.
    Track(i32),
    /// A subtitle file beside it or one that was opened, by its full path.
    File(PathBuf),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    /// Seconds, when the file says.
    pub duration: Option<f64>,
    /// Where to go on, when that is worth it.
    pub position: Option<f64>,
    /// The sound track that the user chose, by the number of its stream.
    pub sound: Option<i32>,
    pub subtitle: Option<Choice>,
}

/// Where the window was, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    /// The user gave it this size. Otherwise only the place counts.
    pub sized: bool,
    pub maximized: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Memory {
    pub volume: f32,
    pub muted: bool,
    /// Look for a new version of Feather once a day.
    pub updates: bool,
    pub place: Option<Place>,
    /// The newest first.
    pub files: Vec<Entry>,
}

impl Default for Memory {
    fn default() -> Memory {
        Memory {
            volume: 1.0,
            muted: false,
            updates: true,
            place: None,
            files: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Change {
    Volume(f32, bool),
    Updates(bool),
    Place(Place),
    /// The file is the newest now.
    File(Entry),
    Remove(PathBuf),
    Clear,
}

/// Where to go on in a file that was left at `position`: nowhere in a short file, near its start or
/// near its end.
pub fn worth_resuming(position: f64, duration: Option<f64>) -> Option<f64> {
    let duration = duration.filter(|duration| *duration >= LONG)?;
    let end = duration - (duration * 0.05).min(60.0);

    (position > 30.0 && position < end).then_some(position)
}

/// The text of a field, which has to fit between the tabs of one line.
fn field(path: &Path) -> Option<&str> {
    path.to_str()
        .filter(|path| !path.is_empty() && !path.contains(char::is_control))
}

fn seconds(text: &str) -> Option<f64> {
    text.parse()
        .ok()
        .filter(|seconds: &f64| seconds.is_finite() && *seconds > 0.0)
}

fn stream(text: &str) -> Option<i32> {
    text.parse()
        .ok()
        .filter(|stream| (0..10_000).contains(stream))
}

fn entry(fields: &[&str]) -> Option<Entry> {
    let [position, duration, sound, subtitle, path] = fields else {
        return None;
    };
    let subtitle = match subtitle.split_at_checked(1) {
        Some(("o", "")) => Some(Choice::Off),
        Some(("t", number)) => stream(number).map(Choice::Track),
        Some(("f", path)) if !path.is_empty() => Some(Choice::File(path.into())),
        _ => None,
    };

    (!path.is_empty()).then(|| Entry {
        path: path.into(),
        duration: seconds(duration),
        position: seconds(position),
        sound: stream(sound),
        subtitle,
    })
}

fn place(fields: &[&str]) -> Option<Place> {
    let numbers: Vec<i32> = fields
        .iter()
        .filter_map(|field| field.parse().ok())
        .collect();
    let [left, top, width, height, sized, maximized] = numbers[..] else {
        return None;
    };
    let screen = -100_000..100_000;

    (screen.contains(&left)
        && screen.contains(&top)
        && width > 0
        && height > 0
        && width < 100_000
        && height < 100_000)
        .then_some(Place {
            left,
            top,
            width,
            height,
            sized: sized != 0,
            maximized: maximized != 0,
        })
}

impl Memory {
    /// What the text says. A damaged one means a fresh start, and a damaged line is left out.
    pub fn parse(text: &str) -> Memory {
        let mut memory = Memory::default();
        let mut lines = text.lines();

        if lines.next() != Some(HEADER) {
            return memory;
        }

        for line in lines {
            let fields: Vec<&str> = line.split('\t').collect();

            match fields.as_slice() {
                ["volume", volume, muted] => {
                    if let Ok(volume) = volume.parse::<f32>()
                        && volume.is_finite()
                    {
                        memory.volume = volume.clamp(0.0, 1.0);
                        memory.muted = *muted == "1";
                    }
                }
                ["updates", on] => memory.updates = *on != "0",
                ["window", rest @ ..] => memory.place = place(rest),
                ["file", rest @ ..] if memory.files.len() < FILES => {
                    memory.files.extend(entry(rest))
                }
                _ => {}
            }
        }

        memory
    }

    pub fn text(&self) -> String {
        let mut text = format!(
            "{HEADER}\nvolume\t{}\t{}\nupdates\t{}\n",
            self.volume,
            u8::from(self.muted),
            u8::from(self.updates),
        );

        if let Some(place) = self.place {
            text += &format!(
                "window\t{}\t{}\t{}\t{}\t{}\t{}\n",
                place.left,
                place.top,
                place.width,
                place.height,
                u8::from(place.sized),
                u8::from(place.maximized),
            );
        }

        let number =
            |number: Option<f64>| number.map_or(String::new(), |number| number.to_string());

        for entry in &self.files {
            let Some(path) = field(&entry.path) else {
                continue;
            };
            let sound = entry.sound.map_or(String::new(), |sound| sound.to_string());
            let subtitle = match &entry.subtitle {
                None => String::new(),
                Some(Choice::Off) => "o".into(),
                Some(Choice::Track(stream)) => format!("t{stream}"),
                Some(Choice::File(file)) => {
                    field(file).map_or(String::new(), |file| format!("f{file}"))
                }
            };
            text += &format!(
                "file\t{}\t{}\t{sound}\t{subtitle}\t{path}\n",
                number(entry.position),
                number(entry.duration),
            );
        }

        text
    }

    pub fn entry(&self, path: &Path) -> Option<&Entry> {
        self.files.iter().find(|entry| same_path(&entry.path, path))
    }

    pub fn apply(&mut self, change: &Change) {
        match change {
            Change::Volume(volume, muted) => {
                self.volume = *volume;
                self.muted = *muted;
            }
            Change::Updates(on) => self.updates = *on,
            Change::Place(place) => self.place = Some(*place),
            Change::File(entry) => {
                if field(&entry.path).is_some() {
                    self.files
                        .retain(|other| !same_path(&other.path, &entry.path));
                    self.files.insert(0, entry.clone());
                    self.files.truncate(FILES);
                }
            }
            Change::Remove(path) => self.files.retain(|entry| !same_path(&entry.path, path)),
            Change::Clear => self.files.clear(),
        }
    }
}

/// The folder of the file. `chosen` is the variable FEATHER_DATA, which tests and scripts set to a
/// folder of their own, and `local` is LOCALAPPDATA. A FEATHER_DATA that is not a full path means that
/// nothing is remembered: a mistake in a script must not reach the user's file.
pub fn folder(chosen: Option<OsString>, local: Option<OsString>) -> Option<PathBuf> {
    match chosen {
        Some(chosen) => Some(PathBuf::from(chosen)).filter(|folder| folder.is_absolute()),
        None => local
            .map(PathBuf::from)
            .filter(|folder| folder.is_absolute())
            .map(|folder| folder.join("Feather Player")),
    }
}

/// A file that is not there, or whose text is damaged, means a fresh start. Any other error says
/// nothing about what the file holds, so it must not be written over.
pub fn read(folder: &Path) -> io::Result<Memory> {
    let mut bytes = Vec::new();
    let read =
        File::open(folder.join(NAME)).and_then(|file| file.take(LIMIT).read_to_end(&mut bytes));

    match read {
        Ok(_) => Ok(Memory::parse(&String::from_utf8_lossy(&bytes))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Memory::default()),
        Err(error) => Err(error),
    }
}

/// Holds off the writes of other windows while the returned file is open.
fn lock(folder: &Path) -> io::Result<File> {
    let end = Instant::now() + LOCK_LIMIT;

    loop {
        let opened = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(folder.join("memory.lock"));

        match opened {
            Err(error) if sys::in_use(&error) && Instant::now() < end => {
                std::thread::sleep(Duration::from_millis(10));
            }
            opened => return opened,
        }
    }
}

/// Reads again, so that what another window wrote stays, then replaces the file in one step.
fn write(folder: &Path, changes: &[Change]) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let _lock = lock(folder)?;
    let mut memory = read(folder)?;

    for change in changes {
        memory.apply(change);
    }

    let new = folder.join("memory.new");
    let mut file = File::create(&new)?;
    file.write_all(memory.text().as_bytes())?;
    file.sync_all()?;
    drop(file);

    fs::rename(new, folder.join(NAME))
}

fn run(folder: &Path, changes: &Receiver<Change>) {
    let mut waiting = Vec::new();

    while let Ok(first) = changes.recv() {
        waiting.push(first);
        let end = Instant::now() + GATHER;

        while let Ok(change) = changes.recv_timeout(end.saturating_duration_since(Instant::now())) {
            waiting.push(change);
        }

        // What cannot be written now goes with the next change.
        if write(folder, &waiting).is_ok() {
            waiting.clear();
        }

        // A disk that stays broken must not fill the memory.
        if waiting.len() > 1000 {
            waiting.clear();
        }
    }

    // One more try for what could not be written, now that the window closes.
    if !waiting.is_empty() {
        write(folder, &waiting).ok();
    }
}

/// The thread that writes the file. Dropping it writes what is left.
pub struct Store {
    changes: Option<Sender<Change>>,
    /// Its other end goes with the thread.
    thread: Receiver<()>,
}

impl Store {
    /// Reads what is remembered in `folder`, and starts to write there.
    pub fn open(folder: PathBuf) -> (Store, Memory) {
        // Without it this run starts fresh, and each write reads the file again.
        let memory = read(&folder).unwrap_or_default();
        let (send, receive) = channel();
        let (alive, thread) = channel();
        std::thread::spawn(move || {
            run(&folder, &receive);
            drop(alive);
        });
        let store = Store {
            changes: Some(send),
            thread,
        };

        (store, memory)
    }

    pub fn change(&self, change: Change) {
        if let Some(changes) = &self.changes {
            // Fails only when the thread is gone, and then nothing can be written.
            changes.send(change).ok();
        }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.changes.take();
        self.thread.recv_timeout(CLOSE_LIMIT).ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let path = std::env::temp_dir().join(format!("feather-{name}-{}", std::process::id()));
            fs::remove_dir_all(&path).ok();

            Folder(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }

    fn entry(path: &str) -> Entry {
        Entry {
            path: path.into(),
            duration: Some(2538.0),
            position: Some(964.5),
            sound: Some(2),
            subtitle: Some(Choice::Track(3)),
        }
    }

    #[test]
    fn only_a_full_path_or_the_users_own_folder_is_used() {
        let local = || Some(OsString::from(r"C:\Users\someone\AppData\Local"));

        assert_eq!(
            folder(None, local()),
            Some(r"C:\Users\someone\AppData\Local\Feather Player".into())
        );
        assert_eq!(
            folder(Some(r"D:\test data".into()), local()),
            Some(r"D:\test data".into())
        );
        // A script that sets it wrong gets no memory, and never the user's.
        assert_eq!(folder(Some("".into()), local()), None);
        assert_eq!(folder(Some("data".into()), local()), None);
        assert_eq!(folder(None, None), None);
    }

    #[test]
    fn what_is_written_is_read_back() {
        let mut memory = Memory {
            volume: 0.35,
            muted: true,
            updates: false,
            place: Some(Place {
                left: -1440,
                top: 20,
                width: 900,
                height: 500,
                sized: true,
                maximized: false,
            }),
            files: vec![
                entry(r"C:\films\One two.mkv"),
                entry(r"\\server\share\b.mp4"),
            ],
        };
        memory.files[1] = Entry {
            path: memory.files[1].path.clone(),
            subtitle: Some(Choice::File(r"C:\films\One two.en.srt".into())),
            ..Entry::default()
        };

        assert_eq!(Memory::parse(&memory.text()), memory);
    }

    #[test]
    fn damage_means_a_fresh_start_or_a_line_less() {
        for text in [
            "",
            "feather 2\nvolume\t0.5\t0\n",
            "\0\0\0\0",
            "volume\t0.5\t0\n",
        ] {
            assert_eq!(Memory::parse(text), Memory::default(), "{text:?}");
        }

        let memory = Memory::parse(
            "feather 1\nvolume\tNaN\t1\nwindow\t1\t2\nwindow\t0\t0\t-5\t10\t0\t0\n\
             file\t\t\t\t\t\nfile\tx\tinf\t-1\tt99999999999\ta.mkv\nfile\t1\nnonsense\n\
             file\t5\t600\t1\to\tb.mkv",
        );

        assert_eq!(
            (memory.volume, memory.muted, memory.place),
            (1.0, false, None)
        );
        assert_eq!(
            memory.files,
            [
                Entry {
                    path: "a.mkv".into(),
                    ..Entry::default()
                },
                Entry {
                    path: "b.mkv".into(),
                    duration: Some(600.0),
                    position: Some(5.0),
                    sound: Some(1),
                    subtitle: Some(Choice::Off),
                },
            ]
        );
    }

    #[test]
    fn a_file_of_an_earlier_version_looks_for_updates() {
        let memory = Memory::parse("feather 1\nvolume\t0.5\t0\n");

        assert_eq!((memory.volume, memory.updates), (0.5, true));
    }

    #[test]
    fn the_newest_fifty_files_are_kept_and_a_file_is_there_once() {
        let mut memory = Memory::default();

        for number in 0..60 {
            memory.apply(&Change::File(entry(&format!(r"C:\{number}.mkv"))));
        }

        memory.apply(&Change::File(entry(r"C:\20.mkv")));

        assert_eq!(memory.files.len(), 50);
        assert_eq!(memory.files[0].path, Path::new(r"C:\20.mkv"));
        assert_eq!(memory.files[1].path, Path::new(r"C:\59.mkv"));
        let twenty = memory
            .files
            .iter()
            .filter(|entry| entry.path == Path::new(r"C:\20.mkv"));
        assert_eq!(twenty.count(), 1);

        // A name with a line break would damage the file.
        memory.apply(&Change::File(entry("C:\\a\nfile.mkv")));
        assert_eq!(memory.files[0].path, Path::new(r"C:\20.mkv"));
    }

    #[test]
    fn a_position_is_kept_only_in_the_middle_of_a_long_file() {
        assert_eq!(worth_resuming(100.0, Some(299.0)), None);
        assert_eq!(worth_resuming(100.0, None), None);
        assert_eq!(worth_resuming(30.0, Some(600.0)), None);
        assert_eq!(worth_resuming(31.0, Some(600.0)), Some(31.0));
        // 5 % of 600 s is 30 s, which is less than 60.
        assert_eq!(worth_resuming(569.0, Some(600.0)), Some(569.0));
        assert_eq!(worth_resuming(570.0, Some(600.0)), None);
        // 60 s of two hours.
        assert_eq!(worth_resuming(7139.0, Some(7200.0)), Some(7139.0));
        assert_eq!(worth_resuming(7140.0, Some(7200.0)), None);
    }

    #[test]
    fn two_writers_keep_each_others_files() {
        let folder = Folder::new("two");
        let (first, _) = Store::open(folder.0.clone());
        let (second, memory) = Store::open(folder.0.clone());
        assert_eq!(memory, Memory::default());

        for number in 0..10 {
            first.change(Change::File(entry(&format!(r"C:\first {number}.mkv"))));
            second.change(Change::File(entry(&format!(r"C:\second {number}.mkv"))));
        }

        second.change(Change::Volume(0.5, false));
        drop(first);
        drop(second);

        let memory = read(&folder.0).unwrap();
        assert_eq!(memory.files.len(), 20);
        assert_eq!(memory.volume, 0.5);
        assert!(!folder.0.join("memory.new").exists());
    }

    #[test]
    fn a_damaged_file_on_disk_is_replaced() {
        let folder = Folder::new("damaged");
        fs::create_dir_all(&folder.0).unwrap();
        fs::write(folder.0.join(NAME), [0xff_u8; 4096]).unwrap();

        let (store, memory) = Store::open(folder.0.clone());
        assert_eq!(memory, Memory::default());
        store.change(Change::File(entry(r"C:\a.mkv")));
        drop(store);

        assert_eq!(read(&folder.0).unwrap().files, [entry(r"C:\a.mkv")]);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_kept_and_tried_again() {
        let folder = Folder::new("busy");
        write(&folder.0, &[Change::File(entry(r"C:\another window.mkv"))]).unwrap();
        // Nobody else may read it, and it can still be replaced, which must not happen.
        let delete_only = 4;
        let held = OpenOptions::new()
            .read(true)
            .share_mode(delete_only)
            .open(folder.0.join(NAME))
            .unwrap();
        let change = [Change::File(entry(r"C:\mine.mkv"))];

        assert!(read(&folder.0).is_err());
        assert!(write(&folder.0, &change).is_err());
        drop(held);
        write(&folder.0, &change).unwrap();

        assert_eq!(
            read(&folder.0).unwrap().files,
            [entry(r"C:\mine.mkv"), entry(r"C:\another window.mkv")]
        );
    }

    #[test]
    fn a_folder_that_refuses_the_lock_does_not_hold_up_closing() {
        let folder = Folder::new("refused");
        // Windows does not open a folder as a file.
        fs::create_dir_all(folder.0.join("memory.lock")).unwrap();
        let start = Instant::now();

        assert!(write(&folder.0, &[Change::Clear]).is_err());
        assert!(start.elapsed() < LOCK_LIMIT / 2);
    }

    #[test]
    fn a_path_in_other_cases_is_the_same_file() {
        let mut memory = Memory::default();
        memory.apply(&Change::File(entry(r"C:\Films\Ärger.MKV")));
        memory.apply(&Change::File(entry(r"c:\films\other.mkv")));
        memory.apply(&Change::File(entry(r"c:\films\ärger.mkv")));

        assert_eq!(memory.files.len(), 2);
        assert!(memory.entry(Path::new(r"C:\FILMS\ÄRGER.mkv")).is_some());
        memory.apply(&Change::Remove(r"C:\FILMS\ÄRGER.mkv".into()));
        assert_eq!(memory.files, [entry(r"c:\films\other.mkv")]);
    }
}
