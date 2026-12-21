#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod store;

use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, Vec2};
use store::{Slot, Store, SyncOutcome};

// Material Design 3 dark scheme, blue seed.
const BG: Color32 = Color32::from_rgb(0x11, 0x13, 0x18); // surface
const PANEL: Color32 = Color32::from_rgb(0x1D, 0x20, 0x24); // surface container
const PANEL_HI: Color32 = Color32::from_rgb(0x28, 0x2A, 0x2F); // surface container high
const ACCENT: Color32 = Color32::from_rgb(0xAA, 0xC7, 0xFF); // primary
const ACCENT2: Color32 = ACCENT; // active-card highlight
const ON_ACCENT: Color32 = Color32::from_rgb(0x0A, 0x30, 0x5F); // on primary
const ACCENT_CONTAINER: Color32 = Color32::from_rgb(0x28, 0x47, 0x77); // primary container
const TEXT: Color32 = Color32::from_rgb(0xE2, 0xE2, 0xE9); // on surface
const MUTED: Color32 = Color32::from_rgb(0xC4, 0xC6, 0xD0); // on surface variant
const GOOD: Color32 = Color32::from_rgb(0x7F, 0xDB, 0x9B);
const WARN: Color32 = Color32::from_rgb(0xF2, 0xC2, 0x6B);
const BAD: Color32 = Color32::from_rgb(0xFF, 0xB4, 0xAB); // error

enum Modal {
    None,
    Export(String),
    NewSave(String),
    Duplicate(String, String),
    Rename(String, String),
    ConfirmLoad(String),
    ConfirmDelete(String),
}

struct App {
    store: Result<Store, String>,
    slots: Vec<Slot>,
    active: Option<String>,
    live_hash: Option<String>,
    sources_differ: bool,
    toast: Option<(String, Color32, std::time::Instant)>,
    modal: Modal,
    modal_err: Option<String>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        style(&cc.egui_ctx);
        let store = Store::open();
        let mut app = App {
            store,
            slots: vec![],
            active: None,
            live_hash: None,
            sources_differ: false,
            toast: None,
            modal: Modal::None,
            modal_err: None,
        };
        if let Ok(s) = &app.store {
            match s.sync_sources() {
                Ok(0) => {}
                Ok(n) => app.say(format!("Synced {n} other save folder(s)"), WARN),
                Err(e) => app.say(e, BAD),
            }
        }
        if let Ok(s) = &app.store {
            match s.sync_on_launch() {
                Ok(SyncOutcome::Synced(n)) => app.say(
                    format!("Out of sync — updated \"{n}\" from your current save"),
                    WARN,
                ),
                Ok(SyncOutcome::InSync(n)) => app.say(format!("\"{n}\" is in sync"), GOOD),
                Ok(SyncOutcome::Untracked) => app.say("Current save isn't exported yet", MUTED),
                Ok(SyncOutcome::NoSource) => {}
                Ok(SyncOutcome::LiveMissing) => app.say("No live save found yet", MUTED),
                Err(e) => app.say(e, BAD),
            }
        }
        app.refresh();
        app
    }

    fn say(&mut self, msg: impl Into<String>, c: Color32) {
        self.toast = Some((msg.into(), c, std::time::Instant::now()));
    }

    fn refresh(&mut self) {
        if let Ok(s) = &self.store {
            self.slots = s.list();
            self.active = s.active();
            self.live_hash = s.live_hash().ok().flatten();
            self.sources_differ = s.sources_differ();
        }
    }

    fn run(&mut self, f: impl FnOnce(&Store) -> store::Result<()>, ok: String) -> bool {
        let r = match &self.store {
            Ok(s) => f(s),
            Err(e) => Err(e.clone()),
        };
        let good = r.is_ok();
        match r {
            Ok(()) => {
                self.modal_err = None;
                self.say(ok, GOOD)
            }
            Err(e) => {
                self.modal_err = Some(e.clone());
                self.say(e, BAD)
            }
        }
        self.refresh();
        good
    }
}

