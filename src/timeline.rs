//! The recorded sound, and readers that follow it at a chosen distance.
//!
//! Every headphone runs on its own clock, slightly faster or slower than the PC's. A reader
//! measures how far behind the recording it is and changes its speed by a tiny amount to stay at
//! the right distance, so two headphones cannot drift apart.

use crate::device::{CHANNELS, RATE};
use std::f64::consts::PI;
use std::sync::OnceLock;

const TAPS: usize = 32;
const PHASES: usize = 256;

/// Packets follow each other to within a fraction of a millisecond. A hole larger than this (5 ms)
/// means that sound was lost.
const LOST: f64 = RATE as f64 * 0.005;

/// The last few seconds of recorded sound. Positions count frames since the start.
pub struct Timeline {
    samples: Vec<f32>,
    capacity: u64,
    written: u64,
    /// A frame and the moment it was recorded.
    stamp: (u64, u64),
}

impl Default for Timeline {
    fn default() -> Self {
        let capacity = RATE as u64 * 4;
        Self {
            samples: vec![0.0; capacity as usize * CHANNELS],
            capacity,
            written: 0,
            stamp: (0, 0),
        }
    }
}

impl Timeline {
    /// Adds a packet whose first frame was recorded at `time`, in units of 100 ns. Sound that was
    /// lost before it becomes silence, so that everything after it stays in its place.
    pub fn push(&mut self, samples: &[f32], time: u64) {
        let lost = self.live(time) - self.written as f64;
        if self.written > 0 && lost > LOST {
            for _ in 0..(lost.round() as u64).min(self.capacity) {
                self.append(&[0.0; CHANNELS]);
            }
        }
        self.stamp = (self.written, time);
        for frame in samples.chunks_exact(CHANNELS) {
            self.append(frame);
        }
    }

    fn append(&mut self, frame: &[f32]) {
        let at = (self.written % self.capacity) as usize * CHANNELS;
        self.samples[at..at + CHANNELS].copy_from_slice(frame);
        self.written += 1;
    }

    pub fn written(&self) -> u64 {
        self.written
    }

    /// The frame being recorded at `time`. Packets arrive every 10 ms, so counting what has arrived
    /// would be wrong by up to that much, differently for each headphone.
    pub fn live(&self, time: u64) -> f64 {
        let (frame, stamped) = self.stamp;
        frame as f64 + (time as f64 - stamped as f64) * RATE as f64 / 1e7
    }

    /// A frame, or silence when it is not recorded yet or already overwritten.
    fn frame(&self, position: i64) -> [f32; CHANNELS] {
        let known = position >= 0
            && (position as u64) < self.written
            && self.written - position as u64 <= self.capacity;
        if !known {
            return [0.0; CHANNELS];
        }
        let at = (position as u64 % self.capacity) as usize * CHANNELS;
        [self.samples[at], self.samples[at + 1]]
    }

    /// The sound between two frames, by windowed-sinc interpolation.
    fn between(&self, position: f64) -> [f32; CHANNELS] {
        let table = kernel();
        let whole = position.floor();
        let phase = (position - whole) * PHASES as f64;
        let row = phase as usize;
        let blend = (phase - row as f64) as f32;
        let (low, high) = (&table[row], &table[row + 1]);
        let first = whole as i64 - (TAPS as i64 / 2 - 1);
        let mut out = [0.0; CHANNELS];
        for tap in 0..TAPS {
            let weight = low[tap] + (high[tap] - low[tap]) * blend;
            let frame = self.frame(first + tap as i64);
            out[0] += frame[0] * weight;
            out[1] += frame[1] * weight;
        }
        out
    }
}

fn kernel() -> &'static Vec<[f32; TAPS]> {
    static KERNEL: OnceLock<Vec<[f32; TAPS]>> = OnceLock::new();
    KERNEL.get_or_init(|| {
        let half = TAPS as f64 / 2.0;
        (0..=PHASES)
            .map(|phase| {
                let shift = phase as f64 / PHASES as f64;
                let raw: [f64; TAPS] = std::array::from_fn(|tap| {
                    let x = tap as f64 - (half - 1.0) - shift;
                    let sinc = if x.abs() < 1e-9 {
                        1.0
                    } else {
                        (PI * x).sin() / (PI * x)
                    };
                    let w = (x / half).clamp(-1.0, 1.0) * PI;
                    // Blackman window
                    sinc * (0.42 + 0.5 * w.cos() + 0.08 * (2.0 * w).cos())
                });
                let sum: f64 = raw.iter().sum();
                raw.map(|weight| (weight / sum) as f32)
            })
            .collect()
    })
}

/// Speed change per frame of error: an error fades with a time constant of about five seconds.
const PULL: f64 = 0.2 / RATE as f64;
/// Half a percent at most, too little to hear as a change of pitch.
const MAX_PULL: f64 = 0.005;
/// Beyond this error, jump to the right place instead of catching up slowly.
const JUMP: f64 = RATE as f64 * 0.06;

