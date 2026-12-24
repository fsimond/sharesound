//! Checks that a device's sound can be captured: plays a very quiet tone on it and records it back.
//! `cargo run --example probe -- "Realtek Digital Output"`

use sharesound::device::{self, Player, RATE, Recorder};
use std::time::{Duration, Instant};

fn main() -> windows_core::Result<()> {
    device::init_com();
    let default = device::default_id()?;
    let devices = device::list()?;
    for d in &devices {
        let mark = if d.id == default { "*" } else { " " };
        println!(
            "{mark} {:12} {}",
            if d.connected { "connected" } else { "-" },
            d.name
        );
    }
    let Some(wanted) = std::env::args().nth(1) else {
        return Ok(());
    };
    let target = devices
        .iter()
        .find(|d| d.connected && d.name.contains(&wanted))
        .expect("no such device");

    let recorder = Recorder::open(&target.id)?;
    let player = Player::open(&target.id)?;
    let (mut phase, mut heard, mut frames) = (0f32, 0f32, 0usize);
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) {
        player.play(|out, _| {
            for frame in out.chunks_exact_mut(2) {
                phase = (phase + 440.0 / RATE as f32).fract();
                frame.fill(0.001 * (phase * std::f32::consts::TAU).sin());
            }
        })?;
        recorder.record(|samples, _| {
            frames += samples.len() / 2;
            heard = samples.iter().fold(heard, |peak, s| peak.max(s.abs()));
        })?;
    }
    println!(
        "sent peak 0.00100, captured peak {heard:.5}, {frames} frames in {:.2} s",
        start.elapsed().as_secs_f32()
    );
    Ok(())
}
