//! Updates from GitHub releases.
//!
//! Every release carries `feather-player.exe.minisig`. Its signed comment names the version, so that
//! small file answers "is there anything newer?". The program is installed only if the signature
//! fits it, with a key that is not on GitHub.
//!
//! What the network needs would stay in the memory of the player. So the player starts this same
//! program again as `feather-player --update check` or `--update install`, which works without a
//! window, says what happens in lines of text, and ends.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Seek, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use minisign_verify::{PublicKey, Signature};
use windows::Win32::Foundation::GENERIC_WRITE;
use windows::Win32::Storage::FileSystem::{
    DELETE, FILE_FLAG_DELETE_ON_CLOSE, FILE_SHARE_DELETE, FILE_SHARE_READ,
};

use crate::{http, sys};

/// Where releases come from, the key that they must be signed with, and the version of this
/// program.
#[cfg(not(feature = "test-update"))]
mod origin {
    pub const RELEASES: &str = "https://github.com/risan/feather-player/releases";
    pub const PUBLIC_KEY: &str = "RWSSwkxs1Jn/DDXk1j+eGzFtntFMevblBCPOPe7g2/70VyZhs/1QaxOW";
    pub const VERSION: &str = env!("CARGO_PKG_VERSION");
}

#[cfg(feature = "test-update")]
mod origin {
    pub const RELEASES: &str = env!("FEATHER_TEST_RELEASES");
    pub const PUBLIC_KEY: &str = env!("FEATHER_TEST_KEY");
    pub const VERSION: &str = env!("FEATHER_TEST_VERSION");
}

const PROGRAM: &str = "feather-player.exe";
const COMMENT: &str = "feather-player ";
const MAX_SIGNATURE: usize = 4 * 1024;
const MAX_PROGRAM: usize = 64 * 1024 * 1024;
const DAY: u64 = 24 * 60 * 60;
/// How long the process may take, whatever the server does.
const CHECK_LIMIT: Duration = Duration::from_secs(60);
const INSTALL_LIMIT: Duration = Duration::from_secs(30 * 60);
const OFFLINE: &str = "Could not reach GitHub";
const UNREADABLE: &str = "Could not read the latest release";
const NOT_REPLACED: &str = "The program file could not be replaced";
const IN_A_TEST: &str = "Updates are off in a test";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u32; 3]);

impl Version {
    pub fn current() -> Version {
        Version::parse(origin::VERSION).expect("the version is three numbers")
    }

    /// Exactly `1.2.3`: the text becomes part of an address and of a file name.
    fn parse(text: &str) -> Option<Version> {
        let mut parts = text.split('.').map(|part| {
            let digits = !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());

            digits.then(|| part.parse().ok()).flatten()
        });
        let version = Version([parts.next()??, parts.next()??, parts.next()??]);

        parts.next().is_none().then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, patch] = self.0;

        write!(f, "{major}.{minor}.{patch}")
    }
}

/// What the process says, one line each. A window can be older than the program on the disk, which
/// another window has updated, so these lines and the arguments must keep their meaning.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Percent(u8),
    /// A newer version can be had. Its signature has not been checked yet.
    Found(Version),
    /// Nothing is newer than this version, which is the one on the disk.
    Current(Version),
    /// The new program is in place.
    Installed(Version),
    /// The folder of the program cannot be written.
    NoAccess,
    Failed(String),
}

impl fmt::Display for Answer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Answer::Percent(percent) => write!(f, "percent {percent}"),
            Answer::Found(version) => write!(f, "found {version}"),
            Answer::Current(version) => write!(f, "current {version}"),
            Answer::Installed(version) => write!(f, "installed {version}"),
            Answer::NoAccess => write!(f, "no-access"),
            Answer::Failed(why) => write!(f, "failed {why}"),
        }
    }
}

impl Answer {
    pub fn parse(line: &str) -> Option<Answer> {
        let (name, value) = line.split_once(' ').unwrap_or((line, ""));

        Some(match name {
            "percent" => Answer::Percent(value.parse().ok().filter(|percent| *percent <= 100)?),
            "found" => Answer::Found(Version::parse(value)?),
            "current" => Answer::Current(Version::parse(value)?),
            "installed" => Answer::Installed(Version::parse(value)?),
            "no-access" => Answer::NoAccess,
            "failed" => Answer::Failed(value.into()),
            _ => return None,
        })
    }
}

// ----- In the process of its own -----

/// A published version, as its signature file describes it. Nothing of it is to be trusted until
/// `Source::program` has checked the signature.
struct Release {
    version: Version,
    signature: Signature,
}

