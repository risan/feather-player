//! The thread that owns the swap chain. It shows each picture when the sound reaches it, so that
//! moving or resizing the window does not stop the picture. It also draws the window's controls.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Power::{
    ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, EXECUTION_STATE,
    SetThreadExecutionState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    MsgWaitForMultipleObjects, PM_NOREMOVE, PM_QS_SENDMESSAGE, PeekMessageW, PostMessageW,
    QS_SENDMESSAGE, WM_APP,
};
use windows::core::{Interface, Result};

use crate::layout::{self, Kind, Layout, Rect, Shape};
use crate::media::Picture;
use crate::paint::{Painter, Playback, Report, View};
use crate::player::{Clock, Shared, Shown, State};
use crate::subtitle::Text;
use crate::sys::{self, Event, SECOND, Timer};
use crate::video::{Blitter, Gpu};

/// The message that tells the window the graphics device is gone.
pub const DEVICE_LOST: u32 = WM_APP;
/// The message that tells the window that the file became known, ended or failed.
pub const STATE_CHANGED: u32 = WM_APP + 1;
/// How long the controls of a video take to fade, in seconds.
const FADE: f32 = 0.15;
/// A picture that is due this soon takes a change of the controls with it, so that drawing them
/// never makes it wait.
const SOON: f64 = 0.05;

/// What the latest present put on the screen. `scripts/drive.ps1` asks for it, so that it checks
/// what is there and not what was asked for.
#[derive(Clone, Default)]
pub struct Drawn {
    /// The file that it belongs to, as `Control::generation` counts them.
    generation: u64,
    /// The seek that the picture follows, as `State::serial` counts them.
    pub serial: u64,
    /// The time of the picture, once that seek's own picture is there.
    pub picture: Option<f64>,
    /// How solid the controls of a video are, from 0 to 1.
    pub controls: f32,
    /// How far the list is scrolled.
    pub scroll: f32,
    pub report: Report,
}

struct Control {
    size: (u32, u32),
    dpi: f32,
    playing: Option<Arc<Shared>>,
    /// Counts changes of `playing`.
    generation: u64,
    view: View,
    /// Counts changes of `view`.
    version: u64,
    redraw: bool,
    drawn: Drawn,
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
                view: View::default(),
                version: 0,
                redraw: true,
                drawn: Drawn::default(),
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
                post(target.window, DEVICE_LOST);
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

    pub fn play(&self, shared: Option<Arc<Shared>>) {
        let mut control = self.link.control();
        control.playing = shared;
        control.generation += 1;
        drop(control);
        self.link.wake.set();
    }

    pub fn show(&self, view: View) {
        let mut control = self.link.control();
        control.view = view;
        control.version += 1;
        drop(control);
        self.link.wake.set();
    }

    /// What is on the screen of the file that plays now.
    pub fn drawn(&self) -> Option<Drawn> {
        let control = self.link.control();

        (control.drawn.generation == control.generation).then(|| control.drawn.clone())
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

fn post(window: HWND, message: u32) {
    // SAFETY: posting to a window that is gone only fails.
    unsafe { PostMessageW(Some(window), message, WPARAM(0), LPARAM(0)).ok() };
}

/// What kind of window a file needs, as far as it is known.
pub fn kind(state: &State) -> Kind {
    match state.info {
        _ if state.failed => Kind::Music,
        None => Kind::Opening,
        Some(info) if info.has_video => Kind::Video,
        Some(_) => Kind::Music,
    }
}

/// Whether there is something to choose: a video can always turn subtitles on or off.
pub fn has_tracks(state: &State) -> bool {
    !state.failed && (state.info.is_some_and(|info| info.has_video) || state.sounds.list.len() > 1)
}

fn playback(state: &State) -> Playback {
    Playback {
        kind: kind(state),
        duration: state.info.and_then(|info| info.duration),
        position: state.position(),
        stopped: state.paused || state.ended || state.failed,
        failed: state.failed,
        message: state.message.clone().unwrap_or_default(),
        tags: state.tags.clone(),
        cover: state.cover.clone(),
        said: state.said(),
        tracks: has_tracks(state),
    }
}

/// Moves the controls of a video towards shown or hidden. `elapsed` is in seconds.
fn fade(alpha: f32, shown: bool, animate: bool, elapsed: f32) -> f32 {
    let target = if shown { 1.0 } else { 0.0 };

    if !animate {
        return target;
    }

    // After a long rest, the first step is that of one refresh.
    let step = elapsed.min(1.0 / 60.0) / FADE;

    match shown {
        true => (alpha + step).min(1.0),
        false => (alpha - step).max(0.0),
    }
}

/// What of the player's state shows in the controls, to draw them again when it changes.
#[derive(Default, PartialEq)]
struct Appearance {
    kind: Kind,
    /// Fifths of a second.
    position: i64,
    duration: Option<f64>,
    stopped: bool,
    message: String,
    said: Vec<Arc<Text>>,
    tracks: bool,
}

impl Appearance {
    fn new(playback: &Playback, controls: bool) -> Appearance {
        Appearance {
            kind: playback.kind,
            position: if controls {
                (playback.position * 5.0) as i64
            } else {
                0
            },
            duration: playback.duration,
            stopped: controls && playback.stopped,
            message: playback.message.clone(),
            said: playback.said.clone(),
            tracks: playback.tracks,
        }
    }
}

/// What is drawn besides the picture.
struct Scene<'a> {
    view: &'a View,
    playback: &'a Playback,
    layout: &'a Layout,
    /// How solid the controls of a video are.
    controls: f32,
}

impl Scene<'_> {
    /// A video without controls, message, subtitles or list is only its picture.
    fn is_empty(&self) -> bool {
        matches!(self.playback.kind, Kind::Video | Kind::Opening)
            && self.controls <= 0.0
            && self.playback.message.is_empty()
            && self.playback.said.is_empty()
            && self.view.label.is_none()
            && self.layout.list.is_none()
    }
}

