//! Ajustes del usuario, perfiles de color y persistencia en
//! ~/.config/kinectcam/ajustes.conf (formato clave=valor).

use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Color,
    Ir,
    Depth,
}

impl Mode {
    pub fn index(self) -> usize {
        match self {
            Mode::Color => 0,
            Mode::Ir => 1,
            Mode::Depth => 2,
        }
    }
    pub fn from_index(i: usize) -> Mode {
        match i {
            1 => Mode::Ir,
            2 => Mode::Depth,
            _ => Mode::Color,
        }
    }
}

/// Modos de entrada que el hardware del Kinect 360 realmente ofrece.
pub struct InputMode {
    pub label: &'static str,
    pub w: usize,
    pub h: usize,
    pub fps: u32,
}

pub const COLOR_INPUTS: [InputMode; 3] = [
    InputMode { label: "640×480 · 30 fps (Bayer)", w: 640, h: 480, fps: 30 },
    InputMode { label: "640×480 · 15 fps (YUV, mejor color)", w: 640, h: 480, fps: 15 },
    InputMode { label: "1280×1024 · ~10 fps (Bayer)", w: 1280, h: 1024, fps: 10 },
];
pub const IR_INPUTS: [InputMode; 2] = [
    InputMode { label: "640×488 · 30 fps", w: 640, h: 488, fps: 30 },
    InputMode { label: "1280×1024 · ~10 fps", w: 1280, h: 1024, fps: 10 },
];
pub const DEPTH_INPUTS: [InputMode; 1] = [InputMode { label: "640×480 · 30 fps", w: 640, h: 480, fps: 30 }];

pub fn inputs_for(mode: Mode) -> &'static [InputMode] {
    match mode {
        Mode::Color => &COLOR_INPUTS,
        Mode::Ir => &IR_INPUTS,
        Mode::Depth => &DEPTH_INPUTS,
    }
}

/// Resoluciones de salida de la cámara virtual. (0,0) = igual que la entrada.
pub const OUT_RES: [(usize, usize, &str); 9] = [
    (0, 0, "Igual que la entrada"),
    (1920, 1080, "1920×1080 (16:9)"),
    (1280, 720, "1280×720 (16:9)"),
    (960, 540, "960×540 (16:9)"),
    (640, 360, "640×360 (16:9)"),
    (1024, 768, "1024×768 (4:3)"),
    (800, 600, "800×600 (4:3)"),
    (640, 480, "640×480 (4:3)"),
    (320, 240, "320×240 (4:3)"),
];
pub const OUT_FPS: [u32; 7] = [30, 25, 24, 20, 15, 10, 5];
pub const FIT_MODES: [&str; 3] = ["Recortar", "Barras", "Estirar"];
pub const OUT_FORMATS: [&str; 3] = ["YUYV 4:2:2", "I420 (YUV 4:2:0)", "RGB24 (azul en algunas apps)"];
pub const LED_OPTIONS: [&str; 6] = ["Verde", "Apagado", "Rojo", "Amarillo", "Parpadeo verde", "Parpadeo rojo/amarillo"];
/// Valor de LED que entiende el Kinect para cada opción de LED_OPTIONS.
pub const LED_VALUES: [u8; 6] = [1, 0, 2, 3, 4, 6];

pub const IR_PALETTES: [&str; 5] = ["Gris", "Invertido", "Nocturna", "Inferno", "Ámbar"];
pub const DEPTH_PALETTES: [&str; 5] = ["Turbo", "Grises", "Inferno", "Viridis", "Océano"];
pub const TONES: [&str; 3] = ["Color", "Blanco y negro", "Sepia"];

/// Perfil de color: valores de los controles de imagen.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ColorProfile {
    pub brightness: i32,  // -100..100
    pub contrast: i32,    // -100..100
    pub saturation: i32,  // 0..200 (%)
    pub gamma: i32,       // 40..250 (centésimas)
    pub temperature: i32, // -100 (frío) .. 100 (cálido)
    pub tint: i32,        // -100 (verde) .. 100 (magenta)
    pub sharpness: i32,   // 0..100
    pub tone: usize,      // índice en TONES
}