impl Release {
    fn read(bytes: &[u8]) -> Option<Release> {
        let signature = Signature::decode(str::from_utf8(bytes).ok()?).ok()?;
        let version = Version::parse(signature.trusted_comment().strip_prefix(COMMENT)?)?;

        Some(Release { version, signature })
    }
}

struct Source {
    releases: String,
    key: PublicKey,
}

impl Source {
    fn new(releases: &str, key: &str) -> Source {
        Source {
            releases: releases.into(),
            key: PublicKey::from_base64(key).expect("the update key is valid"),
        }
    }

    /// The latest release, if it is newer than `current`.
    fn newer(&self, current: Version) -> Result<Option<Release>, String> {
        let url = format!("{}/latest/download/{PROGRAM}.minisig", self.releases);

        let bytes = http::get(&url, MAX_SIGNATURE, |_| {}).map_err(|error| match error.kind() {
            ErrorKind::NotFound => UNREADABLE,
            _ => OFFLINE,
        })?;
        let release = Release::read(&bytes).ok_or(UNREADABLE)?;

        Ok(Some(release).filter(|release| release.version > current))
    }

    /// The program of this release, once its signature has been checked.
    fn program(&self, release: &Release, progress: impl FnMut(u8)) -> Result<Vec<u8>, String> {
        let url = format!("{}/download/v{}/{PROGRAM}", self.releases, release.version);
        let program = http::get(&url, MAX_PROGRAM, progress)
            .map_err(|_| "The update could not be downloaded")?;

        // This covers the comment too, and so the version.
        self.key
            .verify(&program, &release.signature, false)
            .map_err(|_| "The download was not signed by Feather Player")?;

        Ok(program)
    }

    fn check(&self, current: Version) -> Answer {
        match self.newer(current) {
            Ok(Some(release)) => Answer::Found(release.version),
            Ok(None) => Answer::Current(current),
            Err(why) => Answer::Failed(why),
        }
    }

    /// Puts the latest release in the place of `exe`, which has the version `current`.
    fn install(&self, exe: &Path, current: Version, mut say: impl FnMut(Answer)) -> Answer {
        let _alone = match lock(exe) {
            Ok(file) => file,
            Err(error) if sys::in_use(&error) => {
                return Answer::Failed("Another window is updating".into());
            }
            Err(_) => return Answer::NoAccess,
        };
        let release = match self.newer(current) {
            Ok(Some(release)) => release,
            Ok(None) => return Answer::Current(current),
            Err(why) => return Answer::Failed(why),
        };
        let program = match self.program(&release, |percent| say(Answer::Percent(percent))) {
            Ok(program) => program,
            Err(why) => return Answer::Failed(why),
        };

        // From here on the process must not be ended halfway.
        let _whole = INSTALLING.lock().unwrap_or_else(PoisonError::into_inner);

        match replace(exe, &program, current, release.version, act) {
            Ok(()) => Answer::Installed(release.version),
            Err(why) => Answer::Failed(why),
        }
    }
}

/// Held while files are replaced.
static INSTALLING: Mutex<()> = Mutex::new(());

/// What the names of all files have in common that an update makes beside the program. Files with
/// such a name are deleted, so it must be one that nobody gives to a file of their own.
const MARK: &str = ".feather-update";
const REPLACED: &str = ".old.exe";
const STAGED: &str = ".new.exe";

/// A file beside `exe`, such as `feather-player.feather-update-1.2.3.old.exe`.
fn beside(exe: &Path, ending: &str) -> PathBuf {
    let mut name = OsString::from(exe.file_stem().unwrap_or_default());
    name.push(MARK);
    name.push(ending);

    exe.with_file_name(name)
}

/// Keeps other windows from installing at the same time, for as long as the file is open. It goes
/// by itself, also when the process is ended. It also proves that the folder can be written.
fn lock(exe: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .access_mode(GENERIC_WRITE.0 | DELETE.0)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0)
        .open(beside(exe, ".lock"))
}

/// What `replace` does with two names.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// Gives a file a second name.
    Link,
    /// Takes the place of a file that has the other name.
    Rename,
}

fn act(step: Step, from: &Path, to: &Path) -> io::Result<()> {
    match step {
        Step::Link => fs::hard_link(from, to),
        Step::Rename => fs::rename(from, to),
    }
}

