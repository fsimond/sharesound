//! Checks that the engine switches the Windows output to the source, takes it back from a
//! headphone, and restores the usual output at the end. Refuses to run while sound is playing.
//! `cargo run --release --example switchcheck -- SOURCE OUTPUT2`

use sharesound::device::{self, Recorder};
use sharesound::engine::{Engine, State};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

fn main() -> windows_core::Result<()> {
    device::init_com();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let devices = device::list()?;
    let find = |n: &str| {
        devices
            .iter()
            .find(|d| d.name.contains(n))
            .expect("no such device")
            .id
            .clone()
    };
    let name = |id: &str| {
        devices
            .iter()
            .find(|d| d.id == id)
            .map_or("?", |d| &d.name)
            .to_string()
    };
    let (source, other, usual) = (find(&args[0]), find(&args[1]), device::default_id()?);

    let recorder = Recorder::open(&usual)?;
    let (start, mut peak) = (Instant::now(), 0f32);
    while start.elapsed() < Duration::from_secs(2) {
        recorder.record(|s, _| peak = s.iter().fold(peak, |p, x| p.max(x.abs())))?;
    }
    drop(recorder);
    if peak > 0.0 {
        println!("sound is playing (peak {peak}), nothing changed");
        return Ok(());
    }

    println!("before:           {}", name(&usual));
    let state = Arc::new(State::default());
    let engine = Engine::start(
        &source,
        [&usual, &other],
        state.clone(),
        Some(usual.clone()),
    );
    std::thread::sleep(Duration::from_millis(700));
    println!("running:          {}", name(&device::default_id()?));
    device::set_default(&usual)?;
    std::thread::sleep(Duration::from_millis(1500));
    println!("after a takeover: {}", name(&device::default_id()?));
    let [a, b] = [0, 1].map(|i| state.outputs[i].playing.load(Relaxed));
    println!("playing:          connected output {a}, switched-off headphone {b}");
    let stopping = Instant::now();
    drop(engine);
    println!(
        "stopped:          {} ({} ms)",
        name(&device::default_id()?),
        stopping.elapsed().as_millis()
    );
    let ranks = |title: &str| {
        let mut all: Vec<_> = devices
            .iter()
            .filter(|d| d.connected)
            .map(|d| (device::rank(&d.id), &d.name))
            .collect();
        all.sort_by(|a, b| b.cmp(a));
        println!("{title}: {all:?}");
    };
    ranks("ranks");

    // The usual output was a headphone that has been switched off in the meantime.
    let engine = Engine::start(
        &source,
        [&usual, &other],
        Arc::default(),
        Some(other.clone()),
    );
    std::thread::sleep(Duration::from_millis(1500));
    drop(engine);
    println!("usual one gone:   {}", name(&device::default_id()?));
    ranks("ranks");
    if device::default_id()? != usual {
        device::set_default(&usual)?;
    }
    println!("end:              {}", name(&device::default_id()?));
    Ok(())
}
