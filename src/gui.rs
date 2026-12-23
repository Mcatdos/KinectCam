//! Pantalla de la app: vista previa, motor y panel de ajustes.

use crate::canvas::{self, Canvas, Fonts, Rect, BODY, BOLD, SMALL, TITLE};
use crate::ffi::{poll, PollFd, POLLIN};
use crate::kinect::Cmd;
use crate::settings::*;
use crate::shared::{lock, MotorState, Shared, Status};
use crate::v4l2::LoopDev;
use crate::widgets::*;
use crate::x11::{render_icon, XWin};
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

const SIDEBAR_W: i32 = 372;
const HEADER_H: i32 = 58;
const MOTOR_H: i32 = 118;
const M: i32 = 16;

/// Los cambios se guardan juntos, no en cada paso de un deslizador.
const SAVE_DELAY: Duration = Duration::from_secs(2);

struct App {
    shared: Arc<Shared>,
    cmd: Sender<Cmd>,
    icon: (Vec<u32>, Vec<u32>),
    devs: Vec<LoopDev>,
    last_save: Instant,
    pending_save: bool,
    preview_rect: Rect,
    /// Se pidió reabrir la app para usar la versión nueva.
    restart: bool,
}

fn fmt_signed(v: i32) -> String {
    if v > 0 {
        format!("+{v}")
    } else {
        format!("{v}")
    }
}

impl App {
    fn spawn_setup(&self) {
        let shared = self.shared.clone();
        let cmd = self.cmd.clone();
        shared.update_status(|s| {
            s.setup_running = true;
            s.setup_result = "Esperando autorización…".into();
        });
        std::thread::spawn(move || {
            let r = crate::setup::run_setup();
            shared.update_status(|s| {
                s.setup_running = false;
                s.setup_result = match &r {
                    Ok(t) => t.clone(),
                    Err(e) => format!("✗ {e}"),
                };
            });
            if r.is_ok() {
                std::thread::sleep(Duration::from_millis(800));
                let _ = cmd.send(Cmd::Reconnect);
            }
        });
    }

    fn spawn_firmware_picker(&self) {
        let shared = self.shared.clone();
        let cmd = self.cmd.clone();
        std::thread::spawn(move || {
            let Some(path) = crate::setup::pick_file("Elige el firmware audios.bin del Kinect") else { return };
            let msg = match std::fs::read(&path) {
                Ok(d) if crate::kinect::firmware_is_valid(&d) => {
                    let dir = crate::settings::config_dir();
                    let _ = std::fs::create_dir_all(&dir);
                    match std::fs::write(dir.join("audios.bin"), &d) {
                        Ok(()) => {
                            let _ = cmd.send(Cmd::Reconnect);
                            "Firmware guardado. Reconectando el Kinect…".to_string()
                        }
                        Err(e) => format!("No se pudo guardar el firmware: {e}"),
                    }
                }
                Ok(_) => "Ese archivo no parece el firmware audios.bin del Kinect.".into(),
                Err(e) => format!("No se pudo leer el archivo: {e}"),
            };
            shared.update_status(|s| s.setup_result = msg);
        });
    }