/// Puts the new program in the place of the old one, which runs and is kept under another name.
fn replace(
    exe: &Path,
    program: &[u8],
    current: Version,
    new: Version,
    act: impl FnMut(Step, &Path, &Path) -> io::Result<()>,
) -> Result<(), String> {
    let staged = beside(exe, &format!("-{new}{STAGED}"));
    let old = beside(exe, &format!("-{current}{REPLACED}"));

    // Left by an update that was interrupted.
    for left in [&staged, &old] {
        fs::remove_file(left).ok();
    }

    // Nobody else can write to it until it is in place.
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_DELETE.0)
        .open(&staged)
        .map_err(|_| NOT_REPLACED)?;
    let done = file
        .write_all(program)
        .and_then(|()| file.sync_all())
        .map_err(|_| NOT_REPLACED.into())
        .and_then(|()| swap(exe, &staged, &old, act));
    drop(file);

    // Without a program, the user may need both.
    if done.is_err() && exe.exists() {
        fs::remove_file(&staged).ok();
    }

    done
}

fn swap(
    exe: &Path,
    staged: &Path,
    old: &Path,
    mut act: impl FnMut(Step, &Path, &Path) -> io::Result<()>,
) -> Result<(), String> {
    // One step, so that a power cut never leaves the folder without the program. Windows lets
    // nobody replace a program that runs, unless it has a second name.
    if act(Step::Link, exe, old).is_ok() {
        if act(Step::Rename, staged, exe).is_ok() {
            return Ok(());
        }

        fs::remove_file(old).ok();
    }

    // A disk without second names, such as one with exFAT.
    act(Step::Rename, exe, old).map_err(|_| NOT_REPLACED)?;

    if act(Step::Rename, staged, exe).is_ok() {
        return Ok(());
    }

    act(Step::Rename, old, exe).map_err(|_| {
        let name = old.file_name().unwrap_or_default().to_string_lossy();

        format!("The update failed. Feather Player is now in the file {name}")
    })?;

    Err(NOT_REPLACED.into())
}

/// Does the work of `feather-player --update <work>`, and returns the exit code.
pub fn serve(work: &str) -> i32 {
    let limit = match work {
        "check" => CHECK_LIMIT,
        "install" => INSTALL_LIMIT,
        _ => return 2,
    };
    let leave = || {
        // Not while files are being replaced.
        let _whole = INSTALLING.lock().unwrap_or_else(PoisonError::into_inner);
        std::process::exit(1);
    };
    std::thread::spawn(move || {
        std::thread::sleep(limit);
        leave();
    });
    // The player holds the other end and never writes, so this ends when the player does.
    std::thread::spawn(move || {
        io::stdin().read_exact(&mut [0]).ok();
        leave();
    });

    // Nobody may be there to hear it.
    let say = |answer: Answer| {
        writeln!(io::stdout(), "{answer}").ok();
    };

    if !may_ask() {
        say(Answer::Failed(IN_A_TEST.into()));
        return 1;
    }

    let source = Source::new(origin::RELEASES, origin::PUBLIC_KEY);
    let current = Version::current();
    let answer = match (work, std::env::current_exe()) {
        ("install", Ok(exe)) => source.install(&exe, current, say),
        ("install", Err(_)) => Answer::NoAccess,
        _ => source.check(current),
    };
    say(answer);

    0
}

/// Whether GitHub may be asked at all: never by a script or a test.
fn may_ask() -> bool {
    let data = std::env::var_os("FEATHER_DATA");
    let first = std::env::args_os().nth(1);

    // A test build has a server of its own.
    cfg!(feature = "test-update") || !in_a_test(data.as_deref(), first.as_deref())
}

/// Every script gives Feather a folder of its own with FEATHER_DATA.
fn in_a_test(data: Option<&OsStr>, first_argument: Option<&OsStr>) -> bool {
    data.is_some() || first_argument.is_some_and(|argument| argument == "--self-test")
}

// ----- In the player -----

/// The page with the latest release, for a user whose program cannot be replaced.
pub fn page() -> String {
    format!("{}/latest", origin::RELEASES)
}

