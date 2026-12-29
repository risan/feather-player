//! A file on a web server that plays while it comes in. A thread of its own keeps a few seconds of it
//! in memory. It asks for one part after another, so that a long pause holds no connection open.

use std::collections::VecDeque;
use std::io::ErrorKind;
use std::mem::MaybeUninit;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use crate::http::{self, CHUNK, Client};

/// The bytes that wait to be played, of a file with a picture and of one with sound alone.
const PICTURE_BUFFER: usize = 4 * 1024 * 1024;
const SOUND_BUFFER: usize = 512 * 1024;
/// How long to wait before each new try after a lost connection.
#[cfg(not(test))]
const RETRIES: [Duration; 4] = [
    Duration::from_millis(200),
    Duration::from_secs(1),
    Duration::from_secs(3),
    Duration::from_secs(5),
];
#[cfg(test)]
const RETRIES: [Duration; 2] = [Duration::from_millis(1), Duration::from_millis(20)];
/// How often a wait looks whether it is still wanted.
const LOOK: Duration = Duration::from_millis(50);

/// The characters of the longest address.
pub const LONGEST: usize = 8192;

/// Whether this is the address of something on the web, not a file. A text of more lines is none: a
/// plugin gets the address as one line.
pub fn is_link(path: &Path) -> bool {
    path.to_str().is_some_and(|text| {
        text.len() <= LONGEST && !text.contains(char::is_control) && http::split(text).is_some()
    })
}

/// What to play for a link: a picture, sound, or both.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Source {
    pub title: Option<String>,
    /// The address of the picture, or of picture and sound in one file.
    pub video: Option<String>,
    /// The address of the sound, when it is a file of its own.
    pub sound: Option<String>,
}

#[derive(Default)]
struct Inner {
    /// What came in and was not read yet. It starts at byte `start` of the file.
    waiting: VecDeque<u8>,
    start: u64,
    /// Counts the jumps. What comes in for an older number is thrown away.
    turn: u64,
    /// The server answered.
    known: bool,
    size: Option<u64>,
    /// The server gives parts of the file.
    jumps: bool,
    at_end: bool,
    failed: Option<String>,
    quit: bool,
    /// The bytes that `waiting` may hold.
    limit: usize,
}

impl Inner {
    /// Keeps `bytes`, for which there is room. By itself, the queue could grow to far more than that.
    fn keep(&mut self, bytes: &[u8]) {
        let length = self.waiting.len() + bytes.len();

        if length > self.waiting.capacity() {
            let room = (2 * self.waiting.capacity()).max(length).min(self.limit);
            self.waiting.reserve_exact(room - self.waiting.len());
        }

        self.waiting.extend(bytes);
    }
}

struct Pipe {
    url: String,
    /// None when WinHTTP cannot be used.
    client: OnceLock<Option<Client>>,
    inner: Mutex<Inner>,
    changed: Condvar,
}

/// Why a fetch stopped before its end.
enum Stopped {
    /// The reader jumped or went away.
    Unwanted,
    /// It can work the next time.
    Lost,
    /// It cannot.
    Failed(String),
}

impl Pipe {
    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until there is room for `bytes` more. Returns false when nobody wants them now.
    fn wait_for_room(&self, turn: u64, bytes: usize) -> bool {
        let inner = self
            .changed
            .wait_while(self.inner(), |inner| {
                !inner.quit && inner.turn == turn && inner.waiting.len() + bytes > inner.limit
            })
            .unwrap_or_else(PoisonError::into_inner);

        !inner.quit && inner.turn == turn
    }

