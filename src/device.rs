//! Playback devices: listing them, opening streams on them, and choosing the Windows default.

use std::ffi::c_void;

use windows::Win32::Devices::FunctionDiscovery::{
    PKEY_Device_FriendlyName, PKEY_DeviceInterface_FriendlyName,
};
use windows::Win32::Foundation::{CloseHandle, HANDLE, PROPERTYKEY};
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows::Win32::System::Com::*;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_QWORD, RegGetValueW};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows_core::{GUID, HRESULT, IUnknown, PCWSTR, Result, interface, w};

/// Every stream uses this format. Windows converts when a device runs at another one.
pub const RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    /// False for a paired headphone that is not connected at the moment.
    pub connected: bool,
}

/// The time on the clock that recorded packets are stamped with, in units of 100 ns.
pub fn now() -> u64 {
    let (mut count, mut frequency) = (0, 0);
    unsafe {
        let _ = QueryPerformanceCounter(&mut count);
        let _ = QueryPerformanceFrequency(&mut frequency);
    }
    (count as i128 * 10_000_000 / frequency.max(1) as i128) as u64
}

/// Joins the calling thread to COM. Each thread that touches audio needs it once.
pub fn init_com() {
    // A failure means the thread already joined with another model, which works too.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

fn enumerator() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn device_id(device: &IMMDevice) -> Result<String> {
    unsafe {
        let raw = device.GetId()?;
        let id = raw.to_string().unwrap_or_default();
        CoTaskMemFree(Some(raw.0 as *const c_void));
        Ok(id)
    }
}

fn text_property(store: &IPropertyStore, key: &PROPERTYKEY) -> String {
    unsafe { store.GetValue(key) }
        .map(|value| value.to_string())
        .unwrap_or_default()
}

/// Lists the outputs, connected ones first. The "Hands-Free" twins that Windows makes for headsets
/// are left out: they carry phone-quality mono.
pub fn list() -> Result<Vec<Device>> {
    let mut devices = Vec::new();
    unsafe {
        let states = DEVICE_STATE(DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_UNPLUGGED.0);
        let found = enumerator()?.EnumAudioEndpoints(eRender, states)?;
        for index in 0..found.GetCount()? {
            let device = found.Item(index)?;
            let store = device.OpenPropertyStore(STGM_READ)?;
            let interface = text_property(&store, &PKEY_DeviceInterface_FriendlyName);
            if interface.contains("Hands-Free") {
                continue;
            }
            devices.push(Device {
                id: device_id(&device)?,
                name: text_property(&store, &PKEY_Device_FriendlyName),
                connected: device.GetState()? == DEVICE_STATE_ACTIVE,
            });
        }
    }
    devices.sort_by_key(|device| (!device.connected, device.name.to_lowercase()));
    Ok(devices)
}

pub fn default_id() -> Result<String> {
    unsafe { device_id(&enumerator()?.GetDefaultAudioEndpoint(eRender, eConsole)?) }
}

fn open(id: &str) -> Result<IMMDevice> {
    let id = wide(id);
    unsafe { enumerator()?.GetDevice(PCWSTR(id.as_ptr())) }
}

// Windows has no public way to change the default device. This interface is undocumented, but the
// Sound panel and every audio switcher rely on it, and it has not changed since Windows 7.
#[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: IUnknown {
    unsafe fn get_mix_format(&self) -> HRESULT;
    unsafe fn get_device_format(&self) -> HRESULT;
    unsafe fn reset_device_format(&self) -> HRESULT;
    unsafe fn set_device_format(&self) -> HRESULT;
    unsafe fn get_processing_period(&self) -> HRESULT;
    unsafe fn set_processing_period(&self) -> HRESULT;
    unsafe fn get_share_mode(&self) -> HRESULT;
    unsafe fn set_share_mode(&self) -> HRESULT;
    unsafe fn get_property_value(&self) -> HRESULT;
    unsafe fn set_property_value(&self) -> HRESULT;
    unsafe fn set_default_endpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
    unsafe fn set_endpoint_visibility(&self) -> HRESULT;
}

const POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

/// Makes a device the Windows default for everything except calls.
pub fn set_default(id: &str) -> Result<()> {
    let id = wide(id);
    unsafe {
        let policy: IPolicyConfig = CoCreateInstance(&POLICY_CONFIG_CLIENT, None, CLSCTX_ALL)?;
        policy
            .set_default_endpoint(PCWSTR(id.as_ptr()), eConsole)
            .ok()?;
        policy
            .set_default_endpoint(PCWSTR(id.as_ptr()), eMultimedia)
            .ok()
    }
}

/// How recently Windows had a device as its default: the higher, the more recent. When the default
/// disconnects, Windows moves to the connected device with the highest rank.
pub fn rank(id: &str) -> u64 {
    let guid = id.rsplit('.').next().unwrap_or_default();
    let key = wide(&format!(
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Render\{guid}"
    ));
    let (mut level, mut size) = (0u64, 8u32);
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            w!("Level:0"),
            RRF_RT_REG_QWORD,
            None,
            Some(&mut level as *mut u64 as *mut c_void),
            Some(&mut size),
        )
    };
    if result.is_ok() { level } else { 0 }
}

/// Takes Windows off `source`, back to `previous` if it is connected. Every other device is ranked
/// above `source` again, in the same order as before. Otherwise Windows would fall back to the
/// silent output as soon as a headphone disconnects.
pub fn leave(source: &str, previous: Option<&str>) -> Result<()> {
    let mut devices = list()?;
    devices.retain(|device| device.connected);
    devices.sort_by_cached_key(|device| rank(&device.id));
    let ids: Vec<_> = devices.iter().map(|device| device.id.as_str()).collect();
    step_back(&ids, &default_id()?, source, previous, set_default);
    Ok(())
}

/// The order in which `leave` makes devices the default. `ids` has the lowest rank first. This is
/// needed even when Windows is already off `source`, which still has the second highest rank then.
fn step_back(
    ids: &[&str],
    now: &str,
    source: &str,
    previous: Option<&str>,
    mut set: impl FnMut(&str) -> Result<()>,
) {
    // A default that the user chose in the meantime wins.
    let wanted = if now != source { Some(now) } else { previous };
    let (last, others): (Vec<&str>, Vec<&str>) = ids
        .iter()
        .filter(|id| **id != source)
        .partition(|id| Some(**id) == wanted);
    for id in others.into_iter().chain(last) {
        // One that fails, such as a headphone switched off just now, must not hold up the rest.
        let _ = set(id);
    }
}

/// An event that Windows signals each time a stream is ready for more work.
struct Signal(HANDLE);

impl Signal {
    fn new() -> Result<Self> {
        unsafe { CreateEventW(None, false, false, PCWSTR::null()).map(Signal) }
    }
}

impl Drop for Signal {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn start_client(id: &str, extra_flags: u32, buffer_ms: i64) -> Result<(IAudioClient, Signal)> {
    let block = (CHANNELS * 4) as u16;
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
        nChannels: CHANNELS as u16,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * block as u32,
        nBlockAlign: block,
        wBitsPerSample: 32,
        cbSize: 0,
    };
    let flags = extra_flags
        | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    unsafe {
        let client: IAudioClient = open(id)?.Activate(CLSCTX_ALL, None)?;
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            flags,
            buffer_ms * 10_000,
            0,
            &format,
            None,
        )?;
        let signal = Signal::new()?;
        client.SetEventHandle(signal.0)?;
        Ok((client, signal))
    }
}

/// Plays samples on a device.
pub struct Player {
    client: IAudioClient,
    render: IAudioRenderClient,
    signal: Signal,
    size: u32,
}

