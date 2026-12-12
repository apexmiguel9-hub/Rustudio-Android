//! Pure-Rust editable polygon mesh representation for Rustudio's Edit Mode and
//! MCP modeling tools.
//!
//! Keeps shared vertices, undirected edges, and n-gon faces in part-local space
//! so both the viewport UI and MCP tools operate on the exact same geometry,
//! then exports OBJ bytes (with normals and bounds) for `MeshPart` rendering.

use std::collections::{BTreeSet, HashMap};
use glam::{Mat3, Vec3};
use serde::{Deserialize, Serialize};

use crate::mesh::MeshData;

/// Sub-element selection mode in Edit Mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ElementMode {
    #[default]
    Vertex,
    Edge,
    Face,
}

impl ElementMode {
    pub fn label(self) -> &'static str {
        match self {
            ElementMode::Vertex => "Vertex",
            ElementMode::Edge => "Edge",
            ElementMode::Face => "Face",
        }
    }
}

/// Primitive part shapes that can be converted into an `EditableMesh`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrimitiveKind {
    Block,
    Wedge,
    CornerWedge,
    Cylinder,
    Sphere,
}

/// Editable mesh in part-local coordinates.
#[derive(Debug, Clone)]
pub struct EditableMesh {
    pub vertices: Vec<Vec3>,
    pub faces: Vec<Vec<usize>>,
    /// Derived undirected edges `[min(a, b), max(a, b)]` rebuilt whenever `faces` changes.
    pub edges: Vec<[usize; 2]>,
    pub selected_vertices: BTreeSet<usize>,
    pub selected_edges: BTreeSet<usize>,
    pub selected_faces: BTreeSet<usize>,
}

impl EditableMesh {
    /// Builds an `EditableMesh` from vertices and polygon faces, computing edges.
    pub fn new(vertices: Vec<Vec3>, faces: Vec<Vec<usize>>) -> Self {
        let mut m = Self {
            vertices,
            faces,
            edges: Vec::new(),
            selected_vertices: BTreeSet::new(),
            selected_edges: BTreeSet::new(),
            selected_faces: BTreeSet::new(),
        };
        m.rebuild_edges();
        m
    }

    /// Rebuilds the deduplicated edge list from `faces`.
    pub fn rebuild_edges(&mut self) {
        let mut set = BTreeSet::new();
        for f in &self.faces {
            if f.len() < 2 {
                continue;
            }
            for i in 0..f.len() {
                let a = f[i];
                let b = f[(i + 1) % f.len()];
                if a != b {
                    set.insert(if a < b { [a, b] } else { [b, a] });
                }
            }
        }
        self.edges = set.into_iter().collect();
    }

