//! Draw lists, texture placements and atlas allocation for WebGPU.
mod webgpu;
pub use webgpu::Gpu;

/// One instanced quad. The layout is mirrored by the vertex attributes in the quad pipeline.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Quad {
    /// x, y, width, height in canvas CSS pixels (in atlas texels while drawn into the atlas).
    pub rect: [f32; 4],
    /// u0, v0, u1, v1 in texels of the texture.
    pub uv: [f32; 4],
    /// Premultiplied colour where the ramp is 0.
    pub unlit: [f32; 4],
    /// Premultiplied colour where the ramp is 1.
    pub lit: [f32; 4],
    /// How lit each texel is: `clamp(u * ramp[0] + v * ramp[1] + ramp[2] + ramp[3] * sin(u * wave[0] + wave[1]), 0, 1)`
    /// for texel (u, v). Text only uses the first and third terms; the instrumental note's rising
    /// wave uses the rest.
    pub ramp: [f32; 4],
    /// `wave[0..2]` as above. On text, wave[1] is the encoded edge decay (paint::trail). `wave[2]` says what the texel is: `TEXT` while painted,
    /// then a code for the page layer and kind (see `LineTexture::place`), or `BLURRED`. `wave[3]` is
    /// the mip level read, 0 on the canvas. A negative value requests a box
    /// average from level zero with that width in texels, for small blurs.
    pub wave: [f32; 4],
}

impl Quad {
    /// Coverage, tinted by the quad's colours.
    pub const TEXT: f32 = -1.0;
    /// Reads the blur atlas, in its own colours.
    pub const BLURRED: f32 = 3.0;
    /// No texture: a rounded box filled with `unlit` and bordered inside its edge with `lit`, the
    /// border already composited over the fill. Its `uv` runs over the box in device pixels, and
    /// `ramp` is its half width, half height, corner radius and border width in those pixels.
    pub const BOX: f32 = 0.0;
    pub const GRADIENT: f32 = -4.;
    pub const PLATE: f32 = -6.;
    pub const RADIAL: f32 = -5.;
    /// Procedural arc. UVs are centred in a 24-unit square.
    pub const RING: f32 = -3.0;
    /// Procedural dots. UV holds radius, spacing and view-box units per device pixel.
    pub const DOTS: f32 = -7.0;

    /// A placed text mask with a linear ramp and no sampled weight blend.
    pub(crate) fn plain_mask(&self) -> bool {
        self.wave[0] == 0. && self.ramp[3] == 0. && (self.wave[2] as u32) & 3 == 1
    }

    /// The canvas text shader also handles the already-coloured results of blur jobs.
    fn text_or_blur(&self) -> bool {
        self.wave[2] == Self::BLURRED || (self.wave[3] == 0. && self.plain_mask())
    }
}

/// One region of the atlas to blur in one direction.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct BlurRegion {
    /// x, y, width, height in atlas texels, rows counted from the top.
    pub rect: [f32; 4],
    /// Standard deviation in texels, the pass direction (x, y), then padding.
    pub params: [f32; 4],
}

/// The source upload is part of the key. Repainting a mask can change its
/// contents without changing the UVs of any of the quads sampling it.
#[derive(Clone, Debug)]
pub struct BlurInput {
    pub upload: u64,
    pub quads: std::ops::Range<usize>,
    pub region: BlurRegion,
}

/// Lines are placed on multiples of this many texels and keep at least this much empty margin to
/// their neighbours, so a mip level up to `PAGE_LEVELS - 1` (16 texels a texel) reads only the
/// line's own texels.
const PAGE_ALIGN: u32 = 16;
/// Mip levels kept for the line pages: a blur job reads level log2 of how much it shrinks the line,
/// and coarser than 16 times it reads level 4, which the blur hides.
const PAGE_LEVELS: u32 = 5;
/// The most layers the pages grow to. Past that a line that does not fit is not drawn until others
/// scroll far enough away to be released.
const MAX_LAYERS: u32 = 16;
const MIN_PAGE_SIDE: u32 = 1024;

fn align(value: u32) -> u32 {
    value.div_ceil(PAGE_ALIGN) * PAGE_ALIGN
}

