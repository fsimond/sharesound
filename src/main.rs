#![windows_subsystem = "windows"]

use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui::{self, Color32, RichText};
use sharesound::config::Config;
use sharesound::device::{self, Device};
use sharesound::engine::{Engine, MAX_DELAY_MS, State};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Threading::CreateMutexW;
use windows_core::w;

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
            .with_inner_size([460.0, 520.0])
            .with_min_inner_size([400.0, 420.0])
            .with_active(!testing),
        ..Default::default()
    };
    eframe::run_native(
        "ShareSound",
        options,
        Box::new(|_| Ok(Box::new(App::new()))),
    )
}

struct App {
    config: Config,
    saved: Config,
    devices: Arc<Mutex<Vec<Device>>>,
    state: Arc<State>,
    engine: Option<Engine>,
}

impl App {
    fn new() -> Self {
        device::init_com();
        let mut config = Config::load();
        let saved = config.clone();
        // Nobody can hear the source, so Windows must never be left on it.
        let previous = config.restore.take();
        if device::default_id().is_ok_and(|now| now == config.source) {
            let _ = device::leave(&config.source, previous.as_deref());
        }

        let first = device::list().unwrap_or_default();
        if !first.iter().any(|d| d.id == config.source) {
            // A digital output usually has nothing plugged in, so nobody hears it.
            let silent = first
                .iter()
                .find(|d| d.connected && d.name.contains("Digital"));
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
            state: Arc::default(),
            engine: None,
        }
    }

    fn start(&mut self) {
        let previous = device::default_id().ok();
        self.config.restore = previous.clone();
        self.save();
        self.state = Arc::default();
        self.share_settings();
        let ids = [0, 1].map(|index| self.config.headphones[index].id.as_str());
        let engine = Engine::start(&self.config.source, ids, self.state.clone(), previous);
        self.engine = Some(engine);
    }

    fn stop(&mut self) {
        self.state.clicks.store(false, Relaxed);
        if self.engine.take().is_some() {
            self.config.restore = None;
            self.save();
        }
    }

    fn share_settings(&self) {
        for (output, headphone) in self.state.outputs.iter().zip(&self.config.headphones) {
            output.delay_ms.set(headphone.delay_ms);
            // Squared, because loudness does not follow the raw level.
            output.volume.set(headphone.volume * headphone.volume);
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
        let [a, b] = &self.config.headphones;
        let source = &self.config.source;
        if a.id.is_empty() || b.id.is_empty() {
            Some("Choose two headphones.")
        } else if a.id == b.id {
            Some("Choose two different headphones.")
        } else if source.is_empty() {
            Some("Choose a silent output below.")
        } else if *source == a.id || *source == b.id {
            Some("The silent output must not be one of the headphones.")
        } else {
            None
        }
    }

    fn headphone(&mut self, ui: &mut egui::Ui, index: usize, devices: &[Device]) {
        let running = self.engine.is_some();
        let output = &self.state.outputs[index];
        let headphone = &mut self.config.headphones[index];
        egui::Frame::group(ui.style())
            .inner_margin(12.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.strong(format!("Headphone {}", index + 1));
                    let connected = devices.iter().any(|d| d.id == headphone.id && d.connected);
                    let (color, text) = if headphone.id.is_empty() {
                        (ui.visuals().weak_text_color(), "")
                    } else if running && output.playing.load(Relaxed) {
                        (GOOD, "Playing")
                    } else if connected {
                        (GOOD, "Connected")
                    } else {
                        (WAITING, "Not connected")
                    };
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(text).color(color));
                    });
                });
                ui.add_enabled_ui(!running, |ui| {
                    if let Some(device) =
                        pick(ui, ["first", "second"][index], &headphone.id, devices)
                    {
                        headphone.id = device.id;
                        headphone.name = device.name;
                    }
                });
                ui.spacing_mut().slider_width = (ui.available_width() - 150.0).max(120.0);
                egui::Grid::new(("settings", index))
                    .num_columns(2)
                    .show(ui, |ui| {
                        ui.label("Delay");
                        let range = 0.0..=MAX_DELAY_MS;
                        let delay = egui::Slider::new(&mut headphone.delay_ms, range);
                        ui.add(delay.step_by(5.0).max_decimals(0).suffix(" ms"));
                        ui.end_row();
                        ui.label("Volume");
                        let volume = egui::Slider::new(&mut headphone.volume, 0.0..=1.0);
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
                let level = output.level.get().sqrt().min(1.0);
                ui.add(egui::ProgressBar::new(level).desired_height(4.0).fill(GOOD));
            });
    }
}

/// A list of devices to choose from. Returns the new choice.
fn pick(ui: &mut egui::Ui, salt: &str, current: &str, devices: &[Device]) -> Option<Device> {
    let shown = devices
        .iter()
        .find(|d| d.id == current)
        .map_or("Choose…", |d| d.name.as_str());
    let mut choice = None;
    egui::ComboBox::from_id_salt(salt)
        .width(ui.available_width())
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for device in devices {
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
        let running = self.engine.is_some();
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                self.headphone(ui, 0, &devices);
                self.headphone(ui, 1, &devices);

                let problem = self.problem();
                let label = RichText::new(if running { "Stop sharing" } else { "Start sharing" }).size(16.0);
                let size = [ui.available_width(), 36.0];
                let ready = running || problem.is_none();
                let button = ui.add_enabled_ui(ready, |ui| ui.add_sized(size, egui::Button::new(label)));
                if button.inner.clicked() {
                    if running { self.stop() } else { self.start() }
                }
                let clicks = self.state.clicks.load(Relaxed);
                let (color, status) = if let Some(problem) = problem {
                    (WAITING, problem)
                } else if !running {
                    (WAITING, "Not sharing: Windows plays on one device only.")
                } else if clicks {
                    (WAITING, "Only the clicks are playing. Press Done to hear your sound again.")
                } else {
                    (GOOD, "Sharing. Keep this window open or minimized.")
                };
                ui.label(RichText::new(status).color(color));

                let label = if clicks { "Done" } else { "Line up with clicks" };
                if ui.add_enabled(running, egui::Button::new(label)).clicked() {
                    self.state.clicks.store(!clicks, Relaxed);
                }
                if clicks {
                    ui.weak(
                        "Hold one earpiece of each to your ears. Raise the delay of the one you \
                         hear first, until the two clicks become one.",
                    );
                }

                ui.separator();
                ui.label("Silent output that Windows plays to");
                ui.add_enabled_ui(!running, |ui| {
                    if let Some(device) = pick(ui, "source", &self.config.source, &devices) {
                        self.config.source = device.id;
                    }
                });
                ui.weak("Pick one with nothing plugged in. Windows returns to its usual output when you stop.");
            });
        });
        self.share_settings();
        if !ui.input(|input| input.pointer.any_down()) {
            self.save();
        }
        let wait = if running { 50 } else { 1000 };
        ui.ctx().request_repaint_after(Duration::from_millis(wait));
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.stop();
    }
}