    fn header(&mut self, ui: &mut Ui, w: i32, status: &Status) {
        ui.c.fill(Rect::new(0, 0, w, HEADER_H), BG);
        // logo
        let (ic, ia) = (&self.icon.0, &self.icon.1);
        for y in 0..34 {
            for x in 0..34 {
                let a = ia[y * 34 + x];
                if a > 0 {
                    let i = (12 + y) * ui.c.w + (M as usize + x);
                    if i < ui.c.px.len() {
                        ui.c.px[i] = canvas::blend(ui.c.px[i], ic[y * 34 + x], a);
                    }
                }
            }
        }
        ui.c.text(ui.f, TITLE, M + 46, 30, "KinectCam 360", TEXT);
        let sub = if status.connected { status.model.clone() } else { "Kinect de Xbox 360 como cámara web".into() };
        ui.c.text(ui.f, SMALL, M + 46, 47, &sub, MUTED);

        // píldora de estado
        let (dot, label) = if status.connected && status.streaming && status.in_fps > 0.5 {
            (ACCENT, "En vivo")
        } else if status.connected {
            (WARN, "Conectado")
        } else {
            (ERR, "Sin Kinect")
        };
        let tw = ui.f.width(BOLD, label);
        let pill = Rect::new(w - M - tw - 40, 15, tw + 40, 28);
        ui.c.round_rect(pill, 14, CARD);
        ui.c.circle(pill.x as f32 + 16.0, pill.y as f32 + 14.0, 4.5, dot);
        ui.c.text_left(ui.f, BOLD, Rect::new(pill.x + 28, pill.y, tw + 4, pill.h), label, TEXT);
    }

    fn preview_panel(&self, c: &mut Canvas, f: &Fonts, r: Rect, s: &Settings, status: &Status) {
        c.set_clip(r);
        c.round_rect(r, 12, 0x08090b);
        if s.preview {
            let p = lock(&self.shared.preview);
            if p.w > 0 && p.w as i32 <= r.w && p.h as i32 <= r.h {
                let x = r.x + (r.w - p.w as i32) / 2;
                let y = r.y + (r.h - p.h as i32) / 2;
                c.blit(&p.pixels, p.w, p.h, x, y);
            }
        } else {
            c.text_center(f, BODY, r, "Vista previa desactivada (ahorra CPU)", DIM);
        }
        // esquinas redondeadas sobre la imagen
        round_corners(c, r, 12, BG);

        // chips superpuestos
        let mode = ["Cámara", "Infrarrojo", "Profundidad"][s.mode.index()];
        let im = s.input_mode();
        let chip = format!("{mode} · {}×{}", im.w, im.h);
        let cw = f.width(BOLD, &chip) + 22;
        let cr = Rect::new(r.x + 12, r.y + 12, cw, 26);
        c.round_rect_a(cr, 13, 0x000000, 150);
        c.text_center(f, BOLD, cr, &chip, TEXT);

        if status.streaming {
            let t = if s.paused { "PAUSA" } else { "● EN VIVO" };
            let tw = f.width(SMALL, t) + 18;
            let lr = Rect::new(r.right() - 12 - tw, r.y + 12, tw, 26);
            c.round_rect_a(lr, 13, if s.paused { WARN } else { 0xc0392b }, 220);
            c.text_center(f, SMALL, lr, t, 0xffffff);
        }

        let stats = format!(
            "Kinect {:.0} fps  →  salida {:.0} fps   ·   {:.1} ms",
            status.in_fps, status.out_fps, status.proc_ms
        );
        let sw = f.width(SMALL, &stats) + 20;
        let sr = Rect::new(r.right() - 12 - sw, r.bottom() - 36, sw, 24);
        c.round_rect_a(sr, 12, 0x000000, 150);
        c.text_center(f, SMALL, sr, &stats, 0xd0d5de);
        c.reset_clip();
    }

