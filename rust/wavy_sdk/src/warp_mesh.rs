//! The Liquify effect's warp (Wavy-Motion) and the Warp Brush that paints it
//! (the viewer's tool): one grid of offsets over the layer's box, kept as the
//! effect's WFX_DATA "mesh", read and written alike by the effect and the host.
//!
//! The picture at a point of the box is what lay at that point plus the offset
//! there: the offsets say where each place reads from, in layer pixels. Nodes
//! are `spacing` layer pixels apart, the first on the box's top-left corner;
//! between them the offset is taken straight across (bilinear); off the grid
//! it is nought, so nothing is carried beyond the box.
//!
//! Kept as: "WARP" (four bytes), the version (1), columns, rows (int32 each),
//! the spacing (float32), then columns * rows pairs of float32 (x, y), a row at
//! a time, all little-endian.

pub const VERSION: u32 = 1;
/// Nodes along the longer side, at most.
pub const LONGEST_NODES: i32 = 129;

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Mesh {
    pub columns: i32,
    pub rows: i32,
    pub spacing: f32,
    /// (x, y) for each node, a row at a time.
    pub offsets: Vec<f32>,
}

impl Mesh {
    pub fn empty(&self) -> bool {
        self.columns < 2 || self.rows < 2 || !(self.spacing > 0.0) || self.offsets.len() != self.columns as usize * self.rows as usize * 2
    }
}

/// A grid laid over a box `width` by `height` layer pixels, every offset
/// nought: nodes no closer than two pixels, no more than LONGEST_NODES along
/// the longer side.
pub fn fitted(width: f64, height: f64) -> Mesh {
    let mut m = Mesh::default();
    if !(width > 0.0 && height > 0.0) || !width.is_finite() || !height.is_finite() {
        return m;
    }
    let longer = width.max(height);
    m.spacing = (longer / f64::from(LONGEST_NODES - 1)).ceil().max(2.0) as f32;
    m.columns = (width / f64::from(m.spacing)).ceil() as i32 + 1;
    m.rows = (height / f64::from(m.spacing)).ceil() as i32 + 1;
    m.offsets = vec![0.0; m.columns as usize * m.rows as usize * 2];
    m
}

pub fn encode(m: &Mesh) -> Vec<u8> {
    if m.empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(20 + m.offsets.len() * 4);
    out.extend_from_slice(b"WARP");
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&m.columns.to_le_bytes());
    out.extend_from_slice(&m.rows.to_le_bytes());
    out.extend_from_slice(&m.spacing.to_le_bytes());
    for v in &m.offsets {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// None for anything that is not a warp kept as above.
pub fn decode(bytes: &[u8]) -> Option<Mesh> {
    if bytes.len() < 20 || &bytes[..4] != b"WARP" {
        return None;
    }
    let word = |at: usize| [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]];
    let version = u32::from_le_bytes(word(4));
    let columns = i32::from_le_bytes(word(8));
    let rows = i32::from_le_bytes(word(12));
    let spacing = f32::from_le_bytes(word(16));
    if version != VERSION || columns < 2 || rows < 2 || columns > 4096 || rows > 4096 || !(spacing > 0.0) || !spacing.is_finite() {
        return None;
    }
    let count = columns as usize * rows as usize * 2;
    if bytes.len() != 20 + count * 4 {
        return None;
    }
    let offsets = bytes[20..]
        .chunks_exact(4)
        .map(|b| {
            let v = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            if v.is_finite() {
                v
            } else {
                0.0
            }
        })
        .collect();
    Some(Mesh { columns, rows, spacing, offsets })
}

/// The offset at a point of the box, in layer pixels.
pub fn offset_at(m: &Mesh, x: f64, y: f64) -> (f32, f32) {
    if m.empty() {
        return (0.0, 0.0);
    }
    let (gx, gy) = (x / f64::from(m.spacing), y / f64::from(m.spacing));
    if !(gx >= 0.0 && gy >= 0.0 && gx <= f64::from(m.columns - 1) && gy <= f64::from(m.rows - 1)) {
        return (0.0, 0.0);
    }
    let (x0, y0) = ((gx as i32).min(m.columns - 2), (gy as i32).min(m.rows - 2));
    let (tx, ty) = ((gx - f64::from(x0)) as f32, (gy - f64::from(y0)) as f32);
    let a = (y0 as usize * m.columns as usize + x0 as usize) * 2;
    let c = a + m.columns as usize * 2;
    let (wa, wb, wc, wd) = ((1.0 - tx) * (1.0 - ty), tx * (1.0 - ty), (1.0 - tx) * ty, tx * ty);
    let o = &m.offsets;
    (
        o[a] * wa + o[a + 2] * wb + o[c] * wc + o[c + 2] * wd,
        o[a + 1] * wa + o[a + 3] * wb + o[c + 1] * wc + o[c + 3] * wd,
    )
}

/// The longest offset anywhere, in layer pixels.
pub fn longest(m: &Mesh) -> f64 {
    m.offsets.chunks_exact(2).fold(0.0, |most: f64, o| most.max(f64::from(o[0]).hypot(f64::from(o[1]))))
}

