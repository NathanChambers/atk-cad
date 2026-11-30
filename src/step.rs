use crate::model::{Part, Solid, mm};
use crate::solid::SolidModel;
use manifold_rust::linalg::{Vec3, normalize};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::time::{SystemTime, UNIX_EPOCH};

struct Step {
    entities: String,
    next: usize,
}

struct BrepFace {
    rings: Vec<Vec<usize>>,
    normal: [f64; 3],
}

impl Step {
    fn add(&mut self, entity: std::fmt::Arguments<'_>) -> usize {
        self.next += 1;
        writeln!(self.entities, "#{}={entity};", self.next).unwrap();
        self.next
    }

    fn direction(&mut self, [x, y, z]: [f64; 3]) -> usize {
        let Vec3 { x, y, z } = normalize(Vec3::new(x, y, z));
        self.add(format_args!("DIRECTION('',({x:.15},{y:.15},{z:.15}))"))
    }

    fn placement(&mut self, point: usize, normal: [f64; 3], along: [f64; 3]) -> usize {
        let axis = self.direction(normal);
        let reference = self.direction(along);
        self.add(format_args!(
            "AXIS2_PLACEMENT_3D('',#{point},#{axis},#{reference})"
        ))
    }
}

pub(crate) fn export(part: &Part) -> String {
    let mut step = Step {
        entities: String::new(),
        next: 0,
    };
    let bodies = part.solids();
    let solids: Vec<_> = bodies
        .iter()
        .map(|body| export_solid(&mut step, body))
        .collect();
    finish(step, part.name(), solids)
}

pub(crate) fn export_construction(solid: &SolidModel) -> String {
    let mut step = Step {
        entities: String::new(),
        next: 0,
    };
    let mesh = solid.mesh();
    let faces = mesh.triangles.iter().map(|&triangle| {
        let Vec3 { x, y, z } = mesh.normal(triangle);
        BrepFace {
            rings: vec![triangle.to_vec()],
            normal: [x, y, z],
        }
    });
    let body = export_brep(&mut step, &solid.input.name, &mesh.vertices, faces);
    finish(step, &solid.input.name, vec![body])
}

fn finish(mut step: Step, name: &str, mut solids: Vec<usize>) -> String {
    let name = name.replace('\'', "''");
    let origin = step.add(format_args!("CARTESIAN_POINT('',(0.,0.,0.))"));
    let placement = step.placement(origin, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);

    let length = step.add(format_args!(
        "(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.))"
    ));
    let angle = step.add(format_args!(
        "(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.))"
    ));
    let solid_angle = step.add(format_args!(
        "(NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT())"
    ));
    let precision = step.add(format_args!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.000001),#{length},'distance_accuracy_value','')"));
    let context = step.add(format_args!("(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{precision})) GLOBAL_UNIT_ASSIGNED_CONTEXT((#{length},#{angle},#{solid_angle})) REPRESENTATION_CONTEXT('',''))"));
    solids.insert(0, placement);
    let items = references(&solids);
    let representation = step.add(format_args!(
        "ADVANCED_BREP_SHAPE_REPRESENTATION('',({items}),#{context})"
    ));

    let application = step.add(format_args!(
        "APPLICATION_CONTEXT('core data for automotive mechanical design processes')"
    ));
    step.add(format_args!("APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,#{application})"));
    let product_context = step.add(format_args!(
        "PRODUCT_CONTEXT('',#{application},'mechanical')"
    ));
    let product = step.add(format_args!(
        "PRODUCT('{name}','{name}','',(#{product_context}))"
    ));
    let formation = step.add(format_args!(
        "PRODUCT_DEFINITION_FORMATION('','',#{product})"
    ));
    let definition_context = step.add(format_args!(
        "PRODUCT_DEFINITION_CONTEXT('part definition',#{application},'design')"
    ));
    let definition = step.add(format_args!(
        "PRODUCT_DEFINITION('design','',#{formation},#{definition_context})"
    ));
    let shape = step.add(format_args!(
        "PRODUCT_DEFINITION_SHAPE('','',#{definition})"
    ));
    step.add(format_args!(
        "SHAPE_DEFINITION_REPRESENTATION(#{shape},#{representation})"
    ));

    let timestamp = timestamp();
    format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('Solid model'),'2;1');\nFILE_NAME('part.step','{timestamp}',(''),(''),'atk-cad','atk-cad','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n{}ENDSEC;\nEND-ISO-10303-21;\n",
        step.entities
    )
}

