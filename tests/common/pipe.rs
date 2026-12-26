//! A named pipe of this PC that stands for a file that is slow, hangs or cannot seek.

use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{PIPE_ACCESS_OUTBOUND, WriteFile};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES,
};
use windows::core::PCWSTR;

struct Instance(HANDLE);

// SAFETY: a pipe handle may be used from any thread.
unsafe impl Send for Instance {}

pub struct Pipe {
    pub path: PathBuf,
    readers: Arc<AtomicUsize>,
    release: Arc<AtomicBool>,
}

#[derive(Clone, Copy)]
pub struct Flow {
    /// Bytes written at a time, and the pause after each.
    pub chunk: usize,
    pub pause: Duration,
    /// Keeps the reader waiting after the last byte, instead of ending the file.
    pub hang: bool,
}

pub const AT_ONCE: Flow = Flow {
    chunk: 1 << 16,
    pause: Duration::ZERO,
    hang: false,
};

fn instance(name: &[u16]) -> Instance {
    // SAFETY: `name` is NUL terminated and outlives the call.
    let handle = unsafe {
        CreateNamedPipeW(
            PCWSTR(name.as_ptr()),
            PIPE_ACCESS_OUTBOUND,
            PIPE_TYPE_BYTE,
            PIPE_UNLIMITED_INSTANCES,
            1 << 16,
            0,
            0,
            None,
        )
    };
    assert!(!handle.is_invalid(), "no pipe");

    Instance(handle)
}

impl Pipe {
    /// Every reader that opens `path` gets `data` from its start. `ending` ends the name, so that it
    /// can look like a file of some kind.
    pub fn serve(data: Vec<u8>, flow: Flow, ending: &str) -> Pipe {
        static NUMBER: AtomicUsize = AtomicUsize::new(0);

        let path = PathBuf::from(format!(
            r"\\.\pipe\feather-test-{}-{}{ending}",
            std::process::id(),
            NUMBER.fetch_add(1, Ordering::Relaxed)
        ));
        let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let readers = Arc::new(AtomicUsize::new(0));
        let release = Arc::new(AtomicBool::new(false));
        let data = Arc::new(data);
        let (count, stop) = (readers.clone(), release.clone());
        // Made here, so that the pipe exists when this returns.
        let mut waiting = instance(&name);

        // It waits for the next reader until the test program ends.
        std::thread::spawn(move || {
            loop {
                // SAFETY: the handle is open. It fails when the reader came before the call, which
                // is fine.
                let _ = unsafe { ConnectNamedPipe(waiting.0, None) };
                count.fetch_add(1, Ordering::SeqCst);
                let reader = std::mem::replace(&mut waiting, instance(&name));
                let (data, stop) = (data.clone(), stop.clone());

                std::thread::spawn(move || {
                    let reader = reader;

                    for part in data.chunks(flow.chunk) {
                        let mut written = 0;

                        // SAFETY: the handle is open, and `written` is writable.
                        let result =
                            unsafe { WriteFile(reader.0, Some(part), Some(&mut written), None) };

                        if result.is_err() || stop.load(Ordering::SeqCst) {
                            break;
                        }

                        std::thread::sleep(flow.pause);
                    }

                    while flow.hang && !stop.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(10));
                    }

                    // SAFETY: the handle is owned here. The reader still gets what was written.
                    unsafe { CloseHandle(reader.0).ok() };
                });
            }
        });

        Pipe {
            path,
            readers,
            release,
        }
    }

    /// How often the pipe was opened.
    pub fn readers(&self) -> usize {
        self.readers.load(Ordering::SeqCst)
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        self.release.store(true, Ordering::SeqCst);
    }
}