    /// Creates an `EditableMesh` from a standard Roblox primitive shape and `size`.
    pub fn from_primitive(kind: PrimitiveKind, size: Vec3) -> Self {
        let hx = size.x * 0.5;
        let hy = size.y * 0.5;
        let hz = size.z * 0.5;
        match kind {
            PrimitiveKind::Block => {
                let v = vec![
                    Vec3::new(-hx, -hy, -hz), // 0
                    Vec3::new(hx, -hy, -hz),  // 1
                    Vec3::new(hx, hy, -hz),   // 2
                    Vec3::new(-hx, hy, -hz),  // 3
                    Vec3::new(-hx, -hy, hz),  // 4
                    Vec3::new(hx, -hy, hz),   // 5
                    Vec3::new(hx, hy, hz),    // 6
                    Vec3::new(-hx, hy, hz),   // 7
                ];
                let f = vec![
                    vec![0, 3, 2, 1], // -Z
                    vec![4, 5, 6, 7], // +Z
                    vec![0, 1, 5, 4], // -Y
                    vec![3, 7, 6, 2], // +Y
                    vec![0, 4, 7, 3], // -X
                    vec![1, 2, 6, 5], // +X
                ];
                Self::new(v, f)
            }
            PrimitiveKind::Wedge => {
                let v = vec![
                    Vec3::new(-hx, -hy, -hz), // 0 bottom-front-left
                    Vec3::new(hx, -hy, -hz),  // 1 bottom-front-right
                    Vec3::new(-hx, -hy, hz),  // 2 bottom-back-left
                    Vec3::new(hx, -hy, hz),   // 3 bottom-back-right
                    Vec3::new(-hx, hy, hz),   // 4 top-back-left
                    Vec3::new(hx, hy, hz),    // 5 top-back-right
                ];
                let f = vec![
                    vec![0, 1, 3, 2], // bottom
                    vec![2, 3, 5, 4], // back
                    vec![0, 2, 4],    // left
                    vec![1, 5, 3],    // right
                    vec![0, 4, 5, 1], // slope
                ];
                Self::new(v, f)
            }
            PrimitiveKind::CornerWedge => {
                let v = vec![
                    Vec3::new(-hx, -hy, -hz), // 0
                    Vec3::new(hx, -hy, -hz),  // 1
                    Vec3::new(hx, -hy, hz),   // 2
                    Vec3::new(-hx, -hy, hz),  // 3
                    Vec3::new(hx, hy, -hz),   // 4 apex
                ];
                let f = vec![
                    vec![0, 1, 2, 3], // bottom
                    vec![0, 4, 1],    // -Z
                    vec![1, 4, 2],    // +X
                    vec![2, 4, 3],    // +Z slope
                    vec![3, 4, 0],    // -X slope
                ];
                Self::new(v, f)
            }
            PrimitiveKind::Cylinder => {
                // Roblox Cylinder axis is X.
                let segs = 16usize;
                let mut v = Vec::with_capacity(segs * 2);
                let mut f = Vec::with_capacity(segs + 2);
                for s in 0..segs {
                    let a = (s as f32 / segs as f32) * std::f32::consts::TAU;
                    let y = a.cos() * hy;
                    let z = a.sin() * hz;
                    v.push(Vec3::new(-hx, y, z));
                    v.push(Vec3::new(hx, y, z));
                }
                for s in 0..segs {
                    let n = (s + 1) % segs;
                    f.push(vec![s * 2, s * 2 + 1, n * 2 + 1, n * 2]);
                }
                let neg_cap: Vec<usize> = (0..segs).rev().map(|s| s * 2).collect();
                let pos_cap: Vec<usize> = (0..segs).map(|s| s * 2 + 1).collect();
                f.push(neg_cap);
                f.push(pos_cap);
                Self::new(v, f)
            }
            PrimitiveKind::Sphere => {
                let rings = 8usize;
                let sectors = 16usize;
                let mut v = Vec::new();
                v.push(Vec3::new(0.0, hy, 0.0)); // top pole 0
                for r in 1..rings {
                    let phi = (r as f32 / rings as f32) * std::f32::consts::PI;
                    let y = phi.cos() * hy;
                    let sp = phi.sin();
                    for s in 0..sectors {
                        let theta = (s as f32 / sectors as f32) * std::f32::consts::TAU;
                        v.push(Vec3::new(theta.cos() * sp * hx, y, theta.sin() * sp * hz));
                    }
                }
                let bot = v.len();
                v.push(Vec3::new(0.0, -hy, 0.0));
                let mut f = Vec::new();
                for s in 0..sectors {
                    let n = (s + 1) % sectors;
                    f.push(vec![0, 1 + n, 1 + s]);
                }
                for r in 0..(rings - 2) {
                    let row0 = 1 + r * sectors;
                    let row1 = 1 + (r + 1) * sectors;
                    for s in 0..sectors {
                        let n = (s + 1) % sectors;
                        f.push(vec![row0 + s, row0 + n, row1 + n, row1 + s]);
                    }
                }
                let last_row = 1 + (rings - 2) * sectors;
                for s in 0..sectors {
                    let n = (s + 1) % sectors;
                    f.push(vec![last_row + s, last_row + n, bot]);
                }
                Self::new(v, f)
            }
        }
    }

