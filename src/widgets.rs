//! Controles de la interfaz (modo inmediato): botones, deslizadores, listas…

use crate::canvas::{self, Canvas, Fonts, Rect, BODY, BOLD, SMALL};

// ─────────────────────────────── Tema ───────────────────────────────

pub const BG: u32 = 0x0f1115;
pub const PANEL: u32 = 0x171a20;
pub const CARD: u32 = 0x1f232b;
pub const CARD_HI: u32 = 0x2a2f39;
pub const BORDER: u32 = 0x2c313c;
pub const TEXT: u32 = 0xe9ecf2;
pub const MUTED: u32 = 0x9aa3b2;
pub const DIM: u32 = 0x687182;
pub const ACCENT: u32 = 0x52b043;
pub const ACCENT_HI: u32 = 0x66c457;
pub const WARN: u32 = 0xe3a33a;
pub const ERR: u32 = 0xe5534b;

pub fn id(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

// ─────────────────────────── Estado de interacción ───────────────────────────

#[derive(Default)]
pub struct Input {
    pub mx: i32,
    pub my: i32,
    pub down: bool,
    pub pressed: bool,
    pub released: bool,
    pub wheel: i32,
    pub consumed: bool,
}

pub struct Popup {
    pub id: u64,
    pub rect: Rect,
    pub items: Vec<String>,
    pub selected: usize,
    pub item_h: i32,
}

#[derive(Default)]
pub struct UiState {
    pub active: Option<u64>,
    pub popup: Option<Popup>,
    pub popup_result: Option<(u64, usize)>,
    pub scroll: i32,
    pub content_h: i32,
    pub tilt_drag: Option<i32>,
}

pub struct Ui<'a> {
    pub c: &'a mut Canvas,
    pub f: &'a Fonts,
    pub inp: &'a mut Input,
    pub st: &'a mut UiState,
    pub hit: Rect,
}

/// Cursor vertical para colocar widgets en una columna.
pub struct Col {
    pub x: i32,
    pub y: i32,
    pub w: i32,
}

impl Col {
    pub fn take(&mut self, h: i32) -> Rect {
        let r = Rect::new(self.x, self.y, self.w, h);
        self.y += h;
        r
    }
    pub fn gap(&mut self, h: i32) {
        self.y += h;
    }
}

impl<'a> Ui<'a> {
    pub fn hover(&self, r: Rect) -> bool {
        r.contains(self.inp.mx, self.inp.my) && self.hit.contains(self.inp.mx, self.inp.my)
    }

    pub fn click(&mut self, r: Rect) -> bool {
        if self.inp.pressed && !self.inp.consumed && self.hover(r) {
            self.inp.consumed = true;
            true
        } else {
            false
        }
    }

    pub fn section(&mut self, col: &mut Col, title: &str) {
        col.gap(6);
        let r = col.take(28);
        self.c.fill(Rect::new(r.x, r.y, r.w, 1), BORDER);
        self.c.text_left(self.f, SMALL, Rect::new(r.x, r.y + 6, r.w, 22), &title.to_uppercase(), MUTED);
        col.gap(4);
    }

    pub fn label(&mut self, col: &mut Col, text: &str, color: u32) {
        for line in self.f.wrap(BODY, text, col.w) {
            let r = col.take(19);
            self.c.text_left(self.f, BODY, r, line, color);
        }
    }

    pub fn small(&mut self, col: &mut Col, text: &str, color: u32) {
        for line in self.f.wrap(SMALL, text, col.w) {
            let r = col.take(17);
            self.c.text_left(self.f, SMALL, r, line, color);
        }
    }

    pub fn button_rect(&mut self, r: Rect, text: &str, primary: bool, enabled: bool) -> bool {
        let hov = enabled && self.hover(r);
        let (bg, fg) = if !enabled {
            (CARD, DIM)
        } else if primary {
            (if hov { ACCENT_HI } else { ACCENT }, 0x0b1a08)
        } else {
            (if hov { CARD_HI } else { CARD }, TEXT)
        };
        if primary || !enabled {
            self.c.round_rect(r, 7, bg);
        } else {
            self.c.round_border(r, 7, if hov { 0x3a4150 } else { BORDER }, bg);
        }
        let t = self.f.ellipsize(BOLD, text, r.w - 12);
        self.c.text_center(self.f, BOLD, r, &t, fg);
        enabled && self.click(r)
    }

    pub fn button(&mut self, col: &mut Col, text: &str, primary: bool, enabled: bool) -> bool {
        let r = col.take(34);
        col.gap(6);
        self.button_rect(r, text, primary, enabled)
    }

