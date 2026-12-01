use crate::model::{Part, micrometres, mm, valid_name};
use crate::preview::Mesh;
use crate::surface::{SectionPath, SectionShell, SurfaceShell};
use manifold_rust::{
    linalg::{Mat3x4, Vec2, Vec3, cross, dot, length, normalize},
    manifold::Manifold,
    types::{Error, Polygons},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

mod parameter_geometry;
pub(crate) use parameter_geometry::{BoxPlaneDependencies, ParameterGeometry};

pub(crate) const CYLINDER_SIDES: i32 = 40;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SolidInput {
    pub(crate) name: String,
    base: Primitive,
    operations: Vec<Operation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    datum_edges: Vec<DatumEdge>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DatumReferences {
    pub(crate) x: String,
    pub(crate) y: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DatumEdge {
    pub(crate) id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) label: Option<String>,
    pub(crate) from_mm: [f64; 3],
    pub(crate) to_mm: [f64; 3],
}

impl DatumEdge {
    pub(crate) fn normal_axis(&self) -> Option<usize> {
        if self.from_mm[2] != self.to_mm[2] {
            return None;
        }

        match (
            self.from_mm[0] == self.to_mm[0],
            self.from_mm[1] == self.to_mm[1],
        ) {
            (true, false) => Some(0),
            (false, true) => Some(1),
            _ => None,
        }
    }
}

impl SolidInput {
    fn evaluate(&mut self, depth: usize) -> Result<Manifold, String> {
        self.name = valid_name(&self.name)?;
        if self.operations.len() > 64 {
            return Err("A construction supports at most 64 boolean operations".into());
        }
        self.validate_feature_references()?;

        let mut shape = self.base.evaluate(depth)?;
        check_solid(&shape, "Base")?;
        for (index, operation) in self.operations.iter_mut().enumerate() {
            shape = match operation {
                Operation::Add { tool, .. } => shape.union(&tool.evaluate(depth)?),
                Operation::Subtract { tool, .. } => shape.difference(&tool.evaluate(depth)?),
                Operation::Intersect { tool, .. } => shape.intersection(&tool.evaluate(depth)?),
            };
            check_solid(&shape, &format!("Operation {}", index + 1))?;
        }

        if shape.decompose().len() != 1 {
            return Err("Construction must resolve to a single closed shell".into());
        }
        Ok(shape)
    }

    fn validate_feature_references(&mut self) -> Result<(), String> {
        for datum in &mut self.datum_edges {
            if !crate::storage::valid_session_id(&datum.id) {
                return Err(format!("Invalid design datum edge id '{}'", datum.id));
            }
            if let Some(label) = &mut datum.label {
                *label = valid_name(label)?;
            }

            for coordinate in datum.from_mm.iter_mut().chain(&mut datum.to_mm) {
                *coordinate = mm(micrometres(*coordinate)?);
            }
            if datum.from_mm == datum.to_mm {
                return Err(format!(
                    "Design datum edge '{}' needs two distinct points",
                    datum.id
                ));
            }
        }

        let base_edges = self.base_edges()?;
        let mut edges = BTreeMap::new();
        let mut feature_ids = BTreeSet::new();
        for edge in base_edges.iter().chain(&self.datum_edges) {
            if !feature_ids.insert(edge.id.clone()) {
                return Err(format!("Duplicate measurement feature id '{}'", edge.id));
            }
            edges.insert(edge.id.as_str(), edge.normal_axis());
        }
        let surface_ids: Vec<_> = match &self.base {
            Primitive::SurfaceShell(surface) => surface.locator_ids().collect(),
            Primitive::SectionShell(surface) => surface.feature_ids().collect(),
            _ => Vec::new(),
        };
        for id in surface_ids {
            if !feature_ids.insert(id.to_owned()) {
                return Err(format!("Duplicate measurement feature id '{id}'"));
            }
        }

        for (index, operation) in self.operations.iter().enumerate() {
            let (tool, id, datum_refs) = match operation {
                Operation::Add { tool, id } | Operation::Intersect { tool, id } => (tool, id, None),
                Operation::Subtract {
                    tool,
                    id,
                    datum_refs,
                } => (tool, id, datum_refs.as_ref()),
            };
            let default_id = match operation {
                Operation::Subtract {
                    tool: Primitive::Cylinder(_),
                    ..
                } => Some(format!("bore-{}", index + 1)),
                _ => None,
            };
            let id = id.as_ref().or(default_id.as_ref());
            if let Some(id) = id
                && (!crate::storage::valid_session_id(id) || !feature_ids.insert(id.clone()))
            {
                return Err(format!(
                    "Invalid or duplicate measurement feature id '{id}'"
                ));
            }

            if let Some(datums) = datum_refs {
                let Primitive::Cylinder(cylinder) = tool else {
                    return Err(
                        "Only vertical cylinder subtractions can bind measurement datums".into(),
                    );
                };
                if cylinder.geometry()?.vertical_span().is_none() {
                    return Err(
                        "Only vertical cylinder subtractions can bind measurement datums".into(),
                    );
                }

                let id = id.expect("cylinder subtractions have a feature ID");
                for (axis, reference) in [&datums.x, &datums.y].into_iter().enumerate() {
                    if edges.get(reference.as_str()) != Some(&Some(axis)) {
                        let axis_name = ["X", "Y"][axis];
                        return Err(format!(
                            "Bore '{id}' requires a horizontal datum edge perpendicular to {axis_name} for reference '{reference}'"
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    fn base_edges(&self) -> Result<Vec<DatumEdge>, String> {
        let Primitive::Box {
            min_mm,
            max_mm,
            radius_mm,
        } = self.base
        else {
            return Ok(Vec::new());
        };

        let min = checked_point(min_mm)?;
        let max = checked_point(max_mm)?;
        let radius = mm(micrometres(radius_mm)?);
        let edges = [
            (
                "base-x-min",
                "Base left edge",
                [min.x, min.y + radius, max.z],
                [min.x, max.y - radius, max.z],
            ),
            (
                "base-x-max",
                "Base right edge",
                [max.x, min.y + radius, max.z],
                [max.x, max.y - radius, max.z],
            ),
            (
                "base-y-min",
                "Base front edge",
                [min.x + radius, min.y, max.z],
                [max.x - radius, min.y, max.z],
            ),
            (
                "base-y-max",
                "Base rear edge",
                [min.x + radius, max.y, max.z],
                [max.x - radius, max.y, max.z],
            ),
        ];
        Ok(edges
            .into_iter()
            .map(|(id, label, from_mm, to_mm)| DatumEdge {
                id: id.into(),
                label: Some(label.into()),
                from_mm,
                to_mm,
            })
            .collect())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "shape", rename_all = "snake_case", deny_unknown_fields)]
enum Primitive {
    Box {
        min_mm: [f64; 3],
        max_mm: [f64; 3],
        #[serde(default, skip_serializing_if = "is_zero")]
        radius_mm: f64,
    },
    Cylinder(CylinderInput),
    SurfaceShell(SurfaceShell),
    SectionShell(SectionShell),
    Construction {
        solid: Box<SolidInput>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_session: Option<String>,
    },
    Padded {
        source: Box<Primitive>,
        padding_mm: f64,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CylinderInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    center_mm: Option<[f64; 2]>,
    diameter_mm: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    z_mm: Option<[f64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_mm: Option<[f64; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    end_mm: Option<[f64; 3]>,
}

struct CylinderGeometry {
    start: Vec3,
    end: Vec3,
    diameter: f64,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Operation {
    Add {
        tool: Primitive,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    Subtract {
        tool: Primitive,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        datum_refs: Option<DatumReferences>,
    },
    Intersect {
        tool: Primitive,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
}

pub(crate) struct SolidModel {
    pub(crate) input: SolidInput,
    shape: Manifold,
    parameter_dependencies: Vec<String>,
    box_plane_dependencies: BoxPlaneDependencies,
}

pub(crate) struct Bore {
    pub(crate) id: String,
    pub(crate) datum_refs: Option<DatumReferences>,
    pub(crate) center_mm: [f64; 2],
    pub(crate) diameter_mm: f64,
    pub(crate) z_mm: [f64; 2],
}

pub(crate) struct CylinderSource {
    pub(crate) operation_index: Option<usize>,
    pub(crate) id: Option<String>,
    pub(crate) center_mm: [f64; 2],
    pub(crate) diameter_mm: f64,
    pub(crate) z_mm: [f64; 2],
}

pub(crate) struct CornerArcSource {
    pub(crate) center_mm: [f64; 3],
    pub(crate) radius_mm: f64,
    pub(crate) start_deg: f64,
}

pub(crate) struct SurfaceMesh {
    pub(crate) vertices: Vec<[f64; 3]>,
    pub(crate) triangles: Vec<[usize; 3]>,
}

impl SolidModel {
    pub(crate) fn with_parameter_dependencies(
        input: SolidInput,
        parameter_dependencies: Vec<String>,
        box_plane_dependencies: BoxPlaneDependencies,
    ) -> Result<Self, String> {
        let mut solid = Self::new(input)?;
        solid.parameter_dependencies = parameter_dependencies;
        solid.box_plane_dependencies = box_plane_dependencies;
        Ok(solid)
    }

    pub(crate) fn new(mut input: SolidInput) -> Result<Self, String> {
        let shape = input.evaluate(0)?;

        Ok(Self {
            input,
            shape,
            parameter_dependencies: Vec::new(),
            box_plane_dependencies: BoxPlaneDependencies::default(),
        })
    }

    pub(crate) fn parameter_dependencies(&self) -> &[String] {
        &self.parameter_dependencies
    }

    pub(crate) fn manifold(&self) -> &Manifold {
        &self.shape
    }

    pub(crate) fn inspect(&self) -> Value {
        let [min, max] = self.bounds_mm();
        let size: [f64; 3] = std::array::from_fn(|axis| round_coordinate(max[axis] - min[axis]));
        json!({"solid":self.input,"solid_count":1,"bounds_mm":{"min":min,"max":max},"size_mm":size,"volume_mm3":round_coordinate(self.shape.volume())})
    }

    pub(crate) fn bounds_mm(&self) -> [[f64; 3]; 2] {
        let bounds = self.shape.bounding_box();
        let min = [bounds.min.x, bounds.min.y, bounds.min.z].map(round_coordinate);
        let max = [bounds.max.x, bounds.max.y, bounds.max.z].map(round_coordinate);
        [min, max]
    }

    pub(crate) fn surface_locators(&self) -> impl Iterator<Item = (&str, [f64; 3])> {
        let surface = match &self.input.base {
            Primitive::SurfaceShell(surface) => Some(surface),
            _ => None,
        };
        surface.into_iter().flat_map(SurfaceShell::locators)
    }

    pub(crate) fn surface_paths(&self) -> Result<Vec<SectionPath<'_>>, String> {
        match &self.input.base {
            Primitive::SectionShell(surface) => surface.paths(),
            _ => Ok(Vec::new()),
        }
    }

    pub(crate) fn bore(&self, operation: usize) -> Result<Bore, String> {
        let index = operation.checked_sub(1).ok_or("Operations are 1-based")?;
        let Some(Operation::Subtract {
            id,
            datum_refs,
            tool: Primitive::Cylinder(cylinder),
        }) = self.input.operations.get(index)
        else {
            return Err(format!("Operation {operation} must subtract a cylinder"));
        };

        let cylinder = cylinder.geometry()?;
        let z_mm = cylinder
            .vertical_span()
            .ok_or_else(|| format!("Operation {operation} subtracts a non-vertical cylinder"))?;
        Ok(Bore {
            id: id.clone().unwrap_or_else(|| format!("bore-{operation}")),
            datum_refs: datum_refs.clone(),
            center_mm: [cylinder.start.x, cylinder.start.y],
            diameter_mm: cylinder.diameter,
            z_mm,
        })
    }

    pub(crate) fn bores(&self) -> impl Iterator<Item = Bore> + '_ {
        (1..=self.input.operations.len()).filter_map(|operation| self.bore(operation).ok())
    }

    pub(crate) fn datum_edges(&self) -> &[DatumEdge] {
        &self.input.datum_edges
    }

    pub(crate) fn base_edges(&self) -> Result<Vec<DatumEdge>, String> {
        self.input.base_edges()
    }

    pub(crate) fn box_base_bottom(&self) -> Result<Option<f64>, String> {
        let Primitive::Box { min_mm, .. } = self.input.base else {
            return Ok(None);
        };
        Ok(Some(checked_point(min_mm)?.z))
    }

    pub(crate) fn corner_arcs(&self) -> Vec<CornerArcSource> {
        let Primitive::Box {
            min_mm,
            max_mm,
            radius_mm,
        } = self.input.base
        else {
            return Vec::new();
        };
        if radius_mm == 0.0 {
            return Vec::new();
        }

        let size = std::array::from_fn(|axis| max_mm[axis] - min_mm[axis]);
        rounded_box_corners(size, radius_mm)
            .into_iter()
            .map(|[x, y, start_deg]| CornerArcSource {
                center_mm: [min_mm[0] + x, min_mm[1] + y, max_mm[2]],
                radius_mm,
                start_deg,
            })
            .collect()
    }

    pub(crate) fn cylinder_sources(&self) -> Vec<CylinderSource> {
        let mut sources = Vec::new();
        if let Some(base) = self.input.base.cylinder_source(None, None) {
            sources.push(base);
        }
        for (index, operation) in self.input.operations.iter().enumerate() {
            if let Operation::Add { tool, id } = operation
                && let Some(source) = tool.cylinder_source(Some(index + 1), id.clone())
            {
                sources.push(source);
            }
        }
        sources
    }

    pub(crate) fn height_range(&self) -> [f64; 2] {
        self.bounds_mm().map(|point| point[2])
    }

    pub(crate) fn section(&self, height: f64) -> Polygons {
        self.shape.slice(height).to_polygons()
    }

    pub(crate) fn section_heights(&self, lower: f64, upper: f64) -> Result<Vec<f64>, String> {
        let intervals = self.section_intervals(lower, upper)?;
        if intervals.is_empty() {
            return Err(
                "Fastener geometry checks require a construction using only boxes and vertical cylinders"
                    .into(),
            );
        }
        Ok(intervals
            .iter()
            .map(|ends| ends[0].midpoint(ends[1]))
            .collect())
    }

    pub(crate) fn section_intervals(
        &self,
        lower: f64,
        upper: f64,
    ) -> Result<Vec<[f64; 2]>, String> {
        // Only boxes and vertical cylinders have constant XY cross sections between these heights.
        let mut edges = vec![lower, upper];
        let tools = self
            .input
            .operations
            .iter()
            .map(|operation| match operation {
                Operation::Add { tool, .. }
                | Operation::Subtract { tool, .. }
                | Operation::Intersect { tool, .. } => tool,
            });
        for primitive in std::iter::once(&self.input.base).chain(tools) {
            let heights = match primitive {
                Primitive::Box { min_mm, max_mm, .. } => [min_mm[2], max_mm[2]],
                Primitive::Cylinder(cylinder) => match cylinder.geometry()?.vertical_span() {
                    Some(span) => span,
                    None => return Ok(Vec::new()),
                },
                Primitive::Construction { .. }
                | Primitive::Padded { .. }
                | Primitive::SurfaceShell(_)
                | Primitive::SectionShell(_) => return Ok(Vec::new()),
            };
            for height in heights {
                let height = mm(micrometres(height)?);
                if height > lower && height < upper {
                    edges.push(height);
                }
            }
        }
        edges.sort_by(f64::total_cmp);
        edges.dedup();
        Ok(edges.windows(2).map(|ends| [ends[0], ends[1]]).collect())
    }

    pub(crate) fn mesh(&self) -> SurfaceMesh {
        let mesh = self.shape.get_mesh_gl64(-1);
        let merges: BTreeMap<_, _> = mesh
            .merge_from_vert
            .iter()
            .copied()
            .zip(mesh.merge_to_vert.iter().copied())
            .collect();
        let mut vertices = Vec::new();
        let mut indices = Vec::with_capacity(mesh.num_vert());
        let mut canonical = BTreeMap::new();
        for index in 0..mesh.num_vert() {
            let mut vertex = index as u64;
            while let Some(&replacement) = merges.get(&vertex) {
                vertex = replacement;
            }

            let id = *canonical.entry(vertex).or_insert_with(|| {
                let id = vertices.len();
                vertices.push(mesh.get_vert_pos(vertex as usize));
                id
            });
            indices.push(id);
        }

        let triangles = (0..mesh.num_tri())
            .map(|index| mesh.get_tri_verts(index).map(|i| indices[i as usize]))
            .collect();
        SurfaceMesh {
            vertices,
            triangles,
        }
    }

    pub(crate) fn interference_with_solid(&self, other: &Self) -> Result<Value, String> {
        let volume = intersection_volume(&self.shape, &other.shape)?;
        let collisions = if volume > 1e-7 {
            vec![collision(&other.input.name, volume)]
        } else {
            Vec::new()
        };
        Ok(json!({"interference":!collisions.is_empty(),"collisions":collisions}))
    }

    pub(crate) fn interference_with_part(&self, part: &Part) -> Result<Value, String> {
        let mut collisions = Vec::new();
        for body in part.solids() {
            let rings: Polygons = body
                .profile_loops
                .iter()
                .map(|ring| ring.iter().map(|&[x, y]| Vec2::new(mm(x), mm(y))).collect())
                .collect();
            let [lower, upper] = body.z;
            let shape = Manifold::extrude(&rings, mm(upper - lower), 0, 0.0, Vec2::new(1.0, 1.0))
                .translate(Vec3::new(0.0, 0.0, mm(lower)));
            if shape.status() != Error::NoError || shape.volume() <= 0.0 {
                return Err(format!(
                    "Could not evaluate reference body '{}': {:?}",
                    body.name,
                    shape.status()
                ));
            }

            let volume = intersection_volume(&self.shape, &shape)?;
            if volume > 1e-7 {
                collisions.push(collision(&body.name, volume));
            }
        }

        Ok(json!({"interference":!collisions.is_empty(),"collisions":collisions}))
    }
}

impl SurfaceMesh {
    pub(crate) fn preview(self) -> Mesh {
        let mut pairs = BTreeMap::new();
        let mut edges = Vec::new();
        for triangle in &self.triangles {
            let normal = self.normal(*triangle);
            for (&a, &b) in triangle.iter().zip(triangle.iter().cycle().skip(1)) {
                let key = [a.min(b), a.max(b)];
                if let Some(other) = pairs.remove(&key) {
                    if dot(normal, other) < 0.965 {
                        edges.push(key);
                    }
                } else {
                    pairs.insert(key, normal);
                }
            }
        }

        Mesh {
            vertices: self.vertices,
            triangles: self.triangles,
            edges: edges.into_iter().collect(),
            primary_triangles: None,
        }
    }

    pub(crate) fn stl(&self, name: &str, flip: bool) -> String {
        let mut stl = format!("solid {name}\n");
        let direction = if flip { -1.0 } else { 1.0 };
        let bottom = self
            .vertices
            .iter()
            .map(|vertex| vertex[2] * direction)
            .fold(f64::INFINITY, f64::min);
        for &triangle in &self.triangles {
            let Vec3 { x, y, z } = self.normal(triangle);
            writeln!(
                stl,
                "  facet normal {x:.9} {:.9} {:.9}\n    outer loop",
                y * direction,
                z * direction
            )
            .unwrap();
            for vertex in triangle {
                let [x, y, z] = self.vertices[vertex];
                writeln!(
                    stl,
                    "      vertex {x:.9} {:.9} {:.9}",
                    y * direction,
                    z * direction - bottom
                )
                .unwrap();
            }

            stl.push_str("    endloop\n  endfacet\n");
        }

        writeln!(stl, "endsolid {name}").unwrap();
        stl
    }

    pub(crate) fn normal(&self, [a, b, c]: [usize; 3]) -> Vec3 {
        let a = point(self.vertices[a]);
        let b = point(self.vertices[b]);
        let c = point(self.vertices[c]);
        normalize(cross(b - a, c - a))
    }
}

impl Primitive {
    fn cylinder_source(
        &self,
        operation_index: Option<usize>,
        id: Option<String>,
    ) -> Option<CylinderSource> {
        let Self::Cylinder(cylinder) = self else {
            return None;
        };

        let cylinder = cylinder.geometry().ok()?;
        Some(CylinderSource {
            operation_index,
            id,
            center_mm: [cylinder.start.x, cylinder.start.y],
            diameter_mm: cylinder.diameter,
            z_mm: cylinder.vertical_span()?,
        })
    }

    fn evaluate(&mut self, depth: usize) -> Result<Manifold, String> {
        const MAX_RECIPE_DEPTH: usize = 16;
        if depth > MAX_RECIPE_DEPTH {
            return Err(format!(
                "Construction recipes support at most {MAX_RECIPE_DEPTH} nested operand levels"
            ));
        }

        match self {
            Self::Box {
                min_mm,
                max_mm,
                radius_mm,
            } => {
                let min = checked_point(*min_mm)?;
                let max = checked_point(*max_mm)?;
                let size = max - min;
                let radius = mm(micrometres(*radius_mm)?);
                if size.x <= 0.0 || size.y <= 0.0 || size.z <= 0.0 {
                    return Err("Box must have positive size along every axis".into());
                }

                if radius < 0.0 || 2.0 * radius >= size.x.min(size.y) {
                    return Err(
                        "Box radius must be nonnegative and less than half its width and depth"
                            .into(),
                    );
                }

                let shape = if radius == 0.0 {
                    Manifold::cube(size, false)
                } else {
                    let ring = rounded_box_outline([size.x, size.y, size.z], radius);
                    Manifold::extrude(&vec![ring], size.z, 0, 0.0, Vec2::new(1.0, 1.0))
                };
                Ok(shape.translate(min))
            }
            Self::Cylinder(cylinder) => Ok(cylinder.geometry()?.evaluate()),
            Self::SurfaceShell(surface) => surface.evaluate(),
            Self::SectionShell(surface) => surface.evaluate(),
            Self::Construction {
                solid,
                source_session,
            } => {
                if source_session
                    .as_deref()
                    .is_some_and(|session| !crate::storage::valid_session_id(session))
                {
                    return Err("Invalid source session for an embedded construction".into());
                }
                solid.evaluate(depth + 1)
            }
            Self::Padded { source, padding_mm } => {
                if *padding_mm < 0.0 {
                    return Err("Padding must be nonnegative".into());
                }
                let padding = mm(micrometres(*padding_mm)?);
                let source = source.evaluate(depth + 1)?;
                check_solid(&source, "Padding source")?;
                if padding == 0.0 {
                    return Ok(source);
                }

                let ball = Manifold::sphere(padding, 16);
                if let Some(expanded) = source.try_dilate_by_convex(&ball, None, None)
                    && check_solid(&expanded, "Padding").is_ok()
                {
                    return Ok(expanded);
                }

                let expanded = source.minkowski_sum(&ball);
                check_solid(&expanded, "Padding")?;
                Ok(expanded)
            }
        }
    }
}

impl CylinderInput {
    fn geometry(&self) -> Result<CylinderGeometry, String> {
        let diameter = mm(micrometres(self.diameter_mm)?);
        let (start, end) = match (self.center_mm, self.z_mm, self.start_mm, self.end_mm) {
            (Some([x, y]), Some([bottom, top]), None, None) => {
                let start = checked_point([x, y, bottom])?;
                let end = checked_point([x, y, top])?;
                if diameter <= 0.0 || end.z <= start.z {
                    return Err("Cylinder must have positive height and diameter".into());
                }
                (start, end)
            }
            (None, None, Some(start), Some(end)) => {
                let start = checked_point(start)?;
                let end = checked_point(end)?;
                if diameter <= 0.0 || length(end - start) == 0.0 {
                    return Err("Cylinder needs distinct endpoints and a positive diameter".into());
                }
                (start, end)
            }
            _ => {
                return Err(
                    "Use either center_mm and z_mm or start_mm and end_mm for a cylinder".into(),
                );
            }
        };
        Ok(CylinderGeometry {
            start,
            end,
            diameter,
        })
    }
}

impl CylinderGeometry {
    fn vertical_span(&self) -> Option<[f64; 2]> {
        let vertical = self.start.x == self.end.x && self.start.y == self.end.y;
        vertical.then(|| [self.start.z.min(self.end.z), self.start.z.max(self.end.z)])
    }

    fn evaluate(&self) -> Manifold {
        let radius = self.diameter / 2.0;
        if let Some([bottom, top]) = self.vertical_span() {
            let shape = Manifold::cylinder(top - bottom, radius, radius, CYLINDER_SIDES);
            return shape.translate(Vec3::new(self.start.x, self.start.y, bottom));
        }

        let direction = self.end - self.start;
        let height = length(direction);
        let axis = direction / height;
        let radial_x = normalize(cross(Vec3::new(0.0, 0.0, 1.0), axis));
        let radial_y = cross(axis, radial_x);
        let position = Mat3x4::from_cols(radial_x, radial_y, axis, self.start);
        Manifold::cylinder(height, radius, radius, CYLINDER_SIDES).transform(&position)
    }
}

fn rounded_box_corners([width, depth, _]: [f64; 3], radius: f64) -> [[f64; 3]; 4] {
    [
        [width - radius, radius, -90.0],
        [width - radius, depth - radius, 0.0],
        [radius, depth - radius, 90.0],
        [radius, radius, 180.0],
    ]
}

fn rounded_box_outline(size: [f64; 3], radius: f64) -> Vec<Vec2> {
    let corners = rounded_box_corners(size, radius);
    let mut ring = Vec::with_capacity(32);
    for [x, y, start] in corners {
        for index in 0..8 {
            let angle = (start + f64::from(index) * 90.0 / 7.0).to_radians();
            let (sin, cos) = angle.sin_cos();
            ring.push(Vec2::new(x + radius * cos, y + radius * sin));
        }
    }
    ring
}

fn intersection_volume(a: &Manifold, b: &Manifold) -> Result<f64, String> {
    let shape = a.intersection(b);
    if shape.status() != Error::NoError {
        return Err(format!("Interference check failed: {:?}", shape.status()));
    }

    Ok(shape.volume())
}

fn check_solid(shape: &Manifold, label: &str) -> Result<(), String> {
    let status = shape.status();
    if status != Error::NoError {
        return Err(format!("{label} produced an invalid solid: {status:?}"));
    }

    if shape.volume() <= 0.0 {
        return Err(format!("{label} removed all solid material"));
    }

    Ok(())
}

fn collision(name: &str, volume: f64) -> Value {
    json!({"body":name,"overlap_mm3":volume})
}

fn point([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

fn checked_point([x, y, z]: [f64; 3]) -> Result<Vec3, String> {
    Ok(Vec3::new(
        mm(micrometres(x)?),
        mm(micrometres(y)?),
        mm(micrometres(z)?),
    ))
}

fn round_coordinate(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(base: Value, operations: Value) -> Result<SolidModel, String> {
        let input = serde_json::from_value(
            json!({"name":"Cylinder test","base":base,"operations":operations}),
        )
        .unwrap();
        SolidModel::new(input)
    }

    fn block() -> Value {
        json!({"shape":"box","min_mm":[0,0,0],"max_mm":[10,10,10]})
    }

    #[test]
    fn nested_construction_can_clip_a_solid() {
        let model = model(
            block(),
            json!([{
                "op":"intersect","id":"clip","tool":{"shape":"construction","solid":{
                    "name":"  Clip tool  ",
                    "base":{"shape":"box","min_mm":[5,0,0],"max_mm":[12,10,10]},
                    "operations":[{"op":"subtract","tool":{
                        "shape":"box","min_mm":[7,5,-1],"max_mm":[13,11,11]
                    }}]
                }}
            }]),
        )
        .unwrap();
        assert_eq!(model.bounds_mm(), [[5.0, 0.0, 0.0], [10.0, 10.0, 10.0]]);
        assert!((model.manifold().volume() - 350.0).abs() < 1e-7);
        assert!(model.section_intervals(0.0, 10.0).unwrap().is_empty());
        let inspected = model.inspect();
        let saved_recipe = &inspected["solid"];
        assert_eq!(
            saved_recipe["operations"][0]["tool"]["solid"]["name"],
            "Clip tool"
        );
        let round_trip =
            SolidModel::new(serde_json::from_value(saved_recipe.clone()).unwrap()).unwrap();
        assert_eq!(round_trip.inspect(), inspected);
    }

    #[test]
    fn simple_padding_has_axial_clearance_and_rounded_corners() {
        let padded = model(
            json!({"shape":"padded","source":block(),"padding_mm":1}),
            json!([]),
        )
        .unwrap();
        assert_eq!(padded.bounds_mm(), [[-1.0, -1.0, -1.0], [11.0, 11.0, 11.0]]);
        let volume = padded.manifold().volume();
        assert!(volume > 1600.0 && volume < 1728.0);
        let unchanged = model(
            json!({"shape":"padded","source":block(),"padding_mm":0}),
            json!([]),
        )
        .unwrap();
        assert_eq!(unchanged.bounds_mm(), [[0.0; 3], [10.0; 3]]);
        assert!((unchanged.manifold().volume() - 1000.0).abs() < 1e-7);
    }

    #[test]
    fn padded_recess_keeps_open_space_after_expansion() {
        let model = model(
            json!({"shape":"padded","padding_mm":0.5,"source":{"shape":"construction","solid":{
                "name":"Recessed tray",
                "base":{"shape":"box","min_mm":[0,0,0],"max_mm":[30,20,10],"radius_mm":2},
                "operations":[
                    {"op":"subtract","tool":{"shape":"box","min_mm":[2,2,2],"max_mm":[28,18,11],"radius_mm":1}},
                    {"op":"add","tool":{"shape":"cylinder","center_mm":[6,6],"diameter_mm":4,"z_mm":[1,6]}},
                    {"op":"subtract","tool":{"shape":"cylinder","center_mm":[6,6],"diameter_mm":2,"z_mm":[3,7]}}
                ]
            }}}),
            json!([]),
        )
        .unwrap();
        assert_eq!(model.bounds_mm(), [[-0.5; 3], [30.5, 20.5, 10.5]]);
        let source = model.manifold();
        let probe = Manifold::cube(Vec3::splat(0.1), false);
        let overlap_at =
            |position| intersection_volume(source, &probe.translate(position)).unwrap();
        assert!(overlap_at(Vec3::new(2.25, 8.0, 7.0)) > 0.0009);
        assert_eq!(overlap_at(Vec3::new(2.75, 8.0, 7.0)), 0.0);
        assert_eq!(overlap_at(Vec3::new(8.75, 6.0, 4.0)), 0.0);
    }

    #[test]
    fn validates_nested_operands_and_empty_intersection() {
        let error = model(
            json!({"shape":"padded","source":block(),"padding_mm":-0.0001}),
            json!([]),
        )
        .err()
        .unwrap();
        assert!(error.contains("nonnegative"));

        let error = model(
            block(),
            json!([{"op":"intersect","tool":{
                "shape":"box","min_mm":[20,20,20],"max_mm":[30,30,30]
            }}]),
        )
        .err()
        .unwrap();
        assert_eq!(error, "Operation 1 removed all solid material");

        let error = model(
            json!({"shape":"construction","solid":{"name":" ","base":block(),"operations":[]}}),
            json!([]),
        );
        assert!(error.is_err());
    }

    #[test]
    fn oriented_cylinder_base_has_caps_at_its_endpoints() {
        let start = Vec3::new(2.0, 3.0, 4.0);
        let axis = Vec3::new(3.0, 4.0, 12.0) / 13.0;
        let model = model(
            json!({"shape":"cylinder","start_mm":[2,3,4],"end_mm":[5,7,16],"diameter_mm":4}),
            json!([]),
        )
        .unwrap();
        let vertices = model.mesh().vertices;
        for vertex in vertices {
            let relative = point(vertex) - start;
            let height = dot(relative, axis);
            assert!(height.abs() < 1e-9 || (height - 13.0).abs() < 1e-9);
            assert!((length(relative - axis * height) - 2.0).abs() < 1e-9);
        }

        assert!(model.section_intervals(0.0, 20.0).unwrap().is_empty());
        assert!(model.inspect()["solid"]["base"].get("center_mm").is_none());
    }

    #[test]
    fn side_cylinders_support_addition_and_subtraction_without_z_measurements() {
        let model = model(block(), json!([
            {"op":"add","id":"extension","tool":{"shape":"box","min_mm":[8,7,4],"max_mm":[11,9,6]}},
            {"op":"add","id":"post","tool":{"shape":"cylinder","start_mm":[8,8,5],"end_mm":[14,8,5],"diameter_mm":2}},
            {"op":"subtract","id":"side-hole","tool":{"shape":"cylinder","start_mm":[15,3,5],"end_mm":[-1,3,5],"diameter_mm":3}}
        ])).unwrap();
        assert_eq!(model.bounds_mm(), [[0.0, 0.0, 0.0], [14.0, 10.0, 10.0]]);
        assert!(model.manifold().volume() < 1000.0);
        assert!(model.bore(3).err().unwrap().contains("non-vertical"));
        assert!(model.section_heights(0.0, 10.0).is_err());
        assert!(model.cylinder_sources().is_empty());
    }

    #[test]
    fn reverse_vertical_endpoints_keep_legacy_bore_geometry() {
        let legacy = model(block(), json!([
            {"op":"subtract","tool":{"shape":"cylinder","center_mm":[4,5],"z_mm":[-1,11],"diameter_mm":2}}
        ])).unwrap();
        let oriented = model(block(), json!([
            {"op":"subtract","tool":{"shape":"cylinder","start_mm":[4,5,11],"end_mm":[4,5,-1],"diameter_mm":2},"datum_refs":{"x":"base-x-min","y":"base-y-min"}}
        ])).unwrap();
        assert_eq!(
            legacy.inspect()["volume_mm3"],
            oriented.inspect()["volume_mm3"]
        );
        let bore = oriented.bore(1).unwrap();
        assert_eq!(bore.center_mm, [4.0, 5.0]);
        assert_eq!(bore.z_mm, [-1.0, 11.0]);
        assert_eq!(oriented.section_heights(0.0, 10.0).unwrap(), vec![5.0]);
    }

    #[test]
    fn rejects_invalid_cylinder_definitions_and_oblique_datums() {
        let mixed = json!({"shape":"cylinder","center_mm":[5,5],"z_mm":[0,1],"start_mm":[0,0,0],"end_mm":[1,0,0],"diameter_mm":2});
        let identical =
            json!({"shape":"cylinder","start_mm":[5,5,5],"end_mm":[5,5,5],"diameter_mm":2});
        assert!(model(mixed, json!([])).is_err());
        assert!(model(identical, json!([])).is_err());

        let invalid = model(
            block(),
            json!([
                {"op":"subtract","tool":{"shape":"cylinder","start_mm":[-1,3,5],"end_mm":[15,3,5],"diameter_mm":3},"datum_refs":{"x":"base-x-min","y":"base-y-min"}}
            ]),
        );
        assert!(
            invalid
                .err()
                .unwrap()
                .contains("Only vertical cylinder subtractions")
        );
    }
}
