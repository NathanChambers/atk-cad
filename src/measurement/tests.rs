use super::*;
use crate::model::Part;
use crate::solid::SolidModel;

#[test]
fn snap_geometry_preserves_real_straight_runs_and_omits_removed_datums() {
    let model = solid(json!({
        "name":"Rounded housing with interrupted perimeter",
        "base":{"shape":"box","min_mm":[0,0,0],"max_mm":[20,12,4],"radius_mm":2},
        "operations":[
            {"op":"subtract","tool":{"shape":"cylinder","center_mm":[10,6],"diameter_mm":2.9,"z_mm":[-1,5]}},
            {"op":"subtract","tool":{"shape":"box","min_mm":[-1,4,3],"max_mm":[6,8,5]}},
            {"op":"subtract","tool":{"shape":"box","min_mm":[16,-1,3],"max_mm":[21,2.8,5]}}
        ],
        "datum_edges":[{"id":"virtual-line","from_mm":[5,0,8],"to_mm":[5,12,8]}]
    })).unwrap();
    let map = list(&model).unwrap();
    let left = feature(&map, "base-x-min");
    assert_eq!(
        left["outline_mm"],
        json!([[0.0, 2.0, 4.0], [0.0, 10.0, 4.0]])
    );
    let paths = left["snap_paths"].as_array().unwrap();
    assert_eq!(
        paths[0]["points_mm"],
        json!([[0.0, 2.0, 4.0], [0.0, 4.0, 4.0]])
    );
    assert_eq!(
        paths[1]["points_mm"],
        json!([[0.0, 8.0, 4.0], [0.0, 10.0, 4.0]])
    );
    assert_eq!(left["snap_points"].as_array().unwrap().len(), 6);
    let lower = feature(&map, "base-x-min-bottom");
    assert_eq!(
        lower["snap_paths"][0]["points_mm"],
        json!([[0.0, 2.0, 0.0], [0.0, 10.0, 0.0]])
    );
    for (id, height) in [("base-y-max", 4.0), ("base-y-max-bottom", 0.0)] {
        let edge = feature(&map, id);
        let midpoint = &edge["snap_points"][2];
        assert_eq!(midpoint["kind"], "midpoint");
        assert_eq!(midpoint["point_mm"], json!([10.0, 12.0, height]));
    }
    let thickness = measure(&model, "base-y-max", "base-y-max-bottom").unwrap();
    assert_eq!(thickness["value_mm"], 4.0);

    let bore = feature(&map, "bore-1");
    let points = bore["snap_points"].as_array().unwrap();
    assert_eq!(points.len(), 5);
    assert_eq!(points[0]["point_mm"], json!([10.0, 6.0, 4.0]));
    assert_eq!(points[0]["visibility_probe_mm"], json!([11.45, 6.0, 4.0]));
    assert!(bore.get("snap_paths").is_none());

    assert!(feature(&map, "base-arc-1").get("snap_points").is_none());
    let remaining_arc = feature(&map, "base-arc-4");
    let arc_points = remaining_arc["snap_points"].as_array().unwrap();
    assert_eq!(arc_points[0]["kind"], "tangent");
    assert_eq!(arc_points[1]["kind"], "tangent");
    assert_eq!(arc_points[2]["kind"], "midpoint");
    assert_ne!(
        arc_points[2]["point_mm"],
        arc_points[2]["visibility_probe_mm"]
    );
    assert!(remaining_arc.get("snap_paths").is_none());
    assert!(feature(&map, "virtual-line").get("snap_paths").is_none());
    assert!(feature(&map, "part-bounds").get("snap_points").is_none());

    let continued = solid(json!({
        "name":"Body with a continuing side wall",
        "base":{"shape":"box","min_mm":[0,0,0],"max_mm":[20,12,4]},
        "operations":[
            {"op":"add","tool":{"shape":"box","min_mm":[0,0,3],"max_mm":[20,12,5]}},
            {"op":"add","tool":{"shape":"box","min_mm":[0,0,-1],"max_mm":[20,12,1]}}
        ]
    }))
    .unwrap();
    let continued = list(&continued).unwrap();
    assert!(
        feature(&continued, "base-x-min")
            .get("snap_paths")
            .is_none()
    );
    assert!(
        !continued["features"]
            .as_array()
            .unwrap()
            .iter()
            .any(|edge| edge["id"] == "base-x-min-bottom")
    );
}

