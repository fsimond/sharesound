#![windows_subsystem = "windows"]

use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui::{self, Color32, RichText};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use sharesound::config::{Config, Headphone};
use sharesound::device::{self, Device};
use sharesound::engine::{Engine, MARGIN_MS, MAX_DELAY_MS};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, SM_CXICON,
    SM_CXSMICON, SendMessageW, WM_SETICON,
};
use windows_core::{PCWSTR, w};

const GOOD: Color32 = Color32::from_rgb(90, 190, 120);
const WAITING: Color32 = Color32::from_rgb(225, 165, 70);

fn main() -> eframe::Result {
    let testing = std::env::var_os("SHARESOUND_DATA").is_some();
    // Two copies would fight over the Windows output. The handle lives as long as the process.
    let _only = unsafe { CreateMutexW(None, false, w!("ShareSound.single")) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS && !testing {
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([460.0, 740.0])
            .with_min_inner_size([400.0, 420.0])
            // No icon from the library, which would shrink the large one. See `set_icon`.
            .with_icon(egui::IconData::default())
            .with_active(!testing),
        ..Default::default()
    };
    eframe::run_native(
        concat!("ShareSound ", env!("CARGO_PKG_VERSION")),
        options,
        Box::new(|cc| {
            set_icon(cc);
            Ok(Box::new(App::new()))
        }),
    )
}

/// Gives the window the icon that build.rs puts into the exe as number 1. Windows picks the drawing
/// made for each size.
fn set_icon(window: &impl HasWindowHandle) {
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let window = HWND(handle.hwnd.get() as _);
    for (kind, metric) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
        unsafe {
            let size = GetSystemMetrics(metric);
            let exe = GetModuleHandleW(None).unwrap_or_default();
            let number = PCWSTR(1 as _);
            let icon = LoadImageW(
                Some(exe.into()),
                number,
                IMAGE_ICON,
                size,
                size,
                LR_DEFAULTCOLOR,
            );
            if let Ok(icon) = icon {
                let (kind, icon) = (WPARAM(kind as usize), LPARAM(icon.0 as isize));
                SendMessageW(window, WM_SETICON, Some(kind), Some(icon));
            }
        }
    }
}

struct App {
    config: Config,
    saved: Config,
    devices: Arc<Mutex<Vec<Device>>>,
    engine: Option<Engine>,
}

/// Nobody can hear the source, so Windows must never be left on it. The output to return to is only
/// forgotten once Windows is off the source, so that the next launch can try again.
fn leave_source(config: &mut Config) {
    if device::default_id().is_ok_and(|now| now == config.source) {
        let _ = device::leave(&config.source, config.restore.as_deref());
    }
    if device::default_id().is_ok_and(|now| now != config.source) {
        config.restore = None;
    }
}

impl App {
    fn new() -> Self {
        device::init_com();
        let mut config = Config::load();
        let saved = config.clone();
        // After a run that was cut short, Windows may be off the source already, but it would still
        // fall back to it later.
        let cut_short = config.restore.is_some();
        if !cut_short || device::leave(&config.source, config.restore.as_deref()).is_ok() {
            leave_source(&mut config);
        }

        let first = device::list().unwrap_or_default();
        if config.source.is_empty() {
            // A digital output usually has nothing plugged in, so nobody hears it.
            let used = |d: &Device| config.headphones.iter().any(|h| h.id == d.id);
            let silent = first
                .iter()
                .find(|d| d.connected && d.name.contains("Digital") && !used(d));
            config.source = silent.map(|d| d.id.clone()).unwrap_or_default();
        }
        let devices = Arc::new(Mutex::new(first));
        let shared = devices.clone();
        std::thread::spawn(move || {
            device::init_com();
            loop {
                std::thread::sleep(Duration::from_secs(2));
                if let Ok(list) = device::list() {
                    *shared.lock().unwrap() = list;
                }
            }
        });
        Self {
            config,
            saved,
            devices,
            engine: None,
        }
    }

    fn start(&mut self) {
        let source = &self.config.source;
        // If Windows is still stuck on the source, the older record is the right one.
        if let Ok(now) = device::default_id()
            && now != *source
        {
            self.config.restore = Some(now);
        }
        let previous = self.config.restore.as_ref().unwrap_or(source).clone();
        self.save();
        self.engine = Some(Engine::start(&self.config.source, Some(previous)));
        self.apply();
    }

    fn stop(&mut self) {
        if self.engine.take().is_some() {
            leave_source(&mut self.config);
            self.save();
        }
    }

    /// Passes the window's devices and settings on to the engine and to the remembered settings.
    fn apply(&mut self) {
        let chosen = self.config.headphones.iter().filter(|h| !h.id.is_empty());
        for headphone in chosen.clone() {
            self.config
                .remembered
                .insert(headphone.id.clone(), headphone.tuning);
        }
        let Some(engine) = &mut self.engine else {
            return;
        };
        engine.state.margin_ms.set(self.config.margin_ms);
        engine.set_outputs(&chosen.clone().map(|h| h.id.as_str()).collect::<Vec<_>>());
        for headphone in chosen {
            if let Some(output) = engine.state.output(&headphone.id) {
                output.delay_ms.set(headphone.tuning.delay_ms);
                // Squared, because loudness does not follow the raw level.
                output.volume.set(headphone.tuning.volume.powi(2));
            }
        }
    }

