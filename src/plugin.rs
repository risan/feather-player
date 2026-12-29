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
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
};

use windows::core::Error;

use crate::web::{self, Source};

const FOLDER: &str = "plugins";
/// How long one plugin may take.
const TIME: Duration = Duration::from_secs(40);
const LOOK: Duration = Duration::from_millis(20);
/// The bytes of an answer that are read, and the characters of a text that are shown.
const ANSWER: u64 = 64 * 1024;
const TEXT: usize = 200;
const NO_ANSWER: &str = "The plugin gave no answer that can be played";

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

/// Lets a program run that was started with its first thread asleep.
fn wake(child: &Child) -> Result<(), Error> {
    // SAFETY: the handles are used while they are open, and closed once. The entry has the size that it
    // names.
    unsafe {
        let threads = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)?;
        let mut entry = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let mut more = Thread32First(threads, &mut entry);

        while more.is_ok() && entry.th32OwnerProcessID != child.id() {
            more = Thread32Next(threads, &mut entry);
        }

        CloseHandle(threads).ok();
        more?;
        let thread = OpenThread(THREAD_SUSPEND_RESUME, false, entry.th32ThreadID)?;
        let resumed = ResumeThread(thread);
        let failed = Error::from_thread();
        CloseHandle(thread).ok();

        if resumed == u32::MAX {
            Err(failed)
        } else {
            Ok(())
        }
    }
}

/// Runs one plugin. None when it takes too long, or when `quit` says to stop.
fn run(program: &Path, link: &str, quit: &impl Fn() -> bool) -> io::Result<Option<Vec<u8>>> {
    let end = Instant::now() + TIME;
    // It sleeps until it is in the job, so that nothing it starts is left out.
    let mut child = Command::new(program)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0 | CREATE_SUSPENDED.0)
        .spawn()?;
    let job = Job::around(&child)
        .and_then(|job| wake(&child).map(|()| job))
        .inspect_err(|_| {
            child.kill().ok();
        })?;
    let mut input = child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
    let output = child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
    let question = format!("feather-plugin 1\nplay {link}\n");
    let (send, answered) = channel();

    // Nobody waits for these two: the end of the job ends them.
    std::thread::spawn(move || {
        // One that ends without reading is one that has no answer.
        input.write_all(question.as_bytes()).ok();
    });
    std::thread::spawn(move || {
        let mut answer = Vec::new();

        if output.take(ANSWER + 1).read_to_end(&mut answer).is_ok() {
            send.send(answer).ok();
        }
    });

    let answer = loop {
        match answered.recv_timeout(LOOK) {
            Ok(answer) => break Some(answer),
            Err(RecvTimeoutError::Timeout) if !quit() && Instant::now() < end => {}
            Err(_) => break None,
        }
    };
    drop(job);
    // The job ended it, or it ended before.
    child.wait().ok();

    Ok(answer)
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
fn parse(answer: &[u8]) -> Result<Option<Source>, String> {
    // The end of a longer one is missing.
    if answer.len() as u64 > ANSWER {
        return Err(NO_ANSWER.into());
    }

    let answer = std::str::from_utf8(answer).map_err(|_| NO_ANSWER)?;
    let find = |name: &str| {
        answer
            .lines()
            .map(|line| line.split_once(' ').unwrap_or((line, "")))
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.trim())
    };
    // An answer comes from the web. It must not make Feather read a file of this PC.
    let address = |name: &str| match find(name) {
        Some(address) if !web::is_link(Path::new(address)) => Err(NO_ANSWER),
        address => Ok(address.map(String::from)),
    };

    if let Some(why) = find("error") {
        return Err(if why.is_empty() {
            NO_ANSWER.into()
        } else {
            shown(why)
        });
    }

    if answer.trim().is_empty() {
        return Ok(None);
    }

    let source = Source {
        title: find("title").map(shown).filter(|title| !title.is_empty()),
        video: address("video")?,
        sound: address("sound")?,
    };

    if source.video.is_none() && source.sound.is_none() {
        return Err(NO_ANSWER.into());
    }

    Ok(Some(source))
}

/// What to play for `link`: what the first plugin that knows it says, or else the link itself.
pub fn find(folder: Option<&Path>, link: &str, quit: impl Fn() -> bool) -> Result<Source, String> {
    for program in folder.map(programs).unwrap_or_default() {
        // The link was closed, and is nothing for the next one.
        if quit() {
            return Err(String::new());
        }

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
        video: Some(link.into()),
        ..Source::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_read_line_by_line() {
        let parse = |answer: &str| parse(answer.as_bytes());

        assert_eq!(
            parse("title A film\u{7}  \nvideo https://a/v?x=1 2\nsound https://a/s\n"),
            Ok(Some(Source {
                title: Some("A film".into()),
                video: Some("https://a/v?x=1 2".into()),
                sound: Some("https://a/s".into()),
            }))
        );
        let sound = parse("sound https://a/s").unwrap().unwrap();
        assert_eq!(
            (sound.video, sound.sound),
            (None, Some("https://a/s".into()))
        );
        assert_eq!(parse(" \r\n"), Ok(None));
        assert_eq!(
            parse("title x\nerror It is private\r\n"),
            Err("It is private".into())
        );
        assert_eq!(parse("error\nvideo https://a/v"), Err(NO_ANSWER.into()));
        assert_eq!(parse("video \nsound https://a/s"), Err(NO_ANSWER.into()));
        assert_eq!(super::parse(b"video https://a/\xff"), Err(NO_ANSWER.into()));
        // The end of it is missing, and with it perhaps an error.
        let long = format!("video https://a/v\n{}", "x".repeat(ANSWER as usize));
        assert_eq!(parse(&long), Err(NO_ANSWER.into()));
    }

    #[test]
    fn an_answer_cannot_name_a_file_of_the_pc() {
        for address in [r"C:\secret.mp4", r"\\server\film.mkv", "file:///C:/a.mp4"] {
            let answer = format!("video {address}\nsound https://a/s");
            assert!(parse(answer.as_bytes()).is_err(), "{address}");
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
            video: Some(link.into()),
            ..Source::default()
        });
        assert_eq!(silent, itself);
        assert_eq!(wrong, Err(NO_ANSWER.into()));
        assert_eq!(broken, Err("The plugin \"a\" cannot be started".into()));
        assert_eq!(none, itself);
    }
}
