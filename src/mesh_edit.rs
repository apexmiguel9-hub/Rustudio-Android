//! Mesh Edit Mode state, primitive-to-MeshPart conversion, viewport overlays,
//! element picking, and gizmo-driven vertex/edge/face transformations.

use std::collections::HashMap;
use egui::{Color32, Pos2, Rect, Stroke};
use glam::{Mat3, Quat, Vec3};
use rbx_dom_weak::types::{CFrame, ContentId, Ref, Variant, Vector3};
use rbx_dom_weak::InstanceBuilder;
use rbx_dom_weak::ustr;
use rustudio_core::editable_mesh::{EditableMesh, ElementMode, PrimitiveKind};
use rustudio_core::math::Xform;

use crate::app::{Editor, Tool};

#[derive(Debug, Clone, Default)]
pub struct MeshEditState {
    pub active: bool,
    pub target: Option<Ref>,
    pub mode: ElementMode,
    pub mesh: Option<EditableMesh>,
    pub rev: u64,
    pub last_synced_mesh_id: String,
    pub history_meshes: HashMap<String, EditableMesh>,
    pub drag_start_verts: Option<Vec<Vec3>>,
    pub drag_start_xf: Option<Xform>,
    pub drag_start_pivot: Vec3,
    pub drag_start_axis_local: Vec3,
    pub drag_start_mesh_id: Option<Variant>,
    pub drag_start_size: Option<Variant>,
    pub drag_start_cf_var: Option<Variant>,
}

impl MeshEditState {
    pub fn reset(&mut self) {
        self.active = false;
        self.target = None;
        self.mesh = None;
        self.last_synced_mesh_id.clear();
        self.drag_start_verts = None;
        self.drag_start_xf = None;
        self.drag_start_mesh_id = None;
        self.drag_start_size = None;
        self.drag_start_cf_var = None;
    }
}

fn vec3_to_rbx(v: Vec3) -> Vector3 {
    Vector3::new(v.x, v.y, v.z)
}

fn xform_to_cframe(xf: &Xform) -> CFrame {
    let c0 = xf.rot.x_axis;
    let c1 = xf.rot.y_axis;
    let c2 = xf.rot.z_axis;
    CFrame::new(
        Vector3::new(xf.pos.x, xf.pos.y, xf.pos.z),
        rbx_dom_weak::types::Matrix3::new(
            Vector3::new(c0.x, c1.x, c2.x),
            Vector3::new(c0.y, c1.y, c2.y),
            Vector3::new(c0.z, c1.z, c2.z),
        ),
    )
}

fn primitive_kind_for(doc: &rustudio_core::doc::Document, r: Ref) -> Option<PrimitiveKind> {
    let class = doc.class_of(r)?;
    match class.as_str() {
        "WedgePart" => Some(PrimitiveKind::Wedge),
        "CornerWedgePart" => Some(PrimitiveKind::CornerWedge),
        "Part" | "SpawnLocation" | "Seat" | "VehicleSeat" => {
            let shape = match doc.prop(r, "Shape") {
                Some(Variant::Enum(e)) => e.to_u32(),
                _ => 1, // Block
            };
            match shape {
                0 => Some(PrimitiveKind::Sphere),
                2 => Some(PrimitiveKind::Cylinder),
                3 => Some(PrimitiveKind::Wedge),
                4 => Some(PrimitiveKind::CornerWedge),
                _ => Some(PrimitiveKind::Block),
            }
        }
        _ => None,
    }
}

