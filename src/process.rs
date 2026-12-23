//! Hilo de procesado: decodifica los fotogramas del Kinect, aplica el perfil
//! de color / paleta, escala a la resolución de salida y escribe en la cámara
//! virtual. También genera la vista previa de la ventana.

use crate::canvas::{self, Canvas, Fonts, Rect};
use crate::colormap::{depth_color, ir_color};
use crate::image::*;
use crate::settings::{Mode, Settings, OUT_FPS, OUT_RES};
use crate::shared::{lock, RawKind, Shared};
use crate::v4l2::{self, Output, PixFmt};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

// ───────────────────────── Hilo de procesado ─────────────────────────

/// Reparte los fotogramas de salida en el tiempo sobre una rejilla fija, para
/// que el tiempo de proceso no baje los fps. Un fotograma nuevo sale en cuanto
/// llega si está cerca de su hueco; si no llega ninguno, se repite el último.
struct Pacer {
    next: Instant,
}

impl Pacer {
    fn ready_at(&self, interval: Duration, fresh: bool) -> Instant {
        let slack = interval.mul_f32(0.4);
        if fresh {
            self.next.checked_sub(slack).unwrap_or(self.next)
        } else {
            self.next + slack
        }
    }

    fn emitted(&mut self, now: Instant, interval: Duration) {
        self.next = (self.next + interval).max(now);
    }
}

#[derive(Clone, PartialEq)]
struct Target {
    path: String,
    w: usize,
    h: usize,
    fmt: PixFmt,
    fps: u32,
}

/// La cámara virtual abierta y la política para reabrirla.
struct Sink {
    out: Option<Output>,
    wanted: Option<Target>,
    error: String,
    retry_at: Instant,
}

impl Sink {
    fn open(&mut self, t: &Target) -> Result<(), String> {
        self.out = Some(Output::open(&t.path, t.w, t.h, t.fmt, t.fps)?);
        self.error.clear();
        Ok(())
    }

    /// Ajusta la salida a lo pedido. Devuelve true si se abrió de nuevo.
    fn ensure(&mut self, target: Option<&Target>) -> bool {
        let Some(t) = target else {
            self.out = None;
            return false;
        };
        if self.wanted.as_ref() != Some(t) {
            self.wanted = Some(t.clone());
            self.retry_at = Instant::now();
        }
        let old = self.out.as_mut().filter(|o| o.path == t.path).map(|o| {
            if o.fps != t.fps {
                o.set_fps(t.fps);
            }
            Target { path: o.path.clone(), w: o.w, h: o.h, fmt: o.fmt, fps: t.fps }
        });
        if old.as_ref() == Some(t) {
            self.error.clear();
            return false;
        }
        if Instant::now() < self.retry_at {
            return false;
        }
        self.retry_at = Instant::now() + Duration::from_secs(2);
        // v4l2loopback no deja cambiar el formato mientras alguien mira: en vez
        // de cortarle la imagen, se sigue con el anterior hasta que cierre.
        if old.is_some() && v4l2::used_by_others(&t.path) {
            self.error = "El cambio de resolución o formato se aplicará cuando cierres las apps que usan la cámara.".into();
            return false;
        }
        self.out = None;
        if let Err(e) = self.open(t) {
            if let Some(old) = old {
                let _ = self.open(&old);
                self.retry_at = Instant::now() + Duration::from_secs(10);
            }
            self.error = e;
        }
        self.out.is_some()
    }
}

/// Resolución de salida para unos ajustes dados.
pub fn output_size(s: &Settings) -> (usize, usize) {
    let (w, h, _) = OUT_RES[s.out_res.min(OUT_RES.len() - 1)];
    if w != 0 {
        return (w, h);
    }
    let im = s.input_mode();
    // 640×488 (IR) se publica como 640×480 para que cambiar de modo no
    // obligue a cambiar el formato de la cámara virtual.
    if im.w == 640 { (640, 480) } else { (im.w, im.h) }
}

pub fn resolve_device(s: &Settings, devs: &[v4l2::LoopDev]) -> Option<String> {
    if s.out_device == "-" {
        return None; // salida desactivada por el usuario
    }
    if !s.out_device.is_empty() {
        if devs.iter().any(|d| d.path == s.out_device) {
            return Some(s.out_device.clone());
        }
        return None;
    }
    devs.iter()
        .find(|d| d.name.to_lowercase().contains("kinect"))
        .or_else(|| devs.first())
        .map(|d| d.path.clone())
}

