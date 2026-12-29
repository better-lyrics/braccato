//! A compatible WebGPU device can drive multiple surfaces. The pool owns only
//! weak references, so closing the last surface releases its resources.
use super::*;
use futures_util::lock::Mutex;
use std::rc::Weak;
#[cfg(not(feature = "webgl"))]
use wasm_bindgen::prelude::*;

type Listeners = Rc<RefCell<Vec<Weak<dyn Fn()>>>>;
type Slot = Rc<Mutex<Weak<Owner>>>;
thread_local! {
    static LOW: RefCell<Slot> = Default::default();
    static HIGH: RefCell<Slot> = Default::default();
}

fn pool(preference: wgpu::PowerPreference) -> &'static std::thread::LocalKey<RefCell<Slot>> {
    if preference == wgpu::PowerPreference::HighPerformance {
        &HIGH
    } else {
        &LOW
    }
}

pub(super) fn abandon_stalled(preference: wgpu::PowerPreference) {
    pool(preference).with_borrow_mut(|slot| {
        if slot.try_lock().is_none() {
            *slot = Default::default();
        }
    });
}

pub(super) struct Owner {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    pub(super) fault: Rc<Cell<Option<DeviceFault>>>,
    #[cfg_attr(feature = "webgl", expect(dead_code))]
    pub(super) refused: Rc<Cell<bool>>,
    listeners: Listeners,
    pub(super) palette: wgpu::Buffer,
    pub(super) generation: Cell<u64>,
    pub(super) video: Cell<bool>,
}

impl Owner {
    pub(super) fn listen(&self, wake: &Rc<dyn Fn()>) {
        let mut listeners = self.listeners.borrow_mut();
        listeners.retain(|w| w.strong_count() != 0);
        listeners.push(Rc::downgrade(wake));
    }

    async fn create(
        canvas: &HtmlCanvasElement,
        preference: wgpu::PowerPreference,
        backends: wgpu::Backends,
    ) -> Result<(Rc<Self>, Option<wgpu::Surface<'static>>), String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface_of = |instance: &wgpu::Instance| {
            instance.create_surface(wgpu::SurfaceTarget::Canvas(canvas.clone())).map_err(|e| e.to_string())
        };
        let webgl = backends == wgpu::Backends::GL;
        let surface = webgl.then(|| surface_of(&instance)).transpose()?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: preference,
                force_fallback_adapter: false,
                compatible_surface: surface.as_ref(),
                ..Default::default()
            })
            .await
            .map_err(|e| e.to_string())?;
        let required_features = adapter.features() & wgpu::Features::TIMESTAMP_QUERY;
        let limits = if webgl { wgpu::Limits::downlevel_webgl2_defaults() } else { wgpu::Limits::default() };
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("braccato"),
                required_features,
                required_limits: limits.using_resolution(adapter.limits()),
                ..Default::default()
            })
            .await
            .map_err(|e| e.to_string())?;
        let listeners: Listeners = Default::default();
        let subscribers = listeners.clone();
        let refused = Rc::<Cell<bool>>::default();
        let fault = watch_device(
            &device,
            refused.clone(),
            Rc::new(move || {
                for wake in subscribers.borrow().iter().filter_map(Weak::upgrade) {
                    wake();
                }
            }),
        );
        let palette = palette_buffer(&device);
        Ok((
            Rc::new(Self {
                instance,
                adapter,
                device,
                queue,
                fault,
                refused,
                listeners,
                palette,
                generation: Cell::new(0),
                video: Cell::new(false),
            }),
            surface,
        ))
    }
}

