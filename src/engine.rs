//! The running part: one thread records the source, one plays on each headphone, and one keeps
//! the Windows default output on the source.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::device::{self, CHANNELS, Player, RATE, Recorder};
use crate::timeline::{Reader, Timeline};
use windows::Win32::System::Threading::AvSetMmThreadCharacteristicsW;
use windows_core::{Result, w};

/// The time between recording and playing, before any extra delay. It covers the device buffer
/// (40 ms) and late packets.
const BASE_MS: f32 = 70.0;
pub const MAX_DELAY_MS: f32 = 500.0;

/// A number that the window and the audio threads share.
#[derive(Default)]
pub struct Shared(AtomicU32);

impl Shared {
    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Relaxed))
    }
    pub fn set(&self, value: f32) {
        self.0.store(value.to_bits(), Relaxed);
    }
}

#[derive(Default)]
pub struct Output {
    pub delay_ms: Shared,
    pub volume: Shared,
    /// The loudest recent sample, for the level bar.
    pub level: Shared,
    pub playing: AtomicBool,
    /// How many times the headphone was opened, to notice reconnections.
    pub opened: AtomicU32,
    /// How many blocks came too late from the recording.
    pub gaps: AtomicU32,
}

#[derive(Default)]
pub struct State {
    pub outputs: [Output; 2],
    pub recording: AtomicBool,
    /// Plays a click every second, to set the delays by ear.
    pub clicks: AtomicBool,
    timeline: Mutex<Timeline>,
    stop: AtomicBool,
}

pub struct Engine {
    pub state: Arc<State>,
    threads: Vec<JoinHandle<()>>,
}

impl Engine {
    /// Starts playing `source` on both `outputs`. With `previous` set, Windows is switched to the
    /// source, and back to `previous` when the engine stops.
    pub fn start(
        source: &str,
        outputs: [&str; 2],
        state: Arc<State>,
        previous: Option<String>,
    ) -> Self {
        let mut threads = Vec::new();
        let mut spawn = |work: Box<dyn FnOnce(&State) + Send>| {
            let state = state.clone();
            threads.push(thread::spawn(move || {
                device::init_com();
                work(&state);
            }));
        };

        let id = source.to_string();
        spawn(Box::new(move |state| {
            retry(state, &state.recording, || record(state, &id));
        }));
        // A device with nothing to play stops, and the recording with it. Silence keeps it going.
        let id = source.to_string();
        spawn(Box::new(move |state| {
            retry(state, &AtomicBool::new(false), || {
                let player = Player::open(&id)?;
                while !state.stop.load(Relaxed) {
                    player.play(|out, _| out.fill(0.0))?;
                }
                Ok(())
            });
        }));
        for (index, id) in outputs.into_iter().enumerate() {
            let id = id.to_string();
            spawn(Box::new(move |state| {
                let output = &state.outputs[index];
                retry(state, &output.playing, || play(state, output, &id));
                output.level.set(0.0);
            }));
        }
        if let Some(previous) = previous {
            let source = source.to_string();
            let outputs = outputs.map(str::to_string);
            spawn(Box::new(move |state| {
                hold_default(state, &source, &outputs, &previous)
            }));
        }
        Self { state, threads }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.state.stop.store(true, Relaxed);
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

fn pause(state: &State, time: Duration) {
    let step = Duration::from_millis(50);
    let mut left = time;
    while !left.is_zero() && !state.stop.load(Relaxed) {
        thread::sleep(step.min(left));
        left = left.saturating_sub(step);
    }
}

/// Runs `work` again after a failure, such as a headphone that is switched off, until the end.
fn retry(state: &State, running: &AtomicBool, mut work: impl FnMut() -> Result<()>) {
    unsafe {
        let _ = AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut 0);
    }
    while !state.stop.load(Relaxed) {
        let _ = work();
        running.store(false, Relaxed);
        pause(state, Duration::from_secs(1));
    }
}

fn record(state: &State, id: &str) -> Result<()> {
    let recorder = Recorder::open(id)?;
    state.recording.store(true, Relaxed);
    let mut packet = Vec::new();
    while !state.stop.load(Relaxed) {
        recorder.record(|samples, time| {
            let mut timeline = state.timeline.lock().unwrap();
            if state.clicks.load(Relaxed) {
                packet.clear();
                packet.extend_from_slice(samples);
                add_clicks(&mut packet, timeline.written());
                timeline.push(&packet, time);
            } else {
                timeline.push(samples, time);
            }
        })?;
    }
    Ok(())
}

/// Replaces the sound with a short tick at the start of every second.
fn add_clicks(samples: &mut [f32], start: u64) {
    for (index, frame) in samples.chunks_exact_mut(CHANNELS).enumerate() {
        let at = ((start + index as u64) % RATE as u64) as f32 / RATE as f32;
        let tick = (at * 1500.0 * std::f32::consts::TAU).sin() * (-at * 250.0).exp() * 0.5;
        frame.fill(if at < 0.04 { tick } else { 0.0 });
    }
}

fn play(state: &State, output: &Output, id: &str) -> Result<()> {
    let player = Player::open(id)?;
    let mut reader = Reader::default();
    let mut volume = 0.0;
    output.opened.fetch_add(1, Relaxed);
    output.playing.store(true, Relaxed);
    while !state.stop.load(Relaxed) {
        player.play(|out, queued| {
            let delay = BASE_MS + output.delay_ms.get().clamp(0.0, MAX_DELAY_MS);
            let distance = (delay * RATE as f32 / 1000.0) as f64;
            {
                let timeline = state.timeline.lock().unwrap();
                let live = timeline.live(device::now()) + queued as f64;
                reader.read(&timeline, live, distance, out);
                if reader.starved(&timeline) {
                    output.gaps.fetch_add(1, Relaxed);
                }
            }

            // Slide to a new volume over the block, so that it does not crackle.
            let (from, to) = (volume, output.volume.get());
            let frames = (out.len() / CHANNELS) as f32;
            let mut peak = output.level.get() * 0.93;
            for (index, frame) in out.chunks_exact_mut(CHANNELS).enumerate() {
                let gain = from + (to - from) * (index + 1) as f32 / frames;
                for sample in frame {
                    *sample *= gain;
                    peak = peak.max(sample.abs());
                }
            }
            volume = to;
            output.level.set(peak);
        })?;
    }
    Ok(())
}

/// Windows moves its default output to a headphone as soon as it connects, which would bypass the
/// app. This moves it back to the source, but respects any other choice the user makes.
fn hold_default(state: &State, source: &str, outputs: &[String; 2], previous: &str) {
    let _ = device::set_default(source);
    while !state.stop.load(Relaxed) {
        pause(state, Duration::from_secs(1));
        if device::default_id().is_ok_and(|now| outputs.contains(&now)) {
            let _ = device::set_default(source);
        }
    }
    let _ = device::leave(source, Some(previous));
}
