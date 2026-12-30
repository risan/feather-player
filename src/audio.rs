//! The thread that keeps time. It feeds the sound card and reads the position in the file from it.
//! A file without sound, and a PC without a sound device, use the performance counter instead.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioClient,
    IAudioClock, IAudioRenderClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
    WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0, eConsole, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::core::{GUID, Result};

use crate::media::SoundFormat;
use crate::player::{Clock, Shared, State};
use crate::sys::{self, Com, Event, SECOND};

const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const IEEE_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
/// How much sound the sound card holds, in 100 ns units.
const DEVICE_BUFFER: i64 = 1_000_000;
/// How long sound waits for the first picture to reach the screen. A window that cannot be seen
/// may never say that it did.
const PICTURE_WAIT: Duration = Duration::from_millis(200);
/// How often to look for another default device.
const DEVICE_CHECK: Duration = Duration::from_millis(500);
/// How often a sound card asks for more, and the silence that stands for one.
const PERIOD: Duration = Duration::from_millis(10);

fn default_device() -> Result<IMMDevice> {
    // SAFETY: COM is initialized on the calling thread.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;

        devices.GetDefaultAudioEndpoint(eRender, eConsole)
    }
}

/// A name that is another for each device.
fn name_of(device: &IMMDevice) -> Option<String> {
    // SAFETY: GetId returns a NUL terminated string that the caller frees with CoTaskMemFree.
    unsafe {
        let name = device.GetId().ok()?;
        let text = name.to_string().ok();
        CoTaskMemFree(Some(name.0.cast()));

        text
    }
}

fn mix_format() -> Result<SoundFormat> {
    // SAFETY: GetMixFormat returns a WAVEFORMATEX, followed by the extensible part when its tag says
    // so, that the caller frees with CoTaskMemFree.
    unsafe {
        let client: IAudioClient = default_device()?.Activate(CLSCTX_ALL, None)?;
        let mix = client.GetMixFormat()?;
        let base = mix.read_unaligned();
        let channel_mask = if base.wFormatTag == WAVE_FORMAT_EXTENSIBLE {
            mix.cast::<WAVEFORMATEXTENSIBLE>()
                .read_unaligned()
                .dwChannelMask
        } else {
            0
        };
        CoTaskMemFree(Some(mix.cast()));

        Ok(SoundFormat {
            rate: base.nSamplesPerSec,
            channels: base.nChannels,
            channel_mask,
        })
    }
}

/// A name that changes when the default device does. None when there is no device.
fn default_name() -> Option<String> {
    name_of(&default_device().ok()?)
}

/// The format of the default device. COM must be initialized on the calling thread.
pub fn default_format() -> SoundFormat {
    mix_format().unwrap_or(SoundFormat {
        rate: 48000,
        channels: 2,
        channel_mask: 0,
    })
}

struct Card {
    // Dropped in this order: the services before their client, and the event after it.
    render: IAudioRenderClient,
    clock: IAudioClock,
    client: IAudioClient,
    ready: Event,
    frequency: u64,
    frames: u32,
    sound: SoundFormat,
    name: Option<String>,
}

impl Card {
    /// Windows converts from `sound` to what the device takes, so that the device can change while
    /// the file plays.
    fn open(sound: SoundFormat) -> Result<Card> {
        let block = sound.channels * 4;
        let format = WAVEFORMATEXTENSIBLE {
            Format: WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_EXTENSIBLE,
                nChannels: sound.channels,
                nSamplesPerSec: sound.rate,
                nAvgBytesPerSec: sound.rate * u32::from(block),
                nBlockAlign: block,
                wBitsPerSample: 32,
                cbSize: (size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>()) as u16,
            },
            Samples: WAVEFORMATEXTENSIBLE_0 {
                wValidBitsPerSample: 32,
            },
            // Zero leaves the places of the speakers to Windows.
            dwChannelMask: sound.channel_mask,
            SubFormat: IEEE_FLOAT,
        };
        let device = default_device()?;
        let ready = Event::new()?;

        // SAFETY: `format` is a complete WAVEFORMATEXTENSIBLE, and the event outlives the client,
        // which is stopped and released together with it.
        unsafe {
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                    | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                    | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                DEVICE_BUFFER,
                0,
                (&raw const format).cast(),
                None,
            )?;
            client.SetEventHandle(ready.handle())?;
            let render: IAudioRenderClient = client.GetService()?;
            let clock: IAudioClock = client.GetService()?;
            let frequency = clock.GetFrequency()?;
            let frames = client.GetBufferSize()?;

