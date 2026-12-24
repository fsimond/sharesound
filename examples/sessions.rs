//! Shows which program plays on which device, and how loud each is over two seconds.

use sharesound::device;
use std::time::Duration;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows_core::Interface;

fn main() -> windows_core::Result<()> {
    device::init_com();
    let (default, names) = (device::default_id()?, device::list()?);
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        for role in [eConsole, eMultimedia, eCommunications] {
            let id = all
                .GetDefaultAudioEndpoint(eRender, role)?
                .GetId()?
                .to_string()
                .unwrap();
            println!(
                "default role {}: {}",
                role.0,
                names.iter().find(|d| d.id == id).map_or(&id, |d| &d.name)
            );
        }
        let found = all.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for index in 0..found.GetCount()? {
            let endpoint = found.Item(index)?;
            let id = endpoint.GetId()?.to_string().unwrap();
            let name = names.iter().find(|d| d.id == id).map_or(&id, |d| &d.name);
            println!("{} {name}", if id == default { "*" } else { " " });
            let manager: IAudioSessionManager2 = endpoint.Activate(CLSCTX_ALL, None)?;
            let sessions = manager.GetSessionEnumerator()?;
            for n in 0..sessions.GetCount()? {
                let session = sessions.GetSession(n)?;
                let pid = session
                    .cast::<IAudioSessionControl2>()?
                    .GetProcessId()
                    .unwrap_or(0);
                let meter = session.cast::<IAudioMeterInformation>()?;
                let mut peak = 0f32;
                for _ in 0..20 {
                    peak = peak.max(meter.GetPeakValue()?);
                    std::thread::sleep(Duration::from_millis(
                        100 / found.GetCount()?.max(1) as u64,
                    ));
                }
                println!(
                    "     pid {pid:6}  state {}  peak {peak:.4}",
                    session.GetState()?.0
                );
            }
        }
    }
    Ok(())
}