    /// Imports an existing `MeshData` (fitted to `size`) by welding coincident vertices.
    pub fn from_mesh_data(data: &MeshData, size: Vec3) -> Self {
        let ext = (data.max - data.min).max(Vec3::splat(1e-5));
        let center = (data.max + data.min) * 0.5;
        let scale = size / ext;

        let mut vertices = Vec::new();
        let mut map: HashMap<[i64; 3], usize> = HashMap::new();
        let quant = |p: Vec3| -> [i64; 3] {
            [
                (p.x * 10_000.0).round() as i64,
                (p.y * 10_000.0).round() as i64,
                (p.z * 10_000.0).round() as i64,
            ]
        };

        let mut faces = Vec::with_capacity(data.positions.len() / 3);
        for tri in data.positions.chunks_exact(3) {
            let mut face = Vec::with_capacity(3);
            for &raw in tri {
                let p = (raw - center) * scale;
                let key = quant(p);
                let idx = *map.entry(key).or_insert_with(|| {
                    let id = vertices.len();
                    vertices.push(p);
                    id
                });
                face.push(idx);
            }
            if face[0] != face[1] && face[1] != face[2] && face[2] != face[0] {
                faces.push(face);
            }
        }
        Self::new(vertices, faces)
    }

    pub fn clear_selection(&mut self) {
        self.selected_vertices.clear();
        self.selected_edges.clear();
        self.selected_faces.clear();
    }

    pub fn select_element(&mut self, mode: ElementMode, index: usize, additive: bool) {
        if !additive {
            self.clear_selection();
        }
        match mode {
            ElementMode::Vertex if index < self.vertices.len() => {
                if additive && self.selected_vertices.contains(&index) {
                    self.selected_vertices.remove(&index);
                } else {
                    self.selected_vertices.insert(index);
                }
            }
            ElementMode::Edge if index < self.edges.len() => {
                if additive && self.selected_edges.contains(&index) {
                    self.selected_edges.remove(&index);
                } else {
                    self.selected_edges.insert(index);
                }
            }
            ElementMode::Face if index < self.faces.len() => {
                if additive && self.selected_faces.contains(&index) {
                    self.selected_faces.remove(&index);
                } else {
                    self.selected_faces.insert(index);
                }
            }
            _ => {}
        }
    }

    /// Returns deduplicated vertex indices affected by the current selection across all modes.
    pub fn selected_vertex_indices(&self) -> Vec<usize> {
        let mut out = BTreeSet::new();
        for &v in &self.selected_vertices {
            if v < self.vertices.len() {
                out.insert(v);
            }
        }
        for &e in &self.selected_edges {
            if let Some(&[a, b]) = self.edges.get(e) {
                out.insert(a);
                out.insert(b);
            }
        }
        for &f in &self.selected_faces {
            if let Some(face) = self.faces.get(f) {
                for &v in face {
                    if v < self.vertices.len() {
                        out.insert(v);
                    }
                }
            }
        }
        out.into_iter().collect()
    }

    /// Average local-space position of the currently selected vertices.
    pub fn selection_center(&self) -> Option<Vec3> {
        let ids = self.selected_vertex_indices();
        if ids.is_empty() {
            return None;
        }
        let sum: Vec3 = ids.iter().map(|&i| self.vertices[i]).sum();
        Some(sum / ids.len() as f32)
    }

    pub fn translate_selection(&mut self, delta_local: Vec3) -> usize {
        let ids = self.selected_vertex_indices();
        for &i in &ids {
            self.vertices[i] += delta_local;
        }
        ids.len()
    }

    pub fn scale_selection(&mut self, factor: Vec3, pivot: Option<Vec3>) -> usize {
        let ids = self.selected_vertex_indices();
        if ids.is_empty() {
            return 0;
        }
        let p = pivot.unwrap_or_else(|| self.selection_center().unwrap_or(Vec3::ZERO));
        for &i in &ids {
            self.vertices[i] = p + (self.vertices[i] - p) * factor;
        }
        ids.len()
    }

    pub fn rotate_selection(&mut self, rot: Mat3, pivot: Option<Vec3>) -> usize {
        let ids = self.selected_vertex_indices();
        if ids.is_empty() {
            return 0;
        }
        let p = pivot.unwrap_or_else(|| self.selection_center().unwrap_or(Vec3::ZERO));
        for &i in &ids {
            self.vertices[i] = p + rot * (self.vertices[i] - p);
        }
        ids.len()
    }