pub const PRESETS: [(&str, ColorProfile); 8] = [
    ("Natural", ColorProfile { brightness: 0, contrast: 0, saturation: 100, gamma: 100, temperature: 0, tint: 0, sharpness: 15, tone: 0 }),
    ("Vívido", ColorProfile { brightness: 3, contrast: 18, saturation: 145, gamma: 100, temperature: 5, tint: 0, sharpness: 30, tone: 0 }),
    ("Cálido", ColorProfile { brightness: 3, contrast: 6, saturation: 110, gamma: 105, temperature: 40, tint: 6, sharpness: 15, tone: 0 }),
    ("Frío", ColorProfile { brightness: 0, contrast: 8, saturation: 100, gamma: 100, temperature: -40, tint: 0, sharpness: 15, tone: 0 }),
    ("Poca luz", ColorProfile { brightness: 12, contrast: -5, saturation: 90, gamma: 150, temperature: 10, tint: 0, sharpness: 0, tone: 0 }),
    ("Cine", ColorProfile { brightness: -4, contrast: 22, saturation: 80, gamma: 92, temperature: 15, tint: -4, sharpness: 10, tone: 0 }),
    ("B/N", ColorProfile { brightness: 0, contrast: 20, saturation: 0, gamma: 100, temperature: 0, tint: 0, sharpness: 25, tone: 1 }),
    ("Sepia", ColorProfile { brightness: 4, contrast: 10, saturation: 0, gamma: 105, temperature: 0, tint: 0, sharpness: 10, tone: 2 }),
];

#[derive(Clone, PartialEq, Debug)]
pub struct Settings {
    pub mode: Mode,
    pub color_input: usize,
    pub ir_input: usize,

    pub color: ColorProfile,
    pub auto_white_balance: bool,
    pub auto_exposure: bool,
    pub exposure_ms: i32,
    pub anti_flicker: bool,
    pub raw_color: bool,

    pub ir_palette: usize,
    pub ir_gain: i32,  // 50..400 %
    pub ir_gamma: i32, // 40..250
    pub ir_projector: i32, // 1..50

    pub depth_palette: usize,
    pub depth_near_cm: i32,
    pub depth_far_cm: i32,
    pub depth_invert: bool,

    pub mirror: bool,
    pub flip: bool,

    pub out_device: String,
    pub out_res: usize,
    pub out_fps: usize,
    pub fit: usize,
    pub out_format: usize,
    pub paused: bool,
    pub preview: bool,

    pub tilt: i32,
    pub led: usize,

    /// Buscar e instalar versiones nuevas al abrir la app.
    pub auto_update: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            mode: Mode::Color,
            color_input: 0,
            ir_input: 0,
            color: PRESETS[0].1,
            auto_white_balance: true,
            auto_exposure: true,
            exposure_ms: 16,
            anti_flicker: true,
            raw_color: false,
            ir_palette: 0,
            ir_gain: 120,
            ir_gamma: 100,
            ir_projector: 50,
            depth_palette: 0,
            depth_near_cm: 50,
            depth_far_cm: 400,
            depth_invert: false,
            mirror: true,
            flip: false,
            out_device: String::new(),
            out_res: 0,
            out_fps: 0,
            fit: 0,
            out_format: 0,
            paused: false,
            preview: true,
            tilt: 0,
            led: 0,
            auto_update: true,
        }
    }
}

impl Settings {
    pub fn input_mode(&self) -> &'static InputMode {
        let list = inputs_for(self.mode);
        let idx = match self.mode {
            Mode::Color => self.color_input,
            Mode::Ir => self.ir_input,
            Mode::Depth => 0,
        };
        &list[idx.min(list.len() - 1)]
    }

    pub fn preset_index(&self) -> Option<usize> {
        PRESETS.iter().position(|(_, p)| *p == self.color)
    }
}

pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/tmp".into())).join(".config")
        });
    base.join("kinectcam")
}

fn config_file() -> PathBuf {
    config_dir().join("ajustes.conf")
}

