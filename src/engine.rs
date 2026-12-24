//! The running part: one thread records the source, one plays on each headphone, and one keeps
//! the Windows default output on the source.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::device::{self, CHANNELS, Player, RATE, Recorder};
use crate::timeline::{Reader, Timeline};
use windows::Win32::System::Threading::AvSetMmThreadCharacteristicsW;
use windows_core::{Result, w};

/// The usual time between recording and playing, before any extra delay. Even 0 leaves a small
/// reserve, see `queue_ms`.
pub const MARGIN_MS: f32 = 0.0;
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
    pub id: String,
    pub delay_ms: Shared,
    pub volume: Shared,
    /// The loudest recent sample, for the level bar.
    pub level: Shared,
    pub playing: AtomicBool,
    /// How many times the headphone was opened, to notice reconnections.
    pub opened: AtomicU32,
    /// How many blocks came too late, from the recording or to the device.
    pub gaps: AtomicU32,
    stop: AtomicBool,
}

#[derive(Default)]
pub struct State {
    outputs: Mutex<Vec<Arc<Output>>>,
    /// Set while Windows plays to some other device, which the user or Windows itself chose.
    pub bypassed: AtomicBool,
    pub recording: AtomicBool,
    /// Plays a click every second, to set the delays by ear.
    pub clicks: AtomicBool,
    /// The time between recording and playing, before any extra delay.
    pub margin_ms: Shared,
    timeline: Mutex<Timeline>,
    stop: AtomicBool,
}

impl State {
    pub fn output(&self, id: &str) -> Option<Arc<Output>> {
        let outputs = self.outputs.lock().unwrap();
        outputs.iter().find(|output| output.id == id).cloned()
    }

    /// The gaps on all outputs together.
    pub fn gaps(&self) -> u32 {
        let outputs = self.outputs.lock().unwrap();
        outputs.iter().map(|output| output.gaps.load(Relaxed)).sum()
    }

    pub fn clear_gaps(&self) {
        for output in self.outputs.lock().unwrap().iter() {
            output.gaps.store(0, Relaxed);
        }
    }

    /// Whether the sound goes all the way from the source to at least one headphone.
    pub fn ready(&self) -> bool {
        let outputs = self.outputs.lock().unwrap();
        self.recording.load(Relaxed) && outputs.iter().any(|output| output.playing.load(Relaxed))
    }
}

pub struct Engine {
    pub state: Arc<State>,
    threads: Vec<JoinHandle<()>>,
}

impl Engine {
    /// Starts recording `source`. Nothing plays until `set_outputs`. With `previous` set, Windows is
    /// switched to the source once a headphone plays, and back to `previous` when the engine stops.
    pub fn start(source: &str, previous: Option<String>) -> Self {
        let mut engine = Self {
            state: Arc::default(),
            threads: Vec::new(),
        };
        engine.state.margin_ms.set(MARGIN_MS);
        let id = source.to_string();
        engine.spawn(move |state| retry(&[&state.stop], &state.recording, || record(state, &id)));
        // A device with nothing to play stops, and the recording with it. Silence keeps it going.
        let id = source.to_string();
        engine.spawn(move |state| {
            retry(&[&state.stop], &AtomicBool::new(false), || {
                let player = Player::open(&id)?;
                while !state.stop.load(Relaxed) {
                    player.play(|out, _| out.fill(0.0))?;
                }
                Ok(())
            });
        });
        if let Some(previous) = previous {
            let source = source.to_string();
            engine.spawn(move |state| hold_default(state, &source, &previous));
        }
        engine
    }

    fn spawn(&mut self, work: impl FnOnce(&State) + Send + 'static) {
        let state = self.state.clone();
        self.threads.push(thread::spawn(move || {
            device::init_com();
            work(&state);
        }));
    }