/// A lasting error this large (2 ms) is not a clock difference: the device's queue has changed, as
/// Bluetooth ones do in their first seconds. The reader then settles again.
const SLIP: f64 = RATE as f64 * 0.002;

/// A device's queue takes a moment to settle after opening. The reader ignores the first part, then
/// averages its error over the rest and corrects it in one go.
const SETTLE_IGNORE: usize = RATE as usize / 4;
const SETTLE_END: usize = RATE as usize * 5 / 4;

#[derive(Default)]
pub struct Reader {
    position: f64,
    error: f64,
    distance: f64,
    started: bool,
    /// Frames played since the last start, up to the end of the settling time.
    settled: usize,
}

impl Reader {
    /// Fills `out` with the sound that lies `distance` frames behind `live`: the frame being
    /// recorded when the start of `out` will be heard.
    pub fn read(&mut self, timeline: &Timeline, live: f64, distance: f64, out: &mut [f32]) {
        let frames = out.len() / CHANNELS;
        let old_distance = std::mem::replace(&mut self.distance, distance);
        let error = live - old_distance - self.position;

        if !self.started || error.abs() > JUMP {
            let target = live - distance;
            self.jump(timeline, target, out);
            self.started = true;
            self.settled = 0;
            self.error = 0.0;
            return;
        }
        if distance != old_distance {
            self.jump(timeline, self.position + old_distance - distance, out);
            return;
        }
        if self.settled < SETTLE_END {
            self.settled += frames;
            if self.settled > SETTLE_IGNORE {
                let measured = (self.settled - SETTLE_IGNORE) as f64;
                self.error += (error - self.error) * (frames as f64 / measured).min(1.0);
            }
            if self.settled >= SETTLE_END {
                self.jump(timeline, self.position + self.error, out);
                self.error = 0.0;
                return;
            }
            self.advance(timeline, 0.0, out);
            return;
        }

        // Sound arrives in packets, so one measurement jumps around. Only the average counts.
        let weight = (frames as f64 / (RATE as f64 * 0.5)).min(1.0);
        self.error += (error - self.error) * weight;
        if self.error.abs() > SLIP {
            self.settled = 0;
            self.error = 0.0;
            self.advance(timeline, 0.0, out);
            return;
        }
        let speed = (self.error * PULL).clamp(-MAX_PULL, MAX_PULL);
        self.advance(timeline, speed, out);
    }

    fn advance(&mut self, timeline: &Timeline, speed: f64, out: &mut [f32]) {
        for frame in out.chunks_exact_mut(CHANNELS) {
            frame.copy_from_slice(&timeline.between(self.position));
            self.position += 1.0 + speed;
        }
    }

    /// Continues from `target`, fading over from the old place so that the jump does not click.
    fn jump(&mut self, timeline: &Timeline, target: f64, out: &mut [f32]) {
        let frames = out.len() / CHANNELS;
        let old = self.started.then_some(self.position);
        for (index, frame) in out.chunks_exact_mut(CHANNELS).enumerate() {
            let mix = (index + 1) as f32 / frames as f32;
            let new = timeline.between(target + index as f64);
            let old = old.map_or([0.0; CHANNELS], |p| timeline.between(p + index as f64));
            for channel in 0..CHANNELS {
                frame[channel] = old[channel] + (new[channel] - old[channel]) * mix;
            }
        }
        self.position = target + frames as f64;
    }

    /// Whether the last sound was needed before it was recorded, which leaves a gap.
    pub fn starved(&self, timeline: &Timeline) -> bool {
        self.position + TAPS as f64 / 2.0 > timeline.written() as f64
    }

