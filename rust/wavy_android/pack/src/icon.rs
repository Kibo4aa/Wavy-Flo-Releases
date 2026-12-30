//! The program's icon the way Android wants one: a ground of one color, cut by each phone
//! into a shape of its own, and before it the sign, within what every shape leaves whole.

/// The logo laid into a square of 432 (108 points of the finest screens), of which the
/// middle two thirds are seen; and the color it stands on, which fills the rest.
pub fn front(logo: &[u8]) -> Result<(Vec<u8>, u32), String> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(logo));
    reader.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = reader.read_info().map_err(|e| format!("the logo: {e}"))?;
    let mut pixels = vec![0; reader.output_buffer_size().ok_or("the logo is too large")?];
    let info = reader.next_frame(&mut pixels).map_err(|e| format!("the logo: {e}"))?;
    if info.color_type != png::ColorType::Rgba {
        return Err("the logo is not in color".into());
    }
    let (w, h) = (info.width as usize, info.height as usize);
    // The color of its edge, half way down.
    let ground: [u8; 3] = std::array::from_fn(|c| pixels[4 * (h / 2 * w + 2) + c]);

    const SIDE: usize = 432;
    /// The logo with its own ground is as wide as what is seen, a circle of which is left
    /// whole by every shape; its sign is a little narrower than that.
    const LOGO: usize = 264;
    const BORDER: usize = (SIDE - LOGO) / 2;
    let mut out = vec![0u8; 4 * SIDE * SIDE];
    for (k, pixel) in out.chunks_exact_mut(4).enumerate() {
        let (x, y) = (k % SIDE, k / SIDE);
        pixel.copy_from_slice(&[ground[0], ground[1], ground[2], 255]);
        let inside = |n: usize| (BORDER..BORDER + LOGO).contains(&n);
        if !inside(x) || !inside(y) {
            continue;
        }
        // The mean of what of the logo falls into the pixel, by how much of each does.
        let span = |n: usize, size: usize| {
            let scale = size as f64 / LOGO as f64;
            ((n - BORDER) as f64 * scale, (n - BORDER + 1) as f64 * scale)
        };
        let ((x0, x1), (y0, y1)) = (span(x, w), span(y, h));
        let (mut sum, mut all) = ([0.0f64; 3], 0.0);
        for sy in y0 as usize..(y1.ceil() as usize).min(h) {
            for sx in x0 as usize..(x1.ceil() as usize).min(w) {
                let part = |s: usize, from: f64, to: f64| (to.min(s as f64 + 1.0) - from.max(s as f64)).max(0.0);
                let weight = part(sx, x0, x1) * part(sy, y0, y1);
                let from = &pixels[4 * (sy * w + sx)..][..4];
                let alpha = f64::from(from[3]) / 255.0;
                for c in 0..3 {
                    // (Mixed as light, not as numbers.)
                    let light = |v: u8| (f64::from(v) / 255.0).powf(2.2);
                    sum[c] += weight * (light(from[c]) * alpha + light(ground[c]) * (1.0 - alpha));
                }
                all += weight;
            }
        }
        for c in 0..3 {
            pixel[c] = ((sum[c] / all).powf(1.0 / 2.2) * 255.0).round() as u8;
        }
    }
    let mut file = Vec::new();
    let mut writer = png::Encoder::new(&mut file, SIDE as u32, SIDE as u32);
    writer.set_color(png::ColorType::Rgba);
    writer.set_depth(png::BitDepth::Eight);
    writer.set_compression(png::Compression::High);
    let done = writer.write_header().and_then(|mut w| w.write_image_data(&out));
    done.map_err(|e| format!("the icon: {e}"))?;
    let [r, g, b] = ground.map(u32::from);
    Ok((file, 0xff00_0000 | r << 16 | g << 8 | b))
}
