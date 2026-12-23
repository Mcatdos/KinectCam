//! Lienzo de software (píxeles 0x00RRGGBB) con primitivas antialiasadas y
//! texto a partir del atlas de glifos incrustado.

use std::collections::HashMap;

static FONT_DATA: &[u8] = include_bytes!("../assets/font.bin");

pub const BODY: usize = 0;
pub const BOLD: usize = 1;
pub const SMALL: usize = 2;
pub const TITLE: usize = 3;
pub const BIG: usize = 4;

#[derive(Clone, Copy)]
struct Glyph {
    adv: f32,
    left: i32,
    top: i32,
    w: usize,
    h: usize,
    off: usize,
}

pub struct Font {
    pub ascent: i32,
    pub descent: i32,
    pub line_h: i32,
    ascii: [Option<Glyph>; 128],
    extra: HashMap<char, Glyph>,
}

pub struct Fonts {
    fonts: Vec<Font>,
    data: &'static [u8],
}

fn rd_u32(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

impl Fonts {
    pub fn load() -> Fonts {
        let b = FONT_DATA;
        assert_eq!(&b[0..4], b"KFNT");
        let n = rd_u32(b, 4) as usize;
        let mut p = 8;
        let mut fonts = Vec::with_capacity(n);
        for _ in 0..n {
            // rd_u32(b, p) es el tamaño nominal, que no hace falta.
            let ascent = rd_u32(b, p + 4) as i32;
            let descent = rd_u32(b, p + 8) as i32;
            let line_h = rd_u32(b, p + 12) as i32;
            let count = rd_u32(b, p + 16) as usize;
            p += 20;
            let mut f = Font { ascent, descent, line_h, ascii: [None; 128], extra: HashMap::new() };
            for _ in 0..count {
                let cp = rd_u32(b, p);
                let adv = f32::from_bits(rd_u32(b, p + 4));
                let left = i16::from_le_bytes([b[p + 8], b[p + 9]]) as i32;
                let top = i16::from_le_bytes([b[p + 10], b[p + 11]]) as i32;
                let w = u16::from_le_bytes([b[p + 12], b[p + 13]]) as usize;
                let h = u16::from_le_bytes([b[p + 14], b[p + 15]]) as usize;
                let off = rd_u32(b, p + 16) as usize;
                p += 20;
                let g = Glyph { adv, left, top, w, h, off };
                match char::from_u32(cp) {
                    Some(c) if (c as u32) < 128 => f.ascii[c as usize] = Some(g),
                    Some(c) => {
                        f.extra.insert(c, g);
                    }
                    None => {}
                }
            }
            fonts.push(f);
        }
        Fonts { fonts, data: &b[p..] }
    }

    pub fn font(&self, i: usize) -> &Font {
        &self.fonts[i]
    }

    fn glyph(&self, f: usize, c: char) -> Option<Glyph> {
        let font = &self.fonts[f];
        if (c as u32) < 128 {
            font.ascii[c as usize]
        } else {
            font.extra.get(&c).copied().or(font.ascii['?' as usize])
        }
    }

    pub fn width(&self, f: usize, text: &str) -> i32 {
        let w: f32 = text.chars().filter_map(|c| self.glyph(f, c)).map(|g| g.adv).sum();
        w.ceil() as i32
    }

    /// Recorta el texto con «…» para que quepa en `max_w`.
    pub fn ellipsize(&self, f: usize, text: &str, max_w: i32) -> String {
        if self.width(f, text) <= max_w {
            return text.to_string();
        }
        let adv = |c| self.glyph(f, c).map_or(0.0, |g| g.adv);
        let mut w = adv('…');
        let fits = text.chars().take_while(|&c| {
            w += adv(c);
            w <= max_w as f32
        });
        format!("{}…", fits.collect::<String>().trim_end())
    }

    /// Parte el texto en líneas que quepan en `max_w`.
    pub fn wrap<'t>(&self, f: usize, text: &'t str, max_w: i32) -> Vec<&'t str> {
        let adv = |s: &str| -> f32 { s.chars().filter_map(|c| self.glyph(f, c)).map(|g| g.adv).sum() };
        let space = adv(" ");
        let mut lines = Vec::new();
        for para in text.split('\n') {
            let (mut start, mut pos, mut w) = (0, 0, 0.0f32);
            for word in para.split(' ') {
                let ww = adv(word);
                if pos > start && w + space + ww > max_w as f32 {
                    lines.push(&para[start..pos - 1]);
                    start = pos;
                    w = ww;
                } else {
                    w += ww + if pos > start { space } else { 0.0 };
                }
                pos += word.len() + 1;
            }
            lines.push(&para[start..]);
        }
        lines
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        let x0 = self.x.max(o.x);
        let y0 = self.y.max(o.y);
        let x1 = (self.x + self.w).min(o.x + o.w);
        let y1 = (self.y + self.h).min(o.y + o.h);
        Rect::new(x0, y0, (x1 - x0).max(0), (y1 - y0).max(0))
    }
    pub fn inset(&self, d: i32) -> Rect {
        Rect::new(self.x + d, self.y + d, (self.w - 2 * d).max(0), (self.h - 2 * d).max(0))
    }
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
}