    fn motor_card(&mut self, ui: &mut Ui, r: Rect, s: &mut Settings, status: &Status) {
        ui.c.round_rect(r, 12, PANEL);
        let inner = r.inset(14);
        ui.c.text(ui.f, BOLD, inner.x, inner.y + 13, "Motor e inclinación", TEXT);
        let angle = match (status.motor, status.tilt_deg) {
            (MotorState::Ready, Some(a)) => format!("Ángulo actual: {a:+.0}°{}", if status.tilt_moving { " · moviendo…" } else { "" }),
            (MotorState::Ready, None) => "Ángulo actual: moviendo…".into(),
            _ => String::new(),
        };
        if !angle.is_empty() {
            let aw = ui.f.width(SMALL, &angle);
            ui.c.text(ui.f, SMALL, inner.right() - aw, inner.y + 13, &angle, MUTED);
        }
        let row = Rect::new(inner.x, inner.y + 26, inner.w, 34);
        let ready = status.motor == MotorState::Ready;
        if !status.connected || ready {
            let bw = 44;
            let up = Rect::new(row.x, row.y, bw, row.h);
            let down = Rect::new(row.x + bw + 6, row.y, bw, row.h);
            let level = Rect::new(row.x + 2 * (bw + 6), row.y, 86, row.h);
            let en = ready;
            let mut new_tilt = None;
            if ui.button_rect(up, "", false, en) {
                new_tilt = Some((s.tilt + 5).min(27));
            }
            arrow(ui.c, up, true, if en { TEXT } else { DIM });
            if ui.button_rect(down, "", false, en) {
                new_tilt = Some((s.tilt - 5).max(-27));
            }
            arrow(ui.c, down, false, if en { TEXT } else { DIM });
            if ui.button_rect(level, "Nivelar", false, en) {
                new_tilt = Some(0);
            }
            let led_w = 150;
            let sl = Rect::new(level.right() + 12, row.y, row.w - (level.right() + 12 - row.x) - led_w - 12, row.h);
            let shown = ui.st.tilt_drag.unwrap_or(s.tilt);
            if let Some(v) = ui.slider_rect(sl, "tilt", shown, -27, 27, en) {
                ui.st.tilt_drag = Some(v);
            }
            if ui.st.tilt_drag.is_some() && ui.st.active != Some(id("tilt")) {
                new_tilt = ui.st.tilt_drag.take();
            }
            if let Some(t) = new_tilt {
                s.tilt = t;
                let _ = self.cmd.send(Cmd::Tilt(t));
            }
            let led_items: Vec<String> = LED_OPTIONS.iter().map(|l| format!("LED: {l}")).collect();
            let lr = Rect::new(row.right() - led_w, row.y, led_w, row.h);
            if en {
                if let Some(i) = ui.dropdown_rect(lr, "led", &led_items, s.led) {
                    s.led = i;
                    let _ = self.cmd.send(Cmd::Led(LED_VALUES[i]));
                }
            } else {
                ui.c.round_rect(lr, 7, CARD);
                ui.c.text_center(ui.f, BODY, lr, &led_items[s.led], DIM);
            }
            let hint = if !status.connected {
                "Conecta el Kinect para mover el motor.".to_string()
            } else {
                format!("Objetivo {}° · no lo muevas con la mano: el motor es delicado.", fmt_signed(shown))
            };
            ui.c.text(ui.f, SMALL, inner.x, row.bottom() + 20, &hint, DIM);
        } else if status.motor == MotorState::NeedsFirmware {
            let msg = "Tu modelo (1473/1517) controla el motor y el LED con el chip de audio, que necesita el firmware audios.bin. La cámara funciona sin él.";
            let lines = ui.f.wrap(SMALL, msg, inner.w - 220);
            for (i, l) in lines.iter().enumerate().take(3) {
                ui.c.text(ui.f, SMALL, inner.x, row.y + 13 + i as i32 * 16, l, MUTED);
            }
            let b = Rect::new(inner.right() - 200, row.y + 4, 200, 34);
            if ui.button_rect(b, "Cargar audios.bin…", true, true) {
                self.spawn_firmware_picker();
            }
        } else {
            ui.c.text(ui.f, SMALL, inner.x, row.y + 20, "No se encontró el motor de este Kinect.", MUTED);
        }
    }

