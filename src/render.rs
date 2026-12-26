//! The thread that owns the swap chain. It shows each picture when the sound reaches it, so that
//! moving or resizing the window does not stop the picture.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Power::{
    ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, EXECUTION_STATE,
    SetThreadExecutionState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    MsgWaitForMultipleObjects, PM_NOREMOVE, PM_QS_SENDMESSAGE, PeekMessageW, PostMessageW,
    QS_SENDMESSAGE,
};
use windows::core::{Interface, Result, w};

use crate::media::Picture;
use crate::player::{Clock, Shared, Shown, State};
use crate::sys::{self, Event, SECOND, Timer};
use crate::video::{Blitter, Gpu};

/// The message that tells the window the graphics device is gone.
pub const DEVICE_LOST: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP;

#[derive(Clone)]
struct Playing {
    shared: Arc<Shared>,
    name: String,
}

struct Control {
    size: (u32, u32),
    dpi: f32,
    playing: Option<Playing>,
    /// Counts changes of `playing`.
    generation: u64,
    redraw: bool,
}

struct Link {
    control: Mutex<Control>,
    wake: Arc<Event>,
    quit: AtomicBool,
}

impl Link {
    fn control(&self) -> MutexGuard<'_, Control> {
        self.control.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct Target {
    window: HWND,
    gpu: Gpu,
}

// SAFETY: a window handle is only a number, and the D3D11 device is free threaded with multithread
// protection on. The immediate context moves to the render thread, which is its only direct user.
unsafe impl Send for Target {}

pub struct Renderer {
    link: Arc<Link>,
    thread: Option<JoinHandle<()>>,
}

impl Renderer {
    pub fn start(window: HWND, gpu: Gpu, size: (u32, u32), dpi: f32) -> Result<Renderer> {
        let link = Arc::new(Link {
            control: Mutex::new(Control {
                size,
                dpi,
                playing: None,
                generation: 0,
                redraw: true,
            }),
            wake: Arc::new(Event::new()?),
            quit: AtomicBool::new(false),
        });
        let timer = Timer::new()?;
        let thread_link = link.clone();
        let target = Target { window, gpu };
        let thread = std::thread::spawn(move || {
            let target = target;

            if run(&thread_link, &target, &timer).is_err()
                && !thread_link.quit.load(Ordering::Relaxed)
            {
                // SAFETY: posting to a window that is gone only fails.
                unsafe {
                    PostMessageW(Some(target.window), DEVICE_LOST, WPARAM(0), LPARAM(0)).ok()
                };
            }
        });

        Ok(Renderer {
            link,
            thread: Some(thread),
        })
    }

    pub fn wake(&self) -> Arc<Event> {
        self.link.wake.clone()
    }

    pub fn play(&self, shared: Arc<Shared>, name: String) {
        let mut control = self.link.control();
        control.playing = Some(Playing { shared, name });
        control.generation += 1;
        drop(control);
        self.link.wake.set();
    }

    pub fn resize(&self, size: (u32, u32), dpi: f32) {
        let mut control = self.link.control();
        control.size = size;
        control.dpi = dpi;
        drop(control);
        self.link.wake.set();
    }

    pub fn redraw(&self) {
        self.link.control().redraw = true;
        self.link.wake.set();
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        self.link.quit.store(true, Ordering::Relaxed);
        self.link.wake.set();

        let Some(thread) = self.thread.take() else {
            return;
        };

        // DXGI may send messages to the window while the render thread is in it, so this thread must
        // keep answering them while it waits.
        let handle = HANDLE(std::os::windows::io::AsRawHandle::as_raw_handle(&thread));

        while !thread.is_finished() {
            let mut message = Default::default();
            // SAFETY: the thread handle is open while `thread` lives, and `message` is writable.
            unsafe {
                MsgWaitForMultipleObjects(Some(&[handle]), false, 100, QS_SENDMESSAGE);
                let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE);
            }
        }

        thread.join().ok();
    }
}

/// The text drawn over the picture, or instead of one.
#[derive(Default, PartialEq)]
struct Words {
    title: String,
    line: String,
    message: String,
}

