//! Small wrappers of Windows objects that more than one thread needs.

use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateEventW, CreateWaitableTimerExW, INFINITE,
    SetEvent, SetWaitableTimer, TIMER_ALL_ACCESS, WaitForMultipleObjects, WaitForSingleObject,
};
use windows::core::Result;

/// Units of the time used everywhere here: 100 ns, the unit of the audio clock.
pub const SECOND: f64 = 10_000_000.0;

/// Converts a performance counter value to 100 ns units.
pub fn from_counter(ticks: i64) -> i64 {
    let mut frequency = 0;
    // SAFETY: `frequency` is writable. The call cannot fail on a supported Windows.
    unsafe { QueryPerformanceFrequency(&mut frequency).ok() };

    (i128::from(ticks) * 10_000_000 / i128::from(frequency)) as i64
}

pub fn now() -> i64 {
    let mut ticks = 0;
    // SAFETY: `ticks` is writable. The call cannot fail on a supported Windows.
    unsafe { QueryPerformanceCounter(&mut ticks).ok() };

    from_counter(ticks)
}

/// An event that resets itself when one wait sees it.
pub struct Event(HANDLE);

impl Event {
    pub fn new() -> Result<Self> {
        // SAFETY: no security attributes and no name.
        unsafe { CreateEventW(None, false, false, None).map(Event) }
    }

    pub fn handle(&self) -> HANDLE {
        self.0
    }

    pub fn set(&self) {
        // SAFETY: the handle is open while `self` lives.
        unsafe { SetEvent(self.0).ok() };
    }

    pub fn wait(&self, limit: Duration) {
        // SAFETY: the handle is open while `self` lives.
        unsafe { WaitForSingleObject(self.0, limit.as_millis() as u32) };
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: the handle is owned here and closed once.
        unsafe { CloseHandle(self.0).ok() };
    }
}

// SAFETY: event handles may be used from any thread.
unsafe impl Send for Event {}
// SAFETY: as above.
unsafe impl Sync for Event {}

/// A wait that ends on an event or after a time, more exact than the 15 ms of ordinary timeouts.
pub struct Timer(HANDLE);

// SAFETY: timer handles may be used from any thread.
unsafe impl Send for Timer {}

impl Timer {
    pub fn new() -> Result<Self> {
        // SAFETY: no security attributes and no name.
        unsafe {
            CreateWaitableTimerExW(
                None,
                None,
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
            .map(Timer)
        }
    }

    pub fn wait(&self, event: &Event, limit: Option<Duration>) {
        let Some(limit) = limit else {
            // SAFETY: the event handle is open while `event` lives.
            unsafe { WaitForSingleObject(event.handle(), INFINITE) };
            return;
        };
        // Negative means from now, in 100 ns units.
        let due = -((limit.as_nanos() / 100) as i64).max(1);

        // SAFETY: both handles are open, and `due` outlives the call.
        unsafe {
            if SetWaitableTimer(self.0, &due, 0, None, None, false).is_ok() {
                WaitForMultipleObjects(&[event.handle(), self.0], false, INFINITE);
            }
        }
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        // SAFETY: the handle is owned here and closed once.
        unsafe { CloseHandle(self.0).ok() };
    }
}