    fn sidebar(&mut self, ui: &mut Ui, area: Rect, s: &mut Settings, status: &Status) {
        ui.c.round_rect(area, 12, PANEL);
        let view = area.inset(2);
        ui.c.set_clip(view);
        ui.hit = view;
        if view.contains(ui.inp.mx, ui.inp.my) && ui.inp.wheel != 0 && ui.st.popup.is_none() {
            ui.st.scroll += ui.inp.wheel * 48;
            ui.inp.wheel = 0;
        }
        let max_scroll = (ui.st.content_h - view.h).max(0);
        ui.st.scroll = ui.st.scroll.clamp(0, max_scroll);
        let mut col = Col { x: area.x + 18, y: area.y + 10 - ui.st.scroll, w: area.w - 36 };

        // ── Modo
        ui.section(&mut col, "Modo del sensor");
        if let Some(i) = ui.segmented(&mut col, &["Cámara", "Infrarrojo", "Profundidad"], s.mode.index()) {
            s.mode = Mode::from_index(i);
        }
        let inputs: Vec<String> = inputs_for(s.mode).iter().map(|m| m.label.to_string()).collect();
        let cur = match s.mode {
            Mode::Color => s.color_input,
            Mode::Ir => s.ir_input,
            Mode::Depth => 0,
        };
        if let Some(i) = ui.dropdown(&mut col, "input", "Resolución y fps de entrada", &inputs, cur) {
            match s.mode {
                Mode::Color => s.color_input = i,
                Mode::Ir => s.ir_input = i,
                Mode::Depth => {}
            }
        }

        // ── Imagen
        match s.mode {
            Mode::Color => self.color_section(ui, &mut col, s),
            Mode::Ir => {
                ui.section(&mut col, "Infrarrojo");
                ui.small(&mut col, "Paleta", MUTED);
                col.gap(4);
                if let Some(i) = ui.chips(&mut col, &IR_PALETTES, Some(s.ir_palette), 3) {
                    s.ir_palette = i;
                }
                if let Some(v) = ui.slider(&mut col, "irg", "Ganancia", s.ir_gain, 50, 400, &|v| format!("{v}%"), true) {
                    s.ir_gain = v;
                }
                if let Some(v) = ui.slider(&mut col, "irgam", "Gamma", s.ir_gamma, 40, 250, &|v| format!("{:.2}", v as f32 / 100.0), true) {
                    s.ir_gamma = v;
                }
                if let Some(v) = ui.slider(&mut col, "irp", "Potencia del proyector IR", s.ir_projector, 1, 50, &|v| format!("{v}"), true) {
                    s.ir_projector = v;
                }
                ui.small(&mut col, "El IR ve en la oscuridad total gracias al proyector de puntos del Kinect.", DIM);
            }
            Mode::Depth => {
                ui.section(&mut col, "Profundidad");
                ui.small(&mut col, "Paleta", MUTED);
                col.gap(4);
                if let Some(i) = ui.chips(&mut col, &DEPTH_PALETTES, Some(s.depth_palette), 3) {
                    s.depth_palette = i;
                }
                let m = |v: i32| format!("{:.2} m", v as f32 / 100.0);
                if let Some(v) = ui.slider(&mut col, "dn", "Distancia mínima", s.depth_near_cm, 40, 900, &m, true) {
                    s.depth_near_cm = v.min(s.depth_far_cm - 20);
                }
                if let Some(v) = ui.slider(&mut col, "df", "Distancia máxima", s.depth_far_cm, 60, 1000, &m, true) {
                    s.depth_far_cm = v.max(s.depth_near_cm + 20);
                }
                if let Some(v) = ui.toggle(&mut col, "Invertir colores (cerca ↔ lejos)", s.depth_invert, true) {
                    s.depth_invert = v;
                }
                ui.small(&mut col, "El Kinect mide de ~0,5 m a ~4,5 m. Fuera de ese rango se ve negro.", DIM);
            }
        }
        col.gap(4);
        if let Some(v) = ui.toggle(&mut col, "Espejo (como un espejo)", s.mirror, true) {
            s.mirror = v;
        }
        if let Some(v) = ui.toggle(&mut col, "Voltear vertical (Kinect de cabeza)", s.flip, true) {
            s.flip = v;
        }

        // ── Salida
        ui.section(&mut col, "Cámara virtual");
        let mut dev_items = vec!["Automática".to_string()];
        for d in &self.devs {
            dev_items.push(format!("{} · {}", d.name, d.path));
        }
        dev_items.push("Desactivada".to_string());
        let dev_sel = if s.out_device.is_empty() {
            0
        } else if s.out_device == "-" {
            dev_items.len() - 1
        } else {
            self.devs.iter().position(|d| d.path == s.out_device).map(|i| i + 1).unwrap_or(0)
        };
        if let Some(i) = ui.dropdown(&mut col, "dev", "Dispositivo", &dev_items, dev_sel) {
            s.out_device = if i == 0 {
                String::new()
            } else if i == dev_items.len() - 1 {
                "-".into()
            } else {
                // La lista pudo cambiar con el menú abierto.
                self.devs.get(i - 1).map(|d| d.path.clone()).unwrap_or_default()
            };
        }
        let res_items: Vec<String> = OUT_RES
            .iter()
            .map(|(w, _h, l)| {
                if *w == 0 {
                    let (ow, oh) = crate::process::output_size(&Settings { out_res: 0, ..s.clone() });
                    format!("{l} ({ow}×{oh})")
                } else {
                    l.to_string()
                }
            })
            .collect();
        if let Some(i) = ui.dropdown(&mut col, "ores", "Resolución de salida", &res_items, s.out_res) {
            s.out_res = i;
        }
        let fps_items: Vec<String> = OUT_FPS.iter().map(|f| format!("{f} fps")).collect();
        if let Some(i) = ui.dropdown(&mut col, "ofps", "Fotogramas por segundo", &fps_items, s.out_fps) {
            s.out_fps = i;
        }
        let in_fps = s.input_mode().fps;
        if OUT_FPS[s.out_fps] > in_fps {
            ui.small(&mut col, &format!("El sensor da como máximo {in_fps} fps en este modo; se repetirán fotogramas."), WARN);
            col.gap(4);
        }
        ui.small(&mut col, "Encuadre", MUTED);
        col.gap(4);
        if let Some(i) = ui.segmented(&mut col, &FIT_MODES, s.fit) {
            s.fit = i;
        }
        let fmt_items: Vec<String> = OUT_FORMATS.iter().map(|f| f.to_string()).collect();
        if let Some(i) = ui.dropdown(&mut col, "ofmt", "Formato de píxel", &fmt_items, s.out_format) {
            s.out_format = i;
        }
        if let Some(v) = ui.toggle(&mut col, "Pausar imagen (privacidad)", s.paused, true) {
            s.paused = v;
        }
        if let Some(v) = ui.toggle(&mut col, "Vista previa en esta ventana", s.preview, true) {
            s.preview = v;
        }
        if status.streaming {
            ui.small(&mut col, &format!("Transmitiendo en {}", status.out_desc), ACCENT_HI);
        }
        if !status.out_error.is_empty() {
            ui.small(&mut col, &status.out_error, WARN);
        }
        col.gap(6);
        let setup_label = if status.setup_running { "Configurando…" } else { "Configurar sistema…" };
        if ui.button(&mut col, setup_label, status.needs_setup || (!status.streaming && s.out_device != "-"), !status.setup_running) {
            self.spawn_setup();
        }
        ui.small(&mut col, "Instala permisos USB del Kinect, bloquea el driver gspca_kinect y crea la cámara virtual «Kinect 360» (pide tu contraseña).", DIM);
        if !status.setup_result.is_empty() {
            col.gap(4);
            let ok = !status.setup_result.starts_with('✗');
            ui.small(&mut col, &status.setup_result, if ok { ACCENT_HI } else { ERR });
        }

        // ── Kinect
        ui.section(&mut col, "Kinect");
        let color = if status.connected { TEXT } else if status.needs_setup { WARN } else { MUTED };
        ui.label(&mut col, &status.message, color);
        col.gap(6);
        if ui.button(&mut col, "Reconectar", false, true) {
            let _ = self.cmd.send(Cmd::Reconnect);
        }

        // ── Aplicación
        ui.section(&mut col, "Aplicación");
        ui.label(&mut col, concat!("Versión ", env!("CARGO_PKG_VERSION")), TEXT);
        if !status.update_msg.is_empty() {
            col.gap(2);
            let color = if status.update_msg.starts_with('✗') { WARN } else { ACCENT_HI };
            ui.small(&mut col, &status.update_msg, color);
        }
        col.gap(6);
        if status.update_ready {
            if ui.button(&mut col, "Reiniciar ahora", true, true) {
                self.restart = true;
            }
        } else {
            let label = if status.update_running { "Actualizando…" } else { "Buscar actualizaciones" };
            if ui.button(&mut col, label, false, !status.update_running) {
                crate::update::spawn(&self.shared, true);
            }
        }
        if let Some(v) = ui.toggle(&mut col, "Actualizar sola al abrir", s.auto_update, true) {
            s.auto_update = v;
        }
        col.gap(10);

        ui.st.content_h = col.y + ui.st.scroll - area.y;
        // barra de desplazamiento
        if ui.st.content_h > view.h {
            let frac = view.h as f32 / ui.st.content_h as f32;
            let bh = ((view.h as f32 * frac) as i32).max(30);
            let by = view.y + ((view.h - bh) as f32 * ui.st.scroll as f32 / max_scroll.max(1) as f32) as i32;
            ui.c.round_rect(Rect::new(area.right() - 8, by, 4, bh), 2, 0x3a4150);
        }
        ui.c.reset_clip();
        ui.hit = Rect::new(0, 0, ui.c.w as i32, ui.c.h as i32);
    }

