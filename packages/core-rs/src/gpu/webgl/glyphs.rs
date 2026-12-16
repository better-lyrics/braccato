//! A read-only RGBA32F texture substitutes for WebGPU's storage buffer.
//! Rendering targets the existing RGBA8 page, so no float render extension is needed.
use super::{bind_resources, link, Gl, MemoryView, WebGlProgram, WebGlTexture};
use wasm_bindgen::JsValue;

include!(concat!(env!("OUT_DIR"), "/glyphs_webgl_names.rs"));

pub(super) struct Glyphs {
    program: WebGlProgram,
    texture: WebGlTexture,
    rows: usize,
}

impl Glyphs {
    // Match the record index calculation in glyphs_webgl.wgsl.
    const WIDTH: usize = 512;
    const UNIT: u32 = 2;

    pub(super) fn new(gl: &Gl) -> Result<Self, String> {
        let program = link(
            gl,
            include_str!(concat!(env!("OUT_DIR"), "/glyphs_webgl.vert.glsl")),
            include_str!(concat!(env!("OUT_DIR"), "/glyphs_webgl.frag.glsl")),
        )?;
        bind_resources(gl, &program, &[(RECORDS_SAMPLERS, Self::UNIT)], &[], 0);
        let texture = gl.create_texture().ok_or("no glyph texture")?;
        gl.active_texture(Gl::TEXTURE0 + Self::UNIT);
        gl.bind_texture(Gl::TEXTURE_2D, Some(&texture));
        gl.tex_parameteri(Gl::TEXTURE_2D, Gl::TEXTURE_MIN_FILTER, Gl::NEAREST as i32);
        gl.tex_parameteri(Gl::TEXTURE_2D, Gl::TEXTURE_MAG_FILTER, Gl::NEAREST as i32);
        Ok(Self { program, texture, rows: 0 })
    }

    /// Draw while the page layer is attached for clearing. The caller invalidates
    /// the regular frame bindings afterwards. The texture stays on its own unit.
    pub(super) fn draw(
        &mut self,
        gl: &Gl,
        memory: &mut MemoryView,
        mut data: Vec<[f32; 4]>,
        count: u32,
        at: (u32, u32),
    ) -> Result<(), JsValue> {
        let rows = data.len().div_ceil(Self::WIDTH);
        gl.active_texture(Gl::TEXTURE0 + Self::UNIT);
        if rows > self.rows {
            let capacity = rows.next_power_of_two();
            gl.bind_texture(Gl::TEXTURE_2D, Some(&self.texture));
            gl.tex_image_2d_with_i32_and_i32_and_i32_and_format_and_type_and_opt_u8_array(
                Gl::TEXTURE_2D,
                0,
                Gl::RGBA32F as i32,
                Self::WIDTH as i32,
                capacity as i32,
                0,
                Gl::RGBA,
                Gl::FLOAT,
                None,
            )?;
            self.rows = capacity;
        }
        // Keep the last row inside the allocation and upload all bands at once.
        data.resize(rows * Self::WIDTH, [0.; 4]);
        gl.pixel_storei(Gl::UNPACK_PREMULTIPLY_ALPHA_WEBGL, 0);
        let uploaded = gl.tex_sub_image_2d_with_i32_and_i32_and_u32_and_type_and_array_buffer_view_and_src_offset(
            Gl::TEXTURE_2D,
            0,
            0,
            0,
            Self::WIDTH as i32,
            rows as i32,
            Gl::RGBA,
            Gl::FLOAT,
            memory.get(),
            (data.as_ptr() as usize / size_of::<f32>()) as u32,
        );
        gl.pixel_storei(Gl::UNPACK_PREMULTIPLY_ALPHA_WEBGL, 1);
        uploaded?;
        gl.viewport(at.0 as i32, at.1 as i32, data[0][0] as i32, data[0][1] as i32);
        gl.use_program(Some(&self.program));
        gl.bind_vertex_array(None);
        gl.enable(Gl::BLEND);
        gl.blend_func(Gl::ONE, Gl::ONE);
        gl.draw_arrays_instanced(Gl::TRIANGLE_STRIP, 0, 4, count as i32);
        gl.blend_func(Gl::ONE, Gl::ONE_MINUS_SRC_ALPHA);
        Ok(())
    }
}
