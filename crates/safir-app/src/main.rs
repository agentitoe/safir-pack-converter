#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::thread;

use eframe::egui;
use fluent_egui::winui::{FluentButton, FluentTheme, card_frame};
use safir_core::PackContext;
use safir_core::analyzer;
use safir_core::engine::{ConversionOptions, Engine, ProgressEvent, QualityProfile};

const ACCENT: egui::Color32 = egui::Color32::from_rgb(0, 201, 167);
const BG: egui::Color32 = egui::Color32::from_rgb(10, 15, 27);
const TEXT: egui::Color32 = egui::Color32::from_rgb(239, 244, 252);
const MUTED: egui::Color32 = egui::Color32::from_rgb(151, 164, 185);
const OK: egui::Color32 = egui::Color32::from_rgb(92, 226, 143);
const ERR: egui::Color32 = egui::Color32::from_rgb(255, 118, 129);

enum Message {
    Progress(ProgressEvent),
    Analysis(Result<AnalysisData, String>),
    Conversion(Result<ConversionData, String>),
}
struct AnalysisData {
    files: usize,
    textures: usize,
    models: usize,
    animations: usize,
    sounds: usize,
    fonts: usize,
    glyphs: usize,
    geometries: usize,
    plugins: Vec<String>,
}
struct ConversionData {
    output: PathBuf,
    assets: usize,
    warnings: usize,
    validation: String,
}

struct App {
    input: String,
    output: String,
    profile: String,
    geyser: bool,
    logs: String,
    analysis: Option<AnalysisData>,
    progress: Option<ProgressEvent>,
    result: Option<String>,
    error: Option<String>,
    running: bool,
    receiver: Option<Receiver<Message>>,
}

impl Default for App {
    fn default() -> Self {
        Self {
            input: String::new(),
            output: String::new(),
            profile: "balanced".into(),
            geyser: true,
            logs: String::new(),
            analysis: None,
            progress: None,
            result: None,
            error: None,
            running: false,
            receiver: None,
        }
    }
}