            Ok(Card {
                client,
                render,
                clock,
                ready,
                frequency,
                frames,
                sound,
                name: name_of(&device),
            })
        }
    }

    /// Frames played since the last reset, and the moment of that count.
    fn position(&self) -> Result<(u64, i64)> {
        let mut position = 0;
        let mut moment = 0;
        // SAFETY: both are writable.
        unsafe { self.clock.GetPosition(&mut position, Some(&mut moment))? };
        let frames =
            u128::from(position) * u128::from(self.sound.rate) / u128::from(self.frequency);

        Ok((frames as u64, moment as i64))
    }

    fn write(&self, fill: impl FnOnce(&mut [f32])) -> Result<()> {
        // SAFETY: GetBuffer returns room for `free` frames of floats, the format given to Initialize,
        // and it is released right after it is filled.
        unsafe {
            let free = self.frames - self.client.GetCurrentPadding()?;

            if free > 0 {
                let data = self.render.GetBuffer(free)?;
                let count = free as usize * usize::from(self.sound.channels);
                fill(std::slice::from_raw_parts_mut(data.cast(), count));
                self.render.ReleaseBuffer(free, 0)?;
            }
        }

        Ok(())
    }
}

/// Takes sound at the speed of a sound card, and drops it.
struct Silent {
    sound: SoundFormat,
    written: u64,
    /// Frames played before the latest start.
    played: u64,
    started: Option<i64>,
    scrap: Vec<f32>,
}

impl Silent {
    fn position(&self) -> (u64, i64) {
        let now = sys::now();
        let since = self.started.map_or(0, |start| {
            ((now - start) as f64 / SECOND * f64::from(self.sound.rate)) as u64
        });

        ((self.played + since).min(self.written), now)
    }

    fn write(&mut self, fill: impl FnOnce(&mut [f32])) {
        let room = u64::from(self.sound.rate) / 20;
        let free = room.saturating_sub(self.written - self.position().0);
        self.scrap
            .resize(free as usize * usize::from(self.sound.channels), 0.0);
        fill(&mut self.scrap);
        self.written += free;
    }

    fn set_running(&mut self, running: bool) {
        self.played = self.position().0;
        self.started = running.then(sys::now);
    }
}

/// Where the sound goes.
enum Output {
    Card(Card),
    Silent(Silent),
}

impl Output {
    fn card(sound: SoundFormat) -> Option<Output> {
        Card::open(sound).ok().map(Output::Card)
    }

    fn silent(sound: SoundFormat) -> Output {
        Output::Silent(Silent {
            sound,
            written: 0,
            played: 0,
            started: None,
            scrap: Vec::new(),
        })
    }

    fn name(&self) -> Option<&str> {
        match self {
            Output::Card(card) => card.name.as_deref(),
            Output::Silent(_) => None,
        }
    }

    /// Passes the free part of the buffer to `fill`, which must fill all of it.
    fn write(&mut self, fill: impl FnOnce(&mut [f32])) -> Result<()> {
        match self {
            Output::Card(card) => card.write(fill),
            Output::Silent(silent) => {
                silent.write(fill);

                Ok(())
            }
        }
    }

    fn set_running(&mut self, running: bool) -> Result<()> {
        match self {
            // SAFETY: the client is initialized.
            Output::Card(card) if running => unsafe { card.client.Start() },
            // SAFETY: as above.
            Output::Card(card) => unsafe { card.client.Stop() },
            Output::Silent(silent) => {
                silent.set_running(running);

                Ok(())
            }
        }
    }

    /// Frames played since the last reset, and the moment of that count.
    fn position(&self) -> Result<(u64, i64)> {
        match self {
            Output::Card(card) => card.position(),
            Output::Silent(silent) => Ok(silent.position()),
        }
    }

    /// Forgets the queued sound and starts counting from zero. The output must be stopped.
    fn reset(&mut self) -> Result<()> {
        match self {
            // SAFETY: the client is initialized and stopped.
            Output::Card(card) => unsafe { card.client.Reset() },
            Output::Silent(silent) => {
                *self = Output::silent(silent.sound);

                Ok(())
            }
        }
    }
}

/// A stretch of frames given to the output, and the part of the file that they are.
struct Segment {
    start: u64,
    frames: u64,
    time: f64,
    /// Seconds of the file that a second of this sound covers.
    speed: f64,
    /// False for silence that only waits for the decoder.
    moving: bool,
}

#[derive(Default)]
struct Timeline {
    written: u64,
    segments: VecDeque<Segment>,
}

