//! Declaraciones FFI mínimas: libc (ioctl/poll/dlopen), Xlib y libusb-1.0.
//! libusb se carga con dlopen para que la app arranque (y explique el
//! problema) aunque falte la biblioteca.
#![allow(non_camel_case_types, non_snake_case, non_upper_case_globals, dead_code)]

use std::ffi::{c_char, c_int, c_long, c_short, c_uint, c_ulong, c_void, CStr};
use std::sync::OnceLock;

// ───────────────────────────── libc ─────────────────────────────

#[repr(C)]
pub struct PollFd {
    pub fd: c_int,
    pub events: c_short,
    pub revents: c_short,
}
pub const POLLIN: c_short = 1;

#[repr(C)]
pub struct Timeval {
    pub tv_sec: c_long,
    pub tv_usec: c_long,
}

extern "C" {
    pub fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    pub fn poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
    pub fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
    pub fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    pub fn dlerror() -> *const c_char;
}
pub const RTLD_NOW: c_int = 2;

// ───────────────────────────── Xlib ─────────────────────────────

pub type Display = c_void;
pub type Window = c_ulong;
pub type Atom = c_ulong;
pub type Visual = c_void;
pub type GC = *mut c_void;
pub type Bool = c_int;

#[repr(C)]
pub struct XImage {
    pub width: c_int,
    pub height: c_int,
    pub xoffset: c_int,
    pub format: c_int,
    pub data: *mut c_char,
    // el resto de campos no se usan
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct XAnyEvent {
    pub type_: c_int,
    pub serial: c_ulong,
    pub send_event: Bool,
    pub display: *mut Display,
    pub window: Window,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct XButtonEvent {
    pub type_: c_int,
    pub serial: c_ulong,
    pub send_event: Bool,
    pub display: *mut Display,
    pub window: Window,
    pub root: Window,
    pub subwindow: Window,
    pub time: c_ulong,
    pub x: c_int,
    pub y: c_int,
    pub x_root: c_int,
    pub y_root: c_int,
    pub state: c_uint,
    pub button: c_uint,
    pub same_screen: Bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct XConfigureEvent {
    pub type_: c_int,
    pub serial: c_ulong,
    pub send_event: Bool,
    pub display: *mut Display,
    pub event: Window,
    pub window: Window,
    pub x: c_int,
    pub y: c_int,
    pub width: c_int,
    pub height: c_int,
    pub border_width: c_int,
    pub above: Window,
    pub override_redirect: Bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct XClientMessageEvent {
    pub type_: c_int,
    pub serial: c_ulong,
    pub send_event: Bool,
    pub display: *mut Display,
    pub window: Window,
    pub message_type: Atom,
    pub format: c_int,
    pub data: [c_long; 5],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct XPropertyEvent {
    pub type_: c_int,
    pub serial: c_ulong,
    pub send_event: Bool,
    pub display: *mut Display,
    pub window: Window,
    pub atom: Atom,
    pub time: c_ulong,
    pub state: c_int,
}

#[repr(C)]
pub union XEvent {
    pub type_: c_int,
    pub any: XAnyEvent,
    pub button: XButtonEvent,
    pub configure: XConfigureEvent,
    pub client: XClientMessageEvent,
    pub property: XPropertyEvent,
    pad: [c_long; 24],
}

#[repr(C)]
pub struct XClassHint {
    pub res_name: *mut c_char,
    pub res_class: *mut c_char,
}

#[repr(C)]
pub struct XSizeHints {
    pub flags: c_long,
    pub x: c_int,
    pub y: c_int,
    pub width: c_int,
    pub height: c_int,
    pub min_width: c_int,
    pub min_height: c_int,
    pub max_width: c_int,
    pub max_height: c_int,
    pub width_inc: c_int,
    pub height_inc: c_int,
    pub min_aspect: [c_int; 2],
    pub max_aspect: [c_int; 2],
    pub base_width: c_int,
    pub base_height: c_int,
    pub win_gravity: c_int,
}
pub const PMinSize: c_long = 1 << 4;

pub const ButtonPress: c_int = 4;
pub const ButtonRelease: c_int = 5;
pub const MotionNotify: c_int = 6;
pub const LeaveNotify: c_int = 8;
pub const Expose: c_int = 12;
pub const UnmapNotify: c_int = 18;
pub const MapNotify: c_int = 19;
pub const ConfigureNotify: c_int = 22;
pub const PropertyNotify: c_int = 28;
pub const ClientMessage: c_int = 33;

pub const ButtonPressMask: c_long = 1 << 2;
pub const ButtonReleaseMask: c_long = 1 << 3;
pub const LeaveWindowMask: c_long = 1 << 5;
pub const PointerMotionMask: c_long = 1 << 6;
pub const ExposureMask: c_long = 1 << 15;
pub const StructureNotifyMask: c_long = 1 << 17;
pub const PropertyChangeMask: c_long = 1 << 22;

pub const ZPixmap: c_int = 2;
pub const PropModeReplace: c_int = 0;
pub const XA_CARDINAL: Atom = 6;

extern "C" {
    pub fn XOpenDisplay(name: *const c_char) -> *mut Display;
    pub fn XCloseDisplay(d: *mut Display) -> c_int;
    pub fn XDefaultScreen(d: *mut Display) -> c_int;
    pub fn XRootWindow(d: *mut Display, screen: c_int) -> Window;
    pub fn XDefaultVisual(d: *mut Display, screen: c_int) -> *mut Visual;
    pub fn XDefaultDepth(d: *mut Display, screen: c_int) -> c_int;
    pub fn XDefaultGC(d: *mut Display, screen: c_int) -> GC;
    pub fn XCreateSimpleWindow(
        d: *mut Display, parent: Window, x: c_int, y: c_int, w: c_uint, h: c_uint,
        border_w: c_uint, border: c_ulong, background: c_ulong,
    ) -> Window;
    pub fn XSelectInput(d: *mut Display, w: Window, mask: c_long) -> c_int;
    pub fn XMapWindow(d: *mut Display, w: Window) -> c_int;
    pub fn XStoreName(d: *mut Display, w: Window, name: *const c_char) -> c_int;
    pub fn XInternAtom(d: *mut Display, name: *const c_char, only_if_exists: Bool) -> Atom;
    pub fn XSetWMProtocols(d: *mut Display, w: Window, protocols: *mut Atom, count: c_int) -> c_int;
    pub fn XChangeProperty(
        d: *mut Display, w: Window, property: Atom, type_: Atom, format: c_int, mode: c_int,
        data: *const u8, nelements: c_int,
    ) -> c_int;
    pub fn XGetWindowProperty(
        d: *mut Display, w: Window, property: Atom, offset: c_long, length: c_long, delete: Bool, req_type: Atom,
        actual_type: *mut Atom, actual_format: *mut c_int, nitems: *mut c_ulong, bytes_after: *mut c_ulong,
        prop: *mut *mut u8,
    ) -> c_int;
    pub fn XSetClassHint(d: *mut Display, w: Window, hint: *mut XClassHint) -> c_int;
    pub fn XSetWMNormalHints(d: *mut Display, w: Window, hints: *mut XSizeHints);
    pub fn XPending(d: *mut Display) -> c_int;
    pub fn XNextEvent(d: *mut Display, ev: *mut XEvent) -> c_int;
    pub fn XConnectionNumber(d: *mut Display) -> c_int;
    pub fn XFlush(d: *mut Display) -> c_int;
    pub fn XCreateImage(
        d: *mut Display, visual: *mut Visual, depth: c_uint, format: c_int, offset: c_int,
        data: *mut c_char, w: c_uint, h: c_uint, bitmap_pad: c_int, bytes_per_line: c_int,
    ) -> *mut XImage;
    pub fn XPutImage(
        d: *mut Display, drawable: Window, gc: GC, image: *mut XImage, src_x: c_int, src_y: c_int,
        dst_x: c_int, dst_y: c_int, w: c_uint, h: c_uint,
    ) -> c_int;
    pub fn XFree(data: *mut c_void) -> c_int;
    pub fn XDestroyWindow(d: *mut Display, w: Window) -> c_int;
}

// ──────────────────────────── libusb ────────────────────────────

pub enum libusb_context {}
pub enum libusb_device {}
pub enum libusb_device_handle {}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct libusb_device_descriptor {
    pub bLength: u8,
    pub bDescriptorType: u8,
    pub bcdUSB: u16,
    pub bDeviceClass: u8,
    pub bDeviceSubClass: u8,
    pub bDeviceProtocol: u8,
    pub bMaxPacketSize0: u8,
    pub idVendor: u16,
    pub idProduct: u16,
    pub bcdDevice: u16,
    pub iManufacturer: u8,
    pub iProduct: u8,
    pub iSerialNumber: u8,
    pub bNumConfigurations: u8,
}

#[repr(C)]
pub struct libusb_iso_packet_descriptor {
    pub length: c_uint,
    pub actual_length: c_uint,
    pub status: c_int,
}

pub type libusb_transfer_cb = unsafe extern "C" fn(*mut libusb_transfer);

#[repr(C)]
pub struct libusb_transfer {
    pub dev_handle: *mut libusb_device_handle,
    pub flags: u8,
    pub endpoint: u8,
    pub transfer_type: u8,
    pub timeout: c_uint,
    pub status: c_int,
    pub length: c_int,
    pub actual_length: c_int,
    pub callback: Option<libusb_transfer_cb>,
    pub user_data: *mut c_void,
    pub buffer: *mut u8,
    pub num_iso_packets: c_int,
    pub iso_packet_desc: [libusb_iso_packet_descriptor; 0],
}

pub const LIBUSB_TRANSFER_TYPE_ISOCHRONOUS: u8 = 1;
pub const LIBUSB_TRANSFER_COMPLETED: c_int = 0;
pub const LIBUSB_TRANSFER_CANCELLED: c_int = 3;
pub const LIBUSB_TRANSFER_NO_DEVICE: c_int = 5;

pub const LIBUSB_ERROR_ACCESS: c_int = -3;
pub const LIBUSB_ERROR_NO_DEVICE: c_int = -4;
pub const LIBUSB_ERROR_BUSY: c_int = -6;

macro_rules! usb_api {
    ($($name:ident : fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        pub struct Usb { $(pub $name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)* }
        impl Usb {
            unsafe fn load(h: *mut c_void) -> Result<Usb, String> {
                Ok(Usb { $($name: {
                    let p = dlsym(h, concat!(stringify!($name), "\0").as_ptr() as *const c_char);
                    if p.is_null() {
                        return Err(format!("libusb no tiene {}", stringify!($name)));
                    }
                    std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($arg),*) $(-> $ret)?>(p)
                },)* })
            }
        }
    };
}

usb_api! {
    libusb_init: fn(*mut *mut libusb_context) -> c_int;
    libusb_exit: fn(*mut libusb_context);
    libusb_get_device_list: fn(*mut libusb_context, *mut *mut *mut libusb_device) -> isize;
    libusb_free_device_list: fn(*mut *mut libusb_device, c_int);
    libusb_get_device_descriptor: fn(*mut libusb_device, *mut libusb_device_descriptor) -> c_int;
    libusb_get_bus_number: fn(*mut libusb_device) -> u8;
    libusb_get_parent: fn(*mut libusb_device) -> *mut libusb_device;
    libusb_open: fn(*mut libusb_device, *mut *mut libusb_device_handle) -> c_int;
    libusb_close: fn(*mut libusb_device_handle);
    libusb_get_device: fn(*mut libusb_device_handle) -> *mut libusb_device;
    libusb_claim_interface: fn(*mut libusb_device_handle, c_int) -> c_int;
    libusb_release_interface: fn(*mut libusb_device_handle, c_int) -> c_int;
    libusb_set_interface_alt_setting: fn(*mut libusb_device_handle, c_int, c_int) -> c_int;
    libusb_kernel_driver_active: fn(*mut libusb_device_handle, c_int) -> c_int;
    libusb_detach_kernel_driver: fn(*mut libusb_device_handle, c_int) -> c_int;
    libusb_attach_kernel_driver: fn(*mut libusb_device_handle, c_int) -> c_int;
    libusb_reset_device: fn(*mut libusb_device_handle) -> c_int;
    libusb_control_transfer: fn(*mut libusb_device_handle, u8, u8, u16, u16, *mut u8, u16, c_uint) -> c_int;
    libusb_bulk_transfer: fn(*mut libusb_device_handle, u8, *mut u8, c_int, *mut c_int, c_uint) -> c_int;
    libusb_get_string_descriptor_ascii: fn(*mut libusb_device_handle, u8, *mut u8, c_int) -> c_int;
    libusb_get_max_iso_packet_size: fn(*mut libusb_device, u8) -> c_int;
    libusb_get_active_config_descriptor: fn(*mut libusb_device, *mut *mut u8) -> c_int;
    libusb_free_config_descriptor: fn(*mut u8);
    libusb_alloc_transfer: fn(c_int) -> *mut libusb_transfer;
    libusb_free_transfer: fn(*mut libusb_transfer);
    libusb_submit_transfer: fn(*mut libusb_transfer) -> c_int;
    libusb_cancel_transfer: fn(*mut libusb_transfer) -> c_int;
    libusb_handle_events_timeout: fn(*mut libusb_context, *mut Timeval) -> c_int;
    libusb_error_name: fn(c_int) -> *const c_char;
}

unsafe impl Sync for Usb {}
unsafe impl Send for Usb {}

static USB: OnceLock<Result<Usb, String>> = OnceLock::new();

/// Devuelve la API de libusb, cargándola la primera vez.
pub fn usb() -> Result<&'static Usb, String> {
    USB.get_or_init(|| unsafe {
        // Primero la libusb del sistema; la incluida en la AppImage es el respaldo.
        let mut candidates: Vec<String> = vec!["libusb-1.0.so.0".into(), "libusb-1.0.so".into()];
        if let Ok(dir) = std::env::var("KINECTCAM_LIBDIR") {
            candidates.push(format!("{dir}/libusb-1.0.so.0"));
        }
        let mut last_err = String::from("no se encontró libusb-1.0");
        for c in candidates {
            let cs = std::ffi::CString::new(c).unwrap();
            let h = dlopen(cs.as_ptr(), RTLD_NOW);
            if !h.is_null() {
                return Usb::load(h);
            }
            let e = dlerror();
            if !e.is_null() {
                last_err = CStr::from_ptr(e).to_string_lossy().into_owned();
            }
        }
        Err(last_err)
    })
    .as_ref()
    .map_err(|e| e.clone())
}

pub fn usb_err(code: c_int) -> String {
    match usb() {
        Ok(u) => unsafe {
            let p = (u.libusb_error_name)(code);
            if p.is_null() {
                format!("error {code}")
            } else {
                CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        },
        Err(_) => format!("error {code}"),
    }
}
