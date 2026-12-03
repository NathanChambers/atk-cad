use crate::assembly::Assembly;
use crate::motion::CollisionBody;
use crate::parameters::Parameters;
use crate::solid::intersection_volume;
use crate::storage::Model;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WeldFitInput {
    pairs: Vec<[String; 2]>,
    search_mm: f64,
    #[serde(default)]
    pose: BTreeMap<String, f64>,
}

impl WeldFitInput {
    pub(crate) fn measure(
        &self,
        assembly: &Assembly,
        project: &Path,
        parameters: &Parameters,
    ) -> Result<Value, String> {
        if !(1..=64).contains(&self.pairs.len()) {
            return Err("Weld fit requires 1 to 64 placement pairs".into());
        }
        if !self.search_mm.is_finite()
            || !(0.0..=100_000.0).contains(&self.search_mm)
            || self.search_mm == 0.0
        {
            return Err("Weld fit search distance must be positive and at most 100000 mm".into());
        }
        let pose = assembly.pose_with(&self.pose)?;
        let mut pairs = BTreeSet::new();
        let mut models = BTreeMap::new();
        let mut reports = Vec::with_capacity(self.pairs.len());
        for [left, right] in &self.pairs {
            let mut key = [left.as_str(), right.as_str()];
            key.sort_unstable();
            if left == right || !pairs.insert(key) {
                return Err(format!(
                    "Weld fit needs a distinct pair, found '{left}' and '{right}'"
                ));
            }
            for path in [left, right] {
                if !models.contains_key(path) {
                    let (model, transform) =
                        assembly.posed_placement(project, parameters, path, &pose)?;
                    let Model::Solid(solid) = model else {
                        return Err(format!(
                            "Weld placement '{path}' must be a constructed solid"
                        ));
                    };
                    let body =
                        CollisionBody::solid(path, &solid.input.name, solid.manifold(), transform)?;
                    models.insert(path.clone(), body);
                }
            }

            let (_, _, first) = models[left].geometry();
            let (_, _, second) = models[right].geometry();
            let overlap = intersection_volume(first, second)?;
            let distance = first.min_gap(second, self.search_mm);
            if !distance.is_finite() {
                return Err(format!(
                    "Could not calculate the minimum gap for '{left}' and '{right}'"
                ));
            }
            let gap = (distance < self.search_mm).then_some(distance);
            reports.push(
                json!({"left":left,"right":right,"overlap_mm3":overlap,"minimum_gap_mm":gap}),
            );
        }

        Ok(json!({"pose":pose,"search_mm":self.search_mm,"pairs":reports}))
    }
}
