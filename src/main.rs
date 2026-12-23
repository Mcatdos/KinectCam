//! KinectCam 360 — usa el Kinect de Xbox 360 como cámara web en Linux.
//!
//! Hilos:
//!  * USB (kinect.rs): habla con el Kinect, recibe los flujos isócronos, motor y LED.
//!  * Procesado (process.rs): decodifica, aplica perfil de color, escala y escribe
//!    en la cámara virtual v4l2loopback.
//!  * Interfaz (hilo principal): x11.rs es la ventana, widgets.rs los controles y
//!    gui.rs la pantalla de la app.
//!
//! image.rs tiene los algoritmos de imagen y update.rs la actualización desde GitHub.

mod canvas;
mod colormap;
mod demo;
mod ffi;
mod gui;
mod image;
mod kinect;
mod process;
mod settings;
mod setup;
mod shared;
mod update;
mod v4l2;
mod widgets;
mod x11;

use shared::Shared;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

const HELP: &str = "KinectCam 360 — el Kinect de Xbox 360 como cámara web

Uso: kinectcam [opción]
  (sin opciones)    abre la aplicación
  --demo            modo demostración con imágenes sintéticas (sin Kinect)
  --setup-script    muestra el script de configuración del sistema
  --version         versión
  --help            esta ayuda
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let demo = args.iter().any(|a| a == "--demo");
    for a in &args {
        match a.as_str() {
            "--help" | "-h" => {
                print!("{HELP}");
                return;
            }
            "--version" | "-V" => {
                println!("KinectCam 360 {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            "--setup-script" => {
                print!("{}", setup::SCRIPT);
                return;
            }
            "--demo" => {}
            other => {
                eprintln!("Opción desconocida: {other}\n\n{HELP}");
                std::process::exit(2);
            }
        }
    }

    let shared = match Shared::new(settings::load()) {
        Ok(s) => Arc::new(s),
        Err(e) => {
            eprintln!("KinectCam 360: no se pudo iniciar ({e})");
            std::process::exit(1);
        }
    };
    if shared.settings().auto_update {
        update::spawn(&shared, false);
    }
    let (cmd_tx, cmd_rx) = mpsc::channel();

    let s1 = shared.clone();
    let usb_thread = std::thread::Builder::new()
        .name("kinect-usb".into())
        .spawn(move || {
            if demo {
                demo::run(s1, cmd_rx)
            } else {
                kinect::run(s1, cmd_rx)
            }
        })
        .expect("hilo USB");
    let s2 = shared.clone();
    let proc_thread = std::thread::Builder::new()
        .name("procesado".into())
        .spawn(move || process::run(s2))
        .expect("hilo de procesado");

    let r = gui::run(shared.clone(), cmd_tx);
    shared.quit.store(true, Ordering::SeqCst);
    shared.raw_cv.notify_all();
    let _ = proc_thread.join();
    // El hilo USB termina solo; se le da un momento para soltar el Kinect.
    let deadline = Instant::now() + Duration::from_secs(3);
    while !usb_thread.is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    match r {
        Ok(true) => update::relaunch(),
        Ok(false) => {}
        Err(e) => {
            eprintln!("KinectCam 360: {e}");
            std::process::exit(1);
        }
    }
}
