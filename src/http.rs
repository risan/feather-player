//! Downloads a file with WinHTTP, which is part of Windows and knows its proxy and certificates.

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
const CHUNK: usize = 64 * 1024;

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
fn split(url: &str) -> Option<(bool, &str, u16, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let secure = match scheme {
        "https" => true,
        "http" => false,
        _ => return None,
    };
    let (server, _) = rest.split_once('/')?;
    let path = &rest[server.len()..];

    match server.split_once(':') {
        Some((name, port)) => Some((secure, name, port.parse().ok()?, path)),
        None => Some((secure, server, if secure { 443 } else { 80 }, path)),
    }
}

fn header(request: &Handle, which: u32) -> Result<u32> {
    let mut value = 0_u32;
    let mut size = size_of::<u32>() as u32;

    // SAFETY: with this flag the answer is a number of 32 bits, which `value` has room for.
    unsafe {
        WinHttpQueryHeaders(
            request.0,
            which | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut value).cast()),
            &mut size,
            std::ptr::null_mut(),
        )?;
    }

    Ok(value)
}

/// The file at `url`, of `limit` bytes at most. `progress` gets each new percent that is there. A file
/// that the server does not have is `ErrorKind::NotFound`.
pub fn get(url: &str, limit: usize, mut progress: impl FnMut(u8)) -> Result<Vec<u8>> {
    let (secure, server, port, path) = split(url).ok_or(ErrorKind::InvalidInput)?;
    let flags = if secure {
        WINHTTP_FLAG_SECURE
    } else {
        WINHTTP_OPEN_REQUEST_FLAGS(0)
    };

    // SAFETY: every text lives through its call, and each handle is closed after those made from
    // it, because locals are dropped in reverse order.
    let (_session, _connection, request) = unsafe {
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
        let connection = Handle::new(WinHttpConnect(session.0, &HSTRING::from(server), port, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            &HSTRING::from(path),
            None,
            None,
            std::ptr::null(),
            flags,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;

        (session, connection, request)
    };

    match header(&request, WINHTTP_QUERY_STATUS_CODE)? {
        200 => {}
        404 => return Err(ErrorKind::NotFound.into()),
        status => return Err(Error::other(format!("status {status}"))),
    }

    // Not every answer says how long it is.
    let total = header(&request, WINHTTP_QUERY_CONTENT_LENGTH).ok();

    if total.is_some_and(|total| total as usize > limit) {
        return Err(ErrorKind::FileTooLarge.into());
    }

    let mut bytes = Vec::with_capacity(total.unwrap_or(0) as usize);
    let mut chunk = vec![0; CHUNK];
    let mut told = None;

    loop {
        let mut read = 0;
        // SAFETY: `chunk` has room for as many bytes as are asked for.
        unsafe {
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast(),
                CHUNK as u32,
                &mut read,
            )?;
        }

        if read == 0 {
            break;
        }

        bytes.extend_from_slice(&chunk[..read as usize]);

        if bytes.len() > limit {
            return Err(ErrorKind::FileTooLarge.into());
        }

        let percent = total.and_then(|total| (bytes.len() * 100).checked_div(total as usize));

        // Each one makes the window draw, and there are far more chunks than percents.
        if let Some(percent) = percent.filter(|_| percent != told) {
            progress(percent.min(100) as u8);
        }

        told = percent;
    }

    if total.is_some_and(|total| total as usize != bytes.len()) {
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
        assert_eq!(split("ftp://github.com/a"), None);
        assert_eq!(split("https://github.com"), None);
    }
}
