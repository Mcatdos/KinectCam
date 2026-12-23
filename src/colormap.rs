//! Paletas de color para profundidad e infrarrojo.

fn lerp_table(table: &[[u8; 3]], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0) * (table.len() - 1) as f32;
    let i = (t as usize).min(table.len() - 2);
    let f = t - i as f32;
    let a = table[i];
    let b = table[i + 1];
    [
        (a[0] as f32 + (b[0] as f32 - a[0] as f32) * f + 0.5) as u8,
        (a[1] as f32 + (b[1] as f32 - a[1] as f32) * f + 0.5) as u8,
        (a[2] as f32 + (b[2] as f32 - a[2] as f32) * f + 0.5) as u8,
    ]
}

const INFERNO: [[u8; 3]; 9] = [
    [0, 0, 4], [31, 12, 72], [85, 15, 109], [136, 34, 106], [186, 54, 85],
    [227, 89, 51], [249, 140, 10], [249, 201, 50], [252, 255, 164],
];
const VIRIDIS: [[u8; 3]; 9] = [
    [68, 1, 84], [72, 40, 120], [62, 74, 137], [49, 104, 142], [38, 130, 142],
    [31, 158, 137], [53, 183, 121], [109, 205, 89], [253, 231, 37],
];
const OCEAN: [[u8; 3]; 6] = [
    [8, 16, 48], [16, 48, 112], [24, 96, 160], [40, 152, 196], [120, 210, 220], [230, 250, 245],
];
const NIGHT: [[u8; 3]; 4] = [[0, 8, 0], [10, 90, 20], [80, 220, 90], [220, 255, 220]];
const AMBER: [[u8; 3]; 4] = [[8, 4, 0], [110, 52, 0], [240, 150, 20], [255, 236, 190]];

#[allow(clippy::excessive_precision)] // coeficientes tal como se publicaron
/// Aproximación polinómica de la paleta Turbo (Google, Apache-2.0).
fn turbo(t: f32) -> [u8; 3] {
    let x = t.clamp(0.0, 1.0);
    let r = 0.13572138 + x * (4.61539260 + x * (-42.66032258 + x * (132.13108234 + x * (-152.94239396 + x * 59.28637943))));
    let g = 0.09140261 + x * (2.19418839 + x * (4.84296658 + x * (-14.18503333 + x * (4.27729857 + x * 2.82956604))));
    let b = 0.10667330 + x * (12.64194608 + x * (-60.58204836 + x * (110.36276771 + x * (-89.90310912 + x * 27.34824973))));
    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    [c(r), c(g), c(b)]
}

/// Color de profundidad: t=0 cerca, t=1 lejos.
pub fn depth_color(palette: usize, t: f32) -> [u8; 3] {
    match palette {
        0 => turbo(0.95 - 0.9 * t), // cerca = rojo, lejos = azul
        1 => {
            let v = ((1.0 - t) * 235.0 + 20.0) as u8;
            [v, v, v]
        }
        2 => lerp_table(&INFERNO, 1.0 - t * 0.9),
        3 => lerp_table(&VIRIDIS, 1.0 - t),
        _ => lerp_table(&OCEAN, 1.0 - t),
    }
}

/// Color de infrarrojo para una intensidad v (0..1).
pub fn ir_color(palette: usize, v: f32) -> [u8; 3] {
    let v = v.clamp(0.0, 1.0);
    match palette {
        0 => {
            let g = (v * 255.0 + 0.5) as u8;
            [g, g, g]
        }
        1 => {
            let g = ((1.0 - v) * 255.0 + 0.5) as u8;
            [g, g, g]
        }
        2 => lerp_table(&NIGHT, v),
        3 => lerp_table(&INFERNO, v),
        _ => lerp_table(&AMBER, v),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn endpoints() {
        assert_eq!(ir_color(0, 0.0), [0, 0, 0]);
        assert_eq!(ir_color(0, 1.0), [255, 255, 255]);
        assert_eq!(ir_color(1, 1.0), [0, 0, 0]);
        let near = depth_color(0, 0.0);
        let far = depth_color(0, 1.0);
        assert!(near[0] > near[2], "turbo cerca debe ser cálido");
        assert!(far[2] > far[0], "turbo lejos debe ser frío");
        for p in 0..5 {
            for i in 0..=20 {
                let _ = depth_color(p, i as f32 / 20.0);
                let _ = ir_color(p, i as f32 / 20.0);
            }
        }
    }
}
