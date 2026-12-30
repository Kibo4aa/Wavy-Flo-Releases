//! A picture's colours brought into sRGB from the colour space its file
//! says they are in, as the Qt program's imageInWorkingSpace brings them
//! (QColorSpace, QImage::convertToColorSpace): an ICC profile that gives
//! its colours by three primaries and their tone curves -- Display P3 (a
//! phone's photos), Adobe RGB, ProPhoto, a camera's -- or, a PNG with no
//! profile, its gamma and primaries (gAMA, cHRM; sRGB's primaries where it
//! gives none). A picture in sRGB or saying nothing is left as it is, and
//! so is one whose profile is of another kind (grey, CMYK, look-up tables).

use rayon::prelude::*;

type Matrix = [[f64; 3]; 3];

/// A tone curve: what a channel's stored value is as light (both 0 to 1).
#[derive(Clone, Debug, PartialEq)]
pub enum Curve {
    Gamma(f64),
    /// Evenly spaced along the stored values.
    Table(Vec<f64>),
    /// ICC's parametric curves: the kind (0 to 4) and g, a, b, c, d, e, f.
    Parametric(u16, [f64; 7]),
}

impl Curve {
    pub fn light(&self, x: f64) -> f64 {
        let x = x.clamp(0.0, 1.0);
        let y = match self {
            Curve::Gamma(g) => x.powf(*g),
            Curve::Table(t) => match t.len() {
                0 => x,
                1 => t[0],
                n => {
                    let at = x * (n - 1) as f64;
                    let i = (at.floor() as usize).min(n - 2);
                    let f = at - i as f64;
                    t[i] + (t[i + 1] - t[i]) * f
                }
            },
            Curve::Parametric(kind, [g, a, b, c, d, e, f]) => {
                let raised = |v: f64| if v > 0.0 { v.powf(*g) } else { 0.0 };
                match kind {
                    0 => raised(x),
                    1 => {
                        if x >= -b / a {
                            raised(a * x + b)
                        } else {
                            0.0
                        }
                    }
                    2 => {
                        if x >= -b / a {
                            raised(a * x + b) + c
                        } else {
                            *c
                        }
                    }
                    3 => {
                        if x >= *d {
                            raised(a * x + b)
                        } else {
                            c * x
                        }
                    }
                    _ => {
                        if x >= *d {
                            raised(a * x + b) + e
                        } else {
                            c * x + f
                        }
                    }
                }
            }
        };
        if y.is_finite() {
            y.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// A colour space of three primaries: its colours to the profile
/// connection space (XYZ, as seen under D50), and each channel's curve.
#[derive(Clone, Debug, PartialEq)]
pub struct Space {
    pub to_xyz: Matrix,
    pub curves: [Curve; 3],
}

fn be_u32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn be_u16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn s15_16(b: &[u8], at: usize) -> Option<f64> {
    Some(f64::from(be_u32(b, at)? as i32) / 65536.0)
}

/// The tags of a profile, by signature: their bytes.
fn tag<'a>(profile: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    let count = be_u32(profile, 128)? as usize;
    for k in 0..count.min(256) {
        let at = 132 + 12 * k;
        if profile.get(at..at + 4)? == name {
            let (offset, size) = (be_u32(profile, at + 4)? as usize, be_u32(profile, at + 8)? as usize);
            return profile.get(offset..offset.checked_add(size)?);
        }
    }
    None
}

fn xyz(profile: &[u8], name: &[u8; 4]) -> Option<[f64; 3]> {
    let t = tag(profile, name)?;
    (t.get(..4)? == b"XYZ ").then_some(())?;
    Some([s15_16(t, 8)?, s15_16(t, 12)?, s15_16(t, 16)?])
}

fn curve(profile: &[u8], name: &[u8; 4]) -> Option<Curve> {
    let t = tag(profile, name)?;
    match t.get(..4)? {
        b"curv" => {
            let n = be_u32(t, 8)? as usize;
            match n {
                0 => Some(Curve::Gamma(1.0)),
                1 => Some(Curve::Gamma(f64::from(be_u16(t, 12)?) / 256.0)),
                _ => (0..n.min(65536)).map(|k| be_u16(t, 12 + 2 * k).map(|v| f64::from(v) / 65535.0)).collect::<Option<Vec<_>>>().map(Curve::Table),
            }
        }
        b"para" => {
            let kind = be_u16(t, 8)?;
            let count = [1, 3, 4, 5, 7].get(usize::from(kind)).copied()?;
            let mut p = [0.0; 7];
            for (k, v) in p.iter_mut().enumerate().take(count) {
                *v = s15_16(t, 12 + 4 * k)?;
            }
            Some(Curve::Parametric(kind, p))
        }
        _ => None,
    }
}

/// An ICC profile's space, where it is one of three primaries and their
/// curves over XYZ; None where it is not (grey, CMYK, look-up tables) or
/// cannot be read.
pub fn from_icc(profile: &[u8]) -> Option<Space> {
    // A profile as Qt takes one (isValidIccProfile): signed, of a class that
    // describes colours, its connection space's white D50, with a white
    // point of its own; else it is left unheeded, as Qt leaves it.
    if profile.len() < 132 || profile.get(36..40)? != b"acsp" || profile.get(16..20)? != b"RGB " || profile.get(20..24)? != b"XYZ " {
        return None;
    }
    if ![b"scnr", b"mntr", b"prtr", b"spac"].iter().any(|class| profile.get(12..16) == Some(&class[..])) {
        return None;
    }
    let illuminant = [s15_16(profile, 68)?, s15_16(profile, 72)?, s15_16(profile, 76)?];
    if illuminant.iter().zip([0.9642, 1.0, 0.8249]).any(|(v, d50)| (v - d50).abs() > 2e-3) {
        return None;
    }
    xyz(profile, b"wtpt")?;
    let (r, g, b) = (xyz(profile, b"rXYZ")?, xyz(profile, b"gXYZ")?, xyz(profile, b"bXYZ")?);
    let to_xyz = [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]];
    let curves = [curve(profile, b"rTRC")?, curve(profile, b"gTRC")?, curve(profile, b"bTRC")?];
    Some(Space { to_xyz, curves })
}

fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    let mut m = [[0.0; 3]; 3];
    for (i, row) in m.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    m
}

