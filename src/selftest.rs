//! `wren --self-test`: plays a file, seeks, and writes how far apart sound and picture were.

use crate::player::{Session, Shown};
use crate::sys::{self, SECOND};

/// The most that sound and picture may be apart, in milliseconds.
const LIMIT: f64 = 40.0;
/// How long a file may take to start before the test gives up.
const START_LIMIT: f64 = 20.0;

pub struct SelfTest {
    seconds: f64,
    seeks: u32,
    opened: i64,
    /// When the clock first ran.
    started: Option<i64>,
    last_step: i64,
    /// How long the clock has run.
    playing: f64,
    seeks_done: u32,
    seeking_since: Option<i64>,
    slowest_seek: f64,
    differences: Vec<f64>,
    from_display: usize,
    message: Option<String>,
}

impl SelfTest {
    pub fn new(seconds: f64, seeks: u32) -> SelfTest {
        let now = sys::now();

        SelfTest {
            seconds,
            seeks,
            opened: now,
            started: None,
            last_step: now,
            playing: 0.0,
            seeks_done: 0,
            seeking_since: None,
            slowest_seek: 0.0,
            differences: Vec::new(),
            from_display: 0,
            message: None,
        }
    }

    fn write_sync(&mut self, shown: Vec<Shown>) {
        let start = self.started.unwrap_or(self.opened);

        for picture in shown {
            let difference = (picture.picture - picture.sound) * 1000.0;
            self.differences.push(difference.abs());
            self.from_display += usize::from(picture.from_display);
            println!(
                "sync t={:.3} picture={:.3} sound={:.3} diff_ms={difference:.1} source={}",
                (picture.at - start) as f64 / SECOND,
                picture.picture,
                picture.sound,
                if picture.from_display {
                    "display"
                } else {
                    "present"
                },
            );
        }
    }

    /// Returns the exit code when the test is over.
    pub fn step(&mut self, session: &Session) -> Option<i32> {
        let now = sys::now();
        let elapsed = (now - self.last_step) as f64 / SECOND;
        self.last_step = now;

        let mut state = session.shared.state();
        let shown = state.shown.as_mut().map(std::mem::take).unwrap_or_default();
        let running = state.clock.running;
        let (info, ended, failed, message) =
            (state.info, state.ended, state.failed, state.message.clone());
        let (dropped, underruns, hardware) = (state.dropped, state.underruns, state.hardware);
        drop(state);

        if message != self.message {
            self.message = message;

            if let Some(text) = &self.message {
                println!("message text={text}");
            }
        }

        if failed {
            return Some(2);
        }

        if running {
            if self.started.is_none() {
                self.started = Some(now);

                if let Some(info) = info {
                    println!(
                        "open video={} audio={} decoder={}",
                        info.has_video,
                        info.has_audio,
                        if hardware {
                            "graphics-card"
                        } else {
                            "processor"
                        },
                    );
                }
            } else {
                self.playing += elapsed;
            }

            if let Some(since) = self.seeking_since.take() {
                let took = (now - since) as f64 / SECOND * 1000.0;
                self.slowest_seek = self.slowest_seek.max(took);
                println!("resumed n={} after_ms={took:.0}", self.seeks_done);
            }
        }

        self.write_sync(shown);

        let Some(start) = self.started else {
            let waited = (now - self.opened) as f64 / SECOND;

            // A file so short or so broken that it ends before the clock is seen to run.
            if ended {
                return Some(self.finish(session, dropped, underruns));
            }

            return (waited > START_LIMIT).then_some(2);
        };

        let since_start = (now - start) as f64 / SECOND;
        let spacing = self.seconds / f64::from(self.seeks + 1);

        if self.seeks_done < self.seeks && since_start >= spacing * f64::from(self.seeks_done + 1) {
            self.seeks_done += 1;
            // Steps of the golden ratio spread the targets over the file, forwards and back.
            let part = (f64::from(self.seeks_done) * 0.618_034).fract();
            let duration = info.and_then(|info| info.duration).unwrap_or(0.0);
            let target = part * (duration - spacing - 2.0).max(0.0);
            println!("seek n={} to={target:.3}", self.seeks_done);
            self.seeking_since = Some(now);
            session.seek_to(target);

            return None;
        }

        if since_start < self.seconds && !(ended && self.seeks_done == self.seeks) {
            return None;
        }

        Some(self.finish(session, dropped, underruns))
    }

    fn finish(&mut self, session: &Session, dropped: u32, underruns: u32) -> i32 {
        let state = session.shared.state();
        let info = state.info;
        let duration = info.and_then(|info| info.duration).unwrap_or(self.seconds);
        drop(state);

        self.differences.sort_by(f64::total_cmp);
        let count = self.differences.len();
        let at = |part: f64| {
            self.differences
                .get(((count as f64 * part) as usize).min(count.saturating_sub(1)))
                .copied()
                .unwrap_or(0.0)
        };
        let (median, high, worst) = (at(0.5), at(0.99), at(1.0));
        let has_video = info.is_some_and(|info| info.has_video);
        // Each seek stops the clock for a moment.
        let expected = (self.seconds.min(duration) - f64::from(self.seeks) * 0.5).max(0.0);

        // A player that stops or skips most pictures would otherwise pass with a small difference.
        let played = self.playing >= expected * 0.8;
        let shown = !has_video
            || info.is_some_and(|info| {
                count > 0 && count as f64 >= self.playing / info.frame_duration * 0.8
            });
        let passed = played && shown && worst <= LIMIT && self.seeks_done == self.seeks;

        println!(
            "summary playing_s={:.1} pictures={count} from_display={} dropped={dropped} \
             underruns={underruns} seeks={} slowest_seek_ms={:.0} median_ms={median:.1} \
             p99_ms={high:.1} max_ms={worst:.1} limit_ms={LIMIT} result={}",
            self.playing,
            self.from_display,
            self.seeks_done,
            self.slowest_seek,
            if passed { "pass" } else { "fail" },
        );

        i32::from(!passed)
    }
}
