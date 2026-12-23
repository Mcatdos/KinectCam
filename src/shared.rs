//! Estado compartido entre los hilos: interfaz, Kinect (USB) y procesado/salida.

use crate::settings::Settings;
use crate::v4l2::LoopDev;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Instant;

/// Bloquea un mutex aunque otro hilo haya fallado con él tomado: aquí solo hay
/// datos simples que siguen siendo válidos, y un `unwrap` dentro de la función
/// de aviso de libusb (código C) abortaría todo el programa.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Despierta a la interfaz cuando hay algo nuevo que dibujar, para que no
/// tenga que estar preguntando 60 veces por segundo.
struct Waker {
    tx: UnixStream,
    rx: UnixStream,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RawKind {
    /// Mosaico Bayer GRBG de 8 bits (cámara de color).
    Bayer,
    /// UYVY 4:2:2 (modo YUV de la cámara de color).
    Uyvy,
    /// Infrarrojo, 10 bits empaquetados.
    Ir10Packed,
    /// Profundidad, 11 bits empaquetados.
    Depth11Packed,
    /// RGB24 ya decodificado (modo demostración).
    Rgb,
}

pub struct RawFrame {
    pub kind: RawKind,
    pub w: usize,
    pub h: usize,
    pub data: Vec<u8>,
    pub seq: u64,
    pub time: Instant,
}

pub struct Preview {
    pub w: usize,
    pub h: usize,
    /// Píxeles 0x00RRGGBB listos para copiar al framebuffer de la ventana.
    pub pixels: Vec<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MotorState {
    Unknown,
    Ready,
    /// Modelo 1473: el motor va por el chip de audio y necesita firmware.
    NeedsFirmware,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub connected: bool,
    pub model: String,
    pub message: String,
    pub needs_setup: bool,
    pub motor: MotorState,
    pub tilt_deg: Option<f32>,
    pub tilt_moving: bool,
    pub in_fps: f32,
    pub out_fps: f32,
    pub proc_ms: f32,
    pub streaming: bool,
    pub out_desc: String,
    pub out_error: String,
    pub setup_running: bool,
    pub setup_result: String,
    /// Una actualización se está buscando o descargando.
    pub update_running: bool,
    pub update_msg: String,
    /// Hay una versión nueva ya instalada: falta reiniciar.
    pub update_ready: bool,
}

impl Default for Status {
    fn default() -> Self {
        Status {
            connected: false,
            model: String::new(),
            message: "Buscando el Kinect…".into(),
            needs_setup: false,
            motor: MotorState::Unknown,
            tilt_deg: None,
            tilt_moving: false,
            in_fps: 0.0,
            out_fps: 0.0,
            proc_ms: 0.0,
            streaming: false,
            out_desc: String::new(),
            out_error: String::new(),
            setup_running: false,
            setup_result: String::new(),
            update_running: false,
            update_msg: String::new(),
            update_ready: false,
        }
    }
}

pub struct Shared {
    pub settings: Mutex<Settings>,
    pub settings_gen: AtomicU64,

    pub raw: Mutex<RawFrame>,
    pub raw_cv: Condvar,

    pub preview: Mutex<Preview>,
    pub preview_seq: AtomicU64,
    /// Tamaño en píxeles del panel de vista previa (lo fija la interfaz).
    pub preview_w: AtomicU32,
    pub preview_h: AtomicU32,

    pub status: Mutex<Status>,
    pub status_gen: AtomicU64,

    /// Tabla de conversión del valor crudo de profundidad (0..2047) a milímetros,
    /// calculada con la calibración que trae cada Kinect.
    pub depth_to_mm: Mutex<Vec<u16>>,
    pub depth_gen: AtomicU64,

    /// Cámaras virtuales disponibles (las busca el hilo de procesado).
    pub devices: Mutex<Vec<LoopDev>>,
    pub devices_gen: AtomicU64,
    /// La ventana está a la vista: si no, no se prepara la vista previa.
    pub visible: AtomicBool,
    pub quit: AtomicBool,
    waker: Waker,
}

impl Shared {
    pub fn new(settings: Settings) -> std::io::Result<Shared> {
        let (tx, rx) = UnixStream::pair()?;
        tx.set_nonblocking(true)?;
        rx.set_nonblocking(true)?;
        Ok(Shared {
            settings: Mutex::new(settings),
            settings_gen: AtomicU64::new(1),
            raw: Mutex::new(RawFrame {
                kind: RawKind::Rgb,
                w: 0,
                h: 0,
                data: Vec::new(),
                seq: 0,
                time: Instant::now(),
            }),
            raw_cv: Condvar::new(),
            preview: Mutex::new(Preview { w: 0, h: 0, pixels: Vec::new() }),
            preview_seq: AtomicU64::new(0),
            preview_w: AtomicU32::new(640),
            preview_h: AtomicU32::new(480),
            status: Mutex::new(Status::default()),
            status_gen: AtomicU64::new(1),
            depth_to_mm: Mutex::new(crate::kinect::fallback_depth_table()),
            depth_gen: AtomicU64::new(1),
            devices: Mutex::new(Vec::new()),
            devices_gen: AtomicU64::new(1),
            visible: AtomicBool::new(true),
            quit: AtomicBool::new(false),
            waker: Waker { tx, rx },
        })
    }

    /// Descriptor que la interfaz vigila con poll().
    pub fn wake_fd(&self) -> RawFd {
        self.waker.rx.as_raw_fd()
    }

    pub fn wake_ui(&self) {
        // Si el búfer está lleno ya hay un aviso pendiente: no pasa nada.
        let _ = (&self.waker.tx).write(&[1]);
    }

    pub fn drain_wake(&self) {
        let mut b = [0u8; 256];
        while matches!((&self.waker.rx).read(&mut b), Ok(n) if n == b.len()) {}
    }

    pub fn set_depth_table(&self, table: Vec<u16>) {
        *lock(&self.depth_to_mm) = table;
        self.depth_gen.fetch_add(1, Ordering::SeqCst);
    }

    pub fn settings(&self) -> Settings {
        lock(&self.settings).clone()
    }

    pub fn update_settings(&self, f: impl FnOnce(&mut Settings)) {
        let mut s = lock(&self.settings);
        let before = s.clone();
        f(&mut s);
        if *s != before {
            self.settings_gen.fetch_add(1, Ordering::SeqCst);
            self.wake_ui();
        }
    }

    pub fn status(&self) -> Status {
        lock(&self.status).clone()
    }

    pub fn update_status(&self, f: impl FnOnce(&mut Status)) {
        let mut s = lock(&self.status);
        let before = s.clone();
        f(&mut s);
        // Avisar solo si cambió algo: cada aviso redibuja la ventana entera.
        if *s != before {
            self.status_gen.fetch_add(1, Ordering::SeqCst);
            self.wake_ui();
        }
    }

    /// Publica un fotograma crudo nuevo para el hilo de procesado.
    pub fn push_raw(&self, kind: RawKind, w: usize, h: usize, data: &[u8]) {
        let mut r = lock(&self.raw);
        r.kind = kind;
        r.w = w;
        r.h = h;
        r.data.clear();
        r.data.extend_from_slice(data);
        r.seq += 1;
        r.time = Instant::now();
        drop(r);
        self.raw_cv.notify_all();
    }

    pub fn quitting(&self) -> bool {
        self.quit.load(Ordering::Relaxed)
    }
}