struct Engine {
    fonts: Fonts,
    luts: ColorLuts,
    ir_lut: Box<[[u8; 3]; 1024]>,
    ir_key: Option<(usize, i32, i32)>,
    depth_lut: Box<[[u8; 3]; 2048]>,
    depth_key: Option<(usize, i32, i32, bool, u64)>,
    debayer: Debayer,
    rgb: Vec<u8>,
    tmp: Vec<u8>,
    in_w: usize,
    in_h: usize,
}

impl Engine {
    fn decode(&mut self, shared: &Shared, kind: RawKind, w: usize, h: usize, data: &[u8], s: &Settings) -> bool {
        let n = w * h;
        self.rgb.resize(n * 3, 0);
        match kind {
            RawKind::Bayer if data.len() >= n => self.debayer.run(data, w, h, &mut self.rgb),
            RawKind::Uyvy if data.len() >= n * 2 => uyvy_to_rgb(data, w, h, &mut self.rgb),
            RawKind::Rgb if data.len() >= n * 3 => self.rgb.copy_from_slice(&data[..n * 3]),
            RawKind::Ir10Packed if data.len() >= n * 10 / 8 => {
                let key = (s.ir_palette, s.ir_gain, s.ir_gamma);
                if self.ir_key != Some(key) {
                    self.ir_key = Some(key);
                    let gain = s.ir_gain as f32 / 100.0;
                    let gamma = s.ir_gamma as f32 / 100.0;
                    for (i, c) in self.ir_lut.iter_mut().enumerate() {
                        let v = ((i as f32 / 1023.0) * gain).clamp(0.0, 1.0).powf(1.0 / gamma);
                        *c = ir_color(s.ir_palette, v);
                    }
                }
                decode_ir(data, n, &self.ir_lut, &mut self.rgb);
            }
            RawKind::Depth11Packed if data.len() >= n * 11 / 8 => {
                let key = (s.depth_palette, s.depth_near_cm, s.depth_far_cm, s.depth_invert, shared.depth_gen.load(Ordering::SeqCst));
                if self.depth_key != Some(key) {
                    self.depth_key = Some(key);
                    let table = lock(&shared.depth_to_mm);
                    let near = s.depth_near_cm as f32 * 10.0;
                    let far = (s.depth_far_cm as f32 * 10.0).max(near + 50.0);
                    for (raw, c) in self.depth_lut.iter_mut().enumerate() {
                        let mm = table[raw] as f32;
                        *c = if mm <= 0.0 || mm > far * 1.0001 + 2000.0 {
                            [0, 0, 0]
                        } else {
                            let mut t = ((mm - near) / (far - near)).clamp(0.0, 1.0);
                            if s.depth_invert {
                                t = 1.0 - t;
                            }
                            depth_color(s.depth_palette, t)
                        };
                    }
                }
                decode_depth(data, n, &self.depth_lut, &mut self.rgb);
            }
            _ => return false,
        }
        if matches!(kind, RawKind::Bayer | RawKind::Uyvy | RawKind::Rgb) {
            self.luts.apply(&s.color, &mut self.rgb);
            sharpen(&mut self.rgb, &mut self.tmp, w, h, s.color.sharpness);
        }
        self.in_w = w;
        self.in_h = h;
        true
    }

