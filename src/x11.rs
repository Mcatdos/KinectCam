//! Ventana Xlib: creación, eventos, visibilidad, icono y envío de la imagen.
//! Funciona en X11 y en Wayland a través de XWayland (KDE Plasma, GNOME…).

#![allow(non_upper_case_globals)] // nombres de Xlib

use crate::canvas::{mix, Canvas, Rect};
use crate::ffi::*;
use crate::widgets::{Input, ACCENT, BG};
use std::ffi::{c_char, c_int, c_uint, c_ulong, CString};
use std::ptr;

pub struct XWin {
    dpy: *mut Display,
    win: Window,
    gc: GC,
    visual: *mut Visual,
    depth: c_int,
    image: *mut XImage,
    wm_delete: Atom,
    net_wm_state: Atom,
    net_hidden: Atom,
    mapped: bool,
    /// La ventana no está minimizada.
    pub visible: bool,
    pub w: usize,
    pub h: usize,
}

/// Qué hay que hacer tras atender los eventos pendientes.
#[derive(Default)]
pub struct Events {
    pub close: bool,
    pub resized: bool,
    /// Redibujar cuando toque (movimiento del ratón, zona destapada…).
    pub redraw: bool,
    /// Redibujar ya: hubo un clic.
    pub click: bool,
}

impl XWin {
    pub fn open(w: usize, h: usize) -> Result<XWin, String> {
        unsafe { Self::open_raw(w, h) }
    }

    unsafe fn open_raw(w: usize, h: usize) -> Result<XWin, String> {
        let dpy = XOpenDisplay(ptr::null());
        if dpy.is_null() {
            return Err("No se pudo abrir la pantalla (¿se está ejecutando fuera de una sesión gráfica?)".into());
        }
        let scr = XDefaultScreen(dpy);
        let depth = XDefaultDepth(dpy, scr);
        if depth != 24 && depth != 32 {
            XCloseDisplay(dpy);
            return Err(format!("La pantalla usa {depth} bits por píxel; hacen falta 24 o 32"));
        }
        let root = XRootWindow(dpy, scr);
        let win = XCreateSimpleWindow(dpy, root, 0, 0, w as c_uint, h as c_uint, 0, 0, BG as c_ulong);
        XSelectInput(
            dpy,
            win,
            ExposureMask | ButtonPressMask | ButtonReleaseMask | PointerMotionMask | StructureNotifyMask | PropertyChangeMask | LeaveWindowMask,
        );
        let title = CString::new("KinectCam 360").unwrap();
        XStoreName(dpy, win, title.as_ptr());
        let utf8 = XInternAtom(dpy, c"UTF8_STRING".as_ptr(), 0);
        let net_name = XInternAtom(dpy, c"_NET_WM_NAME".as_ptr(), 0);
        let tb = "KinectCam 360".as_bytes();
        XChangeProperty(dpy, win, net_name, utf8, 8, PropModeReplace, tb.as_ptr(), tb.len() as c_int);
        let mut wm_delete = XInternAtom(dpy, c"WM_DELETE_WINDOW".as_ptr(), 0);
        XSetWMProtocols(dpy, win, &mut wm_delete, 1);
        let mut name = *b"kinectcam\0";
        let mut class = *b"KinectCam\0";
        let mut hint = XClassHint { res_name: name.as_mut_ptr() as *mut c_char, res_class: class.as_mut_ptr() as *mut c_char };
        XSetClassHint(dpy, win, &mut hint);
        let mut sh: XSizeHints = std::mem::zeroed();
        sh.flags = PMinSize;
        sh.min_width = 880;
        sh.min_height = 600;
        XSetWMNormalHints(dpy, win, &mut sh);
        // Icono de la ventana
        let icon = make_icon(64);
        let net_icon = XInternAtom(dpy, c"_NET_WM_ICON".as_ptr(), 0);
        XChangeProperty(dpy, win, net_icon, XA_CARDINAL, 32, PropModeReplace, icon.as_ptr() as *const u8, icon.len() as c_int);
        XMapWindow(dpy, win);
        XFlush(dpy);
        Ok(XWin {
            dpy,
            win,
            gc: XDefaultGC(dpy, scr),
            visual: XDefaultVisual(dpy, scr),
            depth,
            image: ptr::null_mut(),
            wm_delete,
            net_wm_state: XInternAtom(dpy, c"_NET_WM_STATE".as_ptr(), 0),
            net_hidden: XInternAtom(dpy, c"_NET_WM_STATE_HIDDEN".as_ptr(), 0),
            mapped: true,
            visible: true,
            w,
            h,
        })
    }

