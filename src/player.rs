//! One opened file: the thread that decodes it, the thread that plays its sound and keeps time, and
//! the state that they share with the window and the renderer.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::Graphics::Direct3D11::ID3D11Device;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

use crate::audio;
use crate::media::{Info, Media, Next, Picture, SoundFormat};
use crate::sys::{self, Event, SECOND};

/// Decoded pictures that wait for their time.
const PICTURES: usize = 3;
/// Decoded sound that waits for the sound card.
const SOUND_SECONDS: f64 = 0.5;
/// Sound needed before playback starts.
const PREROLL_SECONDS: f64 = 0.2;
/// A difference of timestamps below this is jitter and not a gap or an overlap.
const SOUND_TOLERANCE: f64 = 0.02;
/// A longer gap is a broken timestamp, not silence to wait through.
const LONGEST_GAP: f64 = 10.0;

/// The position in the file at a moment, and whether it moves.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    pub time: f64,
    pub at: i64,
    pub running: bool,
}

impl Clock {
    pub fn stopped(time: f64) -> Self {
        Clock {
            time,
            at: 0,
            running: false,
        }
    }

    pub fn at(&self, moment: i64) -> f64 {
        if !self.running {
            return self.time;
        }

        self.time + (moment - self.at) as f64 / SECOND
    }
}

/// Sound between the decoder and the sound card. Its samples are one unbroken stretch of the file,
/// so the time of each one follows from the time of the first.
pub struct SoundRing {
    samples: VecDeque<f32>,
    pub front_time: f64,
    pub format: SoundFormat,
}

impl SoundRing {
    fn new(format: SoundFormat) -> Self {
        SoundRing {
            samples: VecDeque::new(),
            front_time: 0.0,
            format,
        }
    }

    fn channels(&self) -> usize {
        usize::from(self.format.channels)
    }

    pub fn reset(&mut self, time: f64) {
        self.samples.clear();
        self.front_time = time;
    }

    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels()
    }

    pub fn seconds(&self) -> f64 {
        self.frames() as f64 / f64::from(self.format.rate)
    }

    /// Adds sound that starts at `time`: fills a gap with silence and drops an overlap.
    fn push(&mut self, time: f64, samples: &[f32]) {
        let gap = time - (self.front_time + self.seconds());
        let mut skip = 0;

        if gap > SOUND_TOLERANCE && gap <= LONGEST_GAP {
            let silence = (gap * f64::from(self.format.rate)).round() as usize * self.channels();
            self.samples.extend(std::iter::repeat_n(0.0, silence));
        } else if gap < -SOUND_TOLERANCE {
            let early = (-gap * f64::from(self.format.rate)).round() as usize * self.channels();
            skip = early.min(samples.len());
        }

        self.samples.extend(&samples[skip..]);
    }

    /// Fills the start of `out` and returns the number of frames.
    pub fn pop(&mut self, out: &mut [f32]) -> usize {
        let count = out.len().min(self.samples.len());

        for (target, sample) in out.iter_mut().zip(self.samples.drain(..count)) {
            *target = sample;
        }

        let frames = count / self.channels();
        self.front_time += frames as f64 / f64::from(self.format.rate);

        frames
    }
}

/// A picture that reached the screen, and where the sound was at that moment.
#[derive(Clone, Copy)]
pub struct Shown {
    pub at: i64,
    pub picture: f64,
    pub sound: f64,
    /// Whether `at` is the display's own report, not the time of the present call.
    pub from_display: bool,
}