    /// Asks for the part of the file from `from` on, and keeps what comes.
    fn fetch(&self, from: u64, turn: u64) -> Result<(), Stopped> {
        let client = self.client.get_or_init(|| Client::new().ok());
        let client = client.as_ref().ok_or(Stopped::Lost)?;
        let (part, size) = {
            let inner = self.inner();

            (inner.limit / 4, inner.size)
        };
        let to = (from + part as u64).min(size.unwrap_or(u64::MAX));
        let response = client.ask(&self.url, Some((from, to))).map_err(|error| {
            // An address that WinHTTP does not understand.
            if error.kind() == ErrorKind::InvalidInput {
                Stopped::Failed("This link cannot be opened".into())
            } else {
                Stopped::Lost
            }
        })?;
        let status = response.status().map_err(|_| Stopped::Lost)?;
        // The end of what this answer holds, and the size of the file.
        let (jumps, end, size) = match (status, response.part()) {
            (206, Some((start, end, size))) if start == from => (true, Some(end), Some(size)),
            // The whole file, from a server that knows no parts.
            (200, _) if from == 0 => (false, response.length(), response.length()),
            (403 | 410, _) => {
                return Err(Stopped::Failed("The server refused this link".into()));
            }
            (404, _) => {
                return Err(Stopped::Failed("The server does not have this file".into()));
            }
            (429 | 500..=599, _) => return Err(Stopped::Lost),
            _ => {
                return Err(Stopped::Failed(format!(
                    "The server gave no file (status {status})"
                )));
            }
        };

        {
            let mut inner = self.inner();

            if inner.turn != turn {
                return Err(Stopped::Unwanted);
            }

            // Its reader knows the first answer, and what it read so far.
            if inner.known && (inner.jumps, inner.size) != (jumps, size) {
                return Err(Stopped::Failed("The file on the server has changed".into()));
            }

            // One long answer cannot be cut later, so it starts with the small buffer.
            if !inner.known && !jumps {
                inner.limit = SOUND_BUFFER;
            }

            inner.known = true;
            inner.jumps = jumps;
            inner.size = size;
        }

        self.changed.notify_all();
        let mut at = from;
        let mut chunk = vec![0; CHUNK];

        while end != Some(at) {
            // A server can send more than it said.
            let rest = end.map_or(CHUNK as u64, |end| (end - at).min(CHUNK as u64));
            let read = response
                .read(&mut chunk[..rest as usize])
                .map_err(|_| Stopped::Lost)?;

            if read == 0 {
                // A stream without a length ends like this, and any other one is cut.
                return match end {
                    None => {
                        self.finish(turn);
                        Ok(())
                    }
                    Some(_) => Err(Stopped::Lost),
                };
            }

            if !self.wait_for_room(turn, read) {
                return Err(Stopped::Unwanted);
            }

            let mut inner = self.inner();

            if inner.turn != turn {
                return Err(Stopped::Unwanted);
            }

            inner.keep(&chunk[..read]);
            at += read as u64;
            drop(inner);
            self.changed.notify_all();
        }

        if size == Some(at) {
            self.finish(turn);
        }

        Ok(())
    }

    fn finish(&self, turn: u64) {
        let mut inner = self.inner();
        inner.at_end |= inner.turn == turn;
        drop(inner);
        self.changed.notify_all();
    }

    /// Waits before the next try. Returns false when there is none.
    fn rest(&self, turn: u64, tries: usize) -> bool {
        let Some(time) = RETRIES.get(tries) else {
            return false;
        };
        drop(
            self.changed
                .wait_timeout_while(self.inner(), *time, |inner| {
                    !inner.quit && inner.turn == turn
                }),
        );

        true
    }

    /// Fetches until the reader jumps or is gone. Each jump has a thread of its own and nobody waits for
    /// the last one, because its request can hang. That ends by itself after the time limit.
    fn run(&self, turn: u64) {
        // How often it failed since the last byte came in, and where that was.
        let mut tries = 0;
        let mut reached = None;

        loop {
            let from = {
                let inner = self
                    .changed
                    .wait_while(self.inner(), |inner| {
                        !inner.quit
                            && inner.turn == turn
                            && (inner.at_end
                                || inner.failed.is_some()
                                || inner.waiting.len() + inner.limit / 4 > inner.limit)
                    })
                    .unwrap_or_else(PoisonError::into_inner);

                if inner.quit || inner.turn != turn {
                    return;
                }

                inner.start + inner.waiting.len() as u64
            };

            if reached != Some(from) {
                tries = 0;
                reached = Some(from);
            }

            let why = match self.fetch(from, turn) {
                Ok(()) => continue,
                Err(Stopped::Unwanted) => return,
                // What came in counts as well: the next try goes on after it.
                Err(Stopped::Lost) if self.can_go_on() && self.rest(turn, tries) => {
                    tries += 1;
                    continue;
                }
                Err(Stopped::Lost) => "The connection was lost".into(),
                Err(Stopped::Failed(why)) => why,
            };
            let mut inner = self.inner();

            if inner.turn == turn {
                inner.failed = Some(why);
            }

            drop(inner);
            self.changed.notify_all();
        }
    }

    /// Whether a new request can go on where the last one stopped. A server that knows no parts
    /// would begin again.
    fn can_go_on(&self) -> bool {
        let inner = self.inner();

        !inner.known || inner.jumps || (inner.start == 0 && inner.waiting.is_empty())
    }
}