fn clock_text(seconds: f64) -> String {
    let seconds = seconds.max(0.0) as u64;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);

    if hours > 0 {
        return format!("{hours}:{minutes:02}:{seconds:02}");
    }

    format!("{minutes:02}:{seconds:02}")
}

fn words(state: &State, name: &str) -> Words {
    // The name must not flash over a video that is still opening.
    if state.info.is_none() && !state.failed {
        return Words::default();
    }

    let mut words = Words {
        message: state.message.clone().unwrap_or_default(),
        ..Words::default()
    };

    // A video shows only what is wrong with it. Its controls are still to come.
    if state.info.is_some_and(|info| info.has_video) {
        return words;
    }

    words.title = name.to_string();
    let Some(info) = state.info else {
        return words;
    };
    let length = info.duration.map_or("--:--".into(), clock_text);
    words.line = format!("{} / {length}", clock_text(state.position()));

    if state.paused {
        words.line += "   Paused";
    }

    if state.muted {
        words.line += "   Muted";
    } else if state.volume < 0.995 {
        words.line += &format!("   Volume {:.0}%", state.volume * 100.0);
    }

    words
}

/// Direct2D, created only when there is text to show.
struct Text {
    context: ID2D1DeviceContext,
    brush: ID2D1SolidColorBrush,
    format: IDWriteTextFormat,
    target: Option<ID2D1Bitmap1>,
}

impl Text {
    fn new(gpu: &Gpu) -> Result<Text> {
        // SAFETY: plain creation calls with valid arguments. The objects keep their parents alive.
        unsafe {
            let factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let device = factory.CreateDevice(&gpu.device.cast::<IDXGIDevice>()?)?;
            let context = device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let white = D2D1_COLOR_F {
                r: 0.92,
                g: 0.92,
                b: 0.92,
                a: 1.0,
            };
            let brush = context.CreateSolidColorBrush(&white, None)?;
            let fonts: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let format = fonts.CreateTextFormat(
                w!("Segoe UI"),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                15.0,
                w!("en-us"),
            )?;
            format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;

            Ok(Text {
                context,
                brush,
                format,
                target: None,
            })
        }
    }

    fn draw(
        &mut self,
        words: &Words,
        back_buffer: &ID3D11Texture2D,
        size: (u32, u32),
        dpi: f32,
        clear: bool,
    ) -> Result<()> {
        // SAFETY: the bitmap wraps the back buffer until `release_target`, and every draw happens
        // between BeginDraw and EndDraw.
        unsafe {
            if self.target.is_none() {
                let properties = D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_IGNORE,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    ..Default::default()
                };
                let surface: IDXGISurface = back_buffer.cast()?;
                self.target = Some(
                    self.context
                        .CreateBitmapFromDxgiSurface(&surface, Some(&properties))?,
                );
            }

            self.context.SetTarget(self.target.as_ref().unwrap());
            self.context.SetDpi(dpi, dpi);
            self.context.BeginDraw();

            if clear {
                self.context.Clear(Some(&D2D1_COLOR_F {
                    a: 1.0,
                    ..Default::default()
                }));
            }

            let width = size.0 as f32 * 96.0 / dpi;
            let height = size.1 as f32 * 96.0 / dpi;
            let lines = [
                (&words.title, height / 2.0 - 24.0),
                (&words.line, height / 2.0 + 4.0),
                (&words.message, height - 40.0),
            ];

            for (line, top) in lines {
                if line.is_empty() {
                    continue;
                }

                let units: Vec<u16> = line.encode_utf16().collect();
                let area = D2D_RECT_F {
                    left: 12.0,
                    top,
                    right: (width - 12.0).max(13.0),
                    bottom: top + 24.0,
                };
                self.context.DrawText(
                    &units,
                    &self.format,
                    &area,
                    &self.brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            let result = self.context.EndDraw(None, None);
            self.context.SetTarget(None);

            result
        }
    }
}

struct Screen<'a> {
    gpu: &'a Gpu,
    chain: IDXGISwapChain1,
    size: (u32, u32),
    blitter: Option<Blitter>,
    text: Option<Text>,
}