/// Starts the process, and hands on what it says until it ends. The last answer is never a
/// percentage.
fn ask(work: &str, mut tell: impl FnMut(Answer)) {
    if !may_ask() {
        tell(Answer::Failed(IN_A_TEST.into()));
        return;
    }

    let mut last = None;

    let mut listen = || -> io::Result<()> {
        let mut child = Command::new(std::env::current_exe()?)
            .args(["--update", work])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let output = child.stdout.take().ok_or(ErrorKind::BrokenPipe)?;

        for line in BufReader::new(output).lines() {
            if let Some(answer) = Answer::parse(&line?) {
                last = Some(answer.clone());
                tell(answer);
            }
        }

        Ok(())
    };
    listen().ok();

    if matches!(last, None | Some(Answer::Percent(_))) {
        tell(Answer::Failed(match work {
            "check" => OFFLINE.into(),
            _ => "The update did not finish".into(),
        }));
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

/// When GitHub was last asked, and the newest version that was known then. While it is open, no other
/// window can read or write it.
struct Record {
    file: File,
    at: Option<u64>,
    known: Option<Version>,
}

impl Record {
    fn open(folder: &Path) -> io::Result<Record> {
        fs::create_dir_all(folder)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(folder.join("update.txt"))?;
        let mut text = String::new();
        (&file).take(100).read_to_string(&mut text).ok();
        let mut words = text.split_whitespace();

        Ok(Record {
            at: words.next().and_then(|at| at.parse().ok()),
            known: words.next().and_then(Version::parse),
            file,
        })
    }

    /// Whether a day has passed. A clock that was set back must not stop the checks for ever.
    fn is_due(&self, now: u64) -> bool {
        self.at.is_none_or(|at| now < at || now - at >= DAY)
    }

    fn write(&mut self, now: u64, known: Option<Version>) -> io::Result<()> {
        let known = known.map_or(String::new(), |version| version.to_string());
        self.file.set_len(0)?;
        self.file.rewind()?;

        writeln!(self.file, "{now} {known}")
    }
}

/// What the daily check has to do. A turn that is taken is noted at once, so that no other window
/// asks as well, and that a check that fails is not tried again before the next day. None when that
/// cannot be noted.
fn take_turn(folder: &Path, now: u64) -> Option<(bool, Option<Version>)> {
    let mut record = Record::open(folder).ok()?;
    let due = record.is_due(now);

    if due {
        let known = record.known;
        record.write(now, known).ok()?;
    }

    Some((due, record.known))
}

fn note(folder: &Path, now: u64, answer: &Answer) {
    // An older copy of Feather in another folder shares the note. It learns of this version from it.
    let (Answer::Found(known) | Answer::Current(known)) = answer else {
        return;
    };

    if let Ok(mut record) = Record::open(folder) {
        record.write(now, Some(*known)).ok();
    }
}

/// Looks for a newer version when the last look was a day ago, over all windows.
pub fn check_daily(folder: &Path, mut tell: impl FnMut(Answer)) {
    let Some((due, known)) = take_turn(folder, now()) else {
        return;
    };
    // What an earlier check found is still news, also when this one fails.
    let known = known.filter(|known| *known > Version::current());

    if let Some(known) = known {
        tell(Answer::Found(known));
    }

    if due {
        check(Some(folder), tell);
    }
}

pub fn check(folder: Option<&Path>, mut tell: impl FnMut(Answer)) {
    ask("check", |answer| {
        if let Some(folder) = folder {
            note(folder, now(), &answer);
        }

        tell(answer);
    });
}

pub fn install(tell: impl FnMut(Answer)) {
    ask("install", tell);
}

/// Deletes the programs that updates have replaced. One that still runs in another window stays
/// until the next start.
pub fn remove_old() {
    if let Ok(exe) = std::env::current_exe() {
        remove_old_of(&exe, Version::current());
    }
}

fn remove_old_of(exe: &Path, current: Version) {
    let lower = |path: &Path| path.to_string_lossy().to_lowercase();
    let prefix = lower(&beside(exe, "-"));
    let Some(Ok(entries)) = exe.parent().map(fs::read_dir) else {
        return;
    };

    for entry in entries.flatten() {
        let name = lower(&entry.path());
        let Some(rest) = name.strip_prefix(&prefix) else {
            continue;
        };
        let version = |ending| rest.strip_suffix(ending).and_then(Version::parse);
        let replaced = version(REPLACED).is_some_and(|version| version < current);
        // Left by a PC that lost its power. A newer one may be on its way in just now.
        let staged = version(STAGED).is_some_and(|version| version <= current);

        if replaced || staged {
            fs::remove_file(entry.path()).ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::sync::Arc;

    use super::*;

    // Made with rsign and a throwaway key: NEW over the text "new program", OLDER over "older
    // program", and FOREIGN over "new program" with another key.
    const KEY: &str = "RWQwGJ4ECfc30mBX0nGv0vNdkkeToclSYHRFl27CsoChsZ7zaq05K3ln";
    const NEW: &str = "untrusted comment: test
RUQwGJ4ECfc30o9UZ/WWzBUGq7a/JGHkgl+OWBITesZuL/N97YNhAOG81SHghTC4gLiZJQzxaYzYHDoXBnwDEnt/+9zNg0aiPgc=
trusted comment: feather-player 99.0.0
TFzQKd227vIqd7+T0wdHzUpbUKiaiq0JSb1JfiHPhCmemAPZPaV3/4xBSEWlzf9HAFwFilFAzGIMYILkHrNnAA==
";
    const OLDER: &str = "untrusted comment: test
RUQwGJ4ECfc30knoAGxiFszUK1rZ5tGNs3Twv5f/qHLaSohLmSnVZG2eyx2KPJyKC/DAYK56/5TABVRoaeVR+N5T07CWU9xNdg4=
trusted comment: feather-player 98.0.0
VDmCozY5ZNPIgxTx/V/a/GJZ/xfcqZ8fV9cjy+HmEj89ZpPwWhJo+PPKMsj4g4eJgL13JwWJaOvlJShh44BtCA==
";
    const FOREIGN: &str = "untrusted comment: test
RUSP4Vih/omg7ZsWGTkJzRbCkaNi1rCMN1s/R7Xn7U5j7RftSU4IedrPtn6IPqcS/o8+5AHFTnruzDtgZXrSpnepEZA/oPDW9g8=
trusted comment: feather-player 99.0.0
R65vsx001xvk3J6t0WKzhZ1svoXb9eYmc0ogEhNwOPuv0C5UkOHoVTQBYJPeiDicO7uDA5VbiWndWt3RxSKTBA==
";
    const V1: Version = Version([1, 0, 0]);
    const V99: Version = Version([99, 0, 0]);
    const OLD_NAME: &str = "My pl\u{e4}yer.feather-update-1.0.0.old.exe";
    const UNSIGNED: &str = "The download was not signed by Feather Player";
    const CUT_OFF: &str = "The update could not be downloaded";

    /// A server on this PC that gives the same answer to every request for a path, headers
    /// included, and notes the paths.
    struct Server {
        source: Source,
        asked: Arc<Mutex<Vec<String>>>,
    }

    impl Server {
        fn raw(answers: Vec<(&'static str, String)>) -> Server {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = format!("http://{}", listener.local_addr().unwrap());
            let asked = Arc::new(Mutex::new(Vec::new()));
            let log = asked.clone();

            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let mut stream = stream.unwrap();
                    let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                    let first = lines.next().unwrap().unwrap();
                    let path = first.split(' ').nth(1).unwrap().to_owned();

                    while lines.next().is_some_and(|line| !line.unwrap().is_empty()) {}

                    let missing = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n";
                    let answer = answers
                        .iter()
                        .find(|(name, _)| *name == path)
                        .map_or(missing, |(_, answer)| answer);
                    log.lock().unwrap().push(path);
                    // A client that refuses the answer may be gone.
                    stream.write_all(answer.as_bytes()).ok();
                }
            });

            Server {
                source: Source::new(&address, KEY),
                asked,
            }
        }

        fn new(signature: &str, program: &str) -> Server {
            Server::raw(vec![
                (SIGNATURE_PATH, ok(signature, signature.len())),
                (PROGRAM_PATH, ok(program, program.len())),
            ])
        }

        fn count(&self) -> usize {
            self.asked.lock().unwrap().len()
        }
    }

    const SIGNATURE_PATH: &str = "/latest/download/feather-player.exe.minisig";
    const PROGRAM_PATH: &str = "/download/v99.0.0/feather-player.exe";

    /// A whole answer that says it has `length` bytes.
    fn ok(body: &str, length: usize) -> String {
        format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}")
    }

    /// A folder with a space and letters outside of ASCII, and an old program that the user has
    /// given another name.
    struct Folder {
        path: PathBuf,
        exe: PathBuf,
    }

    impl Folder {
        fn new(name: &str) -> Folder {
            let path = std::env::temp_dir().join(format!(
                "feather {name} \u{e9}\u{4e16} {}",
                std::process::id()
            ));
            fs::remove_dir_all(&path).ok();
            fs::create_dir_all(&path).unwrap();
            let exe = path.join("My pl\u{e4}yer.exe");
            fs::write(&exe, "old").unwrap();

            Folder { path, exe }
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(&self.path)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();

            names
        }

        /// Nothing came of an update.
        fn assert_untouched(&self) {
            assert_eq!(fs::read(&self.exe).unwrap(), b"old");
            assert_eq!(self.names(), ["My pl\u{e4}yer.exe"]);
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.path).ok();
        }
    }

    fn failed(why: &str) -> Answer {
        Answer::Failed(why.into())
    }

    #[test]
    fn versions_are_three_plain_numbers_and_compare_as_numbers() {
        assert!(Version::parse("0.10.0") > Version::parse("0.9.9"));
        assert_eq!(Version::parse("1.2.3").unwrap().to_string(), "1.2.3");

        for bad in [
            "1.2",
            "1.2.3.4",
            "1.2.x",
            "1..3",
            "+1.2.3",
            "1.2.3/../x",
            " 1.2.3",
            "1.2.99999999999",
            "",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_released_program_has_a_valid_key_and_uses_https() {
        PublicKey::from_base64(origin::PUBLIC_KEY).unwrap();
        assert!(origin::RELEASES.starts_with("https://"));
    }

    /// Word by word, because 0.1.0 is one end of it on the PCs of users.
    #[test]
    fn what_the_process_says_is_understood() {
        let version = Version::parse("0.2.0").unwrap();

        for (line, answer) in [
            ("percent 42", Answer::Percent(42)),
            ("found 0.2.0", Answer::Found(version)),
            ("current 0.2.0", Answer::Current(version)),
            ("installed 0.2.0", Answer::Installed(version)),
            ("no-access", Answer::NoAccess),
            (
                "failed Could not reach GitHub",
                failed("Could not reach GitHub"),
            ),
        ] {
            assert_eq!(answer.to_string(), line);
            assert_eq!(Answer::parse(line), Some(answer));
        }

        for bad in ["", "percent 101", "found 1.2", "hello 1.2.3"] {
            assert_eq!(Answer::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_newer_release_takes_the_place_of_the_program() {
        let server = Server::new(NEW, "new program");
        let folder = Folder::new("good");
        let mut said = Vec::new();

        assert_eq!(server.source.check(V1), Answer::Found(V99));
        let answer = server
            .source
            .install(&folder.exe, V1, |answer| said.push(answer));

        assert_eq!(answer, Answer::Installed(V99));
        assert_eq!(said.last(), Some(&Answer::Percent(100)));
        assert_eq!(fs::read(&folder.exe).unwrap(), b"new program");
        let old = folder.path.join(OLD_NAME);
        assert_eq!(fs::read(&old).unwrap(), b"old");
        assert_eq!(folder.names().len(), 2);

        remove_old_of(&folder.exe, V99);
        assert_eq!(folder.names(), ["My pl\u{e4}yer.exe"]);
    }

    #[test]
    fn only_what_the_key_signed_as_that_version_is_installed() {
        let relabelled = OLDER.replace("98.0.0", "99.0.0");

        for (what, signature, program) in [
            ("a changed program", NEW, "bad program"),
            ("another key", FOREIGN, "new program"),
            (
                "an older program under a new name",
                &relabelled,
                "older program",
            ),
            ("the program of another version", NEW, "older program"),
        ] {
            let server = Server::new(signature, program);
            let folder = Folder::new("unsigned");
            let answer = server.source.install(&folder.exe, V1, |_| {});

            assert_eq!(answer, failed(UNSIGNED), "{what}");
            folder.assert_untouched();
        }
    }

    #[test]
    fn nothing_is_loaded_that_is_not_newer() {
        // A signature file that says nothing does not mean that this version is the latest.
        for (signature, current, expected) in [
            (NEW, V99, Answer::Current(V99)),
            (OLDER, V99, Answer::Current(V99)),
            ("not a signature", V1, failed(UNREADABLE)),
            (
                &NEW.replace("99.0.0", "99.0.0/../x"),
                V1,
                failed(UNREADABLE),
            ),
        ] {
            let server = Server::new(signature, "new program");
            let folder = Folder::new("not newer");

            assert_eq!(server.source.check(current), expected);
            let answer = server.source.install(&folder.exe, current, |_| {});
            assert_eq!(answer, expected);
            // The signature twice, and never the program.
            assert_eq!(server.count(), 2);
            folder.assert_untouched();
        }

        let empty = Server::raw(Vec::new());
        assert_eq!(empty.source.check(V1), failed(UNREADABLE));
    }

    #[test]
    fn a_cut_or_too_large_download_is_refused() {
        let folder = Folder::new("cut");
        let install = |program: String| {
            let signature = ok(NEW, NEW.len());
            let server = Server::raw(vec![(SIGNATURE_PATH, signature), (PROGRAM_PATH, program)]);

            server.source.install(&folder.exe, V1, |_| {})
        };

        assert_eq!(install(ok("new pro", 11)), failed(CUT_OFF));
        assert_eq!(install(ok("new program", MAX_PROGRAM + 1)), failed(CUT_OFF));
        folder.assert_untouched();

        // One that does not say how long it is.
        let long = "x".repeat(MAX_SIGNATURE + 1);
        let endless = format!("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{long}");
        let server = Server::raw(vec![(SIGNATURE_PATH, endless)]);
        assert_eq!(server.source.check(V1), failed(OFFLINE));
    }

    #[test]
    fn a_server_that_is_not_there_is_said_so() {
        // A port that was free just now.
        let port = TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .unwrap()
            .port();
        let source = Source::new(&format!("http://127.0.0.1:{port}"), KEY);

        assert_eq!(source.check(V1), failed(OFFLINE));
    }

    #[test]
    fn a_folder_that_cannot_be_written_is_known_before_the_download() {
        let server = Server::new(NEW, "new program");
        // Nobody can make files in a folder that is not there, nor below a file.
        let folder = Folder::new("no access");
        let exe = folder.exe.join("feather-player.exe");

        assert_eq!(server.source.install(&exe, V1, |_| {}), Answer::NoAccess);
        assert_eq!(server.count(), 0);
        folder.assert_untouched();
    }

    #[test]
    fn only_one_window_installs_at_a_time() {
        let server = Server::new(NEW, "new program");
        let folder = Folder::new("two");
        let other = lock(&folder.exe).unwrap();

        let answer = server.source.install(&folder.exe, V1, |_| {});
        assert_eq!(answer, failed("Another window is updating"));
        drop(other);
        folder.assert_untouched();

        let answer = server.source.install(&folder.exe, V1, |_| {});
        assert_eq!(answer, Answer::Installed(V99));
    }

    #[test]
    fn a_program_that_runs_is_replaced_in_one_step() {
        let folder = Folder::new("running");
        let system = std::env::var("SystemRoot").unwrap();
        fs::copy(format!("{system}\\System32\\ping.exe"), &folder.exe).unwrap();
        let mut running = Command::new(&folder.exe)
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let mut steps = Vec::new();

        let done = replace(&folder.exe, b"new", V1, V99, |step, from, to| {
            let result = act(step, from, to);
            steps.push(step);
            assert!(folder.exe.exists(), "missing after {steps:?}");

            result
        });
        let still_runs = running.try_wait().unwrap().is_none();
        running.kill().unwrap();
        running.wait().unwrap();

        assert_eq!(done, Ok(()));
        assert!(still_runs);
        assert_eq!(steps, [Step::Link, Step::Rename]);
        assert_eq!(fs::read(&folder.exe).unwrap(), b"new");
    }

    #[test]
    fn whichever_step_fails_a_program_is_left() {
        let lost = format!("The update failed. Feather Player is now in the file {OLD_NAME}");

        // The numbers of the steps that fail, and what comes of it.
        for (failing, expected) in [
            // No second names, as on exFAT, or none that helps.
            (&[0][..], Ok(())),
            (&[1], Ok(())),
            (&[0, 1], Err(NOT_REPLACED)),
            (&[1, 2], Err(NOT_REPLACED)),
            (&[0, 2], Err(NOT_REPLACED)),
            (&[1, 3], Err(NOT_REPLACED)),
            // Not even the old program can go back.
            (&[0, 2, 3], Err(lost.as_str())),
        ] {
            let folder = Folder::new("steps");
            let mut count = 0;
            let done = replace(&folder.exe, b"new", V1, V99, |step, from, to| {
                count += 1;

                if failing.contains(&(count - 1)) {
                    return Err(ErrorKind::PermissionDenied.into());
                }

                act(step, from, to)
            });

            assert_eq!(done, expected.map_err(String::from), "{failing:?}");
            let old = folder.path.join(OLD_NAME);

            if done.is_ok() {
                assert_eq!(fs::read(&folder.exe).unwrap(), b"new", "{failing:?}");
                assert_eq!(fs::read(old).unwrap(), b"old", "{failing:?}");
            } else if expected == Err(NOT_REPLACED) {
                folder.assert_untouched();
            } else {
                let staged = beside(&folder.exe, "-99.0.0.new.exe");
                assert_eq!(fs::read(old).unwrap(), b"old");
                assert_eq!(fs::read(staged).unwrap(), b"new");
            }
        }
    }

    #[test]
    fn what_an_interrupted_update_left_is_not_in_the_way() {
        let folder = Folder::new("left");
        let staged = beside(&folder.exe, "-99.0.0.new.exe");
        fs::write(&staged, "half of the new prog").unwrap();
        // The power went after the first of the two steps.
        fs::hard_link(&folder.exe, folder.path.join(OLD_NAME)).unwrap();

        assert_eq!(replace(&folder.exe, b"new", V1, V99, act), Ok(()));
        assert_eq!(fs::read(&folder.exe).unwrap(), b"new");
        assert_eq!(fs::read(folder.path.join(OLD_NAME)).unwrap(), b"old");
        assert!(!staged.exists());
    }

    #[test]
    fn nobody_can_change_the_new_program_before_it_is_in_place() {
        let folder = Folder::new("staged");

        let done = replace(&folder.exe, b"new", V1, V99, |step, from, to| {
            if step == Step::Rename {
                assert!(OpenOptions::new().write(true).open(from).is_err());
                assert_eq!(fs::read(from).unwrap(), b"new");
            }

            act(step, from, to)
        });
        assert_eq!(done, Ok(()));

        // What the update did not make stays, also when it is in the way.
        let staged = beside(&folder.exe, "-99.0.0.new.exe");
        fs::create_dir(&staged).unwrap();
        fs::write(staged.join("notes.txt"), "").unwrap();
        let done = replace(&folder.exe, b"newer", V1, V99, act);
        assert_eq!(done, Err(NOT_REPLACED.into()));
        assert_eq!(fs::read(&folder.exe).unwrap(), b"new");
        assert!(staged.join("notes.txt").exists());
    }

    #[test]
    fn only_what_earlier_updates_left_is_deleted() {
        let folder = Folder::new("clean");
        let left = [
            "My pl\u{e4}yer.feather-update-0.9.0.old.exe",
            "MY PL\u{c4}YER.FEATHER-UPDATE-0.10.0.OLD.EXE",
            "My pl\u{e4}yer.feather-update-1.0.0.new.exe",
        ];
        let kept = [
            // Copies that the user keeps.
            "My pl\u{e4}yer-0.9.0.old.exe",
            "My pl\u{e4}yer-0.9.0.exe",
            "My pl\u{e4}yer.old.exe",
            // Another window may be making these.
            OLD_NAME,
            "My pl\u{e4}yer.feather-update-2.0.0.new.exe",
            "My pl\u{e4}yer.feather-update-notes.old.exe",
            "My pl\u{e4}yer.feather-update-0.9.0.old.exe.txt",
            "Other.feather-update-0.9.0.old.exe",
        ];

        for name in left.iter().chain(&kept) {
            fs::write(folder.path.join(name), "").unwrap();
        }

        remove_old_of(&folder.exe, V1);

        for name in left {
            assert!(!folder.path.join(name).exists(), "{name}");
        }

        for name in kept {
            assert!(folder.path.join(name).exists(), "{name}");
        }

        assert!(folder.exe.exists());
    }

    #[test]
    fn a_script_and_a_self_test_never_ask_github() {
        let name = OsStr::new;

        assert!(!in_a_test(None, None));
        assert!(!in_a_test(None, Some(name("film.mkv"))));
        assert!(in_a_test(Some(name(r"C:\data")), None));
        // Also one that is set wrong.
        assert!(in_a_test(Some(name("")), None));
        assert!(in_a_test(None, Some(name("--self-test"))));
    }

    #[test]
    fn one_window_a_day_asks_and_a_clock_set_back_does_not_stop_it() {
        let folder = Folder::new("daily");
        let turn = |now| take_turn(&folder.path, now).unwrap();
        let start = 1_000_000;

        assert_eq!(turn(start), (true, None));
        // The check fails, or another window starts: nobody asks again on this day.
        assert_eq!(turn(start), (false, None));
        note(&folder.path, start, &failed(OFFLINE));
        assert_eq!(turn(start + DAY - 1), (false, None));
        assert_eq!(turn(start + DAY), (true, None));

        // What was found is known to later windows, also once the next check fails.
        note(&folder.path, start + DAY, &Answer::Found(V99));
        assert_eq!(turn(start + DAY + 1), (false, Some(V99)));
        assert_eq!(turn(start + 2 * DAY), (true, Some(V99)));
        assert_eq!(turn(start + 2 * DAY), (false, Some(V99)));
        note(&folder.path, start + 2 * DAY, &failed(UNREADABLE));
        assert_eq!(turn(start + 2 * DAY), (false, Some(V99)));
        note(&folder.path, start + 2 * DAY, &Answer::Current(V1));
        assert_eq!(turn(start + 2 * DAY), (false, Some(V1)));

        // The clock was set back.
        assert_eq!(turn(start), (true, Some(V1)));
        assert_eq!(turn(start + 1), (false, Some(V1)));

        // Another window reads or writes it just now, so that one has the turn.
        let other = Record::open(&folder.path).unwrap();
        assert_eq!(take_turn(&folder.path, start + 9 * DAY), None);
        drop(other);

        // A damaged one counts as none.
        fs::write(folder.path.join("update.txt"), [0xff; 50]).unwrap();
        assert_eq!(turn(start), (true, None));

        // Where nothing can be noted, nobody asks.
        assert_eq!(take_turn(&folder.exe, start), None);
    }
}
