//! Tratamiento de imagen sin estado compartido: decodificación de los formatos
//! del Kinect, perfil de color, enfoque, escalado y formatos de salida.

use crate::settings::ColorProfile;

// ───────────────────────── Decodificación ─────────────────────────

/// Interpolación del mosaico Bayer (GRBG) a RGB. Da el mismo resultado que
/// libfreenect, pero calcula cada vecindad por filas completas para que el
/// compilador las vectorice.
#[derive(Default)]
pub struct Debayer {
    /// Medias por fila: vertical, horizontal, diagonal y en cruz.
    v: Vec<u8>,
    h: Vec<u8>,
    d: Vec<u8>,
    c: Vec<u8>,
}

#[inline]
fn avg(a: u8, b: u8) -> u8 {
    ((a as u16 + b as u16) >> 1) as u8
}

/// out[x] = media de los vecinos izquierdo y derecho, reflejando los bordes.
fn side_avg(src: &[u8], out: &mut [u8]) {
    let w = src.len();
    out[0] = src[1];
    out[w - 1] = src[w - 2];
    for ((o, &l), &r) in out[1..w - 1].iter_mut().zip(&src[..w - 2]).zip(&src[2..]) {
        *o = avg(l, r);
    }
}

impl Debayer {
    pub fn run(&mut self, raw: &[u8], w: usize, h: usize, dst: &mut [u8]) {
        for b in [&mut self.v, &mut self.h, &mut self.d, &mut self.c] {
            b.resize(w, 0);
        }
        for (y, out) in dst[..w * h * 3].chunks_exact_mut(w * 3).enumerate() {
            let cur = &raw[y * w..(y + 1) * w];
            let up = if y == 0 { 1 } else { y - 1 };
            let dn = if y == h - 1 { h - 2 } else { y + 1 };
            let (up, dn) = (&raw[up * w..(up + 1) * w], &raw[dn * w..(dn + 1) * w]);
            for ((o, &a), &b) in self.v.iter_mut().zip(up).zip(dn) {
                *o = avg(a, b);
            }
            side_avg(cur, &mut self.h);
            side_avg(&self.v, &mut self.d);
            for ((o, &a), &b) in self.c.iter_mut().zip(&self.h).zip(&self.v) {
                *o = avg(a, b);
            }
            let it = out
                .chunks_exact_mut(6)
                .zip(cur.chunks_exact(2))
                .zip(self.v.chunks_exact(2).zip(self.h.chunks_exact(2)))
                .zip(self.d.chunks_exact(2).zip(self.c.chunks_exact(2)));
            if y & 1 == 0 {
                // G R G R…
                for (((px, k), (v, h)), (d, c)) in it {
                    px.copy_from_slice(&[h[0], k[0], v[0], k[1], c[1], d[1]]);
                }
            } else {
                // B G B G…
                for (((px, k), (v, h)), (d, c)) in it {
                    px.copy_from_slice(&[d[0], c[0], k[0], v[1], k[1], h[1]]);
                }
            }
        }
    }
}

/// UYVY 4:2:2 (BT.601, rango de vídeo) → RGB, en coma fija de 16 bits.
pub fn uyvy_to_rgb(raw: &[u8], w: usize, h: usize, dst: &mut [u8]) {
    let c = |v: i32| (v >> 16).clamp(0, 255) as u8;
    for (s, d) in raw[..w * h * 2].chunks_exact(4).zip(dst.chunks_exact_mut(6)) {
        let (u, v) = (s[0] as i32 - 128, s[2] as i32 - 128);
        let (y1, y2) = ((s[1] as i32 - 16) * 76284, (s[3] as i32 - 16) * 76284);
        let (r, g, b) = (v * 104595, -v * 53281 - u * 25625, u * 132252);
        d.copy_from_slice(&[c(y1 + r), c(y1 + g), c(y1 + b), c(y2 + r), c(y2 + g), c(y2 + b)]);
    }
}

/// Infrarrojo de 10 bits empaquetados → RGB a través de una tabla de 1024 colores.
pub fn decode_ir(raw: &[u8], n: usize, lut: &[[u8; 3]; 1024], dst: &mut [u8]) {
    for (b, d) in raw[..n / 4 * 5].chunks_exact(5).zip(dst.chunks_exact_mut(12)) {
        let b: [usize; 5] = std::array::from_fn(|i| b[i] as usize);
        d[0..3].copy_from_slice(&lut[(b[0] << 2) | (b[1] >> 6)]);
        d[3..6].copy_from_slice(&lut[((b[1] & 0x3f) << 4) | (b[2] >> 4)]);
        d[6..9].copy_from_slice(&lut[((b[2] & 0x0f) << 6) | (b[3] >> 2)]);
        d[9..12].copy_from_slice(&lut[((b[3] & 0x03) << 8) | b[4]]);
    }
}