impl Timeline {
    fn add(&mut self, frames: usize, time: f64, speed: f64, moving: bool) {
        if frames == 0 {
            return;
        }

        self.segments.push_back(Segment {
            start: self.written,
            frames: frames as u64,
            time,
            speed,
            moving,
        });
        self.written += frames as u64;
    }

    fn at(&mut self, position: u64, rate: u32) -> Option<(f64, bool)> {
        while self.segments.len() > 1
            && self.segments[0].start + self.segments[0].frames <= position
        {
            self.segments.pop_front();
        }

        let segment = self.segments.front()?;
        let inside = position.saturating_sub(segment.start).min(segment.frames);
        let time = match segment.moving {
            true => segment.time + inside as f64 / f64::from(rate) * segment.speed,
            false => segment.time,
        };

        Some((time, segment.moving && inside < segment.frames))
    }

    /// Fills `buffer` with sound from the ring, and with silence where there is none.
    fn fill(&mut self, state: &mut State, buffer: &mut [f32], sound_expected: bool) {
        let channels = usize::from(state.sound.format.channels);
        let time = state.sound.front_time;
        let frames = state.sound.pop(buffer);
        let speed = state.sound.speed;
        self.add(frames, time, speed, true);

        let rest = &mut buffer[frames * channels..];
        rest.fill(0.0);

        // The cube of the knob is close to how loudness is heard.
        let gain = if state.muted {
            0.0
        } else {
            state.volume.powi(3)
        };
        state.gain = gain;

        for sample in &mut buffer[..frames * channels] {
            *sample *= gain;
        }

        let silent = buffer.len() / channels - frames;

        if silent == 0 {
            return;
        }

        // Where no sound is due, silence is the file's own time passing.
        let moving = !sound_expected || state.audio_done || state.audio_blocked;
        let time = state.sound.front_time;
        self.add(silent, time, speed, moving);

        if sound_expected && state.audio_done {
            state.unheard += state.sound.span(silent as u64);
        }

        if moving {
            state.sound.front_time += state.sound.span(silent as u64);
        } else {
            state.underruns += 1;
        }
    }
}

struct Feed {
    output: Output,
    timeline: Timeline,
    running: bool,
    position: u64,
    moved: i64,
    /// Since when the sound waits for the first picture.
    held_since: Option<Instant>,
}

impl Feed {
    fn new(output: Output) -> Feed {
        Feed {
            output,
            timeline: Timeline::default(),
            running: false,
            position: 0,
            moved: 0,
            held_since: None,
        }
    }

    fn set_running(&mut self, running: bool) -> Result<()> {
        if running != self.running {
            self.output.set_running(running)?;
            self.running = running;
        }

        Ok(())
    }

    /// Sleeps until there is work: room in the buffer while playing, else a command.
    fn wait(&self, wake: &Event) {
        match &self.output {
            // The card signals each period, unless it is gone. A command waits for the next one.
            Output::Card(card) if self.running => card.ready.wait(2 * PERIOD),
            _ if self.running => wake.wait(PERIOD),
            // The end of this wait comes without a signal.
            _ if self.held_since.is_some() => wake.wait(PICTURE_WAIT / 4),
            _ => wake.wait(DEVICE_CHECK),
        }
    }

    fn reset(&mut self) -> Result<()> {
        self.set_running(false)?;
        self.output.reset()?;
        self.timeline = Timeline::default();
        self.position = 0;
        self.held_since = None;

        Ok(())
    }

    /// Sound that starts before its picture is seen would leave the picture behind, so it waits for
    /// a moment at most.
    fn holds(&mut self, waiting: bool, now: Instant) -> bool {
        if !waiting {
            self.held_since = None;
            return false;
        }

        now.duration_since(*self.held_since.get_or_insert(now)) < PICTURE_WAIT
    }

    fn step(&mut self, state: &mut State, play: bool, sound_expected: bool) -> Result<()> {
        if !play {
            self.set_running(false)?;

            if state.clock.running {
                state.clock = Clock::stopped(state.clock.at(sys::now()));
            }

            return Ok(());
        }

        let timeline = &mut self.timeline;
        self.output
            .write(|buffer| timeline.fill(state, buffer, sound_expected))?;
        self.set_running(true)?;

        let (position, moment) = self.output.position()?;

        // The position stands still for a moment after a start. The clock must not run ahead then.
        if position != self.position {
            self.position = position;
            self.moved = moment;

            if let Some((time, moving)) = self.timeline.at(position, state.sound.format.rate) {
                state.clock = Clock {
                    time,
                    at: moment,
                    running: moving,
                    speed: state.sound.speed,
                };
            }
        } else if self.moved != 0 && moment - self.moved > 1_000_000 {
            state.clock = Clock::stopped(state.clock.at(self.moved));
        }

        Ok(())
    }
}