    fn color_section(&mut self, ui: &mut Ui, col: &mut Col, s: &mut Settings) {
        ui.section(col, "Perfil de color");
        let names: Vec<&str> = PRESETS.iter().map(|(n, _)| *n).collect();
        if let Some(i) = ui.chips(col, &names, s.preset_index(), 4) {
            s.color = PRESETS[i].1;
        }
        if s.preset_index().is_none() {
            ui.small(col, "Perfil personalizado", ACCENT_HI);
            col.gap(2);
        }
        if let Some(i) = ui.segmented(col, &TONES, s.color.tone) {
            s.color.tone = i;
            if i != 0 {
                s.color.saturation = 0;
            } else if s.color.saturation == 0 {
                s.color.saturation = 100;
            }
        }
        let p = &mut s.color;
        if let Some(v) = ui.slider(col, "br", "Brillo", p.brightness, -100, 100, &fmt_signed, true) {
            p.brightness = v;
        }
        if let Some(v) = ui.slider(col, "ct", "Contraste", p.contrast, -100, 100, &fmt_signed, true) {
            p.contrast = v;
        }
        let tone_color = p.tone == 0;
        if let Some(v) = ui.slider(col, "sat", "Saturación", p.saturation, 0, 200, &|v| format!("{v}%"), tone_color) {
            p.saturation = v;
        }
        if let Some(v) = ui.slider(col, "gam", "Gamma", p.gamma, 40, 250, &|v| format!("{:.2}", v as f32 / 100.0), true) {
            p.gamma = v;
        }
        if let Some(v) = ui.slider(col, "temp", "Temperatura (frío ↔ cálido)", p.temperature, -100, 100, &fmt_signed, tone_color) {
            p.temperature = v;
        }
        if let Some(v) = ui.slider(col, "tint", "Matiz (verde ↔ magenta)", p.tint, -100, 100, &fmt_signed, tone_color) {
            p.tint = v;
        }
        if let Some(v) = ui.slider(col, "sharp", "Nitidez", p.sharpness, 0, 100, &|v| format!("{v}"), true) {
            p.sharpness = v;
        }

        ui.section(col, "Sensor de color (hardware)");
        if let Some(v) = ui.toggle(col, "Balance de blancos automático", s.auto_white_balance, true) {
            s.auto_white_balance = v;
        }
        if let Some(v) = ui.toggle(col, "Exposición automática", s.auto_exposure, true) {
            s.auto_exposure = v;
        }
        if !s.auto_exposure {
            if let Some(v) = ui.slider(col, "exp", "Exposición", s.exposure_ms, 1, 60, &|v| format!("{v} ms"), true) {
                s.exposure_ms = v;
            }
        }
        if let Some(v) = ui.toggle(col, "Antiparpadeo de luces", s.anti_flicker, true) {
            s.anti_flicker = v;
        }
        if let Some(v) = ui.toggle(col, "Color sin procesar (raw)", s.raw_color, true) {
            s.raw_color = v;
        }
        if ui.button(col, "Restablecer imagen", false, true) {
            let d = Settings::default();
            s.color = d.color;
            s.auto_white_balance = d.auto_white_balance;
            s.auto_exposure = d.auto_exposure;
            s.anti_flicker = d.anti_flicker;
            s.raw_color = d.raw_color;
        }
    }

