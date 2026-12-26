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

fn default_device() -> Result<IMMDevice> {
    // SAFETY: COM is initialized on the calling thread.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;

        devices.GetDefaultAudioEndpoint(eRender, eConsole)
    }
}

/// A name that changes when the default device does. None when there is no device.
fn device_name() -> Option<String> {
    let device = default_device().ok()?;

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
    rate: u32,
    channels: usize,
    name: Option<String>,
}

impl Card {
    /// Windows converts from `rate` and `channels` to what the device takes, so that the device can
    /// change while the file plays.
    fn open(sound: SoundFormat) -> Result<Card> {
        let rate = sound.rate;
        let channels = usize::from(sound.channels);
        let block = sound.channels * 4;
        let format = WAVEFORMATEXTENSIBLE {
            Format: WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_EXTENSIBLE,
                nChannels: channels as u16,
                nSamplesPerSec: rate,
                nAvgBytesPerSec: rate * u32::from(block),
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
        let name = device_name();
        let ready = Event::new()?;

        // SAFETY: `format` is a complete WAVEFORMATEXTENSIBLE, and the event outlives the client,
        // which is stopped and released together with it.
        unsafe {
            let client: IAudioClient = default_device()?.Activate(CLSCTX_ALL, None)?;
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
                rate,
                channels,
                name,
            })
        }
    }
}

/// Where the sound goes: the sound card, or nowhere at the speed of one.
enum Output {
    Card(Card),
    Silent {
        rate: u32,
        channels: usize,
        written: u64,
        /// Frames played before the latest start.
        played: u64,
        started: Option<i64>,
        scrap: Vec<f32>,
    },
}

impl Output {
    fn card(sound: SoundFormat) -> Option<Output> {
        Card::open(sound).ok().map(Output::Card)
    }

    fn silent(sound: SoundFormat) -> Output {
        Output::Silent {
            rate: sound.rate,
            channels: usize::from(sound.channels),
            written: 0,
            played: 0,
            started: None,
            scrap: Vec::new(),
        }
    }

    fn name(&self) -> Option<&str> {
        match self {
            Output::Card(card) => card.name.as_deref(),
            Output::Silent { .. } => None,
        }
    }

    /// Sleeps until there is work: room in the buffer while playing, else a command.
    fn wait(&self, running: bool, wake: &Event) {
        match self {
            // The card signals each period. A command waits for the next one.
            Output::Card(card) if running => card.ready.wait(Duration::from_millis(10)),
            _ if running => wake.wait(Duration::from_millis(10)),
            _ => wake.wait(Duration::from_millis(100)),
        }
    }

    /// Passes the free part of the buffer to `fill`, which must fill all of it.
    fn write(&mut self, fill: impl FnOnce(&mut [f32])) -> Result<()> {
        match self {
            Output::Card(card) => {
                // SAFETY: GetBuffer returns room for `free` frames of floats, the format given to
                // Initialize, and it is released right after it is filled.
                unsafe {
                    let free = card.frames - card.client.GetCurrentPadding()?;

                    if free > 0 {
                        let data = card.render.GetBuffer(free)?;
                        let buffer = std::slice::from_raw_parts_mut(
                            data.cast::<f32>(),
                            free as usize * card.channels,
                        );
                        fill(buffer);
                        card.render.ReleaseBuffer(free, 0)?;
                    }
                }
            }
            Output::Silent { .. } => {
                let (played, _) = self.position()?;

                if let Output::Silent {
                    rate,
                    channels,
                    written,
                    scrap,
                    ..
                } = self
                {
                    let room = u64::from(*rate) / 20;
                    let free = room.saturating_sub(*written - played) as usize;
                    scrap.resize(free * *channels, 0.0);
                    fill(scrap);
                    *written += free as u64;
                }
            }
        }

        Ok(())
    }