fn apply(m: &Matrix, v: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}

fn inverse(m: &Matrix) -> Option<Matrix> {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    if det.abs() < 1e-12 || !det.is_finite() {
        return None;
    }
    let k = 1.0 / det;
    Some([
        [(m[1][1] * m[2][2] - m[1][2] * m[2][1]) * k, (m[0][2] * m[2][1] - m[0][1] * m[2][2]) * k, (m[0][1] * m[1][2] - m[0][2] * m[1][1]) * k],
        [(m[1][2] * m[2][0] - m[1][0] * m[2][2]) * k, (m[0][0] * m[2][2] - m[0][2] * m[2][0]) * k, (m[0][2] * m[1][0] - m[0][0] * m[1][2]) * k],
        [(m[1][0] * m[2][1] - m[1][1] * m[2][0]) * k, (m[0][1] * m[2][0] - m[0][0] * m[2][1]) * k, (m[0][0] * m[1][1] - m[0][1] * m[1][0]) * k],
    ])
}

/// A chromaticity's XYZ at a luminance of one.
fn of_xy((x, y): (f64, f64)) -> [f64; 3] {
    [x / y, 1.0, (1.0 - x - y) / y]
}

/// The XYZ of the profile connection space's white, D50.
const D50: [f64; 3] = [0.96422, 1.0, 0.82521];

/// QColorSpacePrimaries::toXyzMatrix: primaries' colours to XYZ, their white
/// brought to D50 (Bradford), as an ICC profile's colorants are.
fn primaries_to_xyz(white: (f64, f64), red: (f64, f64), green: (f64, f64), blue: (f64, f64)) -> Option<Matrix> {
    let (r, g, b) = (of_xy(red), of_xy(green), of_xy(blue));
    let columns = [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]];
    let w = of_xy(white);
    let s = apply(&inverse(&columns)?, w);
    let m = [0, 1, 2].map(|i| [columns[i][0] * s[0], columns[i][1] * s[1], columns[i][2] * s[2]]);
    const BRADFORD: Matrix = [[0.8951, 0.2664, -0.1614], [-0.7502, 1.7135, 0.0367], [0.0389, -0.0685, 1.0296]];
    let (from, to) = (apply(&BRADFORD, w), apply(&BRADFORD, D50));
    let scale = [[to[0] / from[0], 0.0, 0.0], [0.0, to[1] / from[1], 0.0], [0.0, 0.0, to[2] / from[2]]];
    let adapt = multiply(&inverse(&BRADFORD)?, &multiply(&scale, &BRADFORD));
    Some(multiply(&adapt, &m))
}

const SRGB_PRIMARIES: [(f64, f64); 4] = [(0.3127, 0.3290), (0.64, 0.33), (0.30, 0.60), (0.15, 0.06)];

/// sRGB's tone curve, as ICC writes it.
fn srgb_curve() -> Curve {
    Curve::Parametric(3, [2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045, 0.0, 0.0])
}