    /// Raycasts against vertices, edges, or faces in part-local space.
    /// `pick_radius` is used for Vertex/Edge proximity picking.
    pub fn raycast_element(
        &self,
        origin: Vec3,
        dir: Vec3,
        mode: ElementMode,
        pick_radius: f32,
    ) -> Option<usize> {
        let dir = dir.normalize_or_zero();
        if dir == Vec3::ZERO {
            return None;
        }
        match mode {
            ElementMode::Vertex => {
                let mut best: Option<(usize, f32)> = None;
                for (i, &v) in self.vertices.iter().enumerate() {
                    let to_v = v - origin;
                    let t = to_v.dot(dir);
                    if t <= 0.0 {
                        continue;
                    }
                    let closest = origin + dir * t;
                    let d = (v - closest).length();
                    if d <= pick_radius && best.is_none_or(|(_, bt)| t < bt) {
                        best = Some((i, t));
                    }
                }
                best.map(|(i, _)| i)
            }
            ElementMode::Edge => {
                let mut best: Option<(usize, f32)> = None;
                for (i, &[a, b]) in self.edges.iter().enumerate() {
                    let p0 = self.vertices[a];
                    let p1 = self.vertices[b];
                    if let Some((t_ray, dist)) = ray_segment_dist(origin, dir, p0, p1) {
                        if t_ray > 0.0 && dist <= pick_radius && best.is_none_or(|(_, bt)| t_ray < bt) {
                            best = Some((i, t_ray));
                        }
                    }
                }
                best.map(|(i, _)| i)
            }
            ElementMode::Face => {
                let mut best: Option<(usize, f32)> = None;
                for (fi, f) in self.faces.iter().enumerate() {
                    if f.len() < 3 {
                        continue;
                    }
                    let v0 = self.vertices[f[0]];
                    for k in 1..(f.len() - 1) {
                        let v1 = self.vertices[f[k]];
                        let v2 = self.vertices[f[k + 1]];
                        if let Some(t) = ray_triangle(origin, dir, v0, v1, v2) {
                            if best.is_none_or(|(_, bt)| t < bt) {
                                best = Some((fi, t));
                            }
                        }
                    }
                }
                best.map(|(i, _)| i)
            }
        }
    }

    /// Exports the mesh as OBJ bytes (centered around its AABB center) and returns
    /// `(obj_bytes, local_center_offset, extents)`.
    /// Centering ensures `MeshPart.Size = extents` matches 1:1 world scale when `CFrame`
    /// is shifted by `rot * local_center_offset`.
    pub fn to_obj_bytes(&self) -> (Vec<u8>, Vec3, Vec3) {
        if self.vertices.is_empty() || self.faces.is_empty() {
            return (Vec::new(), Vec3::ZERO, Vec3::splat(0.1));
        }
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        for &v in &self.vertices {
            min = min.min(v);
            max = max.max(v);
        }
        let center = (min + max) * 0.5;
        let extents = (max - min).max(Vec3::splat(0.01));

        let mut out = String::with_capacity(self.vertices.len() * 32 + self.faces.len() * 48);
        out.push_str("# Rustudio EditableMesh\n");
        for &v in &self.vertices {
            let c = v - center;
            out.push_str(&format!("v {:.6} {:.6} {:.6}\n", c.x, c.y, c.z));
        }

        let mut n_idx = 0usize;
        for f in &self.faces {
            if f.len() < 3 {
                continue;
            }
            let a = self.vertices[f[0]];
            let b = self.vertices[f[1]];
            let c = self.vertices[f[2]];
            let n = (b - a).cross(c - a).normalize_or_zero();
            let n = if n == Vec3::ZERO { Vec3::Y } else { n };
            n_idx += 1;
            out.push_str(&format!("vn {:.6} {:.6} {:.6}\n", n.x, n.y, n.z));
            for k in 1..(f.len() - 1) {
                let i0 = f[0] + 1;
                let i1 = f[k] + 1;
                let i2 = f[k + 1] + 1;
                out.push_str(&format!("f {i0}//{n_idx} {i1}//{n_idx} {i2}//{n_idx}\n"));
            }
        }
        (out.into_bytes(), center, extents)
    }

    /// Re-centers local vertices by `-center` (after shifting the host part's CFrame by `+center`).
    pub fn recenter_by(&mut self, center: Vec3) {
        if center == Vec3::ZERO {
            return;
        }
        for v in &mut self.vertices {
            *v -= center;
        }
    }

