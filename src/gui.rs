//! Interface de configuration (lancée quand l'exe est ouvert sans argument).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui;

use crate::config::{Action, Config, MonitorConfig};

pub fn run() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Ultimate Power Sync")
            .with_inner_size([860.0, 640.0])
            .with_min_inner_size([700.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native("Ultimate Power Sync", options, Box::new(|_cc| Ok(Box::new(App::new()))))
}

struct App {
    cfg: Config,
    detected: Vec<(String, String)>,
    status: Arc<Mutex<String>>,
    busy: Arc<Mutex<bool>>,
    service_status: String,
    fast_startup: Option<bool>,
    dirty: bool,
    was_busy: bool,
}

impl App {
    fn new() -> Self {
        let mut app = App {
            cfg: Config::load(),
            detected: Vec::new(),
            status: Arc::new(Mutex::new(String::new())),
            busy: Arc::new(Mutex::new(false)),
            service_status: String::new(),
            fast_startup: None,
            dirty: false,
            was_busy: false,
        };
        app.refresh_monitors();
        app.refresh_system();
        app
    }

    fn set_status(&self, s: impl Into<String>) {
        *self.status.lock().unwrap() = s.into();
    }

    fn refresh_monitors(&mut self) {
        self.detected = crate::ddc::list();
        let mut added = 0;
        for (id, name) in &self.detected {
            match self.cfg.monitors.iter_mut().find(|m| m.id.eq_ignore_ascii_case(id)) {
                Some(m) => m.name = name.clone(),
                None => {
                    self.cfg.monitors.push(MonitorConfig { id: id.clone(), name: name.clone(), ..Default::default() });
                    added += 1;
                }
            }
        }
        if added > 0 {
            self.dirty = true;
        }
        self.set_status(format!("{} écran(s) détecté(s).", self.detected.len()));
    }

    fn refresh_system(&mut self) {
        self.service_status = crate::service::status_text();
        self.fast_startup = crate::system::fast_startup_enabled();
    }

    /// Exécute `f` dans un thread, affiche son résultat dans la barre d'état.
    fn background<F>(&self, ctx: &egui::Context, label: &str, f: F)
    where
        F: FnOnce() -> String + Send + 'static,
    {
        if std::mem::replace(&mut *self.busy.lock().unwrap(), true) {
            return;
        }
        self.set_status(format!("{label}…"));
        let (status, busy, ctx) = (self.status.clone(), self.busy.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = f();
            *status.lock().unwrap() = r;
            *busy.lock().unwrap() = false;
            ctx.request_repaint();
        });
    }

    fn save(&mut self) -> bool {
        match self.cfg.save() {
            Ok(()) => {
                self.dirty = false;
                self.set_status(format!("Configuration enregistrée : {}", crate::config::config_path().display()));
                true
            }
            Err(e) => {
                self.set_status(format!("Impossible d'enregistrer : {e}"));
                false
            }
        }
    }

    fn monitors_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Écrans");
            if ui.button("⟳ Rafraîchir").clicked() {
                self.refresh_monitors();
            }
        });
        ui.label("Extinction (commande DDC/CI 0xD6) — Standard : 5. Compatibilité 1 : 4 puis 5. Compatibilité 2 : 4 seul, \
pour les écrans où 4 suffit à éteindre et où 5 les bloque (il faut alors les débrancher).");
        ui.add_space(4.0);

        let ctx = ui.ctx().clone();
        let delay = self.cfg.options.command_delay_ms;
        let mut remove = None;
        let mut test: Option<(MonitorConfig, Action)> = None;
        let mut changed = false;

        egui::Grid::new("monitors").num_columns(7).striped(true).spacing([12.0, 6.0]).show(ui, |ui| {
            for h in ["Écran", "Allumer au démarrage", "Éteindre à l'arrêt", "Mode d'extinction", "Valeur ON", "Test", ""] {
                ui.strong(h);
            }
            ui.end_row();

            for (i, m) in self.cfg.monitors.iter_mut().enumerate() {
                let present = self.detected.iter().any(|(d, _)| d.eq_ignore_ascii_case(&m.id));
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new(&m.name).strong());
                    let id = egui::RichText::new(&m.id).small().weak();
                    ui.label(if present { id } else { id.color(egui::Color32::from_rgb(200, 90, 60)) });
                    if !present {
                        ui.label(egui::RichText::new("non détecté").small().color(egui::Color32::from_rgb(200, 90, 60)));
                    }
                });
                changed |= ui.checkbox(&mut m.on_boot, "").changed();
                changed |= ui.checkbox(&mut m.on_shutdown, "").changed();
                egui::ComboBox::from_id_salt(("off_mode", i))
                    .selected_text(m.off_mode.label())
                    .width(190.0)
                    .show_ui(ui, |ui| {
                        for mode in crate::config::OffMode::ALL {
                            changed |= ui.selectable_value(&mut m.off_mode, mode, mode.label()).changed();
                        }
                    });
                changed |= ui
                    .add(egui::DragValue::new(&mut m.on_value).range(1..=5))
                    .on_hover_text("Valeur envoyée pour allumer (1 en standard).")
                    .changed();
                ui.add_enabled_ui(present, |ui| {
                    ui.horizontal(|ui| {
                        if ui.button("ON").clicked() {
                            test = Some((m.clone(), Action::On));
                        }
                        if ui.button("OFF").clicked() {
                            test = Some((m.clone(), Action::Off));
                        }
                    });
                });
                if !present {
                    if ui.button("🗑").on_hover_text("Retirer de la configuration").clicked() {
                        remove = Some(i);
                    }
                } else {
                    ui.label("");
                }
                ui.end_row();
            }
        });

        if changed {
            self.dirty = true;
        }
        if let Some(i) = remove {
            self.cfg.monitors.remove(i);
            self.dirty = true;
        }
        if let Some((m, action)) = test {
            self.background(&ctx, &format!("Test {} sur {}", action.as_str(), m.name), move || {
                let t0 = std::time::Instant::now();
                match crate::ddc::test_single(&m, action, delay) {
                    Ok(()) => format!("{} : {} OK ({} ms)", m.name, action.as_str(), t0.elapsed().as_millis()),
                    Err(e) => format!("{} : {e}", m.name),
                }
            });
        }

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            for (label, action) in [("Tout allumer (démarrage)", Action::On), ("Tout éteindre (arrêt)", Action::Off)] {
                if ui.button(label).clicked() {
                    let cfg = self.cfg.clone();
                    self.background(&ctx, label, move || {
                        let t0 = std::time::Instant::now();
                        let f = crate::ddc::run_action(&cfg, action, false, true);
                        format!("{label} : {f} échec(s), {} ms", t0.elapsed().as_millis())
                    });
                }
            }
        });
    }

    fn ha_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Home Assistant");
        let ha = &mut self.cfg.home_assistant;
        let mut changed = ui.checkbox(&mut ha.enabled, "Envoyer l'état du PC à Home Assistant (webhook)").changed();
        egui::Grid::new("ha").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label("URL");
            changed |= ui.add(egui::TextEdit::singleline(&mut ha.url).desired_width(360.0)).changed();
            ui.end_row();
            ui.label("ID du webhook");
            changed |= ui.add(egui::TextEdit::singleline(&mut ha.webhook_id).desired_width(360.0)).changed();
            ui.end_row();
        });
        ui.label(
            egui::RichText::new(format!(
                "POST {}/api/webhook/{}  —  corps : {{\"state\": \"on\" | \"off\", \"source\": …}}",
                ha.url.trim_end_matches('/'),
                ha.webhook_id
            ))
            .small()
            .weak(),
        );
        if changed {
            self.dirty = true;
        }
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            for action in [Action::On, Action::Off] {
                if ui.button(format!("Tester « {} »", action.as_str())).clicked() {
                    let ha = self.cfg.home_assistant.clone();
                    self.background(&ctx, "Envoi à Home Assistant", move || {
                        match crate::ha::send_once(&ha, action, "test", Duration::from_secs(5)) {
                            Ok(()) => format!("Home Assistant : « {} » envoyé.", action.as_str()),
                            Err(e) => format!("Home Assistant : échec ({e})"),
                        }
                    });
                }
            }
        });
    }

    fn options_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Options");
        let uses_4_then_5 = self.cfg.monitors.iter().any(|m| m.off_mode == crate::config::OffMode::FourThenFive);
        let o = &mut self.cfg.options;
        let mut changed = ui
            .checkbox(&mut o.handle_sleep, "Réagir aussi à la veille / hibernation (nécessaire si le démarrage rapide est actif)")
            .changed();
        egui::Grid::new("opts").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            if uses_4_then_5 {
                ui.label("Mode « 4 puis 5 » : pause entre le 4 et le 5 (ms)").on_hover_text(
                    "Temps d'attente entre l'envoi du 4 et l'envoi du 5 à un MÊME écran. \
Les écrans différents sont toujours traités en même temps, sans pause entre eux.",
                );
                changed |= ui.add(egui::DragValue::new(&mut o.command_delay_ms).range(0..=2000)).changed();
                ui.end_row();
            }
            ui.label("Au démarrage du PC : temps max. laissé à Windows pour détecter les écrans (s)")
                .on_hover_text("Au démarrage, Windows peut mettre quelques secondes à détecter les écrans. \
L'application les cherche en boucle et allume chacun dès qu'il apparaît. \
Si un écran n'est toujours pas détecté au bout de ce temps, elle abandonne pour cet écran. \
Ce n'est pas un délai ajouté : si les écrans sont détectés tout de suite, ils s'allument tout de suite.");
            changed |= ui.add(egui::DragValue::new(&mut o.wait_monitors_s).range(0..=300)).changed();
            ui.end_row();
            ui.label("Webhook à l'allumage : nombre d'essais max.")
                .on_hover_text("Au boot, le réseau n'est pas toujours prêt. Au-delà de ce nombre d'essais, on abandonne.");
            changed |= ui.add(egui::DragValue::new(&mut o.webhook_attempts).range(1..=100)).changed();
            ui.end_row();
            ui.label("Webhook : pause entre deux essais (s)");
            changed |= ui.add(egui::DragValue::new(&mut o.webhook_retry_interval_s).range(0..=300)).changed();
            ui.end_row();
        });
        if changed {
            self.dirty = true;
        }
    }

    fn system_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Service Windows");
        ui.label(format!("État : {}", self.service_status));
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            let label = if crate::service::is_installed() { "Réinstaller / mettre à jour" } else { "Installer le service" };
            if ui.button(label).clicked() && self.save() {
                self.background(&ctx, "Installation (autorisation administrateur)", || {
                    match crate::system::run_elevated("--install") {
                        Ok(0) => "Service installé et démarré.".into(),
                        Ok(c) => format!("Installation échouée (code {c}), voir le journal."),
                        Err(e) => e,
                    }
                });
            }
            if ui.button("Désinstaller").clicked() {
                self.background(&ctx, "Désinstallation (autorisation administrateur)", || {
                    match crate::system::run_elevated("--uninstall") {
                        Ok(0) => "Service désinstallé.".into(),
                        Ok(c) => format!("Désinstallation échouée (code {c}), voir le journal."),
                        Err(e) => e,
                    }
                });
            }
            if ui.button("Ouvrir le journal").clicked() {
                let _ = std::process::Command::new("notepad").arg(crate::config::data_dir().join("log.txt")).spawn();
            }
        });

        ui.add_space(4.0);
        match self.fast_startup {
            Some(true) => {
                ui.horizontal(|ui| {
                    ui.colored_label(egui::Color32::from_rgb(220, 150, 40), "⚠ Le démarrage rapide de Windows est actif : « Arrêter » met le système en hibernation, l'arrêt est alors traité comme une veille.");
                });
                if ui.button("Désactiver le démarrage rapide").clicked() {
                    self.background(&ctx, "Désactivation du démarrage rapide", || {
                        match crate::system::run_elevated("--disable-fast-startup") {
                            Ok(0) => "Démarrage rapide désactivé.".into(),
                            Ok(c) => format!("Échec (code {c})."),
                            Err(e) => e,
                        }
                    });
                }
            }
            Some(false) => {
                ui.label("Démarrage rapide de Windows : désactivé ✔");
            }
            None => {}
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let busy = *self.busy.lock().unwrap();
        // Rafraîchit l'état du service à la fin d'une opération en arrière-plan.
        if self.was_busy && !busy {
            self.refresh_system();
        }
        self.was_busy = busy;

        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                if busy {
                    ui.spinner();
                }
                ui.label(self.status.lock().unwrap().clone());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let text = if self.dirty { "💾 Enregistrer *" } else { "💾 Enregistrer" };
                    if ui.button(text).clicked() {
                        self.save();
                        self.refresh_system();
                    }
                });
            });
        });

        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    self.monitors_ui(ui);
                    ui.separator();
                    self.ha_ui(ui);
                    ui.separator();
                    self.options_ui(ui);
                    ui.separator();
                    self.system_ui(ui);
                });
            });
        });
    }
}