pub fn load() -> Settings {
    let mut s = Settings::default();
    let Ok(text) = std::fs::read_to_string(config_file()) else { return s };
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        let int = |d: i32| v.parse::<i32>().unwrap_or(d);
        let idx = |d: usize, n: usize| v.parse::<usize>().ok().filter(|x| *x < n).unwrap_or(d);
        let b = |d: bool| match v {
            "1" | "true" => true,
            "0" | "false" => false,
            _ => d,
        };
        match k {
            "modo" => s.mode = Mode::from_index(idx(0, 3)),
            "entrada_color" => s.color_input = idx(0, COLOR_INPUTS.len()),
            "entrada_ir" => s.ir_input = idx(0, IR_INPUTS.len()),
            "brillo" => s.color.brightness = int(0).clamp(-100, 100),
            "contraste" => s.color.contrast = int(0).clamp(-100, 100),
            "saturacion" => s.color.saturation = int(100).clamp(0, 200),
            "gamma" => s.color.gamma = int(100).clamp(40, 250),
            "temperatura" => s.color.temperature = int(0).clamp(-100, 100),
            "matiz" => s.color.tint = int(0).clamp(-100, 100),
            "nitidez" => s.color.sharpness = int(15).clamp(0, 100),
            "tono" => s.color.tone = idx(0, TONES.len()),
            "balance_auto" => s.auto_white_balance = b(true),
            "exposicion_auto" => s.auto_exposure = b(true),
            "exposicion_ms" => s.exposure_ms = int(16).clamp(1, 60),
            "antiparpadeo" => s.anti_flicker = b(true),
            "color_crudo" => s.raw_color = b(false),
            "ir_paleta" => s.ir_palette = idx(0, IR_PALETTES.len()),
            "ir_ganancia" => s.ir_gain = int(120).clamp(50, 400),
            "ir_gamma" => s.ir_gamma = int(100).clamp(40, 250),
            "ir_proyector" => s.ir_projector = int(50).clamp(1, 50),
            "prof_paleta" => s.depth_palette = idx(0, DEPTH_PALETTES.len()),
            "prof_cerca_cm" => s.depth_near_cm = int(50).clamp(40, 900),
            "prof_lejos_cm" => s.depth_far_cm = int(400).clamp(60, 1000),
            "prof_invertir" => s.depth_invert = b(false),
            "espejo" => s.mirror = b(true),
            "voltear" => s.flip = b(false),
            "salida" => s.out_device = v.to_string(),
            "salida_res" => s.out_res = idx(0, OUT_RES.len()),
            "salida_fps" => s.out_fps = idx(0, OUT_FPS.len()),
            "encuadre" => s.fit = idx(0, FIT_MODES.len()),
            "formato" => s.out_format = idx(0, OUT_FORMATS.len()),
            "vista_previa" => s.preview = b(true),
            "inclinacion" => s.tilt = int(0).clamp(-27, 27),
            "led" => s.led = idx(0, LED_OPTIONS.len()),
            "actualizar_auto" => s.auto_update = b(true),
            _ => {}
        }
    }
    if s.depth_far_cm <= s.depth_near_cm + 10 {
        s.depth_far_cm = s.depth_near_cm + 50;
    }
    s
}

pub fn save(s: &Settings) {
    let b = |x: bool| if x { 1 } else { 0 };
    let text = format!(
        "# KinectCam 360 — ajustes\n\
         modo={}\nentrada_color={}\nentrada_ir={}\n\
         brillo={}\ncontraste={}\nsaturacion={}\ngamma={}\ntemperatura={}\nmatiz={}\nnitidez={}\ntono={}\n\
         balance_auto={}\nexposicion_auto={}\nexposicion_ms={}\nantiparpadeo={}\ncolor_crudo={}\n\
         ir_paleta={}\nir_ganancia={}\nir_gamma={}\nir_proyector={}\n\
         prof_paleta={}\nprof_cerca_cm={}\nprof_lejos_cm={}\nprof_invertir={}\n\
         espejo={}\nvoltear={}\n\
         salida={}\nsalida_res={}\nsalida_fps={}\nencuadre={}\nformato={}\nvista_previa={}\n\
         inclinacion={}\nled={}\nactualizar_auto={}\n",
        s.mode.index(), s.color_input, s.ir_input,
        s.color.brightness, s.color.contrast, s.color.saturation, s.color.gamma,
        s.color.temperature, s.color.tint, s.color.sharpness, s.color.tone,
        b(s.auto_white_balance), b(s.auto_exposure), s.exposure_ms, b(s.anti_flicker), b(s.raw_color),
        s.ir_palette, s.ir_gain, s.ir_gamma, s.ir_projector,
        s.depth_palette, s.depth_near_cm, s.depth_far_cm, b(s.depth_invert),
        b(s.mirror), b(s.flip),
        s.out_device, s.out_res, s.out_fps, s.fit, s.out_format, b(s.preview),
        s.tilt, s.led, b(s.auto_update),
    );
    let dir = config_dir();
    let _ = std::fs::create_dir_all(&dir);
    let tmp = dir.join("ajustes.conf.tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(tmp, config_file());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let dir = std::env::temp_dir().join(format!("kc-test-{}", std::process::id()));
        std::env::set_var("XDG_CONFIG_HOME", &dir);
        let mut s = Settings::default();
        s.mode = Mode::Depth;
        s.color = PRESETS[3].1;
        s.out_device = "/dev/video42".into();
        s.tilt = -12;
        s.depth_near_cm = 80;
        save(&s);
        let l = load();
        assert_eq!(l, s);
        assert_eq!(l.preset_index(), Some(3));
        let _ = std::fs::remove_dir_all(dir);
    }
}