/// Where a rasterized line sits in the line pages.
pub struct LineTexture {
    layer: u32,
    x: u32,
    y: u32,
    /// The space it holds, margin included.
    held: (u32, u32),
    /// The pages it was placed in; a reset makes new ones.
    generation: u32,
    pub width: u32,
    pub height: u32,
    /// Which upload put this line on the pages.
    pub upload: u64,
}

impl LineTexture {
    /// Where it is, for telling one placement from another.
    pub fn spot(&self) -> (u32, u32, u32, u32) {
        (self.layer, self.x, self.y, self.generation)
    }

    /// Moves quads painted in the line's own texel coordinates onto its place in the pages, and
    /// marks which layer and kind of texel they read.
    pub fn place(&self, quads: &mut [Quad]) {
        let (x, y) = (self.x as f32, self.y as f32);
        let layer = self.layer as f32;
        for q in quads {
            if q.wave[2] == Quad::BOX || q.wave[2] <= Quad::RING {
                continue;
            }
            q.uv[0] += x;
            q.uv[2] += x;
            q.uv[1] += y;
            q.uv[3] += y;
            // The ramp and the wave are in the line's texels; they move with it.
            q.ramp[2] -= x * q.ramp[0] + y * q.ramp[1];
            if q.ramp[3] != 0. && q.ramp[3] > -524288. {
                q.wave[1] -= x * q.wave[0];
            }
            q.wave[2] = layer * 4.0 + 1.0;
        }
    }
}

/// A row of a layer, holding lines of about its height, with the spans still free on it.
struct Shelf {
    y: u32,
    height: u32,
    /// (x, width), in order and never touching.
    free: Vec<(u32, u32)>,
}

struct Layer {
    shelves: Vec<Shelf>,
    /// Where the next shelf would start.
    top: u32,
}

/// Where lines go in the pages' layers: shelves of rows, lines side by side on them. Only
/// bookkeeping; `Pages` holds the texture.
struct Shelves {
    width: u32,
    height: u32,
    layers: Vec<Layer>,
}

impl Shelves {
    fn new(width: u32, height: u32, layers: u32) -> Shelves {
        let mut shelves = Shelves { width, height, layers: Vec::new() };
        shelves.add_layers(layers);
        shelves
    }

    fn add_layers(&mut self, count: u32) {
        self.layers.extend((0..count).map(|_| Layer { shelves: Vec::new(), top: 0 }));
    }

    /// Finds space `w` x `h`, margin included, on the first shelf that suits it or a new one:
    /// (layer, x, y).
    fn allocate(&mut self, w: u32, h: u32) -> Option<(u32, u32, u32)> {
        for (index, layer) in self.layers.iter_mut().enumerate() {
            // A shelf much taller than the line would waste most of what it takes.
            for shelf in layer.shelves.iter_mut().filter(|s| s.height >= h && s.height <= h + h / 2) {
                if let Some(span) = shelf.free.iter_mut().find(|(_, width)| *width >= w) {
                    let x = span.0;
                    span.0 += w;
                    span.1 -= w;
                    shelf.free.retain(|(_, width)| *width > 0);
                    return Some((index as u32, x, shelf.y));
                }
            }
        }
        for (index, layer) in self.layers.iter_mut().enumerate() {
            if layer.top + h <= self.height {
                let y = layer.top;
                layer.top += h;
                let free = if w < self.width { vec![(w, self.width - w)] } else { Vec::new() };
                layer.shelves.push(Shelf { y, height: h, free });
                return Some((index as u32, 0, y));
            }
        }
        None
    }