/// Reads one address.
pub struct Stream(Arc<Pipe>);

impl Stream {
    /// Begins to fetch. `sound` is for a file of sound alone, which needs less memory.
    pub fn new(url: &str, sound: bool) -> Stream {
        let limit = if sound { SOUND_BUFFER } else { PICTURE_BUFFER };
        let stream = Stream(Arc::new(Pipe {
            url: url.into(),
            client: OnceLock::new(),
            inner: Mutex::new(Inner {
                limit,
                ..Inner::default()
            }),
            changed: Condvar::new(),
        }));
        stream.fetch(0);

        stream
    }

    fn fetch(&self, turn: u64) {
        let pipe = self.0.clone();
        std::thread::spawn(move || pipe.run(turn));
    }

    /// Takes the buffer that fits the file, now that it is known whether it has a picture. What waits of
    /// sound alone is cut to that, and the rest is asked for again when there is room.
    pub fn settle(&self, has_picture: bool) {
        let mut inner = self.0.inner();

        if has_picture {
            inner.limit = PICTURE_BUFFER;
            drop(inner);
            self.0.changed.notify_all();
            return;
        }

        if inner.limit == SOUND_BUFFER {
            return;
        }

        inner.limit = SOUND_BUFFER;
        inner.at_end &= inner.waiting.len() <= SOUND_BUFFER;
        inner.waiting.truncate(SOUND_BUFFER);
        inner.waiting.shrink_to_fit();
        inner.turn += 1;
        let turn = inner.turn;
        drop(inner);
        self.0.changed.notify_all();
        self.fetch(turn);
    }

    /// Waits until `ready` or a failure, or until `quit` says to stop.
    fn wait(
        &self,
        quit: impl Fn() -> bool,
        ready: impl Fn(&Inner) -> bool,
    ) -> Result<MutexGuard<'_, Inner>, String> {
        let mut inner = self.0.inner();

        loop {
            if ready(&inner) {
                return Ok(inner);
            }

            if let Some(why) = &inner.failed {
                return Err(why.clone());
            }

            if quit() {
                return Err(String::new());
            }

            inner = self
                .0
                .changed
                .wait_timeout(inner, LOOK)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Waits until the server has answered.
    pub fn open(&self, quit: impl Fn() -> bool) -> Result<(), String> {
        self.wait(quit, |inner| inner.known).map(drop)
    }

    /// The length of the file, when the server says it.
    pub fn size(&self) -> Option<u64> {
        self.0.inner().size
    }

    pub fn jumps(&self) -> bool {
        self.0.inner().jumps
    }

    /// Why nothing more comes.
    pub fn failed(&self) -> Option<String> {
        self.0.inner().failed.clone()
    }

    /// Nothing is there to be read now, and more is to come.
    pub fn is_dry(&self) -> bool {
        let inner = self.0.inner();

        inner.waiting.is_empty() && !inner.at_end && inner.failed.is_none()
    }

    /// Fills the start of `bytes`, and waits for some. Returns 0 at the end of the file.
    pub fn read(
        &self,
        bytes: &mut [MaybeUninit<u8>],
        quit: impl Fn() -> bool,
    ) -> Result<usize, String> {
        let mut inner = self.wait(quit, |inner| !inner.waiting.is_empty() || inner.at_end)?;
        let count = bytes.len().min(inner.waiting.len());
        let (first, second) = inner.waiting.as_slices();
        let split = count.min(first.len());
        bytes[..split].write_copy_of_slice(&first[..split]);
        bytes[split..count].write_copy_of_slice(&second[..count - split]);
        inner.waiting.drain(..count);
        inner.start += count as u64;
        drop(inner);
        self.0.changed.notify_all();

        Ok(count)
    }

    /// Goes on at byte `to`. After a failure it tries again, also for the same place.
    pub fn jump(&self, to: u64) {
        let mut inner = self.0.inner();
        let ahead = to.checked_sub(inner.start);
        let turn = match ahead {
            Some(ahead) if inner.failed.is_none() && ahead <= inner.waiting.len() as u64 => {
                inner.waiting.drain(..ahead as usize);
                None
            }
            _ => {
                inner.waiting.clear();
                inner.turn += 1;
                inner.at_end = inner.size.is_some_and(|size| to >= size);
                inner.failed = None;
                Some(inner.turn)
            }
        };

        inner.start = to;
        drop(inner);
        self.0.changed.notify_all();

        if let Some(turn) = turn {
            self.fetch(turn);
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let mut inner = self.0.inner();
        inner.quit = true;
        // The thread can wait for the server for a while.
        inner.waiting = VecDeque::new();
        drop(inner);
        self.0.changed.notify_all();
    }
}

#[cfg(test)]
#[path = "../tests/common/server.rs"]
pub mod server;

#[cfg(test)]
mod tests {
    use super::server::{Rules, Server};
    use std::time::Instant;

    use super::*;

    /// A file in which every place looks different.
    fn file(length: usize) -> Vec<u8> {
        let mut seed = 1_u32;

        std::iter::repeat_with(|| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);

            (seed >> 24) as u8
        })
        .take(length)
        .collect()
    }