impl Editor {
    /// Enters Mesh Edit Mode on `target` (or the current first selected BasePart).
    /// Converts primitive Parts to an editable MeshPart if needed.
    pub fn enter_mesh_edit_mode(&mut self, target: Option<Ref>) -> Result<Ref, String> {
        let r = target
            .or_else(|| self.game.doc.selection.first().copied())
            .ok_or_else(|| "Select a Part or MeshPart first to enter Edit Mode".to_string())?;
        if !self.game.doc.exists(r) {
            return Err("Selected instance no longer exists".into());
        }
        let class = self.game.doc.class_of(r).unwrap_or_default();
        if !rustudio_core::doc::is_a(&class, "BasePart") {
            return Err(format!("{class} is not a BasePart"));
        }

        let size = self
            .game
            .scene
            .get(r)
            .map(|p| p.size)
            .unwrap_or_else(|| match self.game.doc.prop(r, "Size") {
                Some(Variant::Vector3(v)) => Vec3::new(v.x, v.y, v.z),
                _ => Vec3::splat(4.0),
            });

        let (host_ref, editable) = if class == "MeshPart" {
            let mesh_id = match self.game.doc.prop(r, "MeshId") {
                Some(Variant::ContentId(c)) => c.as_str().to_string(),
                Some(Variant::String(s)) => s.clone(),
                _ => String::new(),
            };
            if let Some(cached) = self.mesh_edit.history_meshes.get(&mesh_id).cloned() {
                (r, cached)
            } else {
                let parsed = if let Some(bytes) = rustudio_core::assets::generated(&mesh_id) {
                    rustudio_core::mesh::parse(&bytes).ok()
                } else {
                    None
                };
                let em = match parsed {
                    Some(md) => EditableMesh::from_mesh_data(&md, size),
                    None => EditableMesh::from_primitive(PrimitiveKind::Block, size),
                };
                (r, em)
            }
        } else {
            let kind = primitive_kind_for(&self.game.doc, r).unwrap_or(PrimitiveKind::Block);
            let em = EditableMesh::from_primitive(kind, size);
            let new_ref = self.convert_part_to_meshpart(r)?;
            (new_ref, em)
        };

        self.mesh_edit.active = true;
        self.mesh_edit.target = Some(host_ref);
        self.mesh_edit.mesh = Some(editable);
        self.mesh_edit.drag_start_verts = None;
        self.select(vec![host_ref]);
        self.sync_mesh_edit_to_doc();
        Ok(host_ref)
    }

    pub fn exit_mesh_edit_mode(&mut self) {
        self.mesh_edit.reset();
    }

    /// Replaces a primitive `Part`/`WedgePart`/`CornerWedgePart` with a `MeshPart`
    /// preserving its common transform, appearance, and children.
    fn convert_part_to_meshpart(&mut self, r: Ref) -> Result<Ref, String> {
        let inst = self
            .game
            .doc
            .dom
            .get_by_ref(r)
            .ok_or_else(|| "Part not found".to_string())?;
        let parent = inst.parent();
        let name = inst.name.clone();
        let mut builder = InstanceBuilder::new("MeshPart").with_name(name);
        for key in [
            "CFrame",
            "Size",
            "Color",
            "Color3uint8",
            "Material",
            "Transparency",
            "Reflectance",
            "Anchored",
            "CanCollide",
            "CastShadow",
        ] {
            if let Some(v) = inst.properties.get(&ustr(key)) {
                builder = builder.with_property(key, v.clone());
            }
        }
        let new_ref = self.game.doc.insert(parent, builder);
        let children: Vec<Ref> = self
            .game
            .doc
            .dom
            .get_by_ref(r)
            .map(|i| i.children().to_vec())
            .unwrap_or_default();
        for ch in children {
            let _ = self.game.doc.reparent(&[ch], new_ref);
        }
        let _ = self.game.doc.remove(&[r]);
        Ok(new_ref)
    }

    /// Exports the active `EditableMesh` to OBJ, registers it in `assets::generated`,
    /// and updates the host `MeshPart`'s `MeshId`, `Size`, and `CFrame`.
    pub fn sync_mesh_edit_to_doc(&mut self) {
        self.sync_mesh_edit_inner(None, false);
    }

    fn sync_mesh_edit_inner(&mut self, base_xf: Option<Xform>, live_only: bool) {
        let Some(r) = self.mesh_edit.target else { return };
        if !self.game.doc.exists(r) {
            self.mesh_edit.reset();
            return;
        }
        let Some(mesh) = self.mesh_edit.mesh.as_mut() else { return };
        let (bytes, center, extents) = mesh.to_obj_bytes();
        if bytes.is_empty() {
            return;
        }
        self.mesh_edit.rev += 1;
        let id = format!("rbxtemp://rustudio/editmesh/{:?}_{}.obj", r, self.mesh_edit.rev);
        rustudio_core::assets::register_generated(&id, bytes);
        self.mesh_edit.last_synced_mesh_id = id.clone();

        let id_var = Variant::ContentId(ContentId::from(id.clone()));
        let size_var = Variant::Vector3(vec3_to_rbx(extents));
        let cf_var = base_xf
            .or_else(|| {
                if let Some(Variant::CFrame(cf)) = self.game.doc.prop(r, "CFrame") {
                    Some(Xform::from_cframe(&cf))
                } else {
                    None
                }
            })
            .filter(|_| center.length_squared() > 1e-8 || base_xf.is_some())
            .map(|mut xf| {
                xf.pos += xf.rot * center;
                Variant::CFrame(xform_to_cframe(&xf))
            });

        if live_only {
            self.game.doc.set_prop_live(r, ustr("MeshId"), id_var);
            self.game.doc.set_prop_live(r, ustr("Size"), size_var);
            if let Some(cfv) = cf_var {
                self.game.doc.set_prop_live(r, ustr("CFrame"), cfv);
            }
        } else {
            let mut edits = vec![
                (r, ustr("MeshId"), id_var),
                (r, ustr("Size"), size_var),
            ];
            if let Some(cfv) = cf_var {
                edits.push((r, ustr("CFrame"), cfv));
                mesh.recenter_by(center);
            }
            self.mesh_edit.history_meshes.insert(id, mesh.clone());
            self.game.doc.set_props("Mesh Edit", edits, None);
        }
    }