/// The part of the box the warp changes (left, top, right, bottom), in layer
/// pixels: the nodes with an offset and the cells round them. None where
/// nothing is warped.
pub fn warped_area(m: &Mesh) -> Option<(f64, f64, f64, f64)> {
    if m.empty() {
        return None;
    }
    let (mut lo, mut hi, mut up, mut down) = (m.columns, -1, m.rows, -1);
    for r in 0..m.rows {
        for c in 0..m.columns {
            let i = (r as usize * m.columns as usize + c as usize) * 2;
            if m.offsets[i] == 0.0 && m.offsets[i + 1] == 0.0 {
                continue;
            }
            lo = lo.min(c);
            hi = hi.max(c);
            up = up.min(r);
            down = down.max(r);
        }
    }
    if hi < 0 {
        return None;
    }
    let s = f64::from(m.spacing);
    Some((f64::from(lo - 1) * s, f64::from(up - 1) * s, f64::from(hi + 1) * s, f64::from(down + 1) * s))
}

/// What the brush does where it is pressed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Push,
    TwirlClockwise,
    TwirlCounterclockwise,
    Pinch,
    Bloat,
    Restore,
}

/// How much of the brush reaches a place `distance` from its middle: all of it
/// at the middle, none at its edge, smoothly between.
pub fn falloff(distance: f64, radius: f64) -> f64 {
    if !(radius > 0.0) || distance >= radius {
        return 0.0;
    }
    let q = 1.0 - (distance * distance) / (radius * radius);
    q * q
}

/// One dab of the brush, at (cx, cy) in the box's layer pixels, `radius` layer
/// pixels round, `pressure` 0..1. Push carries what is under the brush by
/// `moved`, how far the pointer went since the dab before; the twirls turn it
/// about the middle, Pinch draws it in, Bloat swells it out, Restore takes the
/// warp back towards none. Each dab is laid over the warp already there.
pub fn dab(m: &mut Mesh, tool: Tool, cx: f64, cy: f64, radius: f64, pressure: f64, moved: (f64, f64)) {
    if m.empty() || !(radius > 0.0) || !(pressure > 0.0) {
        return;
    }
    let pressure = pressure.min(1.0);
    let s = f64::from(m.spacing);
    let c0 = (((cx - radius) / s).floor() as i32).max(0);
    let c1 = (((cx + radius) / s).ceil() as i32).min(m.columns - 1);
    let r0 = (((cy - radius) / s).floor() as i32).max(0);
    let r1 = (((cy + radius) / s).ceil() as i32).min(m.rows - 1);
    if c0 > c1 || r0 > r1 {
        return;
    }
    let before = if tool == Tool::Restore { Mesh::default() } else { m.clone() };
    let turn = match tool {
        Tool::TwirlClockwise => 1.0,
        Tool::TwirlCounterclockwise => -1.0,
        _ => 0.0,
    } * 0.12
        * pressure;
    let squeeze = match tool {
        Tool::Pinch => 1.0,
        Tool::Bloat => -1.0,
        _ => 0.0,
    } * 0.08
        * pressure;
    let columns = m.columns as usize;
    for r in r0..=r1 {
        for c in c0..=c1 {
            let (nx, ny) = (f64::from(c) * s, f64::from(r) * s);
            let w = falloff((nx - cx).hypot(ny - cy), radius);
            if w <= 0.0 {
                continue;
            }
            let i = (r as usize * columns + c as usize) * 2;
            if tool == Tool::Restore {
                let keep = 1.0 - (0.35 * pressure * w).min(1.0);
                let o = &mut m.offsets[i..i + 2];
                o[0] = (f64::from(o[0]) * keep) as f32;
                o[1] = (f64::from(o[1]) * keep) as f32;
                if o[0].abs() < 1e-3 && o[1].abs() < 1e-3 {
                    o[0] = 0.0;
                    o[1] = 0.0;
                }
                continue;
            }
            // Where this node now reads from, before the warp already there.
            let (mut read_x, mut read_y) = (nx, ny);
            if tool == Tool::Push {
                read_x -= moved.0 * w * pressure;
                read_y -= moved.1 * w * pressure;
            } else if turn != 0.0 {
                let a = -turn * w;
                let (sn, cs) = (a.sin(), a.cos());
                let (px, py) = (nx - cx, ny - cy);
                read_x = cx + px * cs - py * sn;
                read_y = cy + px * sn + py * cs;
            } else if squeeze != 0.0 {
                read_x += (nx - cx) * squeeze * w;
                read_y += (ny - cy) * squeeze * w;
            }
            let (mut old_x, mut old_y) = offset_at(&before, read_x, read_y);
            // Off the grid the old warp is taken from the node itself.
            if !(read_x >= 0.0
                && read_y >= 0.0
                && read_x <= f64::from(m.columns - 1) * s
                && read_y <= f64::from(m.rows - 1) * s)
            {
                old_x = before.offsets[i];
                old_y = before.offsets[i + 1];
            }
            m.offsets[i] = (read_x - nx + f64::from(old_x)) as f32;
            m.offsets[i + 1] = (read_y - ny + f64::from(old_y)) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_warp_survives_being_kept() {
        let mut m = fitted(400.0, 300.0);
        dab(&mut m, Tool::Push, 200.0, 150.0, 60.0, 1.0, (10.0, -4.0));
        assert!(longest(&m) > 5.0);
        assert_eq!(decode(&encode(&m)), Some(m.clone()));
        let (dx, dy) = offset_at(&m, 200.0, 150.0);
        // The middle reads from where the push came from.
        assert!(dx < -5.0 && dy > 2.0, "{dx} {dy}");
        assert!(warped_area(&m).is_some());
        for _ in 0..80 {
            dab(&mut m, Tool::Restore, 200.0, 150.0, 200.0, 1.0, (0.0, 0.0));
        }
        assert!(longest(&m) < 0.1);
    }
}