    pub fn fd(&self) -> c_int {
        unsafe { XConnectionNumber(self.dpy) }
    }

    pub fn pending(&self) -> bool {
        unsafe { XPending(self.dpy) > 0 }
    }

    /// ¿Está minimizada? KWin no siempre desmapea la ventana: lo dice en _NET_WM_STATE.
    unsafe fn is_hidden(&self) -> bool {
        const XA_ATOM: Atom = 4;
        let (mut ty, mut fmt, mut n, mut left, mut data) = (0, 0, 0, 0, ptr::null_mut());
        let r = XGetWindowProperty(
            self.dpy, self.win, self.net_wm_state, 0, 64, 0, XA_ATOM, &mut ty, &mut fmt, &mut n, &mut left, &mut data,
        );
        if r != 0 || data.is_null() {
            return false;
        }
        let hidden = ty == XA_ATOM
            && fmt == 32
            && std::slice::from_raw_parts(data as *const Atom, n as usize).contains(&self.net_hidden);
        XFree(data as *mut _);
        hidden
    }

    /// Atiende todos los eventos pendientes. Los de tamaño y movimiento se
    /// agrupan: solo cuenta el último.
    pub fn events(&mut self, inp: &mut Input) -> Events {
        let mut out = Events::default();
        unsafe {
            let mut ev: XEvent = std::mem::zeroed();
            let (w, h) = (self.w, self.h);
            while XPending(self.dpy) > 0 {
                XNextEvent(self.dpy, &mut ev);
                match ev.type_ {
                    ClientMessage if ev.client.data[0] as Atom == self.wm_delete => out.close = true,
                    ConfigureNotify => {
                        self.w = ev.configure.width.max(1) as usize;
                        self.h = ev.configure.height.max(1) as usize;
                    }
                    Expose => out.redraw = true,
                    MapNotify | UnmapNotify | PropertyNotify => {
                        if ev.type_ != PropertyNotify {
                            self.mapped = ev.type_ == MapNotify;
                        } else if ev.property.atom != self.net_wm_state {
                            continue;
                        }
                        let visible = self.mapped && !self.is_hidden();
                        out.redraw |= visible && !self.visible;
                        self.visible = visible;
                    }
                    MotionNotify => {
                        (inp.mx, inp.my) = (ev.button.x, ev.button.y);
                        out.redraw = true;
                    }
                    LeaveNotify => {
                        if !inp.down {
                            (inp.mx, inp.my) = (-1, -1);
                        }
                        out.redraw = true;
                    }
                    ButtonPress => {
                        (inp.mx, inp.my) = (ev.button.x, ev.button.y);
                        match ev.button.button {
                            1 => {
                                inp.down = true;
                                inp.pressed = true;
                                out.click = true;
                                // Dibujar con el ratón donde se pulsó, no donde esté después.
                                break;
                            }
                            4 => inp.wheel -= 1,
                            5 => inp.wheel += 1,
                            _ => {}
                        }
                        out.redraw = true;
                    }
                    ButtonRelease if ev.button.button == 1 => {
                        (inp.mx, inp.my) = (ev.button.x, ev.button.y);
                        inp.down = false;
                        inp.released = true;
                        out.click = true;
                        break;
                    }
                    _ => {}
                }
            }
            out.resized = (w, h) != (self.w, self.h);
        }
        out
    }

