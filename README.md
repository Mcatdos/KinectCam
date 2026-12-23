# KinectCam 360

Usa el **Kinect de Xbox 360** como cámara web en cualquier aplicación de Linux
(Discord, OBS, Zoom, Meet/Brave/Firefox, Telegram…). Escrito en Rust, sin
dependencias de Rust externas: el driver USB del Kinect, la interfaz y la salida
de vídeo están hechos a mano.

## Qué hace

- **Modos del sensor:** cámara normal (color), infrarrojo y profundidad.
- **Motor:** subir/bajar/nivelar la inclinación (−27° a +27°) y cambiar el LED.
- **Perfil de color:** perfiles (Natural, Vívido, Cálido, Frío, Poca luz, Cine,
  B/N, Sepia) más brillo, contraste, saturación, gamma, temperatura, matiz y
  nitidez; balance de blancos/exposición automáticos del sensor, antiparpadeo y
  color sin procesar. Paletas para infrarrojo y profundidad.
- **Entrada:** los modos reales del hardware — color 640×480 a 30 fps (Bayer),
  640×480 a 15 fps (YUV, mejor color) o 1280×1024 a ~10 fps; IR 640×488 a 30 fps
  o 1280×1024 a ~10 fps; profundidad 640×480 a 30 fps.
- **Salida:** resolución (hasta 1920×1080), fps (5–30), encuadre (recortar,
  barras, estirar), formato YUYV / I420 / RGB24, espejo, volteo y pausa.

La imagen se publica en una cámara virtual **v4l2loopback** («Kinect 360»), que
las demás aplicaciones ven como una webcam normal.

## Uso en CachyOS

0. Descarga [`release/KinectCam-360-x86_64.AppImage`](https://github.com/Mcatdos/KinectCam/raw/main/release/KinectCam-360-x86_64.AppImage).
1. Conecta el Kinect con su **adaptador de corriente** (el USB solo no basta).
2. Ejecuta la AppImage:
   ```sh
   chmod +x KinectCam-360-x86_64.AppImage
   ./KinectCam-360-x86_64.AppImage
   ```
3. La primera vez pulsa **«Configurar sistema…»** (pide tu contraseña). Instala
   los permisos USB del Kinect, bloquea el driver `gspca_kinect` del kernel y
   crea la cámara virtual. Los kernels de CachyOS ya traen v4l2loopback; si no,
   instala `sudo pacman -S v4l2loopback-dkms linux-cachyos-headers`.
4. En Discord/OBS/el navegador elige la cámara **«Kinect 360»**.

Para probar la interfaz sin Kinect: `./KinectCam-360-x86_64.AppImage --demo`.

### Actualizaciones

Al abrirse, la app mira en este repositorio si hay una versión nueva, la descarga,
comprueba su SHA-256, prueba que arranca y reemplaza la AppImage. Si algo falla,
la versión que tenías queda intacta. Se usa al reiniciar la app (hay un botón
«Reiniciar ahora»). Se puede desactivar en **Aplicación → Actualizar sola al
abrir** y buscar a mano con **Buscar actualizaciones**.

### Modelos 1473/1517 y el motor

En el Kinect 1414 el motor funciona directamente. En los modelos **1473/1517**
el motor y el LED van a través del chip de audio, que necesita el firmware
`audios.bin` (la cámara funciona sin él). Si lo tienes, cárgalo con el botón
«Cargar audios.bin…» o cópialo a `~/.config/kinectcam/audios.bin`.

El *Kinect for Windows SDK 1.8* de Microsoft es solo para Windows; no hace falta
en Linux.

### Problemas frecuentes

- **«Sin permiso para usar el Kinect»** → «Configurar sistema…» y vuelve a
  enchufar el Kinect.
- **«Se ve el Kinect pero no su cámara»** → falta el adaptador de corriente.
- **No cambia la resolución de salida** → v4l2loopback no permite cambiar el
  formato mientras otra app lee la cámara. El cambio se aplica solo al cerrarla.
- **La imagen sale azul** → estás usando el formato RGB24, que algunas apps leen al
  revés. Usa YUYV o I420.
- **La AppImage no abre** → necesita FUSE (`sudo pacman -S fuse3`), o ejecútala
  con `--appimage-extract-and-run`.

Los ajustes se guardan en `~/.config/kinectcam/ajustes.conf`.

## Compilar desde el código

```sh
cargo build --release            # binario en target/release/kinectcam
cargo test --release             # pruebas
```

Requiere `libX11` para enlazar; `libusb-1.0` se carga al ejecutar, y para
actualizarse usa `curl` y `sha256sum`.

Para publicar una versión: subir `version` en `Cargo.toml`, ejecutar
`bash tools/release.sh runtime-x86_64` (con el runtime de
https://github.com/AppImage/type2-runtime) y subir `release/` completa en un solo
commit.

| Archivo | Qué hace |
|---|---|
| `kinect.rs` | Driver USB: cámara, flujos isócronos, motor y LED |
| `process.rs` | Hilo de procesado, ritmo de fotogramas y cámara virtual |
| `image.rs` | Decodificación, color, enfoque y escalado (funciones puras) |
| `v4l2.rs` | Salida a v4l2loopback |
| `gui.rs`, `widgets.rs`, `x11.rs`, `canvas.rs` | Pantalla, controles, ventana y dibujo |
| `update.rs` | Actualización desde GitHub |
| `setup.rs` | «Configurar sistema…» |

## Créditos y licencia

El protocolo USB del Kinect está portado de **libfreenect** (proyecto OpenKinect,
Apache-2.0 / GPL-2.0). La interfaz usa la tipografía Inter (SIL OFL, ver `assets/LICENCIA-Inter.txt`). Este programa
se distribuye bajo GPL-2.0 o posterior.