    /// Extrude selected elements (vertex / edge / face) along `dir` by `depth`.
    ///
    /// - Face mode (individual=true): each selected face extruded along its own normal.
    /// - Face mode (individual=false): whole selection extruded along shared `dir` (region).
    /// - Edge mode: creates a quad between each selected edge and its offset copy.
    /// - Vertex mode: duplicates selected vertices along `dir` (no faces yet; user can bridge later).
    ///
    /// Returns `(new_vertex_count, new_face_count)`.
    pub fn extrude_selection(
        &mut self,
        mode: ElementMode,
        dir: Vec3,
        depth: f32,
        individual: bool,
    ) -> (usize, usize) {
        let delta = dir.normalize_or_zero() * depth;

        let affected: Vec<usize> = self.selected_vertex_indices();
        if affected.is_empty() {
            return (0, 0);
        }

        // ---- Pass 1: collect every original vertex that must be duplicated,
        //          with its final displaced position. dup_map stores the index
        //          into `to_dup` (0-based), NOT the final vertex index. -------
        let mut to_dup: Vec<(usize, Vec3)> = Vec::new();
        let mut dup_map: std::collections::HashMap<usize, usize> =
            std::collections::HashMap::new();

        let ensure_dup = |v: usize,
                          pos: Vec3,
                          map: &mut std::collections::HashMap<usize, usize>,
                          list: &mut Vec<(usize, Vec3)>|
         -> usize {
            if let Some(&i) = map.get(&v) {
                return i;
            }
            let i = list.len();
            map.insert(v, i);
            list.push((v, pos));
            i
        };

        // Store faces as (original_indices, dup_relative_indices) pairs so we
        // can build final faces once we know `base` (after extending vertices).
        struct FaceBuild {
            orig: Vec<usize>,
            dup: Vec<usize>, // indices into to_dup, aligned 1:1 with `orig`
        }
        let mut face_builds: Vec<FaceBuild> = Vec::new();

        match mode {
            ElementMode::Face => {
                if individual {
                    // Each selected face extruded along its own normal.
                    for &fi in &self.selected_faces {
                        let Some(face) = self.faces.get(fi) else { continue };
                        if face.len() < 3 {
                            continue;
                        }

                        let n = face_normal(self, face);
                        let face_delta = n * depth;

                        let mut orig: Vec<usize> = Vec::with_capacity(face.len());
                        let mut dup: Vec<usize> = Vec::with_capacity(face.len());
                        for &v in face {
                            let new_pos = self.vertices[v] + face_delta;
                            let di = ensure_dup(v, new_pos, &mut dup_map, &mut to_dup);
                            orig.push(v);
                            dup.push(di);
                        }

                        // Cap face (all duplicated).
                        face_builds.push(FaceBuild {
                            orig: dup.clone(),
                            dup: vec![],
                        });

                        // Side walls: quad between each edge and its duplicate.
                        for i in 0..face.len() {
                            let a = face[i];
                            let b = face[(i + 1) % face.len()];
                            let da = ensure_dup(a, self.vertices[a] + face_delta, &mut dup_map, &mut to_dup);
                            let db = ensure_dup(b, self.vertices[b] + face_delta, &mut dup_map, &mut to_dup);
                            face_builds.push(FaceBuild {
                                orig: vec![a, b],
                                dup: vec![db, da],
                            });
                        }
                    }
                } else {
                    // Region extrude: all selected faces along shared `dir`.
                    // Duplicate every affected vertex once.
                    for &v in &affected {
                        let new_pos = self.vertices[v] + delta;
                        let _di = ensure_dup(v, new_pos, &mut dup_map, &mut to_dup);
                    }

                    // Cap: duplicate each selected face (all duplicated).
                    for &fi in &self.selected_faces {
                        let Some(face) = self.faces.get(fi) else { continue };
                        let dup: Vec<usize> =
                            face.iter().map(|&v| dup_map[&v]).collect();
                        face_builds.push(FaceBuild { orig: dup.clone(), dup: vec![] });
                    }

                    // Side walls: boundary edges of the selected region.
                    for &fi in &self.selected_faces {
                        let Some(face) = self.faces.get(fi) else { continue };
                        for i in 0..face.len() {
                            let a = face[i];
                            let b = face[(i + 1) % face.len()];
                            let mut adjacent_selected = false;
                            for &fj in &self.selected_faces {
                                if fj == fi {
                                    continue;
                                }
                                if let Some(f2) = self.faces.get(fj) {
                                    if contains_edge(f2, a, b) {
                                        adjacent_selected = true;
                                        break;
                                    }
                                }
                            }
                            if !adjacent_selected {
                                let da = dup_map[&a];
                                let db = dup_map[&b];
                                face_builds.push(FaceBuild {
                                    orig: vec![a, b],
                                    dup: vec![db, da],
                                });
                            }
                        }
                    }

                    // Remove original selected faces (they become interior / back faces).
                    let mut keep: Vec<Vec<usize>> = Vec::new();
                    for (i, f) in self.faces.drain(..).enumerate() {
                        if !self.selected_faces.contains(&i) {
                            keep.push(f);
                        }
                    }
                    self.faces = keep;
                    self.selected_faces.clear();
                }
            }
            ElementMode::Edge => {
                for &ei in &self.selected_edges {
                    if let Some(&[a, b]) = self.edges.get(ei) {
                        let da_pos = self.vertices[a] + delta;
                        let db_pos = self.vertices[b] + delta;
                        let da = ensure_dup(a, da_pos, &mut dup_map, &mut to_dup);
                        let db = ensure_dup(b, db_pos, &mut dup_map, &mut to_dup);
                        face_builds.push(FaceBuild {
                            orig: vec![a, b],
                            dup: vec![db, da],
                        });
                    }
                }
            }
            ElementMode::Vertex => {}
        }

        // ---- Pass 2: append duplicated vertices to self.vertices -------------
        let base = self.vertices.len();
        for (_orig, new_pos) in &to_dup {
            self.vertices.push(*new_pos);
        }
        let new_v_count = to_dup.len();

        // ---- Pass 3: build final faces with real vertex indices --------------
        // `base + rel` converts a to_dup-relative index into the final index.
        let mut final_faces: Vec<Vec<usize>> = Vec::with_capacity(face_builds.len());
        for fb in face_builds {
            if fb.dup.is_empty() {
                // All-duplicated face: every index is base + rel.
                final_faces.push(
                    fb.orig.iter().map(|&rel| base + rel).collect(),
                );
            } else {
                // Mixed face: `orig` entries are original indices, `dup` entries are to_dup-relative.
                // We interleave them: orig[0], orig[1], base+dup[0], base+dup[1].
                final_faces.push(vec![
                    fb.orig[0],
                    fb.orig[1],
                    base + fb.dup[0],
                    base + fb.dup[1],
                ]);
            }
        }

        let new_f_count = final_faces.len();
        self.faces.extend(final_faces);

        self.rebuild_edges();

        // Select the newly created elements.
        self.selected_vertices = (base..self.vertices.len()).collect();
        self.selected_faces = (self.faces.len() - new_f_count..self.faces.len()).collect();

        (new_v_count, new_f_count)
    }
}

