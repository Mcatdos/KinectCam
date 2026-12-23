//! Driver del Kinect de Xbox 360 escrito en Rust sobre libusb.
//!
//! El protocolo (comandos de cámara, flujos isócronos, motor, LED y carga de
//! firmware del chip de audio en el modelo 1473) está portado de libfreenect
//! (proyecto OpenKinect, Apache-2.0 / GPL-2.0).

use crate::ffi::*;
use crate::settings::{Mode, Settings, LED_VALUES};
use crate::shared::{MotorState, RawKind, Shared};
use std::ffi::{c_int, c_void};
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

const VID_MICROSOFT: u16 = 0x045e;
const PID_NUI_AUDIO: u16 = 0x02ad;
const PID_NUI_CAMERA: u16 = 0x02ae;
const PID_NUI_MOTOR: u16 = 0x02b0;
const PID_K4W_CAMERA: u16 = 0x02bf;
const PID_K4W_AUDIO: u16 = 0x02be;
const PID_K4W_AUDIO_ALT_1: u16 = 0x02c3;
const PID_K4W_AUDIO_ALT_2: u16 = 0x02bb;
const PID_KV2_CAMERA: u16 = 0x02d9;

const VIDEO_PKT_DATA: usize = 1920 - 12;
const DEPTH_PKT_DATA: usize = 1760 - 12;
const NUM_XFERS: usize = 16;
/// 32 paquetes = 4 ms por aviso. Con 16 el hilo despertaba 500 veces por segundo
/// y el colchón ante un tirón del sistema era de solo 32 ms (ahora 64).
const PKTS_PER_XFER: usize = 32;
const CTRL_TIMEOUT: u32 = 1000;
const ALT_MAGIC: u32 = 0x0602_2009;
const REPLY_MAGIC: u32 = 0x0a6f_e000;

pub enum Cmd {
    Tilt(i32),
    Led(u8),
    Reconnect,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Model {
    Xbox1414,
    Xbox1473,
    K4W,
}

impl Model {
    pub fn name(self) -> &'static str {
        match self {
            Model::Xbox1414 => "Kinect Xbox 360 · modelo 1414",
            Model::Xbox1473 => "Kinect Xbox 360 · modelo 1473/1517",
            Model::K4W => "Kinect para Windows",
        }
    }
}

// ───────────────────── Reensamblado de paquetes ─────────────────────

/// Reconstruye fotogramas a partir de los paquetes isócronos del Kinect
/// (cabecera de 12 bytes "RB" + datos). Port de `stream_process` de libfreenect.
pub struct Packetizer {
    flag: u8,
    synced: bool,
    seq: u8,
    pkt_num: usize,
    pkts_per_frame: usize,
    pkt_size: usize,
    last_pkt_size: usize,
    pub raw: Vec<u8>,
    pub lost: u64,
}

impl Packetizer {
    pub fn new(flag: u8, pkt_size: usize, frame_size: usize) -> Packetizer {
        let mut last = frame_size % pkt_size;
        if last == 0 {
            last = pkt_size;
        }
        Packetizer {
            flag,
            synced: false,
            seq: 0,
            pkt_num: 0,
            pkts_per_frame: frame_size.div_ceil(pkt_size),
            pkt_size,
            last_pkt_size: last,
            raw: vec![0; frame_size],
            lost: 0,
        }
    }

    /// Procesa un paquete. Devuelve `true` cuando hay un fotograma completo en `raw`.
    pub fn process(&mut self, pkt: &[u8]) -> bool {
        if pkt.len() < 12 {
            return false;
        }
        if pkt[0] != b'R' || pkt[1] != b'B' {
            return false;
        }
        let flag = pkt[3];
        let seq = pkt[5];
        let data = &pkt[12..];

        let sof = self.flag | 1;
        let mof = self.flag | 2;
        let eof = self.flag | 5;

        if !self.synced {
            if flag != sof {
                return false;
            }
            self.synced = true;
            self.seq = seq;
            self.pkt_num = 0;
        }

        let mut got_frame = false;

        if self.seq != seq {
            let lost = seq.wrapping_sub(self.seq) as usize;
            self.lost += lost as u64;
            if lost > 5 {
                self.synced = false;
                return false;
            }
            self.seq = seq;
            let left = self.pkts_per_frame - self.pkt_num;
            if left <= lost {
                self.pkt_num = lost - left;
                got_frame = true;
            } else {
                self.pkt_num += lost;
            }
        }

        let last_index = self.pkts_per_frame - 1;
        let expected = if self.pkt_num == last_index { self.last_pkt_size } else { self.pkt_size };

        let consistent = (self.pkt_num == 0 && flag == sof)
            || (self.pkt_num == last_index && flag == eof)
            || (self.pkt_num > 0 && self.pkt_num < last_index && flag == mof);
        if !consistent {
            self.synced = false;
            return got_frame;
        }
        if data.len() > expected {
            return got_frame;
        }

        let off = self.pkt_num * self.pkt_size;
        let end = (off + data.len()).min(self.raw.len());
        if off < end {
            self.raw[off..end].copy_from_slice(&data[..end - off]);
        }

        self.pkt_num += 1;
        self.seq = self.seq.wrapping_add(1);

        if flag == eof {
            self.pkt_num = 0;
            got_frame = true;
        }
        got_frame
    }
}

// ───────────────────────── Flujos isócronos ─────────────────────────

struct IsoStream {
    usb: &'static Usb,
    xfers: Vec<*mut libusb_transfer>,
    buffer: Vec<u8>,
    pkts: usize,
    len: usize,
    dead: bool,
    dead_xfers: usize,
    parser: Packetizer,
    kind: RawKind,
    w: usize,
    h: usize,
    shared: Arc<Shared>,
    device_dead: Arc<AtomicBool>,
    frames: Arc<AtomicU64>,
}

unsafe extern "C" fn iso_callback(xfer: *mut libusb_transfer) {
    let s = &mut *((*xfer).user_data as *mut IsoStream);
    if s.dead {
        s.dead_xfers += 1;
        return;
    }
    match (*xfer).status {
        LIBUSB_TRANSFER_COMPLETED => {
            let descs = ptr::addr_of!((*xfer).iso_packet_desc) as *const libusb_iso_packet_descriptor;
            let base = (*xfer).buffer;
            for i in 0..s.pkts {
                let d = &*descs.add(i);
                let n = (d.actual_length as usize).min(s.len);
                let pkt = std::slice::from_raw_parts(base.add(i * s.len), n);
                if s.parser.process(pkt) {
                    s.shared.push_raw(s.kind, s.w, s.h, &s.parser.raw);
                    s.frames.fetch_add(1, Ordering::Relaxed);
                }
            }
            if (s.usb.libusb_submit_transfer)(xfer) != 0 {
                s.dead_xfers += 1;
                s.device_dead.store(true, Ordering::SeqCst);
            }
        }
        LIBUSB_TRANSFER_NO_DEVICE | LIBUSB_TRANSFER_CANCELLED => {
            s.dead_xfers += 1;
            s.device_dead.store(true, Ordering::SeqCst);
        }
        _ => {
            // Errores esporádicos: se reenvía la transferencia.
            if (s.usb.libusb_submit_transfer)(xfer) != 0 {
                s.dead_xfers += 1;
                s.device_dead.store(true, Ordering::SeqCst);
            }
        }
    }
}