struct Screen<'a> {
    gpu: &'a Gpu,
    chain: IDXGISwapChain1,
    size: (u32, u32),
    blitter: Option<Blitter>,
    painter: Option<Painter>,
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
                painter: None,
            })
        }
    }

    fn resize(&mut self, size: (u32, u32)) -> Result<()> {
        if let Some(blitter) = &mut self.blitter {
            blitter.release_target();
        }

        if let Some(painter) = &mut self.painter {
            painter.release_target();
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

    /// Returns what was drawn over the picture.
    fn present(&mut self, picture: Option<&Picture>, scene: &Scene, dpi: f32) -> Result<Report> {
        // Music needs none of what draws video, which holds surfaces of the graphics card.
        if picture.is_none() && scene.playback.kind == Kind::Music && self.blitter.take().is_some()
        {
            // SAFETY: the context is live. The two calls end what still refers to the surfaces.
            unsafe {
                self.gpu.context.ClearState();
                self.gpu.context.Flush();
            }

            // What the driver set aside for decoding and converting goes too.
            if let Ok(device) = self.gpu.device.cast::<IDXGIDevice3>() {
                // SAFETY: the device is live, and its context was just cleared.
                unsafe { device.Trim() };
            }
        }

        // SAFETY: buffer 0 of a flip swap chain is the one to draw into.
        let back_buffer: ID3D11Texture2D = unsafe { self.chain.GetBuffer(0)? };
        let mut drawn = None;

        if let Some(picture) = picture {
            if self.blitter.is_none() {
                self.blitter = Some(Blitter::new(self.gpu)?);
            }

            let blitter = self.blitter.as_mut().unwrap();
            let pixels = |value: f32| (value * dpi / 96.0).round() as i32;
            let stage = scene.layout.stage;
            let area = RECT {
                left: pixels(stage.left),
                top: pixels(stage.top),
                right: pixels(stage.right).min(self.size.0 as i32),
                bottom: pixels(stage.bottom).min(self.size.1 as i32),
            };
            let at = blitter.draw(&self.gpu.context, picture, &back_buffer, self.size, area)?;
            let dips = |value: i32| value as f32 * 96.0 / dpi;
            drawn = Some(Rect::new(
                dips(at.left),
                dips(at.top),
                dips(at.right - at.left),
                dips(at.bottom - at.top),
            ));
        }

        let mut report = Report::default();

        if !scene.is_empty() {
            if self.painter.is_none() {
                self.painter = Some(Painter::new(self.gpu)?);
            }

            let painter = self.painter.as_mut().unwrap();
            report = painter.draw(
                &back_buffer,
                dpi,
                scene.view,
                scene.playback,
                scene.layout,
                scene.controls,
                drawn,
            )?;
        } else if drawn.is_none() {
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
        unsafe { self.chain.Present(1, DXGI_PRESENT(0)).ok()? };

        Ok(report)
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
    /// Whether a report of the display proves that it was on the screen.
    on_screen: bool,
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
            on_screen: reached.on_screen,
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

            let earlier = statistics
                .SyncRefreshCount
                .saturating_sub(statistics.PresentRefreshCount);
            let displayed = at - (f64::from(earlier) * self.period) as i64;
            shown = self.reported(statistics.PresentCount, displayed);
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
                on_screen: false,
            });
        }

        shown
    }

    /// Takes the pictures that the display's report proves: present number `count` reached the
    /// screen at `displayed`.
    fn reported(&mut self, count: u32, displayed: i64) -> Vec<Reached> {
        let mut shown = Vec::new();

        // With a sync interval of 1 no present is skipped, so the earlier ones were on the screen
        // too. A redraw of the controls right after a picture hides that picture's own report.
        while let Some(index) = self.sent.iter().position(|sent| sent.count < count) {
            let sent = self.sent.remove(index);
            // The first picture after a seek is what proves the seek, so it gets no guess: only the
            // latest moment at which it can have reached the screen.
            let at = match sent.first {
                Some(_) => displayed,
                None => (sent.at + (self.delay * SECOND) as i64).min(displayed),
            };
            shown.push(Reached {
                at,
                sent,
                from_display: false,
                on_screen: true,
            });
        }

        if let Some(index) = self.sent.iter().position(|sent| sent.count == count) {
            let sent = self.sent.remove(index);
            let delay = ((displayed - sent.at) as f64 / SECOND).clamp(0.0, 0.05);
            self.delay += (delay - self.delay) / 8.0;
            shown.push(Reached {
                sent,
                at: displayed,
                from_display: true,
                on_screen: true,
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
    let mut playing: Option<Arc<Shared>> = None;
    let mut generation = 0;
    let mut view = View::default();
    let mut version = 0;
    let mut current: Option<Picture> = None;
    let mut serial = 0;
    // The first picture after a seek is shown at once, also while paused.
    let mut waiting_for_first = true;
    // The latest running clock of this position, and the pictures that wait for one.
    let mut ran: Option<Clock> = None;
    let mut reached: Vec<Reached> = Vec::new();
    let mut drawn = Appearance::default();
    // The controls changed since they were last drawn.
    let mut stale = false;
    let mut alpha = 0.0;
    let mut faded = sys::now();
    // Whether the file was known, over and failed when the window was last told, and how much
    // was known of its tracks.
    let mut told = (false, false, false, 0);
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
                told = (false, false, false, 0);
                dirty = true;
            }

            if control.version != version {
                version = control.version;
                view = control.view.clone();
                stale = true;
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
        let mut seen = Playback::default();
        let mut soon = false;
        let mut keep_awake = EXECUTION_STATE(0);

        if let Some(shared) = &playing {
            reached.extend(display.shown(&screen.chain));
            let mut state = shared.state();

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
                shared.audio_wake.set();
            }

            let clock = state.clock;

            if clock.running {
                ran = Some(clock);
            }

            record(&mut state, &mut reached, ran);
            let now = clock.at(sys::now());
            let due = now + display.lead() * clock.speed;

            if waiting_for_first && !state.pictures.is_empty() {
                current = state.pictures.pop_front();
                new_picture = current
                    .as_ref()
                    .map(|first| (first, Some(state.target)))
                    .map(sent);
                waiting_for_first = false;
                dirty = true;
            } else if state.step > 0 && state.paused && !state.pictures.is_empty() {
                current = state.pictures.pop_front();
                state.step -= 1;
                state.stepped = true;
                state.clock = Clock::stopped(current.as_ref().map_or(now, Picture::time));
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

            if let Some(picture) = &current {
                state.picture_time = picture.time();
            }

            seen = playback(&state);
            let has_video = state.info.is_some_and(|info| info.has_video);
            let known = (
                state.info.is_some(),
                state.ended,
                state.failed,
                state.changes,
            );

            if known != told {
                told = known;
                post(target.window, STATE_CHANGED);
            }

            if !state.paused && !state.ended && !state.failed {
                keep_awake = if has_video {
                    ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
                } else {
                    ES_SYSTEM_REQUIRED
                };
                let next = state.pictures.front().filter(|_| clock.running);
                let seconds = match next {
                    Some(next) => {
                        let wait = (next.time() - due) / clock.speed;
                        soon = wait < SOON;
                        wait.clamp(0.0005, 0.1)
                    }
                    // The position of music moves a few times a second.
                    None if clock.running && !has_video => 0.2,
                    None => 0.01,
                };
                limit = Some(Duration::from_secs_f64(seconds));
            }

            // More steps than one wait, and their pictures are already there.
            if state.step > 0 && !state.pictures.is_empty() {
                limit = Some(Duration::from_millis(1));
            }

            drop(state);
            shared.decode_wake.set();
        }

        if keep_awake != awake {
            awake = keep_awake;
            // SAFETY: sets a flag of this thread.
            unsafe { SetThreadExecutionState(ES_CONTINUOUS | keep_awake) };
        }

        let now = sys::now();
        let video = matches!(seen.kind, Kind::Video | Kind::Opening);
        let before = alpha;
        alpha = fade(
            alpha,
            view.shown,
            view.fade,
            ((now - faded) as f64 / SECOND) as f32,
        );
        faded = now;
        let fading = video && alpha != if view.shown { 1.0 } else { 0.0 };

        if fading {
            let frame = Duration::from_millis(5);
            limit = Some(limit.map_or(frame, |limit| limit.min(frame)));
        }

        let controls = !video || alpha > 0.0;
        let appearance = Appearance::new(&seen, controls);
        stale |= appearance != drawn || (video && alpha != before);

        if dirty || (stale && !soon) {
            let shape = Shape {
                width: size.0 as f32 * 96.0 / dpi,
                height: size.1 as f32 * 96.0 / dpi,
                kind: seen.kind,
                duration: seen.duration,
                list: view.list,
                full_screen: view.full_screen,
                tracks: seen.tracks,
                recent: view.recent.len(),
            };
            let layout = layout::layout(&shape);
            let scene = Scene {
                view: &view,
                playback: &seen,
                layout: &layout,
                controls: alpha,
            };

            let report = match screen.present(current.as_ref(), &scene, dpi) {
                Ok(report) => report,
                Err(error) => {
                    // SAFETY: the device is live. It only reports whether the driver dropped it.
                    unsafe { target.gpu.device.GetDeviceRemovedReason()? };

                    // The device is fine, so it is this picture that it cannot draw. Sound goes on.
                    let Some(shared) = playing.as_ref().filter(|_| current.take().is_some()) else {
                        return Err(error);
                    };
                    shared.state().message = Some("The picture cannot be shown".into());
                    continue;
                }
            };

            drawn = appearance;
            stale = false;
            link.control().drawn = Drawn {
                generation,
                serial,
                picture: current
                    .as_ref()
                    .filter(|_| !waiting_for_first)
                    .map(Picture::time),
                controls: alpha,
                scroll: view.scroll,
                report,
            };

            if let Some(mut picture) = new_picture {
                picture.at = sys::now();
                // SAFETY: the swap chain is live.
                picture.count = unsafe { screen.chain.GetLastPresentCount()? };
                display.sent.push(picture);
            }

            if let Some(shared) = playing.as_ref().filter(|_| !drawn.message.is_empty()) {
                shared.state().presented = Some(drawn.message.clone());
            }
        }

        timer.wait(&link.wake, limit);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_present_on_the_screen_proves_an_earlier_one() {
        let present = |count, at| Sent {
            count,
            at,
            picture: f64::from(count),
            duration: 0.04,
            first: None,
        };
        let mut display = Display {
            delay: 0.008,
            sent: vec![present(1, 0), present(2, 200_000), present(3, 400_000)],
            ..Display::default()
        };

        let shown = display.reported(2, 370_000);

        let proven: Vec<(u32, i64, bool, bool)> = shown
            .iter()
            .map(|reached| {
                let count = reached.sent.count;
                (count, reached.at, reached.from_display, reached.on_screen)
            })
            .collect();
        let expected = [(1, 80_000, false, true), (2, 370_000, true, true)];
        assert_eq!(proven, expected);
        assert_eq!(display.sent.len(), 1);
    }

    #[test]
    fn a_first_picture_is_never_given_an_estimate() {
        let present = |count, first| Sent {
            count,
            at: 0,
            picture: 10.0,
            duration: 0.04,
            first,
        };
        // The first picture after a seek, hidden by the report of a redraw 60 ms later.
        let mut display = Display {
            delay: 0.008,
            sent: vec![present(1, Some(10.0))],
            ..Display::default()
        };

        let shown = display.reported(2, 600_000);

        assert_eq!(shown[0].at, 600_000);
        assert!(shown[0].on_screen && !shown[0].from_display);

        // And by the report of the next picture.
        display.sent = vec![present(1, Some(10.0)), present(2, None)];
        assert_eq!(display.reported(2, 600_000)[0].at, 600_000);
    }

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
            on_screen: true,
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

    #[test]
    fn controls_fade_in_steps_and_turn_back_from_where_they_are() {
        // A rest of a second still starts with one small step.
        let started = fade(0.0, true, true, 1.0);
        assert!(started > 0.0 && started < 0.2);

        let turned = fade(started, false, true, 0.001);
        assert!(turned < started && turned > 0.0);
        assert_eq!(fade(0.9, true, true, 0.016), 1.0);
        assert_eq!(
            (fade(0.3, true, false, 0.0), fade(0.3, false, false, 0.0)),
            (1.0, 0.0)
        );
    }
}
