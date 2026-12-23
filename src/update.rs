//! Actualización desde GitHub. En el repositorio, `release/` tiene la AppImage
//! y un `manifest.json` con su versión, tamaño y SHA-256. Se descarga junto a la
//! AppImage en uso, se comprueba, se prueba que arranca y solo entonces la
//! sustituye de una vez (rename): si algo falla, la versión actual queda intacta.
//!
//! La descarga usa `curl` y `sha256sum`, que forman parte de cualquier Arch/CachyOS.

use crate::shared::{lock, Shared};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

const RELEASE_URL: &str = "https://raw.githubusercontent.com/Mcatdos/KinectCam/main/release";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_SIZE: u64 = 100 * 1024 * 1024;

#[derive(Debug, PartialEq)]
struct Manifest {
    version: String,
    file: String,
    size: u64,
    sha256: String,
}

/// Valor de una clave en un JSON plano (lo único que usa el manifiesto).
fn field<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let rest = json.split_once(&format!("\"{key}\""))?.1.trim_start().strip_prefix(':')?.trim_start();
    match rest.strip_prefix('"') {
        Some(s) => s.split_once('"').map(|(v, _)| v),
        None => rest.split([',', '}', '\n']).next().map(str::trim),
    }
}

impl Manifest {
    fn parse(json: &str) -> Option<Manifest> {
        let m = Manifest {
            version: field(json, "version")?.into(),
            file: field(json, "file")?.into(),
            size: field(json, "size")?.parse().ok()?,
            sha256: field(json, "sha256")?.to_ascii_lowercase(),
        };
        let name_ok = m.file.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) && !m.file.starts_with(['.', '-']);
        let hash_ok = m.sha256.len() == 64 && m.sha256.bytes().all(|b| b.is_ascii_hexdigit());
        (parse_version(&m.version).is_some() && name_ok && hash_ok && (1..=MAX_SIZE).contains(&m.size)).then_some(m)
    }
}

fn parse_version(v: &str) -> Option<[u32; 3]> {
    let mut it = v.trim().split('.').map(|p| p.parse::<u32>().ok());
    let r = [it.next()??, it.next()??, it.next()??];
    it.next().is_none().then_some(r)
}

fn curl(url: &str, limit: u64, out: Option<&Path>) -> Result<Vec<u8>, String> {
    let mut c = Command::new("curl");
    c.args(["--fail", "--silent", "--show-error", "--location", "--connect-timeout", "10", "--max-time", "600"]);
    // En las pruebas se descarga de una carpeta local (file://).
    let proto = if cfg!(test) { "=https,file" } else { "=https" };
    c.args(["--proto", proto, "--proto-redir", "=https"]);
    c.args(["--max-filesize", &limit.to_string()]);
    if let Some(p) = out {
        c.arg("--output").arg(p);
    }
    let r = c.arg(url).stdin(Stdio::null()).output().map_err(|e| format!("No se pudo ejecutar curl ({e}). Instálalo con: sudo pacman -S curl"))?;
    if r.status.success() {
        return Ok(r.stdout);
    }
    Err(match r.status.code() {
        Some(6 | 7 | 28) => "No hay conexión con GitHub.".into(),
        Some(22) => "GitHub no tiene ninguna versión publicada en este momento.".into(),
        _ => format!("Falló la descarga: {}", String::from_utf8_lossy(&r.stderr).trim()),
    })
}

fn sha256(p: &Path) -> Option<String> {
    let r = Command::new("sha256sum").arg("--").arg(p).output().ok()?;
    let s = String::from_utf8_lossy(&r.stdout).into_owned();
    // sha256sum antepone \ si la ruta tiene caracteres especiales.
    r.status.success().then(|| s.trim_start_matches('\\').chars().take(64).collect())
}

/// Entorno limpio para lanzar otra AppImage desde esta.
fn appimage_command(p: &Path) -> Command {
    let mut c = Command::new(p);
    for v in ["APPIMAGE", "APPDIR", "ARGV0", "OWD", "KINECTCAM_LIBDIR"] {
        c.env_remove(v);
    }
    c
}