impl App {
    fn log(&mut self, value: impl AsRef<str>) {
        self.logs.push_str(value.as_ref());
        self.logs.push('\n');
    }
    fn ready(&self) -> bool {
        !self.input.trim().is_empty() && !self.running && self.receiver.is_none()
    }
    fn analyze(&mut self) {
        let input = PathBuf::from(self.input.trim());
        let (tx, rx) = mpsc::channel();
        self.receiver = Some(rx);
        self.log("Analyzing source pack…");
        thread::spawn(move || {
            let result = (|| -> anyhow::Result<AnalysisData> {
                let ctx = PackContext::load(&input)?;
                let report = analyzer::analyze(&ctx);
                let c = report.counts;
                Ok(AnalysisData {
                    files: ctx.len(),
                    textures: c.textures,
                    models: c.models,
                    animations: c.animations,
                    sounds: c.sounds,
                    fonts: c.fonts,
                    glyphs: c.glyphs,
                    geometries: c.geo_models,
                    plugins: report.plugins.iter().map(|p| p.name.clone()).collect(),
                })
            })()
            .map_err(|e| e.to_string());
            let _ = tx.send(Message::Analysis(result));
        });
    }
    fn convert(&mut self) {
        let input = PathBuf::from(self.input.trim());
        let output = (!self.output.trim().is_empty()).then(|| PathBuf::from(self.output.trim()));
        let quality = self.profile.parse::<QualityProfile>().unwrap_or_default();
        let geyser = self.geyser;
        let (tx, rx) = mpsc::channel();
        self.receiver = Some(rx);
        self.running = true;
        self.progress = None;
        self.result = None;
        self.error = None;
        self.log("Starting conversion locally…");
        thread::spawn(move || {
            let result = (|| -> anyhow::Result<ConversionData> {
                let ctx = PackContext::load(&input)?;
                let engine = Engine::new(ConversionOptions {
                    output,
                    geyser,
                    quality,
                    cache: true,
                    ..Default::default()
                });
                let registry = safir_integrations::default_registry();
                let progress_tx = tx.clone();
                let progress = move |event: &ProgressEvent| {
                    let _ = progress_tx.send(Message::Progress(event.clone()));
                };
                let report = engine.run(&ctx, &registry, Some(&progress))?;
                Ok(ConversionData {
                    output: report
                        .output_path
                        .ok_or_else(|| anyhow::anyhow!("no output was produced"))?,
                    assets: report.assets_converted,
                    warnings: report.warnings,
                    validation: report.validation.summary(),
                })
            })()
            .map_err(|e| e.to_string());
            let _ = tx.send(Message::Conversion(result));
        });
    }
    fn poll(&mut self, ctx: &egui::Context) {
        let messages: Vec<Message> = self
            .receiver
            .as_ref()
            .map(|rx| rx.try_iter().collect())
            .unwrap_or_default();
        for msg in messages {
            match msg {
                Message::Progress(p) => self.progress = Some(p),
                Message::Analysis(r) => {
                    self.receiver = None;
                    match r {
                        Ok(data) => {
                            self.log(format!("Analysis complete · {} files", data.files));
                            self.analysis = Some(data);
                        }
                        Err(e) => {
                            self.error = Some(e.clone());
                            self.log(format!("Analysis failed · {e}"));
                        }
                    }
                }
                Message::Conversion(r) => {
                    self.running = false;
                    self.receiver = None;
                    match r {
                        Ok(data) => {
                            self.log(format!(
                                "Created {} · {}",
                                data.output.display(),
                                data.validation
                            ));
                            self.result = Some(format!(
                                "Conversion complete · {} assets · {} warnings",
                                data.assets, data.warnings
                            ));
                        }
                        Err(e) => {
                            self.error = Some(format!("Conversion failed · {e}"));
                            self.log(format!("Conversion failed · {e}"));
                        }
                    }
                }
            }
        }
        if self.running || self.receiver.is_some() {
            ctx.request_repaint();
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll(ui.ctx());
        let dropped: Vec<PathBuf> = ui.ctx().input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if let Some(path) = dropped.first() {
            self.input = path.display().to_string();
            self.log(format!("Dropped {}", path.display()));
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BG).inner_margin(egui::Margin::symmetric(28, 0)))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("main_scroll").auto_shrink([false, false]).show(ui, |ui| {
                ui.add_space(36.0);
                ui.horizontal(|ui| { ui.painter().circle_filled(ui.cursor().left_top() + egui::vec2(16.0, 20.0), 10.0, ACCENT);
                ui.painter().circle_filled(ui.cursor().left_top() + egui::vec2(16.0, 20.0), 4.0, BG);
                ui.allocate_space(egui::vec2(34.0, 40.0)); ui.vertical(|ui| { ui.label(egui::RichText::new("SAFIR PACK CONVERTER").size(26.0).strong().color(TEXT)); ui.label(egui::RichText::new("JAVA EDITION  →  BEDROCK EDITION").size(13.0).strong().color(ACCENT)); }); ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { ui.label(egui::RichText::new("OFFLINE MODE").size(11.0).strong().color(OK)); }); });                ui.add_space(24.0);
                ui.separator();
                ui.add_space(28.0);
                section(ui, "1  ·  SOURCE PACK", "Drop your Java resource pack here or choose a file", |ui| {
                    ui.horizontal(|ui| { ui.add_sized([ui.available_width() - 116.0, 42.0], egui::TextEdit::singleline(&mut self.input).hint_text("C:\\packs\\my-server-pack.zip")); ui.add_space(8.0); if ui.add(FluentButton::new("BROWSE")).clicked() { if let Some(p) = rfd::FileDialog::new().add_filter("Java resource pack", &["zip"]).pick_file() { self.input = p.display().to_string(); } } });
                    ui.add_space(8.0); ui.label(egui::RichText::new("Supports Java .zip files and extracted directories · Bedrock .mcpack files are not accepted · drag and drop enabled").size(11.0).color(MUTED));
                });
                section(ui, "2  ·  OUTPUT", "Choose where the converted Bedrock pack will be saved", |ui| {
                    ui.horizontal(|ui| { ui.add_sized([ui.available_width() - 116.0, 42.0], egui::TextEdit::singleline(&mut self.output).hint_text("Optional — defaults beside source pack")); ui.add_space(8.0); if ui.add(FluentButton::new("SAVE AS")).clicked() { if let Some(p) = rfd::FileDialog::new().set_file_name("converted.mcpack").save_file() { self.output = p.display().to_string(); } } });
                });
                section(ui, "3  ·  CONVERSION SETTINGS", "Fine-tune how your assets are optimized", |ui| {
                    ui.horizontal_wrapped(|ui| { ui.label(egui::RichText::new("Optimization").color(MUTED)); egui::ComboBox::from_id_salt("profile").width(150.0).selected_text(self.profile.to_uppercase()).show_ui(ui, |ui| { for p in ["safe", "balanced", "aggressive"] { ui.selectable_value(&mut self.profile, p.to_string(), p.to_uppercase()); } }); ui.add_space(20.0); ui.checkbox(&mut self.geyser, egui::RichText::new("Generate Geyser mappings and metadata").color(TEXT)); });
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| { let enabled = self.ready(); if ui.add_enabled(enabled, FluentButton::new("ANALYZE PACK")).clicked() { self.analyze(); } ui.add_space(10.0); if ui.add_enabled(enabled, FluentButton::accent("CONVERT TO BEDROCK")).clicked() { self.convert(); } });
                ui.add_space(24.0);
                if let Some(p) = &self.progress { ui.add(egui::ProgressBar::new(p.percent as f32 / 100.0).desired_width(f32::INFINITY).fill(ACCENT).text(format!("{:?}  ·  {}%", p.stage, p.percent))); if let Some(file) = &p.current_file { ui.label(egui::RichText::new(file).small().color(MUTED).monospace()); } }
                if let Some(data) = &self.analysis {
                    card_frame(FluentTheme::Dark).show(ui, |ui| {
                        ui.label(egui::RichText::new("PACK ANALYSIS").strong().color(TEXT));
                        ui.add_space(8.0);
                        egui::Grid::new("asset_metrics").num_columns(4).spacing([24.0, 12.0]).show(ui, |ui| {
                            metric(ui, data.files, "FILES"); metric(ui, data.textures, "TEXTURES"); metric(ui, data.models, "MODELS"); metric(ui, data.animations, "ANIMATIONS"); ui.end_row();
                            metric(ui, data.sounds, "SOUNDS"); metric(ui, data.fonts, "FONTS"); metric(ui, data.glyphs, "GLYPHS"); metric(ui, data.geometries, "GEOMETRIES");
                        });
                        if !data.plugins.is_empty() { ui.add_space(8.0); ui.label(egui::RichText::new(format!("Detected integrations: {}", data.plugins.join(" · "))).size(11.0).color(MUTED)); }
                    });
                }
                if let Some(r) = &self.result {
                    ui.add_space(10.0);
                    ui.colored_label(OK, r);
                }
                if let Some(e) = &self.error { ui.add_space(10.0); ui.colored_label(ERR, e); }
                ui.add_space(22.0); section(ui, "ACTIVITY LOG", "Conversion diagnostics and progress details", |ui| { ui.add(egui::TextEdit::multiline(&mut self.logs).desired_width(f32::INFINITY).desired_rows(6).font(egui::TextStyle::Monospace)); });
            });
        });
    }
}

fn section(ui: &mut egui::Ui, title: &str, subtitle: &str, add: impl FnOnce(&mut egui::Ui)) {
    card_frame(FluentTheme::Dark)
        .inner_margin(egui::Margin::symmetric(20, 18))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(title).size(15.0).strong().color(TEXT));
                ui.label(egui::RichText::new(subtitle).size(11.5).color(MUTED));
            });
            ui.add_space(16.0);
            add(ui);
        });
    ui.add_space(20.0);
}
fn metric(ui: &mut egui::Ui, value: usize, label: &str) {
    ui.vertical(|ui| {
        ui.label(
            egui::RichText::new(value.to_string())
                .size(22.0)
                .strong()
                .color(ACCENT),
        );
        ui.label(egui::RichText::new(label).size(10.0).strong().color(MUTED));
    });
    ui.add_space(18.0);
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Safir Pack Converter")
            .with_inner_size([1120.0, 820.0])
            .with_min_inner_size([900.0, 640.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Safir Pack Converter",
        options,
        Box::new(|_| Ok(Box::<App>::default())),
    )
}