/// Ocho valores de 11 bits a partir de 11 bytes.
#[inline]
fn unpack11x8(r: &[u8]) -> [usize; 8] {
    let r: [usize; 11] = std::array::from_fn(|i| r[i] as usize);
    let m = 0x7ff;
    [
        (r[0] << 3) | (r[1] >> 5),
        ((r[1] << 6) | (r[2] >> 2)) & m,
        ((r[2] << 9) | (r[3] << 1) | (r[4] >> 7)) & m,
        ((r[4] << 4) | (r[5] >> 4)) & m,
        ((r[5] << 7) | (r[6] >> 1)) & m,
        ((r[6] << 10) | (r[7] << 2) | (r[8] >> 6)) & m,
        ((r[8] << 5) | (r[9] >> 3)) & m,
        ((r[9] << 8) | r[10]) & m,
    ]
}

/// Profundidad de 11 bits empaquetados → RGB a través de una tabla de 2048 colores.
pub fn decode_depth(raw: &[u8], n: usize, lut: &[[u8; 3]; 2048], dst: &mut [u8]) {
    for (b, d) in raw[..n / 8 * 11].chunks_exact(11).zip(dst.chunks_exact_mut(24)) {
        for (px, v) in d.chunks_exact_mut(3).zip(unpack11x8(b)) {
            px.copy_from_slice(&lut[v]);
        }
    }
}

// ───────────────────────── Perfil de color ─────────────────────────

pub struct ColorLuts {
    key: Option<ColorProfile>,
    r: [u8; 256],
    g: [u8; 256],
    b: [u8; 256],
    sepia: [[u8; 3]; 256],
    /// El perfil no cambia ningún valor: no hace falta recorrer la imagen.
    identity: bool,
}

impl ColorLuts {
    pub fn new() -> ColorLuts {
        ColorLuts { key: None, r: [0; 256], g: [0; 256], b: [0; 256], sepia: [[0; 3]; 256], identity: false }
    }

    fn build(&mut self, p: &ColorProfile) {
        if self.key == Some(*p) {
            return;
        }
        self.key = Some(*p);
        let gamma = p.gamma.max(10) as f32 / 100.0;
        let contrast = (p.contrast as f32 / 100.0 * 2.5f32.ln()).exp();
        let bright = p.brightness as f32 / 100.0 * 0.4;
        let t = p.temperature as f32 / 100.0;
        let m = p.tint as f32 / 100.0;
        let gains = [1.0 + 0.22 * t + 0.06 * m, 1.0 - 0.15 * m, 1.0 - 0.22 * t + 0.06 * m];
        for (ch, gain) in gains.iter().enumerate() {
            for v in 0..256 {
                let mut x = (v as f32 / 255.0 * gain).clamp(0.0, 1.0);
                x = x.powf(1.0 / gamma);
                x = (x - 0.5) * contrast + 0.5 + bright;
                let o = (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                match ch {
                    0 => self.r[v] = o,
                    1 => self.g[v] = o,
                    _ => self.b[v] = o,
                }
            }
        }
        for l in 0..256 {
            let t = l as f32 / 255.0;
            let a = [52.0, 30.0, 12.0];
            let b = [255.0, 243.0, 214.0];
            self.sepia[l] = std::array::from_fn(|i| (a[i] + (b[i] - a[i]) * t) as u8);
        }
        self.identity = p.tone == 0
            && p.saturation == 100
            && [&self.r, &self.g, &self.b].iter().all(|t| t.iter().enumerate().all(|(i, &v)| i == v as usize));
    }

    /// Aplica brillo, contraste, gamma, temperatura, saturación y tono en el sitio.
    pub fn apply(&mut self, p: &ColorProfile, rgb: &mut [u8]) {
        self.build(p);
        if self.identity {
            return;
        }
        let sat = p.saturation.clamp(0, 200) * 256 / 100;
        let (lr, lg, lb, sepia) = (&self.r, &self.g, &self.b, &self.sepia);
        let read = |px: &[u8]| (lr[px[0] as usize] as i32, lg[px[1] as usize] as i32, lb[px[2] as usize] as i32);
        let luma = |(r, g, b): (i32, i32, i32)| (77 * r + 150 * g + 29 * b) >> 8;
        let pixels = rgb.chunks_exact_mut(3);
        match p.tone {
            1 => pixels.for_each(|px| {
                let l = luma(read(px));
                px.fill(l as u8);
            }),
            2 => pixels.for_each(|px| {
                let l = luma(read(px));
                px.copy_from_slice(&sepia[l as usize & 255]);
            }),
            _ if sat == 256 => pixels.for_each(|px| {
                let (r, g, b) = read(px);
                px.copy_from_slice(&[r as u8, g as u8, b as u8]);
            }),
            _ => {
                // Tabla de recorte en vez de comparaciones por canal: con sat ≤ 2
                // el resultado siempre está entre -255 y 510.
                let clip: [u8; 1024] = std::array::from_fn(|i| (i as i32 - 256).clamp(0, 255) as u8);
                pixels.for_each(|px| {
                    let c = read(px);
                    let l = luma(c);
                    let f = |v: i32| clip[(l + (((v - l) * sat) >> 8) + 256) as usize & 1023];
                    px.copy_from_slice(&[f(c.0), f(c.1), f(c.2)]);
                })
            }
        }
    }
}

/// Enfoque (máscara de enfoque en cruz) sobre una imagen RGB.
pub fn sharpen(rgb: &mut [u8], tmp: &mut Vec<u8>, w: usize, h: usize, amount: i32) {
    if amount <= 0 || w < 3 || h < 3 {
        return;
    }
    tmp.clear();
    tmp.extend_from_slice(rgb);
    let k = amount * 3; // 0..300 → fuerza/256
    let stride = w * 3;
    for y in 1..h - 1 {
        let row = y * stride;
        for i in row + 3..row + stride - 3 {
            let c = tmp[i] as i32;
            let lap = 4 * c - tmp[i - 3] as i32 - tmp[i + 3] as i32 - tmp[i - stride] as i32 - tmp[i + stride] as i32;
            rgb[i] = (c + ((lap * k) >> 9)).clamp(0, 255) as u8;
        }
    }
}

// ───────────────────────── Escalado ─────────────────────────

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fit {
    Crop,
    Bars,
    Stretch,
}

impl Fit {
    pub fn from_index(i: usize) -> Fit {
        match i {
            1 => Fit::Bars,
            2 => Fit::Stretch,
            _ => Fit::Crop,
        }
    }
}

/// Cómo encajar una imagen `sw`×`sh` en otra `dw`×`dh`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Geometry {
    pub sw: usize,
    pub sh: usize,
    pub dw: usize,
    pub dh: usize,
    pub fit: Fit,
    pub mirror: bool,
    pub flip: bool,
}