    /// Reloads `EditableMesh` if Undo/Redo changed the host `MeshPart`'s `MeshId`.
    pub fn refresh_mesh_edit_from_doc(&mut self) {
        if !self.mesh_edit.active || self.mesh_edit.drag_start_verts.is_some() {
            return;
        }
        let Some(r) = self.mesh_edit.target else { return };
        if !self.game.doc.exists(r) {
            self.mesh_edit.reset();
            return;
        }
        let mesh_id = match self.game.doc.prop(r, "MeshId") {
            Some(Variant::ContentId(c)) => c.as_str().to_string(),
            Some(Variant::String(s)) => s.clone(),
            _ => return,
        };
        if mesh_id == self.mesh_edit.last_synced_mesh_id {
            return;
        }
        if let Some(cached) = self.mesh_edit.history_meshes.get(&mesh_id).cloned() {
            self.mesh_edit.mesh = Some(cached);
            self.mesh_edit.last_synced_mesh_id = mesh_id;
            return;
        }
        let size = match self.game.doc.prop(r, "Size") {
            Some(Variant::Vector3(v)) => Vec3::new(v.x, v.y, v.z),
            _ => Vec3::splat(4.0),
        };
        if let Some(bytes) = rustudio_core::assets::generated(&mesh_id) {
            if let Ok(md) = rustudio_core::mesh::parse(&bytes) {
                self.mesh_edit.mesh = Some(EditableMesh::from_mesh_data(&md, size));
                self.mesh_edit.last_synced_mesh_id = mesh_id;
            }
        }
    }

    /// World-space gizmo frame `(origin, axes, half)` for the current Edit Mode selection.
    pub fn mesh_edit_gizmo_frame(&self) -> Option<(Vec3, Mat3, Vec3)> {
        if !self.mesh_edit.active || self.game.play.is_some() {
            return None;
        }
        let r = self.mesh_edit.target?;
        let mesh = self.mesh_edit.mesh.as_ref()?;
        let local_center = mesh.selection_center()?;
        let p = self.game.scene.get(r)?;
        let xf = self.mesh_edit.drag_start_xf.unwrap_or(p.xf);
        let world_pos = xf.apply(local_center);
        let axes = if self.game.local_space || self.tool == Tool::Scale {
            xf.rot
        } else {
            Mat3::IDENTITY
        };
        Some((world_pos, axes, Vec3::splat(1.25)))
    }

    /// Picks a Vertex, Edge, or Face in the viewport at screen position `p`.
    pub fn pick_mesh_edit_element(&mut self, rect: Rect, p: Pos2, additive: bool) -> bool {
        if !self.mesh_edit.active {
            return false;
        }
        let Some(r) = self.mesh_edit.target else { return false };
        let Some(sp) = self.game.scene.get(r) else { return false };
        let xf = sp.xf;
        let ray = self.game.cam.ray(rect, p);
        let inv_rot = xf.rot.transpose();
        let local_origin = inv_rot * (ray.origin - xf.pos);
        let local_dir = (inv_rot * ray.dir).normalize_or_zero();
        let center_wpp = self.game.cam.world_per_px(rect, xf.pos);
        let pick_radius = (center_wpp * 18.0).max(0.18);

        let Some(mesh) = self.mesh_edit.mesh.as_mut() else { return false };
        if let Some(idx) = mesh.raycast_element(local_origin, local_dir, self.mesh_edit.mode, pick_radius) {
            mesh.select_element(self.mesh_edit.mode, idx, additive);
        } else if !additive {
            mesh.clear_selection();
        }
        true
    }