/// Ejecuta `--version` en la AppImage descargada para saber si arranca aquí.
fn starts_ok(p: &Path, version: &str) -> bool {
    // El segundo intento es para sistemas sin FUSE.
    [&["--version"][..], &["--appimage-extract-and-run", "--version"][..]].iter().any(|args| {
        let child = appimage_command(p).args(*args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
        let Ok(mut child) = child else { return false };
        let limit = Instant::now() + Duration::from_secs(20);
        while matches!(child.try_wait(), Ok(None)) {
            if Instant::now() > limit {
                let _ = child.kill();
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let text = child.wait_with_output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        text.trim().ends_with(&format!(" {version}"))
    })
}

/// Busca e instala. Devuelve la versión instalada, o None si ya es la última.
fn update(base: &str, current: &str, target: Option<PathBuf>, progress: impl Fn(String)) -> Result<Option<String>, String> {
    let json = curl(&format!("{base}/manifest.json"), 64 * 1024, None)?;
    let m = Manifest::parse(&String::from_utf8_lossy(&json)).ok_or("La información de la versión publicada no es válida.")?;
    if parse_version(&m.version) <= parse_version(current) {
        return Ok(None);
    }
    let Some(target) = target else {
        return Err(format!("Hay una versión nueva ({}), pero solo la AppImage se actualiza sola.", m.version));
    };
    progress(format!("Descargando la versión {}…", m.version));
    let name = target.file_name().ok_or("Ruta de la AppImage no válida")?.to_string_lossy().into_owned();
    let tmp = target.with_file_name(format!(".{name}.nueva-{}", std::process::id()));
    let install = || -> Result<(), String> {
        fs::File::create(&tmp).map_err(|e| format!("No se puede escribir en la carpeta de la AppImage: {e}"))?;
        curl(&format!("{base}/{}", m.file), MAX_SIZE, Some(&tmp))?;
        // GitHub tarda unos minutos en servir los archivos recién subidos.
        let size = fs::metadata(&tmp).map(|d| d.len()).unwrap_or(0);
        if size != m.size || sha256(&tmp).as_deref() != Some(m.sha256.as_str()) {
            return Err("La descarga no coincide con la versión publicada. Inténtalo en unos minutos.".into());
        }
        let mode = fs::metadata(&target).map(|d| d.permissions().mode()).unwrap_or(0) | 0o755;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(mode)).map_err(|e| format!("No se pudieron dar permisos: {e}"))?;
        if !starts_ok(&tmp, &m.version) {
            return Err(format!("La versión {} no arranca en este equipo; se conserva la actual.", m.version));
        }
        fs::rename(&tmp, &target).map_err(|e| format!("No se pudo reemplazar la AppImage: {e}"))
    };
    let r = install();
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    r.map(|()| Some(m.version))
}

fn appimage_path() -> Option<PathBuf> {
    std::env::var_os("APPIMAGE").and_then(|p| fs::canonicalize(p).ok())
}

/// Busca actualizaciones en segundo plano. Si no lo pidió el usuario
/// (`manual` = false), los fallos y el «ya es la última» no se muestran.
pub fn spawn(shared: &Arc<Shared>, manual: bool) {
    {
        let mut s = lock(&shared.status);
        if s.update_running || s.update_ready {
            return;
        }
        s.update_running = true;
    }
    shared.update_status(|s| s.update_msg = if manual { "Buscando en GitHub…".into() } else { String::new() });
    let shared = shared.clone();
    std::thread::spawn(move || {
        let r = update(RELEASE_URL, VERSION, appimage_path(), |m| shared.update_status(|s| s.update_msg = m));
        shared.update_status(|s| {
            s.update_running = false;
            s.update_ready = matches!(r, Ok(Some(_)));
            s.update_msg = match r {
                Ok(Some(v)) => format!("✓ Se instaló la versión {v}. Reinicia la app para usarla."),
                Ok(None) if manual => "✓ Ya tienes la última versión.".into(),
                Err(e) if manual => format!("✗ {e}"),
                _ => String::new(),
            };
        });
    });
}

/// Abre la versión recién instalada (al cerrar esta).
pub fn relaunch() {
    if let Some(p) = appimage_path() {
        let _ = appimage_command(&p).stdin(Stdio::null()).spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_manifest() {
        assert!(parse_version("1.10.0") > parse_version("1.9.9"));
        assert_eq!(parse_version("1.2"), None);
        assert_eq!(parse_version("1.2.3.4"), None);
        let h = "a".repeat(64);
        let j = |f: &str, s: &str| format!("{{\n  \"version\": \"1.2.0\",\n  \"file\": \"{f}\",\n  \"size\": {s},\n  \"sha256\": \"{h}\"\n}}");
        let m = Manifest::parse(&j("K-1.AppImage", "12")).unwrap();
        assert_eq!((m.version.as_str(), m.size), ("1.2.0", 12));
        for (f, s) in [("../x", "12"), ("a/b", "12"), ("-o", "12"), ("K", "0"), ("K", "999999999999"), ("K", "x")] {
            assert_eq!(Manifest::parse(&j(f, s)), None, "{f} {s}");
        }
        assert_eq!(Manifest::parse("404: Not Found"), None);
    }

    /// Una «AppImage» de mentira: un script que responde a --version.
    fn publish(dir: &Path, version: &str, says: &str) {
        let f = dir.join("app");
        fs::write(&f, format!("#!/bin/sh\necho \"KinectCam 360 {says}\"\n")).unwrap();
        let (size, hash) = (fs::metadata(&f).unwrap().len(), sha256(&f).unwrap());
        let json = format!("{{\"version\": \"{version}\", \"file\": \"app\", \"size\": {size}, \"sha256\": \"{hash}\"}}");
        fs::write(dir.join("manifest.json"), json).unwrap();
    }

    #[test]
    fn full_update() {
        let root = std::env::temp_dir().join(format!("kc-act-{}", std::process::id()));
        let (rel, inst) = (root.join("release"), root.join("mis apps"));
        fs::create_dir_all(&rel).unwrap();
        fs::create_dir_all(&inst).unwrap();
        let app = inst.join("Kinect Cam.AppImage");
        fs::write(&app, "vieja").unwrap();
        let base = format!("file://{}", rel.display());
        let run = |cur: &str| update(&base, cur, Some(app.clone()), |_| {});
        let is_old = || fs::read_to_string(&app).unwrap() == "vieja" && fs::read_dir(&inst).unwrap().count() == 1;

        assert!(run("1.0.0").is_err(), "sin publicar");
        publish(&rel, "1.1.0", "1.1.0");
        assert_eq!(run("1.1.0"), Ok(None));
        assert_eq!(run("1.2.0"), Ok(None), "nunca baja de versión");
        assert!(update(&base, "1.0.0", None, |_| {}).is_err(), "sin AppImage");
        assert!(is_old());

        // Archivo alterado: mismo tamaño, otro contenido.
        let good = fs::read(rel.join("app")).unwrap();
        let mut bad = good.clone();
        bad[20] ^= 1;
        fs::write(rel.join("app"), &bad).unwrap();
        assert!(run("1.0.0").unwrap_err().contains("no coincide") && is_old());

        // Descarga correcta pero que no arranca.
        publish(&rel, "1.1.0", "0.0.0");
        assert!(run("1.0.0").unwrap_err().contains("no arranca") && is_old());

        publish(&rel, "1.1.0", "1.1.0");
        assert_eq!(run("1.0.0"), Ok(Some("1.1.0".into())));
        assert_eq!(fs::read(&app).unwrap(), good);
        assert_eq!(fs::metadata(&app).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(fs::read_dir(&inst).unwrap().count(), 1, "no deja temporales");
        let _ = fs::remove_dir_all(root);
    }
}