    /// Cartel para cuando no hay imagen (Kinect desconectado o en pausa).
    fn placeholder(&self, w: usize, h: usize, title: &str, sub: &str, out: &mut Vec<u8>) {
        let mut c = Canvas::new(w, h);
        for y in 0..h {
            let t = y as f32 / h as f32;
            let col = canvas::mix(0x1b1f27, 0x0e1014, t);
            c.px[y * w..(y + 1) * w].fill(col);
        }
        let big = if h >= 400 { canvas::BIG } else { canvas::TITLE };
        let cy = h as i32 / 2;
        // icono: barra del Kinect
        let bw = (w as i32 / 5).clamp(40, 220);
        let bh = (bw / 6).max(8);
        let bar = Rect::new(w as i32 / 2 - bw / 2, cy - bh - 40.min(h as i32 / 6), bw, bh);
        c.round_rect(bar, bh / 2, 0x3a404c);
        for i in 0..3 {
            let cx = bar.x as f32 + bw as f32 * (0.3 + 0.2 * i as f32);
            c.circle(cx, bar.y as f32 + bh as f32 / 2.0, bh as f32 * 0.28, if i == 1 { 0x52b043 } else { 0x15181e });
        }
        let tw = self.fonts.width(big, title);
        c.text(&self.fonts, big, (w as i32 - tw) / 2, cy + 10, title, 0xe8eaf0);
        let sw = self.fonts.width(canvas::BODY, sub);
        c.text(&self.fonts, canvas::BODY, (w as i32 - sw) / 2, cy + 10 + self.fonts.font(big).line_h, sub, 0x9aa3b2);
        out.resize(w * h * 3, 0);
        for (i, p) in c.px.iter().enumerate() {
            out[i * 3] = (p >> 16) as u8;
            out[i * 3 + 1] = (p >> 8) as u8;
            out[i * 3 + 2] = *p as u8;
        }
    }
}

/// Cada cuánto se reenvía un cartel fijo (sin Kinect o en pausa).
const IDLE_INTERVAL: Duration = Duration::from_millis(200);
/// Sin fotogramas durante este tiempo se muestra el cartel.
const STALE: Duration = Duration::from_millis(1500);