    /// Plays on exactly these devices: new ones join, missing ones stop, and the others go on
    /// undisturbed. New ones stay silent until their volume is set.
    pub fn set_outputs(&mut self, ids: &[&str]) {
        let state = self.state.clone();
        let mut outputs = state.outputs.lock().unwrap();
        outputs.retain(|output| {
            let keep = ids.contains(&output.id.as_str());
            if !keep {
                output.stop.store(true, Relaxed);
            }
            keep
        });
        for id in ids {
            if outputs.iter().any(|output| output.id == *id) {
                continue;
            }
            let output = Arc::new(Output {
                id: id.to_string(),
                ..Default::default()
            });
            outputs.push(output.clone());
            self.spawn(move |state| {
                retry(&[&state.stop, &output.stop], &output.playing, || {
                    play(state, &output)
                });
            });
        }
        self.threads.retain(|thread| !thread.is_finished());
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

fn stopped(stops: &[&AtomicBool]) -> bool {
    stops.iter().any(|stop| stop.load(Relaxed))
}

/// Waits for a second, or until one of `stops` is set.
fn pause(stops: &[&AtomicBool]) {
    for _ in 0..20 {
        if !stopped(stops) {
            thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Runs `work` again after a failure, such as a headphone that is switched off, until one of
/// `stops` is set.
fn retry(stops: &[&AtomicBool], running: &AtomicBool, mut work: impl FnMut() -> Result<()>) {
    unsafe {
        let _ = AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut 0);
    }
    while !stopped(stops) {
        let _ = work();
        running.store(false, Relaxed);
        pause(stops);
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

/// Windows plays 10 ms at a time, and hands over each recording at least that long before it is heard.
const PERIOD_MS: f32 = 10.0;

/// How much sound to queue on the device: half of the reserve. The other half covers late recordings.
fn queue_ms(margin_ms: f32) -> f32 {
    ((margin_ms + PERIOD_MS) / 2.0).max(PERIOD_MS)
}

/// Replaces the sound with a short tick at the start of every second.
fn add_clicks(samples: &mut [f32], start: u64) {
    for (index, frame) in samples.chunks_exact_mut(CHANNELS).enumerate() {
        let at = ((start + index as u64) % RATE as u64) as f32 / RATE as f32;
        let tick = (at * 1500.0 * std::f32::consts::TAU).sin() * (-at * 250.0).exp() * 0.5;
        frame.fill(if at < 0.04 { tick } else { 0.0 });
    }
}

fn play(state: &State, output: &Output) -> Result<()> {
    let player = Player::open(&output.id)?;
    let mut reader = Reader::default();
    let mut volume = 0.0;
    // Until when the queued sound lasts.
    let mut lasts: Option<Instant> = None;
    output.opened.fetch_add(1, Relaxed);
    output.playing.store(true, Relaxed);
    while !stopped(&[&state.stop, &output.stop]) {
        let margin = state.margin_ms.get();
        let ahead = (queue_ms(margin) * RATE as f32 / 1000.0) as u32;
        player.play_ahead(ahead, |out, queued| {
            let delay = margin + output.delay_ms.get().clamp(0.0, MAX_DELAY_MS);
            let distance = (delay * RATE as f32 / 1000.0) as f64;
            {
                let timeline = state.timeline.lock().unwrap();
                let live = timeline.live(device::now()) + queued as f64;
                reader.read(&timeline, live, distance, out);
                let now = Instant::now();
                let ran_out = lasts.is_some_and(|end| now > end);
                let left = (queued + out.len() / CHANNELS) as f32 / RATE as f32;
                lasts = Some(now + Duration::from_secs_f32(left + PERIOD_MS / 1000.0));
                // Without a recording there is nothing to be late with.
                let recording = state.recording.load(Relaxed);
                if recording && (ran_out || reader.starved(&timeline)) {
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
fn hold_default(state: &State, source: &str, previous: &str) {
    // Until a headphone plays, switching would only silence the PC.
    while !state.ready() {
        if state.stop.load(Relaxed) {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = device::set_default(source);
    while !state.stop.load(Relaxed) {
        pause(&[&state.stop]);
        let Ok(mut now) = device::default_id() else {
            continue;
        };
        if state.output(&now).is_some() && device::set_default(source).is_ok() {
            now = source.to_string();
        }
        state.bypassed.store(now != source, Relaxed);
    }
    let _ = device::leave(source, Some(previous));
}
