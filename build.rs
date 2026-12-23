fn main() {
    // Xlib se enlaza dinámicamente (está en cualquier escritorio Linux, incluido
    // XWayland en KDE Plasma). libusb se carga con dlopen en tiempo de ejecución.
    println!("cargo:rustc-link-lib=dylib=X11");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/font.bin");
}
