//! The files that next and previous move through: those of the opened file's folder, or those that
//! were opened together.

use std::cmp::Ordering;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use windows::Win32::UI::Shell::StrCmpLogicalW;
use windows::core::HSTRING;

/// The extensions of the containers in `FORMATS` (native/media.c).
pub const MUSIC: [&str; 28] = [
    "aac", "ac3", "aif", "aiff", "amr", "ape", "au", "caf", "dsf", "dts", "eac3", "flac", "m4a",
    "m4b", "mka", "mlp", "mp3", "mpc", "oga", "ogg", "opus", "tak", "thd", "tta", "w64", "wav",
    "wma", "wv",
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

pub fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// The order that Explorer shows: numbers count as numbers.
fn order(a: &Path, b: &Path) -> Ordering {
    let [a, b] = [a, b].map(|path| HSTRING::from(path.file_name().unwrap_or_default()));

    // SAFETY: both strings are NUL terminated and live through the call.
    unsafe { StrCmpLogicalW(&a, &b) }.cmp(&0)
}

pub fn sort(files: &mut [PathBuf]) {
    files.sort_by(|a, b| order(a, b));
}

/// The files of a folder that can be opened, in order. Slow for a folder on a network.
pub fn read_folder(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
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

    files
}

#[derive(Debug, PartialEq)]
pub enum Previous {
    /// Go to the start of the file that plays.
    Start,
    File(usize),
}

#[derive(Default)]
pub struct Playlist {
    pub files: Vec<PathBuf>,
    pub current: usize,
}

impl Playlist {
    pub fn new(files: Vec<PathBuf>) -> Playlist {
        Playlist { files, current: 0 }
    }

    /// Takes the files of the folder, and keeps the file that plays, also when it is not among them.
    pub fn fill(&mut self, mut folder: Vec<PathBuf>) {
        let Some(playing) = self.files.get(self.current).cloned() else {
            return;
        };

        if !folder.contains(&playing) {
            folder.push(playing.clone());
            sort(&mut folder);
        }

        self.current = folder.iter().position(|file| *file == playing).unwrap_or(0);
        self.files = folder;
    }

    pub fn current(&self) -> Option<&Path> {
        self.files.get(self.current).map(PathBuf::as_path)
    }

    pub fn next(&self) -> Option<usize> {
        Some(self.current + 1).filter(|next| *next < self.files.len())
    }

    /// Past 3 seconds, previous means the start of this file.
    pub fn previous(&self, position: f64) -> Previous {
        if position > 3.0 || self.current == 0 {
            return Previous::Start;
        }

        Previous::File(self.current - 1)
    }

    /// What plays by itself when the current file ends: music goes on with the next music file.
    pub fn after_end(&self, video: bool) -> Option<usize> {
        if video {
            return None;
        }

        (self.current + 1..self.files.len()).find(|index| is_music(&self.files[*index]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(names: &[&str]) -> Playlist {
        Playlist::new(names.iter().map(PathBuf::from).collect())
    }

    #[test]
    fn the_order_counts_numbers_like_explorer() {
        let mut files = list(&["b10.mp3", "B2.mp3", "a.mp3", "b1.mp3"]).files;
        sort(&mut files);

        let names: Vec<String> = files.iter().map(|file| name(file)).collect();
        assert_eq!(names, ["a.mp3", "b1.mp3", "B2.mp3", "b10.mp3"]);
    }

    #[test]
    fn the_folder_keeps_the_playing_file() {
        let mut playlist = list(&["c.bin"]);
        playlist.fill(vec!["a.mp3".into(), "d.mp3".into()]);

        assert_eq!((playlist.files.len(), playlist.current), (3, 1));
        assert_eq!(playlist.current(), Some(Path::new("c.bin")));
    }

    #[test]
    fn music_goes_on_with_music_and_video_stops() {
        let mut playlist = list(&["1.mp3", "2.mkv", "3.flac"]);

        assert_eq!(playlist.after_end(false), Some(2));
        assert_eq!(playlist.after_end(true), None);

        playlist.current = 2;
        assert_eq!((playlist.after_end(false), playlist.next()), (None, None));
    }

    #[test]
    fn previous_goes_back_to_the_start_first() {
        let mut playlist = list(&["1.mp3", "2.mp3"]);
        playlist.current = 1;

        assert_eq!(playlist.previous(3.5), Previous::Start);
        assert_eq!(playlist.previous(2.0), Previous::File(0));

        playlist.current = 0;
        assert_eq!(playlist.previous(2.0), Previous::Start);
    }

    #[test]
    fn only_files_that_can_open_are_listed() {
        let folder = std::env::temp_dir().join(format!("wren-list-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("inside.mp3")).unwrap();

        for file in ["b.MKV", "a.mp3", "notes.txt", "list.m3u8"] {
            std::fs::write(folder.join(file), "").unwrap();
        }

        let names: Vec<String> = read_folder(&folder).iter().map(|file| name(file)).collect();
        std::fs::remove_dir_all(&folder).unwrap();

        assert_eq!(names, ["a.mp3", "b.MKV"]);
    }
}
