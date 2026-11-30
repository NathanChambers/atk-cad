use crate::model::{Part, micrometres, mm, valid_name};
use crate::preview::Mesh;
use manifold_rust::{
    linalg::{Vec2, Vec3, cross, dot, normalize},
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

        for (index, operation) in self.operations.iter().enumerate() {
            if let Operation::Add { tool, id: Some(id) } = operation {
                if !matches!(tool, Primitive::Cylinder { .. }) {
                    return Err("Only cylinder additions can name a boss".into());
                }
                if !crate::storage::valid_session_id(id) || !feature_ids.insert(id.clone()) {
                    return Err(format!(
                        "Invalid or duplicate measurement feature id '{id}'"
                    ));
                }
            }
            let Operation::Subtract {
                tool,
                id,
                datum_refs,
            } = operation
            else {
                continue;
            };
            if !matches!(tool, Primitive::Cylinder { .. }) {
                if id.is_some() || datum_refs.is_some() {
                    return Err(
                        "Only cylinder subtractions can name a bore or bind measurement datums"
                            .into(),
                    );
                }
                continue;
            }

            let id = id.clone().unwrap_or_else(|| format!("bore-{}", index + 1));
            if !crate::storage::valid_session_id(&id) || !feature_ids.insert(id.clone()) {
                return Err(format!(
                    "Invalid or duplicate measurement feature id '{id}'"
                ));
            }

            if let Some(datums) = datum_refs {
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
    Cylinder {
        center_mm: [f64; 2],
        diameter_mm: f64,
        z_mm: [f64; 2],
    },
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
        input.name = valid_name(&input.name)?;
        if input.operations.len() > 64 {
            return Err("A construction supports at most 64 boolean operations".into());
        }
        input.validate_feature_references()?;

        let mut shape = input.base.evaluate()?;
        check_solid(&shape, "Base")?;

        for (index, operation) in input.operations.iter().enumerate() {
            shape = match operation {
                Operation::Add { tool, .. } => shape.union(&tool.evaluate()?),
                Operation::Subtract { tool, .. } => shape.difference(&tool.evaluate()?),
            };
            let label = format!("Operation {}", index + 1);
            check_solid(&shape, &label)?;
        }

        if shape.decompose().len() != 1 {
            return Err("Construction must resolve to a single closed shell".into());
        }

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

    pub(crate) fn bore(&self, operation: usize) -> Result<Bore, String> {
        let index = operation.checked_sub(1).ok_or("Operations are 1-based")?;
        let Some(Operation::Subtract {
            id,
            datum_refs,
            tool:
                Primitive::Cylinder {
                    center_mm,
                    diameter_mm,
                    z_mm,
                },
        }) = self.input.operations.get(index)
        else {
            return Err(format!("Operation {operation} must subtract a cylinder"));
        };

        Ok(Bore {
            id: id.clone().unwrap_or_else(|| format!("bore-{operation}")),
            datum_refs: datum_refs.clone(),
            center_mm: [
                mm(micrometres(center_mm[0])?),
                mm(micrometres(center_mm[1])?),
            ],
            diameter_mm: mm(micrometres(*diameter_mm)?),
            z_mm: [mm(micrometres(z_mm[0])?), mm(micrometres(z_mm[1])?)],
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
        Ok(self
            .section_intervals(lower, upper)?
            .iter()
            .map(|ends| ends[0].midpoint(ends[1]))
            .collect())
    }

    pub(crate) fn section_intervals(
        &self,
        lower: f64,
        upper: f64,
    ) -> Result<Vec<[f64; 2]>, String> {
        // Box and cylinder cross sections are constant between their top and bottom faces.
        let mut edges = vec![lower, upper];
        let tools = self
            .input
            .operations
            .iter()
            .map(|operation| match operation {
                Operation::Add { tool, .. } | Operation::Subtract { tool, .. } => tool,
            });
        for primitive in std::iter::once(&self.input.base).chain(tools) {
            let heights = match primitive {
                Primitive::Box { min_mm, max_mm, .. } => [min_mm[2], max_mm[2]],
                Primitive::Cylinder { z_mm, .. } => *z_mm,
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
        let Self::Cylinder {
            center_mm,
            diameter_mm,
            z_mm,
        } = self
        else {
            return None;
        };

        Some(CylinderSource {
            operation_index,
            id,
            center_mm: *center_mm,
            diameter_mm: *diameter_mm,
            z_mm: *z_mm,
        })
    }

    fn evaluate(&self) -> Result<Manifold, String> {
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
            Self::Cylinder {
                center_mm,
                diameter_mm,
                z_mm,
            } => {
                let [x, y] = *center_mm;
                let min = checked_point([x, y, z_mm[0]])?;
                let top = mm(micrometres(z_mm[1])?);
                let diameter = mm(micrometres(*diameter_mm)?);
                if diameter <= 0.0 || top <= min.z {
                    return Err("Cylinder must have positive height and diameter".into());
                }

                let radius = diameter / 2.0;
                let result = Manifold::cylinder(top - min.z, radius, radius, CYLINDER_SIDES);
                Ok(result.translate(min))
            }
        }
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
