//! Wavefront OBJ and its .mtl materials (readModelObj), and what every reader
//! does last: the box, the faces with no area left out, the normals the file
//! lacks, the outline's directions and the (point, normal) pairs lit once.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::math::{v3, V3};
use super::{whole_path, Corner, Material, Mesh, Picture, Triangle};

fn space_char(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | 0x0c | 0x0b)
}

/// The longest number at the start of `text`, as std::from_chars reads one,
/// and how long it is.
pub(crate) fn number_prefix(text: &[u8]) -> Option<(f32, usize)> {
    let mut i = usize::from(text.first() == Some(&b'-'));
    let lower: Vec<u8> = text[i..].iter().take(8).map(u8::to_ascii_lowercase).collect();
    for word in [&b"infinity"[..], b"inf", b"nan"] {
        if lower.starts_with(word) {
            let end = i + word.len();
            return std::str::from_utf8(&text[..end]).ok()?.parse().ok().map(|v| (v, end));
        }
    }
    let digits_from = i;
    while text.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    let mut digits = i - digits_from;
    if text.get(i) == Some(&b'.') {
        let from = i + 1;
        let mut k = from;
        while text.get(k).is_some_and(u8::is_ascii_digit) {
            k += 1;
        }
        digits += k - from;
        i = k;
    }
    if digits == 0 {
        return None;
    }
    if matches!(text.get(i), Some(b'e' | b'E')) {
        let mut k = i + 1;
        if matches!(text.get(k), Some(b'+' | b'-')) {
            k += 1;
        }
        if text.get(k).is_some_and(u8::is_ascii_digit) {
            while text.get(k).is_some_and(u8::is_ascii_digit) {
                k += 1;
            }
            i = k;
        }
    }
    std::str::from_utf8(&text[..i]).ok()?.parse().ok().map(|v| (v, i))
}

fn integer_prefix(text: &[u8]) -> Option<(i64, usize)> {
    let plus = usize::from(text.first() == Some(&b'+'));
    let mut i = plus + usize::from(text.get(plus) == Some(&b'-'));
    let from = i;
    while text.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    if i == from {
        return None;
    }
    std::str::from_utf8(&text[plus..i]).ok()?.parse::<i32>().ok().map(|v| (i64::from(v), i))
}

/// One line of an OBJ or MTL file, read word by word.
struct Line<'a> {
    at: &'a [u8],
}

impl<'a> Line<'a> {
    fn skip(&mut self) {
        while self.at.first().is_some_and(|&c| space_char(c)) {
            self.at = &self.at[1..];
        }
    }
    fn blank(&mut self) -> bool {
        self.skip();
        self.at.is_empty()
    }
    fn word(&mut self) -> &'a [u8] {
        self.skip();
        let end = self.at.iter().position(|&c| space_char(c)).unwrap_or(self.at.len());
        let (word, rest) = self.at.split_at(end);
        self.at = rest;
        word
    }
    fn number(&mut self) -> Option<f32> {
        self.skip();
        let plus = usize::from(self.at.first() == Some(&b'+'));
        let (value, used) = number_prefix(&self.at[plus..])?;
        self.at = &self.at[plus + used..];
        Some(value)
    }
    fn rest(&mut self) -> String {
        self.skip();
        let mut end = self.at.len();
        while end > 0 && space_char(self.at[end - 1]) {
            end -= 1;
        }
        String::from_utf8_lossy(&self.at[..end]).into_owned()
    }
}

fn each_line(text: &[u8], mut each: impl FnMut(&mut Line)) {
    for line in text.split(|&c| c == b'\n') {
        each(&mut Line { at: line });
    }
}

