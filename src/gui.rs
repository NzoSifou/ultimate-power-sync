//! Interface de configuration (lancée quand l'exe est ouvert sans argument).
//! Reproduction du design « Ultimate Power Sync » (2026).

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, Id, Key, KeyboardShortcut, Modifiers, Rect, Sense, Ui, ViewportCommand, pos2,
    vec2,
};

use crate::config::{Action, Config, MonitorConfig, OffMode};
use crate::ddc::{MonitorInfo, PowerState};
use crate::service::SvcState;
use crate::ui::{self, BtnStyle, col, ic};

const SIDEBAR_W: f32 = 232.0;
const TITLE_H: f32 = 44.0;
const DETAIL_W: f32 = 340.0;

pub fn run() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Ultimate Power Sync")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([1080.0, 680.0])
            .with_decorations(false),
        ..Default::default()
    };
    eframe::run_native(
        "Ultimate Power Sync",
        options,
        Box::new(|cc| {
            ui::setup(&cc.egui_ctx);
            Ok(Box::new(App::new(cc.egui_ctx.clone())))
        }),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Screens,
    Seq,
    Ha,
    Svc,
    Log,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Ok,
    Warn,
    Info,
}

enum Msg {
    Toast(String, Kind),
    States(HashMap<String, PowerState>),
    Done(Vec<(String, Option<PowerState>)>),
    HaLast(String, bool),
    System,
}

#[derive(Clone)]
struct LogRow {
    t: String,
    msg: String,
    lvl: Kind,
    err: bool,
}

struct App {
    ctx: egui::Context,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    cfg: Config,
    saved: Config,
    detected: Vec<MonitorInfo>,
    states: HashMap<String, PowerState>,
    pending: HashSet<String>,
    sel: Option<String>,
    page: Page,
    seq_boot: bool,
    prev_on: bool,
    toast: Option<(String, Kind, f64)>,
    ha_test: Option<(String, bool)>,
    svc: SvcState,
    fast: Option<bool>,
    log_rows: Vec<LogRow>,
    log_read_at: f64,
    host: String,
    window_styled: bool,
}

fn uid(x: impl std::hash::Hash + std::fmt::Debug) -> Id {
    Id::unique(x)
}

