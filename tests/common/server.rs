//! A web server on this PC, for one file.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Default)]
pub struct Rules {
    /// It gives the whole file only.
    pub no_parts: bool,
    /// The status of every answer, if it is not a file.
    pub status: Option<u16>,
    /// It breaks off the second of every so many answers in the middle.
    pub breaks: Option<usize>,
    /// It breaks off every answer at once.
    pub down: AtomicBool,
    /// It takes requests, and does not answer them yet.
    pub hold: AtomicBool,
    /// It takes the next request, and never answers that one.
    pub stuck: AtomicBool,
    /// Its file has become one byte shorter.
    pub shorter: AtomicBool,
    /// A part is so many bytes longer than it says, or, below zero, shorter than was asked for.
    pub extra: isize,
}

pub struct Server {
    pub address: String,
    pub rules: Arc<Rules>,
    pub answers: Arc<AtomicUsize>,
}

impl Server {
    pub fn start(file: Vec<u8>, rules: Rules) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/file", listener.local_addr().unwrap());
        let file: Arc<[u8]> = file.into();
        let rules = Arc::new(rules);
        let answers = Arc::new(AtomicUsize::new(0));
        let server = Server {
            address,
            rules: rules.clone(),
            answers: answers.clone(),
        };

        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (file, rules, answers) = (file.clone(), rules.clone(), answers.clone());
                // Ends when the reader closes the connection.
                std::thread::spawn(move || while answer(&stream, &file, &rules, &answers) {});
            }
        });

        server
    }
}

/// Answers one request. Returns false when the connection is over.
fn answer(mut stream: &TcpStream, file: &[u8], rules: &Rules, answers: &AtomicUsize) -> bool {
    let mut range = None;
    let mut lines = 0;

    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else {
            return false;
        };

        if line.is_empty() {
            break;
        }

        lines += 1;

        if let Some(asked) = line.strip_prefix("Range: bytes=") {
            let (from, to) = asked.split_once('-').unwrap();
            range = Some((from.parse().unwrap(), to.parse::<usize>().unwrap() + 1));
        }
    }

    if lines > 0 && rules.stuck.swap(false, Ordering::Relaxed) {
        // Until the reader closes the connection.
        BufReader::new(stream).lines().next();

        return false;
    }

    while rules.hold.load(Ordering::Relaxed) {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    if lines == 0 || rules.down.load(Ordering::Relaxed) {
        return false;
    }

    let file = &file[..file.len() - usize::from(rules.shorter.load(Ordering::Relaxed))];
    let number = answers.fetch_add(1, Ordering::Relaxed);

    if let Some(status) = rules.status {
        let head = format!("HTTP/1.1 {status} No\r\nContent-Length: 0\r\n\r\n");

        return stream.write_all(head.as_bytes()).is_ok();
    }

    let long = rules.extra.max(0) as usize;
    let (head, mut body) = match range.filter(|_| !rules.no_parts) {
        Some((from, to)) => {
            let to = to.min(file.len());
            let short = rules.extra.min(0).unsigned_abs();
            let to = if to - from > short { to - short } else { to };
            let head = format!(
                "HTTP/1.1 206 Part\r\nContent-Range: bytes {from}-{}/{}\r\n",
                to - 1,
                file.len()
            );

            (head, file[from..to].to_vec())
        }
        None => ("HTTP/1.1 200 OK\r\n".into(), file.to_vec()),
    };
    body.resize(body.len() + long, 7);
    let head = format!("{head}Content-Length: {}\r\n\r\n", body.len());
    let broken = rules.breaks.is_some_and(|every| number % every == 1);
    let sent = if broken { body.len() / 2 } else { body.len() };

    stream.write_all(head.as_bytes()).is_ok() && stream.write_all(&body[..sent]).is_ok() && !broken
}