/// sRGB.
pub fn srgb() -> Space {
    let [w, r, g, b] = SRGB_PRIMARIES;
    Space { to_xyz: primaries_to_xyz(w, r, g, b).expect("sRGB's primaries"), curves: [srgb_curve(), srgb_curve(), srgb_curve()] }
}

/// A space of primaries and a gamma (QColorSpace(primaries, Gamma, g)).
pub fn from_primaries(white: (f64, f64), red: (f64, f64), green: (f64, f64), blue: (f64, f64), gamma: f64) -> Option<Space> {
    Some(Space { to_xyz: primaries_to_xyz(white, red, green, blue)?, curves: [Curve::Gamma(gamma), Curve::Gamma(gamma), Curve::Gamma(gamma)] })
}

/// Whether the space is sRGB, as near as QColorSpace's comparison asks.
pub fn is_srgb(space: &Space) -> bool {
    let s = srgb();
    let matrix = space.to_xyz.iter().flatten().zip(s.to_xyz.iter().flatten()).all(|(a, b)| (a - b).abs() < 2e-3);
    let curves = space.curves.iter().all(|c| (0..=32).all(|k| (c.light(f64::from(k) / 32.0) - s.curves[0].light(f64::from(k) / 32.0)).abs() < 2e-3));
    matrix && curves
}

/// A PNG's own colour space, as Qt's PNG reader takes it: its ICC profile
/// (`icc`, from its iCCP chunk), else sRGB where its sRGB chunk says so,
/// else its gamma (gAMA) with its primaries (cHRM, sRGB's where it gives
/// none). None: sRGB, or nothing said.
fn png_space(file: &[u8], icc: Option<&[u8]>) -> Option<Space> {
    if let Some(space) = icc.and_then(from_icc) {
        return Some(space);
    }
    let (mut gamma, mut primaries, mut srgb) = (None, None, false);
    let mut at = 8;
    while let (Some(len), Some(kind)) = (be_u32(file, at), file.get(at + 4..at + 8)) {
        let data = file.get(at + 8..at + 8 + len as usize)?;
        match kind {
            b"IDAT" | b"IEND" => break,
            b"sRGB" => srgb = true,
            b"gAMA" => gamma = be_u32(data, 0).map(|g| f64::from(g) / 100_000.0),
            b"cHRM" => {
                let v: Option<Vec<f64>> = (0..8).map(|k| be_u32(data, 4 * k).map(|n| f64::from(n) / 100_000.0)).collect();
                primaries = v.map(|v| [(v[0], v[1]), (v[2], v[3]), (v[4], v[5]), (v[6], v[7])]);
            }
            _ => {}
        }
        at += 12 + len as usize;
    }
    if srgb {
        return None;
    }
    let file_gamma = gamma.filter(|g| *g > 0.0)?;
    let [w, r, g, b] = primaries.filter(|p| p.iter().all(|(x, y)| *x > 0.0 && *y > 0.0)).unwrap_or(SRGB_PRIMARIES);
    from_primaries(w, r, g, b, 1.0 / file_gamma)
}

/// The colour space a picture file says it is in -- its ICC profile
/// (`icc`, as its decoder found it), or for a PNG its own chunks -- where
/// that is not sRGB and can be worked with.
pub fn space_of(file: &[u8], icc: Option<&[u8]>) -> Option<Space> {
    let space = if file.starts_with(b"\x89PNG\r\n\x1a\n") { png_space(file, icc) } else { icc.and_then(from_icc) }?;
    (!is_srgb(&space)).then_some(space)
}

