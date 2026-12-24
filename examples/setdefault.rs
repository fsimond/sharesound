//! Makes connected devices the Windows default output, one after the other. The last one stays,
//! and Windows falls back to the others in reverse order.
//! `cargo run --release --example setdefault -- NAME...`

use sharesound::device;

fn main() -> windows_core::Result<()> {
    device::init_com();
    let devices = device::list()?;
    for wanted in std::env::args().skip(1) {
        let found = devices
            .iter()
            .find(|d| d.connected && d.name.contains(&wanted));
        device::set_default(&found.expect("not connected").id)?;
    }
    for d in devices.iter().filter(|d| d.connected) {
        println!("{:6} {}", device::rank(&d.id), d.name);
    }
    Ok(())
}
