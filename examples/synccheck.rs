//! Measures the whole path on real devices: plays very quiet noise on a source, lets the engine
//! copy it to the outputs, records those, and compares when the noise came out of each.
//! The last output joins after two seconds. Halfway, it gets 200 ms more delay. The first one
//! leaves near the end. The Windows default output is not changed.
//! `cargo run --release --example synccheck -- SECONDS SOURCE OUTPUT...`

use sharesound::device::{self, Player, RATE, Recorder};
use sharesound::engine::Engine;
use std::sync::atomic::Ordering::Relaxed;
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
    let seconds: usize = args[0].parse().expect("SECONDS first");
    let devices = device::list()?;
    let find = |n: &String| devices.iter().find(|d| d.connected && d.name.contains(n));
    let ids: Vec<&str> = args[1..]
        .iter()
        .map(|n| find(n).expect("no such device").id.as_str())
        .collect();
    let (source, outputs) = (ids[0], &ids[1..]);
    let last = outputs.len() - 1;

    let mut engine = Engine::start(source, None);
    let player = Player::open(source)?;
    let recorders: Vec<Recorder> = ids
        .iter()
        .map(|id| Recorder::open(id))
        .collect::<Result<_, _>>()?;
    let mut tracks: Vec<Track> = ids.iter().map(|_| Track::default()).collect();
    let mut seed = 1u32;
    let start = Instant::now();
    let total = Duration::from_secs(seconds as u64);
    while start.elapsed() < total {
        let time = start.elapsed();
        let from = (time > total - Duration::from_secs(1) && last > 0) as usize;
        let to = if time > Duration::from_secs(2) || last == 0 {
            last + 1
        } else {
            last
        };
        engine.set_outputs(&outputs[from..to]);
        for (index, id) in outputs.iter().enumerate() {
            if let Some(output) = engine.state.output(id) {
                output.volume.set(1.0);
                output.delay_ms.set(if index == last && time > total / 2 {
                    200.0
                } else {
                    0.0
                });
            }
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
    for (name, id) in args[2..].iter().zip(outputs) {
        match engine.state.output(id) {
            Some(o) => println!(
                "{name}: playing {}, gaps {}",
                o.playing.load(Relaxed),
                o.gaps.load(Relaxed)
            ),
            None => println!("{name}: left"),
        }
    }
    drop(engine);

    println!("latency in ms (match), one column per output");
    let steps: Vec<usize> = (1..seconds - 3).step_by((seconds / 6).max(1)).collect();
    let rows: Vec<String> = std::thread::scope(|scope| {
        let jobs: Vec<_> = steps
            .iter()
            .map(|&second| {
                let tracks = &tracks;
                scope.spawn(move || {
                    let at = second * RATE as usize;
                    let needle = &tracks[0].samples[at..at + WINDOW];
                    let sent = tracks[0].time(at);
                    let cells = tracks[1..].iter().map(|track| {
                        let from = track.frame_at(sent);
                        let hay = &track.samples[from..(from + 48_000).min(track.samples.len())];
                        let (offset, quality) = locate(needle, hay);
                        format!("{:9.2} ({quality:.3})", track.time(from + offset) - sent)
                    });
                    format!("{second:4} s {}", cells.collect::<Vec<_>>().join(" "))
                })
            })
            .collect();
        jobs.into_iter().map(|job| job.join().unwrap()).collect()
    });
    rows.iter().for_each(|row| println!("{row}"));
    Ok(())
}