pub struct State {
    pub quit: bool,
    /// Counts seeks. What was decoded for an older number is thrown away.
    pub serial: u64,
    pub seek: Option<f64>,
    pub paused: bool,
    pub volume: f32,
    pub muted: bool,
    pub info: Option<Info>,
    /// The graphics card decodes the picture.
    pub hardware: bool,
    pub pictures: VecDeque<Picture>,
    pub sound: SoundRing,
    pub clock: Clock,
    pub video_done: bool,
    pub audio_done: bool,
    video_blocked: bool,
    pub audio_blocked: bool,
    /// Enough is decoded to start the clock.
    pub ready: bool,
    pub ended: bool,
    /// The latest moment of the file that was decoded.
    pub end_time: f64,
    /// What is wrong with the file, to show to the user.
    pub message: Option<String>,
    /// Nothing can be played.
    pub failed: bool,
    /// Pictures that reached the screen. Kept only for the self test.
    pub shown: Option<Vec<Shown>>,
    pub dropped: u32,
    pub underruns: u32,
}

impl State {
    /// Position to show to the user.
    pub fn position(&self) -> f64 {
        let position = self.clock.at(sys::now()).max(0.0);

        match self.info.and_then(|info| info.duration) {
            Some(duration) => position.min(duration),
            None => position,
        }
    }

    fn seek_to(&mut self, target: f64) {
        let target = match self.info.and_then(|info| info.duration) {
            Some(duration) => target.min(duration - 0.1),
            None => target,
        }
        .max(0.0);

        self.serial += 1;
        self.seek = Some(target);
        self.pictures.clear();
        self.sound.reset(target);
        self.clock = Clock::stopped(target);
        self.video_done = false;
        self.audio_done = false;
        self.video_blocked = false;
        self.audio_blocked = false;
        self.ready = false;
        self.ended = false;
    }

    fn update_ready(&mut self) {
        let Some(info) = self.info else {
            return;
        };
        let video =
            !info.has_video || !self.pictures.is_empty() || self.video_done || self.video_blocked;
        let audio = !info.has_audio
            || self.sound.seconds() >= PREROLL_SECONDS
            || self.audio_done
            || self.audio_blocked;

        self.ready |= video && audio;
    }
}

pub struct Shared {
    state: Mutex<State>,
    pub decode_wake: Event,
    pub audio_wake: Event,
    pub render_wake: Arc<Event>,
}

impl Shared {
    pub fn state(&self) -> MutexGuard<'_, State> {
        // A thread that panicked must not take the window down with it.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wake_all(&self) {
        self.decode_wake.set();
        self.audio_wake.set();
        self.render_wake.set();
    }
}

struct Device(ID3D11Device);

// SAFETY: a D3D11 device is free threaded, and multithread protection is on for its context.
unsafe impl Send for Device {}

pub struct Settings {
    pub volume: f32,
    pub muted: bool,
    /// Keep a record of the shown pictures, for the self test.
    pub record: bool,
}

/// Playback of one file. Dropping it stops its threads.
pub struct Session {
    pub shared: Arc<Shared>,
    pub path: PathBuf,
    threads: Vec<JoinHandle<()>>,
}