fn ray_triangle(orig: Vec3, dir: Vec3, v0: Vec3, v1: Vec3, v2: Vec3) -> Option<f32> {
    let e1 = v1 - v0;
    let e2 = v2 - v0;
    let p = dir.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-7 {
        return None;
    }
    let inv = 1.0 / det;
    let s = orig - v0;
    let u = inv * s.dot(p);
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = inv * dir.dot(q);
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = inv * e2.dot(q);
    (t > 1e-5).then_some(t)
}

fn ray_segment_dist(ro: Vec3, rd: Vec3, p0: Vec3, p1: Vec3) -> Option<(f32, f32)> {
    let u = rd;
    let v = p1 - p0;
    let w = ro - p0;
    let a = u.dot(u);
    let b = u.dot(v);
    let c = v.dot(v);
    let d = u.dot(w);
    let e = v.dot(w);
    let denom = a * c - b * b;
    let (sc, tc) = if denom < 1e-7 {
        (0.0, (e / c.max(1e-7)).clamp(0.0, 1.0))
    } else {
        let sc = (b * e - c * d) / denom;
        let tc = ((a * e - b * d) / denom).clamp(0.0, 1.0);
        (sc.max(0.0), tc)
    };
    let dp = (ro + u * sc) - (p0 + v * tc);
    Some((sc, dp.length()))
}