impl App {
    fn new(ctx: egui::Context) -> Self {
        let (tx, rx) = channel();
        let cfg = Config::load();
        let mut app = App {
            ctx,
            tx,
            rx,
            saved: cfg.clone(),
            cfg,
            detected: Vec::new(),
            states: HashMap::new(),
            pending: HashSet::new(),
            sel: None,
            page: match std::env::var("UPS_PAGE").as_deref() {
                Ok("seq") => Page::Seq,
                Ok("ha") => Page::Ha,
                Ok("svc") => Page::Svc,
                Ok("log") => Page::Log,
                _ => Page::Screens,
            },
            seq_boot: std::env::var("UPS_SEQ").as_deref() != Ok("off"),
            prev_on: true,
            toast: None,
            ha_test: None,
            svc: SvcState::Other,
            fast: None,
            log_rows: Vec::new(),
            log_read_at: -100.0,
            host: std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into()),
            window_styled: false,
        };
        app.refresh(false);
        if std::env::var_os("UPS_SYNC_STATES").is_some() {
            // Diagnostic : lecture synchrone des états (captures d'écran).
            app.states = crate::ddc::read_power_states();
        }
        app.refresh_system();
        app.read_log();
        app
    }

    // -----------------------------------------------------------------------
    // Données
    // -----------------------------------------------------------------------

    fn spawn(&self, f: impl FnOnce(&Sender<Msg>) + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            f(&tx);
            ctx.request_repaint();
        });
    }

    fn toast(&mut self, text: impl Into<String>, kind: Kind) {
        let now = self.ctx.input(|i| i.time);
        self.toast = Some((text.into(), kind, now));
    }

    /// Écrans présents, triés de gauche à droite (numérotation).
    fn present(&self) -> Vec<MonitorInfo> {
        let mut v = self.detected.clone();
        v.sort_by_key(|m| (m.rect[0], m.rect[1]));
        v
    }

    fn is_present(&self, id: &str) -> bool {
        self.detected.iter().any(|d| d.id.eq_ignore_ascii_case(id))
    }

    fn refresh(&mut self, notify: bool) {
        self.detected = crate::ddc::list_info();
        for d in &self.detected {
            match self.cfg.monitors.iter_mut().find(|m| m.id.eq_ignore_ascii_case(&d.id)) {
                Some(m) => {
                    if m.name != d.name {
                        m.name = d.name.clone();
                    }
                }
                None => self.cfg.monitors.push(MonitorConfig { id: d.id.clone(), name: d.name.clone(), ..Default::default() }),
            }
        }
        let sel_ok = self.sel.as_ref().is_some_and(|s| self.cfg.monitors.iter().any(|m| &m.id == s));
        if !sel_ok {
            self.sel = self
                .detected
                .iter()
                .find(|d| d.primary)
                .map(|d| d.id.clone())
                .or_else(|| self.cfg.monitors.first().map(|m| m.id.clone()));
        }
        let n = self.detected.len();
        if notify {
            self.toast(format!("{n} écran(s) détecté(s)."), Kind::Info);
            crate::log::log(&format!("{n} écran(s) détecté(s)"));
        }
        self.spawn(|tx| {
            let _ = tx.send(Msg::States(crate::ddc::read_power_states()));
        });
    }

    fn refresh_system(&mut self) {
        self.svc = crate::service::status();
        self.fast = crate::system::fast_startup_enabled();
    }

    fn read_log(&mut self) {
        let path = crate::config::data_dir().join("log.txt");
        let bytes = std::fs::read(&path).unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        let mut rows: Vec<LogRow> = text
            .lines()
            .filter_map(|l| {
                let l = l.trim_end();
                if l.len() < 24 {
                    return None;
                }
                let t = l.get(11..19)?.to_string();
                let msg = l.find("] ").map(|i| l[i + 2..].trim().to_string()).unwrap_or_else(|| l[24..].to_string());
                let low = msg.to_lowercase();
                let zero_fail = low.contains("(0 échec") || low.contains(" 0 échec");
                let err = !zero_fail && ["échec", "erreur", "injoignable", "impossible"].iter().any(|k| low.contains(k));
                let lvl = if err || ["non détecté", "nouvel essai", "délai dépassé"].iter().any(|k| low.contains(k)) {
                    Kind::Warn
                } else if [" ok", "envoyé", "installé", "enregistrée", "désactivé"].iter().any(|k| low.contains(k)) {
                    Kind::Ok
                } else {
                    Kind::Info
                };
                Some(LogRow { t, msg, lvl, err })
            })
            .collect();
        rows.reverse();
        rows.truncate(500);
        self.log_rows = rows;
        self.log_read_at = self.ctx.input(|i| i.time);
    }

    /// Dernier envoi à Home Assistant connu du journal.
    fn ha_last_from_log(&self) -> Option<String> {
        self.log_rows.iter().find_map(|r| {
            let rest = r.msg.strip_prefix("Home Assistant : « ")?;
            let (state, rest) = rest.split_once(" »")?;
            let src = rest.split("(source ").nth(1)?.split(')').next()?;
            let when = match src {
                "boot" => "au démarrage",
                "shutdown" => "à l'arrêt",
                "suspend" => "à la mise en veille",
                "resume" => "à la reprise",
                "manual" => "manuel",
                _ => "test",
            };
            Some(format!("Dernier envoi : « {state} » {when}, {}", &r.t[..5]))
        })
    }

    fn save(&mut self) {
        match self.cfg.save() {
            Ok(()) => {
                self.saved = self.cfg.clone();
                crate::log::log("Configuration enregistrée : config.toml");
                self.toast("Configuration enregistrée", Kind::Ok);
            }
            Err(e) => self.toast(format!("Impossible d'enregistrer : {e}"), Kind::Warn),
        }
    }

    fn dirty(&self) -> bool {
        self.cfg != self.saved
    }

    fn mon(&self, id: &str) -> Option<&MonitorConfig> {
        self.cfg.monitors.iter().find(|m| m.id == id)
    }

    fn mon_mut(&mut self, id: &str) -> Option<&mut MonitorConfig> {
        self.cfg.monitors.iter_mut().find(|m| m.id == id)
    }

    fn off_state(m: &MonitorConfig) -> PowerState {
        if m.off_mode == OffMode::FourOnly { PowerState::Standby } else { PowerState::Off }
    }

    /// Test d'un ou plusieurs écrans (boutons Tester / Tout allumer / Tout éteindre).
    fn run_test(&mut self, ids: Vec<String>, action: Action, label: String) {
        if !self.pending.is_empty() || ids.is_empty() {
            return;
        }
        let mons: Vec<MonitorConfig> = ids.iter().filter_map(|id| self.mon(id).cloned()).collect();
        self.pending.extend(ids);
        let delay = self.cfg.options.command_delay_ms;
        self.spawn(move |tx| {
            let t0 = std::time::Instant::now();
            let results: Vec<(String, bool)> = std::thread::scope(|s| {
                let hs: Vec<_> = mons
                    .iter()
                    .map(|m| s.spawn(move || (m.id.clone(), crate::ddc::test_single(m, action, delay).is_ok())))
                    .collect();
                hs.into_iter().map(|h| h.join().unwrap()).collect()
            });
            let ms = t0.elapsed().as_millis();
            let fails = results.iter().filter(|r| !r.1).count();
            let text = if fails == 0 {
                format!("{label} : {} OK ({ms} ms)", action.as_str())
            } else {
                format!("{label} : {fails} échec(s) ({ms} ms)")
            };
            crate::log::log(&text);
            let _ = tx.send(Msg::Toast(text, if fails == 0 { Kind::Ok } else { Kind::Warn }));
            let done = results
                .into_iter()
                .map(|(id, ok)| {
                    let m = mons.iter().find(|m| m.id == id).unwrap();
                    let st = ok.then(|| if action == Action::On { PowerState::On } else { App::off_state(m) });
                    (id, st)
                })
                .collect();
            let _ = tx.send(Msg::Done(done));
        });
    }

    fn elevated(&mut self, args: &'static str, ok: &'static str, fail: &'static str) {
        if args == "--install" && self.dirty() {
            self.save();
        }
        self.spawn(move |tx| {
            let (text, kind) = match crate::system::run_elevated(args) {
                Ok(0) => (ok.to_string(), Kind::Ok),
                Ok(c) => (format!("{fail} (code {c}), voir le journal."), Kind::Warn),
                Err(e) => (e, Kind::Warn),
            };
            let _ = tx.send(Msg::Toast(text, kind));
            let _ = tx.send(Msg::System);
        });
    }

    fn handle_messages(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Toast(t, k) => self.toast(t, k),
                Msg::States(s) => self.states = s,
                Msg::Done(v) => {
                    for (id, st) in v {
                        self.pending.remove(&id);
                        if let Some(st) = st {
                            self.states.insert(id, st);
                        }
                    }
                    self.read_log();
                }
                Msg::HaLast(t, ok) => {
                    self.ha_test = Some((t, ok));
                    self.read_log();
                }
                Msg::System => {
                    self.refresh_system();
                    self.read_log();
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Fenêtre
    // -----------------------------------------------------------------------

    fn style_native_window(&mut self) {
        if self.window_styled {
            return;
        }
        use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
        let hwnd = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow() };
        if hwnd.0.is_null() {
            return;
        }
        let pref = DWMWCP_ROUND;
        unsafe {
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &pref as *const _ as *const _, 4);
        }
        self.window_styled = true;
    }

    fn background(&self, p: &egui::Painter, r: Rect) {
        p.rect_filled(r, CornerRadius::ZERO, col::BG);
        let sx = r.width() / 1280.0;
        let sy = r.height() / 820.0;
        ui::blob(p, pos2(r.left() + 170.0 * sx, r.top() + 90.0 * sy), 310.0, 140.0, col::BLOB1, 0.45);
        ui::blob(p, pos2(r.right() - 140.0 * sx, r.bottom() - 60.0 * sy), 260.0, 150.0, col::BLOB2, 0.28);
        ui::blob(p, pos2(r.left() + r.width() * 0.46 + 190.0, r.top() + r.height() * 0.30 + 190.0), 190.0, 140.0, col::BLOB3, 0.25);
    }

    fn title_bar(&mut self, ui: &mut Ui, r: Rect) {
        let p = ui.painter().clone();
        ui::hline(&p, r.left(), r.right(), r.bottom() - 1.0, ui::white(0.06));
        // Logo : carré arrondi en dégradé vert → turquoise.
        let logo = Rect::from_min_size(pos2(r.left() + 16.0, r.center().y - 11.0), vec2(22.0, 22.0));
        ui::shaded_rounded(&p, logo, 7.0, |q| {
            // linear-gradient(160deg, …) : du haut (légèrement à gauche) vers le bas.
            let t = (((q.y - logo.top()) * 0.94 + (q.x - logo.left()) * 0.34) / (logo.height() * 1.1)).clamp(0.0, 1.0);
            ui::lerp_color(col::LOGO1, col::LOGO2, t)
        });
        ui::text(&p, logo.center(), Align2::CENTER_CENTER, ic::POWER, ui::icon(13.0), Color32::from_rgb(5, 20, 12));
        ui::text(&p, pos2(logo.right() + 12.0, r.center().y), Align2::LEFT_CENTER, "Ultimate Power Sync", ui::semibold(13.0), col::TEXT);

        let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        let btns = [(ic::MIN, 0), (if maximized { ic::RESTORE } else { ic::MAX }, 1), (ic::CLOSE, 2)];
        for (k, (c, kind)) in btns.iter().enumerate() {
            let br = Rect::from_min_size(pos2(r.right() - 46.0 * (3 - k) as f32, r.top()), vec2(46.0, TITLE_H));
            let resp = ui.interact(br, uid(("chrome", k)), Sense::click());
            let hover = resp.hovered();
            if hover {
                p.rect_filled(br, CornerRadius::ZERO, if *kind == 2 { col::CLOSE_RED } else { ui::white(0.06) });
            }
            let color = if hover && *kind == 2 { Color32::WHITE } else { col::TEXT2 };
            ui::text(&p, br.center(), Align2::CENTER_CENTER, c, ui::icon(10.0), color);
            if resp.clicked() {
                match kind {
                    0 => ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true)),
                    1 => ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!maximized)),
                    _ => ui.ctx().send_viewport_cmd(ViewportCommand::Close),
                }
            }
        }
        let drag = Rect::from_min_max(r.min, pos2(r.right() - 46.0 * 3.0, r.bottom()));
        let resp = ui.interact(drag, uid("titlebar"), Sense::click_and_drag());
        if resp.drag_started() {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if resp.double_clicked() {
            ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        }
    }

    /// Poignées de redimensionnement (fenêtre sans bordure).
    fn resize_handles(&self, ui: &mut Ui, r: Rect) {
        use egui::{CursorIcon, ResizeDirection as D};
        if ui.input(|i| i.viewport().maximized.unwrap_or(false)) {
            return;
        }
        let e = 5.0;
        let zones = [
            (Rect::from_min_max(r.left_top(), pos2(r.left() + e, r.bottom())), D::West, CursorIcon::ResizeWest),
            (Rect::from_min_max(pos2(r.right() - e, r.top()), r.right_bottom()), D::East, CursorIcon::ResizeEast),
            (Rect::from_min_max(pos2(r.left(), r.bottom() - e), r.right_bottom()), D::South, CursorIcon::ResizeSouth),
            (Rect::from_min_max(r.left_top(), pos2(r.right(), r.top() + 3.0)), D::North, CursorIcon::ResizeNorth),
            (Rect::from_min_max(pos2(r.right() - 12.0, r.bottom() - 12.0), r.right_bottom()), D::SouthEast, CursorIcon::ResizeSouthEast),
            (Rect::from_min_max(pos2(r.left(), r.bottom() - 12.0), pos2(r.left() + 12.0, r.bottom())), D::SouthWest, CursorIcon::ResizeSouthWest),
        ];
        for (k, (zr, dir, cur)) in zones.into_iter().enumerate() {
            let resp = ui.interact(zr, uid(("resize", k)), Sense::drag()).on_hover_cursor(cur);
            if resp.drag_started() {
                ui.ctx().send_viewport_cmd(ViewportCommand::BeginResize(dir));
            }
        }
    }

    fn sidebar(&mut self, ui: &mut Ui, r: Rect) {
        let p = ui.painter().clone();
        p.rect_filled(r, CornerRadius::ZERO, ui::rgba(8, 10, 13, 0.35));
        p.line_segment([pos2(r.right() - 0.5, r.top()), pos2(r.right() - 0.5, r.bottom())], egui::Stroke::new(1.0, ui::white(0.06)));

        let attention = self.fast == Some(true) || self.svc == SvcState::NotInstalled;
        let present = self.detected.len().to_string();
        let items: [(Page, &str, char, Option<&str>); 5] = [
            (Page::Screens, "Écrans", ic::MONITOR, Some(present.as_str())),
            (Page::Seq, "Séquences", ic::TREE, None),
            (Page::Ha, "Home Assistant", ic::HOME, None),
            (Page::Svc, "Service", ic::SETTINGS, attention.then_some("!")),
            (Page::Log, "Journal", ic::DOC, None),
        ];
        let mut y = r.top() + 16.0;
        for (page, label, icon_c, badge) in items {
            let ir = Rect::from_min_size(pos2(r.left() + 12.0, y), vec2(r.width() - 24.0, 40.0));
            let resp = ui.interact(ir, uid(("nav", label)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let active = self.page == page;
            if active {
                ui::rounded(&p, ir, 10.0, ui::white(0.08), ui::white(0.06));
            } else if resp.hovered() {
                p.rect_filled(ir, CornerRadius::same(10), ui::white(0.04));
            }
            let tc = if active { Color32::WHITE } else { col::NAV };
            ui::text(&p, pos2(ir.left() + 12.0, ir.center().y), Align2::LEFT_CENTER, icon_c, ui::icon(16.0), tc);
            ui::text(&p, pos2(ir.left() + 46.0, ir.center().y), Align2::LEFT_CENTER, label, ui::regular(13.5), tc);
            match badge {
                Some("!") => {
                    let c = pos2(ir.right() - 21.0, ir.center().y);
                    p.circle_filled(c, 9.0, col::AMBER);
                    ui::text(&p, c, Align2::CENTER_CENTER, "!", ui::semibold(11.0), Color32::from_rgb(0x1c, 0x14, 0x05));
                }
                Some(b) => {
                    ui::text(&p, pos2(ir.right() - 12.0, ir.center().y), Align2::RIGHT_CENTER, b, ui::mono(12.0), col::DIM);
                }
                None => {}
            }
            if resp.clicked() {
                self.page = page;
                if page == Page::Log {
                    self.read_log();
                }
            }
            y += 44.0;
        }

        // Carte machine
        let cr = Rect::from_min_max(pos2(r.left() + 12.0, r.bottom() - 16.0 - 98.0), pos2(r.right() - 12.0, r.bottom() - 16.0));
        ui::rounded(&p, cr, 14.0, ui::white(0.04), ui::white(0.07));
        let x = cr.left() + 14.0;
        ui::text(&p, pos2(x, cr.top() + 23.0), Align2::LEFT_CENTER, ic::PC, ui::icon(16.0), col::MUTED);
        ui::text(&p, pos2(x + 26.0, cr.top() + 23.0), Align2::LEFT_CENTER, &self.host, ui::semibold(13.0), col::TEXT);
        let (dc, glow, txt) = match self.svc {
            SvcState::Running => (col::ON, true, "Service actif"),
            SvcState::Stopped => (col::AMBER, false, "Service arrêté"),
            SvcState::NotInstalled => (col::GREY_DOT, false, "Service non installé"),
            SvcState::Other => (col::GREY_DOT, false, "État du service inconnu"),
        };
        ui::dot(&p, pos2(x + 3.5, cr.top() + 50.0), dc, glow);
        ui::text(&p, pos2(x + 15.0, cr.top() + 50.0), Align2::LEFT_CENTER, txt, ui::regular(12.0), col::MUTED);
        ui::text(&p, pos2(x, cr.top() + 76.0), Align2::LEFT_CENTER, concat!("v", env!("CARGO_PKG_VERSION")), ui::mono(11.0), col::DIM);
    }

    /// Titre + sous-titre de page. Retourne le bas de l'en-tête.
    fn header(&self, p: &egui::Painter, c: Rect, title: &str, sub: &str) -> f32 {
        ui::text(p, c.left_top(), Align2::LEFT_TOP, title, ui::semibold(26.0), col::TEXT);
        ui::text(p, pos2(c.left(), c.top() + 38.0), Align2::LEFT_TOP, sub, ui::regular(13.0), col::MUTED);
        c.top() + 56.0
    }

    // -----------------------------------------------------------------------
    // Page Écrans
    // -----------------------------------------------------------------------

    fn page_screens(&mut self, ui: &mut Ui, c: Rect) {
        let p = ui.painter().clone();
        let present = self.present();
        let offline: Vec<MonitorConfig> = self.cfg.monitors.iter().filter(|m| !self.is_present(&m.id)).cloned().collect();
        let mut sub = format!("{} détecté{}", present.len(), if present.len() > 1 { "s" } else { "" });
        if !offline.is_empty() {
            sub += &format!(" · {} hors ligne", offline.len());
        }
        sub += " · DDC/CI";
        let hb = self.header(&p, c, "Écrans", &sub);
        let busy = !self.pending.is_empty();

        // Boutons d'en-tête (alignés en bas, de droite à gauche)
        let by = hb - 34.0;
        let gst_on = BtnStyle::ghost(col::ON_TEXT).size(13.0, 15.0);
        let gst_off = BtnStyle::ghost(col::TEXT2).size(13.0, 15.0);
        let w_on = ui::content_width(&p, Some(ic::POWER), "Tout allumer", &gst_on, None) + 24.0;
        let w_off = ui::content_width(&p, Some(ic::POWER), "Tout éteindre", &gst_off, None) + 24.0;
        let grp = Rect::from_min_size(pos2(c.right() - (w_on + w_off + 9.0), by), vec2(w_on + w_off + 9.0, 34.0));
        ui::rounded(&p, grp, 12.0, ui::white(0.05), ui::white(0.08));
        let r_on = Rect::from_min_size(pos2(grp.left() + 3.0, grp.top() + 3.0), vec2(w_on, 28.0));
        let r_off = Rect::from_min_size(pos2(r_on.right() + 3.0, grp.top() + 3.0), vec2(w_off, 28.0));
        if ui::button(ui, r_on, "all_on", Some(ic::POWER), "Tout allumer", gst_on, !busy).clicked() {
            let ids = present.iter().filter(|d| self.mon(&d.id).is_some_and(|m| m.on_boot)).map(|d| d.id.clone()).collect();
            self.run_test(ids, Action::On, "Tout allumer".into());
        }
        if ui::button(ui, r_off, "all_off", Some(ic::POWER), "Tout éteindre", gst_off, !busy).clicked() {
            let ids = present.iter().filter(|d| self.mon(&d.id).is_some_and(|m| m.on_shutdown)).map(|d| d.id.clone()).collect();
            self.run_test(ids, Action::Off, "Tout éteindre".into());
        }
        let sst = BtnStyle::secondary().size(13.0, 15.0);
        let w_ref = ui::content_width(&p, Some(ic::REFRESH), "Rafraîchir", &sst, None) + 28.0;
        let r_ref = Rect::from_min_size(pos2(grp.left() - 10.0 - w_ref, by), vec2(w_ref, 34.0));
        if ui::button(ui, r_ref, "refresh", Some(ic::REFRESH), "Rafraîchir", sst, true).clicked() {
            self.refresh(true);
        }
        let tw = ui::text_width(&p, "Identifier", ui::regular(13.0));
        let w_id = tw + 21.0 + 28.0;
        let r_id = Rect::from_min_size(pos2(r_ref.left() - 10.0 - w_id, by), vec2(w_id, 34.0));
        if ui::button(ui, r_id, "identify", None, "", sst, true).clicked() {
            let screens = present.iter().enumerate().map(|(k, d)| (k + 1, d.rect)).collect();
            crate::identify::show(screens);
            self.toast("Numéros affichés sur chaque écran (3 s)", Kind::Info);
        }
        // Libellé « Identifier » avec une icône « numéro » dessinée.
        {
            let x0 = r_id.center().x - (tw + 21.0) / 2.0;
            let ib = Rect::from_center_size(pos2(x0 + 7.0, r_id.center().y), vec2(13.0, 13.0));
            p.rect_stroke(ib, CornerRadius::same(2), egui::Stroke::new(1.3, col::TEXT), egui::StrokeKind::Inside);
            ui::text(&p, ib.center() + vec2(0.0, 0.5), Align2::CENTER_CENTER, "1", ui::semibold(9.0), col::TEXT);
            ui::text(&p, pos2(x0 + 21.0, r_id.center().y), Align2::LEFT_CENTER, "Identifier", ui::regular(13.0), col::TEXT);
        }

        // Grille : disposition + détail
        let top = hb + 20.0;
        let left = Rect::from_min_max(pos2(c.left(), top), pos2(c.right() - DETAIL_W - 20.0, c.bottom()));
        let right = Rect::from_min_max(pos2(c.right() - DETAIL_W, top), c.right_bottom());
        self.arrangement(ui, left, &present, &offline);
        self.detail(ui, right, &present);
    }

    fn arrangement(&mut self, ui: &mut Ui, r: Rect, present: &[MonitorInfo], offline: &[MonitorConfig]) {
        let p = ui.painter().clone();
        ui::card(&p, r);
        // En-tête
        let hy = r.top() + 24.0;
        ui::text(&p, pos2(r.left() + 18.0, hy), Align2::LEFT_CENTER, ic::GRID, ui::icon(13.0), col::MUTED);
        ui::text(&p, pos2(r.left() + 38.0, hy), Align2::LEFT_CENTER, "Disposition Windows · cliquez sur un écran", ui::regular(12.0), col::MUTED);
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for d in present {
            x0 = x0.min(d.rect[0]);
            y0 = y0.min(d.rect[1]);
            x1 = x1.max(d.rect[0] + d.rect[2]);
            y1 = y1.max(d.rect[1] + d.rect[3]);
        }
        let (w, h) = if present.is_empty() { (1, 1) } else { ((x1 - x0).max(1), (y1 - y0).max(1)) };
        if !present.is_empty() {
            ui::text(&p, pos2(r.right() - 18.0, hy), Align2::RIGHT_CENTER, format!("{w} × {h} px"), ui::mono(11.0), col::DIM);
        }

        // Pied : légende + écrans hors ligne
        let fy = r.bottom() - 44.0;
        ui::hline(&p, r.left(), r.right(), fy, ui::white(0.06));
        let fc = fy + 22.0;
        let mut x = r.left() + 18.0;
        for (label, color, glow) in [("Allumé", col::ON, true), ("Veille", col::AMBER, false), ("Éteint", col::LED_OFF, false)] {
            ui::dot(&p, pos2(x + 3.5, fc), color, glow);
            let tr = ui::text(&p, pos2(x + 13.0, fc), Align2::LEFT_CENTER, label, ui::regular(12.0), col::MUTED);
            x = tr.right() + 18.0;
        }
        if !offline.is_empty() {
            let mut xr = r.right() - 18.0;
            for m in offline.iter().rev() {
                let tw = ui::text_width(&p, &m.name, ui::regular(12.0));
                let cr = Rect::from_min_size(pos2(xr - (tw + 42.0), fc - 14.0), vec2(tw + 42.0, 28.0));
                let resp = ui.interact(cr, uid(("offline", &m.id)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                let selected = self.sel.as_deref() == Some(&m.id);
                ui::dashed_rect(&p, cr, if selected { col::BLUE } else { ui::white(0.2) });
                let tc = if selected { Color32::WHITE } else { col::NAV };
                ui::text(&p, pos2(cr.left() + 10.0, fc), Align2::LEFT_CENTER, ic::NO_DISPLAY, ui::icon(14.0), tc);
                ui::text(&p, pos2(cr.left() + 32.0, fc), Align2::LEFT_CENTER, &m.name, ui::regular(12.0), tc);
                if resp.clicked() {
                    self.sel = Some(m.id.clone());
                }
                xr = cr.left() - 8.0;
            }
            ui::text(&p, pos2(xr - 6.0, fc), Align2::RIGHT_CENTER, "Hors ligne", ui::regular(12.0), col::DIM);
        }

        // Zone de disposition (fond pointillé)
        let area = Rect::from_min_max(pos2(r.left() + 1.0, r.top() + 48.0), pos2(r.right() - 1.0, fy));
        let dp = p.with_clip_rect(area);
        let mut gy = area.top() + 9.0;
        while gy < area.bottom() {
            let mut gx = area.left() + 9.0;
            while gx < area.right() {
                dp.circle_filled(pos2(gx, gy), 0.9, ui::white(0.07));
                gx += 18.0;
            }
            gy += 18.0;
        }
        if present.is_empty() {
            ui::text(&p, area.center(), Align2::CENTER_CENTER, "Aucun écran DDC/CI détecté", ui::regular(13.0), col::MUTED);
            return;
        }
        let inner = Rect::from_min_max(pos2(area.left() + 32.0, area.top() + 8.0), pos2(area.right() - 32.0, area.bottom() - 20.0));
        let scale = (inner.width() / w as f32).min(inner.height() / h as f32);
        let size = vec2(w as f32 * scale, h as f32 * scale);
        let origin = inner.center() - size / 2.0;
        let time = ui.input(|i| i.time);

        for (k, d) in present.iter().enumerate() {
            let Some(m) = self.mon(&d.id).cloned() else { continue };
            let mut tr = Rect::from_min_size(
                origin + vec2((d.rect[0] - x0) as f32 * scale, (d.rect[1] - y0) as f32 * scale),
                vec2(d.rect[2] as f32 * scale, d.rect[3] as f32 * scale),
            );
            // Écrans en mode dupliqué (même zone du bureau) : une tuile partagée en moitiés.
            let clones: Vec<&MonitorInfo> = present.iter().filter(|o| o.rect == d.rect).collect();
            if clones.len() > 1 {
                let group = tr.shrink(5.0);
                let n = clones.len();
                let i = clones.iter().position(|o| o.id == d.id).unwrap_or(0);
                let hw = (group.width() - 3.0 * (n - 1) as f32) / n as f32;
                let hr = Rect::from_min_size(pos2(group.left() + i as f32 * (hw + 3.0), group.top()), vec2(hw, group.height()));
                // Les puces ne s'affichent que si elles tiennent dans toutes les moitiés.
                let chips_ok = (0..n).all(|j| {
                    let hj = Rect::from_min_size(pos2(group.left() + j as f32 * (hw + 3.0), group.top()), vec2(hw, group.height()));
                    let mj = self.mon(&clones[j].id).cloned().unwrap_or_default();
                    half_chip_layout(&p, hj, group, &mj).1
                });
                self.half_tile(ui, &p, hr, group, i, n, k, d, &m, time, chips_ok);
                if i == n - 1 {
                    // Pastille « lien » au centre du groupe
                    let c = group.center();
                    p.circle_filled(c, 16.0, Color32::from_rgb(0x1c, 0x20, 0x28));
                    p.circle_stroke(c, 15.5, egui::Stroke::new(1.0, ui::white(0.2)));
                    ui::text(&p, c, Align2::CENTER_CENTER, ic::LINK, ui::icon(16.0), Color32::from_rgb(0xdf, 0xe3, 0xe8));
                }
                continue;
            }
            tr = tr.shrink(5.0);
            let tr = tr;
            let resp = ui.interact(tr, uid(("tile", &d.id)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            if resp.clicked() {
                self.sel = Some(d.id.clone());
            }
            let selected = self.sel.as_deref() == Some(&d.id);
            let state = self.states.get(&d.id).copied();
            let on = state == Some(PowerState::On);
            // Fond
            if on {
                p.add(egui::Shadow { offset: [0, 16], blur: 40, spread: 0, color: ui::alpha(col::GLOW, 0.45) }.as_shape(tr, 12));
                // radial-gradient(130% 100% at 15% 0%, …)
                let o = pos2(tr.left() + tr.width() * 0.15, tr.top());
                ui::shaded_rounded(&p, tr, 12.0, |q| {
                    let d = (((q.x - o.x) / (tr.width() * 1.3)).powi(2) + ((q.y - o.y) / tr.height()).powi(2)).sqrt().min(1.0);
                    if d < 0.55 {
                        ui::lerp_color(col::SCR1, col::SCR2, d / 0.55)
                    } else {
                        ui::lerp_color(col::SCR2, col::SCR3, (d - 0.55) / 0.45)
                    }
                });
                p.rect_stroke(tr, CornerRadius::same(12), egui::Stroke::new(1.0, ui::white(0.16)), egui::StrokeKind::Inside);
            } else {
                let fill = if state == Some(PowerState::Standby) { Color32::from_rgb(0x0d, 0x0f, 0x13) } else { Color32::from_rgb(0x07, 0x08, 0x0a) };
                ui::rounded(&p, tr, 12.0, fill, ui::white(0.10));
            }
            if selected {
                p.rect_stroke(tr.expand(5.0), CornerRadius::same(15), egui::Stroke::new(2.0, col::BLUE), egui::StrokeKind::Inside);
            }
            let tp = p.with_clip_rect(tr);
            let fg = if on { Color32::WHITE } else { col::MUTED };
            ui::text(&tp, pos2(tr.left() + 12.0, tr.top() + 8.0), Align2::LEFT_TOP, k + 1, ui::semibold(28.0), fg);
            let (lc, glow) = match state {
                Some(PowerState::On) => (col::ON, true),
                Some(PowerState::Standby) => (col::AMBER, false),
                Some(PowerState::Off) => (col::LED_OFF, false),
                None => (col::GREY_DOT, false),
            };
            ui::dot(&tp, pos2(tr.right() - 15.5, tr.top() + 15.5), lc, glow);
            // Bas de la tuile : nom, résolution, puces. Le contenu s'adapte à la hauteur
            // disponible (on retire d'abord les puces, puis la résolution).
            let chips = [("Démarrage", m.on_boot), ("Arrêt", m.on_shutdown)];
            let widths: Vec<f32> = chips.iter().map(|(l, _)| ui::text_width(&tp, l, ui::mono(10.0)) + 27.0).collect();
            let one_row = widths.iter().sum::<f32>() + 4.0 <= tr.width() - 24.0;
            let chips_h = if one_row { 16.0 } else { 36.0 };
            let avail = tr.height() - 12.0 - 34.0 - 12.0; // marge, numéro, marge
            let name_h = 16.0;
            let res_h = 14.0;
            let show_chips = avail >= name_h + res_h + 4.0 + chips_h;
            let show_res = avail >= name_h + res_h;
            let show_name = avail >= name_h;
            let mut bottom = tr.bottom() - 12.0;
            if show_chips {
                let chips_top = bottom - chips_h;
                let mut cx = tr.left() + 12.0;
                for (j, ((label, active), cw)) in chips.iter().zip(&widths).enumerate() {
                    let cy = if one_row { chips_top } else { chips_top + j as f32 * 20.0 };
                    if !one_row {
                        cx = tr.left() + 12.0;
                    }
                    let cr = Rect::from_min_size(pos2(cx, cy), vec2(*cw, 16.0));
                    let mut cp = tp.clone();
                    if *active {
                        cp.rect_filled(cr, CornerRadius::same(5), ui::white(0.12));
                    } else {
                        cp.multiply_opacity(0.55);
                        ui::dashed_rect(&cp, cr, ui::white(0.18));
                    }
                    ui::text(&cp, pos2(cr.left() + 6.0, cr.center().y), Align2::LEFT_CENTER, ic::POWER, ui::icon(9.0), fg);
                    ui::text(&cp, pos2(cr.left() + 19.0, cr.center().y), Align2::LEFT_CENTER, label, ui::mono(10.0), fg);
                    cx += cw + 4.0;
                }
                bottom = chips_top - 4.0;
            }
            if show_res {
                let mut rp = tp.clone();
                rp.multiply_opacity(0.75);
                ui::text(&rp, pos2(tr.left() + 12.0, bottom), Align2::LEFT_BOTTOM, format!("{} × {}", d.rect[2], d.rect[3]), ui::mono(10.5), fg);
                bottom -= res_h;
            }
            if show_name {
                ui::text(&tp, pos2(tr.left() + 12.0, bottom), Align2::LEFT_BOTTOM, &m.name, ui::semibold(12.0), fg);
            }
            // Commande en cours
            if self.pending.contains(&d.id) {
                p.rect_filled(tr, CornerRadius::same(12), ui::rgba(6, 8, 11, 0.55));
                let tw = ui::text_width(&p, "DDC/CI…", ui::regular(12.0));
                let x = tr.center().x - (tw + 22.0) / 2.0;
                ui::spinner(&p, pos2(x + 7.0, tr.center().y), 6.0, time);
                ui::text(&p, pos2(x + 22.0, tr.center().y), Align2::LEFT_CENTER, "DDC/CI…", ui::regular(12.0), Color32::WHITE);
                ui.ctx().request_repaint();
            }
        }
    }

    /// Moitié d'une tuile d'écrans dupliqués.
    #[allow(clippy::too_many_arguments)]
    fn half_tile(&mut self, ui: &mut Ui, p: &egui::Painter, hr: Rect, group: Rect, i: usize, n: usize, k: usize, d: &MonitorInfo, m: &MonitorConfig, time: f64, chips_ok: bool) {
        let resp = ui.interact(hr, uid(("tile", &d.id)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.clicked() {
            self.sel = Some(d.id.clone());
        }
        let selected = self.sel.as_deref() == Some(&d.id);
        let state = self.states.get(&d.id).copied();
        let on = state == Some(PowerState::On);
        let (outer, inner) = (12u8, 4u8);
        let radius = CornerRadius {
            nw: if i == 0 { outer } else { inner },
            sw: if i == 0 { outer } else { inner },
            ne: if i == n - 1 { outer } else { inner },
            se: if i == n - 1 { outer } else { inner },
        };
        if on {
            // Dégradé dessiné sur un rectangle élargi vers l'intérieur puis découpé.
            let mut big = hr;
            if i > 0 {
                big.min.x -= 12.0;
            }
            if i < n - 1 {
                big.max.x += 12.0;
            }
            let o = pos2(group.left() + group.width() * 0.15, group.top());
            let gw = group.width();
            let gh = group.height();
            ui::shaded_rounded(&p.with_clip_rect(hr), big, 12.0, |q| {
                let t = (((q.x - o.x) / (gw * 1.3)).powi(2) + ((q.y - o.y) / gh).powi(2)).sqrt().min(1.0);
                if t < 0.55 { ui::lerp_color(col::SCR1, col::SCR2, t / 0.55) } else { ui::lerp_color(col::SCR2, col::SCR3, (t - 0.55) / 0.45) }
            });
        } else {
            let fill = if state == Some(PowerState::Standby) { Color32::from_rgb(0x0d, 0x0f, 0x13) } else { Color32::from_rgb(0x07, 0x08, 0x0a) };
            p.rect_filled(hr, radius, fill);
        }
        let (sw, sc) = if selected { (2.0, col::BLUE) } else { (1.0, ui::white(0.14)) };
        p.rect_stroke(hr, radius, egui::Stroke::new(sw, sc), egui::StrokeKind::Inside);

        let tp = p.with_clip_rect(hr.shrink(1.0));
        let fg = if on { Color32::WHITE } else { col::MUTED };
        ui::text(&tp, pos2(hr.left() + 8.0, hr.top() + 6.0), Align2::LEFT_TOP, k + 1, ui::semibold(20.0), fg);
        let (lc, glow) = match state {
            Some(PowerState::On) => (col::ON, true),
            Some(PowerState::Standby) => (col::AMBER, false),
            Some(PowerState::Off) => (col::LED_OFF, false),
            None => (col::GREY_DOT, false),
        };
        ui::dot(&tp, pos2(hr.right() - 11.5, hr.top() + 11.5), lc, glow);

        let inner_w = hr.width() - 16.0;
        let name_g = ui::galley(&tp, m.name.clone(), ui::semibold(11.0), fg, inner_w);
        let name_h = name_g.size().y.min(28.0);
        let bottom = hr.bottom() - 8.0;
        let content_top = hr.top() + 6.0 + 24.0;
        let link = Rect::from_center_size(group.center(), vec2(40.0, 40.0));
        let (chip_rects, _, chips_h) = half_chip_layout(&tp, hr, group, m);
        let show_chips = chips_ok;
        let chips = [("Démarrage", m.on_boot), ("Arrêt", m.on_shutdown)];
        let mut nb = bottom;
        if show_chips {
            for ((label, active), cr) in chips.iter().zip(&chip_rects) {
                let mut cp = tp.clone();
                if *active {
                    cp.rect_filled(*cr, CornerRadius::same(5), ui::white(0.12));
                } else {
                    cp.multiply_opacity(0.55);
                    ui::dashed_rect(&cp, *cr, ui::white(0.18));
                }
                ui::text(&cp, pos2(cr.left() + 4.0, cr.center().y), Align2::LEFT_CENTER, ic::POWER, ui::icon(8.5), fg);
                ui::text(&cp, pos2(cr.left() + 15.0, cr.center().y), Align2::LEFT_CENTER, *label, ui::mono(9.5), fg);
            }
            nb = bottom - chips_h - 4.0;
        }
        if nb - name_h >= content_top - 4.0 {
            // Le nom évite la pastille « lien » s'il est à sa hauteur.
            let band = Rect::from_min_max(pos2(hr.left(), nb - name_h), pos2(hr.right(), nb));
            let mut x0 = hr.left() + 8.0;
            let mut clip = band.intersect(hr);
            if band.y_range().intersects(link.y_range()) {
                if i > 0 {
                    x0 = x0.max(link.right() + 2.0);
                }
                if i < n - 1 {
                    clip.max.x = clip.max.x.min(link.left() - 2.0);
                }
            }
            clip.min.x = x0;
            tp.with_clip_rect(clip).galley(pos2(x0, nb - name_h), name_g, fg);
        }
        if self.pending.contains(&d.id) {
            p.rect_filled(hr, radius, ui::rgba(6, 8, 11, 0.6));
            ui::spinner(p, hr.center(), 6.0, time);
            ui.ctx().request_repaint();
        }
    }

    fn detail(&mut self, ui: &mut Ui, r: Rect, present: &[MonitorInfo]) {
        let p = ui.painter().clone();
        ui::card(&p, r);
        let Some(sel_id) = self.sel.clone() else { return };
        let Some(m) = self.mon(&sel_id).cloned() else { return };
        let info = present.iter().position(|d| d.id == sel_id).map(|k| (k, present[k].primary));
        let is_present = info.is_some();
        let state = self.states.get(&sel_id).copied();
        let busy = !self.pending.is_empty();

        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink(1.0)).id_salt("detail"));
        egui::ScrollArea::vertical().id_salt("detail_scroll").show(&mut child, |ui| {
            let w = ui.available_width();
            let p = ui.painter().clone();
            let x = ui.max_rect().left();

            // En-tête
            let id_g = ui::galley(&p, m.id.clone(), ui::mono(10.5), col::DIM, w - 40.0);
            let dup_with: Vec<String> = present
                .iter()
                .find(|d| d.id == sel_id)
                .map(|me| {
                    present
                        .iter()
                        .filter(|o| o.id != me.id && o.rect == me.rect)
                        .map(|o| self.mon(&o.id).map(|mm| mm.name.clone()).unwrap_or_else(|| o.name.clone()))
                        .collect()
                })
                .unwrap_or_default();
            let dup_h = if dup_with.is_empty() { 0.0 } else { 32.0 };
            let head_h = 20.0 + 16.0 + 8.0 + 26.0 + 4.0 + id_g.size().y + 16.0 + dup_h;
            let (hr, _) = ui.allocate_exact_size(vec2(w, head_h), Sense::hover());
            let row = hr.top() + 28.0;
            let label = match info {
                Some((k, _)) => format!("Écran {}", k + 1),
                None => "Hors ligne".into(),
            };
            let lr = ui::text(&p, pos2(x + 20.0, row), Align2::LEFT_CENTER, label, ui::regular(12.0), col::MUTED);
            if info.is_some_and(|(_, primary)| primary) {
                let pw = ui::text_width(&p, "Principal", ui::regular(11.0)) + 14.0;
                let pr = Rect::from_min_size(pos2(lr.right() + 8.0, row - 9.0), vec2(pw, 18.0));
                p.rect_filled(pr, CornerRadius::same(6), ui::white(0.07));
                ui::text(&p, pr.center(), Align2::CENTER_CENTER, "Principal", ui::regular(11.0), col::TEXT2);
            }
            let (st_txt, lc, glow) = match (is_present, state) {
                (false, _) => ("Non détecté", col::GREY_DOT, false),
                (true, Some(PowerState::On)) => ("Allumé", col::ON, true),
                (true, Some(PowerState::Standby)) => ("En veille", col::AMBER, false),
                (true, Some(PowerState::Off)) => ("Éteint", col::LED_OFF, false),
                (true, None) => ("État inconnu", col::GREY_DOT, false),
            };
            let tr = ui::text(&p, pos2(hr.right() - 20.0, row), Align2::RIGHT_CENTER, st_txt, ui::regular(12.0), col::TEXT);
            ui::dot(&p, pos2(tr.left() - 10.5, row), lc, glow);
            ui::text(&p, pos2(x + 20.0, row + 14.0), Align2::LEFT_TOP, &m.name, ui::semibold(20.0), col::TEXT);
            let id_h = id_g.size().y;
            p.galley(pos2(x + 20.0, row + 14.0 + 30.0), id_g, col::DIM);
            if !dup_with.is_empty() {
                let txt = format!("Affichage dupliqué avec {}", dup_with.join(", "));
                let tw = ui::text_width(&p, &txt, ui::regular(12.0));
                let pr = Rect::from_min_size(pos2(x + 20.0, row + 14.0 + 30.0 + id_h + 8.0), vec2((tw + 18.0 + 21.0).min(w - 40.0), 24.0));
                p.rect_filled(pr, CornerRadius::same(8), ui::white(0.06));
                ui::text(&p, pos2(pr.left() + 9.0, pr.center().y), Align2::LEFT_CENTER, ic::COPY, ui::icon(13.0), col::TEXT2);
                ui::text(&p.with_clip_rect(pr), pos2(pr.left() + 30.0, pr.center().y), Align2::LEFT_CENTER, txt, ui::regular(12.0), col::TEXT2);
            }
            ui::hline(&p, hr.left(), hr.right(), hr.bottom() - 1.0, ui::white(0.06));

            // Écran manquant
            if !is_present {
                let tg = ui::galley(
                    &p,
                    "Non détecté. L'écran est débranché ou coupé au secteur ; sa configuration reste conservée.",
                    ui::regular(12.5),
                    Color32::from_rgb(0xf1, 0xd6, 0xd0),
                    w - 40.0 - 28.0,
                );
                let bh = 12.0 + tg.size().y + 10.0 + 30.0 + 12.0;
                let (br, _) = ui.allocate_exact_size(vec2(w, 16.0 + bh), Sense::hover());
                let bx = Rect::from_min_size(pos2(br.left() + 20.0, br.top() + 16.0), vec2(w - 40.0, bh));
                ui::rounded(&p, bx, 12.0, ui::alpha(col::RED, 0.10), ui::alpha(col::RED, 0.30));
                let ty = bx.top() + 12.0;
                let gh = tg.size().y;
                p.galley(pos2(bx.left() + 14.0, ty), tg, Color32::WHITE);
                let st = BtnStyle {
                    fill: ui::alpha(col::RED, 0.18),
                    hover: ui::alpha(col::RED, 0.30),
                    border: Color32::TRANSPARENT,
                    text: Color32::WHITE,
                    radius: 9.0,
                    font: 12.5,
                    icon: 14.0,
                    semibold: false,
                };
                let bw = ui::content_width(&p, Some(ic::DELETE), "Retirer de la configuration", &st, None) + 24.0;
                let rb = Rect::from_min_size(pos2(bx.left() + 14.0, ty + gh + 10.0), vec2(bw, 30.0));
                if ui::button(ui, rb, "remove_sel", Some(ic::DELETE), "Retirer de la configuration", st, true).clicked() {
                    self.cfg.monitors.retain(|mm| mm.id != sel_id);
                    self.sel = present.iter().find(|d| d.primary).or(present.first()).map(|d| d.id.clone());
                    return;
                }
            }

            // Tests
            let (tb, _) = ui.allocate_exact_size(vec2(w, 72.0), Sense::hover());
            let bw = (w - 40.0 - 8.0) / 2.0;
            let r_on = Rect::from_min_size(pos2(tb.left() + 20.0, tb.top() + 16.0), vec2(bw, 40.0));
            let r_off = Rect::from_min_size(pos2(r_on.right() + 8.0, tb.top() + 16.0), vec2(bw, 40.0));
            let can = is_present && !busy;
            let on_st = BtnStyle::solid(col::ON, ui::lerp_color(col::ON, Color32::WHITE, 0.15), col::ON_DARK).r(11.0).size(13.0, 15.0);
            let off_st = BtnStyle { fill: ui::white(0.07), hover: ui::white(0.11), border: ui::white(0.09), semibold: true, ..BtnStyle::secondary() }
                .r(11.0)
                .size(13.0, 15.0);
            if ui::button(ui, r_on, "test_on", Some(ic::POWER), "Tester ON", on_st, can).clicked() {
                self.run_test(vec![sel_id.clone()], Action::On, m.name.clone());
            }
            if ui::button(ui, r_off, "test_off", Some(ic::POWER), "Tester OFF", off_st, can).clicked() {
                self.run_test(vec![sel_id.clone()], Action::Off, m.name.clone());
            }

            section_label(ui, w, "AUTOMATISATION", 4.0);
            let toggles = [
                ("Allumer au démarrage", "Aussi à la sortie de veille.", m.on_boot, 0),
                ("Éteindre à l'arrêt", "Arrêt et redémarrage, jamais à la déconnexion.", m.on_shutdown, 1),
            ];
            for (label, desc, value, k) in toggles {
                if toggle_row(ui, w, (&sel_id, k), label, desc, value) {
                    if let Some(mm) = self.mon_mut(&sel_id) {
                        if k == 0 {
                            mm.on_boot = !mm.on_boot;
                        } else {
                            mm.on_shutdown = !mm.on_shutdown;
                        }
                    }
                }
            }

            section_label(ui, w, "MÉTHODE D'EXTINCTION", 14.0);
            for mode in OffMode::ALL {
                let active = m.off_mode == mode;
                let dg = ui::galley(&p, mode.description(), ui::regular(11.5), col::MUTED, w - 40.0 - 24.0 - 28.0);
                let ch = 10.0 + 17.0 + 2.0 + dg.size().y + 10.0;
                let (cr, _) = ui.allocate_exact_size(vec2(w, ch + 6.0), Sense::hover());
                let card = Rect::from_min_size(pos2(cr.left() + 20.0, cr.top()), vec2(w - 40.0, ch));
                let resp = ui.interact(card, uid(("mode", &sel_id, mode as u8)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                let fill = if active { ui::white(0.07) } else if resp.hovered() { ui::white(0.03) } else { Color32::TRANSPARENT };
                ui::rounded(&p, card, 11.0, fill, if active { ui::white(0.12) } else { ui::white(0.05) });
                let rc = pos2(card.left() + 12.0 + 8.0, card.top() + 10.0 + 9.0);
                p.circle_stroke(rc, 7.25, egui::Stroke::new(1.5, if active { col::ON } else { ui::white(0.3) }));
                if active {
                    p.circle_filled(rc, 4.0, col::ON);
                }
                ui::text(&p, pos2(card.left() + 40.0, card.top() + 10.0), Align2::LEFT_TOP, mode.label(), ui::regular(13.0), col::TEXT);
                p.galley(pos2(card.left() + 40.0, card.top() + 29.0), dg, col::MUTED);
                if resp.clicked() {
                    if let Some(mm) = self.mon_mut(&sel_id) {
                        mm.off_mode = mode;
                    }
                }
            }
            ui.allocate_exact_size(vec2(w, 14.0), Sense::hover());
        });
    }

    // -----------------------------------------------------------------------
    // Page Séquences
    // -----------------------------------------------------------------------

    fn page_seq(&mut self, ui: &mut Ui, c: Rect) {
        let p = ui.painter().clone();
        let hb = self.header(&p, c, "Séquences", "Ce que fait le service, écran par écran, en parallèle.");
        let (_, clicked) = ui::segmented(ui, pos2(c.right(), hb - 34.0), "seqtab", &["Démarrage", "Arrêt"], if self.seq_boot { 0 } else { 1 }, ui::regular(13.0), 28.0, 14.0);
        if let Some(i) = clicked {
            self.seq_boot = i == 0;
        }

        let present = self.present();
        let boot = self.seq_boot;
        let o = self.cfg.options.clone();
        let ha = self.cfg.home_assistant.clone();

        enum St {
            Cmd,
            Net,
            Wait,
            Skip,
            Done,
        }
        let mut lanes: Vec<(String, String, Vec<(String, St)>, bool)> = Vec::new();
        for (k, d) in present.iter().enumerate() {
            let Some(m) = self.mon(&d.id) else { continue };
            let active = if boot { m.on_boot } else { m.on_shutdown };
            let steps = if !active {
                vec![("Ignoré".to_string(), St::Skip)]
            } else if boot {
                vec![(format!("Détection · {} s max.", o.wait_monitors_s), St::Wait), ("Allumage".into(), St::Cmd), (String::new(), St::Done)]
            } else {
                match m.off_mode {
                    OffMode::FourThenFive => vec![
                        ("Veille (4)".into(), St::Cmd),
                        (format!("{} ms", o.command_delay_ms), St::Wait),
                        ("Extinction (5)".into(), St::Cmd),
                        (String::new(), St::Done),
                    ],
                    OffMode::FourOnly => vec![("Veille (4)".into(), St::Cmd), (String::new(), St::Done)],
                    OffMode::Standard => vec![("Extinction (5)".into(), St::Cmd), (String::new(), St::Done)],
                }
            };
            let sub = if boot { "Allumage".to_string() } else { m.off_mode.label().to_string() };
            lanes.push((format!("{} · {}", k + 1, m.name), sub, steps, active));
        }
        let ha_steps = if !ha.enabled {
            vec![("Désactivé".to_string(), St::Skip)]
        } else if boot {
            vec![
                ("Envoi « on »".into(), St::Net),
                (format!("{} tentatives max. · toutes les {} s", o.webhook_attempts, o.webhook_retry_interval_s), St::Wait),
                (String::new(), St::Done),
            ]
        } else {
            vec![("Envoi « off »".into(), St::Net), ("2 tentatives max.".into(), St::Wait), (String::new(), St::Done)]
        };
        lanes.push(("Home Assistant".into(), ha.webhook_id.clone(), ha_steps, ha.enabled));

        // Carte de la séquence
        let lane_h = 58.0;
        let card_h = 20.0 + 20.0 + 14.0 + lane_h * lanes.len() as f32 + if o.handle_sleep { 30.0 } else { 0.0 } + 20.0;
        let card = Rect::from_min_size(pos2(c.left(), hb + 20.0), vec2(c.width(), card_h));
        ui::card(&p, card);
        let x = card.left() + 22.0;
        let ty = card.top() + 30.0;
        let (icon_c, trig, note) = if boot {
            (ic::ROCKET, "Démarrage du PC", "Service lancé par Windows, avant l'ouverture de session")
        } else {
            (ic::POWER, "PRESHUTDOWN", "Arrêt et redémarrage uniquement")
        };
        ui::text(&p, pos2(x, ty), Align2::LEFT_CENTER, icon_c, ui::icon(17.0), col::BLUE);
        let tr = ui::text(&p, pos2(x + 30.0, ty), Align2::LEFT_CENTER, trig, ui::semibold(14.0), col::TEXT);
        ui::text(&p, pos2(tr.right() + 10.0, ty), Align2::LEFT_CENTER, note, ui::regular(12.5), col::MUTED);

        let mut y = card.top() + 54.0;
        let steps_x = x + 190.0 + 16.0;
        let steps_w = card.right() - 22.0 - steps_x;
        for (label, sub, steps, active) in &lanes {
            ui::hline(&p, x, card.right() - 22.0, y, ui::white(0.05));
            let mut lp = p.clone();
            if !active {
                lp.multiply_opacity(0.45);
            }
            let cy = y + lane_h / 2.0;
            ui::text(&lp, pos2(x, cy - 1.0), Align2::LEFT_BOTTOM, label, ui::semibold(13.0), col::TEXT);
            ui::text(&lp, pos2(x, cy + 1.0), Align2::LEFT_TOP, sub, ui::regular(11.5), col::DIM);
            let fonts: Vec<egui::FontId> = steps.iter().map(|(_, k)| if matches!(k, St::Cmd) { ui::mono(12.0) } else { ui::regular(12.0) }).collect();
            let widths: Vec<f32> = steps
                .iter()
                .zip(&fonts)
                .map(|((t, k), f)| if matches!(k, St::Done) { 24.0 } else { ui::text_width(&lp, t, f.clone()) + 24.0 })
                .collect();
            let n_lines = steps.len().saturating_sub(1) as f32;
            let line = if n_lines > 0.0 { ((steps_w - widths.iter().sum::<f32>()) / n_lines).clamp(12.0, 48.0) } else { 0.0 };
            let mut sx = steps_x;
            for (j, ((t, kind), wdt)) in steps.iter().zip(&widths).enumerate() {
                if j > 0 {
                    ui::hline(&lp, sx, sx + line, cy - 0.5, ui::white(0.14));
                    sx += line;
                }
                let sr = Rect::from_min_size(pos2(sx, cy - 15.0), vec2(*wdt, 30.0));
                let (bg, tc) = match kind {
                    St::Cmd => (ui::alpha(col::ON, 0.14), col::CMD_TEXT),
                    St::Net => (ui::alpha(col::BLUE, 0.14), col::NET_TEXT),
                    St::Wait => (ui::white(0.04), col::NAV),
                    St::Skip | St::Done => (Color32::TRANSPARENT, col::NAV),
                };
                lp.rect_filled(sr, CornerRadius::same(9), bg);
                match kind {
                    St::Wait => ui::dashed_rect(&lp, sr, ui::white(0.16)),
                    St::Skip => ui::dashed_rect(&lp, sr, ui::white(0.10)),
                    _ => {}
                }
                if matches!(kind, St::Done) {
                    ui::text(&lp, sr.center(), Align2::CENTER_CENTER, '\u{E73E}', ui::icon(11.0), tc);
                } else {
                    ui::text(&lp, sr.center(), Align2::CENTER_CENTER, t, fonts[j].clone(), tc);
                }
                sx += wdt;
            }
            y += lane_h;
        }
        if o.handle_sleep {
            let ny = y + 18.0;
            ui::text(&p, pos2(x, ny), Align2::LEFT_CENTER, ic::MOON, ui::icon(14.0), col::MUTED);
            ui::text(
                &p,
                pos2(x + 24.0, ny),
                Align2::LEFT_CENTER,
                "Veille / hibernation : même séquence que l'arrêt ; la reprise rejoue le démarrage.",
                ui::regular(12.5),
                col::MUTED,
            );
        }

        // Réglages
        let top = card.bottom() + 20.0;
        let half = (c.width() - 20.0) / 2.0;
        let uses_pause = self.cfg.monitors.iter().any(|m| m.off_mode == OffMode::FourThenFive);
        let mut steppers: Vec<(&str, &str, &str, u8)> = vec![(
            "Détection des écrans",
            "Au démarrage, chaque écran s'allume dès que Windows le détecte. S'il n'est pas détecté passé ce délai, il est ignoré.",
            "s",
            0,
        )];
        if uses_pause {
            steppers.push(("Délai entre la veille (4) et l'extinction (5)", "Pour les écrans en « Veille (4), puis extinction (5) ».", "ms", 1));
        }
        let rows: Vec<(f32, std::sync::Arc<egui::Galley>)> = steppers
            .iter()
            .map(|(_, d, _, _)| {
                let g = ui::galley(&p, *d, ui::regular(11.5), col::MUTED, half - 40.0 - 120.0 - 16.0);
                (9.0 + 17.0 + 2.0 + g.size().y + 9.0, g)
            })
            .collect();
        let right_h = 16.0 + rows.iter().map(|r| r.0).sum::<f32>();
        let sleep_desc = ui::galley(&p, "Nécessaire si le démarrage rapide de Windows est actif.", ui::regular(12.0), col::MUTED, half - 40.0 - 50.0);
        let left_h = 8.0 + 12.0 + 18.0 + 3.0 + sleep_desc.size().y + 12.0 + 8.0;
        let h = left_h.max(right_h);
        let lc = Rect::from_min_size(pos2(c.left(), top), vec2(half, h));
        let rc = Rect::from_min_size(pos2(c.left() + half + 20.0, top), vec2(half, h));
        ui::card(&p, lc);
        ui::card(&p, rc);
        // Veille
        let tr = Rect::from_min_size(pos2(lc.left(), lc.top() + 8.0), vec2(half, left_h - 16.0));
        let resp = ui.interact(tr, uid("sleep_toggle"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        ui::text(&p, pos2(lc.left() + 20.0, tr.top() + 12.0), Align2::LEFT_TOP, "Réagir à la veille / hibernation", ui::regular(13.5), col::TEXT);
        p.galley(pos2(lc.left() + 20.0, tr.top() + 12.0 + 21.0), sleep_desc, col::MUTED);
        let track = Rect::from_min_size(pos2(lc.right() - 20.0 - 38.0, tr.center().y - 11.0), vec2(38.0, 22.0));
        ui::toggle(ui, track, o.handle_sleep, uid("sleep_tg"));
        if resp.clicked() {
            self.cfg.options.handle_sleep = !self.cfg.options.handle_sleep;
        }
        // Steppers
        let mut y = rc.top() + 8.0;
        for ((label, _, unit, k), (rh, g)) in steppers.iter().zip(rows) {
            ui::text(&p, pos2(rc.left() + 20.0, y + 9.0), Align2::LEFT_TOP, *label, ui::regular(13.0), col::TEXT);
            p.galley(pos2(rc.left() + 20.0, y + 9.0 + 19.0), g, col::MUTED);
            let value = if *k == 0 { o.wait_monitors_s } else { o.command_delay_ms };
            let sr = Rect::from_min_size(pos2(rc.right() - 20.0 - 120.0, y + rh / 2.0 - 15.0), vec2(120.0, 30.0));
            let d = ui::stepper(ui, sr, ("seq_step", *k), &format!("{value} {unit}"));
            if d != 0 {
                let opts = &mut self.cfg.options;
                if *k == 0 {
                    opts.wait_monitors_s = (opts.wait_monitors_s as i64 + d as i64 * 5).clamp(0, 300) as u64;
                } else {
                    opts.command_delay_ms = (opts.command_delay_ms as i64 + d as i64 * 10).clamp(0, 2000) as u64;
                }
            }
            y += rh;
        }
    }

    // -----------------------------------------------------------------------
    // Page Home Assistant
    // -----------------------------------------------------------------------

    fn page_ha(&mut self, ui: &mut Ui, c: Rect) {
        let p = ui.painter().clone();
        let hb = self.header(&p, c, "Home Assistant", "Prévient HA en parallèle des écrans — idéal pour allumer l'ampli ou les enceintes.");
        let half = (c.width() - 20.0) / 2.0;
        let top = hb + 20.0;
        let card_h = 73.0 + 18.0 + 72.0 + 72.0 + 112.0 + 18.0 + 38.0 + 22.0 + 16.0 + 18.0;
        let lc = Rect::from_min_size(pos2(c.left(), top), vec2(half, card_h));
        let rc = Rect::from_min_size(pos2(c.left() + half + 20.0, top), vec2(half, card_h));
        ui::card(&p, lc);
        ui::dark_card(&p, rc);
        let x = lc.left() + 20.0;
        let iw = half - 40.0;

        // Interrupteur
        let tr = Rect::from_min_size(lc.min, vec2(half, 73.0));
        let resp = ui.interact(tr, uid("ha_toggle"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        ui::text(&p, pos2(x, tr.top() + 18.0), Align2::LEFT_TOP, "Envoyer l'état du PC", ui::semibold(14.0), col::TEXT);
        ui::text(&p, pos2(x, tr.top() + 39.0), Align2::LEFT_TOP, "Webhook POST au démarrage, à l'arrêt et en veille.", ui::regular(12.0), col::MUTED);
        ui::toggle(ui, Rect::from_min_size(pos2(lc.right() - 58.0, tr.center().y - 11.0), vec2(38.0, 22.0)), self.cfg.home_assistant.enabled, uid("ha_tg"));
        if resp.clicked() {
            self.cfg.home_assistant.enabled = !self.cfg.home_assistant.enabled;
        }
        ui::hline(&p, lc.left(), lc.right(), tr.bottom() - 1.0, ui::white(0.06));

        // Champs
        let mut y = tr.bottom() + 18.0;
        for (label, k) in [("URL", 0), ("ID du webhook", 1)] {
            ui::text(&p, pos2(x, y), Align2::LEFT_TOP, label, ui::regular(12.0), col::MUTED);
            let fr = Rect::from_min_size(pos2(x, y + 22.0), vec2(iw, 36.0));
            let value = if k == 0 { &mut self.cfg.home_assistant.url } else { &mut self.cfg.home_assistant.webhook_id };
            text_field(ui, fr, ("ha_field", k), value);
            y += 72.0;
        }
        // Steppers
        ui::hline(&p, lc.left(), lc.right(), y, ui::white(0.06));
        let o = self.cfg.options.clone();
        let rows = [
            ("Tentatives au démarrage", "Le réseau n'est pas toujours prêt au boot.", format!("{}", o.webhook_attempts), 0),
            ("Intervalle entre tentatives", "Chaque tentative expire après 3 s.", format!("{} s", o.webhook_retry_interval_s), 1),
        ];
        let mut sy = y + 6.0;
        for (label, desc, value, k) in rows {
            ui::text(&p, pos2(x, sy + 8.0), Align2::LEFT_TOP, label, ui::regular(13.0), col::TEXT);
            ui::text(&p, pos2(x, sy + 8.0 + 19.0), Align2::LEFT_TOP, desc, ui::regular(11.5), col::MUTED);
            let sr = Rect::from_min_size(pos2(lc.right() - 20.0 - 112.0, sy + 25.0 - 15.0), vec2(112.0, 30.0));
            let d = ui::stepper(ui, sr, ("ha_step", k), &value);
            if d != 0 {
                let opts = &mut self.cfg.options;
                if k == 0 {
                    opts.webhook_attempts = (opts.webhook_attempts as i64 + d as i64).clamp(1, 100) as u32;
                } else {
                    opts.webhook_retry_interval_s = (opts.webhook_retry_interval_s as i64 + d as i64).clamp(0, 300) as u64;
                }
            }
            sy += 50.0;
        }
        y += 112.0;
        ui::hline(&p, lc.left(), lc.right(), y - 1.0, ui::white(0.06));
        y += 18.0;
        // Tests
        let bw = (iw - 8.0) / 2.0;
        let st = BtnStyle { fill: ui::white(0.07), hover: ui::white(0.11), border: ui::white(0.09), ..BtnStyle::secondary() }.r(11.0).size(13.0, 14.0);
        for (k, (label, action)) in [("Tester « on »", Action::On), ("Tester « off »", Action::Off)].into_iter().enumerate() {
            let br = Rect::from_min_size(pos2(x + k as f32 * (bw + 8.0), y), vec2(bw, 38.0));
            if ui::button(ui, br, ("ha_test", k), Some(ic::SEND), label, st, true).clicked() {
                if !self.cfg.home_assistant.enabled {
                    self.toast("Home Assistant désactivé", Kind::Warn);
                } else {
                    let ha = self.cfg.home_assistant.clone();
                    self.spawn(move |tx| {
                        let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
                        let hm = format!("{:02}:{:02}", now.wHour, now.wMinute);
                        match crate::ha::send_once(&ha, action, "test", Duration::from_secs(5)) {
                            Ok(()) => {
                                crate::log::log(&format!("Home Assistant : « {} » envoyé (source test)", action.as_str()));
                                let _ = tx.send(Msg::Toast(format!("Home Assistant : « {} » envoyé", action.as_str()), Kind::Ok));
                                let _ = tx.send(Msg::HaLast(format!("Dernier test : « {} » à {hm} — OK", action.as_str()), true));
                            }
                            Err(e) => {
                                crate::log::log(&format!("Home Assistant : échec du test ({e})"));
                                let _ = tx.send(Msg::Toast(format!("Home Assistant : échec ({e})"), Kind::Warn));
                                let _ = tx.send(Msg::HaLast(format!("Dernier test : « {} » à {hm} — échec", action.as_str()), false));
                            }
                        }
                    });
                }
            }
        }
        y += 38.0 + 22.0;
        let (last, color) = if !self.cfg.home_assistant.enabled {
            ("Désactivé".to_string(), col::GREY_DOT)
        } else if let Some((t, ok)) = &self.ha_test {
            (t.clone(), if *ok { col::ON } else { col::RED })
        } else {
            (self.ha_last_from_log().unwrap_or_else(|| "Aucun envoi pour l'instant".into()), col::ON)
        };
        ui::dot(&p, pos2(x + 3.5, y), color, false);
        ui::text(&p, pos2(x + 15.0, y), Align2::LEFT_CENTER, last, ui::regular(12.0), col::MUTED);

        // Aperçu de la requête
        let hy = rc.top() + 24.0;
        ui::text(&p, pos2(rc.left() + 16.0, hy), Align2::LEFT_CENTER, "Aperçu de la requête", ui::regular(12.0), col::MUTED);
        let (_, clicked) = ui::segmented(ui, pos2(rc.right() - 13.0, hy - 15.0), "prevtab", &["on · boot", "off · shutdown"], if self.prev_on { 0 } else { 1 }, ui::mono(11.5), 24.0, 10.0);
        if let Some(i) = clicked {
            self.prev_on = i == 0;
        }
        ui::hline(&p, rc.left(), rc.right(), rc.top() + 48.0, ui::white(0.06));
        let url = format!("{}/api/webhook/{}", self.cfg.home_assistant.url.trim().trim_end_matches('/'), self.cfg.home_assistant.webhook_id.trim());
        let (state, source) = if self.prev_on { ("on", "boot") } else { ("off", "shutdown") };
        let mut job = egui::text::LayoutJob::default();
        let f = ui::mono(12.5);
        let fmt = |c: Color32| egui::TextFormat { font_id: f.clone(), color: c, line_height: Some(21.0), ..Default::default() };
        job.append("POST", 0.0, fmt(col::BLUE));
        job.append(&format!(" {url}\n"), 0.0, fmt(col::TEXT2));
        job.append("Content-Type: application/json\n\n", 0.0, fmt(col::DIM));
        job.append("{\n", 0.0, fmt(col::TEXT2));
        for (k, (kk, vv)) in [("state", state), ("source", source), ("host", self.host.as_str())].into_iter().enumerate() {
            job.append("  ", 0.0, fmt(col::TEXT2));
            job.append(&format!("\"{kk}\""), 0.0, fmt(col::AMBER));
            job.append(": ", 0.0, fmt(col::TEXT2));
            job.append(&format!("\"{vv}\""), 0.0, fmt(col::ON));
            job.append(if k < 2 { ",\n" } else { "\n" }, 0.0, fmt(col::TEXT2));
        }
        job.append("}", 0.0, fmt(col::TEXT2));
        job.wrap.max_width = rc.width() - 36.0;
        let g = ui.ctx().fonts_mut(|fo| fo.layout_job(job));
        p.galley(pos2(rc.left() + 18.0, rc.top() + 48.0 + 18.0), g, col::TEXT2);
        let fy = rc.bottom() - 52.0;
        ui::hline(&p, rc.left(), rc.right(), fy, ui::white(0.06));
        ui::text(&p, pos2(rc.left() + 16.0, fy + 26.0), Align2::LEFT_CENTER, "Automatisation HA prête à coller", ui::regular(12.0), col::MUTED);
        let cst = BtnStyle { fill: ui::white(0.07), hover: ui::white(0.12), border: Color32::TRANSPARENT, ..BtnStyle::secondary() }.r(8.0).size(12.0, 13.0);
        let cw = ui::content_width(&p, Some(ic::COPY), "Copier le YAML", &cst, None) + 20.0;
        let cr = Rect::from_min_size(pos2(rc.right() - 16.0 - cw, fy + 12.0), vec2(cw, 28.0));
        if ui::button(ui, cr, "copy_yaml", Some(ic::COPY), "Copier le YAML", cst, true).clicked() {
            ui.ctx().copy_text(ha_yaml(&self.cfg.home_assistant.webhook_id));
            self.toast("Automatisation copiée", Kind::Info);
        }
    }

    // -----------------------------------------------------------------------
    // Page Service
    // -----------------------------------------------------------------------

    fn page_svc(&mut self, ui: &mut Ui, c: Rect) {
        let p = ui.painter().clone();
        let hb = self.header(&p, c, "Service Windows", "UltimatePowerSync · démarrage automatique · compte SYSTEM");
        let installed = matches!(self.svc, SvcState::Running | SvcState::Stopped | SvcState::Other);
        let card = Rect::from_min_size(pos2(c.left(), hb + 20.0), vec2(c.width(), 96.0));
        ui::card(&p, card);
        let (badge_bg, badge_fg, title, desc) = match self.svc {
            SvcState::Running => (ui::alpha(col::ON, 0.14), col::ON, "En cours d'exécution", "Installé, en cours d'exécution · prochaine action à l'arrêt du PC"),
            SvcState::Stopped => (ui::alpha(col::AMBER, 0.14), col::AMBER, "Installé, arrêté", "Le service reprendra au prochain démarrage du PC."),
            SvcState::Other => (ui::white(0.06), col::MUTED, "État inconnu", "Le gestionnaire de services n'a pas répondu."),
            SvcState::NotInstalled => (ui::white(0.06), col::MUTED, "Non installé", "Installez le service pour piloter les écrans au démarrage et à l'arrêt."),
        };
        let b = Rect::from_min_size(pos2(card.left() + 22.0, card.center().y - 26.0), vec2(52.0, 52.0));
        p.rect_filled(b, CornerRadius::same(16), badge_bg);
        ui::text(&p, b.center(), Align2::CENTER_CENTER, ic::SHIELD, ui::icon(22.0), badge_fg);
        ui::text(&p, pos2(b.right() + 18.0, card.center().y - 2.0), Align2::LEFT_BOTTOM, title, ui::semibold(18.0), col::TEXT);
        ui::text(&p, pos2(b.right() + 18.0, card.center().y + 4.0), Align2::LEFT_TOP, desc, ui::regular(12.5), col::MUTED);
        let mut xr = card.right() - 22.0;
        if installed {
            let st = BtnStyle::secondary();
            let w = ui::content_width(&p, None, "Désinstaller", &st, None) + 28.0;
            let r = Rect::from_min_size(pos2(xr - w, card.center().y - 18.0), vec2(w, 36.0));
            if ui::button(ui, r, "uninstall", None, "Désinstaller", st, true).clicked() {
                self.elevated("--uninstall", "Service désinstallé.", "Désinstallation échouée");
            }
            xr = r.left() - 10.0;
        }
        let label = if installed { "Réinstaller / mettre à jour" } else { "Installer le service" };
        let ist = BtnStyle::solid(col::BLUE, col::BLUE_HOVER, Color32::from_rgb(0x06, 0x12, 0x1c));
        let w = ui::content_width(&p, Some(ic::SHIELD), label, &ist, None) + 28.0;
        let r = Rect::from_min_size(pos2(xr - w, card.center().y - 18.0), vec2(w, 36.0));
        if ui::button(ui, r, "install", Some(ic::SHIELD), label, ist, true).clicked() {
            self.elevated("--install", "Service installé et démarré.", "Installation échouée");
        }

        let mut y = card.bottom() + 20.0;
        match self.fast {
            Some(true) => {
                let fr = Rect::from_min_size(pos2(c.left(), y), vec2(c.width(), 76.0));
                ui::rounded(&p, fr, 18.0, ui::alpha(col::AMBER, 0.08), ui::alpha(col::AMBER, 0.3));
                ui::text(&p, pos2(fr.left() + 22.0, fr.center().y), Align2::LEFT_CENTER, ic::BOLT, ui::icon(20.0), col::AMBER_ICON);
                ui::text(&p, pos2(fr.left() + 62.0, fr.center().y - 2.0), Align2::LEFT_BOTTOM, "Le démarrage rapide de Windows est actif", ui::semibold(14.0), Color32::from_rgb(0xf6, 0xe7, 0xcf));
                ui::text(
                    &p,
                    pos2(fr.left() + 62.0, fr.center().y + 3.0),
                    Align2::LEFT_TOP,
                    "« Arrêter » met le système en hibernation : l'arrêt est alors traité comme une veille.",
                    ui::regular(12.5),
                    Color32::from_rgb(0xd9, 0xcc, 0xb6),
                );
                let ast = BtnStyle::solid(col::AMBER, col::AMBER_HOVER, Color32::from_rgb(0x1c, 0x14, 0x05));
                let w = ui::content_width(&p, None, "Désactiver", &ast, None) + 28.0;
                let br = Rect::from_min_size(pos2(fr.right() - 22.0 - w, fr.center().y - 18.0), vec2(w, 36.0));
                if ui::button(ui, br, "disable_fast", None, "Désactiver", ast, true).clicked() {
                    self.elevated("--disable-fast-startup", "Démarrage rapide désactivé.", "Échec de la désactivation");
                }
                y = fr.bottom() + 20.0;
            }
            Some(false) => {
                ui::text(&p, pos2(c.left() + 4.0, y + 9.0), Align2::LEFT_CENTER, ic::CHECK_CIRCLE, ui::icon(16.0), col::ON);
                ui::text(&p, pos2(c.left() + 30.0, y + 9.0), Align2::LEFT_CENTER, "Démarrage rapide de Windows désactivé", ui::regular(13.0), col::MUTED);
                y += 18.0 + 20.0;
            }
            None => {}
        }

        let dir = crate::config::data_dir();
        let files = [
            (ic::FOLDER, "Répertoire", dir.clone(), false),
            (ic::TUNE, "Configuration", crate::config::config_path(), false),
            (ic::DOC, "Journal", dir.join("log.txt"), true),
        ];
        let fc = Rect::from_min_size(pos2(c.left(), y), vec2(c.width(), 12.0 + 58.0 * files.len() as f32));
        ui::card(&p, fc);
        let mut ry = fc.top() + 6.0;
        for (k, (icon_c, label, path, go)) in files.into_iter().enumerate() {
            let cy = ry + 29.0;
            ui::text(&p, pos2(fc.left() + 22.0, cy), Align2::LEFT_CENTER, icon_c, ui::icon(17.0), col::MUTED);
            ui::text(&p, pos2(fc.left() + 56.0, cy - 1.0), Align2::LEFT_BOTTOM, label, ui::regular(13.0), col::TEXT);
            ui::text(&p, pos2(fc.left() + 56.0, cy + 2.0), Align2::LEFT_TOP, path.display(), ui::mono(11.5), col::DIM);
            let st = BtnStyle { border: Color32::TRANSPARENT, ..BtnStyle::secondary() }.r(9.0).size(12.5, 12.0);
            let ow = ui::content_width(&p, None, "Ouvrir", &st, Some(ic::OPEN)) + 24.0;
            let or = Rect::from_min_size(pos2(fc.right() - 22.0 - ow, cy - 15.0), vec2(ow, 30.0));
            if ui::button_ex(ui, or, ("open", k), None, "Ouvrir", st, true, Some(ic::OPEN)).clicked() {
                let _ = if k == 0 {
                    std::process::Command::new("explorer.exe").arg(&path).spawn()
                } else {
                    std::process::Command::new("notepad.exe").arg(&path).spawn()
                };
                self.toast(if k == 0 { "Ouverture dans l'Explorateur…".to_string() } else { format!("Ouverture de {}…", label.to_lowercase()) }, Kind::Info);
            }
            if go {
                let gw = ui::content_width(&p, None, "Accéder", &st, Some(ic::FORWARD)) + 24.0;
                let gr = Rect::from_min_size(pos2(or.left() - 8.0 - gw, cy - 15.0), vec2(gw, 30.0));
                if ui::button_ex(ui, gr, ("go", k), None, "Accéder", st, true, Some(ic::FORWARD)).clicked() {
                    self.page = Page::Log;
                    self.read_log();
                }
            }
            ry += 58.0;
        }
    }

    // -----------------------------------------------------------------------
    // Page Journal
    // -----------------------------------------------------------------------

    fn page_log(&mut self, ui: &mut Ui, c: Rect) {
        let now = ui.input(|i| i.time);
        if now - self.log_read_at > 1.5 {
            self.read_log();
        }
        ui.ctx().request_repaint_after(Duration::from_millis(1500));
        let p = ui.painter().clone();
        let path = crate::config::data_dir().join("log.txt");
        let hb = self.header(&p, c, "Journal", &path.display().to_string());
        let card = Rect::from_min_max(pos2(c.left(), hb + 20.0), c.right_bottom());
        ui::dark_card(&p, card);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(card.shrink2(vec2(1.0, 10.0))).id_salt("log"));
        egui::ScrollArea::vertical().id_salt("log_scroll").show(&mut child, |ui| {
            let w = ui.available_width();
            let p = ui.painter().clone();
            if self.log_rows.is_empty() {
                let (r, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
                ui::text(&p, pos2(r.left() + 20.0, r.center().y), Align2::LEFT_CENTER, "Journal vide pour l'instant.", ui::mono(12.5), col::DIM);
            }
            for row in &self.log_rows {
                let tw = w - 20.0 - 64.0 - 14.0 - 7.0 - 14.0 - 20.0;
                let g = ui::galley(&p, row.msg.clone(), ui::mono(12.5), col::LOGTXT, tw);
                let h = g.size().y.max(17.0) + 12.0;
                let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
                let cy = r.top() + 6.0 + 8.5;
                ui::text(&p, pos2(r.left() + 20.0, cy), Align2::LEFT_CENTER, &row.t, ui::mono(12.5), col::DIM);
                let dc = match (row.lvl, row.err) {
                    (_, true) => col::RED,
                    (Kind::Ok, _) => col::ON,
                    (Kind::Warn, _) => col::AMBER,
                    (Kind::Info, _) => col::GREY_DOT,
                };
                ui::dot(&p, pos2(r.left() + 20.0 + 64.0 + 14.0 + 3.5, cy), dc, false);
                p.galley(pos2(r.left() + 20.0 + 64.0 + 14.0 + 7.0 + 14.0, r.top() + 6.0), g, col::LOGTXT);
            }
        });
    }

    // -----------------------------------------------------------------------
    // Surcouches : barre « non enregistré », toast
    // -----------------------------------------------------------------------

    fn overlays(&mut self, ctx: &egui::Context, main: Rect) {
        if self.dirty() {
            let label = "Modifications non enregistrées";
            let text_w = ctx.fonts_mut(|f| f.layout_no_wrap(label.into(), ui::regular(13.0), Color32::WHITE).size().x);
            let save_w = ctx.fonts_mut(|f| f.layout_no_wrap("Enregistrer".into(), ui::semibold(13.0), Color32::WHITE).size().x)
                + ctx.fonts_mut(|f| f.layout_no_wrap("Ctrl S".into(), ui::mono(11.0), Color32::WHITE).size().x);
            let w_cancel = 12.0 * 2.0 + ctx.fonts_mut(|f| f.layout_no_wrap("Annuler".into(), ui::regular(13.0), Color32::WHITE).size().x);
            let w_save = 14.0 * 2.0 + save_w + 6.0;
            let total = 18.0 + 7.0 + 14.0 + text_w + 14.0 + w_cancel + 14.0 + w_save + 8.0;
            let pos = pos2(main.center().x - total / 2.0, main.bottom() - 22.0 - 48.0);
            egui::Area::new(uid("dirty_bar")).order(egui::Order::Foreground).fixed_pos(pos).show(ctx, |ui| {
                let (r, _) = ui.allocate_exact_size(vec2(total, 48.0), Sense::hover());
                let p = ui.painter().clone();
                p.add(egui::Shadow { offset: [0, 18], blur: 50, spread: 0, color: ui::black(0.55) }.as_shape(r, 14));
                ui::rounded(&p, r, 14.0, ui::rgba(22, 25, 30, 0.92), ui::white(0.10));
                let cy = r.center().y;
                p.circle_filled(pos2(r.left() + 18.0 + 3.5, cy), 3.5, col::AMBER);
                let tr = ui::text(&p, pos2(r.left() + 18.0 + 7.0 + 14.0, cy), Align2::LEFT_CENTER, label, ui::regular(13.0), col::TEXT);
                let cr = Rect::from_min_size(pos2(tr.right() + 14.0, cy - 16.0), vec2(w_cancel, 32.0));
                if ui::button(ui, cr, "revert", None, "Annuler", BtnStyle::ghost(col::TEXT2), true).clicked() {
                    self.cfg = self.saved.clone();
                }
                let sr = Rect::from_min_size(pos2(cr.right() + 14.0, cy - 16.0), vec2(w_save, 32.0));
                let resp = ui.interact(sr, uid("save_btn"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                p.rect_filled(sr, CornerRadius::same(9), if resp.hovered() { Color32::WHITE } else { col::TEXT });
                let t = ui::text(&p, pos2(sr.left() + 14.0, cy), Align2::LEFT_CENTER, "Enregistrer", ui::semibold(13.0), col::BG);
                ui::text(&p, pos2(t.right() + 6.0, cy), Align2::LEFT_CENTER, "Ctrl S", ui::mono(11.0), ui::alpha(col::BG, 0.55));
                if resp.clicked() {
                    self.save();
                }
            });
        }

        if let Some((text, kind, t0)) = self.toast.clone() {
            let now = ctx.input(|i| i.time);
            if now - t0 > 3.2 {
                self.toast = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
                let tw = ctx.fonts_mut(|f| f.layout_no_wrap(text.clone(), ui::regular(13.0), Color32::WHITE).size().x);
                let w = 16.0 + 7.0 + 10.0 + tw + 16.0;
                let pos = pos2(main.right() - 24.0 - w, main.top() + 20.0);
                egui::Area::new(uid("toast")).order(egui::Order::Tooltip).fixed_pos(pos).interactable(false).show(ctx, |ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(w, 38.0), Sense::hover());
                    let p = ui.painter().clone();
                    p.add(egui::Shadow { offset: [0, 18], blur: 50, spread: 0, color: ui::black(0.55) }.as_shape(r, 12));
                    ui::rounded(&p, r, 12.0, ui::rgba(22, 25, 30, 0.94), ui::white(0.10));
                    let (dc, glow) = match kind {
                        Kind::Warn => (col::AMBER, false),
                        Kind::Info => (col::BLUE, false),
                        Kind::Ok => (col::ON, true),
                    };
                    ui::dot(&p, pos2(r.left() + 16.0 + 3.5, r.center().y), dc, glow);
                    ui::text(&p, pos2(r.left() + 16.0 + 17.0, r.center().y), Align2::LEFT_CENTER, &text, ui::regular(13.0), col::TEXT);
                });
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Petits composants de page
// ---------------------------------------------------------------------------

/// Position des petites puces d'une moitié de tuile dupliquée, et si elles tiennent
/// (sans toucher le numéro, le nom ni la pastille « lien » centrale).
fn half_chip_layout(p: &egui::Painter, hr: Rect, group: Rect, m: &MonitorConfig) -> (Vec<Rect>, bool, f32) {
    let widths: Vec<f32> = ["Démarrage", "Arrêt"].iter().map(|l| ui::text_width(p, l, ui::mono(9.5)) + 20.0).collect();
    let inner_w = hr.width() - 16.0;
    let one_row = widths.iter().sum::<f32>() + 3.0 <= inner_w;
    let chips_h = if one_row { 12.0 } else { 27.0 };
    let bottom = hr.bottom() - 8.0;
    let top = bottom - chips_h;
    let mut rects = Vec::new();
    let mut cx = hr.left() + 8.0;
    for (j, cw) in widths.iter().enumerate() {
        let cy = if one_row { top } else { top + j as f32 * 15.0 };
        if !one_row {
            cx = hr.left() + 8.0;
        }
        rects.push(Rect::from_min_size(pos2(cx, cy), vec2(*cw, 12.0)));
        cx += cw + 3.0;
    }
    let name_h = ui::galley(p, m.name.clone(), ui::semibold(11.0), Color32::WHITE, inner_w).size().y.min(28.0);
    let fits_w = widths.iter().all(|w| *w <= inner_w);
    let fits_h = top - 4.0 - name_h >= hr.top() + 30.0;
    let link = Rect::from_center_size(group.center(), vec2(32.0, 32.0)).expand(8.0);
    let clear = !rects.iter().any(|r| r.intersects(link));
    (rects, fits_w && fits_h && clear, chips_h)
}

fn section_label(ui: &mut Ui, w: f32, label: &str, pad_top: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(w, pad_top + 14.0 + 8.0), Sense::hover());
    let p = ui.painter();
    ui::text(p, pos2(r.left() + 20.0, r.top() + pad_top), Align2::LEFT_TOP, label, ui::semibold(11.0), col::DIM);
}

/// Ligne avec libellé, description et interrupteur. Retourne vrai si cliquée.
fn toggle_row(ui: &mut Ui, w: f32, id: impl std::hash::Hash + std::fmt::Debug, label: &str, desc: &str, value: bool) -> bool {
    let p = ui.painter().clone();
    let g = ui::galley(&p, desc, ui::regular(12.0), col::MUTED, w - 40.0 - 38.0 - 12.0);
    let h = 10.0 + 18.0 + 2.0 + g.size().y + 10.0;
    let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let id = uid(id);
    let resp = ui.interact(r, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.hovered() {
        p.rect_filled(r, CornerRadius::ZERO, ui::white(0.03));
    }
    ui::text(&p, pos2(r.left() + 20.0, r.top() + 10.0), Align2::LEFT_TOP, label, ui::regular(13.5), col::TEXT);
    p.galley(pos2(r.left() + 20.0, r.top() + 10.0 + 20.0), g, col::MUTED);
    ui::toggle(ui, Rect::from_min_size(pos2(r.right() - 20.0 - 38.0, r.center().y - 11.0), vec2(38.0, 22.0)), value, id.with("tg"));
    resp.clicked()
}

fn text_field(ui: &mut Ui, r: Rect, id: impl std::hash::Hash + std::fmt::Debug, value: &mut String) {
    let p = ui.painter().clone();
    let bg = p.add(egui::Shape::Noop);
    let te = egui::TextEdit::singleline(value)
        .id(uid(id))
        .frame(egui::Frame::NONE)
        .font(ui::mono(12.5))
        .text_color(col::TEXT)
        .desired_width(r.width() - 24.0)
        .align(Align2::LEFT_CENTER);
    let resp = ui.put(r.shrink2(vec2(12.0, 0.0)), te);
    let border = if resp.has_focus() { col::BLUE } else { ui::white(0.09) };
    p.set(bg, egui::epaint::RectShape::new(r, CornerRadius::same(10), ui::black(0.3), egui::Stroke::new(1.0, border), egui::StrokeKind::Inside));
}

fn ha_yaml(webhook_id: &str) -> String {
    format!(
        "alias: PC -> Denon
description: Allume / éteint le Denon selon l'état du PC (Ultimate Power Sync)
mode: queued
triggers:
  - trigger: webhook
    webhook_id: {webhook_id}
    allowed_methods: [POST]
    local_only: true
actions:
  - choose:
      - conditions: \"{{{{ trigger.json.state == 'on' }}}}\"
        sequence:
          - action: media_player.turn_on
            target:
              entity_id: media_player.denon
      - conditions: \"{{{{ trigger.json.state == 'off' }}}}\"
        sequence:
          - action: media_player.turn_off
            target:
              entity_id: media_player.denon
"
    )
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.handle_messages();
        self.style_native_window();
        let ctx = ui.ctx().clone();
        if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::CTRL, Key::S))) && self.dirty() {
            self.save();
        }

        let root = ui.max_rect();
        let p = ui.painter().clone();
        self.background(&p, root);

        let title = Rect::from_min_size(root.min, vec2(root.width(), TITLE_H));
        self.title_bar(ui, title);
        let side = Rect::from_min_max(pos2(root.left(), title.bottom()), pos2(root.left() + SIDEBAR_W, root.bottom()));
        self.sidebar(ui, side);

        let main = Rect::from_min_max(pos2(side.right(), title.bottom()), root.right_bottom());
        let content = main.shrink2(vec2(28.0, 24.0));
        let mut page_ui = ui.new_child(egui::UiBuilder::new().max_rect(main).id_salt(("page", self.page as u8)));
        page_ui.set_clip_rect(main);
        match self.page {
            Page::Screens => self.page_screens(&mut page_ui, content),
            Page::Seq => self.page_seq(&mut page_ui, content),
            Page::Ha => self.page_ha(&mut page_ui, content),
            Page::Svc => self.page_svc(&mut page_ui, content),
            Page::Log => self.page_log(&mut page_ui, content),
        }
        self.overlays(&ctx, main);
        self.resize_handles(ui, root);
        if !self.pending.is_empty() {
            ctx.request_repaint();
        }
    }
}