impl Session {
    pub fn start(
        path: &Path,
        device: &ID3D11Device,
        render_wake: Arc<Event>,
        settings: Settings,
    ) -> windows::core::Result<Session> {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                quit: false,
                serial: 0,
                seek: None,
                paused: false,
                volume: settings.volume,
                muted: settings.muted,
                info: None,
                hardware: false,
                pictures: VecDeque::new(),
                // Replaced by the device's format when the file is open.
                sound: SoundRing::new(SoundFormat {
                    rate: 48000,
                    channels: 2,
                    channel_mask: 0,
                }),
                clock: Clock::stopped(0.0),
                video_done: false,
                audio_done: false,
                video_blocked: false,
                audio_blocked: false,
                ready: false,
                ended: false,
                end_time: 0.0,
                message: None,
                failed: false,
                shown: settings.record.then(Vec::new),
                dropped: 0,
                underruns: 0,
            }),
            decode_wake: Event::new()?,
            audio_wake: Event::new()?,
            render_wake,
        });

        let decoder = shared.clone();
        let device = Device(device.clone());
        let file = path.to_path_buf();
        let decode = std::thread::spawn(move || {
            let device = device;
            decode_file(&decoder, &file, &device.0);
        });
        let player = shared.clone();
        let play = std::thread::spawn(move || audio::run(&player));

        Ok(Session {
            shared,
            path: path.to_path_buf(),
            threads: vec![decode, play],
        })
    }

    pub fn toggle_pause(&self) {
        let mut state = self.shared.state();

        // At the end, play means play again.
        if state.ended {
            state.seek_to(0.0);
            state.paused = false;
        } else {
            state.paused = !state.paused;

            if state.paused {
                state.clock = Clock::stopped(state.clock.at(sys::now()));
            }
        }

        drop(state);
        self.shared.wake_all();
    }

    pub fn seek_to(&self, target: f64) {
        self.shared.state().seek_to(target);
        self.shared.wake_all();
    }

    pub fn seek_by(&self, seconds: f64) {
        let mut state = self.shared.state();
        let target = state.position() + seconds;
        state.seek_to(target);
        drop(state);
        self.shared.wake_all();
    }

    pub fn set_volume(&self, volume: f32, muted: bool) {
        let mut state = self.shared.state();
        state.volume = volume;
        state.muted = muted;
        drop(state);
        self.shared.wake_all();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shared.state().quit = true;
        self.shared.wake_all();

        for thread in self.threads.drain(..) {
            // A thread that panicked has nothing left to stop.
            thread.join().ok();
        }

        // The renderer may still hold this state, but not the surfaces of the decoder.
        self.shared.state().pictures.clear();
    }
}

enum Wanted {
    Sound,
    Picture,
    Nothing,
}

fn wanted(state: &State, info: Info) -> Wanted {
    let sound = info.has_audio
        && !state.audio_done
        && !state.audio_blocked
        && state.sound.seconds() < SOUND_SECONDS;
    let picture = info.has_video
        && !state.video_done
        && !state.video_blocked
        && state.pictures.len() < PICTURES;

    if sound
        && (!picture
            || state.sound.seconds() / SOUND_SECONDS
                <= state.pictures.len() as f64 / PICTURES as f64)
    {
        Wanted::Sound
    } else if picture {
        Wanted::Picture
    } else {
        Wanted::Nothing
    }
}

fn fail(shared: &Shared, message: String) {
    let mut state = shared.state();
    state.message = Some(message);
    state.failed = true;
    drop(state);
    shared.wake_all();
}

struct Opened {
    media: Media,
    info: Info,
    format: SoundFormat,
    hardware: bool,
    message: Option<&'static str>,
}

/// Opens the file and the decoders that it needs. A stream that cannot be decoded is left out.
fn open(path: &Path, device: &ID3D11Device) -> Result<Opened, String> {
    let (mut media, mut info) = Media::open(path)?;
    let format = audio::default_format();
    let mut hardware = false;
    let mut message = None;

    if info.has_audio && !media.open_audio(format) {
        info.has_audio = false;
        message = Some("The sound cannot be played");
    }

    if info.has_video {
        match media.open_video(Some(device)) {
            Some(on_the_card) => hardware = on_the_card,
            None => {
                info.has_video = false;
                message = Some("The picture cannot be played");
            }
        }
    }

    if !info.has_video && !info.has_audio {
        return Err("No decoder can play this file".into());
    }

    Ok(Opened {
        media,
        info,
        format,
        hardware,
        message,
    })
}

