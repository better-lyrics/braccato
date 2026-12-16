//! Keep the resting outline and two weight samples in one atlas texel. A frame
//! only mixes coverages. Shaping, advances and wrapping remain at the base weight.
use crate::layout::{Ink, LineLayout};
use std::collections::HashMap;
use swash::{
    scale::{image::Image, Render, ScaleContext, Source},
    FontRef,
};

#[derive(Hash, PartialEq, Eq)]
struct Key {
    font: [u64; 2],
    size: u32,
    coords: Vec<i16>,
    glyph: u16,
}

#[derive(Default)]
pub struct Masks {
    scale: ScaleContext,
    cache: HashMap<Key, Image>,
    bytes: usize,
}

impl Masks {
    fn image(&mut self, font: FontRef<'_>, key: Key) -> &Image {
        if self.bytes > 8 * 1024 * 1024 || self.cache.len() >= 8192 {
            self.cache.clear();
            self.bytes = 0;
        }
        self.cache.entry(key).or_insert_with_key(|key| {
            let mut scaler = self
                .scale
                .builder_with_id(font, key.font)
                .size(f32::from_bits(key.size))
                .normalized_coords(&key.coords)
                .build();
            let image = Render::new(&[Source::Outline]).render(&mut scaler, key.glyph).unwrap_or_default();
            self.bytes += image.data.len();
            image
        })
    }

    pub fn draw(&mut self, layout: &LineLayout, dpr: f32, w: u32, h: u32) -> Option<Vec<u8>> {
        let len = w.checked_mul(h).and_then(|n| n.checked_mul(4)).filter(|n| *n <= 64 * 1024 * 1024)?;
        let mut rgba = vec![0u8; len as usize];
        for slot in &layout.slots {
            let Ink::Native(shape, x, baseline) = &slot.ink else { continue };
            let font = FontRef::from_index(shape.font.data.as_ref(), shape.font.index as usize)?;
            let id = [shape.font.data.id(), shape.font.index as u64];
            let axis = font.variations().find(|a| a.tag() == swash::tag_from_bytes(b"wght"));
            let placement = slot.placement;
            let tx = placement.tex.0 as i32;
            let ty = placement.tex.1 as i32;
            let right = tx + ((slot.rect.right() + slot.margin) * dpr).ceil() as i32 - placement.origin.0 as i32;
            let bottom = ty + ((slot.rect.bottom() + slot.margin) * dpr).ceil() as i32 - placement.origin.1 as i32;
            for channel in 0..if axis.is_some() { 3 } else { 1 } {
                let mut coords = shape.coords.clone();
                if let Some(axis) = &axis {
                    coords.resize(font.variations().len(), 0);
                    coords[axis.index()] = axis.normalize([shape.weight, 900., 100.][channel]);
                }
                for &(glyph, gx, gy) in &shape.glyphs {
                    let key = Key {
                        font: id,
                        size: (shape.size * dpr).clamp(1., 512.).to_bits(),
                        coords: coords.clone(),
                        glyph,
                    };
                    let img = self.image(font, key);
                    let p = img.placement;
                    let x0 = tx + ((x + gx) * dpr - placement.origin.0).round() as i32 + p.left;
                    let y0 = ty + ((baseline + gy) * dpr - placement.origin.1).round() as i32 - p.top;
                    for py in 0..p.height as i32 {
                        let y = y0 + py;
                        if y < ty || y >= bottom.min(h as i32) {
                            continue;
                        }
                        for px in 0..p.width as i32 {
                            let x = x0 + px;
                            if x < tx || x >= right.min(w as i32) {
                                continue;
                            }
                            let offset = (y as usize * w as usize + x as usize) * 4;
                            let a = img.data[py as usize * p.width as usize + px as usize];
                            rgba[offset + channel] = rgba[offset + channel].saturating_add(a);
                            if axis.is_none() {
                                rgba[offset + 1] = rgba[offset];
                                rgba[offset + 2] = rgba[offset];
                            }
                            rgba[offset + 3] = 255;
                        }
                    }
                }
            }
        }
        Some(rgba)
    }
}