#[test]
fn raised_cylinder_height_follows_the_open_wall_from_support_to_trimmed_top() {
    let model = solid(json!({
        "name":"Raised features on a pocket floor",
        "base":{"shape":"box","min_mm":[0,0,-8],"max_mm":[32,24,19],"radius_mm":3},
        "operations":[
            {"op":"subtract","tool":{"shape":"box","min_mm":[2,2,-5],"max_mm":[30,22,20]}},
            {"op":"add","id":"mount-column","tool":{"shape":"cylinder","center_mm":[8,8],"diameter_mm":5.8,"z_mm":[-5.25,2]}},
            {"op":"subtract","tool":{"shape":"box","min_mm":[4,4,0],"max_mm":[12,12,6]}},
            {"op":"subtract","tool":{"shape":"cylinder","center_mm":[8,8],"diameter_mm":2,"z_mm":[-4.5,0.2]}},
            {"op":"add","tool":{"shape":"cylinder","center_mm":[15,15],"diameter_mm":4,"z_mm":[-7,-6]}},
            {"op":"add","tool":{"shape":"cylinder","center_mm":[21,15],"diameter_mm":5,"z_mm":[-6,1]}},
            {"op":"subtract","tool":{"shape":"box","min_mm":[21,12,-5],"max_mm":[25,18,2]}}
        ]
    })).unwrap();
    let map = list(&model).unwrap();
    let column = feature(&map, "mount-column");
    assert_eq!(column["kind"], "boss");
    assert_eq!(column["operation_index"], 2);
    assert_eq!(column["pairable"], false);
    assert_eq!(column["snap_points"].as_array().unwrap().len(), 5);
    assert!(column.get("snap_paths").is_none());
    let height = &column["dimensions"][0];
    assert_eq!(height["kind"], "exposed_height");
    assert_eq!(height["value_mm"], 5.0);
    assert_eq!(height["from_mm"][2], -5.0);
    assert_eq!(height["to_mm"][2], 0.0);
    assert_eq!(dimension(column, "diameter").unwrap()["value_mm"], 5.8);
    assert_eq!(feature(&map, "bore-4")["kind"], "hole");
    assert_eq!(
        map["features"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| entry["kind"] == "boss")
            .count(),
        1
    );
    assert!(
        measure(&model, "mount-column", "bore-4")
            .unwrap_err()
            .contains("supported between holes and straight edges")
    );

    let bounds = feature(&map, "part-bounds");
    assert_eq!(bounds["pickable"], false);
    assert_eq!(bounds["outlines_mm"].as_array().unwrap().len(), 6);
    assert_eq!(dimension(bounds, "overall_z").unwrap()["value_mm"], 27.0);
    assert_eq!(
        dimension(feature(&map, "base-arc-1"), "radius").unwrap()["value_mm"],
        3.0
    );
}

#[test]
fn cylindrical_base_requires_an_intact_outer_rim_for_its_complete_height() {
    let mut input = json!({
        "name":"Cylinder",
        "base":{"shape":"cylinder","center_mm":[3,4],"diameter_mm":18,"z_mm":[-3,12]},
        "operations":[]
    });
    let full = list(&solid(input.clone()).unwrap()).unwrap();
    let cylinder = feature(&full, "base-cylinder");
    assert_eq!(dimension(cylinder, "diameter").unwrap()["value_mm"], 18.0);
    assert_eq!(dimension(cylinder, "height").unwrap()["value_mm"], 15.0);

    input["operations"] =
        json!([{"op":"subtract","tool":{"shape":"box","min_mm":[3,-10,-4],"max_mm":[14,15,13]}}]);
    let clipped = list(&solid(input).unwrap()).unwrap();
    assert!(
        clipped["features"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["kind"] != "cylinder")
    );
}

