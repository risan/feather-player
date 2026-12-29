//! Reads from web servers with WinHTTP, which is part of Windows and knows its proxy and certificates.

use std::ffi::c_void;
use std::io::{Error, ErrorKind, Result};

use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR, w};

/// Tells the server which version asks. `scripts/sign.ps1` signs only a program with this text in it,
/// so a test build must have another one.
#[cfg(not(feature = "test-update"))]
const AGENT: &str = concat!("feather-player/", env!("CARGO_PKG_VERSION"));
#[cfg(feature = "test-update")]
const AGENT: &str = "feather-player test build";
/// Milliseconds that each step may take: finding the server, connecting, sending, and every wait for
/// data.
const TIMEOUT: i32 = 15_000;
pub const CHUNK: usize = 64 * 1024;

struct Handle(*mut c_void);

impl Handle {
    /// Takes what a WinHTTP call returned, which is null when it failed.
    fn new(handle: *mut c_void) -> Result<Handle> {
        if handle.is_null() {
            return Err(windows::core::Error::from_thread().into());
        }

        Ok(Handle(handle))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is owned here and closed once.
        unsafe { WinHttpCloseHandle(self.0).ok() };
    }
}

/// The parts of an address: whether it is HTTPS, the server, its port and the path.
pub fn split(url: &str) -> Option<(bool, &str, u16, &str)> {
    // What follows a "#" is for the reader, not for the server.
    let (scheme, rest) = url.split('#').next()?.split_once("://")?;
    let secure = scheme.eq_ignore_ascii_case("https");

    if !secure && !scheme.eq_ignore_ascii_case("http") {
        return None;
    }

    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (server, path) = rest.split_at(end);
    // No name and password are sent.
    let server = server.rsplit('@').next()?;
    let (name, port) = match server.split_once(':') {
        Some((name, port)) => (name, port.parse().ok()?),
        None => (server, if secure { 443 } else { 80 }),
    };

    (!name.is_empty()).then_some((secure, name, port, path))
}

/// The connections to servers, which are used again.
pub struct Client(Handle);

// SAFETY: a session of WinHTTP may be used by several threads at a time.
unsafe impl Send for Client {}
unsafe impl Sync for Client {}

impl Client {
    pub fn new() -> Result<Client> {
        // SAFETY: the texts live through the calls.
        unsafe {
            let session = Handle::new(WinHttpOpen(
                &HSTRING::from(AGENT),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                None,
                None,
                0,
            ))?;
            WinHttpSetTimeouts(session.0, TIMEOUT, TIMEOUT, TIMEOUT, TIMEOUT)?;
            // Never from HTTPS to HTTP.
            WinHttpSetOption(
                Some(session.0),
                WINHTTP_OPTION_REDIRECT_POLICY,
                Some(&WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP.to_ne_bytes()),
            )?;

            Ok(Client(session))
        }
    }

    /// Asks for `url`, or for its bytes from the first number up to the second one, and waits for
    /// the head of the answer. The answer must not outlive the client.
    pub fn ask(&self, url: &str, range: Option<(u64, u64)>) -> Result<Response> {
        let (secure, server, port, path) = split(url).ok_or(ErrorKind::InvalidInput)?;
        let root = if path.starts_with('/') { "" } else { "/" };
        let flags = if secure {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let wanted: Option<Vec<u16>> = range.map(|(from, to)| {
            format!("Range: bytes={from}-{}", to - 1)
                .encode_utf16()
                .collect()
        });

        // SAFETY: every text lives through its call.
        unsafe {
            let connection =
                Handle::new(WinHttpConnect(self.0.0, &HSTRING::from(server), port, 0))?;
            let request = Handle::new(WinHttpOpenRequest(
                connection.0,
                w!("GET"),
                &HSTRING::from(format!("{root}{path}")),
                None,
                None,
                std::ptr::null(),
                flags,
            ))?;
            WinHttpSendRequest(request.0, wanted.as_deref(), None, 0, 0, 0)?;
            WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;

            Ok(Response {
                request,
                _connection: connection,
            })
        }
    }
}

/// An answer of a server, whose body is still to be read.
pub struct Response {
    // Declared first, so that it is closed before what it was made from.
    request: Handle,
    _connection: Handle,
}

impl Response {
    fn number(&self, which: u32) -> Result<u32> {
        let mut value = 0_u32;
        let mut size = size_of::<u32>() as u32;

        // SAFETY: with this flag the answer is a number of 32 bits, which `value` has room for.
        unsafe {
            WinHttpQueryHeaders(
                self.request.0,
                which | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&raw mut value).cast()),
                &mut size,
                std::ptr::null_mut(),
            )?;
        }