    /// Asocia el lienzo a la ventana. Hay que repetirlo si cambia de tamaño.
    pub fn bind(&mut self, c: &mut Canvas) {
        unsafe { self.bind_raw(c) }
    }

    unsafe fn bind_raw(&mut self, c: &mut Canvas) {
        self.unbind();
        self.image = XCreateImage(
            self.dpy,
            self.visual,
            self.depth as c_uint,
            ZPixmap,
            0,
            c.px.as_mut_ptr() as *mut c_char,
            c.w as c_uint,
            c.h as c_uint,
            32,
            (c.w * 4) as c_int,
        );
    }

    unsafe fn unbind(&mut self) {
        if !self.image.is_null() {
            (*self.image).data = ptr::null_mut(); // el búfer es del lienzo
            XFree(self.image as *mut _);
            self.image = ptr::null_mut();
        }
    }

    /// Envía una zona del lienzo a la pantalla.
    pub fn present(&mut self, r: Rect) {
        if self.image.is_null() || r.w <= 0 || r.h <= 0 {
            return;
        }
        unsafe {
            XPutImage(self.dpy, self.win, self.gc, self.image, r.x, r.y, r.x, r.y, r.w as c_uint, r.h as c_uint);
            XFlush(self.dpy);
        }
    }
}

impl Drop for XWin {
    fn drop(&mut self) {
        unsafe {
            self.unbind();
            XDestroyWindow(self.dpy, self.win);
            XCloseDisplay(self.dpy);
        }
    }
}

/// Icono: barra del Kinect sobre un cuadrado redondeado (formato _NET_WM_ICON).
fn make_icon(size: usize) -> Vec<c_ulong> {
    let (rgb, alpha) = render_icon(size);
    let mut out = Vec::with_capacity(2 + size * size);
    out.push(size as c_ulong);
    out.push(size as c_ulong);
    for i in 0..size * size {
        let a = alpha[i] & 0xff;
        out.push(((a << 24) | (rgb[i] & 0xffffff)) as c_ulong);
    }
    out
}

/// Devuelve (colores, alfa) del icono a un tamaño dado.
pub fn render_icon(size: usize) -> (Vec<u32>, Vec<u32>) {
    let s = size as f32 / 64.0;
    let sc = |v: f32| (v * s).round() as i32;
    let mut c = Canvas::new(size, size);
    let mut a = Canvas::new(size, size);
    let bgr = Rect::new(sc(2.0), sc(2.0), size as i32 - sc(4.0), size as i32 - sc(4.0));
    a.round_rect(bgr, sc(14.0), 0xffffff);
    for y in 0..size {
        let t = y as f32 / size as f32;
        c.px[y * size..(y + 1) * size].fill(mix(0x2b313c, 0x14171c, t));
    }
    // cuerpo del Kinect
    let body = Rect::new(sc(9.0), sc(22.0), size as i32 - sc(18.0), sc(15.0));
    c.round_rect(body, sc(7.5), 0x0b0c0f);
    c.round_rect(body.inset(sc(1.5).max(1)), sc(6.0), 0x23272f);
    c.circle(19.0 * s, 29.5 * s, 4.0 * s, 0x0a0b0d);
    c.circle(19.0 * s, 29.5 * s, 2.2 * s, 0x3a5fa0);
    c.circle(32.0 * s, 29.5 * s, 2.5 * s, ACCENT);
    c.circle(45.0 * s, 29.5 * s, 4.0 * s, 0x0a0b0d);
    c.circle(45.0 * s, 29.5 * s, 2.2 * s, 0x5a2a2a);
    // pie
    c.round_rect(Rect::new(sc(27.0), sc(37.0), sc(10.0), sc(9.0)), sc(2.0), 0x0b0c0f);
    c.round_rect(Rect::new(sc(18.0), sc(45.0), sc(28.0), sc(6.0)), sc(3.0), 0x0b0c0f);
    let alpha = a.px.iter().map(|p| p & 0xff).collect();
    (c.px, alpha)
}
