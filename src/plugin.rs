//! Programs that the user put into the folder of the plugins. Each one knows a web site, and turns a
//! link to one of its pages into addresses that can be played. Feather starts one for a single question
//! and stops it, with everything that it started, once it has answered.
//!
//! The question comes on its standard input, and the answer is what it prints, a line for each thing:
//!
//! ```text
//! feather-plugin 1                title The name to show
//! play https://example.com/...    video https://...    the picture, or picture and sound in one
//!                                 sound https://...    the sound, when it is separate or alone
//!                                 error Why it cannot be played, instead of all the others
//! ```
//!
//! No line at all means that the link is not one of its own.

use std::ffi::c_void;
use std::io::{self, Read, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::web::{self, Source};

const FOLDER: &str = "plugins";
/// How long one plugin may take.
const TIME: Duration = Duration::from_secs(40);
const LOOK: Duration = Duration::from_millis(20);
/// The bytes of an answer that are read, and the characters of a text that are shown.
const ANSWER: u64 = 64 * 1024;
const TEXT: usize = 200;

/// Ends a program and all that it started when it is dropped.
struct Job(HANDLE);

impl Job {
    fn around(child: &Child) -> windows::core::Result<Job> {
        // SAFETY: the job is owned by the result, the structure has the size that is given, and the
        // process handle lives as long as `child`.
        unsafe {
            let job = Job(CreateJobObjectW(None, None)?);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast::<c_void>(),
                size_of_val(&limits) as u32,
            )?;
            AssignProcessToJobObject(job.0, HANDLE(child.as_raw_handle()))?;

            Ok(job)
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle is owned here and closed once.
        unsafe { CloseHandle(self.0).ok() };
    }
}

/// The plugins, in the order of their names.
fn programs(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder.join(FOLDER)) else {
        return Vec::new();
    };
    let mut programs: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
        })
        .collect();
    programs.sort();

    programs
}

/// Runs one plugin. None when it takes too long, or when `quit` says to stop.
fn run(program: &Path, link: &str, quit: &impl Fn() -> bool) -> io::Result<Option<String>> {
    let mut child = Command::new(program)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()?;
    // Before it is asked, so that nothing it starts for the answer is left out.
    let job = Job::around(&child).inspect_err(|_| {
        child.kill().ok();
    })?;
    let mut input = child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
    let output = child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
    // One that ends without reading is one that has no answer.
    write!(input, "feather-plugin 1\nplay {link}\n").ok();
    drop(input);

    let reader = std::thread::spawn(move || {
        let mut answer = Vec::new();
        output.take(ANSWER).read_to_end(&mut answer).ok();

        answer
    });
    let end = Instant::now() + TIME;

    while !reader.is_finished() && !quit() && Instant::now() < end {
        std::thread::sleep(LOOK);
    }

    let done = reader.is_finished();
    drop(job);
    // The job ended it, or it ended before.
    child.wait().ok();
    let answer = reader.join().unwrap_or_default();

    Ok(done.then(|| String::from_utf8_lossy(&answer).into_owned()))
}

fn shown(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(TEXT)
        .collect::<String>()
        .trim()
        .into()
}

/// None when the plugin does not know the link.
fn parse(answer: &str) -> Result<Option<Source>, String> {
    let find = |name: &str| {
        answer
            .lines()
            .filter_map(|line| line.split_once(' '))
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.trim())
            .filter(|value| !value.is_empty())
    };
    // An answer comes from the web. It must not make Feather read a file of this PC.
    let address = |name: &str| {
        find(name)
            .filter(|address| web::is_link(Path::new(address)))
            .map(String::from)
    };

    if let Some(why) = find("error") {
        return Err(shown(why));
    }

    let (main, sound) = match (address("video"), address("sound")) {
        (Some(video), sound) => (video, sound),
        (None, Some(sound)) => (sound, None),
        (None, None) if answer.trim().is_empty() => return Ok(None),
        (None, None) => return Err("The plugin gave no answer that can be played".into()),
    };

    Ok(Some(Source {
        title: find("title").map(shown),
        main,
        sound,
    }))
}

/// What to play for `link`: what the first plugin that knows it says, or else the link itself.
pub fn find(folder: Option<&Path>, link: &str, quit: impl Fn() -> bool) -> Result<Source, String> {
    for program in folder.map(programs).unwrap_or_default() {
        let name = program
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();

        match run(&program, link, &quit) {
            Ok(Some(answer)) => {
                if let Some(source) = parse(&answer)? {
                    return Ok(source);
                }
            }
            Ok(None) => return Err(format!("The plugin \"{name}\" did not answer in time")),
            Err(_) => return Err(format!("The plugin \"{name}\" cannot be started")),
        }
    }

    Ok(Source {
        main: link.into(),
        ..Source::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_read_line_by_line() {
        let answer = "title A film\u{7}  \nvideo https://a/v?x=1 2\nsound https://a/s\n";

        assert_eq!(
            parse(answer),
            Ok(Some(Source {
                title: Some("A film".into()),
                main: "https://a/v?x=1 2".into(),
                sound: Some("https://a/s".into()),
            }))
        );
        assert_eq!(
            parse("sound https://a/s").unwrap().unwrap().main,
            "https://a/s"
        );
        assert_eq!(parse(" \r\n"), Ok(None));
        assert_eq!(
            parse("title x\nerror It is private\r\n"),
            Err("It is private".into())
        );
    }

    #[test]
    fn an_answer_cannot_name_a_file_of_the_pc() {
        for address in [r"C:\secret.mp4", r"\\server\film.mkv", "file:///C:/a.mp4"] {
            assert!(parse(&format!("video {address}")).is_err(), "{address}");
        }
    }

    /// Two programs of Windows stand for plugins: one that prints nothing without arguments, and one
    /// that prints what it reads.
    #[test]
    fn each_plugin_is_asked_until_one_knows_the_link() {
        let folder = std::env::temp_dir().join(format!("feather-plugin-{}", std::process::id()));
        let plugins = folder.join(FOLDER);
        std::fs::create_dir_all(&plugins).unwrap();
        let system = std::env::var("SystemRoot").unwrap() + "\\System32";
        let link = "https://example.com/a.mp4";
        let ask = || find(Some(&folder), link, || false);

        std::fs::copy(format!("{system}\\findstr.exe"), plugins.join("a.exe")).unwrap();
        let silent = ask();
        std::fs::copy(format!("{system}\\sort.exe"), plugins.join("b.exe")).unwrap();
        let wrong = ask();
        std::fs::write(plugins.join("a.exe"), "not a program").unwrap();
        let broken = ask();
        std::fs::remove_dir_all(&folder).unwrap();
        let none = ask();

        let itself = Ok(Source {
            main: link.into(),
            ..Source::default()
        });
        assert_eq!(silent, itself);
        assert_eq!(
            wrong,
            Err("The plugin gave no answer that can be played".into())
        );
        assert_eq!(broken, Err("The plugin \"a\" cannot be started".into()));
        assert_eq!(none, itself);
    }
}
