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

/// Chromium sometimes delivers two paints in one pump and none in the next.
/// Preserve the first paint until the window draws it. A longer stall can
/// overwrite old paints, but can never build up more than one frame of lag.
struct Frames<T> {
    latest: Option<T>,
    previous: Option<T>,
    received: u64,
    displayed: u64,
    playing: bool,
}

impl<T> Frames<T> {
    fn new() -> Self {
        Self { latest: None, previous: None, received: 0, displayed: 0, playing: false }
    }

    #[cfg(any(target_os = "macos", test))]
    fn target(&mut self, allocate: impl FnOnce() -> T) -> &T {
        // Reuse a single texture until a paint would overwrite an unseen one.
        if self.received != self.displayed {
            std::mem::swap(&mut self.latest, &mut self.previous);
        }
        self.received += 1;
        if !self.playing {
            self.displayed = self.received;
        }
        self.latest.get_or_insert_with(allocate)
    }

    fn present(&mut self, playing: bool) {
        let buffered = playing && self.received - self.displayed >= 2;
        self.displayed = self.received - u64::from(buffered);
        self.playing = playing;
        if !playing {
            self.previous = None;
        }
    }

    fn current(&self) -> Option<&T> {
        if self.displayed == self.received { self.latest.as_ref() } else { self.previous.as_ref() }
    }
}

/// One live page's owned GPU textures. Never retain a Chromium IOSurface.
pub struct GpuFrame {
    pub gpu: Gpu,
    frames: Frames<wgpu::Texture>,
}

impl GpuFrame {
    pub fn new(gpu: Gpu) -> Arc<Mutex<GpuFrame>> {
        Arc::new(Mutex::new(GpuFrame { gpu, frames: Frames::new() }))
    }

    pub fn present(&mut self, playing: bool) {
        self.frames.present(playing);
    }

    pub fn current(&self) -> Option<(u64, &wgpu::Texture)> {
        Some((self.frames.displayed, self.frames.current()?))
    }

    #[cfg(target_os = "macos")]
    /// Our texture for frames of this size, made again when the size changes.
    fn target(&mut self, w: u32, h: u32) -> wgpu::Texture {
        if self.frames.latest.as_ref().is_some_and(|t| t.width() != w || t.height() != h) {
            // A frame of the old size must never reappear after a resize.
            self.frames.present(false);
            self.frames.latest = None;
        }
        self.frames
            .target(|| {
                self.gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("lythos stage (shared)"),
                    size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Bgra8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[wgpu::TextureFormat::Bgra8UnormSrgb],
                })
            })
            .clone()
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
    }

    /// Bring `buf` up to date with the texture, for the callers that need the pixels themselves.
    pub fn read_back(&self, buf: &mut FrameBuf) {
        let Some((generation, texture)) = self.current().filter(|(g, _)| *g != buf.generation) else { return };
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
        (buf.w, buf.h, buf.generation) = (w, h, generation);
    }
}

#[cfg(target_os = "macos")]
pub use imp::receive;

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::c_void;
    use std::ptr::NonNull;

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

#[cfg(test)]
mod tests {
    use super::Frames;
    use std::cell::Cell;

    // Give each fake texture a pixel identifying the paint that last wrote it.
    // A correct generation alone would not catch an overwritten texture.
    fn paint(frames: &mut Frames<Cell<u64>>, pixel: u64) {
        frames.target(Cell::default).set(pixel);
    }

    fn check(frames: &Frames<Cell<u64>>, expected: u64) {
        assert_eq!(frames.displayed, expected);
        assert_eq!(frames.current().map(Cell::get), Some(expected));
    }

    #[test]
    fn paired_paints_fill_the_next_empty_tick_in_order() {
        let mut frames = Frames::new();
        frames.present(true);
        let mut incoming = 0;
        for (tick, count) in [1, 2, 1, 0, 2, 0, 1, 2, 1, 1, 0].into_iter().enumerate() {
            for _ in 0..count {
                incoming += 1;
                paint(&mut frames, incoming);
            }
            frames.present(true);
            check(&frames, tick as u64 + 1);
        }
        frames.present(true);
        check(&frames, incoming);
    }

    #[test]
    fn a_backlog_only_keeps_the_last_two_paints_and_reuses_their_storage() {
        let mut frames = Frames::new();
        frames.present(true);
        let mut allocations = 0;
        for pixel in 1..=100 {
            frames
                .target(|| {
                    allocations += 1;
                    Cell::new(0)
                })
                .set(pixel);
        }
        assert_eq!(allocations, 2);
        frames.present(true);
        check(&frames, 99);
        frames.present(true);
        check(&frames, 100);
    }

    #[test]
    fn steady_playback_needs_one_texture_and_stopping_publishes_the_last_paint() {
        let mut frames = Frames::new();
        frames.present(true);
        for i in 1..=10 {
            paint(&mut frames, i);
            frames.present(true);
            check(&frames, i);
            assert!(frames.previous.is_none());
        }
        paint(&mut frames, 11);
        paint(&mut frames, 12);
        frames.present(true);
        check(&frames, 11);
        frames.present(false);
        check(&frames, 12);
        assert!(frames.previous.is_none());
        paint(&mut frames, 13);
        paint(&mut frames, 14);
        check(&frames, 14);
        assert!(frames.previous.is_none());
    }
}