fn file_alone(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// A material's picture, by the name its .mtl gives it: beside the .mtl, or --
/// a path from another machine, a folder packed flat -- its file name alone
/// there or beside the model. The file read is added to `used`.
fn material_picture(folder: &Path, model_folder: &Path, name: &str, used: &mut Vec<String>) -> Option<Arc<Picture>> {
    let name = name.replace('\\', "/");
    if name.is_empty() {
        return None;
    }
    let alone = file_alone(&name);
    for path in [folder.join(&name), folder.join(alone), model_folder.join(alone)] {
        if !path.is_file() {
            continue;
        }
        let Some(picture) = Picture::open(&path) else { continue };
        let whole = whole_path(&path);
        if !used.contains(&whole) {
            used.push(whole);
        }
        return Some(Arc::new(picture));
    }
    None
}

/// "map_Kd -s 2 2 1 -bm 1 wood grain.png": the file, past the options.
fn picture_name(rest: &str) -> String {
    let words: Vec<&str> = rest.split(' ').filter(|w| !w.is_empty()).collect();
    let mut i = 0;
    while i < words.len() && words[i].starts_with('-') && words[i].len() > 1 {
        let option = words[i];
        i += 1;
        let most = match option {
            "-mm" => 2,
            "-o" | "-s" | "-t" => 3,
            _ => 1,
        };
        for _ in 0..most {
            let Some(&word) = words.get(i) else { break };
            if word.parse::<f64>().is_ok() || word == "on" || word == "off" || option == "-imfchan" || option == "-type" {
                i += 1;
            } else {
                break;
            }
        }
    }
    words[i.min(words.len())..].join(" ")
}

fn material_at(mesh: &mut Mesh, index: &mut HashMap<String, usize>, name: String) -> usize {
    *index.entry(name.clone()).or_insert_with(|| {
        mesh.materials.push(Material { name, ..Material::default() });
        mesh.materials.len() - 1
    })
}

fn read_materials(named: &str, folder: &Path, mesh: &mut Mesh, index: &mut HashMap<String, usize>) {
    // One file -- its name may have spaces in it -- or several side by side.
    let locate = |name: &str| -> Option<PathBuf> {
        let name = name.replace('\\', "/");
        [folder.join(&name), folder.join(file_alone(&name))].into_iter().find(|p| p.is_file())
    };
    let files: Vec<PathBuf> = match locate(named) {
        Some(path) => vec![path],
        None => named.split(' ').filter(|p| !p.is_empty()).filter_map(locate).collect(),
    };
    for path in files {
        let Ok(text) = std::fs::read(&path) else { continue };
        let here = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let read = whole_path(&path);
        if !mesh.files.contains(&read) {
            mesh.files.push(read);
        }
        let mut current: Option<usize> = None;
        let mut given_d = HashSet::new();
        each_line(&text, |line| {
            if line.blank() || line.at[0] == b'#' {
                return;
            }
            let key = line.word();
            if key == b"newmtl" {
                let name = line.rest();
                current = Some(material_at(mesh, index, name));
                return;
            }
            let Some(at) = current else { return };
            match key {
                b"Kd" => {
                    if let Some(a) = line.number() {
                        // One number: a grey.
                        let (b, c) = match line.number() {
                            Some(b) => match line.number() {
                                Some(c) => (b, c),
                                None => (a, a),
                            },
                            None => (a, a),
                        };
                        mesh.materials[at].colour = v3(a.max(0.0), b.max(0.0), c.max(0.0));
                    }
                }
                b"d" => {
                    let a = match line.number() {
                        Some(a) => a,
                        None => {
                            line.word(); // "d -halo 0.5"
                            let Some(a) = line.number() else { return };
                            a
                        }
                    };
                    mesh.materials[at].opacity = a.clamp(0.0, 1.0);
                    given_d.insert(at);
                }
                b"Tr" => {
                    // Its opposite, where d is not given too.
                    if let Some(a) = line.number() {
                        if !given_d.contains(&at) {
                            mesh.materials[at].opacity = (1.0 - a).clamp(0.0, 1.0);
                        }
                    }
                }
                b"map_Kd" => {
                    let name = picture_name(&line.rest());
                    let picture = material_picture(&here, folder, &name, &mut mesh.files);
                    mesh.materials[at].picture = picture;
                }
                _ => {}
            }
        });
    }
}

/// Each corner the file gave no normal: the triangles that meet there and face
/// within sixty degrees of this one, their normals added by area.
fn work_out_normals(m: &mut Mesh) {
    if !m.triangles.iter().any(|t| t.corners.iter().any(|c| c.normal < 0)) {
        return;
    }
    let count = m.triangles.len();
    let mut face = vec![V3::ZERO; count];
    let mut unit = vec![V3::ZERO; count];
    for (t, triangle) in m.triangles.iter().enumerate() {
        let c = &triangle.corners;
        let a = m.positions[c[0].position as usize];
        face[t] = (m.positions[c[1].position as usize] - a).cross(m.positions[c[2].position as usize] - a);
        unit[t] = face[t].normalized();
    }
    let mut start = vec![0usize; m.positions.len() + 1];
    for triangle in &m.triangles {
        for c in &triangle.corners {
            start[c.position as usize + 1] += 1;
        }
    }
    for i in 1..start.len() {
        start[i] += start[i - 1];
    }
    let mut around = vec![0usize; *start.last().unwrap_or(&0)];
    let mut fill: Vec<usize> = start[..m.positions.len()].to_vec();
    for (t, triangle) in m.triangles.iter().enumerate() {
        for c in &triangle.corners {
            around[fill[c.position as usize]] = t;
            fill[c.position as usize] += 1;
        }
    }
    let crease = (60.0f32 * std::f32::consts::PI / 180.0).cos();
    // The normals worked out at a point, shared where they agree.
    let mut made: HashMap<i32, Vec<i32>> = HashMap::new();
    for t in 0..count {
        for k in 0..3 {
            let c = m.triangles[t].corners[k];
            if c.normal >= 0 {
                continue;
            }
            let at = c.position as usize;
            let mut sum = V3::ZERO;
            for &u in &around[start[at]..start[at + 1]] {
                if unit[u].dot(unit[t]) >= crease {
                    sum += face[u];
                }
            }
            if !(sum.length_squared() > 1e-30) {
                sum = unit[t];
            }
            let sum = sum.normalized();
            let here = made.entry(c.position).or_default();
            let chosen = match here.iter().copied().find(|&n| m.normals[n as usize].dot(sum) > 0.99999) {
                Some(n) => n,
                None => {
                    let n = m.normals.len() as i32;
                    m.normals.push(sum);
                    here.push(n);
                    n
                }
            };
            m.triangles[t].corners[k].normal = chosen;
        }
    }
}

/// What every reader does last (finishMesh). `error` is said when no face is
/// left.
pub(crate) fn finish_mesh(m: &mut Mesh) {
    for n in &mut m.normals {
        let length = n.length();
        if length > 0.0 && length.is_finite() {
            *n /= length;
        }
    }
    // The box round what the faces use, then the faces with no area left out.
    let mut first = true;
    for t in &m.triangles {
        for c in &t.corners {
            let p = m.positions[c.position as usize];
            if first {
                m.low = p;
                m.high = p;
                first = false;
            }
            m.low = m.low.min(p);
            m.high = m.high.max(p);
        }
    }
    let extent = (m.high.x - m.low.x).max(m.high.y - m.low.y).max(m.high.z - m.low.z);
    let tiny = extent * extent * 1e-12;
    let positions = &m.positions;
    m.triangles.retain(|t| {
        let c = &t.corners;
        if c[0].position == c[1].position || c[1].position == c[2].position || c[0].position == c[2].position {
            return false;
        }
        let a = positions[c[0].position as usize];
        (positions[c[1].position as usize] - a).cross(positions[c[2].position as usize] - a).length() > tiny
    });
    if m.triangles.is_empty() {
        m.error = if m.positions.is_empty() { "there are no points in it" } else { "there are no faces in it" }.into();
        return;
    }
    work_out_normals(m);
    // Which way each point is pushed out for an outline: the faces round it
    // added by area, creases and all -- round every point at the same place
    // with it too, so a model cut apart at its seams stays in one piece.
    let mut first_at: HashMap<[u32; 3], usize> = HashMap::with_capacity(m.positions.len());
    let same: Vec<usize> = m.positions.iter().enumerate().map(|(i, p)| *first_at.entry([p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).or_insert(i)).collect();
    let mut sum = vec![V3::ZERO; m.positions.len()];
    for t in &m.triangles {
        let c = &t.corners;
        let a = m.positions[c[0].position as usize];
        let face = (m.positions[c[1].position as usize] - a).cross(m.positions[c[2].position as usize] - a);
        for corner in c {
            sum[same[corner.position as usize]] += face;
        }
    }
    m.rounded = (0..m.positions.len())
        .map(|i| {
            let n = sum[same[i]];
            let length = n.length();
            if length > 0.0 && length.is_finite() {
                n / length
            } else {
                V3::ZERO
            }
        })
        .collect();
    // The (point, normal) pairs, each lit once however many corners share it.
    let mut pairs: HashMap<(i32, i32), i32> = HashMap::with_capacity(m.triangles.len() * 2);
    m.lit.clear();
    let lit = &mut m.lit;
    for t in &mut m.triangles {
        for c in &mut t.corners {
            c.lit = *pairs.entry((c.position, c.normal)).or_insert_with(|| {
                lit.push((c.position, c.normal));
                lit.len() as i32 - 1
            });
        }
    }
}

/// The mesh of an OBJ file's text; `folder` is where its .mtl files and
/// pictures are looked for.
pub fn read_obj(text: &[u8], folder: &Path) -> Mesh {
    let mut m = Mesh::default();
    let mut material_index: HashMap<String, usize> = HashMap::new();
    let mut current: i32 = -1;
    let mut any_colour = false;
    let mut polygon: Vec<(i32, i32, i32)> = Vec::new();
    each_line(text, |line| {
        if line.blank() || line.at[0] == b'#' {
            return;
        }
        match line.word() {
            b"v" => {
                let read = (line.number(), line.number(), line.number());
                // A point that cannot be read keeps its number.
                let point = match read {
                    (Some(x), Some(y), Some(z)) => Some(v3(x, -y, -z)),
                    _ => None,
                };
                m.positions.push(point.unwrap_or(v3(f32::NAN, f32::NAN, f32::NAN)));
                let (mut r, mut g, mut b) = (1.0, 1.0, 1.0);
                if point.is_some() {
                    if let Some(first) = line.number() {
                        r = first;
                        match (line.number(), line.number()) {
                            (Some(second), Some(third)) => {
                                (g, b) = (second, third);
                                any_colour = true;
                            }
                            // "v x y z w": a weight, not a colour.
                            _ => (r, g, b) = (1.0, 1.0, 1.0),
                        }
                    }
                }
                m.colours.push(v3(r, g, b));
            }
            b"vn" => {
                let x = line.number();
                let y = x.and_then(|_| line.number());
                let z = y.and_then(|_| line.number());
                m.normals.push(v3(x.unwrap_or(0.0), -y.unwrap_or(0.0), -z.unwrap_or(0.0)));
            }
            b"vt" => {
                let u = line.number();
                let v = u.and_then(|_| line.number());
                m.uvs.push([u.unwrap_or(0.0), v.unwrap_or(0.0)]);
            }
            b"f" | b"fo" => {
                polygon.clear();
                let mut bad = false;
                while !line.blank() {
                    let word = line.word();
                    let Some((vi, used)) = integer_prefix(word) else {
                        bad = true;
                        break;
                    };
                    let mut q = &word[used..];
                    let (mut ti, mut ni) = (0i64, 0i64);
                    if q.first() == Some(&b'/') {
                        q = &q[1..];
                        if q.first().is_some_and(|&c| c != b'/') {
                            let Some((v, used)) = integer_prefix(q) else {
                                bad = true;
                                break;
                            };
                            ti = v;
                            q = &q[used..];
                        }
                        if q.first() == Some(&b'/') {
                            q = &q[1..];
                            if !q.is_empty() {
                                let Some((v, _)) = integer_prefix(q) else {
                                    bad = true;
                                    break;
                                };
                                ni = v;
                            }
                        }
                    }
                    // Counted from one, or back from the last read.
                    let resolve = |i: i64, count: usize| -> i64 {
                        if i > 0 {
                            i - 1
                        } else if i < 0 {
                            count as i64 + i
                        } else {
                            -1
                        }
                    };
                    let pv = resolve(vi, m.positions.len());
                    let pt = if ti != 0 { resolve(ti, m.uvs.len()) } else { -1 };
                    let mut pn = if ni != 0 { resolve(ni, m.normals.len()) } else { -1 };
                    if pv < 0
                        || pv >= m.positions.len() as i64
                        || !m.positions[pv as usize].finite()
                        || (ti != 0 && (pt < 0 || pt >= m.uvs.len() as i64))
                        || (ni != 0 && (pn < 0 || pn >= m.normals.len() as i64))
                    {
                        bad = true;
                        break;
                    }
                    // A normal of no length says nothing.
                    if pn >= 0 && !(m.normals[pn as usize].length_squared() > 1e-24 && m.normals[pn as usize].finite()) {
                        pn = -1;
                    }
                    polygon.push((pv as i32, pt as i32, pn as i32));
                }
                if bad || polygon.len() < 3 {
                    m.skipped_faces += 1;
                    return;
                }
                // A polygon of more sides as a fan from its first corner; the
                // cuts across it are not its sides.
                for k in 1..polygon.len() - 1 {
                    let edges = u8::from(k == 1) | 2 | if k + 2 == polygon.len() { 4 } else { 0 };
                    let corner = |(position, uv, normal): (i32, i32, i32)| Corner { position, normal, uv, lit: 0 };
                    m.triangles.push(Triangle { corners: [corner(polygon[0]), corner(polygon[k]), corner(polygon[k + 1])], material: current, edges });
                }
            }
            b"usemtl" => {
                // Named before (or without) its .mtl: a plain one.
                let name = line.rest();
                current = material_at(&mut m, &mut material_index, name) as i32;
            }
            b"mtllib" => {
                let named = line.rest();
                read_materials(&named, folder, &mut m, &mut material_index);
            }
            _ => {}
        }
    });
    if !any_colour {
        m.colours.clear();
    } else {
        // Some writers give 0..255.
        let most = m.colours.iter().fold(0.0f32, |most, c| most.max(c.x).max(c.y).max(c.z));
        if most > 1.5 {
            for c in &mut m.colours {
                *c /= 255.0;
            }
        }
    }
    finish_mesh(&mut m);
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cube of quads with no normals keeps its edges; its faces turned
    /// right way round; a colour, a material.
    #[test]
    fn a_cube_of_quads() {
        let text = b"# a cube\nv -1 -1 -1\nv 1 -1 -1\nv 1 1 -1\nv -1 1 -1\nv -1 -1 1\nv 1 -1 1\nv 1 1 1\nv -1 1 1\nusemtl red\n\
f 1 4 3 2\nf 5 6 7 8\nf 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf 4 1 5 8\nf 1 2\nf 1 2 99\n";
        let m = read_obj(text, Path::new("."));
        assert_eq!((m.error.as_str(), m.triangles.len(), m.skipped_faces), ("", 12, 2));
        // Turned half a turn about x: up is down the layer's y.
        assert_eq!((m.low, m.high), (v3(-1.0, -1.0, -1.0), v3(1.0, 1.0, 1.0)));
        assert_eq!(m.materials[0].name, "red");
        assert_eq!(m.normals.len(), 24);
        for t in &m.triangles {
            let c = &t.corners;
            let a = m.positions[c[0].position as usize];
            let face = (m.positions[c[1].position as usize] - a).cross(m.positions[c[2].position as usize] - a).normalized();
            assert!(c.iter().all(|c| m.normals[c.normal as usize].dot(face) > 0.99), "a flat face");
        }
        // A rounded corner points out along its diagonal.
        assert!((m.rounded[0].length() - 1.0).abs() < 1e-5);
        assert_eq!(m.triangles[0].edges, 1 | 2);
        assert_eq!(m.triangles[1].edges, 2 | 4);
        assert_eq!(number_prefix(b"1.5e2x"), Some((150.0, 5)));
        assert_eq!(number_prefix(b".5"), Some((0.5, 2)));
        assert_eq!(number_prefix(b"e5"), None);
        assert_eq!(picture_name("-s 2 2 1 -bm 1 wood grain.png"), "wood grain.png");
    }
}
