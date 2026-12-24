//! Measures the whole path on real devices: plays very quiet noise on a source, lets the engine
//! copy it to two outputs, records those, and compares when the noise came out of each.
//! The Windows default output is not changed.
//! `cargo run --release --example synccheck -- SOURCE OUTPUT1 OUTPUT2 [seconds]`

use sharesound::device::{self, Player, RATE, Recorder};
use sharesound::engine::{Engine, State};
use std::sync::Arc;
use std::time::{Duration, Instant};

const WINDOW: usize = 9600;

#[derive(Default)]
struct Track {
    samples: Vec<f32>,
    /// The first frame and the time in ms of each packet.
    stamps: Vec<(usize, f64)>,
}

impl Track {
    fn time(&self, frame: usize) -> f64 {
        let packet = self.stamps.partition_point(|s| s.0 <= frame).max(1) - 1;
        let (first, time) = self.stamps[packet];
        time + (frame as f64 - first as f64) / RATE as f64 * 1e3
    }

    fn frame_at(&self, time: f64) -> usize {
        self.stamps[self
            .stamps
            .partition_point(|s| s.1 < time)
            .min(self.stamps.len() - 1)]
        .0
    }
}

/// Where `needle` occurs in `hay`, and how clearly (1 is a perfect match).
fn locate(needle: &[f32], hay: &[f32]) -> (usize, f32) {
    let energy = |s: &[f32]| s.iter().map(|x| x * x).sum::<f32>();
    let own = energy(needle);
    let scores: Vec<f32> = (0..hay.len() - needle.len())
        .map(|at| {
            let part = &hay[at..at + needle.len()];
            let dot: f32 = needle.iter().zip(part).map(|(a, b)| a * b).sum();
            dot / (own * energy(part)).sqrt().max(1e-20)
        })
        .collect();
    let best = (0..scores.len())
        .max_by(|&a, &b| scores[a].total_cmp(&scores[b]))
        .unwrap();
    // A copy that lies between two samples spreads its match over the neighbouring shifts.
    let around = best.saturating_sub(16)..(best + 17).min(scores.len());
    (best, energy(&scores[around]).sqrt())
}

fn main() -> windows_core::Result<()> {
    device::init_com();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let seconds: usize = args.get(3).map_or(40, |s| s.parse().unwrap());
    let devices = device::list()?;
    let ids: Vec<String> = args[..3]
        .iter()
        .map(|n| {
            devices
                .iter()
                .find(|d| d.connected && d.name.contains(n))
                .expect("no such device")
                .id
                .clone()
        })
        .collect();

    let state = Arc::new(State::default());
    state.outputs.iter().for_each(|o| o.volume.set(1.0));
    // With the same output given twice, only the first copy is heard.
    if ids[1] == ids[2] {
        state.outputs[1].volume.set(0.0);
    }
    let engine = Engine::start(&ids[0], [&ids[1], &ids[2]], state.clone(), None);
    let player = Player::open(&ids[0])?;
    let recorders: Vec<Recorder> = ids
        .iter()
        .map(|id| Recorder::open(id))
        .collect::<Result<_, _>>()?;
    let mut tracks: [Track; 3] = Default::default();
    let mut seed = 1u32;
    let start = Instant::now();
    let total = Duration::from_secs(seconds as u64);
    while start.elapsed() < total {
        // Halfway, delay the second output by 200 ms.
        if start.elapsed() > total / 2 {
            state.outputs[1].delay_ms.set(200.0);
        }
        player.play(|out, _| {
            for frame in out.chunks_exact_mut(2) {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                frame.fill(((seed >> 16) as f32 / 32768.0 - 1.0) * 0.002);
            }
        })?;
        for (recorder, track) in recorders.iter().zip(&mut tracks) {
            recorder.record(|samples, time| {
                track.stamps.push((track.samples.len(), time as f64 / 1e4));
                track.samples.extend(samples.iter().step_by(2));
            })?;
        }
    }
    drop(engine);
    let gaps = [0, 1].map(|i| {
        state.outputs[i]
            .gaps
            .load(std::sync::atomic::Ordering::Relaxed)
    });
    println!("gaps: {gaps:?}");
    println!("  time   out1 latency  out2 latency  difference   match");
    let steps: Vec<usize> = (2..seconds - 3).step_by((seconds / 6).max(1)).collect();
    let rows: Vec<String> = std::thread::scope(|scope| {
        let jobs: Vec<_> = steps
            .iter()
            .map(|&second| {
                let tracks = &tracks;
                scope.spawn(move || {
                    let at = second * RATE as usize;
                    let needle = &tracks[0].samples[at..at + WINDOW];
                    let sent = tracks[0].time(at);
                    let found: Vec<(f64, f32)> = tracks[1..]
                        .iter()
                        .map(|track| {
                            let from = track.frame_at(sent);
                            let hay =
                                &track.samples[from..(from + 48_000).min(track.samples.len())];
                            let (offset, quality) = locate(needle, hay);
                            (track.time(from + offset) - sent, quality)
                        })
                        .collect();
                    format!(
                        "{second:4} s   {:9.2} ms  {:9.2} ms  {:7.2} ms   {:.3} {:.3}",
                        found[0].0,
                        found[1].0,
                        found[1].0 - found[0].0,
                        found[0].1,
                        found[1].1
                    )
                })
            })
            .collect();
        jobs.into_iter().map(|job| job.join().unwrap()).collect()
    });
    rows.iter().for_each(|row| println!("{row}"));
    Ok(())
}