fn style(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = PANEL;
    v.window_stroke = Stroke::new(1.0, PANEL_HI);
    v.override_text_color = Some(TEXT);
    v.selection.bg_fill = ACCENT_CONTAINER;
    v.widgets.noninteractive.bg_fill = PANEL;
    for w in [
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
    ] {
        w.corner_radius = CornerRadius::same(8);
    }
    v.widgets.inactive.bg_fill = PANEL_HI;
    v.widgets.inactive.weak_bg_fill = PANEL_HI;
    v.widgets.hovered.bg_fill = Color32::from_rgb(0x33, 0x35, 0x3A);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x33, 0x35, 0x3A);
    v.window_corner_radius = CornerRadius::same(14);
    ctx.set_visuals(v);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        s.spacing.item_spacing = Vec2::new(10.0, 10.0);
        s.spacing.button_padding = Vec2::new(14.0, 7.0);
    });
}

fn fmt_size(b: u64) -> String {
    if b >= 1 << 20 {
        format!("{:.1} MB", b as f64 / (1u64 << 20) as f64)
    } else {
        format!("{} KB", (b / 1024).max(1))
    }
}

fn fmt_time(ts: i64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_opt(ts, 0)
        .single()
        .map(|d| d.format("%b %d, %Y  %H:%M").to_string())
        .unwrap_or_default()
}

fn pill(ui: &mut egui::Ui, text: &str, c: Color32) {
    egui::Frame::new()
        .fill(c.gamma_multiply(0.18))
        .corner_radius(CornerRadius::same(20))
        .inner_margin(egui::Margin::symmetric(10, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).color(c).size(12.0).strong())
        });
}

fn primary(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(ON_ACCENT).strong()).fill(ACCENT)
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if let Some((_, _, t)) = &self.toast {
            if t.elapsed().as_secs() > 6 {
                self.toast = None;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs(1));
            }
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(BG)
                    .inner_margin(egui::Margin::same(24)),
            )
            .show(ui, |ui| {
                if matches!(&self.store, Ok(s) if s.sources.is_empty()) {
                    self.welcome(ui);
                    return;
                }
                self.header(ui);
                ui.add_space(6.0);
                self.slot_list(ui);
            });
        self.modals(&ctx);
        self.toast_overlay(&ctx);
    }
}

impl App {
    fn pick_source(&mut self) {
        let start = self
            .store
            .as_ref()
            .ok()
            .and_then(|s| s.sources.last().cloned());
        let mut dlg = rfd::FileDialog::new().set_title("Select a save folder");
        if let Some(d) = start {
            dlg = dlg.set_directory(d);
        }
        let Some(dir) = dlg.pick_folder() else { return };
        let r = match &mut self.store {
            Ok(s) => s.add_source(dir),
            Err(e) => Err(e.clone()),
        };
        match r {
            Ok(()) => {
                self.say("Save folder added", GOOD);
                self.sync_now(true);
            }
            Err(e) => self.say(e, BAD),
        }
        self.refresh();
    }

    fn sync_now(&mut self, quiet: bool) {
        let r = match &self.store {
            Ok(s) => s.sync_sources(),
            Err(e) => Err(e.clone()),
        };
        match r {
            Ok(0) if !quiet => self.say("All save folders already match", GOOD),
            Ok(0) => {}
            Ok(n) => self.say(format!("Synced {n} save folder(s)"), GOOD),
            Err(e) => self.say(e, BAD),
        }
        self.refresh();
    }

