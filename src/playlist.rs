//! The files that next and previous move through: those of the opened file's folder, or those that
//! were opened together.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use windows::Win32::UI::Shell::StrCmpLogicalW;
use windows::core::PCWSTR;

use crate::web;

/// The extensions of the containers in `FORMATS` (native/media.c). A file of an `AUDIO` extension
/// plays by itself after a song. Containers that can hold either, such as MKV and MP4, count as
/// video: telling them apart would mean opening every file.
pub const MUSIC: [&str; 38] = [
    "aac", "ac3", "aif", "aifc", "aiff", "amr", "ape", "au", "caf", "dsf", "dts", "dtshd", "eac3",
    "ec3", "flac", "m4a", "m4b", "m4r", "mka", "mlp", "mp1", "mp2", "mp3", "mpa", "mpc", "oga",
    "ogg", "opus", "ra", "spx", "tak", "thd", "tta", "w64", "wav", "weba", "wma", "wv",
];
pub const VIDEO: [&str; 39] = [
    "264", "265", "3g2", "3gp", "asf", "av1", "avi", "divx", "dv", "flv", "gxf", "h264", "h265",
    "hevc", "ivf", "m2t", "m2ts", "m2v", "m4v", "mkv", "mov", "mp4", "mpeg", "mpg", "mts", "mxf",
    "nut", "obu", "ogv", "rm", "rmvb", "swf", "ts", "vc1", "vob", "webm", "wmv", "wtv", "gif",
];
const HIDDEN: u32 = 2;

fn has_extension(path: &Path, list: &[&str]) -> bool {
    path.extension().is_some_and(|extension| {
        list.iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    })
}

pub fn is_music(path: &Path) -> bool {
    has_extension(path, &MUSIC)
}

pub fn can_open(path: &Path) -> bool {
    has_extension(path, &MUSIC) || has_extension(path, &VIDEO)
}

/// The name of a file, or the server and the path of a link. The rest of a link can hold a password.
pub fn name(path: &Path) -> String {
    if web::is_link(path) {
        let link = path.to_string_lossy();
        let link = link.split(['?', '#']).next().unwrap_or_default();
        let link = link.split_once("://").map_or("", |(_, rest)| rest);
        let (server, path) = link.split_at(link.find('/').unwrap_or(link.len()));
        let server = server.rsplit('@').next().unwrap_or_default();

        return format!("{server}{path}");
    }

    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// `name` without the extension.
pub fn stem(path: &Path) -> String {
    let name = name(path);

    match Path::new(&name).file_stem() {
        Some(stem) => stem.to_string_lossy().into_owned(),
        None => name,
    }
}

/// Sorts by name in the order that Explorer shows: numbers count as numbers.
pub fn sort(files: &mut [PathBuf]) {
    // Two buffers for all of the comparisons: a folder of 10,000 names takes more than 100,000.
    let mut names = [Vec::new(), Vec::new()];

    files.sort_by(|a, b| {
        for (name, path) in names.iter_mut().zip([a, b]) {
            name.clear();
            name.extend(path.file_name().unwrap_or_default().encode_wide());
            name.push(0);
        }

        // SAFETY: both names end in NUL and live through the call.
        unsafe { StrCmpLogicalW(PCWSTR(names[0].as_ptr()), PCWSTR(names[1].as_ptr())) }.cmp(&0)
    });
}

fn same_text(a: &OsStr, b: &OsStr) -> bool {
    let [a, b] = [a, b].map(OsStr::to_string_lossy);
    let [a, b] = [&a, &b].map(|text| text.chars().flat_map(char::to_lowercase));

    a.eq(b)
}

/// Whether two names are one file for Windows, which does not tell cases apart.
pub fn same_name(a: &Path, b: &Path) -> bool {
    let [a, b] = [a, b].map(|path| path.file_name().unwrap_or(path.as_os_str()));

    same_text(a, b)
}

/// Whether two full paths are one file for Windows, which does not tell cases apart. Nothing is
/// asked of the disk.
pub fn same_path(a: &Path, b: &Path) -> bool {
    a == b || same_text(a.as_os_str(), b.as_os_str())
}

/// What a folder holds: the files that can be opened, in order. Slow for a folder on a network.
pub fn read_folder(folder: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)?
        .flatten()
        .filter(|entry| {
            entry.metadata().is_ok_and(|metadata| {
                !metadata.is_dir() && metadata.file_attributes() & HIDDEN == 0
            })
        })
        .map(|entry| entry.path())
        .filter(|path| can_open(path))
        .collect();
    sort(&mut files);

    Ok(files)
}

/// What plays after a file has played to its end.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Repeat {
    /// The next music file after music, and nothing after a video.
    #[default]
    Off,
    /// The same file again.
    File,
    /// The next file of the same kind, and after the last one the first.
    Folder,
}

impl Repeat {
    pub const ALL: [Repeat; 3] = [Repeat::Off, Repeat::File, Repeat::Folder];

