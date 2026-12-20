//! Silhouettes and architecture for the theme panoramas. Keep landmarks
//! just right of center, clear of the Home actions and the edges cropped by
//! the theme picker. All distances are expressed in block or sprite pixels.

use super::{Scene, glow};
use crate::image::{Image, Rng, hash2, hex, mix, shade};

pub(super) fn horizon(img: &mut Image, scene: Scene, c: i32, seed: u64) {
    let (w, h) = (img.w as i32, img.h as i32);
    let x = 7 * w / 10;
    let mut rng = Rng::new(seed);
    match scene {
        Scene::Monument => {
            // Receding shafts of light in the water.
            for _ in 0..8 {
                let left = rng.range(0, w);
                let width = rng.range(2, 6) * c;
                for row in 0..h {
                    img.fill_rect(left - row / 3, row, width, 1, [159, 255, 231, 28]);
                }
            }
            let top = h / 5;
            for side in [-1, 1] {
                for j in 0..8 {
                    let y = top + j * c;
                    let ledge = x + side * (j + 3) * c - c;
                    img.fill_rect(ledge, y, c * 2, h - y, hex(0x083c59));
                    img.fill_rect(ledge, y, c * 2, 2 * c / 3, hex(0x298a92));
                    if j == 0 || j == 5 {
                        lantern(img, ledge + c / 2, y - c, c);
                    }
                }
            }
            img.fill_rect(x - 3 * c, top, 6 * c, c, hex(0x348a89));
            img.fill_rect(x - 3 * c, top + 4 * c, 6 * c, h, hex(0x0e526a));
            for j in [-2, 0, 2] {
                lantern(img, x + j * c - c / 2, top + 5 * c, c);
            }
        }
        Scene::Sculk => {
            // Ruined frame flanked by ribbed towers.
            let y = h / 3;
            for side in [-1, 1] {
                let base = x + side * 5 * c;
                for j in 0..3 {
                    let tx = base + side * (j * c * 4);
                    let ty = y - c + j * c;
                    img.fill_rect(tx - c, ty, 2 * c, h, hex(0x05142a));
                    for k in 0..4 {
                        img.fill_rect(tx - c, ty + (2 * k + 1) * c, 2 * c, c, hex(0x0e2a3a));
                    }
                    lantern(img, tx - c / 2, ty - c, c);
                }
            }
            img.fill_rect(x - 5 * c, y, 10 * c, c, hex(0x061426));
            img.fill_rect(x - 4 * c, y + 4 * c, 8 * c, h, hex(0x061426));
        }
        Scene::Mesa => {
            for i in 0..8 {
                let cx = w * (i * 2 + 1) / 16;
                let top = rng.range(3, 10);
                let width = rng.range(1, 4);
                for j in top..=h / c {
                    let half = c * (width + ((j - top) / 4).pow(2));
                    let band = [0xc55a28, 0xd87135, 0xf9af6e, 0xb85529, 0x903234, 0xa83b2e][j as usize % 6];
                    img.fill_rect(cx - half, j * c, 2 * half, c, hex(band));
                    img.fill_rect(cx - half, j * c, half * 2 / 3, c, [80, 15, 44, 90]);
                }
            }
        }
        Scene::Dragon => {
            // Broken obsidian spires, backlit by the purple sky.
            for i in 0..8 {
                let cx = w * (i * 2 + 1) / 16;
                let top = if (cx - x).abs() < 7 * c { h / 2 } else { rng.range(h / 5, h / 2) };
                img.fill_rect(cx - c, top, 2 * c, h, hex(0x27183f));
                img.fill_rect(cx, top, c, h, hex(0x382253));
                img.fill_rect(cx - c / 2, top - 2 * c, c, c, hex(0xffcafa));
                glow(img, cx, top - c, 4 * c, [244, 95, 255]);
            }
        }
        _ => {}
    }
}

fn lantern(img: &mut Image, x: i32, y: i32, c: i32) {
    img.fill_rect(x, y, c, c, hex(0x9bffed));
    glow(img, x + c / 2, y + c / 2, 4 * c, [47, 251, 217]);
}