    fn frame(&mut self, c: &mut Canvas, inp: &mut Input, fonts: &Fonts, st: &mut UiState) {
        let w = c.w as i32;
        let h = c.h as i32;
        let status = self.shared.status();
        let mut s = self.shared.settings();
        let before = s.clone();

        // Las ventanas emergentes capturan el clic antes que el resto.
        if inp.pressed {
            if let Some(p) = &st.popup {
                if p.rect.contains(inp.mx, inp.my) {
                    let i = ((inp.my - p.rect.y - 4) / p.item_h) as usize;
                    if i < p.items.len() {
                        st.popup_result = Some((p.id, i));
                    }
                }
                st.popup = None;
                inp.consumed = true;
            }
        }

        c.reset_clip();
        c.fill(Rect::new(0, 0, w, h), BG);
        let mut ui = Ui { c, f: fonts, inp, st, hit: Rect::new(0, 0, w, h) };
        self.header(&mut ui, w, &status);
        let side = Rect::new(w - M - SIDEBAR_W, HEADER_H, SIDEBAR_W, h - HEADER_H - M);
        let left_w = side.x - M - M;
        let preview = Rect::new(M, HEADER_H, left_w, (h - HEADER_H - M - MOTOR_H - 12).max(100));
        let motor = Rect::new(M, preview.bottom() + 12, left_w, MOTOR_H);
        self.preview_rect = preview;
        self.preview_panel(ui.c, fonts, preview, &s, &status);
        self.motor_card(&mut ui, motor, &mut s, &status);
        self.sidebar(&mut ui, side, &mut s, &status);
        if let Some(p) = &ui.st.popup {
            draw_popup(ui.c, fonts, p, ui.inp.mx, ui.inp.my);
        }
        if ui.inp.released {
            ui.st.active = None;
        }

        if s != before {
            self.shared.update_settings(|x| *x = s.clone());
            self.pending_save = true;
        }
        let pw = (self.preview_rect.w - 4).max(16) as u32;
        let ph = (self.preview_rect.h - 4).max(16) as u32;
        self.shared.preview_w.store(pw, Ordering::Relaxed);
        self.shared.preview_h.store(ph, Ordering::Relaxed);
    }
}