    fn read(stream: &Stream, count: usize) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut part = [MaybeUninit::uninit(); 5000];

        while bytes.len() < count {
            let wanted = part.len().min(count - bytes.len());
            let read = stream.read(&mut part[..wanted], || false).unwrap();

            if read == 0 {
                break;
            }

            // SAFETY: `read` wrote so many.
            bytes.extend(
                part[..read]
                    .iter()
                    .map(|byte| unsafe { byte.assume_init() }),
            );
        }

        bytes
    }

    #[test]
    fn a_link_is_told_apart_from_a_file() {
        for link in ["https://a.b/c", "HTTP://a.b/c"] {
            assert!(is_link(Path::new(link)), "{link}");
        }

        for file in [
            r"C:\https\a.mkv",
            "https",
            "file:///C:/a.mkv",
            "\u{fc}ttps://a",
            "https://a.b/c\nand a note",
            "https://",
        ] {
            assert!(!is_link(Path::new(file)), "{file}");
        }
    }

    #[test]
    fn a_file_comes_whole_and_from_any_place_also_over_a_bad_connection() {
        let file = file(3 * SOUND_BUFFER + 77);
        let rules = Rules {
            breaks: Some(3),
            ..Rules::default()
        };
        let server = Server::start(file.clone(), rules);
        let stream = Stream::new(&server.address, true);

        stream.open(|| false).unwrap();
        assert_eq!(stream.size(), Some(file.len() as u64));
        assert!(stream.jumps());
        assert!(read(&stream, usize::MAX) == file, "the whole file");

        // Back, a little ahead within what waits, far ahead, and to the end.
        for place in [1000, 1500, file.len() - 9, file.len(), 0] {
            stream.jump(place as u64);
            let end = file.len().min(place + 400);

            assert!(read(&stream, 400) == file[place..end], "{place}");
        }
    }

    #[test]
    fn no_more_comes_in_than_there_is_room_for() {
        let server = Server::start(file(4 * SOUND_BUFFER), Rules::default());
        let stream = Stream::new(&server.address, true);
        stream.open(|| false).unwrap();

        let limit = Instant::now() + Duration::from_secs(10);

        while stream.0.inner().waiting.len() < SOUND_BUFFER {
            assert!(Instant::now() < limit, "{:?}", stream.failed());
            std::thread::sleep(Duration::from_millis(5));
        }

        // More would come now.
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(stream.0.inner().waiting.len(), SOUND_BUFFER);
        assert!(stream.0.inner().waiting.capacity() <= SOUND_BUFFER);
        assert_eq!(server.answers.load(std::sync::atomic::Ordering::Relaxed), 4);
    }

    #[test]
    fn a_server_that_knows_no_parts_gives_the_file_from_its_start() {
        let file = file(3 * SOUND_BUFFER);
        let rules = Rules {
            no_parts: true,
            ..Rules::default()
        };
        let server = Server::start(file.clone(), rules);
        let stream = Stream::new(&server.address, false);

        stream.open(|| false).unwrap();
        assert!(!stream.jumps());
        assert!(read(&stream, 5000) == file[..5000]);
        // It is sound, whose rest cannot be asked for again.
        stream.settle(false);
        assert!(read(&stream, SOUND_BUFFER) == file[5000..5000 + SOUND_BUFFER]);
        assert!(stream.0.inner().waiting.capacity() <= SOUND_BUFFER);
        // As if it had a picture.
        stream.settle(true);
        assert_eq!(stream.0.inner().limit, PICTURE_BUFFER);
        stream.jump(0);
        assert!(read(&stream, 4 * SOUND_BUFFER) == file);
    }

    #[test]
    fn a_failure_says_why_and_a_jump_tries_again() {
        let refused = Server::start(
            Vec::new(),
            Rules {
                status: Some(404),
                ..Rules::default()
            },
        );
        let stream = Stream::new(&refused.address, true);
        assert_eq!(
            stream.open(|| false),
            Err("The server does not have this file".into())
        );

        let file = file(4 * SOUND_BUFFER);
        let server = Server::start(file.clone(), Rules::default());
        let stream = Stream::new(&server.address, true);
        assert!(read(&stream, 1000) == file[..1000]);
        server
            .rules
            .down
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let mut rest = vec![MaybeUninit::uninit(); 4 * SOUND_BUFFER];
        let lost = loop {
            match stream.read(&mut rest, || false) {
                Err(why) => break why,
                Ok(read) => assert_ne!(read, 0, "it ended"),
            }
        };
        assert_eq!(lost, "The connection was lost");

        server
            .rules
            .down
            .store(false, std::sync::atomic::Ordering::Relaxed);
        stream.jump(2000);
        assert!(read(&stream, 1000) == file[2000..3000]);
    }

    #[test]
    fn a_jump_does_not_wait_for_a_request_that_hangs() {
        let file = file(16 * SOUND_BUFFER);
        let server = Server::start(file.clone(), Rules::default());
        let stream = Stream::new(&server.address, true);
        assert_eq!(read(&stream, 10).len(), 10);
        let stuck = &server.rules.stuck;
        stuck.store(true, std::sync::atomic::Ordering::Relaxed);
        stream.jump(4 * SOUND_BUFFER as u64);
        let limit = Instant::now() + Duration::from_secs(5);

        while stuck.load(std::sync::atomic::Ordering::Relaxed) {
            assert!(Instant::now() < limit, "it never asks");
            std::thread::sleep(Duration::from_millis(1));
        }

        let place = 8 * SOUND_BUFFER;
        stream.jump(place as u64);
        assert!(read(&stream, 1000) == file[place..place + 1000]);
        assert!(Instant::now() < limit, "it waited for the other request");
    }

    #[test]
    fn what_waits_takes_no_more_memory_than_it_may() {
        for size in [1000, 5000, 8192, 50_000, CHUNK] {
            let mut inner = Inner {
                limit: SOUND_BUFFER,
                ..Inner::default()
            };

            while inner.waiting.len() + size <= SOUND_BUFFER {
                inner.keep(&vec![0; size]);
                let room = inner.waiting.capacity();
                assert!(room <= SOUND_BUFFER, "{size}");
                assert!(room < 2 * inner.waiting.len(), "{size}");
            }
        }
    }

    #[test]
    fn sound_alone_keeps_less_and_misses_nothing() {
        let file = file(PICTURE_BUFFER);
        let server = Server::start(file.clone(), Rules::default());
        let stream = Stream::new(&server.address, false);
        assert!(read(&stream, 1000) == file[..1000]);
        stream.settle(false);
        assert!(stream.0.inner().waiting.capacity() <= SOUND_BUFFER);
        assert!(read(&stream, usize::MAX) == file[1000..]);
        assert!(stream.0.inner().waiting.capacity() <= SOUND_BUFFER);
    }

    #[test]
    fn a_wait_ends_when_the_file_is_closed() {
        // It takes the connection and never answers.
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/", silent.local_addr().unwrap());
        let stream = Stream::new(&address, true);

        assert!(stream.open(|| true).is_err());
    }

    #[test]
    fn a_file_that_changed_on_the_way_is_not_put_together() {
        let server = Server::start(file(4 * SOUND_BUFFER), Rules::default());
        let stream = Stream::new(&server.address, true);
        assert_eq!(read(&stream, 10).len(), 10);
        server
            .rules
            .shorter
            .store(true, std::sync::atomic::Ordering::Relaxed);
        stream.jump(3 * SOUND_BUFFER as u64);

        assert_eq!(
            stream.read(&mut [MaybeUninit::uninit(); 10], || false),
            Err("The file on the server has changed".into())
        );
    }

    #[test]
    fn short_parts_and_parts_that_are_too_long_give_the_same_file() {
        let file = file(SOUND_BUFFER);

        for extra in [-1000, 7] {
            let rules = Rules {
                extra,
                ..Rules::default()
            };
            let server = Server::start(file.clone(), rules);
            let stream = Stream::new(&server.address, true);

            assert!(read(&stream, usize::MAX) == file, "{extra}");
        }
    }
}
