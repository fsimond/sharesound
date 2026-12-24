# <img src="assets/icon.png" width="40" alt=""> ShareSound

Play your PC's sound on several Bluetooth headphones at once.

![ShareSound sharing with three devices](docs/screenshot.png)

Windows can only share its sound between headphones that support LE Audio, on PCs that support it too.
ShareSound works with ordinary Bluetooth headphones, and with any other output: speakers, a monitor,
a USB headset. It keeps them in step, and needs no driver.

**[Download sharesound.exe](https://github.com/fsimond/sharesound/releases/latest)**. There is nothing
to install. Windows may warn that the publisher is unknown, because the file is not signed.

## What you need

- **Windows 11.** Windows 10 may work, but has not been tested.
- **An output that you do not use**, for Windows to play to silently. Many desktop PCs have a digital
  output with nothing plugged in, often called "Digital Output". If yours has none, a virtual audio
  cable such as [VB-CABLE](https://vb-audio.com/Cable/) should do, but this has not been tested.
- **Your headphones, paired and connected in Windows.**

## How to use it

1. Open ShareSound and add your devices.
2. Check the silent output at the bottom, then press **Start sharing**.
3. Press **Line up with clicks**. Listen to two devices at a time, and raise the delay of the one you
   hear first until the two clicks become one. Then press **Done**.

Leave the window open or minimized while you listen. Devices can join and leave at any time, and each
one keeps its delay and volume for next time. Windows returns to its usual output when you stop.

## Known limits

- **Number of headphones:** the app sets no limit, but a Bluetooth adapter has one, probably two or
  three headphones. If the sound breaks up, try one fewer. Wired outputs do not count.
- **Video:** Bluetooth headphones play late, and ShareSound adds about 20 ms. Some video players can
  shift the sound to make up for it.
- **Crackles:** if the PC is busy, raise the safety margin under **Advanced**. The sound then comes
  later by the same amount.
- **Calls:** a headphone may drop to phone quality while its microphone is in use.
- **Delays are set by ear,** because Windows cannot tell how long a Bluetooth headphone takes to play.
- **No sound after a crash?** Open ShareSound again: it takes Windows off the silent output. You can
  also choose another output from the speaker icon in the taskbar.

## How it works

Windows plays to the silent output. ShareSound records that output and plays it on every device, each
with its own delay. No two devices run at exactly the same rate, so it adjusts the speed of each one
by a tiny amount all the time. Otherwise they would slowly drift apart.

Windows has no official way for an app to change the default output. ShareSound uses an undocumented
one, as other audio switchers do, so a Windows update could break it.

When it stops, ShareSound also puts the silent output last in Windows' list of recent outputs.
Otherwise Windows could fall back to it when a headphone disconnects.

Settings are in `%LOCALAPPDATA%\ShareSound`.

## Building

With [Rust](https://rustup.rs) installed, `cargo build --release` makes
`target/release/sharesound.exe`.

GitHub checks each push, but its machines have no sound devices. These tools test on real ones. They
take part of a device's name, such as `"Digital Output"`:

| Command, after `cargo run --release --example` | What it does |
|---|---|
| `probe` | Lists the devices. |
| `sessions` | Shows which program plays on which device. |
| `synccheck -- SECONDS SOURCE OUTPUT...` | Plays faint noise and measures the delay of each output. |
| `switchcheck -- SOURCE OUTPUT` | Checks that the Windows output is switched and restored. |
| `setdefault -- NAME...` | Changes the Windows output. |

`SHARESOUND_DATA` sets another settings folder, for tests.

To release, set the version in `Cargo.toml`, run `cargo check` to update `Cargo.lock`, commit both,
then push a tag with the same number, such as `v0.1.0`. GitHub builds the exe and publishes it.

## Licence

[MIT](LICENSE)
