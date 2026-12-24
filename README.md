# ShareSound

Plays the PC's sound on several Bluetooth headphones, or any other outputs, at once.

    cargo build --release      # target/release/sharesound.exe

1. Connect the headphones in Windows.
2. Add them in the app and press Start sharing. Devices can also join or leave while sharing.
3. Press "Line up with clicks". Compare two devices at a time, and raise the delay of the one you
   hear first until the clicks match. Then press Done, and leave the app sharing.

There is no limit in the app, but one Bluetooth adapter may only manage two or three headphones
before the sound breaks up. Wired outputs do not count towards that.

## How it works

Windows plays to a silent output (a digital output with nothing plugged in). The app records that
output and plays it on every device. Each has its own delay, which is
remembered, and its speed is adjusted by a tiny
amount all the time, because no two headphones run at exactly the same rate. The usual output comes
back on Stop, on closing the window, or at the next launch after a crash.
Windows also remembers which outputs were used last, and falls back to them when a headphone
disconnects. The app puts the silent output back at the end of that list when it stops.

The delay is set by ear because Windows cannot tell how long a Bluetooth headphone takes to play.
Settings are in `%LOCALAPPDATA%\ShareSound` (`SHARESOUND_DATA` changes the folder, for tests).

## Checks

- `cargo test --lib`: drift correction and sound quality, simulated.
- `cargo run --release --example synccheck -- SECONDS SOURCE OUT...`: timing on real devices.
- `cargo run --release --example switchcheck -- SOURCE OUT2`: switching the Windows output.
- `cargo run --release --example probe`: lists the devices.
- `cargo run --release --example sessions`: shows which program plays on which device.

## Releasing

Set the version in `Cargo.toml`, commit, then push a tag with the same number, such as `v0.1.0`.
GitHub builds `sharesound.exe` and publishes it as a release.

## Licence

[MIT](LICENSE)