    /// The words of the menu.
    pub fn name(self) -> &'static str {
        match self {
            Repeat::Off => "Off",
            Repeat::File => "This file",
            Repeat::Folder => "The folder",
        }
    }

    pub fn next(self) -> Repeat {
        match self {
            Repeat::Off => Repeat::File,
            Repeat::File => Repeat::Folder,
            Repeat::Folder => Repeat::Off,
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Previous {
    /// Go to the start of the file that plays.
    Start,
    File(usize),
}

/// Where previous goes from the file at `current`, `position` seconds in. None when nowhere: past 3
/// seconds it is the start of this file, and before that the file before it.
pub fn previous(current: usize, position: f64) -> Option<Previous> {
    if position > 3.0 {
        return Some(Previous::Start);
    }

    current.checked_sub(1).map(Previous::File)
}

#[derive(Default)]
pub struct Playlist {
    pub files: Arc<Vec<PathBuf>>,
    pub current: usize,
    /// The name of the folder that all the files are in, or nothing.
    pub folder: String,
    /// What the current one is called, when that is known better than from its path.
    pub title: Option<String>,
    /// The current file played to its end, and nothing was there to follow it. Holds whether it was
    /// music.
    ended: Option<bool>,
}

impl Playlist {
    pub fn new(files: Vec<PathBuf>) -> Playlist {
        let parent = files.first().and_then(|first| first.parent());
        let folder = parent
            .filter(|parent| !web::is_link(parent))
            .filter(|parent| files.iter().all(|file| file.parent() == Some(*parent)))
            .map(name)
            .unwrap_or_default();

        Playlist {
            files: Arc::new(files),
            current: 0,
            folder,
            title: None,
            ended: None,
        }
    }

    /// Makes the file at `index` the current one, and returns it.
    pub fn choose(&mut self, index: usize) -> Option<&Path> {
        let file = self.files.get(index)?;
        self.current = index;
        self.title = None;
        self.ended = None;

        Some(file)
    }

    /// What to call the current one, or nothing without one.
    pub fn title(&self) -> String {
        self.title
            .clone()
            .or_else(|| self.current().map(name))
            .unwrap_or_default()
    }

    /// Takes the files of the folder, and keeps the file that plays, also when it is not among them.
    /// Returns what to play now, when the file had already ended before its folder was read.
    pub fn fill(&mut self, mut folder: Vec<PathBuf>, repeat: Repeat) -> Option<usize> {
        let playing = self.files.get(self.current)?.clone();
        // The folder's own name of the file, which may differ in case from the one that was given.
        let at = folder
            .iter()
            .position(|file| *file == playing)
            .or_else(|| folder.iter().position(|file| same_name(file, &playing)));

        if at.is_none() {
            folder.push(playing.clone());
            sort(&mut folder);
        }

        let current = at.or_else(|| folder.iter().position(|file| *file == playing));
        let ended = self.ended;
        *self = Playlist::new(folder);
        self.current = current.unwrap_or(0);

        ended.and_then(|music| self.after_end(repeat, music))
    }

    pub fn current(&self) -> Option<&Path> {
        self.files.get(self.current).map(PathBuf::as_path)
    }

    pub fn next(&self) -> Option<usize> {
        Some(self.current + 1).filter(|next| *next < self.files.len())
    }

    pub fn previous(&self, position: f64) -> Option<Previous> {
        previous(self.current, position)
    }

    /// What plays by itself now that the current file has played to its end. `music` is what that
    /// file turned out to be, whatever its name says. The others have not been opened.
    pub fn after_end(&mut self, repeat: Repeat, music: bool) -> Option<usize> {
        let later = self.current + 1..self.files.len();
        let next = match repeat {
            Repeat::Off if !music => None,
            Repeat::Off => later
                .into_iter()
                .find(|index| is_music(&self.files[*index])),
            Repeat::File => Some(self.current),
            Repeat::Folder => later
                .chain(0..self.current)
                .find(|index| is_music(&self.files[*index]) == music)
                .or(Some(self.current)),
        };
        self.ended = next.is_none().then_some(music);

        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(names: &[&str]) -> Playlist {
        Playlist::new(names.iter().map(PathBuf::from).collect())
    }

    #[test]
    fn the_name_of_a_link_keeps_its_secrets() {
        for (link, shown) in [
            ("https://me:word@a.b/c/d.mp4?key=1#x", "a.b/c/d.mp4"),
            ("https://a.b?key=1", "a.b"),
            ("http://a.b/@c", "a.b/@c"),
        ] {
            assert_eq!(name(Path::new(link)), shown);
        }

        for (path, shown) in [
            ("https://me:word@a.b/c/d.mp4?key=1#x", "d"),
            ("https://a.b/watch?key=1", "watch"),
            (r"C:\films\Evening ferry.2.mkv", "Evening ferry.2"),
        ] {
            assert_eq!(stem(Path::new(path)), shown);
        }
    }

    #[test]
    fn the_order_counts_numbers_like_explorer() {
        let mut files: Vec<PathBuf> = ["b10.mp3", "B2.mp3", "a.mp3", "b1.mp3"]
            .iter()
            .map(PathBuf::from)
            .collect();
        sort(&mut files);

        let names: Vec<String> = files.iter().map(|file| name(file)).collect();
        assert_eq!(names, ["a.mp3", "b1.mp3", "B2.mp3", "b10.mp3"]);
    }

    #[test]
    fn the_folder_keeps_the_playing_file() {
        let mut playlist = list(&["c.bin"]);
        playlist.fill(vec!["a.mp3".into(), "d.mp3".into()], Repeat::Off);

        assert_eq!((playlist.files.len(), playlist.current), (3, 1));
        assert_eq!(playlist.current(), Some(Path::new("c.bin")));
    }

    #[test]
    fn a_name_in_another_case_is_not_listed_twice() {
        let mut playlist = list(&[r"C:\Music\SONG.mp3"]);
        playlist.fill(
            vec![r"C:\Music\a.mp3".into(), r"C:\Music\song.mp3".into()],
            Repeat::Off,
        );

        assert_eq!((playlist.files.len(), playlist.current), (2, 1));
        assert_eq!(playlist.folder, "Music");
    }

    #[test]
    fn music_goes_on_with_music_only() {
        let mut playlist = list(&["1.mp3", "2.mkv", "3.flac", "4.mp2", "5.weba"]);

        for next in [2, 3, 4] {
            assert_eq!(playlist.after_end(Repeat::Off, true), Some(next));
            playlist.choose(next);
        }

        assert_eq!(
            (playlist.after_end(Repeat::Off, true), playlist.next()),
            (None, None)
        );

        // What a file turned out to be counts, and not its name.
        let mut playlist = list(&["only sound.mkv", "1.mp3"]);
        assert_eq!(playlist.after_end(Repeat::Off, true), Some(1));
        let mut playlist = list(&["a film.mka", "1.mp3", "2.mp4"]);
        assert_eq!(playlist.after_end(Repeat::Off, false), None);
        assert_eq!(playlist.after_end(Repeat::Folder, false), Some(2));
        playlist.choose(2);
        assert_eq!(playlist.after_end(Repeat::Folder, false), Some(2));
    }

    #[test]
    fn a_folder_repeats_with_files_of_the_same_kind() {
        let mut playlist = list(&["1.mp3", "2.mkv", "3.flac", "4.mp4"]);
        let mut from = |index, repeat| {
            playlist.choose(index);
            playlist.after_end(repeat, index % 2 == 0)
        };

        assert_eq!(from(0, Repeat::Folder), Some(2));
        assert_eq!(from(2, Repeat::Folder), Some(0));
        assert_eq!(from(3, Repeat::Folder), Some(1));
        assert_eq!(from(3, Repeat::File), Some(3));
        assert_eq!(from(1, Repeat::Off), None);
        assert_eq!(list(&["only.mp3"]).after_end(Repeat::Folder, true), Some(0));
    }

    #[test]
    fn a_song_that_ends_before_its_folder_is_read_still_goes_on() {
        let mut playlist = list(&["1.mp3"]);
        assert_eq!(playlist.after_end(Repeat::Off, true), None);

        assert_eq!(
            playlist.fill(vec!["1.mp3".into(), "2.mp3".into()], Repeat::Off),
            Some(1)
        );

        // Not when another file was chosen in between.
        let mut playlist = list(&["1.mp3"]);
        playlist.after_end(Repeat::Off, true);
        playlist.choose(0);
        assert_eq!(
            playlist.fill(vec!["1.mp3".into(), "2.mp3".into()], Repeat::Off),
            None
        );
    }

    #[test]
    fn previous_goes_back_to_the_start_first() {
        let mut playlist = list(&["1.mp3", "2.mp3"]);
        playlist.current = 1;

        assert_eq!(playlist.previous(3.5), Some(Previous::Start));
        assert_eq!(playlist.previous(2.0), Some(Previous::File(0)));

        playlist.current = 0;
        assert_eq!(playlist.previous(2.0), None);
        assert_eq!(playlist.previous(3.5), Some(Previous::Start));
    }

    #[test]
    fn only_files_that_can_open_are_listed() {
        let folder = std::env::temp_dir().join(format!("feather-list-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("inside.mp3")).unwrap();

        for file in ["b.MKV", "a.mp3", "notes.txt", "list.m3u8"] {
            std::fs::write(folder.join(file), "").unwrap();
        }

        let names: Vec<String> = read_folder(&folder)
            .unwrap()
            .iter()
            .map(|file| name(file))
            .collect();
        std::fs::remove_dir_all(&folder).unwrap();

        assert_eq!(names, ["a.mp3", "b.MKV"]);
        assert!(read_folder(&folder).is_err(), "gone is not empty");
    }
}