fn decode_file(shared: &Shared, path: &Path, device: &ID3D11Device) {
    // The sound format is asked through COM. A second initialization of a new thread cannot fail.
    // SAFETY: called once on this thread, before any COM object is used.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok() };

    let Opened {
        mut media,
        info,
        format,
        hardware,
        message,
    } = match open(path, device) {
        Ok(opened) => opened,
        Err(message) => return fail(shared, message),
    };

    {
        let mut state = shared.state();
        let position = state.clock.time;
        state.sound = SoundRing::new(format);
        state.sound.reset(position);
        state.info = Some(info);
        state.hardware = hardware;
        state.message = message.map(String::from);
    }

    shared.wake_all();

    // Pictures before this time are decoded after a seek only to reach the target.
    let mut skip_before = 0.0;
    let mut skipped: Option<Picture> = None;

    loop {
        let (serial, seek, next) = {
            let mut state = shared.state();

            if state.quit {
                return;
            }

            (state.serial, state.seek.take(), wanted(&state, info))
        };

        if let Some(target) = seek {
            media.seek(target);
            skip_before = target - info.frame_duration / 2.0;
            skipped = None;
            continue;
        }

        match next {
            Wanted::Sound => {
                let result = media.next_sound(format.channels);
                let mut state = shared.state();

                if state.serial != serial {
                    continue;
                }

                match result {
                    Next::Data(sound) => {
                        let frames = sound.samples.len() / usize::from(format.channels);
                        let end = sound.time + frames as f64 / f64::from(format.rate);
                        state.end_time = state.end_time.max(end);
                        state.sound.push(sound.time, sound.samples);
                        state.video_blocked = false;
                    }
                    Next::End => state.audio_done = true,
                    Next::Blocked => state.audio_blocked = true,
                }
            }
            Wanted::Picture => {
                let result = media.next_picture();
                let mut state = shared.state();

                if state.serial != serial {
                    continue;
                }

                match result {
                    Next::Data(picture) => {
                        state.end_time = state.end_time.max(picture.time() + info.frame_duration);
                        state.audio_blocked = false;

                        if picture.time() < skip_before {
                            skipped = Some(picture);
                        } else {
                            skipped = None;
                            state.pictures.push_back(picture);
                        }
                    }
                    Next::End => {
                        state.video_done = true;
                        // A seek past the last picture still shows it.
                        state.pictures.extend(skipped.take());
                    }
                    Next::Blocked => state.video_blocked = true,
                }
            }
            Wanted::Nothing => {
                shared.decode_wake.wait(Duration::from_millis(100));
                continue;
            }
        }

        let mut state = shared.state();

        if media.damage() > 0 && state.message.is_none() {
            state.message = Some("Parts of this file are damaged".into());
        }

        state.update_ready();
        drop(state);
        shared.audio_wake.set();
        shared.render_wake.set();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(rate: u32, channels: u16) -> SoundRing {
        SoundRing::new(SoundFormat {
            rate,
            channels,
            channel_mask: 0,
        })
    }

    #[test]
    fn a_clock_moves_only_while_it_runs() {
        let mut clock = Clock::stopped(3.0);
        assert_eq!(clock.at(50_000_000), 3.0);

        clock.at = 10_000_000;
        clock.running = true;
        assert_eq!(clock.at(30_000_000), 5.0);
    }

    #[test]
    fn a_gap_in_the_sound_becomes_silence() {
        let mut ring = ring(100, 2);
        ring.reset(1.0);
        ring.push(1.5, &[1.0; 20]);

        assert_eq!(ring.frames(), 60);
        let mut out = [9.0; 102];
        assert_eq!(ring.pop(&mut out), 51);
        assert_eq!(out[99], 0.0);
        assert_eq!(out[100], 1.0);
        assert!((ring.front_time - 1.51).abs() < 1e-9);
    }

    #[test]
    fn sound_from_before_the_position_is_dropped() {
        let mut ring = ring(100, 2);
        ring.reset(1.0);
        ring.push(0.5, &[1.0; 80]);
        assert_eq!(ring.frames(), 0);

        ring.push(0.9, &[1.0; 40]);
        assert_eq!(ring.frames(), 10);
    }

    #[test]
    fn jitter_in_the_timestamps_is_ignored() {
        let mut ring = ring(1000, 1);
        ring.push(0.0, &[1.0; 100]);
        ring.push(0.101, &[1.0; 100]);
        ring.push(0.199, &[1.0; 100]);

        assert_eq!(ring.frames(), 300);
    }
}
