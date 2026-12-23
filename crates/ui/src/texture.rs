//! The stage frame as an egui texture. Chromium paints into a CPU buffer; only the rectangle
//! that changed is written to one wgpu texture, registered once as an egui native texture, so
//! menus and handles draw over it.

use egui_wgpu::{RenderState, wgpu};

pub struct StageTexture {
    texture: wgpu::Texture,
    pub id: egui::TextureId,
    pub w: u32,
    pub h: u32,
    pub generation: u64,
}

impl StageTexture {
    /// Make or resize the texture so it matches `w` × `h`; returns it and whether it is new
    /// (a new texture needs the whole frame).
    pub fn ensure(slot: &mut Option<StageTexture>, rs: &RenderState, w: u32, h: u32) -> bool {
        if slot.as_ref().is_some_and(|t| t.w == w && t.h == h) {
            return false;
        }
        // Chromium's pixels are sRGB-encoded. egui draws into a gamma-space window surface without
        // re-encoding, so there the texture must be read as plain bytes; a surface that is itself
        // sRGB (the test harness) wants the sRGB view. Reading it as sRGB on a plain surface
        // decodes the colours twice: the stage came out darker and more saturated.
        let format = if rs.target_format.is_srgb() { wgpu::TextureFormat::Bgra8UnormSrgb } else { wgpu::TextureFormat::Bgra8Unorm };
        log::debug!("stage texture {format:?} on a {:?} surface", rs.target_format);
        let texture = rs.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("lythos stage"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        Self::register(slot, rs, texture, format);
        true
    }

    /// Draw from a texture the stage keeps up to date itself.
    pub fn adopt(slot: &mut Option<StageTexture>, rs: &RenderState, texture: wgpu::Texture) {
        if slot.as_ref().is_some_and(|t| t.texture == texture) {
            return;
        }
        // Chromium's pixels are sRGB-encoded: see `ensure`.
        let format = if rs.target_format.is_srgb() { wgpu::TextureFormat::Bgra8UnormSrgb } else { wgpu::TextureFormat::Bgra8Unorm };
        log::debug!("stage texture shared with Chromium, read as {format:?}");
        Self::register(slot, rs, texture, format);
    }

    fn register(slot: &mut Option<Self>, rs: &RenderState, texture: wgpu::Texture, format: wgpu::TextureFormat) {
        let view = texture.create_view(&wgpu::TextureViewDescriptor { format: Some(format), ..Default::default() });
        let mut renderer = rs.renderer.write();
        let id = match slot.take() {
            Some(old) => {
                renderer.update_egui_texture_from_wgpu_texture(&rs.device, &view, wgpu::FilterMode::Linear, old.id);
                old.id
            }
            None => renderer.register_native_texture(&rs.device, &view, wgpu::FilterMode::Linear),
        };
        let (w, h) = (texture.width(), texture.height());
        *slot = Some(StageTexture { texture, id, w, h, generation: 0 });
    }

    /// Write the rectangle `[x0, y0, x1, y1]` of `bgra` (a `w` × `h` frame) into the texture.
    pub fn write(&self, rs: &RenderState, bgra: &[u8], rect: [u32; 4]) {
        let (dw, dh) = (rect[2].saturating_sub(rect[0]), rect[3].saturating_sub(rect[1]));
        if dw == 0 || dh == 0 || rect[2] > self.w || rect[3] > self.h || bgra.len() < self.w as usize * self.h as usize * 4 {
            return;
        }
        rs.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x: rect[0], y: rect[1], z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            bgra,
            wgpu::TexelCopyBufferLayout {
                offset: u64::from((rect[1] * self.w + rect[0]) * 4),
                bytes_per_row: Some(self.w * 4),
                rows_per_image: Some(self.h),
            },
            wgpu::Extent3d { width: dw, height: dh, depth_or_array_layers: 1 },
        );
    }
}