/// Como mucho 60 redibujados por segundo: un ratón de juego manda hasta mil
/// movimientos por segundo.
const FRAME: Duration = Duration::from_millis(16);

/// Abre la ventana y la atiende hasta que se cierra. Devuelve true si hay que
/// volver a abrir la app (recién actualizada).
pub fn run(shared: Arc<Shared>, cmd: Sender<Cmd>) -> Result<bool, String> {
    // Con este alto, 640×480 cabe en la vista previa sin escalar.
    let mut xw = XWin::open(1080, 688)?;
    let mut canvas = Canvas::new(xw.w, xw.h);
    xw.bind(&mut canvas);
    let mut app = App {
        shared: shared.clone(),
        cmd,
        icon: render_icon(34),
        devs: Vec::new(),
        last_save: Instant::now(),
        pending_save: false,
        preview_rect: Rect::new(0, 0, 640, 480),
        restart: false,
    };
    let fonts = Fonts::load();
    let mut st = UiState::default();
    let mut inp = Input { mx: -1, my: -1, ..Default::default() };
    let mut full = true;
    let mut last_draw: Option<Instant> = None;
    let (mut last_devs, mut last_status, mut last_settings, mut last_preview) = (0, 0, 0, 0);
    let mut fds = [
        PollFd { fd: xw.fd(), events: POLLIN, revents: 0 },
        PollFd { fd: shared.wake_fd(), events: POLLIN, revents: 0 },
    ];

    while !shared.quitting() && !app.restart {
        // Dormir hasta que haya algo que hacer.
        let now = Instant::now();
        let since = last_draw.map_or(FRAME, |t| now.duration_since(t));
        let wait = if full && xw.visible {
            FRAME.saturating_sub(since)
        } else if app.pending_save {
            SAVE_DELAY.saturating_sub(app.last_save.elapsed())
        } else {
            Duration::from_secs(60)
        };
        if !xw.pending() {
            // +1 ms: poll trabaja en milisegundos enteros y redondear hacia
            // abajo lo haría dar vueltas en vacío.
            let ms = if wait.is_zero() { 0 } else { wait.as_millis() as i32 + 1 };
            unsafe { poll(fds.as_mut_ptr(), fds.len() as _, ms) };
        }
        shared.drain_wake();
        let ev = xw.events(&mut inp);
        if ev.close {
            break;
        }
        if ev.resized {
            canvas.resize(xw.w, xw.h);
            xw.bind(&mut canvas);
        }
        full |= ev.redraw || ev.click || ev.resized;
        shared.visible.store(xw.visible, Ordering::Relaxed);

        let dg = shared.devices_gen.load(Ordering::SeqCst);
        if dg != last_devs {
            last_devs = dg;
            app.devs = lock(&shared.devices).clone();
            // Un menú abierto mostraría la lista vieja.
            st.popup = None;
            full = true;
        }
        let gens = (shared.status_gen.load(Ordering::SeqCst), shared.settings_gen.load(Ordering::SeqCst));
        if gens != (last_status, last_settings) {
            (last_status, last_settings) = gens;
            full = true;
        }

        if app.pending_save && app.last_save.elapsed() >= SAVE_DELAY {
            crate::settings::save(&shared.settings());
            app.pending_save = false;
            app.last_save = Instant::now();
        }
        if !xw.visible {
            continue;
        }

        let pg = shared.preview_seq.load(Ordering::SeqCst);
        let preview_changed = pg != last_preview;
        let due = ev.click || ev.resized || last_draw.is_none_or(|t| t.elapsed() >= FRAME);
        if (full && due) || (preview_changed && st.popup.is_some()) {
            app.frame(&mut canvas, &mut inp, &fonts, &mut st);
            // Un clic puede abrir o cerrar elementos: se dibuja otra vez para
            // que se vea el estado definitivo.
            let had_click = inp.pressed || inp.released;
            inp.pressed = false;
            inp.released = false;
            inp.consumed = false;
            inp.wheel = 0;
            if had_click {
                app.frame(&mut canvas, &mut inp, &fonts, &mut st);
            }
            xw.present(Rect::new(0, 0, xw.w as i32, xw.h as i32));
            full = false;
            last_draw = Some(Instant::now());
        } else if preview_changed {
            let (s, status) = (shared.settings(), shared.status());
            app.preview_panel(&mut canvas, &fonts, app.preview_rect, &s, &status);
            xw.present(app.preview_rect);
        }
        last_preview = pg;
    }
    crate::settings::save(&shared.settings());
    Ok(app.restart)
}