    pub fn segmented(&mut self, col: &mut Col, options: &[&str], selected: usize) -> Option<usize> {
        let r = col.take(34);
        col.gap(8);
        self.c.round_rect(r, 8, CARD);
        let n = options.len() as i32;
        let mut out = None;
        for (i, opt) in options.iter().enumerate() {
            let x0 = r.x + 3 + (r.w - 6) * i as i32 / n;
            let x1 = r.x + 3 + (r.w - 6) * (i as i32 + 1) / n;
            let seg = Rect::new(x0, r.y + 3, x1 - x0, r.h - 6);
            let hov = self.hover(seg);
            if i == selected {
                self.c.round_rect(seg, 6, ACCENT);
            } else if hov {
                self.c.round_rect(seg, 6, CARD_HI);
            }
            let t = self.f.ellipsize(BOLD, opt, seg.w - 6);
            self.c.text_center(self.f, BOLD, seg, &t, if i == selected { 0x0b1a08 } else { TEXT });
            if self.click(seg) && i != selected {
                out = Some(i);
            }
        }
        out
    }

    pub fn chips(&mut self, col: &mut Col, options: &[&str], selected: Option<usize>, cols: usize) -> Option<usize> {
        let mut out = None;
        let rows = options.len().div_ceil(cols);
        let gap = 6;
        let cw = (col.w - gap * (cols as i32 - 1)) / cols as i32;
        for row in 0..rows {
            let r = col.take(30);
            for c in 0..cols {
                let i = row * cols + c;
                if i >= options.len() {
                    break;
                }
                let cr = Rect::new(r.x + c as i32 * (cw + gap), r.y, cw, r.h);
                let sel = selected == Some(i);
                let hov = self.hover(cr);
                if sel {
                    self.c.round_rect(cr, 7, ACCENT);
                } else {
                    self.c.round_border(cr, 7, if hov { 0x3a4150 } else { BORDER }, if hov { CARD_HI } else { CARD });
                }
                let t = self.f.ellipsize(BODY, options[i], cw - 8);
                self.c.text_center(self.f, if sel { BOLD } else { BODY }, cr, &t, if sel { 0x0b1a08 } else { TEXT });
                if self.click(cr) {
                    out = Some(i);
                }
            }
            col.gap(gap);
        }
        col.gap(2);
        out
    }