/// Compute face normal (area-weighted Newell for n-gons).
fn face_normal(mesh: &EditableMesh, face: &[usize]) -> Vec3 {
    if face.len() < 3 {
        return Vec3::Y;
    }
    let mut normal = Vec3::ZERO;
    for i in 0..face.len() {
        let a = mesh.vertices[face[i]];
        let b = mesh.vertices[face[(i + 1) % face.len()]];
        normal += a.cross(b);
    }
    let n = normal.normalize_or_zero();
    if n == Vec3::ZERO {
        Vec3::Y
    } else {
        n
    }
}

/// Check if `face` contains edge `(a, b)` in either direction.
fn contains_edge(face: &[usize], a: usize, b: usize) -> bool {
    for i in 0..face.len() {
        let x = face[i];
        let y = face[(i + 1) % face.len()];
        if (x == a && y == b) || (x == b && y == a) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_primitive_has_8_verts_12_edges_6_faces() {
        let m = EditableMesh::from_primitive(PrimitiveKind::Block, Vec3::new(4.0, 2.0, 6.0));
        assert_eq!(m.vertices.len(), 8);
        assert_eq!(m.edges.len(), 12);
        assert_eq!(m.faces.len(), 6);
    }

    #[test]
    fn select_and_translate_face_updates_obj_bounds() {
        let mut m = EditableMesh::from_primitive(PrimitiveKind::Block, Vec3::splat(2.0));
        // Face 1 is +Z (verts 4, 5, 6, 7)
        m.select_element(ElementMode::Face, 1, false);
        let moved = m.translate_selection(Vec3::new(0.0, 0.0, 2.0));
        assert_eq!(moved, 4);
        let (bytes, center, extents) = m.to_obj_bytes();
        assert!(!bytes.is_empty());
        assert!((center.z - 1.0).abs() < 1e-4);
        assert!((extents.z - 4.0).abs() < 1e-4);
        let parsed = crate::mesh::parse(&bytes).expect("obj parse");
        assert_eq!(parsed.positions.len(), 36); // 6 quads = 12 tris = 36 verts
    }

    #[test]
    fn raycast_finds_front_face_and_vertex() {
        let m = EditableMesh::from_primitive(PrimitiveKind::Block, Vec3::splat(2.0));
        let hit_face = m.raycast_element(Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, -1.0), ElementMode::Face, 0.2);
        assert_eq!(hit_face, Some(1));
        let hit_vert = m.raycast_element(Vec3::new(1.0, 1.0, 5.0), Vec3::new(0.0, 0.0, -1.0), ElementMode::Vertex, 0.25);
        assert_eq!(hit_vert, Some(6));
    }

    #[test]
    fn extrude_face_individual_adds_cap_and_side_walls() {
        let mut m = EditableMesh::from_primitive(PrimitiveKind::Block, Vec3::splat(2.0));
        // Face 1 is +Z (verts 4, 5, 6, 7). Select it.
        m.select_element(ElementMode::Face, 1, false);
        let (nv, nf) = m.extrude_selection(ElementMode::Face, Vec3::ZERO, 1.0, true);
        assert!(nv > 0, "should create new vertices");
        assert!(nf > 0, "should create cap + side wall faces");
        assert!(!m.selected_faces.is_empty(), "new faces should be selected");
        let (_bytes, _center, extents) = m.to_obj_bytes();
        assert!((extents.z - 3.0).abs() < 0.01, "extents.z should be ~3.0, got {}", extents.z);
    }

    #[test]
    fn extrude_edge_creates_quad() {
        let mut m = EditableMesh::from_primitive(PrimitiveKind::Block, Vec3::splat(2.0));
        m.select_element(ElementMode::Edge, 0, false);
        let (nv, nf) = m.extrude_selection(ElementMode::Edge, Vec3::new(0.0, 0.0, 1.0), 1.0, false);
        assert_eq!(nv, 2, "edge extrude duplicates 2 verts");
        assert_eq!(nf, 1, "edge extrude creates 1 quad");
    }
}