impl<'a> Screen<'a> {
    fn new(gpu: &'a Gpu, window: HWND, size: (u32, u32)) -> Result<Screen<'a>> {
        let description = DXGI_SWAP_CHAIN_DESC1 {
            Width: size.0,
            Height: size.1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            ..Default::default()
        };

        // SAFETY: the window belongs to this process and outlives the render thread.
        unsafe {
            let device: IDXGIDevice1 = gpu.device.cast()?;
            device.SetMaximumFrameLatency(1)?;
            let factory: IDXGIFactory2 = device.GetAdapter()?.GetParent()?;
            let chain =
                factory.CreateSwapChainForHwnd(&gpu.device, window, &description, None, None)?;
            // Full screen is a borderless window, so DXGI must not switch display modes.
            factory.MakeWindowAssociation(window, DXGI_MWA_NO_ALT_ENTER)?;

            Ok(Screen {
                gpu,
                chain,
                size,
                blitter: None,
                text: None,
            })
        }
    }

    fn resize(&mut self, size: (u32, u32)) -> Result<()> {
        if let Some(blitter) = &mut self.blitter {
            blitter.release_target();
        }

        if let Some(text) = &mut self.text {
            text.target = None;
        }

        // SAFETY: every reference to the back buffers was dropped above, and Flush ends the deferred
        // ones.
        unsafe {
            self.gpu.context.ClearState();
            self.gpu.context.Flush();
            self.chain.ResizeBuffers(
                0,
                size.0,
                size.1,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG(0),
            )?;
        }

        self.size = size;

        Ok(())
    }

    fn present(&mut self, picture: Option<&Picture>, words: &Words, dpi: f32) -> Result<()> {
        // SAFETY: buffer 0 of a flip swap chain is the one to draw into.
        let back_buffer: ID3D11Texture2D = unsafe { self.chain.GetBuffer(0)? };
        let mut drawn = false;

        if let Some(picture) = picture {
            if self.blitter.is_none() {
                self.blitter = Some(Blitter::new(self.gpu)?);
            }

            let blitter = self.blitter.as_mut().unwrap();
            blitter.draw(&self.gpu.context, picture, &back_buffer, self.size)?;
            drawn = true;
        }

        if *words != Words::default() {
            if self.text.is_none() {
                self.text = Some(Text::new(self.gpu)?);
            }

            let text = self.text.as_mut().unwrap();
            text.draw(words, &back_buffer, self.size, dpi, !drawn)?;
        } else if !drawn {
            // SAFETY: the view is made for this buffer and released at the end of this block.
            unsafe {
                let mut view = None;
                self.gpu
                    .device
                    .CreateRenderTargetView(&back_buffer, None, Some(&mut view))?;
                self.gpu
                    .context
                    .ClearRenderTargetView(view.as_ref().unwrap(), &[0.0, 0.0, 0.0, 1.0]);
            }
        }

        // SAFETY: the swap chain is live.
        unsafe { self.chain.Present(1, DXGI_PRESENT(0)).ok() }
    }
}

/// A presented picture that the display has not reported yet.
struct Sent {
    count: u32,
    at: i64,
    picture: f64,
    duration: f64,
    /// For the first picture after a seek or after opening: the target.
    first: Option<f64>,
}

/// A presented picture with the moment that it reached the screen.
struct Reached {
    sent: Sent,
    at: i64,
    /// Whether `at` is the display's own report, not an estimate.
    from_display: bool,
}

/// Writes down where the sound was when each picture reached the screen. A picture that was shown
/// before the sound started to move waits until it does.
fn record(state: &mut State, reached: &mut Vec<Reached>, clock: Option<Clock>) {
    let Some(clock) = clock else {
        return;
    };

    if let Some(record) = &mut state.shown {
        record.extend(reached.iter().map(|reached| Shown {
            at: reached.at,
            picture: reached.sent.picture,
            duration: reached.sent.duration,
            first: reached.sent.first,
            sound: clock.at(reached.at),
            speed: clock.speed,
            from_display: reached.from_display,
            on_screen: reached.from_display,
        }));
    }

    reached.clear();
}

/// Finds when pictures really reached the screen, which is later than the present call.
#[derive(Default)]
struct Display {
    sent: Vec<Sent>,
    /// Time from a present call to the screen, on average.
    delay: f64,
    /// The last report: refresh number and its time.
    refresh: Option<(u32, i64)>,
    period: f64,
}

impl Display {
    fn lead(&self) -> f64 {
        self.delay
    }