/// Reescalador bilineal RGB24. Guarda las tablas de coordenadas entre
/// fotogramas: solo se recalculan cuando cambia la geometría.
#[derive(Default)]
pub struct Resampler {
    geo: Option<Geometry>,
    /// Por columna: posición izquierda, posición derecha y peso (0..256).
    xs: Vec<(u32, u32, u32)>,
    /// Por fila: fila superior, fila inferior y peso (0..256).
    ys: Vec<(u32, u32, u32)>,
    /// Zona ocupada del destino.
    dx0: usize,
    dy0: usize,
    /// Las columnas (o las filas) se corresponden 1:1, sin interpolar.
    int_x: bool,
    int_y: bool,
    tmp: Vec<u32>,
}

fn axis(src: usize, src0: f32, src_len: f32, dst: usize, reverse: bool, scale: u32) -> Vec<(u32, u32, u32)> {
    (0..dst)
        .map(|i| {
            let i = if reverse { dst - 1 - i } else { i };
            let f = (src0 + (i as f32 + 0.5) * src_len / dst as f32 - 0.5).clamp(0.0, src as f32 - 1.0);
            let a = f as u32;
            (a * scale, (a + 1).min(src as u32 - 1) * scale, ((f - a as f32) * 256.0) as u32)
        })
        .collect()
}

impl Resampler {
    fn prepare(&mut self, g: Geometry) {
        if self.geo == Some(g) {
            return;
        }
        self.geo = Some(g);
        let (sw, sh, dw, dh) = (g.sw as f32, g.sh as f32, g.dw as f32, g.dh as f32);
        let (mut sx0, mut sy0, mut sxw, mut syh) = (0.0, 0.0, sw, sh);
        let (mut dxw, mut dyh) = (g.dw, g.dh);
        match g.fit {
            Fit::Stretch => {}
            Fit::Crop => {
                let s = (dw / sw).max(dh / sh);
                (sxw, syh) = (dw / s, dh / s);
                (sx0, sy0) = ((sw - sxw) / 2.0, (sh - syh) / 2.0);
            }
            Fit::Bars => {
                let s = (dw / sw).min(dh / sh);
                dxw = ((sw * s).round() as usize).clamp(1, g.dw);
                dyh = ((sh * s).round() as usize).clamp(1, g.dh);
            }
        }
        (self.dx0, self.dy0) = ((g.dw - dxw) / 2, (g.dh - dyh) / 2);
        self.xs = axis(g.sw, sx0, sxw, dxw, g.mirror, 3);
        self.ys = axis(g.sh, sy0, syh, dyh, g.flip, 1);
        self.int_x = dxw == g.sw && self.xs.iter().all(|x| x.2 == 0);
        self.int_y = self.ys.iter().all(|y| y.2 == 0);
        self.tmp.resize(g.sw * 3, 0);
    }

