//! Album-art palette extraction (pure Rust, runs locally).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Palette {
    pub primary: [u8; 3],
    pub secondary: [u8; 3],
    pub average: [u8; 3],
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            primary: [255, 143, 177],
            secondary: [255, 190, 140],
            average: [156, 140, 255],
        }
    }
}

impl Palette {
    pub fn primary_hex(&self) -> String {
        hex(self.primary)
    }

    pub fn secondary_hex(&self) -> String {
        hex(self.secondary)
    }
}

pub fn hex(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

pub fn parse_hex(value: &str) -> Option<[u8; 3]> {
    let value = value.trim().trim_start_matches('#');
    if value.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&value[0..2], 16).ok()?;
    let g = u8::from_str_radix(&value[2..4], 16).ok()?;
    let b = u8::from_str_radix(&value[4..6], 16).ok()?;
    Some([r, g, b])
}

#[derive(Clone, Copy)]
struct Bucket {
    r: u64,
    g: u64,
    b: u64,
    n: u64,
    score: f64,
}

/// Extract a small, readable palette from RGB pixels.
pub fn palette_from_pixels(pixels: &[[u8; 3]]) -> Palette {
    if pixels.is_empty() {
        return Palette::default();
    }
    let mut buckets: HashMap<(u8, u8, u8), Bucket> = HashMap::new();
    let mut total = (0u64, 0u64, 0u64);
    let mut count = 0u64;

    // Sample at most ~24k pixels so huge images stay instant.
    let stride = (pixels.len() / 24_000).max(1);
    for pixel in pixels.iter().step_by(stride) {
        let (r, g, b) = (pixel[0] as f64, pixel[1] as f64, pixel[2] as f64);
        total.0 += pixel[0] as u64;
        total.1 += pixel[1] as u64;
        total.2 += pixel[2] as u64;
        count += 1;

        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let chroma = max - min;
        // Mid-dark and saturated colors make the best accents; very dark or
        // near-white pixels are still counted in the average but score low.
        let brightness_bias = if max < 40.0 {
            0.15
        } else if min > 235.0 {
            0.25
        } else {
            1.0
        };
        let weight = ((chroma * 0.62 + max * 0.16 + 18.0) / 200.0).clamp(0.05, 1.4) * brightness_bias;
        let key = (pixel[0] / 24, pixel[1] / 24, pixel[2] / 24);
        let entry = buckets.entry(key).or_insert(Bucket {
            r: 0,
            g: 0,
            b: 0,
            n: 0,
            score: 0.0,
        });
        entry.r += pixel[0] as u64;
        entry.g += pixel[1] as u64;
        entry.b += pixel[2] as u64;
        entry.n += 1;
        entry.score += weight;
    }

    if count == 0 {
        return Palette::default();
    }
    let average = [
        (total.0 / count) as u8,
        (total.1 / count) as u8,
        (total.2 / count) as u8,
    ];
    let mut ranked: Vec<Bucket> = buckets.into_values().collect();
    ranked.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));

    let primary_avg = (ranked[0].r as f64 / ranked[0].n as f64, ranked[0].g as f64 / ranked[0].n as f64, ranked[0].b as f64 / ranked[0].n as f64);
    let mut secondary_avg = None;
    for bucket in ranked.iter().skip(1) {
        let candidate = (bucket.r as f64 / bucket.n as f64, bucket.g as f64 / bucket.n as f64, bucket.b as f64 / bucket.n as f64);
        let distance = (candidate.0 - primary_avg.0).abs()
            + (candidate.1 - primary_avg.1).abs()
            + (candidate.2 - primary_avg.2).abs();
        if distance > 74.0 {
            secondary_avg = Some(candidate);
            break;
        }
    }
    let secondary = match secondary_avg {
        Some(value) => value,
        None => ranked.get(1).map(|b| (b.r as f64 / b.n as f64, b.g as f64 / b.n as f64, b.b as f64 / b.n as f64)).unwrap_or(primary_avg),
    };

    let mut primary = [
        primary_avg.0.round() as u8,
        primary_avg.1.round() as u8,
        primary_avg.2.round() as u8,
    ];
    // Very dark or washed-out primaries make bad accents; lift them toward the average.
    let max = primary[0].max(primary[1]).max(primary[2]);
    if max < 70 {
        primary = lift(primary, 1.35, 46);
    }
    let mut secondary = [
        secondary.0.round() as u8,
        secondary.1.round() as u8,
        secondary.2.round() as u8,
    ];
    if secondary[0].max(secondary[1]).max(secondary[2]) < 70 {
        secondary = lift(secondary, 1.35, 52);
    }
    Palette {
        primary,
        secondary,
        average,
    }
}

fn lift(rgb: [u8; 3], factor: f32, add: u8) -> [u8; 3] {
    [
        ((rgb[0] as f32 * factor) as u32 + add as u32).min(255) as u8,
        ((rgb[1] as f32 * factor) as u32 + add as u32).min(255) as u8,
        ((rgb[2] as f32 * factor) as u32 + add as u32).min(255) as u8,
    ]
}

/// Decode JPEG/PNG/WebP bytes and extract a palette.
pub fn palette_from_bytes(bytes: &[u8]) -> Option<Palette> {
    let image = image::load_from_memory(bytes).ok()?;
    let small = image.thumbnail(96, 96).to_rgb8();
    let pixels: Vec<[u8; 3]> = small.pixels().map(|p| [p[0], p[1], p[2]]).collect();
    Some(palette_from_pixels(&pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_red_and_blue() {
        let mut pixels = vec![[20, 20, 24]; 1000];
        pixels.extend(vec![[230, 40, 60]; 600]);
        pixels.extend(vec![[40, 80, 230]; 600]);
        let palette = palette_from_pixels(&pixels);
        let is_red = palette.primary[0] > 180 && palette.primary[1] < 100;
        let is_blue = palette.primary[2] > 180 && palette.primary[0] < 100;
        assert!(is_red || is_blue, "primary was {:?}", palette.primary);
        assert_ne!(palette.primary, palette.secondary);
    }

    #[test]
    fn hex_round_trip() {
        assert_eq!(parse_hex("#ff8fb1"), Some([255, 143, 177]));
        assert_eq!(hex([255, 143, 177]), "#ff8fb1");
        assert!(parse_hex("nope").is_none());
    }
}
