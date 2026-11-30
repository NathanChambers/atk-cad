use crate::model::{Part, micrometres, mm, valid_name};
use crate::preview::Mesh;
use manifold_rust::{
    linalg::{Vec2, Vec3, cross, dot, normalize},
    manifold::Manifold,
    types::{Error, Polygons},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt::Write;

pub(crate) const CYLINDER_SIDES: i32 = 40;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SolidInput {
    pub(crate) name: String,
    base: Primitive,
    operations: Vec<Operation>,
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
    Add { tool: Primitive },
    Subtract { tool: Primitive },
}

pub(crate) struct SolidModel {
    pub(crate) input: SolidInput,
    shape: Manifold,
}

pub(crate) struct Bore {
    pub(crate) center_mm: [f64; 2],
    pub(crate) diameter_mm: f64,
    pub(crate) z_mm: [f64; 2],
}

pub(crate) struct SurfaceMesh {
    pub(crate) vertices: Vec<[f64; 3]>,
    pub(crate) triangles: Vec<[usize; 3]>,
}

impl SolidModel {
    pub(crate) fn new(mut input: SolidInput) -> Result<Self, String> {
        input.name = valid_name(&input.name)?;
        if input.operations.len() > 64 {
            return Err("A construction supports at most 64 boolean operations".into());
        }

        let mut shape = input.base.evaluate()?;
        check_solid(&shape, "Base")?;

        for (index, operation) in input.operations.iter().enumerate() {
            shape = match operation {
                Operation::Add { tool } => shape.union(&tool.evaluate()?),
                Operation::Subtract { tool } => shape.difference(&tool.evaluate()?),
            };
            let label = format!("Operation {}", index + 1);
            check_solid(&shape, &label)?;
        }

        if shape.decompose().len() != 1 {
            return Err("Construction must resolve to a single closed shell".into());
        }

        Ok(Self { input, shape })
    }

    pub(crate) fn inspect(&self) -> Value {
        let bounds = self.shape.bounding_box();
        let min = [bounds.min.x, bounds.min.y, bounds.min.z].map(round_coordinate);
        let max = [bounds.max.x, bounds.max.y, bounds.max.z].map(round_coordinate);
        let size: [f64; 3] = std::array::from_fn(|axis| round_coordinate(max[axis] - min[axis]));
        json!({"solid":self.input,"solid_count":1,"bounds_mm":{"min":min,"max":max},"size_mm":size,"volume_mm3":round_coordinate(self.shape.volume())})
    }

    pub(crate) fn bore(&self, operation: usize) -> Result<Bore, String> {
        let index = operation.checked_sub(1).ok_or("Operations are 1-based")?;
        let Some(Operation::Subtract {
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
            center_mm: [
                mm(micrometres(center_mm[0])?),
                mm(micrometres(center_mm[1])?),
            ],
            diameter_mm: mm(micrometres(*diameter_mm)?),
            z_mm: [mm(micrometres(z_mm[0])?), mm(micrometres(z_mm[1])?)],
        })
    }

    pub(crate) fn section(&self, height: f64) -> Polygons {
        self.shape.slice(height).to_polygons()
    }

    pub(crate) fn section_heights(&self, lower: f64, upper: f64) -> Result<Vec<f64>, String> {
        // Box and cylinder cross sections are constant between their top and bottom faces.
        let mut edges = vec![lower, upper];
        let tools = self
            .input
            .operations
            .iter()
            .map(|operation| match operation {
                Operation::Add { tool } | Operation::Subtract { tool } => tool,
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
        Ok(edges
            .windows(2)
            .map(|ends| (ends[0] + ends[1]) / 2.0)
            .collect())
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
                    let corners = [
                        [size.x - radius, radius, -90.0],
                        [size.x - radius, size.y - radius, 0.0],
                        [radius, size.y - radius, 90.0],
                        [radius, radius, 180.0],
                    ];
                    let mut ring = Vec::with_capacity(32);
                    for [x, y, start] in corners {
                        for index in 0..8 {
                            let angle = (start + f64::from(index) * 90.0 / 7.0).to_radians();
                            let (sin, cos) = angle.sin_cos();
                            ring.push(Vec2::new(x + radius * cos, y + radius * sin));
                        }
                    }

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
