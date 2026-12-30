//! A picture's mesh with its pins on it (plugins/sway/sway.cpp): the strands
//! say where the pins are at a moment, the deformer carries the mesh after them.

use super::deform::{Deformer, PinBind};
use super::mesh::{bary_point, nearest_triangle, Mesh};
use super::strands::{Motion, Pin, Poses, Strands};
use super::vec::Vec2;

#[derive(Clone, Default)]
pub struct Rig {
    mesh: Mesh,
    deformer: Deformer,
    strands: Strands,
}

impl Rig {
    /// The mesh and the pins on it; every pin is snapped onto the mesh, to the
    /// nearest point of the picture.
    pub fn build(mesh: Mesh, pins: &[Pin]) -> Rig {
        let mut rig = Rig { mesh, ..Rig::default() };
        if rig.mesh.is_empty() || pins.is_empty() {
            return rig;
        }
        let mut binds = vec![PinBind::default(); pins.len()];
        let mut snapped = pins.to_vec();
        for (i, pin) in pins.iter().enumerate() {
            let mut b = [0.0; 3];
            let tri = nearest_triangle(&rig.mesh.rest, &rig.mesh.tris, pin.at, &mut b);
            binds[i].tri = tri;
            if tri >= 0 {
                binds[i].b = b;
                binds[i].rest = bary_point(&rig.mesh.rest, &rig.mesh.tris[tri as usize], &b);
            } else {
                binds[i].rest = pin.at;
            }
            snapped[i].at = binds[i].rest;
        }
        rig.deformer.build(&rig.mesh, &binds, 3);
        rig.strands = Strands::build(&snapped);
        rig
    }

    pub fn usable(&self) -> bool {
        !self.mesh.is_empty() && self.deformer.is_built()
    }
    /// Whether any pin sways at all.
    pub fn moves(&self) -> bool {
        self.strands.swaying() > 0
    }
    pub fn mesh(&self) -> &Mesh {
        &self.mesh
    }
    pub fn strands(&self) -> &Strands {
        &self.strands
    }

    /// Every vertex at `seconds`, each pin moved on by its offset too (one a
    /// pin, fewer leaving the rest where they are) -- a pose, on top of the
    /// sway or, with `sway` false, alone. Physics also takes the poses over
    /// time, which carry its strands' roots (`offsets` are those at
    /// `seconds`). False when nothing moves; the vertices are then where they
    /// rest (none when the rig is not usable).
    pub fn pose(&self, m: &Motion, seconds: f64, offsets: &[Vec2], sway: bool, vertices: &mut Vec<Vec2>, poses: Option<&Poses>) -> bool {
        vertices.clear();
        if !self.usable() {
            return false;
        }
        let mut pins = Vec::new();
        let mut moved = false;
        if sway && self.strands.swaying() > 0 {
            self.strands.pins_posed(m, seconds, &mut pins, poses);
            moved = true;
        } else {
            pins.extend_from_slice(self.strands.rest());
        }
        for (pin, offset) in pins.iter_mut().zip(offsets) {
            if offset.x != 0.0 || offset.y != 0.0 {
                *pin = *pin + *offset;
                moved = true;
            }
        }
        if !moved {
            vertices.extend_from_slice(&self.mesh.rest);
            return false;
        }
        self.deformer.solve(&pins, vertices);
        true
    }
}
