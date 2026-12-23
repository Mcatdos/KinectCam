//! «Configurar sistema»: con permiso de administrador (pkexec) deja el
//! sistema listo para usar el Kinect sin root y crea la cámara virtual.

use std::io::Write;
use std::process::{Command, Stdio};

pub const SCRIPT: &str = r#"#!/bin/sh
# KinectCam 360 — configuración del sistema (se ejecuta como root con pkexec)
set -u
# Todo va dentro de una función: sh la lee completa antes de ejecutar nada, así
# ningún programa puede comerse el resto del script, que llega por la entrada estándar.
main() {
LOG=""
say() { LOG="$LOG$1
"; }

# 1) Permisos USB para el Kinect (sin necesidad de sudo)
cat > /etc/udev/rules.d/51-kinectcam.rules <<'EOF'
# KinectCam 360: acceso al Kinect de Xbox 360 / Kinect para Windows sin root
SUBSYSTEM=="usb", ATTR{idVendor}=="045e", ATTR{idProduct}=="02ae", MODE="0660", TAG+="uaccess"
SUBSYSTEM=="usb", ATTR{idVendor}=="045e", ATTR{idProduct}=="02ad", MODE="0660", TAG+="uaccess"
SUBSYSTEM=="usb", ATTR{idVendor}=="045e", ATTR{idProduct}=="02b0", MODE="0660", TAG+="uaccess"
SUBSYSTEM=="usb", ATTR{idVendor}=="045e", ATTR{idProduct}=="02bf", MODE="0660", TAG+="uaccess"
SUBSYSTEM=="usb", ATTR{idVendor}=="045e", ATTR{idProduct}=="02be", MODE="0660", TAG+="uaccess"
SUBSYSTEM=="usb", ATTR{idVendor}=="045e", ATTR{idProduct}=="02bb", MODE="0660", TAG+="uaccess"
SUBSYSTEM=="usb", ATTR{idVendor}=="045e", ATTR{idProduct}=="02c3", MODE="0660", TAG+="uaccess"
SUBSYSTEM=="usb", ATTR{idVendor}=="045e", ATTR{idProduct}=="02c2", MODE="0660", TAG+="uaccess"
EOF
udevadm control --reload-rules 2>/dev/null
udevadm trigger --subsystem-match=usb --attr-match=idVendor=045e 2>/dev/null
say "✓ Permisos USB del Kinect instalados"

# 2) Evitar que el driver del kernel gspca_kinect se quede con la cámara
cat > /etc/modprobe.d/kinectcam.conf <<'EOF'
# KinectCam 360
blacklist gspca_kinect
options v4l2loopback devices=1 video_nr=42 card_label="Kinect 360" exclusive_caps=1 max_buffers=2
EOF
modprobe -r gspca_kinect 2>/dev/null

# 3) Cámara virtual v4l2loopback (también en cada arranque)
echo "v4l2loopback" > /etc/modules-load.d/kinectcam.conf
has_kinect_dev() {
  for n in /sys/devices/virtual/video4linux/video*/name; do
    [ -f "$n" ] && grep -qi kinect "$n" && return 0
  done
  return 1
}
if has_kinect_dev; then
  say "✓ La cámara virtual «Kinect 360» ya existía"
elif lsmod | grep -q '^v4l2loopback'; then
  # v4l2loopback ya está cargado (p. ej. por OBS): se añade un dispositivo más
  if command -v v4l2loopback-ctl >/dev/null 2>&1 && \
     v4l2loopback-ctl add -n "Kinect 360" -x 1 -b 2 /dev/video42 >/dev/null 2>&1; then
    say "✓ Cámara virtual «Kinect 360» añadida en /dev/video42"
  elif modprobe -r v4l2loopback 2>/dev/null && modprobe v4l2loopback; then
    say "✓ Cámara virtual «Kinect 360» creada en /dev/video42"
  else
    say "• v4l2loopback ya está en uso por otra app; se usará su cámara virtual (o reinicia para crear «Kinect 360»)"
  fi
elif modprobe v4l2loopback 2>/dev/null; then
  say "✓ Cámara virtual «Kinect 360» creada en /dev/video42"
else
  say "✗ No se pudo cargar v4l2loopback. En CachyOS instala:  sudo pacman -S v4l2loopback-dkms linux-cachyos-headers"
  printf "%s" "$LOG"
  exit 3
fi
printf "%s" "$LOG"
exit 0
}
main </dev/null
"#;

/// Ejecuta el script con pkexec. Devuelve el resumen para mostrarlo.
/// Se pasa por la entrada estándar: en un archivo temporal, otro programa podría
/// cambiarlo entre que se escribe y que root lo lee.
pub fn run_setup() -> Result<String, String> {
    let mut child = Command::new("pkexec")
        .arg("/bin/sh")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("No se pudo ejecutar pkexec ({e}). ¿Está instalado polkit?"))?;
    // Si se cancela la autorización, pkexec cierra la tubería: lo dirá su código de salida.
    let _ = child.stdin.take().map(|mut i| i.write_all(SCRIPT.as_bytes()));
    let out = child.wait_with_output().map_err(|e| format!("Falló pkexec: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    match out.status.code() {
        Some(0) => Ok(if text.is_empty() { "Listo".into() } else { text }),
        Some(126) | Some(127) => Err("Se canceló la autorización.".into()),
        _ => Err(if text.is_empty() { String::from_utf8_lossy(&out.stderr).trim().to_string() } else { text }),
    }
}

/// Abre un selector de archivo nativo (KDE: kdialog; GNOME: zenity).
pub fn pick_file(title: &str) -> Option<String> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    let attempts: [(&str, Vec<String>); 2] = [
        ("kdialog", vec!["--title".into(), title.into(), "--getopenfilename".into(), home.clone(), "*.bin|Firmware (*.bin)".into()]),
        ("zenity", vec!["--file-selection".into(), format!("--title={title}"), "--file-filter=*.bin".into()]),
    ];
    for (cmd, args) in attempts {
        if let Ok(out) = Command::new(cmd).args(&args).output() {
            if out.status.success() {
                let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !p.is_empty() {
                    return Some(p);
                }
            }
            return None; // el selector existe pero se canceló
        }
    }
    None
}