#[inline]
pub fn blend(dst: u32, src: u32, a: u32) -> u32 {
    if a >= 255 {
        return src;
    }
    if a == 0 {
        return dst;
    }
    let ia = 255 - a;
    let rb = ((src & 0xff00ff) * a + (dst & 0xff00ff) * ia + 0x800080) >> 8 & 0xff00ff;
    let g = ((src & 0x00ff00) * a + (dst & 0x00ff00) * ia + 0x008000) >> 8 & 0x00ff00;
    rb | g
}

pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    blend(a, b, (t.clamp(0.0, 1.0) * 255.0) as u32)
}

pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
    pub clip: Rect,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Canvas {
        Canvas { w, h, px: vec![0; w * h], clip: Rect::new(0, 0, w as i32, h as i32) }
    }

    pub fn resize(&mut self, w: usize, h: usize) {
        self.w = w;
        self.h = h;
        self.px = vec![0; w * h];
        self.reset_clip();
    }

    pub fn reset_clip(&mut self) {
        self.clip = Rect::new(0, 0, self.w as i32, self.h as i32);
    }

    pub fn set_clip(&mut self, r: Rect) {
        self.clip = r.intersect(&Rect::new(0, 0, self.w as i32, self.h as i32));
    }

    #[inline]
    fn put(&mut self, x: i32, y: i32, c: u32, a: u32) {
        if self.clip.contains(x, y) {
            let i = y as usize * self.w + x as usize;
            self.px[i] = blend(self.px[i], c, a);
        }
    }

    pub fn fill(&mut self, r: Rect, c: u32) {
        let r = r.intersect(&self.clip);
        for y in r.y..r.bottom() {
            let row = y as usize * self.w;
            self.px[row + r.x as usize..row + r.right() as usize].fill(c);
        }
    }

    /// Rectángulo con esquinas redondeadas y bordes suavizados.
    pub fn round_rect(&mut self, r: Rect, radius: i32, c: u32) {
        self.round_rect_a(r, radius, c, 255)
    }

    pub fn round_rect_a(&mut self, r: Rect, radius: i32, c: u32, alpha: u32) {
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        let rad = radius.min(r.w / 2).min(r.h / 2).max(0);
        let radf = rad as f32;
        let cl = r.intersect(&self.clip);
        for y in cl.y..cl.bottom() {
            let in_top = y < r.y + rad;
            let in_bot = y >= r.bottom() - rad;
            if !in_top && !in_bot {
                if alpha >= 255 {
                    let row = y as usize * self.w;
                    self.px[row + cl.x as usize..row + cl.right() as usize].fill(c);
                } else {
                    for x in cl.x..cl.right() {
                        self.put(x, y, c, alpha);
                    }
                }
                continue;
            }
            let cy = if in_top { (r.y + rad) as f32 } else { (r.bottom() - rad) as f32 };
            for x in cl.x..cl.right() {
                let in_left = x < r.x + rad;
                let in_right = x >= r.right() - rad;
                let cov = if in_left || in_right {
                    let cx = if in_left { (r.x + rad) as f32 } else { (r.right() - rad) as f32 };
                    let dx = x as f32 + 0.5 - cx;
                    let dy = y as f32 + 0.5 - cy;
                    let d = (dx * dx + dy * dy).sqrt();
                    (radf - d + 0.5).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                if cov > 0.0 {
                    self.put(x, y, c, (cov * alpha as f32) as u32);
                }
            }
        }
    }

    pub fn round_border(&mut self, r: Rect, radius: i32, border: u32, fill: u32) {
        self.round_rect(r, radius, border);
        self.round_rect(r.inset(1), (radius - 1).max(0), fill);
    }

    pub fn circle(&mut self, cx: f32, cy: f32, rad: f32, c: u32) {
        let x0 = (cx - rad - 1.0).floor() as i32;
        let x1 = (cx + rad + 1.0).ceil() as i32;
        let y0 = (cy - rad - 1.0).floor() as i32;
        let y1 = (cy + rad + 1.0).ceil() as i32;
        for y in y0..y1 {
            for x in x0..x1 {
                let dx = x as f32 + 0.5 - cx;
                let dy = y as f32 + 0.5 - cy;
                let cov = (rad - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.put(x, y, c, (cov * 255.0) as u32);
                }
            }
        }
    }

    /// Triángulo relleno (para flechas), con suavizado por supermuestreo 4×.
    pub fn triangle(&mut self, p: [(f32, f32); 3], c: u32) {
        let minx = p.iter().map(|q| q.0).fold(f32::MAX, f32::min).floor() as i32;
        let maxx = p.iter().map(|q| q.0).fold(f32::MIN, f32::max).ceil() as i32;
        let miny = p.iter().map(|q| q.1).fold(f32::MAX, f32::min).floor() as i32;
        let maxy = p.iter().map(|q| q.1).fold(f32::MIN, f32::max).ceil() as i32;
        let edge = |a: (f32, f32), b: (f32, f32), x: f32, y: f32| (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0);
        let area = edge(p[0], p[1], p[2].0, p[2].1);
        if area.abs() < 0.01 {
            return;
        }
        for y in miny..maxy {
            for x in minx..maxx {
                let mut hits = 0;
                for s in 0..4 {
                    let sx = x as f32 + 0.25 + 0.5 * (s & 1) as f32;
                    let sy = y as f32 + 0.25 + 0.5 * (s >> 1) as f32;
                    let w0 = edge(p[1], p[2], sx, sy) * area.signum();
                    let w1 = edge(p[2], p[0], sx, sy) * area.signum();
                    let w2 = edge(p[0], p[1], sx, sy) * area.signum();
                    if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                        hits += 1;
                    }
                }
                if hits > 0 {
                    self.put(x, y, c, hits * 255 / 4);
                }
            }
        }
    }

    /// Dibuja texto con la línea base en `y`. Devuelve el ancho dibujado.
    pub fn text(&mut self, fonts: &Fonts, f: usize, x: i32, y: i32, text: &str, c: u32) -> i32 {
        let mut pen = x as f32;
        // Fuera de la zona visible (panel desplazado): no recorrer los glifos.
        let font = fonts.font(f);
        if y + font.descent < self.clip.y || y - font.line_h > self.clip.bottom() {
            return fonts.width(f, text);
        }
        for ch in text.chars() {
            let Some(g) = fonts.glyph(f, ch) else { continue };
            let gx = pen.round() as i32 + g.left;
            let gy = y + g.top;
            if g.w > 0 {
                let data = &fonts.data[g.off..g.off + g.w * g.h];
                for row in 0..g.h as i32 {
                    let py = gy + row;
                    if py < self.clip.y || py >= self.clip.bottom() {
                        continue;
                    }
                    for col in 0..g.w as i32 {
                        let a = data[(row as usize) * g.w + col as usize] as u32;
                        if a != 0 {
                            self.put(gx + col, py, c, a);
                        }
                    }
                }
            }
            pen += g.adv;
        }
        (pen - x as f32).ceil() as i32
    }

    /// Texto centrado vertical y horizontalmente en un rectángulo.
    pub fn text_center(&mut self, fonts: &Fonts, f: usize, r: Rect, text: &str, c: u32) {
        let font = fonts.font(f);
        let w = fonts.width(f, text);
        let base = r.y + (r.h + font.ascent - font.descent) / 2 - 1;
        self.text(fonts, f, r.x + (r.w - w) / 2, base, text, c);
    }

    /// Texto centrado verticalmente, alineado a la izquierda.
    pub fn text_left(&mut self, fonts: &Fonts, f: usize, r: Rect, text: &str, c: u32) -> i32 {
        let font = fonts.font(f);
        let base = r.y + (r.h + font.ascent - font.descent) / 2 - 1;
        self.text(fonts, f, r.x, base, text, c)
    }

    pub fn text_right(&mut self, fonts: &Fonts, f: usize, r: Rect, text: &str, c: u32) {
        let font = fonts.font(f);
        let w = fonts.width(f, text);
        let base = r.y + (r.h + font.ascent - font.descent) / 2 - 1;
        self.text(fonts, f, r.right() - w, base, text, c);
    }

    /// Copia una imagen (0x00RRGGBB) en (x, y).
    pub fn blit(&mut self, src: &[u32], sw: usize, sh: usize, x: i32, y: i32) {
        let dst = Rect::new(x, y, sw as i32, sh as i32).intersect(&self.clip);
        for yy in dst.y..dst.bottom() {
            let sy = (yy - y) as usize;
            let sx0 = (dst.x - x) as usize;
            let n = dst.w as usize;
            let drow = yy as usize * self.w + dst.x as usize;
            self.px[drow..drow + n].copy_from_slice(&src[sy * sw + sx0..sy * sw + sx0 + n]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn font_loads_and_draws() {
        let f = Fonts::load();
        assert!(f.width(BODY, "Hola, cámara") > 50);
        let mut c = Canvas::new(200, 40);
        c.text(&f, BODY, 4, 24, "Profundidad ñ ¿?", 0xffffff);
        assert!(c.px.iter().any(|&p| p != 0));
        let text = "uno dos tres cuatro cinco seis siete\n\nocho  nueve";
        let lines = f.wrap(BODY, text, 60);
        assert!(lines.len() > 4 && lines.iter().all(|l| f.width(BODY, l) <= 61), "{lines:?}");
        assert_eq!(lines.join(" ").split_whitespace().count(), 9);
        let e = f.ellipsize(BODY, text, 80);
        assert!(e.ends_with('…') && f.width(BODY, &e) <= 80, "{e}");
    }
    #[test]
    fn blend_math() {
        assert_eq!(blend(0x000000, 0xffffff, 255), 0xffffff);
        assert_eq!(blend(0x000000, 0xffffff, 0), 0x000000);
        let m = blend(0x000000, 0xff00ff, 128);
        assert!((m >> 16) > 120 && (m >> 16) < 136);
    }
}