    fn save(&mut self) {
        if self.config != self.saved {
            self.config.save();
            self.saved = self.config.clone();
        }
    }

    /// What prevents starting, if anything.
    fn problem(&self) -> Option<&'static str> {
        if self.config.headphones.iter().all(|h| h.id.is_empty()) {
            Some("Choose at least one device.")
        } else if self.config.source.is_empty() {
            Some("Choose a silent output below.")
        } else if self
            .config
            .headphones
            .iter()
            .any(|h| h.id == self.config.source)
        {
            Some("The silent output cannot be one of your devices.")
        } else {
            None
        }
    }

    /// Shows one device. Returns false when the user removes it.
    fn headphone(&mut self, ui: &mut egui::Ui, index: usize, devices: &[Device]) -> bool {
        let taken: Vec<String> = self.taken(Some(index));
        let headphone = &mut self.config.headphones[index];
        let output = self
            .engine
            .as_ref()
            .and_then(|e| e.state.output(&headphone.id));
        let mut keep = true;
        egui::Frame::group(ui.style())
            .inner_margin(12.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.strong(format!("Device {}", index + 1));
                    let connected = devices.iter().any(|d| d.id == headphone.id && d.connected);
                    let (color, text) = if headphone.id.is_empty() {
                        (WAITING, "")
                    } else if output.as_ref().is_some_and(|o| o.playing.load(Relaxed)) {
                        (GOOD, "Playing")
                    } else if connected {
                        (GOOD, "Connected")
                    } else {
                        (WAITING, "Not connected")
                    };
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        keep = !ui.button("Remove").clicked();
                        ui.label(RichText::new(text).color(color));
                    });
                });
                if let Some(device) = pick(
                    ui,
                    &format!("device {index}"),
                    &headphone.id,
                    &headphone.name,
                    devices,
                    &taken,
                ) {
                    let known = self.config.remembered.get(&device.id);
                    headphone.tuning = known.copied().unwrap_or_default();
                    headphone.id = device.id;
                    headphone.name = device.name;
                }
                ui.spacing_mut().slider_width = (ui.available_width() - 150.0).max(120.0);
                egui::Grid::new(("settings", index))
                    .num_columns(2)
                    .show(ui, |ui| {
                        ui.label("Delay");
                        let delay =
                            egui::Slider::new(&mut headphone.tuning.delay_ms, 0.0..=MAX_DELAY_MS);
                        ui.add(delay.step_by(5.0).max_decimals(0).suffix(" ms"));
                        ui.end_row();
                        ui.label("Volume");
                        let volume = egui::Slider::new(&mut headphone.tuning.volume, 0.0..=1.0);
                        ui.add(
                            volume
                                .custom_formatter(|v, _| format!("{:.0} %", v * 100.0))
                                .custom_parser(|text| {
                                    text.trim_end_matches(['%', ' '])
                                        .parse::<f64>()
                                        .ok()
                                        .map(|v| v / 100.0)
                                }),
                        );
                        ui.end_row();
                    });
                let level = output.map_or(0.0, |output| output.level.get().sqrt().min(1.0));
                ui.add(egui::ProgressBar::new(level).desired_height(4.0).fill(GOOD));
            });
        keep
    }

    /// The devices already in use, except by line `except`: none can be used twice.
    fn taken(&self, except: Option<usize>) -> Vec<String> {
        let lines = self.config.headphones.iter().enumerate();
        let mut ids: Vec<String> = lines
            .filter(|(i, _)| Some(*i) != except)
            .map(|(_, h)| h.id.clone())
            .collect();
        if except.is_some() {
            ids.push(self.config.source.clone());
        }
        ids
    }

    fn device_list(&mut self, ui: &mut egui::Ui, devices: &[Device]) {
        let mut removed = None;
        for index in 0..self.config.headphones.len() {
            if !self.headphone(ui, index, devices) {
                removed = Some(index);
            }
        }
        if let Some(index) = removed {
            self.config.headphones.remove(index);
        }
        let size = [ui.available_width(), 28.0];
        if ui
            .add_sized(size, egui::Button::new("Add a device"))
            .clicked()
        {
            self.config.headphones.push(Headphone::default());
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui, devices: &[Device]) {
        let problem = self.problem();
        let running = self.engine.is_some();
        let label = RichText::new(if running {
            "Stop sharing"
        } else {
            "Start sharing"
        })
        .size(16.0);
        let size = [ui.available_width(), 36.0];
        let ready = running || problem.is_none();
        let button = ui.add_enabled_ui(ready, |ui| ui.add_sized(size, egui::Button::new(label)));
        if button.inner.clicked() {
            if running { self.stop() } else { self.start() }
        }

        let state = self.engine.as_ref().map(|engine| engine.state.clone());
        let clicks = state
            .as_ref()
            .is_some_and(|state| state.clicks.load(Relaxed));
        let bypassed = state
            .as_ref()
            .is_some_and(|state| state.bypassed.load(Relaxed));
        let (color, status) = if let Some(problem) = problem {
            (WAITING, problem)
        } else if state.is_none() {
            (WAITING, "Not sharing: Windows plays on one device only.")
        } else if state
            .as_ref()
            .is_some_and(|state| !state.recording.load(Relaxed))
        {
            (
                WAITING,
                "The silent output is not available. Connect it, or stop and choose another.",
            )
        } else if bypassed {
            (
                WAITING,
                "Windows switched to another device, so its sound is not shared.",
            )
        } else if state.as_ref().is_some_and(|state| !state.ready()) {
            (WAITING, "Waiting for one of your devices to connect.")
        } else if clicks {
            (
                WAITING,
                "Only the clicks are playing. Press Done to hear your sound again.",
            )
        } else {
            (GOOD, "Sharing. Keep this window open or minimized.")
        };
        ui.label(RichText::new(status).color(color));

        ui.horizontal(|ui| {
            let label = if clicks {
                "Done"
            } else {
                "Line up with clicks"
            };
            if ui
                .add_enabled(state.is_some(), egui::Button::new(label))
                .on_disabled_hover_text("Start sharing first.")
                .clicked()
                && let Some(state) = &state
            {
                state.clicks.store(!clicks, Relaxed);
            }
            if bypassed
                && ui.button("Share Windows' sound again").clicked()
                && device::set_default(&self.config.source).is_ok()
                && let Some(state) = &state
            {
                state.bypassed.store(false, Relaxed);
            }
        });
        if clicks {
            ui.weak(
                "Listen to two devices at a time. Raise the delay of the one you hear first, until \
                 the two clicks become one.",
            );
        }

        ui.separator();
        ui.label("Silent output that Windows plays to");
        let taken = self.taken(None);
        let source = &self.config.source;
        let missing = if source.is_empty() {
            ""
        } else {
            "Not available at the moment"
        };
        let choice = ui.add_enabled_ui(!running, |ui| {
            pick(ui, "source", source, missing, devices, &taken)
        });
        if let Some(device) = choice.inner {
            self.config.source = device.id;
        }
        ui.weak(
            "Pick one with nothing plugged in. Windows returns to its usual output when you stop.",
        );
        ui.collapsing("Advanced", |ui| self.advanced(ui));
    }

    fn advanced(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Safety margin");
            let margin = egui::Slider::new(&mut self.config.margin_ms, 0.0..=150.0);
            ui.add(margin.step_by(5.0).max_decimals(0).suffix(" ms"));
            let usual = self.config.margin_ms == MARGIN_MS;
            if ui.add_enabled(!usual, egui::Button::new("Reset")).clicked() {
                self.config.margin_ms = MARGIN_MS;
            }
        });
        if let Some(engine) = &self.engine {
            ui.label(format!(
                "Gaps since the last change: {}",
                engine.state.gaps()
            ));
            if self.config.margin_ms != self.saved.margin_ms {
                engine.state.clear_gaps();
            }
        }
        ui.weak(
            "Raise it if the sound crackles or the gaps keep rising. The sound then comes later by \
             the same amount.",
        );
    }
}