    pub fn run(&mut self, src: &[u8], dst: &mut [u8], g: Geometry) {
        self.prepare(g);
        let (xs, ys) = (&self.xs, &self.ys);
        if xs.len() != g.dw || ys.len() != g.dh {
            dst[..g.dw * g.dh * 3].fill(0);
        }
        let stride = g.sw * 3;
        let mut last = (u32::MAX, u32::MAX);
        for (y, &(j0, j1, wy)) in ys.iter().enumerate() {
            let o = ((self.dy0 + y) * g.dw + self.dx0) * 3;
            let row = &mut dst[o..o + xs.len() * 3];
            let r0 = &src[j0 as usize * stride..][..stride];
            if self.int_x && self.int_y {
                // Sin escalado: copiar la fila, o darle la vuelta si hay espejo.
                if g.mirror {
                    for (d, s) in row.chunks_exact_mut(3).zip(r0.chunks_exact(3).rev()) {
                        d.copy_from_slice(s);
                    }
                } else {
                    row.copy_from_slice(r0);
                }
                continue;
            }
            // Dos pasadas: mezcla vertical en una fila temporal y luego horizontal.
            if (j0, wy) != last {
                last = (j0, wy);
                let r1 = &src[j1 as usize * stride..][..stride];
                for ((t, &a), &b) in self.tmp.iter_mut().zip(r0).zip(r1) {
                    *t = a as u32 * (256 - wy) + b as u32 * wy;
                }
            }
            let tmp = &self.tmp[..stride];
            for (px, &(a, b, wx)) in row.chunks_exact_mut(3).zip(xs) {
                let ta = &tmp[a as usize..][..3];
                let tb = &tmp[b as usize..][..3];
                let mix = |i: usize| ((ta[i] * (256 - wx) + tb[i] * wx + 32768) >> 16) as u8;
                px.copy_from_slice(&[mix(0), mix(1), mix(2)]);
            }
        }
    }
}

/// RGB24 → 0x00RRGGBB para dibujar en la ventana.
pub fn rgb_to_xrgb(rgb: &[u8], out: &mut [u32]) {
    for (d, s) in out.iter_mut().zip(rgb.chunks_exact(3)) {
        *d = (s[0] as u32) << 16 | (s[1] as u32) << 8 | s[2] as u32;
    }
}

// ───────────────────────── Formatos de salida ─────────────────────────

#[inline]
fn yuv(r: i32, g: i32, b: i32) -> (u8, i32, i32) {
    let y = ((66 * r + 129 * g + 25 * b + 128) >> 8) + 16;
    let u = (-38 * r - 74 * g + 112 * b + 128) >> 8;
    let v = (112 * r - 94 * g - 18 * b + 128) >> 8;
    (y as u8, u, v)
}

pub fn rgb_to_yuyv(rgb: &[u8], w: usize, h: usize, out: &mut [u8]) {
    for (s, d) in rgb[..w * h * 3].chunks_exact(6).zip(out.chunks_exact_mut(4)) {
        let (y0, u0, v0) = yuv(s[0] as i32, s[1] as i32, s[2] as i32);
        let (y1, u1, v1) = yuv(s[3] as i32, s[4] as i32, s[5] as i32);
        d.copy_from_slice(&[y0, (((u0 + u1) >> 1) + 128) as u8, y1, (((v0 + v1) >> 1) + 128) as u8]);
    }
}