impl IsoStream {
    #[allow(clippy::too_many_arguments)]
    unsafe fn start(
        usb: &'static Usb,
        handle: *mut libusb_device_handle,
        endpoint: u8,
        parser: Packetizer,
        kind: RawKind,
        w: usize,
        h: usize,
        shared: Arc<Shared>,
        device_dead: Arc<AtomicBool>,
        frames: Arc<AtomicU64>,
    ) -> Result<*mut IsoStream, String> {
        let mut len = (usb.libusb_get_max_iso_packet_size)((usb.libusb_get_device)(handle), endpoint);
        if len <= 0 {
            len = 1920;
        }
        let len = len as usize;
        let sp = Box::into_raw(Box::new(IsoStream {
            usb,
            xfers: Vec::with_capacity(NUM_XFERS),
            buffer: vec![0u8; NUM_XFERS * PKTS_PER_XFER * len],
            pkts: PKTS_PER_XFER,
            len,
            dead: false,
            dead_xfers: 0,
            parser,
            kind,
            w,
            h,
            shared,
            device_dead,
            frames,
        }));
        let base = (*sp).buffer.as_mut_ptr();
        let mut last_err = 0;
        for i in 0..NUM_XFERS {
            let t = (usb.libusb_alloc_transfer)(PKTS_PER_XFER as c_int);
            if t.is_null() {
                (*sp).dead_xfers += 1;
                (*sp).xfers.push(ptr::null_mut());
                continue;
            }
            (*t).dev_handle = handle;
            (*t).endpoint = endpoint;
            (*t).transfer_type = LIBUSB_TRANSFER_TYPE_ISOCHRONOUS;
            (*t).timeout = 0;
            (*t).buffer = base.add(i * PKTS_PER_XFER * len);
            (*t).length = (PKTS_PER_XFER * len) as c_int;
            (*t).num_iso_packets = PKTS_PER_XFER as c_int;
            (*t).callback = Some(iso_callback);
            (*t).user_data = sp as *mut c_void;
            let descs = ptr::addr_of_mut!((*t).iso_packet_desc) as *mut libusb_iso_packet_descriptor;
            for p in 0..PKTS_PER_XFER {
                (*descs.add(p)).length = len as u32;
            }
            let r = (usb.libusb_submit_transfer)(t);
            if r < 0 {
                last_err = r;
                (*sp).dead_xfers += 1;
            }
            (*sp).xfers.push(t);
        }
        if (*sp).dead_xfers == NUM_XFERS {
            for &t in &(*sp).xfers {
                if !t.is_null() {
                    (usb.libusb_free_transfer)(t);
                }
            }
            drop(Box::from_raw(sp));
            return Err(format!("no se pudo iniciar la transferencia USB ({})", usb_err(last_err)));
        }
        Ok(sp)
    }