    pub fn slider_rect(&mut self, r: Rect, key: &str, value: i32, min: i32, max: i32, enabled: bool) -> Option<i32> {
        let wid = id(key);
        let track = Rect::new(r.x + 8, r.y + r.h / 2 - 2, r.w - 16, 4);
        let span = (max - min).max(1);
        let t = (value - min) as f32 / span as f32;
        let kx = track.x as f32 + t * track.w as f32;
        let hov = enabled && self.hover(r);
        if enabled && self.inp.pressed && !self.inp.consumed && hov {
            self.inp.consumed = true;
            self.st.active = Some(wid);
        }
        let active = self.st.active == Some(wid);
        self.c.round_rect(track, 2, CARD_HI);
        let zero_t = if min < 0 && max > 0 { (-min) as f32 / span as f32 } else { 0.0 };
        let zx = track.x as f32 + zero_t * track.w as f32;
        let (a, b) = if kx >= zx { (zx, kx) } else { (kx, zx) };
        self.c.round_rect(Rect::new(a as i32, track.y, (b - a).ceil() as i32 + 1, 4), 2, if enabled { ACCENT } else { DIM });
        let kr = if active { 9.0 } else if hov { 8.0 } else { 7.0 };
        self.c.circle(kx, track.y as f32 + 2.0, kr, if enabled { TEXT } else { DIM });
        if active && self.inp.down {
            let nt = ((self.inp.mx - track.x) as f32 / track.w as f32).clamp(0.0, 1.0);
            let nv = min + (nt * span as f32).round() as i32;
            if nv != value {
                return Some(nv);
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    pub fn slider(&mut self, col: &mut Col, key: &str, label: &str, value: i32, min: i32, max: i32, fmt: &dyn Fn(i32) -> String, enabled: bool) -> Option<i32> {
        let lr = col.take(20);
        self.c.text_left(self.f, BODY, lr, label, if enabled { TEXT } else { DIM });
        self.c.text_right(self.f, BOLD, lr, &fmt(value), if enabled { MUTED } else { DIM });
        let r = col.take(24);
        col.gap(6);
        self.slider_rect(r, key, value, min, max, enabled)
    }

    pub fn toggle(&mut self, col: &mut Col, label: &str, value: bool, enabled: bool) -> Option<bool> {
        let r = col.take(30);
        col.gap(2);
        let sw = Rect::new(r.right() - 40, r.y + 6, 40, 20);
        let hov = enabled && self.hover(r);
        let t = self.f.ellipsize(BODY, label, r.w - 52);
        self.c.text_left(self.f, BODY, Rect::new(r.x, r.y, r.w - 50, r.h), &t, if enabled { TEXT } else { DIM });
        let bg = if !enabled {
            CARD
        } else if value {
            if hov { ACCENT_HI } else { ACCENT }
        } else if hov {
            0x3a4150
        } else {
            CARD_HI
        };
        self.c.round_rect(sw, 10, bg);
        let kx = if value { sw.right() - 10 } else { sw.x + 10 };
        self.c.circle(kx as f32, sw.y as f32 + 10.0, 7.0, if enabled { 0xffffff } else { DIM });
        if enabled && self.click(r) {
            Some(!value)
        } else {
            None
        }
    }

    pub fn dropdown(&mut self, col: &mut Col, key: &str, label: &str, items: &[String], selected: usize) -> Option<usize> {
        if !label.is_empty() {
            let lr = col.take(20);
            self.c.text_left(self.f, BODY, lr, label, TEXT);
        }
        let r = col.take(34);
        col.gap(8);
        self.dropdown_rect(r, key, items, selected)
    }

    pub fn dropdown_rect(&mut self, r: Rect, key: &str, items: &[String], selected: usize) -> Option<usize> {
        let wid = id(key);
        if let Some((pid, idx)) = self.st.popup_result {
            if pid == wid {
                self.st.popup_result = None;
                return Some(idx);
            }
        }
        let open = self.st.popup.as_ref().map(|p| p.id == wid).unwrap_or(false);
        let hov = self.hover(r);
        self.c.round_border(r, 7, if open { ACCENT } else if hov { 0x3a4150 } else { BORDER }, if hov { CARD_HI } else { CARD });
        let text = items.get(selected).cloned().unwrap_or_default();
        let t = self.f.ellipsize(BODY, &text, r.w - 40);
        self.c.text_left(self.f, BODY, Rect::new(r.x + 12, r.y, r.w - 40, r.h), &t, TEXT);
        let (cx, cy) = (r.right() as f32 - 18.0, r.y as f32 + r.h as f32 / 2.0);
        self.c.triangle([(cx - 5.0, cy - 2.5), (cx + 5.0, cy - 2.5), (cx, cy + 3.5)], MUTED);
        if self.click(r) {
            let item_h = 30;
            let h = (items.len() as i32 * item_h + 8).min(360);
            let below = r.bottom() + 4;
            let y = if below + h > self.c.h as i32 - 8 { (r.y - 4 - h).max(8) } else { below };
            self.st.popup = Some(Popup {
                id: wid,
                rect: Rect::new(r.x, y, r.w, h),
                items: items.to_vec(),
                selected,
                item_h,
            });
        }
        None
    }
}

pub fn draw_popup(c: &mut Canvas, f: &Fonts, p: &Popup, mx: i32, my: i32) {
    c.reset_clip();
    let shadow = Rect::new(p.rect.x - 2, p.rect.y + 2, p.rect.w + 4, p.rect.h + 4);
    c.round_rect_a(shadow, 10, 0x000000, 120);
    c.round_border(p.rect, 8, 0x3a4150, 0x232831);
    c.set_clip(p.rect.inset(4));
    for (i, item) in p.items.iter().enumerate() {
        let r = Rect::new(p.rect.x + 4, p.rect.y + 4 + i as i32 * p.item_h, p.rect.w - 8, p.item_h);
        let hov = r.contains(mx, my);
        if i == p.selected {
            c.round_rect(r, 6, 0x2f4a2a);
        } else if hov {
            c.round_rect(r, 6, CARD_HI);
        }
        let t = f.ellipsize(BODY, item, r.w - 20);
        c.text_left(f, BODY, Rect::new(r.x + 10, r.y, r.w - 20, r.h), &t, if i == p.selected { ACCENT_HI } else { TEXT });
    }
    c.reset_clip();
}

pub fn arrow(c: &mut Canvas, r: Rect, up: bool, color: u32) {
    let cx = r.x as f32 + r.w as f32 / 2.0;
    let cy = r.y as f32 + r.h as f32 / 2.0;
    let d = if up { -1.0 } else { 1.0 };
    c.triangle([(cx - 7.0, cy - 3.5 * d), (cx + 7.0, cy - 3.5 * d), (cx, cy + 4.5 * d)], color);
}

/// Pinta las esquinas exteriores de un rectángulo redondeado con el color de fondo.
pub fn round_corners(c: &mut Canvas, r: Rect, rad: i32, bg: u32) {
    let radf = rad as f32;
    for (cx, cy, x0, y0) in [
        (r.x + rad, r.y + rad, r.x, r.y),
        (r.right() - rad, r.y + rad, r.right() - rad, r.y),
        (r.x + rad, r.bottom() - rad, r.x, r.bottom() - rad),
        (r.right() - rad, r.bottom() - rad, r.right() - rad, r.bottom() - rad),
    ] {
        for y in y0..y0 + rad {
            for x in x0..x0 + rad {
                if x < 0 || y < 0 || x >= c.w as i32 || y >= c.h as i32 {
                    continue;
                }
                let dx = x as f32 + 0.5 - cx as f32;
                let dy = y as f32 + 0.5 - cy as f32;
                let cov = ((dx * dx + dy * dy).sqrt() - radf + 0.5).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let i = y as usize * c.w + x as usize;
                    c.px[i] = canvas::blend(c.px[i], bg, (cov * 255.0) as u32);
                }
            }
        }
    }
}