#[test]
fn profile_bounds_include_components_while_component_bounds_remain_distinct() {
    let input = serde_json::from_value(json!({
        "name":"Profile with box",
        "height_mm":2,"profile_mm":[[4,1],[8,5],[4,9],[0,5]],
        "components":[{"name":"Overhanging block","min_mm":[6,4,2],"max_mm":[12,7,6]}]
    }))
    .unwrap();
    let map = list(&Model::Part(Part::new(input).unwrap())).unwrap();
    let bounds = feature(&map, "part-bounds");
    assert_eq!(dimension(bounds, "overall_x").unwrap()["value_mm"], 12.0);
    assert_eq!(dimension(bounds, "overall_y").unwrap()["value_mm"], 8.0);
    assert_eq!(dimension(bounds, "overall_z").unwrap()["value_mm"], 6.0);

    let component = feature(&map, "component-1");
    assert_eq!(component["kind"], "component");
    assert_eq!(component["pairable"], false);
    assert_eq!(component["snap_paths"].as_array().unwrap().len(), 12);
    assert_eq!(component["snap_points"].as_array().unwrap().len(), 20);
    assert!(component.get("pickable").is_none());
    assert_eq!(dimension(component, "overall_x").unwrap()["value_mm"], 6.0);
    assert_eq!(dimension(component, "overall_y").unwrap()["value_mm"], 3.0);
    assert_eq!(dimension(component, "overall_z").unwrap()["value_mm"], 4.0);
}

fn solid(value: Value) -> Result<Model, String> {
    let input = serde_json::from_value(value).unwrap();
    SolidModel::new(input).map(|solid| Model::Solid(Box::new(solid)))
}

fn feature<'a>(map: &'a Value, id: &str) -> &'a Value {
    map["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|feature| feature["id"] == id)
        .unwrap()
}

fn dimension<'a>(feature: &'a Value, kind: &str) -> Option<&'a Value> {
    feature["dimensions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|dimension| dimension["kind"] == kind)
}

fn construction() -> Value {
    json!({
        "name":"Fixture",
        "base":{"shape":"box","min_mm":[0,0,0],"max_mm":[20,12,4],"radius_mm":2},
        "operations":[
            {"op":"subtract","id":"mount","datum_refs":{"x":"base-x-min","y":"fixture-front"},
             "tool":{"shape":"cylinder","center_mm":[5,5],"diameter_mm":2.9,"z_mm":[-1,5]}},
            {"op":"subtract","tool":{"shape":"cylinder","center_mm":[9,5],"diameter_mm":2,"z_mm":[-1,5]}}
        ],
        "datum_edges":[{"id":"fixture-front","from_mm":[0,1,4],"to_mm":[20,1,4]}]
    })
}

#[test]
fn profile_clearance_is_distinct_from_axis_offsets_and_spacing() {
    let input = serde_json::from_value(json!({
        "name":"Profile","height_mm":3,"profile_mm":[[0,0],[20,0],[20,12],[0,12]],
        "through_holes":[{"center_mm":[5,5],"diameter_mm":2},{"center_mm":[8,5],"diameter_mm":2}]
    }))
    .unwrap();
    let model = Model::Part(Part::new(input).unwrap());
    let map = list(&model).unwrap();
    let bore = feature(&map, "hole-1");
    assert_eq!(bore["anchor_mm"], json!([5.0, 5.0, 3.0]));
    assert_eq!(dimension(bore, "diameter").unwrap()["value_mm"], 2.0);
    assert_eq!(dimension(bore, "center_offset_x").unwrap()["value_mm"], 5.0);
    assert_eq!(
        dimension(bore, "center_offset_y").unwrap()["reference_id"],
        "edge-1"
    );
    assert_eq!(dimension(bore, "wall_clearance").unwrap()["value_mm"], 1.0);
    assert_eq!(
        dimension(bore, "outer_wall_clearance").unwrap()["value_mm"],
        4.0
    );
    assert_eq!(
        measure(&model, "hole-1", "hole-2").unwrap()["value_mm"],
        3.0
    );
    assert_eq!(
        measure(&model, "edge-1", "hole-1").unwrap()["value_mm"],
        4.0
    );
    assert_eq!(
        measure(&model, "edge-1", "edge-3").unwrap()["value_mm"],
        12.0
    );
}

