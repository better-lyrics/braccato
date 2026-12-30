//! Portable lyric layout, animation and wgpu drawing.
pub mod animation;
mod backdrop;
#[cfg(not(target_arch = "wasm32"))]
pub mod background;
pub mod clock;
mod compositor;
#[cfg(target_arch = "wasm32")]
pub mod dom;
pub use lyrics_values::easing;
mod formula;
pub mod gpu;
#[cfg(any(target_arch = "wasm32", test))]
mod hold;
pub mod layout;
#[cfg(any(target_arch = "wasm32", test))]
pub mod media;
pub mod model;
pub mod paint;
#[cfg(target_arch = "wasm32")]
pub mod profile;
pub mod raster;
#[cfg(target_arch = "wasm32")]
pub mod renderer;
pub mod scroll;
pub mod song;
pub mod stage;
#[cfg(target_arch = "wasm32")]
pub mod style;
pub mod text;
pub mod theme;
mod weights;

#[cfg(not(target_arch = "wasm32"))]
pub mod offscreen;
pub mod program;
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_arch = "wasm32")]
pub use web::*;

#[cfg(target_arch = "wasm32")]
mod transcript;