    fn welcome(&mut self, ui: &mut egui::Ui) {
        ui.add_space(70.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new("SAVE MANAGER")
                    .size(30.0)
                    .strong()
                    .color(ACCENT),
            );
            ui.add_space(8.0);
            ui.label(RichText::new("Pick the folder where your game stores its saves.").size(15.0));
            ui.label(
                RichText::new("Works with any runner or launcher. You can add more folders later.")
                    .color(MUTED),
            );
            ui.add_space(18.0);
            if ui.add(primary("📁  Choose save folder")).clicked() {
                self.pick_source();
            }
        });
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("SAVE MANAGER")
                        .size(26.0)
                        .strong()
                        .color(ACCENT),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(
                        self.store.is_ok() && self.live_hash.is_some(),
                        primary("＋  Export current save"),
                    )
                    .clicked()
                {
                    self.modal_err = None;
                    self.modal = Modal::Export(String::new());
                }
                if ui
                    .add_enabled(self.store.is_ok(), egui::Button::new("New save"))
                    .on_hover_text("Start fresh with an empty save")
                    .clicked()
                {
                    self.modal_err = None;
                    self.modal = Modal::NewSave(String::new());
                }
            });
        });

        // Status card
        let (txt, col) = match (&self.store, &self.live_hash) {
            (Err(e), _) => (e.clone(), BAD),
            (_, None) => ("No save found in the chosen folder".to_string(), MUTED),
            (Ok(_), Some(h)) => match self
                .slots
                .iter()
                .find(|s| Some(&s.id) == self.active.as_ref())
            {
                Some(s) if &s.meta.hash == h => {
                    (format!("Active  “{}”  ·  in sync", s.meta.name), GOOD)
                }
                Some(s) => (
                    format!(
                        "Active  “{}”  ·  changes not yet saved to library",
                        s.meta.name
                    ),
                    WARN,
                ),
                None => (
                    "Current save isn't in your library — export it to keep it safe".to_string(),
                    WARN,
                ),
            },
        };
        egui::Frame::new()
            .fill(PANEL)
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::symmetric(16, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("●").color(col));
                    ui.label(RichText::new(txt).color(col).strong());
                });
            });
        self.sources_section(ui);
    }

    fn sources_section(&mut self, ui: &mut egui::Ui) {
        let Ok(store) = &self.store else { return };
        let sources: Vec<(String, bool)> = store
            .sources
            .iter()
            .map(|d| (d.display().to_string(), store.primary.as_ref() == Some(d)))
            .collect();
        let (mut add, mut sync, mut remove) = (false, false, None::<usize>);
        let mut star = None::<usize>;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("SAVE FOLDERS")
                    .size(12.0)
                    .color(MUTED)
                    .strong(),
            );
            if self.sources_differ {
                pill(ui, "OUT OF SYNC", WARN);
            }
        });
        for (i, (d, primary)) in sources.iter().enumerate() {
            ui.horizontal(|ui| {
                let (icon, col, tip) = if *primary {
                    (
                        "★",
                        WARN,
                        "Primary: its save overrides the other folders. Click to unstar",
                    )
                } else {
                    (
                        "☆",
                        MUTED,
                        "Make primary: its save will override the other folders",
                    )
                };
                if ui
                    .add(
                        egui::Button::new(RichText::new(icon).color(col))
                            .small()
                            .frame(false),
                    )
                    .on_hover_text(tip)
                    .clicked()
                {
                    star = Some(i);
                }
                ui.label(RichText::new(d).size(12.0).color(MUTED));
                if sources.len() > 1
                    && ui
                        .small_button("✕")
                        .on_hover_text("Stop managing this folder (files are kept)")
                        .clicked()
                {
                    remove = Some(i);
                }
            });
        }
        ui.horizontal(|ui| {
            add = ui.small_button("＋ Add folder").clicked();
            sync = ui
                .add_enabled(sources.len() > 1, egui::Button::new("⇄ Sync now").small())
                .on_hover_text("Copy the most recent save to every folder")
                .clicked();
        });
        if add {
            self.pick_source();
        }
        if sync {
            self.sync_now(false);
        }
        if let Some(i) = star {
            let r = match &mut self.store {
                Ok(s) => s.toggle_primary(i),
                Err(e) => Err(e.clone()),
            };
            match r {
                Ok(()) => {
                    self.say("Primary folder updated — press Sync now to apply", GOOD);
                    self.refresh();
                }
                Err(e) => self.say(e, BAD),
            }
        }
        if let Some(i) = remove {
            let r = match &mut self.store {
                Ok(s) => s.remove_source(i),
                Err(e) => Err(e.clone()),
            };
            match r {
                Ok(()) => self.say("Folder removed", GOOD),
                Err(e) => self.say(e, BAD),
            }
            self.refresh();
        }
    }

    fn slot_list(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.label(RichText::new("YOUR SAVES").size(12.0).color(MUTED).strong());
        if self.slots.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new("Nothing exported yet")
                        .size(18.0)
                        .color(MUTED),
                );
                ui.label(
                    RichText::new("Export your current save to start your library.").color(MUTED),
                );
            });
            return;
        }
        let slots = self.slots.clone();
        let mut action: Option<Modal> = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for s in &slots {
                    let active = Some(&s.id) == self.active.as_ref();
                    egui::Frame::new()
                        .fill(PANEL)
                        .stroke(if active {
                            Stroke::new(1.5, ACCENT2)
                        } else {
                            Stroke::new(1.0, PANEL_HI)
                        })
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(egui::Margin::same(16))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(&s.meta.name).size(17.0).strong());
                                        if active {
                                            pill(ui, "ACTIVE", ACCENT2);
                                        }
                                    });
                                    ui.label(
                                        RichText::new(format!(
                                            "Updated {}  ·  {}  ·  {} files",
                                            fmt_time(s.meta.updated),
                                            fmt_size(s.meta.size),
                                            s.meta.files
                                        ))
                                        .size(12.0)
                                        .color(MUTED),
                                    );
                                });
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .add(egui::Button::new(RichText::new("🗑").color(BAD)))
                                            .on_hover_text("Delete")
                                            .clicked()
                                        {
                                            action = Some(Modal::ConfirmDelete(s.id.clone()));
                                        }
                                        if ui
                                            .button("Duplicate")
                                            .on_hover_text("Copy this save under a new name")
                                            .clicked()
                                        {
                                            self.modal_err = None;
                                            action = Some(Modal::Duplicate(
                                                s.id.clone(),
                                                format!("{} copy", s.meta.name),
                                            ));
                                        }
                                        if ui.button("✏").on_hover_text("Rename").clicked() {
                                            self.modal_err = None;
                                            action = Some(Modal::Rename(
                                                s.id.clone(),
                                                s.meta.name.clone(),
                                            ));
                                        }
                                        if !active && ui.add(primary("⇄  Swap")).clicked() {
                                            action = Some(Modal::ConfirmLoad(s.id.clone()));
                                        }
                                    },
                                );
                            });
                        });
                }
            });
        if let Some(a) = action {
            self.modal = a;
        }
    }

    fn toast_overlay(&self, ctx: &egui::Context) {
        let Some((msg, c, _)) = &self.toast else {
            return;
        };
        egui::Area::new(egui::Id::unique("toast"))
            .order(egui::Order::Tooltip)
            .anchor(egui::Align2::RIGHT_BOTTOM, Vec2::new(-20.0, -20.0))
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(PANEL_HI)
                    .stroke(Stroke::new(1.0, c.gamma_multiply(0.6)))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::symmetric(14, 10))
                    .shadow(egui::Shadow {
                        offset: [0, 2],
                        blur: 12,
                        spread: 0,
                        color: Color32::from_black_alpha(120),
                    })
                    .show(ui, |ui| {
                        ui.set_max_width(320.0);
                        ui.label(RichText::new(msg).color(*c).size(13.0));
                    });
            });
    }

    fn name_of(&self, id: &str) -> String {
        self.slots
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.meta.name.clone())
            .unwrap_or_default()
    }

    fn modals(&mut self, ctx: &egui::Context) {
        let modal = std::mem::replace(&mut self.modal, Modal::None);
        let (title, body): (&str, Option<String>) = match &modal {
            Modal::None => return,
            Modal::Export(_) => ("Export current save", None),
            Modal::NewSave(_) => (
                "New save",
                Some("Starts with an empty save folder. Your current progress is stored in your library first. Make sure the game is closed.".to_string()),
            ),
            Modal::Duplicate(id, _) => ("Duplicate save", Some(format!("Copy “{}” under a new name.", self.name_of(id)))),
            Modal::Rename(id, _) => ("Rename save", Some(format!("Choose a new name for “{}”.", self.name_of(id)))),
            Modal::ConfirmLoad(id) => (
                "Switch save",
                Some(format!(
                    "Load “{}” into the game? Your current progress is saved to your library first, so nothing is lost. Make sure the game is closed.",
                    self.name_of(id)
                )),
            ),
            Modal::ConfirmDelete(id) => (
                "Delete save",
                Some(format!("Permanently delete “{}” from your library? The game's own folder is not touched.", self.name_of(id))),
            ),
        };

        let mut next = None::<Modal>;
        let mut keep = true;
        let mut modal = modal;
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(380.0, 0.0))
            .show(ctx, |ui| {
                if let Some(b) = &body {
                    ui.label(b);
                }
                if let Modal::Export(name)
                | Modal::NewSave(name)
                | Modal::Duplicate(_, name)
                | Modal::Rename(_, name) = &mut modal
                {
                    ui.label(RichText::new("Name this save").color(MUTED));
                    let r = ui.add(
                        egui::TextEdit::singleline(name)
                            .hint_text("e.g. Solo playthrough")
                            .desired_width(f32::INFINITY),
                    );
                    r.request_focus();
                    if let Some(err) = &self.modal_err {
                        ui.label(RichText::new(err).color(BAD));
                    }
                }
                ui.horizontal(|ui| {
                    let confirm = match &modal {
                        Modal::Export(_) => "Export",
                        Modal::NewSave(_) => "Create",
                        Modal::Duplicate(..) => "Duplicate",
                        Modal::Rename(..) => "Rename",
                        Modal::ConfirmLoad(_) => "Swap",
                        _ => "Delete",
                    };
                    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if ui.add(primary(confirm)).clicked() || enter {
                        next = Some(std::mem::replace(&mut modal, Modal::None));
                        keep = false;
                    }
                    if ui.button("Cancel").clicked()
                        || ui.input(|i| i.key_pressed(egui::Key::Escape))
                    {
                        modal = Modal::None;
                        keep = false;
                    }
                });
            });

        if keep {
            self.modal = modal;
            return;
        }
        match next {
            Some(Modal::Export(name)) => {
                let n = name.clone();
                if !self.run(|s| s.export(&n), format!("Exported “{}”", name.trim())) {
                    self.modal = Modal::Export(name);
                }
            }
            Some(Modal::NewSave(name)) => {
                let n = name.clone();
                if !self.run(
                    |s| s.new_blank(&n),
                    format!("Started new save “{}” — launch the game", name.trim()),
                ) {
                    self.modal = Modal::NewSave(name);
                }
            }
            Some(Modal::Duplicate(id, name)) => {
                let n = name.clone();
                let src = id.clone();
                if !self.run(
                    |s| s.duplicate(&src, &n),
                    format!("Duplicated as “{}”", name.trim()),
                ) {
                    self.modal = Modal::Duplicate(id, name);
                }
            }
            Some(Modal::Rename(id, name)) => {
                let (i, n) = (id.clone(), name.clone());
                if !self.run(
                    |s| s.rename(&i, &n),
                    format!("Renamed to “{}”", name.trim()),
                ) {
                    self.modal = Modal::Rename(id, name);
                }
            }
            Some(Modal::ConfirmLoad(id)) => {
                let n = self.name_of(&id);
                self.run(
                    |s| s.load(&id),
                    format!("Loaded “{n}” — launch the game and play"),
                );
            }
            Some(Modal::ConfirmDelete(id)) => {
                let n = self.name_of(&id);
                self.run(|s| s.delete(&id), format!("Deleted “{n}”"));
            }
            _ => {}
        }
    }
}

fn main() -> eframe::Result {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([760.0, 700.0])
            .with_min_inner_size([680.0, 400.0])
            .with_title("GTA VI Save Manager"),
        ..Default::default()
    };
    eframe::run_native(
        "GTA VI Save Manager",
        opts,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
}