/// A landscape made entirely of hanging islands. Three silhouettes at
/// different scales convey depth even at the 52-pixel preview size.
pub(super) fn islands(img: &mut Image, c: i32, seed: u64) {
    let (w, h) = (img.w as i32, img.h as i32);
    let mut rng = Rng::new(seed);
    for (layer, count) in [10, 5, 2].into_iter().enumerate() {
        let step = ((layer as i32 + 1) * c / 3).max(1);
        for i in 0..count {
            let cx = (2 * i + 1) * w / (count * 2) + rng.range(-2, 3) * step;
            let y = if layer == 2 { h * 3 / 5 } else { rng.range(h / 3, h * 4 / 5) };
            let tint = 0.35 * (2 - layer) as f32;
            if layer > 0 {
                let fx = cx + step * 3;
                img.fill_rect(fx, y, step * 2, h, [80, 167, 252, 170]);
                img.fill_rect(fx, y, step / 2, h, [255, 255, 255, 155]);
                for _ in 0..6 {
                    img.fill_rect(fx + rng.range(0, step * 2), rng.range(y, h), 1, step, hex(0xaaf8ff));
                }
            }
            for x in -7i32..=7 {
                let depth = (7 - x.abs()) * rng.range(4, 8) / 5;
                for j in 0..=depth {
                    let rock = if x < 0 { 0x727399 } else { 0x46486e };
                    let base = if j == 0 { 0x7dcb94 } else if j == 1 { 0xab8684 } else { rock };
                    let col = mix(shade(hex(base), 0.8 + rng.f32() * 0.35), hex(0xefedff), tint);
                    img.fill_rect(cx + x * step, y + j * step, step, step, col);
                }
            }
            if layer == 2 {
                // Sunlit marble shrine with staggered columns.
                for j in [-5, -2, 1] {
                    let x = cx + j * step;
                    img.fill_rect(x, y - 4 * step, step, 4 * step, hex(0xfff4db));
                    img.fill_rect(x + step / 2, y - 4 * step, step / 2, 4 * step, hex(0xc7b9d0));
                    img.fill_rect(x - step / 2, y - step, 2 * step, step, hex(0xf0dbaa));
                }
                for j in 0..3 {
                    img.fill_rect(cx - (6 - j) * step, y - (5 + j) * step, (9 - 2 * j) * step, step, hex([0xdca649, 0xffda76, 0xfff4df][j as usize]));
                }
            }
        }
    }
}