/// A list of devices to choose from, without those in `taken`. Returns the new choice.
fn pick(
    ui: &mut egui::Ui,
    salt: &str,
    current: &str,
    saved_name: &str,
    devices: &[Device],
    taken: &[String],
) -> Option<Device> {
    // Windows does not list Bluetooth devices while Bluetooth is off, but the choice is kept.
    let listed = devices.iter().find(|d| d.id == current);
    let shown = match listed.map_or(saved_name, |d| d.name.as_str()) {
        "" => "Choose…",
        name => name,
    };
    let mut choice = None;
    egui::ComboBox::from_id_salt(salt)
        .width(ui.available_width())
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for device in devices.iter().filter(|d| !taken.contains(&d.id)) {
                let mut text = RichText::new(&device.name);
                if !device.connected {
                    text = text.weak();
                }
                if ui.selectable_label(device.id == current, text).clicked() {
                    choice = Some(device.clone());
                }
            }
        });
    choice
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let devices = self.devices.lock().unwrap().clone();
        egui::Panel::bottom("controls").show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.add_space(8.0);
            self.controls(ui, &devices);
            ui.add_space(4.0);
        });
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                self.device_list(ui, &devices);
            });
        });
        self.apply();
        if !ui.input(|input| input.pointer.any_down()) {
            self.save();
        }
        let wait = if self.engine.is_some() { 50 } else { 1000 };
        ui.ctx().request_repaint_after(Duration::from_millis(wait));
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.stop();
    }
}
