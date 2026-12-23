//! Salida a una cámara virtual v4l2loopback: cualquier app que use webcams
//! (navegadores, Discord, OBS, Zoom…) verá la imagen del Kinect.

use crate::ffi::ioctl;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;

const VIDIOC_QUERYCAP: u64 = 0x8068_5600;
const VIDIOC_S_FMT: u64 = 0xC0D0_5605;
const VIDIOC_S_PARM: u64 = 0xC0CC_5616;
const V4L2_BUF_TYPE_VIDEO_OUTPUT: u32 = 2;
const V4L2_FIELD_NONE: u32 = 1;
const V4L2_CAP_VIDEO_OUTPUT: u32 = 0x0000_0002;
const V4L2_CAP_DEVICE_CAPS: u32 = 0x8000_0000;
const V4L2_COLORSPACE_SMPTE170M: u32 = 1;
const V4L2_COLORSPACE_SRGB: u32 = 8;

const fn fourcc(a: u8, b: u8, c: u8, d: u8) -> u32 {
    a as u32 | (b as u32) << 8 | (c as u32) << 16 | (d as u32) << 24
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PixFmt {
    Yuyv,
    I420,
    Rgb24,
}

impl PixFmt {
    pub fn from_index(i: usize) -> PixFmt {
        match i {
            1 => PixFmt::I420,
            2 => PixFmt::Rgb24,
            _ => PixFmt::Yuyv,
        }
    }
    pub fn frame_size(self, w: usize, h: usize) -> usize {
        match self {
            PixFmt::Yuyv => w * h * 2,
            PixFmt::I420 => w * h * 3 / 2,
            PixFmt::Rgb24 => w * h * 3,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            PixFmt::Yuyv => "YUYV",
            PixFmt::I420 => "I420",
            PixFmt::Rgb24 => "RGB24",
        }
    }
    fn fourcc(self) -> u32 {
        match self {
            PixFmt::Yuyv => fourcc(b'Y', b'U', b'Y', b'V'),
            PixFmt::I420 => fourcc(b'Y', b'U', b'1', b'2'),
            PixFmt::Rgb24 => fourcc(b'R', b'G', b'B', b'3'),
        }
    }
}

#[repr(C)]
#[derive(Default)]
struct PixFormat {
    width: u32,
    height: u32,
    pixelformat: u32,
    field: u32,
    bytesperline: u32,
    sizeimage: u32,
    colorspace: u32,
    priv_: u32,
    flags: u32,
    ycbcr_enc: u32,
    quantization: u32,
    xfer_func: u32,
}

#[repr(C, align(8))]
struct Format {
    type_: u32,
    _pad: u32,
    pix: PixFormat,
    _rest: [u8; 200 - 48],
}

#[repr(C)]
struct StreamParm {
    type_: u32,
    capability: u32,
    outputmode: u32,
    numerator: u32,
    denominator: u32,
    extendedmode: u32,
    writebuffers: u32,
    _rest: [u8; 200 - 24],
}

#[repr(C)]
struct Capability {
    driver: [u8; 16],
    card: [u8; 32],
    bus_info: [u8; 32],
    version: u32,
    capabilities: u32,
    device_caps: u32,
    reserved: [u32; 3],
}

const _: () = assert!(std::mem::size_of::<Format>() == 208);
const _: () = assert!(std::mem::size_of::<StreamParm>() == 204);
const _: () = assert!(std::mem::size_of::<Capability>() == 104);

#[derive(Clone, Debug, PartialEq)]
pub struct LoopDev {
    pub path: String,
    pub name: String,
}

/// Cámaras virtuales presentes. Recuerda las ya comprobadas para no volver a
/// abrir en cada repaso dispositivos que otras apps pueden estar usando.
#[derive(Default)]
pub struct DeviceList {
    seen: Vec<(LoopDev, bool)>,
}

impl DeviceList {
    /// Dispositivos video4linux virtuales que aceptan salida.
    pub fn refresh(&mut self) -> Vec<LoopDev> {
        let mut found = Vec::new();
        for e in std::fs::read_dir("/sys/class/video4linux").into_iter().flatten().flatten() {
            let fname = e.file_name().to_string_lossy().into_owned();
            let real = std::fs::canonicalize(e.path()).unwrap_or_default();
            if !fname.starts_with("video") || !real.to_string_lossy().contains("/virtual/") {
                continue;
            }
            let name = std::fs::read_to_string(e.path().join("name")).unwrap_or_default().trim().to_string();
            let dev = LoopDev { path: format!("/dev/{fname}"), name };
            let known = self.seen.iter().find(|(d, _)| *d == dev).map(|(_, ok)| *ok);
            let ok = known.unwrap_or_else(|| is_output_device(&dev.path));
            found.push((dev, ok));
        }
        found.sort_by_key(|(d, _)| d.path.trim_start_matches("/dev/video").parse::<u32>().unwrap_or(u32::MAX));
        self.seen = found;
        self.seen.iter().filter(|(_, ok)| *ok).map(|(d, _)| d.clone()).collect()
    }
}

/// ¿Hay otro programa con este dispositivo abierto? (los de otros usuarios no se ven)
pub fn used_by_others(path: &str) -> bool {
    let me = std::process::id().to_string();
    let dirs = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    dirs.filter(|e| {
        let n = e.file_name();
        let n = n.to_string_lossy();
        n.starts_with(|c: char| c.is_ascii_digit()) && n != me
    })
    .flat_map(|e| std::fs::read_dir(e.path().join("fd")).into_iter().flatten().flatten())
    .any(|fd| std::fs::read_link(fd.path()).is_ok_and(|t| t.as_os_str() == path))
}

fn is_output_device(path: &str) -> bool {
    let Ok(f) = OpenOptions::new().read(true).write(true).open(path) else {
        // Sin permiso o en uso: se lista igualmente para poder informar del error.
        return true;
    };
    let mut cap: Capability = unsafe { std::mem::zeroed() };
    let r = unsafe { ioctl(f.as_raw_fd(), VIDIOC_QUERYCAP as _, &mut cap as *mut Capability) };
    if r < 0 {
        return true;
    }
    let caps = if cap.capabilities & V4L2_CAP_DEVICE_CAPS != 0 { cap.device_caps } else { cap.capabilities };
    // Con exclusive_caps=1 el dispositivo anuncia salida mientras nadie escribe en él.
    caps & V4L2_CAP_VIDEO_OUTPUT != 0 || String::from_utf8_lossy(&cap.driver).starts_with("v4l2 loopback")
}

pub struct Output {
    file: File,
    pub path: String,
    pub w: usize,
    pub h: usize,
    pub fmt: PixFmt,
    pub fps: u32,
}

impl Output {
    pub fn open(path: &str, w: usize, h: usize, fmt: PixFmt, fps: u32) -> Result<Output, String> {
        let file = OpenOptions::new().read(true).write(true).open(path).map_err(|e| match e.raw_os_error() {
            Some(13) => format!("Sin permiso para escribir en {path}"),
            Some(2) => format!("{path} ya no existe"),
            _ => format!("No se pudo abrir {path}: {e}"),
        })?;
        let mut f: Format = unsafe { std::mem::zeroed() };
        f.type_ = V4L2_BUF_TYPE_VIDEO_OUTPUT;
        f.pix.width = w as u32;
        f.pix.height = h as u32;
        f.pix.pixelformat = fmt.fourcc();
        f.pix.field = V4L2_FIELD_NONE;
        f.pix.bytesperline = match fmt {
            PixFmt::Yuyv => w * 2,
            PixFmt::I420 => w,
            PixFmt::Rgb24 => w * 3,
        } as u32;
        f.pix.sizeimage = fmt.frame_size(w, h) as u32;
        f.pix.colorspace = if fmt == PixFmt::Rgb24 { V4L2_COLORSPACE_SRGB } else { V4L2_COLORSPACE_SMPTE170M };
        let r = unsafe { ioctl(file.as_raw_fd(), VIDIOC_S_FMT as _, &mut f as *mut Format) };
        if r < 0 {
            let e = std::io::Error::last_os_error();
            return Err(if e.raw_os_error() == Some(16) {
                "La cámara virtual está en uso con otro formato: cierra las apps que la usan para cambiar resolución o formato.".into()
            } else {
                format!("La cámara virtual rechazó el formato {w}×{h} {} ({e})", fmt.name())
            });
        }
        if f.pix.width as usize != w || f.pix.height as usize != h || f.pix.pixelformat != fmt.fourcc() {
            return Err(format!(
                "La cámara virtual no acepta {w}×{h} {} (propone {}×{}). Prueba otra resolución.",
                fmt.name(),
                f.pix.width,
                f.pix.height
            ));
        }
        let mut out = Output { file, path: path.to_string(), w, h, fmt, fps: 0 };
        out.set_fps(fps);
        Ok(out)
    }

    /// Cambia los fps anunciados sin cerrar el dispositivo.
    pub fn set_fps(&mut self, fps: u32) {
        let mut p: StreamParm = unsafe { std::mem::zeroed() };
        p.type_ = V4L2_BUF_TYPE_VIDEO_OUTPUT;
        p.numerator = 1;
        p.denominator = fps;
        unsafe { ioctl(self.file.as_raw_fd(), VIDIOC_S_PARM as _, &mut p as *mut StreamParm) };
        self.fps = fps;
    }

    /// Cada `write` es un fotograma. No sirve `write_all`: ante una escritura
    /// parcial mandaría el resto como si fuera otro fotograma.
    pub fn write(&mut self, data: &[u8]) -> Result<(), String> {
        match self.file.write(data) {
            Ok(n) if n == data.len() => Ok(()),
            Ok(n) => Err(format!("La cámara virtual solo aceptó {n} de {} bytes", data.len())),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::Interrupted | std::io::ErrorKind::WouldBlock) => Ok(()),
            Err(e) => Err(format!("Error al escribir en la cámara virtual: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_other_users() {
        let f = std::env::temp_dir().join(format!("kc-uso-{}", std::process::id()));
        let own = File::create(&f).unwrap();
        let path = f.to_str().unwrap();
        assert!(!used_by_others(path), "nuestro propio descriptor no cuenta");
        let mut child = std::process::Command::new("sleep").arg("5").stdin(File::open(&f).unwrap()).spawn().unwrap();
        assert!(used_by_others(path));
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!used_by_others(path));
        drop(own);
        let _ = std::fs::remove_file(f);
    }
}
