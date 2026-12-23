//! Frames that stay on the GPU. Chromium paints into an IOSurface and hands it over; it is
//! copied, GPU to GPU, into a texture of ours that the interface draws directly. No pixel
//! crosses to main memory unless something asks for the picture (a screenshot, the show's hold).
//!
//! macOS only. Elsewhere, and with `LYTHOS_CPU_FRAMES` set, pages paint into a CPU buffer.

use std::sync::{Arc, Mutex};

use lythos_ui::wgpu;

use crate::osr::FrameBuf;

/// The device the interface draws with.
#[derive(Clone)]
pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl Gpu {
    /// Whether shared frames can be received on this device.
    pub fn supported(&self) -> bool {
        imp::supported(&self.device)
    }
}

/// One page's frame on the GPU.
pub struct GpuFrame {
    pub gpu: Gpu,
    pub texture: Option<wgpu::Texture>,
    /// Rises with every frame received.
    pub generation: u64,
}

impl GpuFrame {
    pub fn new(gpu: Gpu) -> Arc<Mutex<GpuFrame>> {
        Arc::new(Mutex::new(GpuFrame { gpu, texture: None, generation: 0 }))
    }

    #[cfg(target_os = "macos")]
    /// Our texture for frames of this size, made again when the size changes.
    fn target(&mut self, w: u32, h: u32) -> wgpu::Texture {
        if let Some(t) = self.texture.as_ref().filter(|t| t.width() == w && t.height() == h) {
            return t.clone();
        }
        let t = self.gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("lythos stage (shared)"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Bgra8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[wgpu::TextureFormat::Bgra8UnormSrgb],
        });
        self.texture = Some(t.clone());
        t
    }

    #[cfg(target_os = "macos")]
    /// Copy the top left `w` × `h` of `source` into our texture, and wait for the GPU: Chromium
    /// takes the source back as soon as its paint call returns.
    fn take(&mut self, source: &wgpu::Texture, w: u32, h: u32) {
        let target = self.target(w, h);
        let mut encoder = self.gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("lythos stage copy") });
        encoder.copy_texture_to_texture(
            source.as_image_copy(),
            target.as_image_copy(),
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        let submitted = self.gpu.queue.submit([encoder.finish()]);
        if let Err(e) = self.gpu.device.poll(wgpu::PollType::Wait { submission_index: Some(submitted), timeout: None }) {
            log::warn!("waiting for the stage copy: {e}");
        }
        self.generation += 1;
    }

    /// Bring `buf` up to date with the texture, for the callers that need the pixels themselves.
    pub fn read_back(&self, buf: &mut FrameBuf) {
        let Some(texture) = self.texture.as_ref().filter(|_| buf.generation != self.generation) else { return };
        let (w, h) = (texture.width(), texture.height());
        let row = w * 4;
        let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let out = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lythos stage read-back"),
            size: u64::from(padded) * u64::from(h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("lythos stage read-back") });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &out,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: Some(h) },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        let submitted = self.gpu.queue.submit([encoder.finish()]);
        out.map_async(wgpu::MapMode::Read, .., |_| {});
        if let Err(e) = self.gpu.device.poll(wgpu::PollType::Wait { submission_index: Some(submitted), timeout: None }) {
            log::warn!("reading the stage back: {e}");
            return;
        }
        let Ok(mapped) = out.get_mapped_range(..) else { return };
        buf.bgra.clear();
        buf.bgra.reserve((row * h) as usize);
        for line in mapped.chunks_exact(padded as usize) {
            buf.bgra.extend_from_slice(&line[..row as usize]);
        }
        (buf.w, buf.h, buf.generation) = (w, h, self.generation);
    }
}

#[cfg(target_os = "macos")]
pub use imp::receive;

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::c_void;
    use std::ptr::NonNull;

    use lythos_ui::wgpu;
    use objc2_io_surface::IOSurfaceRef;
    use objc2_metal::{MTLDevice, MTLPixelFormat, MTLTextureDescriptor, MTLTextureType, MTLTextureUsage};
    use wgpu::hal::api::Metal;

    use super::GpuFrame;

    #[allow(unsafe_code)]
    pub fn supported(device: &wgpu::Device) -> bool {
        // SAFETY: the guard is only asked whether it exists, and dropped here.
        unsafe { device.as_hal::<Metal>().is_some() }
    }

    /// Copy the frame in `surface` (an IOSurface from `on_accelerated_paint`, BGRA) into `frame`.
    /// `content` is the part of it that holds the page.
    pub fn receive(frame: &mut GpuFrame, surface: *mut c_void, coded: (u32, u32), content: (u32, u32)) {
        let (w, h) = (content.0.min(coded.0), content.1.min(coded.1));
        if w == 0 || h == 0 {
            return;
        }
        let Some(source) = import(&frame.gpu.device, surface, coded) else {
            log::warn!("Chromium's shared frame could not be opened");
            return;
        };
        frame.take(&source, w, h);
    }

    /// The IOSurface as a wgpu texture, sharing its memory.
    #[allow(unsafe_code)]
    fn import(device: &wgpu::Device, surface: *mut c_void, (w, h): (u32, u32)) -> Option<wgpu::Texture> {
        let surface = NonNull::new(surface.cast::<IOSurfaceRef>())?;
        let format = wgpu::TextureFormat::Bgra8Unorm;
        let size = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
        // SAFETY: CEF passes a live IOSurface of `coded_size` BGRA pixels, valid until its paint
        // call returns. The Metal texture made over it lives no longer than that: `receive`
        // copies from it and waits for the copy before returning. It comes from the same Metal
        // device as the wgpu device it is wrapped for, and matches the descriptor given.
        unsafe {
            let descriptor = MTLTextureDescriptor::new();
            descriptor.setTextureType(MTLTextureType::Type2D);
            descriptor.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
            descriptor.setWidth(w as usize);
            descriptor.setHeight(h as usize);
            descriptor.setUsage(MTLTextureUsage::ShaderRead);
            let raw = device.as_hal::<Metal>()?.raw_device().newTextureWithDescriptor_iosurface_plane(&descriptor, surface.as_ref(), 0)?;
            let hal = <Metal as wgpu::hal::Api>::Device::texture_from_raw(
                raw,
                format,
                MTLTextureType::Type2D,
                1,
                1,
                wgpu::hal::CopyExtent { width: w, height: h, depth: 1 },
                None,
            );
            Some(device.create_texture_from_hal::<Metal>(
                hal,
                &wgpu::TextureDescriptor {
                    label: Some("chromium frame"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                },
                wgpu::TextureUses::COPY_SRC,
            ))
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    pub fn supported(_: &lythos_ui::wgpu::Device) -> bool {
        false
    }
}