    fn set_running(&mut self, running: bool, was_running: bool) -> Result<()> {
        if running == was_running {
            return Ok(());
        }

        match self {
            // SAFETY: the client is initialized.
            Output::Card(card) => unsafe {
                if running {
                    card.client.Start()?;
                } else {
                    card.client.Stop()?;
                }
            },
            Output::Silent { .. } => {
                let (position, _) = self.position()?;

                if let Output::Silent {
                    played, started, ..
                } = self
                {
                    *played = position;
                    *started = running.then(sys::now);
                }
            }
        }

        Ok(())
    }

    /// Frames played since the last reset, and the moment of that count.
    fn position(&self) -> Result<(u64, i64)> {
        match self {
            Output::Card(card) => {
                let mut position = 0;
                let mut moment = 0;
                // SAFETY: both are writable.
                unsafe { card.clock.GetPosition(&mut position, Some(&mut moment))? };
                let frames =
                    u128::from(position) * u128::from(card.rate) / u128::from(card.frequency);

                Ok((frames as u64, moment as i64))
            }
            Output::Silent {
                rate,
                written,
                played,
                started,
                ..
            } => {
                let now = sys::now();
                let since = started.map_or(0, |start| {
                    ((now - start) as f64 / SECOND * f64::from(*rate)) as u64
                });

                Ok(((played + since).min(*written), now))
            }
        }
    }

    /// Forgets the queued sound and starts counting from zero. The output must be stopped.
    fn reset(&mut self) -> Result<()> {
        match self {
            // SAFETY: the client is initialized and stopped.
            Output::Card(card) => unsafe { card.client.Reset()? },
            Output::Silent {
                written,
                played,
                started,
                ..
            } => {
                *written = 0;
                *played = 0;
                *started = None;
            }
        }

        Ok(())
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

    fn reset(&mut self) -> Result<()> {
        self.output.set_running(false, self.running)?;
        self.running = false;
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
            self.output.set_running(false, self.running)?;
            self.running = false;

            if state.clock.running {
                state.clock = Clock::stopped(state.clock.at(sys::now()));
            }

            return Ok(());
        }

        let timeline = &mut self.timeline;
        self.output
            .write(|buffer| timeline.fill(state, buffer, sound_expected))?;
        self.output.set_running(true, self.running)?;
        self.running = true;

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

    if state.ended
        || !state.ready
        || (info.has_video && !state.video_done)
        || (info.has_audio && !state.audio_done)
        || !state.pictures.is_empty()
        || state.sound.frames() > 0
        || state.clock.at(sys::now()) < state.end_time
    {
        return;
    }

    state.ended = true;
    let mut end = state.end_time;

    if let Some(duration) = info.duration {
        if end < duration - (duration * 0.02).max(1.0) {
            state.cut_short = true;
            // A stream that stopped for good has its own message, which says more. When nothing
            // at all was decoded, the file itself is the better explanation.
            if !state.stream_failed || state.end_time <= 0.0 {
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

    loop {
        feed.output.wait(feed.running, &shared.audio_wake);
        let mut broken = false;
        let mut default = None;
        let check = info.has_audio && checked.elapsed() >= DEVICE_CHECK;

        if check {
            checked = Instant::now();
            default = device_name();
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
        let play = state.ready && !held && !state.paused && !state.ended;
        let was_running = state.clock.running;
        broken |= feed.step(&mut state, play, info.has_audio).is_err();
        state.silent |= play && info.has_audio && matches!(feed.output, Output::Silent { .. });
        check_end(&mut state);
        let changed = was_running != state.clock.running;
        drop(state);

        if changed {
            shared.render_wake.set();
        }

        if play {
            shared.decode_wake.set();
        }

        // A broken output is replaced at once, without waiting for the next check.
        if broken && !check {
            default = device_name();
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
        let completed = |end_time| {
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
            state.clock = Clock::stopped(end_time);
            check_end(&mut state);
            assert!(state.ended);

            state.completed()
        };

        assert!(completed(9.99));
        assert!(!completed(3.0));
    }
}