#[test]
fn solid_wall_uses_the_real_section_and_datums_keep_their_identity() {
    let source = construction();
    let model = solid(source.clone()).unwrap();
    let map = list(&model).unwrap();
    let bore = feature(&map, "mount");
    assert_eq!(bore["anchor_mm"], json!([5.0, 5.0, 4.0]));
    assert_eq!(dimension(bore, "diameter").unwrap()["value_mm"], 2.9);
    assert_eq!(
        dimension(bore, "center_offset_x").unwrap()["reference_id"],
        "base-x-min"
    );
    assert_eq!(dimension(bore, "center_offset_x").unwrap()["value_mm"], 5.0);
    assert_eq!(
        dimension(bore, "center_offset_y").unwrap()["source"],
        "design_datum"
    );
    assert_eq!(dimension(bore, "center_offset_y").unwrap()["value_mm"], 4.0);
    assert_eq!(dimension(bore, "wall_clearance").unwrap()["value_mm"], 1.55);
    assert_eq!(
        dimension(bore, "outer_wall_clearance").unwrap()["value_mm"],
        3.55
    );
    assert_eq!(
        dimension(feature(&map, "base-x-min"), "length").unwrap()["value_mm"],
        8.0
    );
    assert_eq!(measure(&model, "mount", "bore-2").unwrap()["value_mm"], 4.0);

    let mut edited = source;
    edited["base"]["min_mm"][0] = json!(-2);
    let after = list(&solid(edited).unwrap()).unwrap();
    let bore = feature(&after, "mount");
    assert_eq!(
        dimension(bore, "center_offset_x").unwrap()["reference_id"],
        "base-x-min"
    );
    assert_eq!(dimension(bore, "center_offset_x").unwrap()["value_mm"], 7.0);
    assert_eq!(dimension(bore, "center_offset_y").unwrap()["value_mm"], 4.0);
}

#[test]
fn interrupted_cut_does_not_claim_wall_clearance() {
    let mut source = construction();
    source["operations"].as_array_mut().unwrap().push(json!({
        "op":"add","tool":{"shape":"box","min_mm":[3,3,0],"max_mm":[7,7,2]}
    }));
    let map = list(&solid(source).unwrap()).unwrap();
    let bore = feature(&map, "mount");
    assert_eq!(bore["anchor_mm"], json!([5.0, 5.0, 4.0]));
    assert!(dimension(bore, "diameter").is_some());
    assert!(dimension(bore, "wall_clearance").is_none());
    assert!(dimension(bore, "outer_wall_clearance").is_none());
}

#[test]
fn authoring_rejects_invalid_refs_and_keeps_legacy_operations() {
    let mut invalid = construction();
    invalid["operations"][0]["datum_refs"]["x"] = json!("fixture-front");
    assert!(matches!(solid(invalid), Err(error) if error.contains("perpendicular to X")));
    let mut duplicate = construction();
    duplicate["operations"][0]["id"] = json!("bore-2");
    assert!(matches!(solid(duplicate), Err(error) if error.contains("duplicate")));

    let mut legacy = construction();
    legacy.as_object_mut().unwrap().remove("datum_edges");
    let operation = legacy["operations"][0].as_object_mut().unwrap();
    operation.remove("id");
    operation.remove("datum_refs");
    let Model::Solid(model) = solid(legacy).unwrap() else {
        unreachable!()
    };
    let persisted = model.inspect();
    let solid = &persisted["solid"];
    assert!(solid.get("datum_edges").is_none());
    assert!(solid["operations"][0].get("id").is_none());
    assert!(solid["operations"][0].get("datum_refs").is_none());
}

#[test]
fn segment_spacing_includes_interior_closest_points() {
    let pair = closest_segments(
        [[-2.0, 0.0, 0.0], [2.0, 0.0, 0.0]],
        [[0.0, -2.0, 3.0], [0.0, 2.0, 3.0]],
    );
    assert_eq!(pair.distance, 3.0);
    assert_eq!(pair.from, [0.0, 0.0, 0.0]);
    assert_eq!(pair.to, [0.0, 0.0, 3.0]);
}
