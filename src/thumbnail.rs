use crate::preview::Mesh;
use png::{BitDepth, ColorType, Encoder};
use std::f64::consts::FRAC_1_SQRT_2;

const WIDTH: usize = 208;
const HEIGHT: usize = 156;
const SAMPLES: usize = 2;
pub(crate) const REVIEW_SIZE: [usize; 2] = [1040, 780];
const PALETTE: [[u8; 3]; 5] = [
    [163, 186, 210],
    [121, 155, 187],
    [173, 184, 201],
    [146, 173, 166],
    [183, 170, 156],
];

struct Pixel {
    depth: f64,
    color: [u8; 3],
}

pub(crate) fn render(meshes: &[Mesh]) -> Result<Vec<u8>, String> {
    let meshes = meshes.iter().map(|mesh| (mesh, true)).collect::<Vec<_>>();
    render_image(&meshes, [WIDTH, HEIGHT], false)
}

pub(crate) fn render_review(
    meshes: &[(Mesh, bool)],
    assembly_frame: bool,
) -> Result<Vec<u8>, String> {
    let meshes = meshes
        .iter()
        .map(|(mesh, visible)| (mesh, *visible))
        .collect::<Vec<_>>();
    render_image(&meshes, REVIEW_SIZE, assembly_frame)
}

fn render_image(
    meshes: &[(&Mesh, bool)],
    dimensions: [usize; 2],
    assembly_frame: bool,
) -> Result<Vec<u8>, String> {
    let frame = dimensions.map(|size| size * SAMPLES);
    let [frame_width, frame_height] = frame;
    let view = meshes
        .iter()
        .map(|(mesh, visible)| {
            if !visible && !assembly_frame {
                return Vec::new();
            }

            mesh.vertices
                .iter()
                .copied()
                .map(project)
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();

    let mut lower = [f64::INFINITY; 2];
    let mut upper = [f64::NEG_INFINITY; 2];
    for vertices in &view {
        for point in vertices {
            for axis in 0..2 {
                lower[axis] = lower[axis].min(point[axis]);
                upper[axis] = upper[axis].max(point[axis]);
            }
        }
    }

    if !lower[0].is_finite() {
        return Err("No geometry to preview".into());
    }

    let size = [upper[0] - lower[0], upper[1] - lower[1]];
    let scale = ((frame_width as f64 * 0.86) / size[0]).min((frame_height as f64 * 0.86) / size[1]);
    let midpoint = [(lower[0] + upper[0]) / 2.0, (lower[1] + upper[1]) / 2.0];
    let center = [frame_width as f64 / 2.0, frame_height as f64 / 2.0];

    let mut pixels: Vec<_> = (0..frame_width * frame_height)
        .map(|_| Pixel {
            depth: f64::NEG_INFINITY,
            color: [0; 3],
        })
        .collect();
    for (index, ((mesh, visible), vertices)) in meshes.iter().zip(view).enumerate() {
        if !visible {
            continue;
        }

        for (triangle_index, triangle) in mesh.triangles.iter().enumerate() {
            let points = triangle.map(|vertex| vertices[vertex]);
            let positions = points.map(|[x, y, depth]| {
                [
                    center[0] + (x - midpoint[0]) * scale,
                    center[1] + (y - midpoint[1]) * scale,
                    depth,
                ]
            });
            let secondary = mesh
                .primary_triangles
                .is_some_and(|count| triangle_index >= count);
            let color = PALETTE[(index + usize::from(secondary)) % PALETTE.len()];
            let color = shade(color, points);
            raster_triangle(&mut pixels, frame, positions, color);
        }
    }

    encode_image(&pixels, dimensions)
}

fn project([x, y, z]: [f64; 3]) -> [f64; 3] {
    [
        (x + y) * FRAC_1_SQRT_2,
        (x - y - 2.0 * z) / 6.0_f64.sqrt(),
        (x - y + z) / 3.0_f64.sqrt(),
    ]
}

fn shade(color: [u8; 3], [a, b, c]: [[f64; 3]; 3]) -> [u8; 3] {
    let [u, v, w] = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let [x, y, z] = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let [nx, ny, nz] = [v * z - w * y, w * x - u * z, u * y - v * x];
    let length = nx.hypot(ny).hypot(nz);
    if length == 0.0 {
        return color;
    }

    let front = if nz < 0.0 { -1.0 } else { 1.0 };
    let light = ((-0.36 * nx - 0.52 * ny + 0.77 * nz) * front / length).clamp(0.0, 1.0);
    let brightness = 0.56 + 0.44 * light;
    color.map(|channel| (f64::from(channel) * brightness).round() as u8)
}

fn raster_triangle(
    pixels: &mut [Pixel],
    [frame_width, frame_height]: [usize; 2],
    [a, b, c]: [[f64; 3]; 3],
    color: [u8; 3],
) {
    let area = edge(a, b, c[0], c[1]);
    if area == 0.0 {
        return;
    }

    let left = a[0].min(b[0]).min(c[0]).floor().max(0.0) as usize;
    let right = (a[0].max(b[0]).max(c[0]).ceil() as usize).min(frame_width);
    let top = a[1].min(b[1]).min(c[1]).floor().max(0.0) as usize;
    let bottom = (a[1].max(b[1]).max(c[1]).ceil() as usize).min(frame_height);
    for y in top..bottom {
        for x in left..right {
            let [sample_x, sample_y] = [x as f64 + 0.5, y as f64 + 0.5];
            let u = edge(b, c, sample_x, sample_y) / area;
            let v = edge(c, a, sample_x, sample_y) / area;
            let w = edge(a, b, sample_x, sample_y) / area;
            if u < 0.0 || v < 0.0 || w < 0.0 {
                continue;
            }

            let depth = u * a[2] + v * b[2] + w * c[2];
            let pixel = &mut pixels[y * frame_width + x];
            if depth > pixel.depth {
                pixel.depth = depth;
                pixel.color = color;
            }
        }
    }
}

fn edge([ax, ay, _]: [f64; 3], [bx, by, _]: [f64; 3], x: f64, y: f64) -> f64 {
    (bx - ax) * (y - ay) - (by - ay) * (x - ax)
}

fn encode_image(pixels: &[Pixel], [width, height]: [usize; 2]) -> Result<Vec<u8>, String> {
    let frame_width = width * SAMPLES;
    let mut rgba = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            let mut sum = [0u16; 3];
            let mut covered = 0u16;
            for dy in 0..SAMPLES {
                for dx in 0..SAMPLES {
                    let pixel = &pixels[(y * SAMPLES + dy) * frame_width + x * SAMPLES + dx];
                    if pixel.depth.is_finite() {
                        covered += 1;
                        for (channel, value) in sum.iter_mut().zip(pixel.color) {
                            *channel += u16::from(value);
                        }
                    }
                }
            }

            let divisor = covered.max(1);
            rgba.extend(sum.map(|value| (value / divisor) as u8));
            rgba.push((covered * 255 / (SAMPLES * SAMPLES) as u16) as u8);
        }
    }

    let mut png = Vec::new();
    let mut encoder = Encoder::new(&mut png, width as u32, height as u32);
    encoder.set_color(ColorType::Rgba);
    encoder.set_depth(BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
    writer
        .write_image_data(&rgba)
        .map_err(|error| error.to_string())?;
    writer.finish().map_err(|error| error.to_string())?;
    Ok(png)
}