/// Moves to the default device when that one changes, or when the output breaks. A working output
/// stays until the new one is open. Returns true when the output was replaced.
fn follow_device(
    feed: &mut Feed,
    broken: bool,
    default: Option<&str>,
    open: impl FnOnce() -> Option<Output>,
    silent: impl FnOnce() -> Output,
) -> bool {
    if !broken && feed.output.name() == default {
        return false;
    }

    match default.and_then(|_| open()) {
        Some(output) => *feed = Feed::new(output),
        None if broken => *feed = Feed::new(silent()),
        None => return false,
    }

    true
}

fn check_end(state: &mut State) {
    let Some(info) = state.info else {
        return;
    };

    if state.ended || !state.ready {
        return;
    }

    let pictures = state.pictures.is_empty() && (state.video_done || !info.has_video);
    let sound = state.sound.frames() == 0 && (state.audio_done || !info.has_audio);
    let now = state.clock.at(sys::now());

    // It waits for the connection to come back where the first of the two is missing, and not where the
    // file was read to before.
    if state.lost && ((info.has_video && pictures) || (info.has_audio && sound)) {
        state.ended = true;
        state.clock = Clock::stopped(now);

        return;
    }

    if !pictures || !sound || now < state.end_time {
        return;
    }

    state.ended = true;
    let mut end = state.end_time;

    if let Some(duration) = info.duration {
        if state.read_to < duration - (duration * 0.02).max(1.0) {
            state.cut_short = true;
            // A stream that stopped for good has its own message, which says more. When nothing
            // at all was decoded, the file itself is the better explanation.
            if !state.stream_failed || state.read_to <= 0.0 {
                state.message = Some("The file ends early. It may be cut or damaged".into());
            }
        } else {
            end = duration;
        }
    }

    state.clock = Clock::stopped(end);
}