/// Requiere ancho y alto pares (todas las resoluciones de salida lo son).
pub fn rgb_to_i420(rgb: &[u8], w: usize, h: usize, out: &mut [u8]) {
    let (yp, rest) = out.split_at_mut(w * h);
    let (up, vp) = rest.split_at_mut(w * h / 4);
    let chroma = up.chunks_exact_mut(w / 2).zip(vp.chunks_exact_mut(w / 2));
    for ((src, ys), (us, vs)) in rgb.chunks_exact(w * 6).zip(yp.chunks_exact_mut(w * 2)).zip(chroma) {
        let (s0, s1) = src.split_at(w * 3);
        let (y0, y1) = ys.split_at_mut(w);
        let luma = y0.chunks_exact_mut(2).zip(y1.chunks_exact_mut(2));
        let color = us.iter_mut().zip(vs.iter_mut());
        for (((a, b), (ya, yb)), (u, v)) in s0.chunks_exact(6).zip(s1.chunks_exact(6)).zip(luma).zip(color) {
            let px = |s: &[u8]| yuv(s[0] as i32, s[1] as i32, s[2] as i32);
            let p = [px(&a[..3]), px(&a[3..]), px(&b[..3]), px(&b[3..])];
            ya.copy_from_slice(&[p[0].0, p[1].0]);
            yb.copy_from_slice(&[p[2].0, p[3].0]);
            *u = ((p.iter().map(|q| q.1).sum::<i32>() >> 2) + 128) as u8;
            *v = ((p.iter().map(|q| q.2).sum::<i32>() >> 2) + 128) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::PRESETS;
    use std::time::Instant;

    // Versiones de la 1.0.0, tal cual, como referencia: las optimizadas deben
    // dar exactamente los mismos píxeles.
    /// Interpolación del mosaico Bayer (GRBG) a RGB. Port de libfreenect.
    fn debayer_ref(raw: &[u8], w: usize, h: usize, dst: &mut [u8]) {
        let mut d = 0usize;
        for y in 0..h {
            let cur = y * w;
            let (prev, next) = if y == 0 {
                (w, w)
            } else if y == h - 1 {
                ((h - 2) * w, (h - 2) * w)
            } else {
                ((y - 1) * w, (y + 1) * w)
            };
            let y_odd = y & 1 == 1;
            let (mut ci, mut pi, mut ni) = (cur, prev, next);
            let mut hvals: u32 = (raw[ci] as u32) << 8;
            ci += 1;
            hvals |= (raw[ci] as u32) << 16;
            let mut vsums: u32 = ((raw[pi] as u32 + raw[ni] as u32) << 7) & 0xff00;
            pi += 1;
            ni += 1;
            vsums |= ((raw[pi] as u32 + raw[ni] as u32) << 15) & 0xff0000;
            for x in 0..w - 1 {
                hvals |= raw[ci] as u32;
                ci += 1;
                vsums |= (raw[pi] as u32 + raw[ni] as u32) >> 1;
                pi += 1;
                ni += 1;
                let hsum = (((hvals >> 16) & 0xff) + (hvals & 0xff)) >> 1;
                let (r, g, b);
                if !y_odd {
                    if x & 1 == 0 {
                        r = hsum;
                        g = (hvals >> 8) & 0xff;
                        b = (vsums >> 8) & 0xff;
                    } else {
                        r = (hvals >> 8) & 0xff;
                        g = (hsum + ((vsums >> 8) & 0xff)) >> 1;
                        b = (((vsums >> 16) & 0xff) + (vsums & 0xff)) >> 1;
                    }
                } else if x & 1 == 0 {
                    r = (((vsums >> 16) & 0xff) + (vsums & 0xff)) >> 1;
                    g = (hsum + ((vsums >> 8) & 0xff)) >> 1;
                    b = (hvals >> 8) & 0xff;
                } else {
                    r = (vsums >> 8) & 0xff;
                    g = (hvals >> 8) & 0xff;
                    b = hsum;
                }
                dst[d] = r as u8;
                dst[d + 1] = g as u8;
                dst[d + 2] = b as u8;
                d += 3;
                hvals <<= 8;
                vsums <<= 8;
            }
            // última columna: se refleja la penúltima
            hvals |= (hvals >> 16) & 0xff;
            vsums |= (vsums >> 16) & 0xff;
            let hsum = hvals & 0xff;
            let x = w - 1;
            let (r, g, b);
            if !y_odd {
                if x & 1 == 0 {
                    r = hsum;
                    g = (hvals >> 8) & 0xff;
                    b = (vsums >> 8) & 0xff;
                } else {
                    r = (hvals >> 8) & 0xff;
                    g = (hsum + ((vsums >> 8) & 0xff)) >> 1;
                    b = vsums & 0xff;
                }
            } else if x & 1 == 0 {
                r = vsums & 0xff;
                g = (hsum + ((vsums >> 8) & 0xff)) >> 1;
                b = (hvals >> 8) & 0xff;
            } else {
                r = (vsums >> 8) & 0xff;
                g = (hvals >> 8) & 0xff;
                b = hsum;
            }
            dst[d] = r as u8;
            dst[d + 1] = g as u8;
            dst[d + 2] = b as u8;
            d += 3;
        }
    }


    #[allow(clippy::too_many_arguments)]
    fn resample_ref(src: &[u8], sw: usize, sh: usize, dst: &mut [u8], dw: usize, dh: usize, fit: Fit, mirror: bool, flip: bool) {
        let (sw_f, sh_f, dw_f, dh_f) = (sw as f32, sh as f32, dw as f32, dh as f32);
        // rectángulo de origen visible y rectángulo de destino ocupado
        let (mut sx0, mut sy0, mut sxw, mut syh) = (0.0, 0.0, sw_f, sh_f);
        let (mut dx0, mut dy0, mut dxw, mut dyh) = (0usize, 0usize, dw, dh);
        match fit {
            Fit::Stretch => {}
            Fit::Crop => {
                let s = (dw_f / sw_f).max(dh_f / sh_f);
                sxw = dw_f / s;
                syh = dh_f / s;
                sx0 = (sw_f - sxw) / 2.0;
                sy0 = (sh_f - syh) / 2.0;
            }
            Fit::Bars => {
                let s = (dw_f / sw_f).min(dh_f / sh_f);
                dxw = ((sw_f * s).round() as usize).clamp(1, dw);
                dyh = ((sh_f * s).round() as usize).clamp(1, dh);
                dx0 = (dw - dxw) / 2;
                dy0 = (dh - dyh) / 2;
            }
        }
        if dxw != dw || dyh != dh {
            dst[..dw * dh * 3].fill(0);
        }
        let same = sw == dxw && sh == dyh && sx0 == 0.0 && sy0 == 0.0 && sxw == sw_f && syh == sh_f;
        if same && !mirror && !flip && dx0 == 0 && dy0 == 0 && dw == sw {
            dst[..sw * sh * 3].copy_from_slice(&src[..sw * sh * 3]);
            return;
        }
        // tablas de columnas: índice de origen y peso (0..256)
        let xs: Vec<(usize, usize, u32)> = (0..dxw)
            .map(|x| {
                let xx = if mirror { dxw - 1 - x } else { x };
                let fx = (sx0 + (xx as f32 + 0.5) * sxw / dxw as f32 - 0.5).clamp(0.0, sw_f - 1.0);
                let i0 = fx as usize;
                let i1 = (i0 + 1).min(sw - 1);
                (i0 * 3, i1 * 3, ((fx - i0 as f32) * 256.0) as u32)
            })
            .collect();
        // Dos pasadas por fila: mezcla vertical en una fila temporal y luego horizontal.
        let mut tmp = vec![0u32; sw * 3];
        let mut last_key = (usize::MAX, u32::MAX);
        for y in 0..dyh {
            let yy = if flip { dyh - 1 - y } else { y };
            let fy = (sy0 + (yy as f32 + 0.5) * syh / dyh as f32 - 0.5).clamp(0.0, sh_f - 1.0);
            let j0 = fy as usize;
            let j1 = (j0 + 1).min(sh - 1);
            let wy = ((fy - j0 as f32) * 256.0) as u32;
            if (j0, wy) != last_key {
                last_key = (j0, wy);
                let r0 = &src[j0 * sw * 3..(j0 + 1) * sw * 3];
                let r1 = &src[j1 * sw * 3..(j1 + 1) * sw * 3];
                for ((t, &a), &b) in tmp.iter_mut().zip(r0).zip(r1) {
                    *t = a as u32 * (256 - wy) + b as u32 * wy;
                }
            }
            let drow = &mut dst[((dy0 + y) * dw + dx0) * 3..((dy0 + y) * dw + dx0 + dxw) * 3];
            for (px, &(a, b, wx)) in drow.chunks_exact_mut(3).zip(xs.iter()) {
                let iw = 256 - wx;
                let ta = &tmp[a..a + 3];
                let tb = &tmp[b..b + 3];
                px[0] = ((ta[0] * iw + tb[0] * wx + 32768) >> 16) as u8;
                px[1] = ((ta[1] * iw + tb[1] * wx + 32768) >> 16) as u8;
                px[2] = ((ta[2] * iw + tb[2] * wx + 32768) >> 16) as u8;
            }
        }
    }

    fn yuyv_ref(rgb: &[u8], w: usize, h: usize, out: &mut [u8]) {
        for (i, (src, dst)) in rgb.chunks_exact(6).zip(out.chunks_exact_mut(4)).enumerate() {
            if i >= w * h / 2 {
                break;
            }
            let (y0, u0, v0) = yuv(src[0] as i32, src[1] as i32, src[2] as i32);
            let (y1, u1, v1) = yuv(src[3] as i32, src[4] as i32, src[5] as i32);
            dst[0] = y0;
            dst[1] = (((u0 + u1) >> 1) + 128).clamp(0, 255) as u8;
            dst[2] = y1;
            dst[3] = (((v0 + v1) >> 1) + 128).clamp(0, 255) as u8;
        }
    }

    fn i420_ref(rgb: &[u8], w: usize, h: usize, out: &mut [u8]) {
        let (yp, rest) = out.split_at_mut(w * h);
        let (up, vp) = rest.split_at_mut(w * h / 4);
        for y in (0..h).step_by(2) {
            for x in (0..w).step_by(2) {
                let (mut su, mut sv) = (0, 0);
                for (dy, dx) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                    let (yy, xx) = ((y + dy).min(h - 1), (x + dx).min(w - 1));
                    let i = (yy * w + xx) * 3;
                    let (l, u, v) = yuv(rgb[i] as i32, rgb[i + 1] as i32, rgb[i + 2] as i32);
                    yp[yy * w + xx] = l;
                    su += u;
                    sv += v;
                }
                let ci = (y / 2) * (w / 2) + x / 2;
                if ci < up.len() {
                    up[ci] = ((su >> 2) + 128).clamp(0, 255) as u8;
                    vp[ci] = ((sv >> 2) + 128).clamp(0, 255) as u8;
                }
            }
        }
    }


    fn apply_ref(luts: &ColorLuts, p: &ColorProfile, rgb: &mut [u8]) {
        let sat = (p.saturation.clamp(0, 200) * 256 / 100) as i32;
        let simple = p.tone == 0 && sat == 256;
        for px in rgb.chunks_exact_mut(3) {
            let r = luts.r[px[0] as usize] as i32;
            let g = luts.g[px[1] as usize] as i32;
            let b = luts.b[px[2] as usize] as i32;
            if simple {
                px[0] = r as u8;
                px[1] = g as u8;
                px[2] = b as u8;
                continue;
            }
            let l = (77 * r + 150 * g + 29 * b) >> 8;
            match p.tone {
                1 => {
                    px[0] = l as u8;
                    px[1] = l as u8;
                    px[2] = l as u8;
                }
                2 => px.copy_from_slice(&luts.sepia[l.clamp(0, 255) as usize]),
                _ => {
                    px[0] = (l + (((r - l) * sat) >> 8)).clamp(0, 255) as u8;
                    px[1] = (l + (((g - l) * sat) >> 8)).clamp(0, 255) as u8;
                    px[2] = (l + (((b - l) * sat) >> 8)).clamp(0, 255) as u8;
                }
            }
        }
    }

    fn noise(n: usize) -> Vec<u8> {
        let mut s = 12345u32;
        (0..n)
            .map(|_| {
                s = s.wrapping_mul(1664525).wrapping_add(1013904223);
                (s >> 24) as u8
            })
            .collect()
    }

    #[test]
    fn debayer_matches_reference() {
        for (w, h) in [(8, 6), (640, 480), (1280, 1024)] {
            let raw = noise(w * h);
            let (mut a, mut b) = (vec![0u8; w * h * 3], vec![0u8; w * h * 3]);
            debayer_ref(&raw, w, h, &mut a);
            Debayer::default().run(&raw, w, h, &mut b);
            assert!(a == b, "{w}x{h}");
        }
    }

    #[test]
    fn debayer_red_pixel() {
        // GRBG: fila par G R G R…, fila impar B G B G…
        let (w, h) = (8, 8);
        let raw: Vec<u8> = (0..w * h).map(|i| if (i / w) % 2 == 0 && i % 2 == 1 { 200 } else { 0 }).collect();
        let mut rgb = vec![0u8; w * h * 3];
        Debayer::default().run(&raw, w, h, &mut rgb);
        assert_eq!(&rgb[(2 * w + 3) * 3..][..3], &[200, 0, 0]);
    }

    #[test]
    fn resample_matches_reference() {
        let mut r = Resampler::default();
        for (sw, sh, dw, dh) in [(640, 480, 640, 480), (640, 488, 640, 480), (640, 480, 1280, 720), (1280, 1024, 640, 360), (640, 480, 629, 472)] {
            let src = noise(sw * sh * 3);
            for fit in [Fit::Crop, Fit::Bars, Fit::Stretch] {
                for (mirror, flip) in [(false, false), (true, false), (false, true), (true, true)] {
                    let (mut a, mut b) = (vec![7u8; dw * dh * 3], vec![9u8; dw * dh * 3]);
                    resample_ref(&src, sw, sh, &mut a, dw, dh, fit, mirror, flip);
                    r.run(&src, &mut b, Geometry { sw, sh, dw, dh, fit, mirror, flip });
                    assert!(a == b, "{sw}x{sh} → {dw}x{dh} {fit:?} espejo={mirror} volteo={flip}");
                }
            }
        }
    }

    #[test]
    fn output_formats_match_reference() {
        let (w, h) = (640, 360);
        let rgb = noise(w * h * 3);
        let (mut a, mut b) = (vec![0u8; w * h * 2], vec![0u8; w * h * 2]);
        yuyv_ref(&rgb, w, h, &mut a);
        rgb_to_yuyv(&rgb, w, h, &mut b);
        assert!(a == b);
        let (mut a, mut b) = (vec![0u8; w * h * 3 / 2], vec![0u8; w * h * 3 / 2]);
        i420_ref(&rgb, w, h, &mut a);
        rgb_to_i420(&rgb, w, h, &mut b);
        assert!(a == b);
    }

    #[test]
    fn yuv_known_colors() {
        let mut out = [0u8; 4];
        rgb_to_yuyv(&[255; 6], 2, 1, &mut out);
        assert_eq!(out[0], 235);
        rgb_to_yuyv(&[0; 6], 2, 1, &mut out);
        assert_eq!(out, [16, 128, 16, 128]);
        let mut rgb = [0u8; 6];
        uyvy_to_rgb(&[128, 235, 128, 16], 2, 1, &mut rgb);
        assert!(rgb[..3].iter().all(|&v| v >= 254) && rgb[3..] == [0, 0, 0], "{rgb:?}");
    }

    fn pack(vals: &[usize], bits: usize) -> Vec<u8> {
        let all = vals.iter().fold(0u128, |a, &v| a << bits | v as u128);
        (0..vals.len() * bits / 8).rev().map(|i| (all >> (i * 8)) as u8).collect()
    }

    #[test]
    fn packed_formats() {
        let v = [0, 2047, 1024, 1, 777, 1500, 3, 2000];
        assert_eq!(unpack11x8(&pack(&v, 11)), v);
        let v = [0usize, 1023, 512, 7];
        let lut: [[u8; 3]; 1024] = std::array::from_fn(|i| [(i >> 2) as u8, (i & 3) as u8, 0]);
        let mut rgb = [0u8; 12];
        decode_ir(&pack(&v, 10), 4, &lut, &mut rgb);
        for (px, v) in rgb.chunks(3).zip(v) {
            assert_eq!((px[0] as usize) << 2 | px[1] as usize, v);
        }
    }

    #[test]
    fn color_profile() {
        let mut l = ColorLuts::new();
        let p = ColorProfile { sharpness: 0, ..PRESETS[0].1 };
        let orig = noise(768);
        let mut px = orig.clone();
        l.apply(&p, &mut px);
        assert_eq!(px, orig);
        assert!(l.identity);
        l.apply(&ColorProfile { tone: 1, ..p }, &mut px);
        assert!(!l.identity && px.chunks(3).all(|c| c[0] == c[1] && c[1] == c[2]));
        // Todos los perfiles, y los extremos de saturación, contra la referencia.
        let extremes = [0, 1, 199, 200].map(|saturation| ColorProfile { saturation, contrast: 100, temperature: 100, ..p });
        for p in PRESETS.iter().map(|x| x.1).chain(extremes) {
            let src = noise(300_000);
            let (mut a, mut b) = (src.clone(), src);
            l.apply(&p, &mut b);
            apply_ref(&l, &p, &mut a);
            assert!(a == b, "{p:?}");
        }
    }

    /// Coste por fotograma frente a la 1.0.0:
    /// cargo test --release -- --ignored --nocapture coste
    #[test]
    #[ignore]
    fn coste() {
        fn ms(mut f: impl FnMut()) -> f64 {
            f();
            let t = Instant::now();
            for _ in 0..100 {
                f();
            }
            t.elapsed().as_secs_f64() * 10.0
        }
        let (w, h) = (640, 480);
        let raw = noise(w * h);
        let mut rgb = vec![0u8; w * h * 3];
        let mut out = vec![0u8; 1280 * 720 * 3];
        let mut d = Debayer::default();
        println!("debayer        {:.2} → {:.2} ms", ms(|| debayer_ref(&raw, w, h, &mut rgb)), ms(|| d.run(&raw, w, h, &mut rgb)));
        for (n, dw, dh) in [("espejo 640×480", 640, 480), ("a 1280×720    ", 1280, 720)] {
            let mut r = Resampler::default();
            let g = Geometry { sw: w, sh: h, dw, dh, fit: Fit::Crop, mirror: true, flip: false };
            println!("{n} {:.2} → {:.2} ms", ms(|| resample_ref(&rgb, w, h, &mut out, dw, dh, Fit::Crop, true, false)), ms(|| r.run(&rgb, &mut out, g)));
        }
        let mut y = vec![0u8; w * h * 2];
        println!("yuyv           {:.2} → {:.2} ms", ms(|| yuyv_ref(&rgb, w, h, &mut y)), ms(|| rgb_to_yuyv(&rgb, w, h, &mut y)));
        println!("i420           {:.2} → {:.2} ms", ms(|| i420_ref(&rgb, w, h, &mut y)), ms(|| rgb_to_i420(&rgb, w, h, &mut y)));
        let mut l = ColorLuts::new();
        for (n, i) in [("natural", 0), ("vívido ", 1), ("sepia  ", 7)] {
            let p = PRESETS[i].1;
            l.build(&p);
            let mut img = noise(w * h * 3);
            let old = ms(|| apply_ref(&l, &p, &mut img));
            let mut img = noise(w * h * 3);
            println!("color {n}  {old:.2} → {:.2} ms", ms(|| l.apply(&p, &mut img)));
        }
        let mut t = Vec::new();
        println!("nitidez        {:.2} ms", ms(|| sharpen(&mut rgb, &mut t, w, h, 15)));
    }
}