pub(super) async fn request_device(
    canvas: &HtmlCanvasElement,
    preference: wgpu::PowerPreference,
    backends: wgpu::Backends,
) -> Result<Connected, String> {
    // GL devices belong to a specific canvas. Serialize only browser WebGPU
    // startup so simultaneous mounts cannot race to request two devices.
    let (owner, surface) = if backends == wgpu::Backends::GL {
        Owner::create(canvas, preference, backends).await?
    } else {
        let slot = pool(preference).with_borrow(Clone::clone);
        let mut stored = slot.lock().await;
        if let Some(owner) = stored.upgrade().filter(|o| o.fault.get().is_none()) {
            (owner, None)
        } else {
            let pair = Owner::create(canvas, preference, backends).await?;
            *stored = Rc::downgrade(&pair.0);
            pair
        }
    };
    let surface = match surface {
        Some(s) => s,
        None => {
            owner.instance.create_surface(wgpu::SurfaceTarget::Canvas(canvas.clone())).map_err(|e| e.to_string())?
        }
    };
    Ok(Connected {
        instance: owner.instance.clone(),
        adapter: owner.adapter.clone(),
        device: owner.device.clone(),
        queue: owner.queue.clone(),
        owner,
        surface,
    })
}

pub(super) fn configure_hdr(
    surface: &wgpu::Surface,
    device: &wgpu::Device,
    config: &mut wgpu::SurfaceConfiguration,
    canvas: &HtmlCanvasElement,
) -> bool {
    config.format = wgpu::TextureFormat::Rgba16Float;
    config.color_space = wgpu::SurfaceColorSpace::ExtendedSrgb;
    surface.configure(device, config);
    extended_canvas(canvas)
}

#[cfg(not(feature = "webgl"))]
#[wasm_bindgen]
pub struct BackgroundSurface {
    canvas: HtmlCanvasElement,
    connection: Connected,
}

#[cfg(not(feature = "webgl"))]
#[wasm_bindgen(js_name=acquireBackground)]
pub async fn acquire_background(canvas: HtmlCanvasElement) -> Result<BackgroundSurface, JsValue> {
    let connection = request_device(&canvas, wgpu::PowerPreference::LowPower, wgpu::Backends::BROWSER_WEBGPU).await?;
    Ok(BackgroundSurface { canvas, connection })
}

#[cfg(not(feature = "webgl"))]
#[wasm_bindgen]
impl BackgroundSurface {
    #[wasm_bindgen(getter)]
    pub fn device(&self) -> JsValue {
        self.connection.device.as_webgpu().expect("browser WebGPU").clone().into()
    }

    #[wasm_bindgen(getter)]
    pub fn lost(&self) -> bool {
        self.connection.owner.fault.get().is_some()
    }

    #[wasm_bindgen(getter)]
    pub fn palette(&self) -> JsValue {
        self.connection.owner.palette.as_webgpu().expect("browser WebGPU").clone().into()
    }

    /// Signal a submitted palette or a return to the theme's fallback colors.
    /// Only the revision crosses into Wasm, never the pixels or swatches.
    #[wasm_bindgen(js_name=publishPalette)]
    pub fn publish_palette(&self, video: bool) {
        let owner = &self.connection.owner;
        owner.video.set(video);
        owner.generation.set(owner.generation.get().wrapping_add(1));
        for wake in owner.listeners.borrow().iter().filter_map(Weak::upgrade) {
            wake();
        }
    }

    pub fn configure(&self, hdr: bool) -> Result<bool, JsValue> {
        let Connected { adapter, device, surface, .. } = &self.connection;
        let mut config = surface
            .get_default_config(adapter, self.canvas.width().max(1), self.canvas.height().max(1))
            .ok_or("no canvas configuration")?;
        // The output is opaque already. For a canvas that says so, Chrome sets every pixel's alpha
        // once more, in a pass and a submission of its own. The canvas has a background color instead.
        config.alpha_mode = wgpu::CompositeAlphaMode::PreMultiplied;
        let caps = surface.get_capabilities(adapter);
        if hdr
            && caps.color_spaces(wgpu::TextureFormat::Rgba16Float).contains(wgpu::SurfaceColorSpaces::EXTENDED_SRGB)
            && configure_hdr(surface, device, &mut config, &self.canvas)
        {
            return Ok(true);
        }
        config.color_space = wgpu::SurfaceColorSpace::Srgb;
        config.format = caps.formats.iter().copied().find(|f| !f.has_srgb_suffix()).ok_or("no SDR format")?;
        surface.configure(device, &config);
        Ok(false)
    }
}