/// Straight RGBA pixels brought from `space` into sRGB, in place (alpha as
/// it is): each channel to light by its curve, through XYZ to sRGB's
/// primaries, held to what sRGB can show, and sRGB's curve again.
pub fn to_srgb(space: &Space, rgba: &mut [u8]) {
    let s = srgb();
    let Some(back) = inverse(&s.to_xyz) else { return };
    let m = multiply(&back, &space.to_xyz).map(|row| row.map(|v| v as f32));
    let light: [Vec<f32>; 3] = [0, 1, 2].map(|c| (0..256).map(|v| space.curves[c].light(f64::from(v) / 255.0) as f32).collect());
    // Light to sRGB's 8 bits, finely enough for the darkest shades.
    const STEPS: usize = 65535;
    let encoded: Vec<u8> = (0..=STEPS)
        .map(|k| {
            let l = k as f64 / STEPS as f64;
            let v = if l <= 0.003_130_8 { 12.92 * l } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
            (v * 255.0).round().clamp(0.0, 255.0) as u8
        })
        .collect();
    rgba.par_chunks_mut(4 * 4096).for_each(|run| {
        for px in run.chunks_exact_mut(4) {
            let v = [light[0][usize::from(px[0])], light[1][usize::from(px[1])], light[2][usize::from(px[2])]];
            for (c, row) in m.iter().enumerate() {
                let l = (row[0] * v[0] + row[1] * v[1] + row[2] * v[2]).clamp(0.0, 1.0);
                px[c] = encoded[(l * STEPS as f32 + 0.5) as usize];
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A profile of primaries and curves as a maker writes one: the
    /// colorants (adapted to D50) and a parametric curve for each channel.
    pub(crate) fn profile(to_xyz: Matrix, curve: &Curve) -> Vec<u8> {
        let fixed = |v: f64| ((v * 65536.0).round() as i32).to_be_bytes();
        let mut tags: Vec<([u8; 4], Vec<u8>)> = Vec::new();
        for (k, name) in [b"rXYZ", b"gXYZ", b"bXYZ"].into_iter().enumerate() {
            let mut t = b"XYZ \0\0\0\0".to_vec();
            for row in &to_xyz {
                t.extend(fixed(row[k]));
            }
            tags.push((*name, t));
        }
        let Curve::Parametric(kind, p) = curve else { panic!("a parametric curve") };
        let mut c = b"para\0\0\0\0".to_vec();
        c.extend(kind.to_be_bytes());
        c.extend([0, 0]);
        for v in p.iter().take([1, 3, 4, 5, 7][usize::from(*kind)]) {
            c.extend(fixed(*v));
        }
        for name in [b"rTRC", b"gTRC", b"bTRC"] {
            tags.push((*name, c.clone()));
        }
        // Its white, as a version 4 display profile gives it: D50.
        let mut white = b"XYZ \0\0\0\0".to_vec();
        for v in [0.9642, 1.0, 0.8249] {
            white.extend(fixed(v));
        }
        tags.push((*b"wtpt", white));
        let mut out = vec![0u8; 128];
        out[8..12].copy_from_slice(&[4, 0x30, 0, 0]);
        out[12..16].copy_from_slice(b"mntr");
        out[16..20].copy_from_slice(b"RGB ");
        out[20..24].copy_from_slice(b"XYZ ");
        out[36..40].copy_from_slice(b"acsp");
        for (k, v) in [0.9642, 1.0, 0.8249].into_iter().enumerate() {
            out[68 + 4 * k..72 + 4 * k].copy_from_slice(&fixed(v));
        }
        out.extend((tags.len() as u32).to_be_bytes());
        let mut at = 128 + 4 + 12 * tags.len();
        let mut data = Vec::new();
        for (name, t) in &tags {
            out.extend(name);
            out.extend((at as u32).to_be_bytes());
            out.extend((t.len() as u32).to_be_bytes());
            data.extend(t);
            while data.len() % 4 != 0 {
                data.push(0);
            }
            at = 128 + 4 + 12 * tags.len() + data.len();
        }
        out.extend(data);
        let size = out.len() as u32;
        out[0..4].copy_from_slice(&size.to_be_bytes());
        out
    }

    /// Display P3: DCI-P3's primaries, D65, sRGB's curve.
    pub(crate) fn display_p3() -> Vec<u8> {
        let m = primaries_to_xyz((0.3127, 0.3290), (0.680, 0.320), (0.265, 0.690), (0.150, 0.060)).expect("P3");
        profile(m, &srgb_curve())
    }

    /// sRGB's profile as makers write it.
    fn srgb_icc() -> Vec<u8> {
        profile([[0.4360747, 0.3850649, 0.1430804], [0.2225045, 0.7168786, 0.0606169], [0.0139322, 0.0971045, 0.7141733]], &srgb_curve())
    }

    /// WAVY_ICC_OUT: the two profiles written there, and a project of four
    /// pictures there side by side -- p3.png, gamma.png, srgb.png and
    /// plain.png, made apart -- for both programs to draw. `cargo test -p
    /// wavy_media files_for_the_programs -- --ignored`.
    #[test]
    #[ignore]
    fn files_for_the_programs() {
        let Ok(out) = std::env::var("WAVY_ICC_OUT") else { return };
        let out = std::path::PathBuf::from(out);
        std::fs::write(out.join("display-p3.icc"), display_p3()).expect("written");
        std::fs::write(out.join("srgb.icc"), srgb_icc()).expect("written");
        let mut scene = wavy_core::project::Scene::default();
        (scene.width, scene.height, scene.fps, scene.frames) = (64, 16, 30, 1);
        for (k, name) in ["p3", "gamma", "srgb", "plain"].into_iter().enumerate() {
            let li = wavy_core::edit::add_layer(&mut scene, "rect", &wavy_core::project::Wtf8::new()).expect("a layer");
            let l = std::sync::Arc::make_mut(&mut scene.layers[li]);
            l.kind = wavy_core::project::Wtf8::from("image");
            l.path = wavy_core::project::Wtf8::from(out.join(format!("{name}.png")).to_string_lossy().replace('\\', "/").as_str());
            l.p[wavy_core::project::slot::POSITION_X].base = 8.0 + 16.0 * k as f64;
            l.p[wavy_core::project::slot::POSITION_Y].base = 8.0;
        }
        std::fs::write(out.join("colour-spaces.wavyflo"), wavy_core::project::write_project(&scene, false)).expect("written");
    }

    /// A Display P3 colour brought into sRGB as its standard matrix says
    /// (within a level); sRGB's own profile recognised and left alone; a
    /// grey profile not taken.
    #[test]
    fn display_p3_brought_into_srgb() {
        let space = from_icc(&display_p3()).expect("read back");
        assert!(!is_srgb(&space));
        let mut px = [200u8, 100, 50, 77];
        to_srgb(&space, &mut px);
        // The P3-to-sRGB matrix (both D65), worked out apart.
        let decode = |v: f64| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        let encode = |l: f64| 255.0 * if l <= 0.003_130_8 { 12.92 * l } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
        let p3 = [200.0, 100.0, 50.0].map(|v: f64| decode(v / 255.0));
        let to = [[1.224_940_2, -0.224_940_2, 0.0], [-0.042_056_9, 1.042_056_9, 0.0], [-0.019_637_6, -0.078_636_1, 1.098_273_7]];
        let want = [0, 1, 2].map(|i| encode((to[i][0] * p3[0] + to[i][1] * p3[1] + to[i][2] * p3[2]).clamp(0.0, 1.0)));
        for c in 0..3 {
            assert!((f64::from(px[c]) - want[c]).abs() <= 1.0, "{px:?} against {want:?}");
        }
        assert_eq!(px[3], 77, "alpha as it was");
        // sRGB's own profile, as a maker writes it: nothing to do.
        assert!(space_of(b"not a png", Some(&srgb_icc())).is_none());
        let mut grey = display_p3();
        grey[16..20].copy_from_slice(b"GRAY");
        assert!(from_icc(&grey).is_none());
        // One whose connection space's white is not D50, as Qt will not take.
        let mut odd = display_p3();
        odd[68..72].copy_from_slice(&0i32.to_be_bytes());
        assert!(from_icc(&odd).is_none());
    }

    /// A PNG's own chunks: a gamma alone is sRGB's primaries at that gamma;
    /// an sRGB chunk is sRGB; nothing said is nothing to do.
    #[test]
    fn a_png_by_its_chunks() {
        let chunk = |kind: &[u8; 4], data: &[u8]| {
            let mut c = (data.len() as u32).to_be_bytes().to_vec();
            c.extend(kind);
            c.extend(data);
            c.extend([0, 0, 0, 0]);
            c
        };
        let png = |extra: &[Vec<u8>]| {
            let mut f = b"\x89PNG\r\n\x1a\n".to_vec();
            f.extend(chunk(b"IHDR", &[0; 13]));
            for e in extra {
                f.extend(e);
            }
            f.extend(chunk(b"IDAT", &[]));
            f
        };
        let gamma = chunk(b"gAMA", &45455u32.to_be_bytes());
        let space = space_of(&png(&[gamma.clone()]), None).expect("a gamma of 2.2");
        assert!(matches!(space.curves[0], Curve::Gamma(g) if (g - 2.2).abs() < 1e-3));
        // Its primaries sRGB's: only the curve changes the colours.
        let mut px = [50u8, 128, 255, 255];
        to_srgb(&space, &mut px);
        let want = |v: f64| {
            let l = (v / 255.0).powf(1.0 / 0.45455);
            (255.0 * if l <= 0.003_130_8 { 12.92 * l } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 }).round()
        };
        for (got, wanted) in px[..3].iter().zip([50.0, 128.0, 255.0].map(want)) {
            assert!((f64::from(*got) - wanted).abs() <= 1.0, "{px:?}");
        }
        assert!(px[0] < 50, "a 2.2 gamma's dark shade darker in sRGB: {px:?}");
        assert!(space_of(&png(&[chunk(b"sRGB", &[0]), gamma]), None).is_none());
        assert!(space_of(&png(&[]), None).is_none());
    }
}