impl Player {
    pub fn open(id: &str) -> Result<Self> {
        let (client, signal) = start_client(id, 0, 40)?;
        unsafe {
            let size = client.GetBufferSize()?;
            let render = client.GetService::<IAudioRenderClient>()?;
            client.Start()?;
            Ok(Self {
                client,
                render,
                signal,
                size,
            })
        }
    }

    /// Waits for room in the device's buffer, then has `fill` write it. `fill` also receives the
    /// number of frames still queued ahead of the new ones.
    pub fn play(&self, fill: impl FnOnce(&mut [f32], usize)) -> Result<()> {
        self.play_ahead(self.size, fill)
    }

    /// Like `play`, but keeps at most `ahead` frames queued.
    pub fn play_ahead(&self, ahead: u32, fill: impl FnOnce(&mut [f32], usize)) -> Result<()> {
        unsafe {
            WaitForSingleObject(self.signal.0, 200);
            let queued = self.client.GetCurrentPadding()?;
            let room = ahead.min(self.size).saturating_sub(queued);
            if room == 0 {
                return Ok(());
            }
            let data = self.render.GetBuffer(room)? as *mut f32;
            let samples = std::slice::from_raw_parts_mut(data, room as usize * CHANNELS);
            fill(samples, queued as usize);
            self.render.ReleaseBuffer(room, 0)
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

/// Records what a device is playing.
pub struct Recorder {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    signal: Signal,
}

impl Recorder {
    pub fn open(id: &str) -> Result<Self> {
        let (client, signal) = start_client(id, AUDCLNT_STREAMFLAGS_LOOPBACK, 200)?;
        unsafe {
            let capture = client.GetService::<IAudioCaptureClient>()?;
            client.Start()?;
            Ok(Self {
                client,
                capture,
                signal,
            })
        }
    }

    /// Waits for sound, then hands each packet to `take`, with the time of its first frame in
    /// units of 100 ns.
    pub fn record(&self, mut take: impl FnMut(&[f32], u64)) -> Result<()> {
        unsafe {
            WaitForSingleObject(self.signal.0, 200);
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags, mut time) = (std::ptr::null_mut(), 0, 0, 0);
                self.capture.GetBuffer(
                    &mut data,
                    &mut frames,
                    &mut flags,
                    None,
                    Some(&mut time),
                )?;
                let count = frames as usize * CHANNELS;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    take(&vec![0.0; count], time);
                } else {
                    take(std::slice::from_raw_parts(data as *const f32, count), time);
                }
                self.capture.ReleaseBuffer(frames)?;
            }
        }
        Ok(())
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

// Used by one thread at a time; WASAPI objects are free-threaded.
unsafe impl Send for Player {}
unsafe impl Send for Recorder {}

#[cfg(test)]
mod tests {
    use super::*;

    /// Leaves "silent" and returns the devices from the lowest rank to the default.
    fn after_leaving(ranks: [&str; 4], previous: &str, broken: &str) -> Vec<String> {
        let mut windows = ranks.map(String::from).to_vec();
        step_back(&ranks, ranks[3], "silent", Some(previous), |id| {
            if id == broken {
                return Err(windows::Win32::Foundation::E_FAIL.into());
            }
            windows.retain(|other| other != id);
            windows.push(id.to_string());
            Ok(())
        });
        windows
    }

    #[test]
    fn windows_never_falls_back_to_the_silent_output() {
        // An ordinary stop returns to the usual output.
        let left = after_leaving(["monitor", "speakers", "headset", "silent"], "headset", "");
        assert_eq!(left, ["silent", "monitor", "speakers", "headset"]);
        // The user chose the speakers while sharing. They stay, and the silent output still goes last.
        let left = after_leaving(["monitor", "headset", "silent", "speakers"], "headset", "");
        assert_eq!(left, ["silent", "monitor", "headset", "speakers"]);
        // A device that fails does not keep Windows from the usual output.
        let ranks = ["monitor", "speakers", "headset", "silent"];
        let left = after_leaving(ranks, "headset", "monitor");
        assert_eq!(left, ["monitor", "silent", "speakers", "headset"]);
    }
}
