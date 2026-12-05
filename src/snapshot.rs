//! `stickynotes --snapshot <file.png>`: draws the panel off screen, with the
//! same GPU path as on screen, and saves it as a PNG. For checking how it
//! looks without putting anything on the desktop (the panel is a layer-shell
//! surface, so it can't be opened somewhere hidden).
//! `--snapshot-note <id> <file.png>` draws a desktop note the same way, as
//! if it had the keyboard (so with its format bar).

use egui_wgpu::wgpu;
use std::path::Path;
use std::time::Duration;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Draws `ui` at `width`×`height` and saves it; `focused`: as if the
/// surface had the keyboard.
pub fn save(
    path: &Path,
    width: u32,
    height: u32,
    focused: bool,
    mut ui: impl FnMut(&mut egui::Ui),
) -> Result<(), String> {
    let ctx = egui::Context::default();
    let input = || egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(width as f32, height as f32),
        )),
        focused,
        ..Default::default()
    };

    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
        .map_err(|e| format!("no GPU adapter: {e}"))?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        .map_err(|e| format!("no GPU device: {e}"))?;
    let mut renderer = egui_wgpu::Renderer::new(&device, FORMAT, egui_wgpu::RendererOptions::default());

    // Fonts and the theme are set on the first frame and images load in the
    // background: run frames until nothing more is pending (or give up).
    let mut textures = egui::TexturesDelta::default();
    let mut output = ctx.run_ui(input(), &mut ui);
    for _ in 0..40 {
        textures.append(std::mem::take(&mut output.textures_delta));
        let pending = output
            .viewport_output
            .values()
            .any(|v| v.repaint_delay < Duration::from_secs(1));
        if !pending {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
        output = ctx.run_ui(input(), &mut ui);
    }
    textures.append(std::mem::take(&mut output.textures_delta));

    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("snapshot"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: [width, height], pixels_per_point: 1.0 };
    let tris = ctx.tessellate(output.shapes, output.pixels_per_point);
    for (id, deltas) in &textures.set {
        for delta in deltas {
            renderer.update_texture(&device, &queue, *id, delta);
        }
    }
    // Nothing is drawn after this frame: what is left to free doesn't matter.
    textures.clear();
    let mut encoder = device.create_command_encoder(&Default::default());
    renderer.update_buffers(&device, &queue, &mut encoder, &tris, &screen);
    {
        let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("snapshot pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        renderer.render(&mut pass.forget_lifetime(), &tris, &screen);
    }

    let row = (width * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("snapshot readback"),
        size: (row * height) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
        },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
    queue.submit(Some(encoder.finish()));
    buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| format!("GPU readback failed: {e}"))?;

    let data = buffer.slice(..).get_mapped_range().map_err(|e| format!("GPU readback failed: {e}"))?;
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        let start = (y * row) as usize;
        for px in data[start..start + (width * 4) as usize].as_chunks::<4>().0 {
            // egui draws premultiplied alpha; PNG wants it straight.
            let a = px[3];
            let un = |c: u8| if a == 0 { 0 } else { ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8 };
            pixels.extend_from_slice(&[un(px[0]), un(px[1]), un(px[2]), a]);
        }
    }
    image::RgbaImage::from_raw(width, height, pixels)
        .ok_or("bad image size")?
        .save(path)
        .map_err(|e| format!("could not write {}: {e}", path.display()))
}