    /// Snapshots vertices and doc properties when starting a gizmo drag in Edit Mode.
    pub fn begin_mesh_edit_drag(&mut self, world_axis: Vec3) -> bool {
        if !self.mesh_edit.active {
            return false;
        }
        let Some(r) = self.mesh_edit.target else { return false };
        let Some(sp) = self.game.scene.get(r) else { return false };
        let Some(mesh) = self.mesh_edit.mesh.as_ref() else { return false };
        let Some(pivot) = mesh.selection_center() else { return false };
        self.mesh_edit.drag_start_verts = Some(mesh.vertices.clone());
        self.mesh_edit.drag_start_xf = Some(sp.xf);
        self.mesh_edit.drag_start_pivot = pivot;
        self.mesh_edit.drag_start_axis_local = (sp.xf.rot.transpose() * world_axis).normalize_or_zero();
        self.mesh_edit.drag_start_mesh_id = self.game.doc.prop(r, "MeshId");
        self.mesh_edit.drag_start_size = self.game.doc.prop(r, "Size");
        self.mesh_edit.drag_start_cf_var = self.game.doc.prop(r, "CFrame");
        true
    }

    /// Updates vertex positions from the active gizmo drag and syncs live (without undo spam).
    pub fn update_mesh_edit_drag(&mut self, tool: Tool, axis: usize, sign: f32, amount: f32, uniform: bool) -> bool {
        if !self.mesh_edit.active {
            return false;
        }
        let Some(start_verts) = self.mesh_edit.drag_start_verts.clone() else {
            return false;
        };
        let base_xf = self.mesh_edit.drag_start_xf;
        let pivot = self.mesh_edit.drag_start_pivot;
        let axis_local = self.mesh_edit.drag_start_axis_local;
        {
            let Some(mesh) = self.mesh_edit.mesh.as_mut() else { return false };
            mesh.vertices = start_verts;
            match tool {
                Tool::Move | Tool::Extrude => {
                    mesh.translate_selection(axis_local * (amount * sign));
                }
                Tool::Rotate => {
                    let rot = Mat3::from_quat(Quat::from_axis_angle(axis_local, amount.to_radians()));
                    mesh.rotate_selection(rot, Some(pivot));
                }
                Tool::Scale => {
                    let s = (1.0 + amount * 0.25).max(0.05);
                    let factor = if uniform {
                        Vec3::splat(s)
                    } else {
                        let mut f = Vec3::ONE;
                        match axis {
                            0 => f.x = s,
                            1 => f.y = s,
                            _ => f.z = s,
                        }
                        f
                    };
                    mesh.scale_selection(factor, Some(pivot));
                }
                _ => return false,
            }
        }
        self.sync_mesh_edit_inner(base_xf, true);
        true
    }

    pub fn finish_mesh_edit_drag(&mut self) {
        if let (Some(r), Some(mesh)) = (self.mesh_edit.target, self.mesh_edit.mesh.as_mut()) {
            let (_, center, _) = mesh.to_obj_bytes();
            mesh.recenter_by(center);
            if !self.mesh_edit.last_synced_mesh_id.is_empty() {
                self.mesh_edit
                    .history_meshes
                    .insert(self.mesh_edit.last_synced_mesh_id.clone(), mesh.clone());
            }
            let mut changes = Vec::new();
            for (key, old_v) in [
                ("MeshId", self.mesh_edit.drag_start_mesh_id.take()),
                ("Size", self.mesh_edit.drag_start_size.take()),
                ("CFrame", self.mesh_edit.drag_start_cf_var.take()),
            ] {
                if let Some(new_v) = self.game.doc.prop(r, key) {
                    if old_v.as_ref() != Some(&new_v) {
                        changes.push((r, ustr(key), old_v, new_v));
                    }
                }
            }
            if !changes.is_empty() {
                self.game.doc.record_props("Mesh Edit", changes);
            }
        }
        self.mesh_edit.drag_start_verts = None;
        self.mesh_edit.drag_start_xf = None;
    }

