use crate::model::{Part, Point, Solid, mm, turn};
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Clone, Default, Serialize)]
pub(crate) struct Mesh {
    pub(crate) vertices: Vec<[f64; 3]>,
    pub(crate) triangles: Vec<[usize; 3]>,
    pub(crate) edges: BTreeSet<[usize; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) primary_triangles: Option<usize>,
}

pub(crate) fn geometry(part: &Part) -> Result<Mesh, String> {
    let mut mesh = Mesh::default();
    let bodies = part.solids();
    for (index, body) in bodies.iter().enumerate() {
        append_solid(&mut mesh, body)?;
        if index == 0 {
            mesh.primary_triangles = Some(mesh.triangles.len());
        }
    }

    Ok(mesh)
}

fn append_solid(mesh: &mut Mesh, body: &Solid) -> Result<(), String> {
    let offset = mesh.vertices.len();
    let vertices = body.vertices();
    let half = vertices.len() / 2;
    let top = offset + half;
    mesh.vertices
        .extend(vertices.into_iter().map(|point| point.map(mm)));
    let faces = body.faces();
    if body.profile_loops.len() == 1 {
        for [a, b, c] in triangulate(&body.profile_loops[0])? {
            mesh.triangles.push([offset + c, offset + b, offset + a]);
            mesh.triangles.push([top + a, top + b, top + c]);
        }
    } else {
        append_caps(mesh, body);
    }

    let perimeter = body.profile_loops[0].len();
    for [a, b, c, d] in faces.sides {
        mesh.triangles.push([offset + a, offset + b, offset + c]);
        mesh.triangles.push([offset + a, offset + c, offset + d]);
        if a < perimeter {
            mesh.edges.insert([offset + a, offset + d]);
        }
    }

    for ring in faces.bottom.iter().chain(&faces.top) {
        for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            mesh.edges.insert([offset + a.min(b), offset + a.max(b)]);
        }
    }

    Ok(())
}

fn append_caps(mesh: &mut Mesh, body: &Solid) {
    // Each interval between vertex heights consists of paired bands of solid material.
    let levels: BTreeSet<_> = body
        .profile_loops
        .iter()
        .flatten()
        .map(|point| point[1])
        .collect();
    let mut segments = Vec::new();
    for ring in &body.profile_loops {
        for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            if a[1] < b[1] {
                segments.push([a, b]);
            } else if b[1] < a[1] {
                segments.push([b, a]);
            }
        }
    }

    for (&lower, &upper) in levels.iter().zip(levels.iter().skip(1)) {
        let mut spans = Vec::new();
        for &[[x0, y0], [x1, y1]] in &segments {
            if y0 <= lower && upper <= y1 {
                let at = |y| mm(x0) + mm(x1 - x0) * (y - y0) as f64 / (y1 - y0) as f64;
                spans.push([at(lower), at(upper)]);
            }
        }

        spans.sort_by(|a, b| (a[0] + a[1]).total_cmp(&(b[0] + b[1])));
        let (pairs, remainder) = spans.as_chunks::<2>();
        debug_assert!(remainder.is_empty());
        for &[[left_bottom, left_top], [right_bottom, right_top]] in pairs {
            let y0 = mm(lower);
            let y1 = mm(upper);
            let corners = [
                [left_bottom, y0],
                [right_bottom, y0],
                [right_top, y1],
                [left_top, y1],
            ];
            let start = mesh.vertices.len();
            for z in body.z.map(mm) {
                mesh.vertices.extend(corners.map(|[x, y]| [x, y, z]));
            }

            mesh.triangles.extend([
                [start + 2, start + 1, start],
                [start + 3, start + 2, start],
                [start + 4, start + 5, start + 6],
                [start + 4, start + 6, start + 7],
            ]);
        }
    }
}

fn triangulate(profile: &[Point]) -> Result<Vec<[usize; 3]>, String> {
    let mut polygon: Vec<_> = (0..profile.len()).collect();
    let mut triangles = Vec::with_capacity(profile.len() - 2);
    while polygon.len() > 3 {
        let count = polygon.len();
        let ear = (0..count).find_map(|index| {
            let a = polygon[(index + count - 1) % count];
            let b = polygon[index];
            let c = polygon[(index + 1) % count];
            if turn(profile[a], profile[b], profile[c]) <= 0 {
                return None;
            }

            let contains_vertex = polygon.iter().any(|&point| {
                if point == a || point == b || point == c {
                    return false;
                }

                let point = profile[point];
                turn(profile[a], profile[b], point) >= 0
                    && turn(profile[b], profile[c], point) >= 0
                    && turn(profile[c], profile[a], point) >= 0
            });

            (!contains_vertex).then_some((index, [a, b, c]))
        });

        let (index, triangle) = ear.ok_or("Could not triangulate the saved profile")?;
        triangles.push(triangle);
        polygon.remove(index);
    }

    triangles.push([polygon[0], polygon[1], polygon[2]]);
    Ok(triangles)
}
