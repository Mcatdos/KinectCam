//! Modo demostración (--demo): imágenes sintéticas para usar la app sin Kinect.

use crate::kinect;
use crate::settings::Mode;
use crate::shared::{MotorState, RawKind, Shared};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

/// Fuente sintética para probar la app sin Kinect (--demo). Genera los mismos
/// formatos empaquetados que el sensor real para ejercitar los decodificadores.
pub fn run(shared: Arc<Shared>, rx: mpsc::Receiver<kinect::Cmd>) {
    shared.update_status(|s| {
        s.connected = true;
        s.model = "Modo demostración (sin Kinect)".into();
        s.message = "Imágenes sintéticas: no hay ningún Kinect real conectado.".into();
        s.motor = MotorState::Ready;
        s.tilt_deg = Some(0.0);
    });
    shared.set_depth_table(kinect::depth_table(200.0, 7.5, 120.0, 0.104));
    let start = Instant::now();
    let mut tilt = 0.0f32;
    let mut target = 0.0f32;
    let mut frames = 0u64;
    let mut fps_t = Instant::now();
    while !shared.quitting() {
        while let Ok(c) = rx.try_recv() {
            if let kinect::Cmd::Tilt(d) = c {
                target = d as f32;
            }
        }
        tilt += (target - tilt).clamp(-1.0, 1.0);
        let s = shared.settings();
        let im = s.input_mode();
        let (w, h) = (im.w, im.h);
        let t = start.elapsed().as_secs_f32();
        let n = w * h;
        let blob = |x: usize, y: usize| -> f32 {
            let cx = w as f32 * (0.5 + 0.28 * (t * 0.7).sin());
            let cy = h as f32 * (0.5 + 0.22 * (t * 1.1).cos()) + tilt * 4.0;
            let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt() / (h as f32 * 0.22);
            (1.0 - d).clamp(0.0, 1.0)
        };
        match s.mode {
            Mode::Color => {
                let mut rgb = vec![0u8; n * 3];
                for y in 0..h {
                    for x in 0..w {
                        let i = (y * w + x) * 3;
                        let b = blob(x, y);
                        let fx = x as f32 / w as f32;
                        let fy = y as f32 / h as f32;
                        let checker = (((x / 40) + (y / 40)) % 2) as f32 * 18.0;
                        rgb[i] = (40.0 + 150.0 * fx + 60.0 * b + checker).min(255.0) as u8;
                        rgb[i + 1] = (60.0 + 120.0 * fy + 120.0 * b).min(255.0) as u8;
                        rgb[i + 2] = (150.0 - 90.0 * fx + 40.0 * b + checker).min(255.0) as u8;
                    }
                }
                shared.push_raw(RawKind::Rgb, w, h, &rgb);
            }
            Mode::Ir => {
                let mut packed = vec![0u8; n * 10 / 8];
                let mut acc: u64 = 0;
                let mut bits = 0;
                let mut o = 0;
                for y in 0..h {
                    for x in 0..w {
                        let speckle = (x * 7919 + y * 104729 + (t * 30.0) as usize).is_multiple_of(97) as u32 * 500;
                        let v = ((blob(x, y) * 700.0) as u32 + 120 + speckle).min(1023) as u64;
                        acc = (acc << 10) | v;
                        bits += 10;
                        while bits >= 8 {
                            bits -= 8;
                            packed[o] = (acc >> bits) as u8;
                            o += 1;
                        }
                    }
                }
                shared.push_raw(RawKind::Ir10Packed, w, h, &packed);
            }
            Mode::Depth => {
                let mut packed = vec![0u8; n * 11 / 8];
                let mut acc: u64 = 0;
                let mut bits = 0;
                let mut o = 0;
                for y in 0..h {
                    for x in 0..w {
                        let wall = 920.0 + 60.0 * (x as f32 / w as f32);
                        let v = (wall - blob(x, y) * 380.0) as u64 & 0x7ff;
                        acc = (acc << 11) | v;
                        bits += 11;
                        while bits >= 8 {
                            bits -= 8;
                            packed[o] = (acc >> bits) as u8;
                            o += 1;
                        }
                    }
                }
                shared.push_raw(RawKind::Depth11Packed, w, h, &packed);
            }
        }
        frames += 1;
        if fps_t.elapsed() >= Duration::from_secs(1) {
            let fps = frames as f32 / fps_t.elapsed().as_secs_f32();
            frames = 0;
            fps_t = Instant::now();
            shared.update_status(|st| {
                st.in_fps = fps;
                st.tilt_deg = Some(tilt.round());
            });
        }
        std::thread::sleep(Duration::from_secs_f32(1.0 / im.fps as f32));
    }
}
