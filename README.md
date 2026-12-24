# ShareSound

Plays the PC's sound on two Bluetooth headphones at once.

    cargo build --release      # target/release/sharesound.exe

1. Connect both headphones in Windows.
2. Choose them in the app and press Start sharing.
3. Press "Line up with clicks" and raise the delay of the headphone you hear first, until both
   clicks match. Then press Done, and leave the app sharing.

## How it works

Windows plays to a silent output (a digital output with nothing plugged in). The app records that
output and plays it on both headphones. Each has its own delay, and its speed is adjusted by a tiny
amount all the time, because no two headphones run at exactly the same rate. The usual output comes
back on Stop, on closing the window, or at the next launch after a crash.
Windows also remembers which outputs were used last, and falls back to them when a headphone
disconnects. The app puts the silent output back at the end of that list when it stops.

The delay is set by ear because Windows cannot tell how long a Bluetooth headphone takes to play.
Settings are in `%LOCALAPPDATA%\ShareSound` (`SHARESOUND_DATA` changes the folder, for tests).

## Checks

- `cargo test --lib`: drift correction and sound quality, simulated.
- `cargo run --release --example synccheck -- SOURCE OUT1 OUT2`: timing on real devices.
- `cargo run --release --example switchcheck -- SOURCE OUT2`: switching the Windows output.
- `cargo run --release --example probe`: lists the devices.
- `cargo run --release --example sessions`: shows which program plays on which device.