        Ok(value)
    }

    fn text(&self, which: u32) -> Option<String> {
        let mut text = [0_u16; 128];
        let mut size = size_of_val(&text) as u32;

        // SAFETY: `text` has room for `size` bytes, and the answer fits or the call fails.
        unsafe {
            WinHttpQueryHeaders(
                self.request.0,
                which,
                PCWSTR::null(),
                Some(text.as_mut_ptr().cast()),
                &mut size,
                std::ptr::null_mut(),
            )
            .ok()?;
        }

        Some(String::from_utf16_lossy(&text[..size as usize / 2]))
    }

    pub fn status(&self) -> Result<u32> {
        self.number(WINHTTP_QUERY_STATUS_CODE)
    }

    /// The length of the body, when the server says it.
    pub fn length(&self) -> Option<u64> {
        self.text(WINHTTP_QUERY_CONTENT_LENGTH)?.parse().ok()
    }

    /// The first byte of this part, the one after its last, and the length of the whole file.
    pub fn part(&self) -> Option<(u64, u64, u64)> {
        part(&self.text(WINHTTP_QUERY_CONTENT_RANGE)?)
    }

    /// Reads the next bytes of the body. None are left when it returns 0.
    pub fn read(&self, bytes: &mut [u8]) -> Result<usize> {
        let mut read = 0;

        // SAFETY: `bytes` has room for as many bytes as are asked for.
        unsafe {
            // Reading alone would wait until all of `bytes` is full.
            WinHttpQueryDataAvailable(self.request.0, &mut read)?;

            if read == 0 {
                return Ok(0);
            }

            WinHttpReadData(
                self.request.0,
                bytes.as_mut_ptr().cast(),
                read.min(bytes.len() as u32),
                &mut read,
            )?;
        }

        Ok(read as usize)
    }
}

/// Reads such as `bytes 0-1023/5000`.
fn part(text: &str) -> Option<(u64, u64, u64)> {
    let (range, size) = text.strip_prefix("bytes ")?.split_once('/')?;
    let (from, last) = range.split_once('-')?;
    let (from, last, size): (u64, u64, u64) =
        (from.parse().ok()?, last.parse().ok()?, size.parse().ok()?);

    (from <= last && last < size).then(|| (from, last + 1, size))
}

/// The file at `url`, of `limit` bytes at most. `progress` gets each new percent that is there. A file
/// that the server does not have is `ErrorKind::NotFound`.
pub fn get(url: &str, limit: usize, mut progress: impl FnMut(u8)) -> Result<Vec<u8>> {
    let client = Client::new()?;
    let response = client.ask(url, None)?;

    match response.status()? {
        200 => {}
        404 => return Err(ErrorKind::NotFound.into()),
        status => return Err(Error::other(format!("status {status}"))),
    }

    // Not every answer says how long it is.
    let total = response.length().map(|total| total as usize);

    if total.is_some_and(|total| total > limit) {
        return Err(ErrorKind::FileTooLarge.into());
    }

    let mut bytes = Vec::with_capacity(total.unwrap_or(0));
    let mut chunk = vec![0; CHUNK];
    let mut told = None;

    loop {
        let read = response.read(&mut chunk)?;

        if read == 0 {
            break;
        }

        bytes.extend_from_slice(&chunk[..read]);

        if bytes.len() > limit {
            return Err(ErrorKind::FileTooLarge.into());
        }

        let percent = total.and_then(|total| (bytes.len() * 100).checked_div(total));

        // Each one makes the window draw, and there are far more chunks than percents.
        if let Some(percent) = percent.filter(|_| percent != told) {
            progress(percent.min(100) as u8);
        }

        told = percent;
    }

    if total.is_some_and(|total| total != bytes.len()) {
        return Err(ErrorKind::UnexpectedEof.into());
    }

    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_falls_into_its_parts() {
        assert_eq!(
            split("https://github.com/a/b.exe"),
            Some((true, "github.com", 443, "/a/b.exe"))
        );
        assert_eq!(
            split("http://127.0.0.1:81/x"),
            Some((false, "127.0.0.1", 81, "/x"))
        );
        assert_eq!(
            split("HTTPS://github.com?a=/#b"),
            Some((true, "github.com", 443, "?a=/"))
        );
        assert_eq!(
            split("http://github.com"),
            Some((false, "github.com", 80, ""))
        );
        assert_eq!(
            split("http://me:word@github.com/@b"),
            Some((false, "github.com", 80, "/@b"))
        );

        for wrong in [
            "ftp://github.com/a",
            "https://",
            "https:///a",
            "http://:80/a",
            "http://a:x/",
            "http://[::1]/",
        ] {
            assert_eq!(split(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_part_says_where_it_starts_and_how_long_the_file_is() {
        assert_eq!(part("bytes 100-1023/5000"), Some((100, 1024, 5000)));
        assert_eq!(part("bytes 0-1023/*"), None);
        assert_eq!(part("bytes 0-1023/1023"), None);
        assert_eq!(part(&format!("bytes 0-{}/5", u64::MAX)), None);
        assert_eq!(part("bytes */5000"), None);
    }
}