    /// Extrude the current selection along a gizmo axis direction.
    ///
    /// `axis`: 0=X, 1=Y, 2=Z, 3=Normal (face normal per face when mode==Face).
    /// `depth`: extrusion distance in studs (local space).
    ///
    /// Returns `(new_vertices, new_faces)`.
    pub fn mesh_edit_extrude(&mut self, axis: usize, depth: f32) -> Result<(usize, usize), String> {
        if !self.mesh_edit.active {
            return Err("Not in Mesh Edit Mode".into());
        }
        let Some(r) = self.mesh_edit.target else {
            return Err("No active mesh target".into());
        };
        let Some(sp) = self.game.scene.get(r) else {
            return Err("Target part not in scene".into());
        };
        let mode = self.mesh_edit.mode;

        // Normal-axis extrude is only meaningful in Face mode (per-face normals).
        let individual = axis == 3;
        if individual && mode != ElementMode::Face {
            return Err("Normal extrude is only available in Face mode".into());
        }

        // Compute local extrusion direction from the gizmo axis.
        // For axis==3 we pass a dummy non-zero direction; it is ignored because
        // extrude_selection uses each face's own normal when individual=true.
        let local_dir = if axis == 3 {
            Vec3::Z
        } else {
            let world_dir = match axis {
                0 => Vec3::X,
                1 => Vec3::Y,
                2 => Vec3::Z,
                _ => return Err(format!("Invalid extrude axis: {axis}")),
            };
            // Transform world axis into part-local space.
            sp.xf.rot.transpose() * world_dir
        };

        let m = self.mesh_edit.mesh.as_mut().ok_or("No active EditableMesh")?;
        let (nv, nf) = m.extrude_selection(mode, local_dir, depth, individual);

        // Sync to MeshPart so it shows in viewport.
        self.sync_mesh_edit_to_doc();

        Ok((nv, nf))
    }

    /// Draws wireframe edges, vertices, and selected faces for Edit Mode in the viewport.
    pub fn draw_mesh_edit_overlay(&self, rect: Rect, painter: &egui::Painter) {
        if !self.mesh_edit.active || self.game.play.is_some() {
            return;
        }
        let Some(r) = self.mesh_edit.target else { return };
        let Some(sp) = self.game.scene.get(r) else { return };
        let Some(mesh) = self.mesh_edit.mesh.as_ref() else { return };

        let p = painter.with_clip_rect(rect);
        let xf = self.mesh_edit.drag_start_xf.unwrap_or(sp.xf);
        let proj = |local: Vec3| self.game.cam.project(rect, xf.apply(local));

        // 1. Highlight selected faces
        if self.mesh_edit.mode == ElementMode::Face || !mesh.selected_faces.is_empty() {
            for &fi in &mesh.selected_faces {
                let Some(face) = mesh.faces.get(fi) else { continue };
                let pts: Vec<Pos2> = face.iter().filter_map(|&vi| proj(mesh.vertices[vi])).collect();
                if pts.len() >= 3 {
                    p.add(egui::Shape::convex_polygon(
                        pts,
                        Color32::from_rgba_unmultiplied(255, 140, 32, 70),
                        Stroke::new(1.5, Color32::from_rgb(255, 160, 48)),
                    ));
                }
            }
        }

        // 2. Wireframe edges
        for (ei, &[a, b]) in mesh.edges.iter().enumerate() {
            let Some(pa) = proj(mesh.vertices[a]) else { continue };
            let Some(pb) = proj(mesh.vertices[b]) else { continue };
            let sel = mesh.selected_edges.contains(&ei);
            let stroke = if sel {
                Stroke::new(2.5, Color32::from_rgb(255, 160, 48))
            } else {
                Stroke::new(1.1, Color32::from_rgba_unmultiplied(120, 195, 255, 175))
            };
            p.line_segment([pa, pb], stroke);
        }

        // 3. Vertices (drawn prominently in Vertex mode, or selected vertices in any mode)
        let active_vert_ids = mesh.selected_vertex_indices();
        for (vi, &v) in mesh.vertices.iter().enumerate() {
            let sel = active_vert_ids.contains(&vi);
            if self.mesh_edit.mode != ElementMode::Vertex && !sel {
                continue;
            }
            let Some(pt) = proj(v) else { continue };
            let (rad, fill) = if sel {
                (5.0, Color32::from_rgb(255, 165, 40))
            } else {
                (3.5, Color32::from_rgb(230, 235, 245))
            };
            p.circle_filled(pt, rad, fill);
            p.circle_stroke(pt, rad, Stroke::new(1.0, Color32::from_rgb(20, 24, 30)));
        }
    }
}