    unsafe fn stop(sp: *mut IsoStream, ctx: *mut libusb_context) {
        let usb = (*sp).usb;
        (*sp).dead = true;
        for &t in &(*sp).xfers {
            if !t.is_null() {
                (usb.libusb_cancel_transfer)(t);
            }
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while (*sp).dead_xfers < NUM_XFERS && Instant::now() < deadline {
            let mut tv = Timeval { tv_sec: 0, tv_usec: 50_000 };
            (usb.libusb_handle_events_timeout)(ctx, &mut tv);
        }
        if (*sp).dead_xfers >= NUM_XFERS {
            for &t in &(*sp).xfers {
                if !t.is_null() {
                    (usb.libusb_free_transfer)(t);
                }
            }
            drop(Box::from_raw(sp));
        }
        // Si alguna transferencia no volvió, se deja la memoria sin liberar a
        // propósito: liberarla con la transferencia en vuelo sería peor.
    }
}

// ───────────────────────────── Dispositivo ─────────────────────────────

pub struct OpenError {
    pub msg: String,
    pub needs_setup: bool,
}

fn oe(msg: impl Into<String>) -> OpenError {
    OpenError { msg: msg.into(), needs_setup: false }
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct ColorFlags {
    awb: bool,
    ae: bool,
    flicker: bool,
    raw: bool,
    exposure_ms: i32,
}

pub struct Kinect {
    usb: &'static Usb,
    ctx: *mut libusb_context,
    cam: *mut libusb_device_handle,
    motor: *mut libusb_device_handle,
    audio: *mut libusb_device_handle,
    pub model: Model,
    pub motor_state: MotorState,
    cam_tag: u16,
    alt_tag: u32,
    video: Option<*mut IsoStream>,
    depth: Option<*mut IsoStream>,
    video_is_yuv: bool,
    detached: bool,
    pub dead: Arc<AtomicBool>,
    pub frames: Arc<AtomicU64>,
    pub depth_to_mm: Option<Vec<u16>>,
}

fn is_audio(pid: u16) -> bool {
    matches!(pid, PID_NUI_AUDIO | PID_K4W_AUDIO | PID_K4W_AUDIO_ALT_1 | PID_K4W_AUDIO_ALT_2)
}

unsafe fn descriptor(usb: &Usb, dev: *mut libusb_device) -> Option<libusb_device_descriptor> {
    let mut d = libusb_device_descriptor::default();
    if (usb.libusb_get_device_descriptor)(dev, &mut d) < 0 {
        None
    } else {
        Some(d)
    }
}

/// Busca el dispositivo hermano (motor o audio) del mismo Kinect que la cámara.
unsafe fn find_sibling(usb: &Usb, camera: *mut libusb_device, list: &[*mut libusb_device], pred: impl Fn(u16) -> bool) -> *mut libusb_device {
    let bus = (usb.libusb_get_bus_number)(camera);
    let parent = (usb.libusb_get_parent)(camera);
    let (mut total, mut same_bus) = (0, 0);
    let (mut single, mut single_bus) = (ptr::null_mut(), ptr::null_mut());
    for &d in list {
        let Some(desc) = descriptor(usb, d) else { continue };
        if desc.idVendor != VID_MICROSOFT || !pred(desc.idProduct) {
            continue;
        }
        total += 1;
        single = if total == 1 { d } else { ptr::null_mut() };
        if (usb.libusb_get_bus_number)(d) != bus {
            continue;
        }
        same_bus += 1;
        single_bus = if same_bus == 1 { d } else { ptr::null_mut() };
        if !parent.is_null() && parent == (usb.libusb_get_parent)(d) {
            return d;
        }
    }
    if !single_bus.is_null() {
        single_bus
    } else {
        single
    }
}

unsafe fn num_interfaces(usb: &Usb, h: *mut libusb_device_handle) -> i32 {
    let mut cfg: *mut u8 = ptr::null_mut();
    if (usb.libusb_get_active_config_descriptor)((usb.libusb_get_device)(h), &mut cfg) < 0 || cfg.is_null() {
        return -1;
    }
    let n = *cfg.add(4) as i32; // bNumInterfaces
    (usb.libusb_free_config_descriptor)(cfg);
    n
}

unsafe fn serial_of(usb: &Usb, h: *mut libusb_device_handle, idx: u8) -> Option<String> {
    let mut buf = [0u8; 256];
    let n = (usb.libusb_get_string_descriptor_ascii)(h, idx, buf.as_mut_ptr(), 256);
    if n < 0 {
        return None;
    }
    Some(String::from_utf8_lossy(&buf[..n as usize]).into_owned())
}

fn le16(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}
fn le32(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

/// Firmware del chip de audio (audios.bin). Solo hace falta para mover el motor
/// y el LED en los modelos 1473/1517 y Kinect para Windows.
pub fn find_firmware() -> Option<PathBuf> {
    let mut paths = Vec::new();
    if let Some(p) = std::env::var_os("LIBFREENECT_FIRMWARE_PATH") {
        paths.push(PathBuf::from(p).join("audios.bin"));
    }
    paths.push(crate::settings::config_dir().join("audios.bin"));
    if let Some(h) = std::env::var_os("HOME") {
        paths.push(PathBuf::from(h).join(".libfreenect/audios.bin"));
    }
    paths.push("/usr/local/share/libfreenect/audios.bin".into());
    paths.push("/usr/share/libfreenect/audios.bin".into());
    paths.into_iter().find(|p| p.is_file())
}

pub fn firmware_is_valid(data: &[u8]) -> bool {
    data.len() > 24 && le32(data, 0) == 0xCA77_F00D
}

impl Kinect {
    pub fn open(usb: &'static Usb, ctx: *mut libusb_context) -> Result<Kinect, OpenError> {
        unsafe {
            let mut raw_list: *mut *mut libusb_device = ptr::null_mut();
            let n = (usb.libusb_get_device_list)(ctx, &mut raw_list);
            if n < 0 {
                return Err(oe(format!("No se pudo leer la lista de USB ({})", usb_err(n as c_int))));
            }
            let list = std::slice::from_raw_parts(raw_list, n as usize).to_vec();
            let r = Self::open_from_list(usb, ctx, &list);
            (usb.libusb_free_device_list)(raw_list, 1);
            r
        }
    }

    unsafe fn open_from_list(usb: &'static Usb, ctx: *mut libusb_context, list: &[*mut libusb_device]) -> Result<Kinect, OpenError> {
        let mut camera: *mut libusb_device = ptr::null_mut();
        let mut cam_desc = libusb_device_descriptor::default();
        let (mut saw_motor, mut saw_audio, mut saw_v2) = (false, false, false);
        for &d in list {
            let Some(desc) = descriptor(usb, d) else { continue };
            if desc.idVendor != VID_MICROSOFT {
                continue;
            }
            match desc.idProduct {
                PID_NUI_CAMERA | PID_K4W_CAMERA if camera.is_null() => {
                    camera = d;
                    cam_desc = desc;
                }
                PID_NUI_MOTOR => saw_motor = true,
                PID_KV2_CAMERA => saw_v2 = true,
                p if is_audio(p) => saw_audio = true,
                _ => {}
            }
        }
        if camera.is_null() {
            return Err(oe(if saw_motor || saw_audio {
                "Se ve el Kinect pero no su cámara: revisa que el adaptador de corriente esté enchufado."
            } else if saw_v2 {
                "Ese es un Kinect v2 (Xbox One); esta app es para el Kinect de Xbox 360."
            } else {
                "Conecta el Kinect (USB + adaptador de corriente)."
            }));
        }

        let model = if cam_desc.idProduct == PID_K4W_CAMERA {
            Model::K4W
        } else if cam_desc.bcdDevice != 267 {
            Model::Xbox1473
        } else {
            Model::Xbox1414
        };

        let mut k = Kinect {
            usb,
            ctx,
            cam: ptr::null_mut(),
            motor: ptr::null_mut(),
            audio: ptr::null_mut(),
            model,
            motor_state: MotorState::Unavailable,
            cam_tag: 0,
            alt_tag: 0,
            video: None,
            depth: None,
            video_is_yuv: false,
            detached: false,
            dead: Arc::new(AtomicBool::new(false)),
            frames: Arc::new(AtomicU64::new(0)),
            depth_to_mm: None,
        };

        // En los modelos nuevos, encender el LED evita que la cámara se
        // "duerma" en algunos equipos (igual que hace libfreenect).
        if model != Model::Xbox1414 {
            let audio = find_sibling(usb, camera, list, is_audio);
            if !audio.is_null() {
                keep_alive_led(usb, audio);
            }
        }

        let r = (usb.libusb_open)(camera, &mut k.cam);
        if r < 0 || k.cam.is_null() {
            k.cam = ptr::null_mut();
            return Err(if r == LIBUSB_ERROR_ACCESS {
                OpenError {
                    msg: "Sin permiso para usar el Kinect. Pulsa «Configurar sistema».".into(),
                    needs_setup: true,
                }
            } else {
                oe(format!("No se pudo abrir la cámara del Kinect ({})", usb_err(r)))
            });
        }
        if (usb.libusb_kernel_driver_active)(k.cam, 0) == 1 {
            // El módulo gspca_kinect del kernel se queda con la cámara; se desconecta.
            let r = (usb.libusb_detach_kernel_driver)(k.cam, 0);
            if r < 0 {
                return Err(OpenError {
                    msg: format!(
                        "El driver gspca_kinect del kernel está usando el Kinect ({}). Pulsa «Configurar sistema».",
                        usb_err(r)
                    ),
                    needs_setup: true,
                });
            }
            k.detached = true;
        }
        let r = (usb.libusb_claim_interface)(k.cam, 0);
        if r < 0 {
            return Err(oe(if r == LIBUSB_ERROR_BUSY {
                "Otra aplicación está usando el Kinect. Ciérrala e inténtalo de nuevo.".to_string()
            } else {
                format!("No se pudo reclamar la cámara ({})", usb_err(r))
            }));
        }
        if model == Model::K4W && (usb.libusb_set_interface_alt_setting)(k.cam, 0, 1) != 0 {
            return Err(oe("No se pudo activar la interfaz alternativa del Kinect para Windows"));
        }

        // Motor
        if model == Model::Xbox1414 {
            let motor = find_sibling(usb, camera, list, |p| p == PID_NUI_MOTOR);
            if !motor.is_null() {
                let mut h = ptr::null_mut();
                if (usb.libusb_open)(motor, &mut h) == 0 && !h.is_null() {
                    if (usb.libusb_claim_interface)(h, 0) == 0 {
                        k.motor = h;
                        k.motor_state = MotorState::Ready;
                    } else {
                        (usb.libusb_close)(h);
                    }
                }
            }
        } else {
            let audio = find_sibling(usb, camera, list, is_audio);
            if !audio.is_null() {
                k.motor_state = k.open_audio_motor(audio);
            }
        }

        let zero_plane_res = if model == Model::Xbox1414 { 322 } else { 334 };
        k.depth_to_mm = k.fetch_depth_table(zero_plane_res).ok();
        Ok(k)
    }

    /// Modelos 1473/K4W: el motor y el LED se controlan por el chip de audio,
    /// que arranca en modo bootloader y necesita recibir el firmware.
    unsafe fn open_audio_motor(&mut self, audio: *mut libusb_device) -> MotorState {
        let usb = self.usb;
        let Some(desc) = descriptor(usb, audio) else { return MotorState::Unavailable };
        let mut h = ptr::null_mut();
        if (usb.libusb_open)(audio, &mut h) != 0 || h.is_null() {
            return MotorState::Unavailable;
        }
        if (usb.libusb_claim_interface)(h, 0) != 0 {
            (usb.libusb_close)(h);
            return MotorState::Unavailable;
        }
        if num_interfaces(usb, h) >= 2 {
            self.audio = h;
            return MotorState::Ready;
        }
        let fw = find_firmware().and_then(|p| std::fs::read(p).ok()).filter(|d| firmware_is_valid(d));
        let Some(fw) = fw else {
            (usb.libusb_release_interface)(h, 0);
            (usb.libusb_close)(h);
            return MotorState::NeedsFirmware;
        };
        let serial = serial_of(usb, h, desc.iSerialNumber).unwrap_or_default();
        let ok = upload_firmware(usb, h, &fw).is_ok();
        (usb.libusb_close)(h);
        if !ok {
            return MotorState::NeedsFirmware;
        }
        // Esperar a que el chip de audio se vuelva a enumerar con el firmware.
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(1000));
            let mut raw_list: *mut *mut libusb_device = ptr::null_mut();
            let n = (usb.libusb_get_device_list)(self.ctx, &mut raw_list);
            if n < 0 {
                continue;
            }
            let list = std::slice::from_raw_parts(raw_list, n as usize);
            for &d in list {
                let Some(dd) = descriptor(usb, d) else { continue };
                if dd.idVendor != VID_MICROSOFT || !is_audio(dd.idProduct) {
                    continue;
                }
                let mut nh = ptr::null_mut();
                if (usb.libusb_open)(d, &mut nh) != 0 || nh.is_null() {
                    continue;
                }
                let s = serial_of(usb, nh, dd.iSerialNumber).unwrap_or_default();
                if s == serial
                    && (usb.libusb_claim_interface)(nh, 0) == 0
                    && num_interfaces(usb, nh) >= 2
                {
                    self.audio = nh;
                    break;
                }
                (usb.libusb_close)(nh);
            }
            (usb.libusb_free_device_list)(raw_list, 1);
            if !self.audio.is_null() {
                return MotorState::Ready;
            }
        }
        MotorState::NeedsFirmware
    }

    // ─────────────── Comandos de cámara ───────────────

    fn send_cmd(&mut self, cmd: u16, payload: &[u8], reply_max: usize) -> Result<Vec<u8>, String> {
        let usb = self.usb;
        let mut obuf = Vec::with_capacity(8 + payload.len());
        obuf.extend_from_slice(&[0x47, 0x4d]);
        obuf.extend_from_slice(&((payload.len() / 2) as u16).to_le_bytes());
        obuf.extend_from_slice(&cmd.to_le_bytes());
        obuf.extend_from_slice(&self.cam_tag.to_le_bytes());
        obuf.extend_from_slice(payload);
        unsafe {
            let r = (usb.libusb_control_transfer)(self.cam, 0x40, 0, 0, 0, obuf.as_mut_ptr(), obuf.len() as u16, CTRL_TIMEOUT);
            if r < 0 {
                if r == LIBUSB_ERROR_NO_DEVICE {
                    self.dead.store(true, Ordering::SeqCst);
                }
                return Err(format!("envío de comando falló ({})", usb_err(r)));
            }
            // La etiqueta avanza aunque este comando falle: si la respuesta
            // llega tarde, el siguiente la reconoce como vieja y la descarta.
            let tag = self.cam_tag;
            self.cam_tag = self.cam_tag.wrapping_add(1);
            let mut ibuf = [0u8; 0x200];
            let start = Instant::now();
            loop {
                let n = (usb.libusb_control_transfer)(self.cam, 0xc0, 0, 0, 0, ibuf.as_mut_ptr(), 0x200, CTRL_TIMEOUT);
                if n < 0 {
                    if n == LIBUSB_ERROR_NO_DEVICE {
                        self.dead.store(true, Ordering::SeqCst);
                    }
                    return Err(format!("respuesta de comando falló ({})", usb_err(n)));
                }
                let n = n as usize;
                if n != 0 && n != 0x200 {
                    if n < 8 || ibuf[0] != 0x52 || ibuf[1] != 0x42 {
                        return Err("respuesta de comando inválida".into());
                    }
                    if le16(&ibuf, 4) == cmd && le16(&ibuf, 6) == tag {
                        let data = &ibuf[8..n];
                        return Ok(data[..data.len().min(reply_max)].to_vec());
                    }
                }
                if start.elapsed() > Duration::from_secs(2) || self.dead.load(Ordering::SeqCst) {
                    return Err("el Kinect no respondió al comando".into());
                }
                std::thread::sleep(Duration::from_micros(500));
            }
        }
    }

    fn write_register(&mut self, reg: u16, value: u16) -> Result<(), String> {
        let mut p = Vec::with_capacity(4);
        p.extend_from_slice(&reg.to_le_bytes());
        p.extend_from_slice(&value.to_le_bytes());
        self.send_cmd(0x03, &p, 4).map(|_| ())
    }

    fn read_cmos(&mut self, reg: u16) -> Result<u16, String> {
        let mut p = Vec::with_capacity(6);
        for v in [1u16, reg & 0x7fff, 0] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        let r = self.send_cmd(0x95, &p, 6)?;
        if r.len() < 6 {
            return Err("lectura CMOS corta".into());
        }
        Ok(le16(&r, 4))
    }

    fn write_cmos(&mut self, reg: u16, value: u16) -> Result<(), String> {
        let mut p = Vec::with_capacity(6);
        for v in [1u16, reg | 0x8000, value] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        self.send_cmd(0x95, &p, 6).map(|_| ())
    }

    /// Lee la calibración de fábrica y calcula la tabla crudo → milímetros.
    fn fetch_depth_table(&mut self, zero_plane_res: usize) -> Result<Vec<u16>, String> {
        let zp = self.send_cmd(0x04, &[0u8; 10], zero_plane_res)?;
        if zp.len() < 94 + 16 {
            return Err("calibración incompleta".into());
        }
        let f = |i: usize| f32::from_bits(le32(&zp, i)) as f64;
        let emitter_dist = f(94);
        let ref_dist = f(102);
        let ref_pixel = f(106);
        let mut p = Vec::new();
        for v in [0u16, 0, 1, 30, 0] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        let cs = self.send_cmd(0x16, &p, 4)?;
        if cs.len() < 4 {
            return Err("calibración incompleta".into());
        }
        let const_shift = le16(&cs, 2) as f64;
        if !(emitter_dist > 0.0 && ref_dist > 0.0 && ref_pixel > 0.0) {
            return Err("calibración inválida".into());
        }
        Ok(depth_table(const_shift, emitter_dist, ref_dist, ref_pixel))
    }

    // ─────────────── Flujos ───────────────

    pub fn start_stream(&mut self, mode: Mode, input: usize, shared: &Arc<Shared>) -> Result<(), String> {
        self.stop_streams();
        match mode {
            Mode::Depth => self.start_depth(shared),
            Mode::Color | Mode::Ir => self.start_video(mode, input, shared),
        }
    }

    fn start_video(&mut self, mode: Mode, input: usize, shared: &Arc<Shared>) -> Result<(), String> {
        let (mode_reg, res_reg, fps_reg, mode_val, res_val, fps_val, w, h, frame_size, kind);
        if mode == Mode::Color {
            (mode_reg, res_reg, fps_reg) = (0x0c, 0x0d, 0x0e);
            match input {
                1 => {
                    (mode_val, res_val, fps_val, w, h) = (0x05, 0x01, 0x0f, 640, 480);
                    frame_size = 640 * 480 * 2;
                    kind = RawKind::Uyvy;
                }
                2 => {
                    (mode_val, res_val, fps_val, w, h) = (0x00, 0x02, 0x0f, 1280, 1024);
                    frame_size = 1280 * 1024;
                    kind = RawKind::Bayer;
                }
                _ => {
                    (mode_val, res_val, fps_val, w, h) = (0x00, 0x01, 0x1e, 640, 480);
                    frame_size = 640 * 480;
                    kind = RawKind::Bayer;
                }
            }
        } else {
            (mode_reg, res_reg, fps_reg) = (0x19, 0x1a, 0x1b);
            kind = RawKind::Ir10Packed;
            if input == 1 {
                // Truco del firmware: hay que arrancar y parar la profundidad
                // antes de que entregue IR a 1280×1024.
                self.write_register(0x13, 0x01)?;
                self.write_register(0x14, 0x1e)?;
                self.write_register(0x06, 0x02)?;
                self.write_register(0x06, 0x00)?;
                (mode_val, res_val, fps_val, w, h) = (0x00, 0x02, 0x0f, 1280, 1024);
            } else {
                (mode_val, res_val, fps_val, w, h) = (0x00, 0x01, 0x1e, 640, 488);
            }
            frame_size = w * h * 10 / 8;
        }
        let parser = Packetizer::new(0x80, VIDEO_PKT_DATA, frame_size);
        let s = unsafe {
            IsoStream::start(self.usb, self.cam, 0x81, parser, kind, w, h, shared.clone(), self.dead.clone(), self.frames.clone())?
        };
        self.video = Some(s);
        self.video_is_yuv = kind == RawKind::Uyvy;
        self.write_register(mode_reg, mode_val)?;
        self.write_register(res_reg, res_val)?;
        self.write_register(fps_reg, fps_val)?;
        if mode == Mode::Color {
            self.write_register(0x05, 0x01)?;
            self.write_register(0x47, 0x00)?; // sin espejo por hardware
        } else {
            self.write_register(0x105, 0x00)?; // sin ciclo automático del proyector
            self.write_register(0x05, 0x03)?;
            self.write_register(0x48, 0x00)?;
        }
        Ok(())
    }

    fn start_depth(&mut self, shared: &Arc<Shared>) -> Result<(), String> {
        let parser = Packetizer::new(0x70, DEPTH_PKT_DATA, 640 * 480 * 11 / 8);
        let s = unsafe {
            IsoStream::start(self.usb, self.cam, 0x82, parser, RawKind::Depth11Packed, 640, 480, shared.clone(), self.dead.clone(), self.frames.clone())?
        };
        self.depth = Some(s);
        self.write_register(0x105, 0x00)?;
        self.write_register(0x06, 0x00)?;
        self.write_register(0x12, 0x03)?; // 11 bits
        self.write_register(0x13, 0x01)?; // 640×480
        self.write_register(0x14, 0x1e)?; // 30 fps
        self.write_register(0x06, 0x02)?; // arrancar
        self.write_register(0x17, 0x00)?;
        Ok(())
    }

    pub fn stop_streams(&mut self) {
        let alive = !self.dead.load(Ordering::SeqCst);
        if let Some(s) = self.video.take() {
            if alive {
                let _ = self.write_register(0x05, 0x00);
            }
            unsafe { IsoStream::stop(s, self.ctx) };
        }
        if let Some(s) = self.depth.take() {
            if alive {
                let _ = self.write_register(0x06, 0x00);
            }
            unsafe { IsoStream::stop(s, self.ctx) };
        }
    }

    fn apply_color_flags(&mut self, f: &ColorFlags) -> Result<(), String> {
        let mut v = self.read_cmos(0x0106)?;
        for (bit, on) in [(1u16 << 14, f.ae), (1 << 7, f.flicker), (1 << 1, f.awb), (1 << 4, f.raw)] {
            if on {
                v |= bit;
            } else {
                v &= !bit;
            }
        }
        self.write_cmos(0x0106, v)?;
        if !f.ae {
            let k = if self.video_is_yuv { 63.25 } else { 54.21 };
            let shutter = ((f.exposure_ms as f64 * 1000.0) / k).clamp(1.0, 65000.0) as u16;
            self.write_cmos(0x0009, shutter)?;
        }
        Ok(())
    }

    // ─────────────── Motor y LED ───────────────

    fn alt_command(&mut self, cmd: u32, arg1: u32, arg2: Option<i32>) -> Result<Vec<u8>, String> {
        let usb = self.usb;
        if self.audio.is_null() {
            return Err("motor no disponible".into());
        }
        let mut buf = Vec::with_capacity(20);
        buf.extend_from_slice(&ALT_MAGIC.to_le_bytes());
        buf.extend_from_slice(&self.alt_tag.to_le_bytes());
        buf.extend_from_slice(&arg1.to_le_bytes());
        buf.extend_from_slice(&cmd.to_le_bytes());
        if let Some(a) = arg2 {
            buf.extend_from_slice(&a.to_le_bytes());
        }
        self.alt_tag = self.alt_tag.wrapping_add(1);
        unsafe { alt_transfer(usb, self.audio, &mut buf, arg1 > 0) }
    }

    pub fn set_tilt(&mut self, deg: i32) -> Result<(), String> {
        let deg = deg.clamp(-27, 27);
        match self.motor_state {
            MotorState::Ready if !self.motor.is_null() => unsafe {
                let v = (deg * 2) as i16 as u16;
                let r = (self.usb.libusb_control_transfer)(self.motor, 0x40, 0x31, v, 0, ptr::null_mut(), 0, CTRL_TIMEOUT);
                if r < 0 {
                    Err(usb_err(r))
                } else {
                    Ok(())
                }
            },
            MotorState::Ready => self.alt_command(0x803b, 0, Some(deg)).map(|_| ()),
            _ => Err("motor no disponible".into()),
        }
    }

    pub fn set_led(&mut self, led: u8) -> Result<(), String> {
        match self.motor_state {
            MotorState::Ready if !self.motor.is_null() => unsafe {
                let r = (self.usb.libusb_control_transfer)(self.motor, 0x40, 0x06, led as u16, 0, ptr::null_mut(), 0, CTRL_TIMEOUT);
                if r < 0 {
                    Err(usb_err(r))
                } else {
                    Ok(())
                }
            },
            MotorState::Ready => {
                let alt = alt_led(led);
                self.alt_command(0x10, 0, Some(alt)).map(|_| ())
            }
            _ => Err("LED no disponible".into()),
        }
    }

    /// Devuelve (ángulo en grados si se conoce, en movimiento).
    pub fn read_tilt(&mut self) -> Option<(Option<f32>, bool)> {
        if self.motor_state != MotorState::Ready {
            return None;
        }
        if !self.motor.is_null() {
            let mut buf = [0u8; 10];
            let r = unsafe { (self.usb.libusb_control_transfer)(self.motor, 0xC0, 0x32, 0, 0, buf.as_mut_ptr(), 10, 300) };
            if r != 10 {
                if r == LIBUSB_ERROR_NO_DEVICE {
                    self.dead.store(true, Ordering::SeqCst);
                }
                return None;
            }
            let raw = buf[8] as i8;
            let angle = if raw == -128 { None } else { Some(raw as f32 / 2.0) };
            Some((angle, buf[9] == 4))
        } else {
            let r = self.alt_command(0x8032, 0x68, None).ok()?;
            if r.len() < 32 {
                return None;
            }
            let tilt = le32(&r, 28) as i8;
            Some((Some(tilt as f32), false))
        }
    }
}

impl Drop for Kinect {
    fn drop(&mut self) {
        self.stop_streams();
        let usb = self.usb;
        unsafe {
            if !self.cam.is_null() {
                (usb.libusb_release_interface)(self.cam, 0);
                if self.detached {
                    (usb.libusb_attach_kernel_driver)(self.cam, 0);
                }
                (usb.libusb_close)(self.cam);
            }
            if !self.motor.is_null() {
                (usb.libusb_release_interface)(self.motor, 0);
                (usb.libusb_close)(self.motor);
            }
            if !self.audio.is_null() {
                (usb.libusb_release_interface)(self.audio, 0);
                (usb.libusb_close)(self.audio);
            }
        }
    }
}

fn alt_led(led: u8) -> i32 {
    match led {
        0 => 1, // apagado
        1 | 3 => 3, // verde (no hay amarillo en estos modelos)
        2 => 4, // rojo
        4 => 2, // parpadeo verde
        _ => 3,
    }
}

/// Envía un comando por el chip de audio y lee la respuesta de estado.
unsafe fn alt_transfer(usb: &Usb, h: *mut libusb_device_handle, cmd: &mut [u8], expects_data: bool) -> Result<Vec<u8>, String> {
    let mut tr = 0;
    let r = (usb.libusb_bulk_transfer)(h, 0x01, cmd.as_mut_ptr(), cmd.len() as c_int, &mut tr, 250);
    if r != 0 {
        return Err(usb_err(r));
    }
    let mut data = Vec::new();
    if expects_data {
        let mut buf = [0u8; 256];
        let r = (usb.libusb_bulk_transfer)(h, 0x81, buf.as_mut_ptr(), 256, &mut tr, 250);
        if r != 0 {
            return Err(usb_err(r));
        }
        data = buf[..tr as usize].to_vec();
    }
    let mut rep = [0u8; 512];
    let r = (usb.libusb_bulk_transfer)(h, 0x81, rep.as_mut_ptr(), 512, &mut tr, 250);
    if r != 0 {
        return Err(usb_err(r));
    }
    if tr != 12 || le32(&rep, 0) != REPLY_MAGIC {
        return Err("respuesta del motor inválida".into());
    }
    Ok(data)
}

unsafe fn keep_alive_led(usb: &Usb, audio: *mut libusb_device) {
    let mut h = ptr::null_mut();
    if (usb.libusb_open)(audio, &mut h) != 0 || h.is_null() {
        return;
    }
    // Por si la sesión anterior no cerró bien el dispositivo.
    (usb.libusb_reset_device)(h);
    (usb.libusb_close)(h);
    let mut h = ptr::null_mut();
    if (usb.libusb_open)(audio, &mut h) != 0 || h.is_null() {
        return;
    }
    if (usb.libusb_claim_interface)(h, 0) == 0 {
        let mut cmd = Vec::with_capacity(20);
        for v in [ALT_MAGIC, 0, 0, 0x10, 3] {
            cmd.extend_from_slice(&v.to_le_bytes());
        }
        let _ = alt_transfer(usb, h, &mut cmd, false);
        (usb.libusb_release_interface)(h, 0);
    }
    (usb.libusb_close)(h);
}

/// Carga el firmware audios.bin en el chip de audio (modo bootloader).
unsafe fn upload_firmware(usb: &Usb, h: *mut libusb_device_handle, fw: &[u8]) -> Result<(), String> {
    let base_addr = le32(fw, 12);
    let size = le32(fw, 16) as usize;
    let entry = le32(fw, 20);
    let mut tag: u32 = 0;
    let send_bl = |tag: u32, bytes: u32, cmd: u32, addr: u32| -> Result<(), String> {
        let mut b = Vec::with_capacity(24);
        for v in [ALT_MAGIC, tag, bytes, cmd, addr, 0] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        let mut tr = 0;
        let r = (usb.libusb_bulk_transfer)(h, 1, b.as_mut_ptr(), 24, &mut tr, 1000);
        if r != 0 || tr != 24 {
            return Err(format!("firmware: envío falló ({})", usb_err(r)));
        }
        Ok(())
    };
    let get_reply = || -> Result<(), String> {
        let mut rep = [0u8; 512];
        let mut tr = 0;
        let r = (usb.libusb_bulk_transfer)(h, 0x81, rep.as_mut_ptr(), 512, &mut tr, 1000);
        if r != 0 || tr != 12 || le32(&rep, 0) != REPLY_MAGIC {
            return Err("firmware: respuesta inválida".into());
        }
        Ok(())
    };
    let mut addr = base_addr;
    let mut sent = 0usize;
    while sent < size && sent < fw.len() {
        let chunk = (size - sent).min(0x4000).min(fw.len() - sent);
        send_bl(tag, chunk as u32, 0x03, addr)?;
        let mut off = 0;
        while off < chunk {
            let n = (chunk - off).min(512);
            let mut page = fw[sent + off..sent + off + n].to_vec();
            let mut tr = 0;
            let r = (usb.libusb_bulk_transfer)(h, 1, page.as_mut_ptr(), n as c_int, &mut tr, 1000);
            if r != 0 || tr as usize != n {
                return Err(format!("firmware: envío de datos falló ({})", usb_err(r)));
            }
            off += n;
        }
        get_reply()?;
        sent += chunk;
        addr = addr.wrapping_add(chunk as u32);
        tag = tag.wrapping_add(1);
    }
    if sent != size {
        return Err("firmware: archivo incompleto".into());
    }
    send_bl(tag, 0, 0x04, entry)?;
    let _ = get_reply();
    Ok(())
}

/// Tabla valor crudo (11 bits) → milímetros. Port de `freenect_raw_to_mm`.
pub fn depth_table(const_shift: f64, emitter_dist: f64, ref_dist: f64, ref_pixel: f64) -> Vec<u16> {
    let mut t = vec![0u16; 2048];
    for (raw, out) in t.iter_mut().enumerate().take(2047) {
        let fixed_ref_x = ((raw as f64 - 4.0 * const_shift) / 4.0) - 0.375;
        let metric = fixed_ref_x * ref_pixel;
        let mm = 10.0 * ((metric * ref_dist / (emitter_dist - metric)) + ref_dist);
        *out = if mm.is_finite() && mm > 0.0 { mm.min(10000.0) as u16 } else { 0 };
    }
    t
}

/// Aproximación genérica si no se pudo leer la calibración del dispositivo.
pub fn fallback_depth_table() -> Vec<u16> {
    let mut t = vec![0u16; 2048];
    for (raw, out) in t.iter_mut().enumerate().take(1084) {
        let d = raw as f64 * -0.003_071_101_6 + 3.330_949_516_1;
        if d > 0.0 {
            *out = (1000.0 / d).min(10000.0) as u16;
        }
    }
    t
}

// ───────────────────────────── Hilo USB ─────────────────────────────

pub fn run(shared: Arc<Shared>, rx: Receiver<Cmd>) {
    let usb = match usb() {
        Ok(u) => u,
        Err(e) => {
            shared.update_status(|s| {
                s.message = format!("No se pudo cargar libusb: {e}. Instala el paquete «libusb».");
            });
            while !shared.quitting() {
                let _ = rx.recv_timeout(Duration::from_millis(500));
            }
            return;
        }
    };
    let mut ctx: *mut libusb_context = ptr::null_mut();
    let r = unsafe { (usb.libusb_init)(&mut ctx) };
    if r < 0 {
        shared.update_status(|s| s.message = format!("No se pudo iniciar libusb ({})", usb_err(r)));
        return;
    }

    while !shared.quitting() {
        match Kinect::open(usb, ctx) {
            Ok(k) => session(k, &shared, &rx),
            Err(e) => {
                shared.update_status(|s| {
                    s.connected = false;
                    s.model.clear();
                    s.message = e.msg.clone();
                    s.needs_setup = e.needs_setup;
                    s.motor = MotorState::Unknown;
                    s.tilt_deg = None;
                    s.in_fps = 0.0;
                });
                // Esperar antes de reintentar (o hasta que pidan reconectar).
                let until = Instant::now() + Duration::from_millis(1500);
                while Instant::now() < until && !shared.quitting() {
                    match rx.recv_timeout(Duration::from_millis(100)) {
                        Ok(Cmd::Reconnect) => break,
                        Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            }
        }
    }
    unsafe { (usb.libusb_exit)(ctx) };
}

/// Tiempo sin fotogramas tras el que se reinicia el flujo.
const SILENT_LIMIT: Duration = Duration::from_secs(3);

fn session(mut k: Kinect, shared: &Arc<Shared>, rx: &Receiver<Cmd>) {
    let usb = k.usb;
    let ctx = k.ctx;
    shared.set_depth_table(k.depth_to_mm.take().unwrap_or_else(fallback_depth_table));
    shared.update_status(|s| {
        s.connected = true;
        s.model = k.model.name().to_string();
        s.message = "Kinect conectado".into();
        s.needs_setup = false;
        s.motor = k.motor_state;
    });

    let led = shared.settings().led;
    let _ = k.set_led(LED_VALUES[led.min(LED_VALUES.len() - 1)]);

    let mut last_gen = 0;
    let mut applied_stream: Option<(Mode, usize)> = None;
    let mut applied_flags: Option<ColorFlags> = None;
    let mut applied_projector: Option<i32> = None;
    let mut last_tilt = Instant::now() - Duration::from_secs(1);
    let mut last_fps = Instant::now();
    let mut last_frames = 0u64;
    let mut stream_error = String::new();
    let mut retry_stream: Option<Instant> = None;
    // Vigilancia: cuándo llegó el último fotograma y cuántos iban.
    let mut alive = (Instant::now(), 0u64);
    let mut tilt_synced = false;

    loop {
        if shared.quitting() || k.dead.load(Ordering::SeqCst) {
            break;
        }
        let mut tv = Timeval { tv_sec: 0, tv_usec: 20_000 };
        unsafe { (usb.libusb_handle_events_timeout)(ctx, &mut tv) };

        while let Ok(c) = rx.try_recv() {
            match c {
                Cmd::Tilt(d) => {
                    tilt_synced = true;
                    if let Err(e) = k.set_tilt(d) {
                        shared.update_status(|s| s.message = format!("No se pudo mover el motor: {e}"));
                    }
                    last_tilt = Instant::now() - Duration::from_millis(200);
                }
                Cmd::Led(v) => {
                    let _ = k.set_led(v);
                }
                Cmd::Reconnect => {
                    drop(k);
                    shared.update_status(|s| s.connected = false);
                    return;
                }
            }
        }

        // Si el flujo falló o el sensor se quedó mudo (pasa al suspender la PC o
        // con el USB saturado), reiniciarlo en vez de quedarse sin imagen.
        let now = Instant::now();
        let count = k.frames.load(Ordering::Relaxed);
        if count != alive.1 {
            alive = (now, count);
        }
        let silent = stream_error.is_empty() && now.duration_since(alive.0) > SILENT_LIMIT;
        let restart = silent || retry_stream.is_some_and(|t| now >= t);
        if restart {
            applied_stream = None;
        }

        let gen = shared.settings_gen.load(Ordering::SeqCst);
        if gen != last_gen || restart {
            last_gen = gen;
            let s: Settings = shared.settings();
            let input = match s.mode {
                Mode::Color => s.color_input,
                Mode::Ir => s.ir_input,
                Mode::Depth => 0,
            };
            if applied_stream != Some((s.mode, input)) {
                applied_stream = Some((s.mode, input));
                applied_flags = None;
                applied_projector = None;
                retry_stream = None;
                match k.start_stream(s.mode, input, shared) {
                    Ok(()) => stream_error.clear(),
                    Err(e) => {
                        stream_error = format!("No se pudo iniciar la imagen: {e}. Reintentando…");
                        k.stop_streams();
                        retry_stream = Some(Instant::now() + Duration::from_secs(2));
                    }
                }
                alive.0 = Instant::now();
                let msg = if !stream_error.is_empty() {
                    stream_error.clone()
                } else if silent {
                    "El sensor dejó de enviar imagen; se reinició el flujo.".to_string()
                } else {
                    "Kinect conectado".to_string()
                };
                shared.update_status(|st| st.message = msg);
            }
            if stream_error.is_empty() {
                if s.mode == Mode::Color {
                    let f = ColorFlags {
                        awb: s.auto_white_balance,
                        ae: s.auto_exposure,
                        flicker: s.anti_flicker,
                        raw: s.raw_color,
                        exposure_ms: s.exposure_ms,
                    };
                    if applied_flags != Some(f) && k.apply_color_flags(&f).is_ok() {
                        applied_flags = Some(f);
                    }
                } else if applied_projector != Some(s.ir_projector) {
                    let _ = k.write_register(0x15, s.ir_projector.clamp(1, 50) as u16);
                    applied_projector = Some(s.ir_projector);
                }
            }
        }

        if last_tilt.elapsed() >= Duration::from_millis(300) {
            last_tilt = Instant::now();
            if let Some((angle, moving)) = k.read_tilt() {
                shared.update_status(|s| {
                    s.tilt_deg = angle;
                    s.tilt_moving = moving;
                });
                // Partir del ángulo real: si no, el primer toque a «subir» o
                // «bajar» saltaba al ángulo guardado de la última vez.
                if let (false, Some(a)) = (tilt_synced || moving, angle) {
                    tilt_synced = true;
                    shared.update_settings(|s| s.tilt = (a.round() as i32).clamp(-27, 27));
                }
            }
        }
        if last_fps.elapsed() >= Duration::from_secs(1) {
            let f = k.frames.load(Ordering::Relaxed);
            let fps = ((f - last_frames) as f32 / last_fps.elapsed().as_secs_f32()).round();
            last_frames = f;
            last_fps = Instant::now();
            shared.update_status(|s| s.in_fps = fps);
        }
    }
    let was_dead = k.dead.load(Ordering::SeqCst);
    if !was_dead {
        k.stop_streams();
        let _ = k.set_led(4); // parpadeo verde = en reposo, como sin app
    }
    drop(k);
    shared.update_status(|s| {
        s.connected = false;
        s.in_fps = 0.0;
        if was_dead {
            s.message = "Se desconectó el Kinect".into();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkt(flag: u8, seq: u8, data: &[u8]) -> Vec<u8> {
        let mut p = vec![b'R', b'B', 0, flag, 0, seq, 0, 0, 0, 0, 0, 0];
        p.extend_from_slice(data);
        p
    }

    #[test]
    fn reassembles_frame() {
        // fotograma de 10 bytes en paquetes de 4 → 3 paquetes (4,4,2)
        let mut p = Packetizer::new(0x80, 4, 10);
        assert!(!p.process(&pkt(0x82, 0, &[9, 9, 9, 9]))); // sin sincronizar
        assert!(!p.process(&pkt(0x81, 1, &[1, 2, 3, 4])));
        assert!(!p.process(&pkt(0x82, 2, &[5, 6, 7, 8])));
        assert!(p.process(&pkt(0x85, 3, &[9, 10])));
        assert_eq!(p.raw, vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
        // segundo fotograma
        assert!(!p.process(&pkt(0x81, 4, &[11, 12, 13, 14])));
        assert!(!p.process(&pkt(0x82, 5, &[15, 16, 17, 18])));
        assert!(p.process(&pkt(0x85, 6, &[19, 20])));
        assert_eq!(p.raw[0], 11);
        assert_eq!(p.raw[9], 20);
    }

    #[test]
    fn resyncs_after_bad_flag_and_wraps_seq() {
        let mut p = Packetizer::new(0x70, 4, 8);
        assert!(!p.process(&pkt(0x71, 254, &[1, 1, 1, 1])));
        assert!(p.process(&pkt(0x75, 255, &[2, 2, 2, 2])));
        assert!(!p.process(&pkt(0x71, 0, &[3, 3, 3, 3])));
        assert!(p.process(&pkt(0x75, 1, &[4, 4, 4, 4])));
        assert_eq!(p.raw, vec![3, 3, 3, 3, 4, 4, 4, 4]);
        // bandera inesperada → pierde sincronía
        assert!(!p.process(&pkt(0x75, 2, &[0; 4])));
        assert!(!p.process(&pkt(0x75, 3, &[0; 4])));
        assert!(!p.process(&pkt(0x71, 4, &[5; 4])));
        assert!(p.process(&pkt(0x75, 5, &[6; 4])));
        assert_eq!(p.raw, vec![5, 5, 5, 5, 6, 6, 6, 6]);
    }

    #[test]
    fn lost_packet_inside_frame() {
        let mut p = Packetizer::new(0x80, 2, 8); // 4 paquetes
        assert!(!p.process(&pkt(0x81, 10, &[1, 1])));
        // se pierde el seq 11
        assert!(!p.process(&pkt(0x82, 12, &[3, 3])));
        assert!(p.process(&pkt(0x85, 13, &[4, 4])));
        assert_eq!(&p.raw[4..8], &[3, 3, 4, 4]);
        assert_eq!(p.lost, 1);
    }

    #[test]
    fn depth_table_is_monotonic() {
        // Valores típicos de calibración de un Kinect 1414.
        let t = depth_table(200.0, 7.5, 120.0, 0.104);
        let near = t[500];
        let far = t[1000];
        assert!(near > 300 && near < 1000, "near {near}");
        assert!(far > near && far < 10000, "far {far}");
        assert_eq!(t[2047], 0);
        let fb = fallback_depth_table();
        assert!(fb[600] > 500 && fb[600] < 1000);
    }
}