    /// Returns what reached the screen since the last call. A display that does not report is given
    /// up on after a second, and the present call plus the usual delay stands in.
    fn shown(&mut self, chain: &IDXGISwapChain1) -> Vec<Reached> {
        let mut shown = Vec::new();
        let mut statistics = DXGI_FRAME_STATISTICS::default();

        // SAFETY: `statistics` is writable. The call fails while the display has nothing to report.
        if unsafe { chain.GetFrameStatistics(&mut statistics) }.is_ok()
            && statistics.SyncQPCTime > 0
        {
            let at = sys::from_counter(statistics.SyncQPCTime);

            if let Some((count, before)) = self.refresh
                && statistics.SyncRefreshCount > count
            {
                self.period = (at - before) as f64 / f64::from(statistics.SyncRefreshCount - count);
            }

            self.refresh = Some((statistics.SyncRefreshCount, at));

            if let Some(index) = self
                .sent
                .iter()
                .position(|sent| sent.count == statistics.PresentCount)
            {
                let sent = self.sent.remove(index);
                let earlier = statistics
                    .SyncRefreshCount
                    .saturating_sub(statistics.PresentRefreshCount);
                let displayed = at - (f64::from(earlier) * self.period) as i64;
                let delay = ((displayed - sent.at) as f64 / SECOND).clamp(0.0, 0.05);
                self.delay += (delay - self.delay) / 8.0;
                shown.push(Reached {
                    sent,
                    at: displayed,
                    from_display: true,
                });
            }
        }

        let now = sys::now();
        let delay = (self.delay * SECOND) as i64;

        while let Some(index) = self
            .sent
            .iter()
            .position(|sent| now - sent.at >= SECOND as i64)
        {
            let sent = self.sent.remove(index);
            shown.push(Reached {
                at: sent.at + delay,
                sent,
                from_display: false,
            });
        }

        shown
    }
}

/// What is known of a picture before it is presented.
fn sent((picture, first): (&Picture, Option<f64>)) -> Sent {
    Sent {
        count: 0,
        at: 0,
        picture: picture.time(),
        duration: picture.duration(),
        first,
    }
}

fn run(link: &Link, target: &Target, timer: &Timer) -> Result<()> {
    let (mut size, mut dpi) = {
        let control = link.control();
        (control.size, control.dpi)
    };
    let mut screen = Screen::new(&target.gpu, target.window, size)?;
    let mut display = Display {
        delay: 0.008,
        ..Display::default()
    };
    let mut playing: Option<Playing> = None;
    let mut generation = 0;
    let mut current: Option<Picture> = None;
    let mut serial = 0;
    // The first picture after a seek is shown at once, also while paused.
    let mut waiting_for_first = true;
    // The latest running clock of this position, and the pictures that wait for one.
    let mut ran: Option<Clock> = None;
    let mut reached: Vec<Reached> = Vec::new();
    let mut drawn = Words::default();
    let mut awake = EXECUTION_STATE(0);

    while !link.quit.load(Ordering::Relaxed) {
        let mut dirty = false;

        {
            let mut control = link.control();

            if control.generation != generation {
                generation = control.generation;
                playing = control.playing.clone();
                current = None;
                waiting_for_first = true;
                serial = 0;
                display.sent.clear();
                ran = None;
                reached.clear();
                dirty = true;
            }

            dirty |= std::mem::take(&mut control.redraw) || control.dpi != dpi;
            dpi = control.dpi;

            if control.size != size && control.size.0 > 0 && control.size.1 > 0 {
                size = control.size;
                drop(control);
                screen.resize(size)?;
                dirty = true;
            }
        }

        let mut limit = None;
        let mut new_picture = None;
        let mut words_now = Words::default();
        let mut keep_awake = EXECUTION_STATE(0);

        if let Some(playing) = &playing {
            reached.extend(display.shown(&screen.chain));
            let mut state = playing.shared.state();

            if state.serial != serial {
                // What was shown before the seek belongs to the clock of before.
                record(&mut state, &mut reached, ran.take());
                serial = state.serial;
                waiting_for_first = true;
                reached.clear();
                display.sent.clear();
            }

            // The sound waits for this.
            if reached.iter().any(|reached| reached.sent.first.is_some()) {
                state.picture_visible = true;
                playing.shared.audio_wake.set();
            }

            let clock = state.clock;

            if clock.running {
                ran = Some(clock);
            }

            record(&mut state, &mut reached, ran);
            let now = clock.at(sys::now());
            let due = now + display.lead();

            if waiting_for_first && !state.pictures.is_empty() {
                current = state.pictures.pop_front();
                new_picture = current
                    .as_ref()
                    .map(|first| (first, Some(state.target)))
                    .map(sent);
                waiting_for_first = false;
                dirty = true;
            } else if clock.running {
                while state.pictures.len() >= 2 && state.pictures[1].time() <= due {
                    state.pictures.pop_front();
                    state.dropped += 1;
                }

                if state
                    .pictures
                    .front()
                    .is_some_and(|next| next.time() <= due)
                {
                    current = state.pictures.pop_front();
                    new_picture = current.as_ref().map(|next| (next, None)).map(sent);
                    dirty = true;
                }
            }

            words_now = words(&state, &playing.name);
            let has_video = state.info.is_some_and(|info| info.has_video);

            if !state.paused && !state.ended && !state.failed {
                keep_awake = if has_video {
                    ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
                } else {
                    ES_SYSTEM_REQUIRED
                };
                let next = state.pictures.front().filter(|_| clock.running);
                let seconds = match next {
                    Some(next) => (next.time() - due).clamp(0.0005, 0.1),
                    // The position text changes once a second.
                    None if clock.running && !has_video => 0.2,
                    None => 0.01,
                };
                limit = Some(Duration::from_secs_f64(seconds));
            }

            drop(state);
            playing.shared.decode_wake.set();
        }

        if keep_awake != awake {
            awake = keep_awake;
            // SAFETY: sets a flag of this thread.
            unsafe { SetThreadExecutionState(ES_CONTINUOUS | keep_awake) };
        }

        if dirty || words_now != drawn {
            if let Err(error) = screen.present(current.as_ref(), &words_now, dpi) {
                // SAFETY: the device is live. It only reports whether the driver dropped it.
                unsafe { target.gpu.device.GetDeviceRemovedReason()? };

                // The device is fine, so it is this picture that it cannot draw. Sound goes on.
                let Some(playing) = playing.as_ref().filter(|_| current.take().is_some()) else {
                    return Err(error);
                };
                playing.shared.state().message = Some("The picture cannot be shown".into());
                continue;
            }

            drawn = words_now;

            if let Some(mut picture) = new_picture {
                picture.at = sys::now();
                // SAFETY: the swap chain is live.
                picture.count = unsafe { screen.chain.GetLastPresentCount()? };
                display.sent.push(picture);
            }

            if let Some(playing) = playing.as_ref().filter(|_| !drawn.message.is_empty()) {
                playing.shared.state().presented = Some(drawn.message.clone());
            }
        }

        timer.wait(&link.wake, limit);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first picture after a seek is shown before the sound moves. It must still be written down.
    #[test]
    fn a_picture_waits_for_a_running_clock_to_be_written_down() {
        let mut state = State::for_tests();
        let mut reached = vec![Reached {
            sent: Sent {
                count: 1,
                at: 0,
                picture: 9.97,
                duration: 0.033,
                first: Some(10.0),
            },
            at: 20_000_000,
            from_display: true,
        }];

        record(&mut state, &mut reached, None);
        assert_eq!((reached.len(), state.shown.as_ref().unwrap().len()), (1, 0));

        let clock = Clock {
            time: 10.5,
            at: 25_000_000,
            running: true,
            speed: 1.0,
        };
        record(&mut state, &mut reached, Some(clock));

        let shown = state.shown.unwrap();
        assert!(reached.is_empty());
        assert_eq!((shown[0].first, shown[0].sound), (Some(10.0), 10.0));
    }
}