fn export_solid(step: &mut Step, solid: &Solid) -> usize {
    let vertices: Vec<_> = solid
        .vertices()
        .into_iter()
        .map(|point| point.map(mm))
        .collect();
    let outlines = solid.faces();
    let faces = [
        BrepFace {
            rings: outlines.bottom,
            normal: [0.0, 0.0, -1.0],
        },
        BrepFace {
            rings: outlines.top,
            normal: [0.0, 0.0, 1.0],
        },
    ]
    .into_iter()
    .chain(outlines.sides.into_iter().map(|side| {
        let along = difference(vertices[side[1]], vertices[side[0]]);
        BrepFace {
            rings: vec![side.to_vec()],
            normal: [along[1], -along[0], 0.0],
        }
    }));
    export_brep(step, &solid.name, &vertices, faces)
}

fn export_brep(
    step: &mut Step,
    name: &str,
    vertices: &[[f64; 3]],
    boundaries: impl IntoIterator<Item = BrepFace>,
) -> usize {
    let mut points = Vec::with_capacity(vertices.len());
    let mut topology = Vec::with_capacity(vertices.len());

    for &[x, y, z] in vertices {
        let point = step.add(format_args!("CARTESIAN_POINT('',({x:.9},{y:.9},{z:.9}))"));
        points.push(point);
        topology.push(step.add(format_args!("VERTEX_POINT('',#{point})")));
    }

    let mut faces = Vec::new();
    let mut edges = BTreeMap::new();
    for BrepFace { rings, normal } in boundaries {
        let mut bounds = Vec::with_capacity(rings.len());
        for (ring_index, boundary) in rings.iter().enumerate() {
            let mut loop_edges = Vec::with_capacity(boundary.len());
            for (&start, &end) in boundary.iter().zip(boundary.iter().cycle().skip(1)) {
                let key = (start.min(end), start.max(end));
                let edge = *edges.entry(key).or_insert_with(|| {
                    let (a, b) = key;
                    let along = difference(vertices[b], vertices[a]);
                    let direction = step.direction(along);
                    let vector = step.add(format_args!("VECTOR('',#{direction},1.)"));
                    let point = points[a];
                    let line = step.add(format_args!("LINE('',#{point},#{vector})"));
                    let (start_vertex, end_vertex) = (topology[a], topology[b]);
                    step.add(format_args!(
                        "EDGE_CURVE('',#{start_vertex},#{end_vertex},#{line},.T.)"
                    ))
                });
                let orientation = if start == key.0 { ".T." } else { ".F." };
                loop_edges
                    .push(step.add(format_args!("ORIENTED_EDGE('',*,*,#{edge},{orientation})")));
            }

            let reference = references(&loop_edges);
            let loop_id = step.add(format_args!("EDGE_LOOP('',({reference}))"));
            let bound = if ring_index == 0 {
                "FACE_OUTER_BOUND"
            } else {
                "FACE_BOUND"
            };
            bounds.push(step.add(format_args!("{bound}('',#{loop_id},.T.)")));
        }

        let boundary = &rings[0];
        let a = boundary[0];
        let along = difference(vertices[boundary[1]], vertices[a]);
        let placement = step.placement(points[a], normal, along);
        let plane = step.add(format_args!("PLANE('',#{placement})"));
        let bounds = references(&bounds);
        faces.push(step.add(format_args!("ADVANCED_FACE('',({bounds}),#{plane},.T.)")));
    }

    let face_ids = references(&faces);
    let shell = step.add(format_args!("CLOSED_SHELL('',({face_ids}))"));
    let name = name.replace('\'', "''");
    step.add(format_args!("MANIFOLD_SOLID_BREP('{name}',#{shell})"))
}

fn references(ids: &[usize]) -> String {
    let values: Vec<_> = ids.iter().map(|id| format!("#{id}")).collect();
    values.join(",")
}

fn difference(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn timestamp() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let mut days = seconds / 86_400;
    let mut year = 1970u64;
    loop {
        let leap =
            year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
        let months = [
            31,
            28 + u64::from(leap),
            31,
            30,
            31,
            30,
            31,
            31,
            30,
            31,
            30,
            31,
        ];
        for (index, length) in months.into_iter().enumerate() {
            if days < length {
                let month = index + 1;
                let day = days + 1;
                let hour = seconds / 3600 % 24;
                let minute = seconds / 60 % 60;
                let second = seconds % 60;
                return format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}");
            }

            days -= length;
        }

        year += 1;
    }
}