pub fn run(shared: Arc<Shared>) {
    let mut eng = Engine {
        fonts: Fonts::load(),
        luts: ColorLuts::new(),
        ir_lut: Box::new([[0; 3]; 1024]),
        ir_key: None,
        depth_lut: Box::new([[0; 3]; 2048]),
        depth_key: None,
        debayer: Debayer::default(),
        rgb: Vec::new(),
        tmp: Vec::new(),
        in_w: 0,
        in_h: 0,
    };
    let (mut raw_buf, mut out_rgb, mut out_bytes, mut prev_rgb) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut out_scaler, mut prev_scaler) = (Resampler::default(), Resampler::default());

    let start = Instant::now();
    let mut settings = shared.settings();
    let mut settings_gen = 0;
    let mut last_seq = 0u64;
    let mut last_frame: Option<Instant> = None;
    let mut pending: Option<(RawKind, usize, usize)> = None;
    let mut have_frame = false;

    let mut pacer = Pacer { next: start };
    let mut sink = Sink { out: None, wanted: None, error: String::new(), retry_at: start };
    let mut finder = v4l2::DeviceList::default();
    let mut devs: Vec<v4l2::LoopDev> = Vec::new();
    let mut next_scan = start;

    // Cartel que se está mostrando (vacío = imagen real) y qué hay ya calculado.
    let mut placeholder = String::new();
    let mut render = true;
    let mut size = (0usize, 0usize);
    let mut last_preview_key = (0usize, 0usize, 0usize, 0usize);

    let mut writes = 0u32;
    let mut stat_time = start;
    let mut proc_ms = 0.0f32;

    while !shared.quitting() {
        let gen = shared.settings_gen.load(Ordering::SeqCst);
        if gen != settings_gen {
            settings_gen = gen;
            settings = shared.settings();
            render = true;
        }
        let fps = OUT_FPS[settings.out_fps.min(OUT_FPS.len() - 1)];
        let interval = if placeholder.is_empty() { Duration::from_secs_f64(1.0 / fps as f64) } else { IDLE_INTERVAL };

        // Esperar un fotograma nuevo o el momento de enviar.
        let deadline = pacer.ready_at(interval, pending.is_some());
        let new_frame = {
            let wait = deadline.saturating_duration_since(Instant::now());
            let (mut raw, _) = shared
                .raw_cv
                .wait_timeout_while(lock(&shared.raw), wait, |r| r.seq == last_seq && !shared.quitting())
                .unwrap_or_else(|e| e.into_inner());
            (raw.seq != last_seq).then(|| {
                last_seq = raw.seq;
                std::mem::swap(&mut raw_buf, &mut raw.data);
                (raw.kind, raw.w, raw.h, raw.time)
            })
        };
        if let Some((kind, w, h, t)) = new_frame {
            // Los fotogramas de un modo anterior se descartan.
            let expected = kind == RawKind::Rgb
                || match settings.mode {
                    Mode::Color => matches!(kind, RawKind::Bayer | RawKind::Uyvy),
                    Mode::Ir => kind == RawKind::Ir10Packed,
                    Mode::Depth => kind == RawKind::Depth11Packed,
                };
            pending = expected.then_some((kind, w, h));
            if expected {
                last_frame = Some(t);
            }
        }
        let now = Instant::now();
        if now < pacer.ready_at(interval, pending.is_some()) {
            continue;
        }

        // Cámara virtual: buscarla y (re)abrirla si cambió algo.
        if now >= next_scan {
            next_scan = now + Duration::from_secs(3);
            let found = finder.refresh();
            if found != devs {
                devs = found;
                *lock(&shared.devices) = devs.clone();
                shared.devices_gen.fetch_add(1, Ordering::SeqCst);
                shared.wake_ui();
                sink.retry_at = now;
            }
        }
        let (want_w, want_h) = output_size(&settings);
        let target = resolve_device(&settings, &devs).map(|path| Target {
            path,
            w: want_w,
            h: want_h,
            fmt: PixFmt::from_index(settings.out_format),
            fps,
        });
        if target.is_none() {
            sink.error = if settings.out_device == "-" {
                String::new()
            } else if devs.is_empty() {
                "No hay ninguna cámara virtual. Pulsa «Configurar sistema».".into()
            } else {
                format!("{} no está disponible", settings.out_device)
            };
        }
        if sink.ensure(target.as_ref()) {
            render = true;
        }
        let (ow, oh) = sink.out.as_ref().map_or((want_w, want_h), |o| (o.w, o.h));
        if size != (ow, oh) {
            size = (ow, oh);
            render = true;
        }

        // Decodificar solo si alguien va a ver el resultado.
        let preview = settings.preview && shared.visible.load(Ordering::Relaxed);
        let stale = last_frame.is_none_or(|t| now.duration_since(t) > STALE);
        let mut timed = false;
        if let Some((kind, w, h)) = pending.take() {
            if (preview || sink.out.is_some()) && !settings.paused && eng.decode(&shared, kind, w, h, &raw_buf, &settings) {
                have_frame = true;
                render = true;
                timed = true;
            }
        }

        if settings.paused || stale || !have_frame {
            let (title, sub) = if settings.paused {
                ("Cámara en pausa", "La imagen del Kinect está oculta")
            } else if lock(&shared.status).connected {
                ("Esperando imagen…", "Iniciando el sensor del Kinect")
            } else {
                ("Kinect desconectado", "Conecta el Kinect para ver la imagen")
            };
            render |= placeholder != title;
            if render {
                eng.placeholder(ow, oh, title, sub, &mut out_rgb);
                placeholder = title.into();
            }
            have_frame &= !stale;
        } else if render || !placeholder.is_empty() {
            render = true;
            placeholder.clear();
            out_rgb.resize(ow * oh * 3, 0);
            let (fit, mirror, flip) = (Fit::from_index(settings.fit), settings.mirror, settings.flip);
            out_scaler.run(&eng.rgb, &mut out_rgb, Geometry { sw: eng.in_w, sh: eng.in_h, dw: ow, dh: oh, fit, mirror, flip });
        }

        if let Some(o) = sink.out.as_mut() {
            // Al repetir un fotograma se reenvían los bytes ya convertidos.
            if render {
                out_bytes.resize(o.fmt.frame_size(ow, oh), 0);
                match o.fmt {
                    PixFmt::Yuyv => rgb_to_yuyv(&out_rgb, ow, oh, &mut out_bytes),
                    PixFmt::I420 => rgb_to_i420(&out_rgb, ow, oh, &mut out_bytes),
                    PixFmt::Rgb24 => out_bytes.copy_from_slice(&out_rgb[..ow * oh * 3]),
                }
            }
            match o.write(&out_bytes) {
                Ok(()) => writes += 1,
                Err(e) => {
                    sink.out = None;
                    sink.error = e;
                    sink.retry_at = now + Duration::from_secs(1);
                }
            }
        }
        pacer.emitted(now, interval);

        // Vista previa para la ventana (solo si el fotograma cambió).
        let pw = shared.preview_w.load(Ordering::Relaxed).max(16) as usize;
        let ph = shared.preview_h.load(Ordering::Relaxed).max(16) as usize;
        if preview && (render || (pw, ph, ow, oh) != last_preview_key) {
            last_preview_key = (pw, ph, ow, oh);
            let s = (pw as f32 / ow as f32).min(ph as f32 / oh as f32);
            let (vw, vh) = (((ow as f32 * s) as usize).max(1), ((oh as f32 * s) as usize).max(1));
            prev_rgb.resize(vw * vh * 3, 0);
            let g = Geometry { sw: ow, sh: oh, dw: vw, dh: vh, fit: Fit::Stretch, mirror: false, flip: false };
            prev_scaler.run(&out_rgb, &mut prev_rgb, g);
            let mut p = lock(&shared.preview);
            (p.w, p.h) = (vw, vh);
            p.pixels.resize(vw * vh, 0);
            rgb_to_xrgb(&prev_rgb, &mut p.pixels);
            drop(p);
            shared.preview_seq.fetch_add(1, Ordering::SeqCst);
            shared.wake_ui();
        } else if !preview {
            // Al volver a mostrar la ventana hay que redibujarla.
            last_preview_key = (0, 0, 0, 0);
        }
        render = false;
        if timed {
            proc_ms = proc_ms * 0.9 + now.elapsed().as_secs_f32() * 1000.0 * 0.1;
        }

        if stat_time.elapsed() >= Duration::from_secs(1) {
            let out_fps = (writes as f32 / stat_time.elapsed().as_secs_f32()).round();
            writes = 0;
            stat_time = Instant::now();
            let desc = sink.out.as_ref().map(|o| {
                let name = devs.iter().find(|d| d.path == o.path).map_or("", |d| d.name.as_str());
                format!("{} «{}» · {}×{} {} · {} fps", o.path, name, o.w, o.h, o.fmt.name(), o.fps)
            });
            shared.update_status(|st| {
                st.out_fps = out_fps;
                st.proc_ms = (proc_ms * 10.0).round() / 10.0;
                st.streaming = desc.is_some();
                st.out_desc = desc.unwrap_or_default();
                st.out_error.clone_from(&sink.error);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Simula 10 s de entrada a `fin` fps y salida a `fout`, con `work` ms de
    /// proceso. Devuelve (enviados/s, repetidos/s, espera media en ms).
    fn simulate(fin: f64, fout: f64, work: f64, phase: f64) -> (f64, f64, f64) {
        let t0 = Instant::now();
        let at = |s: f64| t0 + Duration::from_secs_f64(s);
        let iv = Duration::from_secs_f64(1.0 / fout);
        let mut p = Pacer { next: t0 };
        let (mut t, mut n, mut sent, mut repeated, mut waited) = (0.0f64, 0u64, 0u64, 0u64, 0.0f64);
        let mut pending: Option<f64> = None;
        while t < 10.0 {
            let arrival: f64 = phase + n as f64 / fin + if n % 3 == 0 { 0.002 } else { 0.0 };
            let ready = p.ready_at(iv, pending.is_some()).saturating_duration_since(t0).as_secs_f64();
            if arrival <= t.max(ready) {
                t = t.max(arrival);
                pending = Some(arrival);
                n += 1;
                continue;
            }
            t = t.max(ready);
            match pending.take() {
                Some(a) => waited += t - a,
                None => repeated += 1,
            }
            sent += 1;
            p.emitted(at(t), iv);
            t += work / 1000.0;
        }
        (sent as f64 / 10.0, repeated as f64 / 10.0, waited * 1000.0 / (sent - repeated).max(1) as f64)
    }

    #[test]
    fn pacing() {
        for phase in [0.0, 0.01, 0.02, 0.03] {
            // Una PC lenta (15 ms por fotograma) debe seguir dando 30 fps sin repetir.
            let (fps, rep, wait) = simulate(30.0, 30.0, 15.0, phase);
            assert!((29.0..=31.0).contains(&fps) && rep < 0.5 && wait < 6.0, "30→30: {fps} {rep} {wait}");
            let (fps, _, _) = simulate(30.0, 24.0, 5.0, phase);
            assert!((23.0..=25.0).contains(&fps), "30→24: {fps}");
            let (fps, rep, _) = simulate(10.0, 30.0, 5.0, phase);
            assert!((29.0..=31.0).contains(&fps) && rep > 18.0, "10→30: {fps} {rep}");
        }
    }
}