    /// How far from its place the reader is, in frames.
    pub fn error(&self) -> f64 {
        self.error
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs a headphone whose clock is off by `ppm` for `seconds`. Returns what it played and the
    /// error at each step.
    fn simulate(ppm: f64, seconds: usize, hz: f64) -> (Vec<f32>, Vec<f64>) {
        let (mut timeline, mut reader) = (Timeline::default(), Reader::default());
        let (mut played, mut errors) = (Vec::new(), Vec::new());
        let (mut sent, mut due) = (0usize, 0.0);
        for _ in 0..seconds * 100 {
            let packet: Vec<f32> = (0..480)
                .flat_map(|i| {
                    let s = (2.0 * PI * hz * (sent + i) as f64 / RATE as f64).sin() as f32 * 0.5;
                    [s, s]
                })
                .collect();
            sent += 480;
            timeline.push(&packet, 0);
            due += 480.0 * (1.0 + ppm * 1e-6);
            let frames = due as usize;
            due -= frames as f64;
            let mut out = vec![0.0; frames * CHANNELS];
            reader.read(&timeline, timeline.written() as f64, 3360.0, &mut out);
            played.extend(out.iter().step_by(CHANNELS));
            errors.push(reader.error());
        }
        (played, errors)
    }

    #[test]
    fn stays_in_place_when_clocks_differ() {
        for ppm in [-300.0, 0.0, 300.0] {
            let (_, errors) = simulate(ppm, 60, 440.0);
            let last = errors.last().unwrap().abs();
            // Uncorrected, 300 ppm over a minute would be 864 frames, or 18 ms.
            assert!(last < 96.0, "{ppm} ppm: {last} frames off");
        }
    }

    #[test]
    fn keeps_the_sound_clean() {
        for hz in [440.0, 10_000.0] {
            let (played, _) = simulate(200.0, 20, hz);
            let tail = &played[played.len() - 4800..];
            // Fit the best sine near the tone; what is left over is noise and distortion.
            let mut best = f64::MAX;
            for step in -400..=400 {
                let w = 2.0 * PI * hz * (1.0 + step as f64 * 1e-6) / RATE as f64;
                let (mut ss, mut cc, mut sc, mut ys, mut yc, mut yy) = (0., 0., 0., 0., 0., 0.);
                for (i, &y) in tail.iter().enumerate() {
                    let ((s, c), y) = ((w * i as f64).sin_cos(), y as f64);
                    ss += s * s;
                    cc += c * c;
                    sc += s * c;
                    ys += y * s;
                    yc += y * c;
                    yy += y * y;
                }
                let det = ss * cc - sc * sc;
                let (a, b) = ((ys * cc - yc * sc) / det, (yc * ss - ys * sc) / det);
                best = best.min((yy - a * ys - b * yc) / yy);
            }
            let db = 10.0 * best.log10();
            println!("{hz} Hz: residue {db:.0} dB");
            assert!(db < -60.0, "{hz} Hz: residue {db:.1} dB");
        }
    }

    #[test]
    fn recovers_quickly_when_the_queue_changes() {
        let (mut timeline, mut reader) = (Timeline::default(), Reader::default());
        let mut out = vec![0.0; 480 * CHANNELS];
        for step in 0..500 {
            timeline.push(&vec![0.1; 480 * CHANNELS], 0);
            // After three seconds, the device holds 20 ms more than before.
            let queued = if step < 300 { 0.0 } else { 960.0 };
            let live = timeline.written() as f64 + queued;
            reader.read(&timeline, live, 6000.0, &mut out);
            let off = live - 6000.0 + 480.0 - reader.position;
            assert!(
                step < 450 || off.abs() < 48.0,
                "step {step}: {off} frames off"
            );
        }
    }

    /// Loses `lost` ms of recording after five seconds. Returns how many ms are silent from then on,
    /// and how many repeat the sound from before.
    fn lose(lost: u64, delay_ms: f64) -> (usize, usize) {
        let (mut timeline, mut reader) = (Timeline::default(), Reader::default());
        let (mut next, mut silent, mut repeated) = (0, 0, 0);
        let mut out = vec![0.0; 480 * CHANNELS];
        for step in 0..1000 {
            // The least favourable moment: each packet is there 10.6 ms ahead, and needed just then.
            let now = 109.3 + step as f64 * 10.0;
            while next as f64 - 10.6 <= now {
                if !(5000..5000 + lost).contains(&next) {
                    let sound = if next < 5000 { 0.1 } else { 0.2 };
                    timeline.push(&vec![sound; 480 * CHANNELS], next * 10_000);
                }
                next += 10;
            }
            let live = timeline.live((now * 1e4) as u64);
            reader.read(&timeline, live, delay_ms * 48.0, &mut out);
            for (ms, frame) in out.iter().step_by(48 * CHANNELS).enumerate() {
                let sent = now + ms as f64 - delay_ms;
                silent += (sent > 4900.0 && frame.abs() < 0.05) as usize;
                repeated += (sent > 5020.0 && (frame - 0.1).abs() < 0.02) as usize;
            }
        }
        (silent, repeated)
    }

    #[test]
    fn lost_sound_leaves_only_its_own_gap() {
        for lost in [0, 10, 30, 200, 1000] {
            for delay_ms in [0.0, 165.0] {
                let (silent, repeated) = lose(lost, delay_ms);
                println!("{lost} ms lost, delay {delay_ms}: {silent} silent, {repeated} repeated");
                assert!(silent.abs_diff(lost as usize) <= 3, "{silent} ms silent");
                assert!(repeated <= 3, "{repeated} ms repeated");
            }
        }
    }

    #[test]
    fn a_new_delay_applies_at_once() {
        let mut timeline = Timeline::default();
        timeline.push(&vec![0.1; 48_000 * CHANNELS], 0);
        let mut reader = Reader::default();
        let mut out = vec![0.0; 480 * CHANNELS];
        reader.read(&timeline, 48_000.0, 3000.0, &mut out);
        timeline.push(&vec![0.1; 480 * CHANNELS], 0);
        reader.read(&timeline, 48_480.0, 9000.0, &mut out);
        assert_eq!(reader.position, 48_480.0 - 9000.0 + 480.0);
    }
}