pub fn run(shared: &Shared) {
    // Declared first, so that it is left after everything that uses COM is released.
    let _com = Com::new();

    let (info, format) = loop {
        {
            let state = shared.state();

            if state.quit || state.failed {
                return;
            }

            if let Some(info) = state.info {
                break (info, state.sound.format);
            }
        }

        shared.audio_wake.wait(Duration::from_millis(100));
    };
    let card = info.has_audio.then(|| Output::card(format)).flatten();
    let mut feed = Feed::new(card.unwrap_or_else(|| Output::silent(format)));
    let mut serial = 0;
    let mut checked = Instant::now();
    // The signal that all is ready can have come already, and gone with the wait above.
    shared.audio_wake.set();

    loop {
        feed.wait(&shared.audio_wake);
        let mut broken = false;
        let mut default = None;
        let check = info.has_audio && checked.elapsed() >= DEVICE_CHECK;

        if check {
            checked = Instant::now();
            default = default_name();
        }

        let mut state = shared.state();

        if state.quit {
            break;
        }

        if serial != state.serial {
            serial = state.serial;
            broken |= feed.reset().is_err();
        }

        let waiting = state.ready && info.has_video && !state.picture_visible;
        let held = feed.holds(waiting, Instant::now());
        let starves = info.has_video && state.starves();
        let play = state.ready && !held && !starves && !state.paused && !state.ended;
        let before = (state.clock.running, state.ended);
        broken |= feed.step(&mut state, play, info.has_audio).is_err();
        state.silent |= play && info.has_audio && matches!(feed.output, Output::Silent(_));
        check_end(&mut state);
        let changed = before != (state.clock.running, state.ended);
        let low = play && state.sound_runs_low();
        drop(state);

        if changed {
            shared.render_wake.set();
        }

        if low {
            shared.decode_wake.set();
        }

        // A broken output is replaced at once, without waiting for the next check.
        if broken && !check {
            default = default_name();
        }

        let replaced = (check || broken)
            && follow_device(
                &mut feed,
                broken,
                default.as_deref(),
                || Output::card(format),
                || Output::silent(format),
            );

        if !replaced {
            continue;
        }

        let mut state = shared.state();

        // The old output took sound with it that was never heard. Go back to where it got to.
        if state.ready && !state.ended {
            let position = state.clock.at(sys::now());
            state.seek_to(position);
            drop(state);
            shared.decode_wake.set();
            shared.render_wake.set();
        }
    }

    feed.reset().ok();
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::media::Info;

    const FORMAT: SoundFormat = SoundFormat {
        rate: 48000,
        channels: 2,
        channel_mask: 0,
    };

    /// An output that has played 40 of 100 frames. It stands for a working sound card.
    fn playing() -> Feed {
        let mut feed = Feed::new(Output::silent(FORMAT));
        feed.timeline.add(100, 1.0, 1.0, true);
        feed.position = 40;

        feed
    }

    #[test]
    fn a_device_that_will_not_open_leaves_the_output_alone() {
        let mut feed = playing();
        let mut tries = 0;

        for _ in 0..5 {
            let replaced = follow_device(
                &mut feed,
                false,
                Some("speakers"),
                || {
                    tries += 1;
                    None
                },
                || panic!("the output still works"),
            );
            assert!(!replaced);
        }

        assert_eq!((tries, feed.position, feed.timeline.written), (5, 40, 100));
    }

    #[test]
    fn a_broken_output_is_replaced_until_a_device_opens() {
        let mut feed = playing();
        let silent = || Output::silent(FORMAT);

        assert!(follow_device(&mut feed, true, None, || None, silent));
        assert_eq!((feed.position, feed.timeline.written), (0, 0));

        // Unplugged: no device to try, and the silent output goes on.
        let open = || panic!("there is no device");
        assert!(!follow_device(&mut feed, false, None, open, silent));

        assert!(follow_device(
            &mut feed,
            false,
            Some("speakers"),
            || Some(Output::silent(FORMAT)),
            silent,
        ));
    }

    #[test]
    fn a_new_seek_gets_its_own_wait_for_the_picture() {
        let mut feed = Feed::new(Output::silent(FORMAT));
        let start = Instant::now();
        let later = start + PICTURE_WAIT;
        assert!(feed.holds(true, start));
        assert!(!feed.holds(true, later));

        feed.reset().unwrap();

        assert!(feed.holds(true, later));
    }

    #[test]
    fn silence_after_the_sound_ran_out_is_counted() {
        let mut state = State::for_tests();
        state.audio_done = true;

        // A tenth of a second.
        Timeline::default().fill(&mut state, &mut [0.0; 9600], true);

        assert!((state.unheard - 0.1).abs() < 1e-9, "{}", state.unheard);
    }

    #[test]
    fn a_file_that_ends_early_has_not_completed() {
        let completed = |read_to, delay| {
            let end_time = read_to + delay;
            let mut state = State::for_tests();
            state.info = Some(Info {
                duration: Some(10.0),
                frame_duration: 0.04,
                has_video: false,
                has_audio: true,
                size: (0, 0),
            });
            state.ready = true;
            state.audio_done = true;
            state.end_time = end_time;
            state.read_to = read_to;
            state.clock = Clock::stopped(end_time);
            check_end(&mut state);
            assert!(state.ended);

            state.completed()
        };

        assert!(completed(9.99, 0.0));
        assert!(!completed(3.0, 0.0));
        // Moved sound says nothing about the file.
        assert!(completed(9.99, -2.0));
        assert!(!completed(8.5, 2.0));
    }

    /// The picture still comes in from another server.
    #[test]
    fn a_lost_sound_file_stops_the_picture_too() {
        let mut state = State::for_tests();
        state.info = Some(Info {
            duration: Some(10.0),
            frame_duration: 0.04,
            has_video: true,
            has_audio: true,
            size: (16, 9),
        });
        state.ready = true;
        state.end_time = 9.0;
        state.clock = Clock::stopped(4.0);
        check_end(&mut state);
        assert!(!state.ended);

        state.audio_done = true;
        state.lost = true;
        check_end(&mut state);
        assert!(state.ended);
        assert_eq!(state.position(), 4.0);
    }

    /// The decoder can be done with its start before this thread looks for the first time. Then it
    /// sleeps, and no other signal comes.
    #[test]
    fn a_file_that_is_ready_already_starts_at_once() {
        let mut state = State::for_tests();
        // Without sound, no sound card is needed.
        state.info = Some(Info {
            duration: Some(10.0),
            frame_duration: 0.0,
            has_video: false,
            has_audio: false,
            size: (0, 0),
        });
        state.end_time = 10.0;
        state.ready = true;
        let shared = Shared::new(state, Arc::new(Event::new().unwrap())).unwrap();

        std::thread::scope(|scope| {
            scope.spawn(|| run(&shared));
            std::thread::sleep(DEVICE_CHECK / 2);
            let running = shared.state().clock.running;
            shared.state().quit = true;
            shared.audio_wake.set();

            assert!(running);
        });
    }
}