    /// Gives back the space at `(layer, x, y)`, `w` wide.
    fn free(&mut self, layer: u32, x: u32, y: u32, w: u32) {
        let width = self.width;
        let Some(layer) = self.layers.get_mut(layer as usize) else { return };
        let Some(shelf) = layer.shelves.iter_mut().find(|s| s.y == y) else { return };
        let at = shelf.free.partition_point(|(start, _)| *start < x);
        shelf.free.insert(at, (x, w));
        // Merge with the spans either side.
        if at + 1 < shelf.free.len() && shelf.free[at].0 + shelf.free[at].1 == shelf.free[at + 1].0 {
            shelf.free[at].1 += shelf.free[at + 1].1;
            shelf.free.remove(at + 1);
        }
        if at > 0 && shelf.free[at - 1].0 + shelf.free[at - 1].1 == shelf.free[at].0 {
            shelf.free[at - 1].1 += shelf.free[at].1;
            shelf.free.remove(at);
        }
        // Empty shelves at the top of the layer give their rows back.
        while layer.shelves.last().is_some_and(|s| s.free == [(0, width)]) {
            let shelf = layer.shelves.pop().unwrap();
            layer.top = shelf.y;
        }
    }
}

/// The largest the atlas grows to, on each side. Regions that do not fit are drawn unblurred.
pub const MAX_ATLAS: u32 = 2048;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canvas_text_shader_only_reads_base_masks_and_finished_blurs() {
        let mut q = Quad::default();
        for code in [1., 9., Quad::BLURRED] {
            q.wave[2] = code;
            assert!(q.text_or_blur());
        }
        for code in [Quad::RING, Quad::BOX, Quad::TEXT, -2., 2., 10.] {
            q.wave[2] = code;
            assert!(!q.text_or_blur());
        }
        for blend in [-0.5, 0.5] {
            q.wave = [blend, 0., 9., 0.];
            assert!(!q.text_or_blur());
        }
        q.wave = [0., 0., 9., 1.];
        assert!(!q.text_or_blur());
        q.wave[3] = 0.;
        q.ramp[3] = 0.1;
        assert!(!q.text_or_blur());
    }

    #[test]
    fn shelves_pack_lines_and_take_back_what_is_freed() {
        let mut shelves = Shelves::new(1024, 256, 1);
        // Two lines of a height share a shelf; a much shorter one starts its own.
        assert_eq!(shelves.allocate(400, 96), Some((0, 0, 0)));
        assert_eq!(shelves.allocate(400, 96), Some((0, 400, 0)));
        assert_eq!(shelves.allocate(200, 48), Some((0, 0, 96)));
        // No room in the layer for another shelf of 128.
        assert_eq!(shelves.allocate(100, 128), None);
        // Freeing the shorter line, the top shelf, gives its rows back.
        shelves.free(0, 0, 96, 200);
        assert_eq!(shelves.layers[0].top, 96);
        assert_eq!(shelves.allocate(100, 128), Some((0, 0, 96)));
        // Freed spans merge, so a wider line fits where two were.
        shelves.free(0, 0, 0, 400);
        shelves.free(0, 400, 0, 400);
        assert_eq!(shelves.layers[0].shelves[0].free, vec![(0, 1024)]);
        assert_eq!(shelves.allocate(900, 96), Some((0, 0, 0)));
        // A second layer takes what the first cannot.
        shelves.add_layers(1);
        assert_eq!(shelves.allocate(1024, 160), Some((1, 0, 0)));
    }
    #[test]
    fn placing_a_quad_keeps_its_ramp_and_wave_on_the_same_texels() {
        let texture =
            LineTexture { layer: 2, x: 320, y: 48, held: (0, 0), generation: 0, width: 0, height: 0, upload: 0 };
        let quad = Quad {
            uv: [10.0, 5.0, 30.0, 25.0],
            ramp: [0.25, -0.5, 2.0, 0.3],
            wave: [0.1, 1.0, Quad::TEXT, 0.0],
            ..Default::default()
        };
        let mut placed = [quad];
        texture.place(&mut placed);
        let lit = |q: &Quad, u: f32, v: f32| {
            u * q.ramp[0] + v * q.ramp[1] + q.ramp[2] + q.ramp[3] * (u * q.wave[0] + q.wave[1]).sin()
        };
        let (u, v) = (17.0, 9.0);
        assert!((lit(&quad, u, v) - lit(&placed[0], u + 320.0, v + 48.0)).abs() < 1e-4);
        assert_eq!(placed[0].uv, [330.0, 53.0, 350.0, 73.0]);
        assert_eq!(placed[0].wave[2], 2.0 * 4.0 + 1.0);
    }
}