pub(super) fn foreground(img: &mut Image, scene: Scene, c: i32, seed: u64, heights: &[i32]) {
    let (w, h) = (img.w as i32, img.h as i32);
    let mut rng = Rng::new(seed);
    let x = w * 7 / 10;
    match scene {
        Scene::Creeper => {
            // A mossy ruin with a carved face, bevelled cap and hanging vines.
            let top = h / 3;
            let step = ((h * 2 / 3) / 10).max(1);
            let left = x - 5 * step;
            for j in 0..12 {
                for i in 0..10 {
                    let px = left + i * step;
                    let py = top + j * step;
                    let base = match (i, j) {
                        (_, 0) => 0xbce971,
                        (0 | 9, _) | (_, 9..) => 0x397440,
                        (2 | 3 | 6 | 7, 3 | 4) | (4 | 5, 5) | (3..=6, 6 | 7) | (3 | 6, 8) => 0x0c2322,
                        _ => 0x72b046,
                    };
                    img.fill_rect(px, py, step, step, shade(hex(base), 0.83 + rng.f32() * 0.34));
                    img.fill_rect(px, py, step / 2, step / 2, [19, 46, 35, 30]);
                }
            }
            for col in [-1, 0, 1, 8, 9, 10] {
                let len = rng.range(2, 8);
                for j in 0..len {
                    let vine = if j % 2 == 0 { 0x427235 } else { 0x63a83a };
                    img.fill_rect(left + col * step + j % 2 * step / 3, top + j * step, step / 2, step, hex(vine));
                }
            }
        }
        Scene::Dragon => dragon(img, x, h * 2 / 5, (h / 54).max(1)),
        Scene::Cherry | Scene::Monument | Scene::Sculk => {
            for _ in 0..w * h / 550 {
                let px = rng.range(0, w);
                let py = rng.range(0, h);
                match scene {
                    Scene::Cherry => {
                        img.fill_rect(px, py, c / 3 + 1, c / 4 + 1, hex(0xffdfef));
                        img.fill_rect(px + 1, py + 1, c / 3, 1, hex(0xf783bc));
                    }
                    Scene::Monument => {
                        img.fill_rect(px, py, 2, 2, [163, 255, 255, 110]);
                        img.set(px + 1, py, hex(0xcbffff));
                    }
                    _ => {
                        img.set(px, py, hex(0x7cfff5));
                        if py > h / 2 {
                            glow(img, px, py, c, [0, 255, 233]);
                        }
                    }
                }
            }
        }
        _ => {}
    }
    for (i, &top) in heights.iter().enumerate() {
        let px = i as i32 * c;
        let py = top * c;
        let noise = hash2(seed, i as i32, 311);
        match scene {
            Scene::Mesa if noise > 0.92 => {
                img.fill_rect(px, py - c * 3, c, c * 3, hex(0x397e49));
                img.fill_rect(px, py - c * 3, c / 3, c * 3, hex(0x80b54d));
            }
            Scene::Monument if noise > 0.7 => {
                for j in 1..rng.range(3, 9) {
                    img.fill_rect(px + j % 2 * c / 4, py - c * j, c / 2, c, hex(0x0e7271));
                }
            }
            Scene::Redstone => {
                let next = heights.get(i + 1).copied().unwrap_or(top);
                img.fill_rect(px, py, c, c / 4 + 1, hex(0xff4218));
                img.fill_rect(px + c - 1, top.min(next) * c, 1, (next - top).abs() * c, hex(0xff4218));
                if noise > 0.85 {
                    img.fill_rect(px, py - c * 2, c / 3 + 1, c * 2, hex(0x6f3b1d));
                    glow(img, px, py - c * 2, c * 4, [255, 42, 6]);
                    img.fill_rect(px - c / 4, py - c * 2, c, c, hex(0xff481d));
                    img.fill_rect(px, py - c * 2, c / 2, c / 2, hex(0xffcf98));
                }
            }
            _ => {}
        }
    }
}

fn dragon(img: &mut Image, x: i32, y: i32, step: i32) {
    // Wing membrane, extended neck and curling tail, viewed from below.
    const SPRITE: &[&str] = &[
        "                 +++",
        "                   +##+",
        "                     +##++",
        "                      +#**##+         ++++++",
        "                       #***###++   ++####+",
        "                       #***##**##++#***#+",
        "                      #*#***#****##***#+",
        "                      #*#***##***##***#",
        "                    +#**##***#***##**#+",
        "                    ####*#***##**##*#+",
        "                       ####***#**##*#",
        "                         #######*###",
        "          #  #           ++++#######+",
        "          #####       ++##############+",
        "       ####@####++++#######*############++",
        "       ##################*#######**##########++",
        "       ###     ##########   ### ####    +########++",
        "                ### ## ###      ##  ##        +######+",
        "                    ##  ##       ## ###           +###+",
        "                   ##  ##       ##                   ##",
        "                                                    ##",
        "                                              ++#####",
        "                                            +#####",
        "                                          +##",
    ];
    for (j, row) in SPRITE.iter().enumerate() {
        for (i, sym) in row.bytes().enumerate() {
            let col = match sym {
                b'#' => 0x10091e,
                b'+' => 0xedb6ff,
                b'*' => 0x482655,
                b'@' => 0xff82fc,
                _ => continue,
            };
            let px = x + (i as i32 - 31) * step;
            let py = y + (j as i32 - 12) * step;
            img.fill_rect(px, py, step, step, hex(col));
            if sym == b'@' {
                glow(img, px, py, 4 * step, [255, 74, 244]);
            }
        }
    }
}
