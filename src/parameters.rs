use crate::datum::{self, DatumDefinition, ResolvedDatum};
use crate::model::round_mm_to_model_grid;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const PARAMETERS_VERSION: u32 = 1;
const NODE_PREFIX: &str = "node__";
const NODE_AXES: [&str; 3] = ["x", "y", "z"];

#[derive(Default)]
pub(crate) struct Parameters {
    definitions: Map<String, Value>,
    values: BTreeMap<String, f64>,
    dependencies: BTreeMap<String, BTreeSet<String>>,
    tube_stock: BTreeMap<String, TubeStockDefinition>,
    datum_definitions: BTreeMap<String, DatumDefinition>,
    datums: BTreeMap<String, ResolvedDatum>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ParameterDocument {
    version: u32,
    parameters: Value,
    #[serde(default)]
    tube_stock: BTreeMap<String, TubeStockDefinition>,
    #[serde(default)]
    datums: BTreeMap<String, DatumDefinition>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TubeStockDefinition {
    material_grade: String,
    condition: String,
    diameter_mm: f64,
    wall_mm: f64,
}

enum Scalar<'a> {
    Literal(f64),
    Reference(&'a str),
    Operation(Operator, Box<[Scalar<'a>; 2]>),
}

enum Operator {
    Add,
    Subtract,
    Multiply,
    Divide,
}

pub(crate) fn document_path(project: &Path) -> PathBuf {
    project.join(".cad").join("parameters.json")
}

pub(crate) fn contains_expressions(value: &Value) -> bool {
    match value {
        Value::Array(values) => values.iter().any(contains_expressions),
        Value::Object(fields) => {
            is_recipe_reference(fields)
                || fields.contains_key("stock_ref")
                || fields.values().any(contains_expressions)
        }
        _ => false,
    }
}

impl Parameters {
    pub(crate) fn load(project: &Path) -> Result<Self, String> {
        let path = document_path(project);
        let contents = match fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(format!("Read project parameters: {error}")),
        };

        let document: ParameterDocument = serde_json::from_str(&contents)
            .map_err(|error| format!("Read project parameters JSON: {error}"))?;
        if document.version != PARAMETERS_VERSION {
            return Err(format!(
                "Unsupported project parameters version {}",
                document.version
            ));
        }

        Self::new(document.parameters)?
            .with_tube_stock(document.tube_stock)?
            .with_datums(document.datums)
    }

    pub(crate) fn new(definitions: Value) -> Result<Self, String> {
        let Value::Object(definitions) = definitions else {
            return Err("Project parameters must be a JSON object of named definitions".into());
        };

        let mut expressions = BTreeMap::new();
        let mut dependencies = BTreeMap::new();
        for (name, definition) in &definitions {
            if !valid_name(name) {
                return Err(format!(
                    "Invalid parameter name '{name}'; use an ASCII identifier"
                ));
            }

            let expression = Scalar::parse(definition)
                .map_err(|error| format!("Parameter '{name}': {error}"))?;
            let mut references = BTreeSet::new();
            expression.collect_references(&mut references);
            dependencies.insert(name.clone(), references);
            expressions.insert(name.as_str(), expression);
        }

        let values = evaluate_definitions(&expressions, &dependencies)?;
        Ok(Self {
            definitions,
            values,
            dependencies,
            tube_stock: BTreeMap::new(),
            datum_definitions: BTreeMap::new(),
            datums: BTreeMap::new(),
        })
    }

    pub(crate) fn with_tube_stock(
        mut self,
        stock: BTreeMap<String, TubeStockDefinition>,
    ) -> Result<Self, String> {
        for (reference, definition) in &stock {
            if !crate::storage::valid_session_id(reference) {
                return Err(format!("Invalid tube stock reference '{reference}'"));
            }
            if definition.material_grade.trim().is_empty() || definition.condition.trim().is_empty()
            {
                return Err(format!(
                    "Tube stock '{reference}' requires a material grade and condition"
                ));
            }
            let diameter = crate::model::micrometres(definition.diameter_mm)?;
            let wall = crate::model::micrometres(definition.wall_mm)?;
            if wall <= 0 || wall * 2 >= diameter {
                return Err(format!(
                    "Tube stock '{reference}' needs a wall between zero and half its diameter"
                ));
            }
        }

        self.tube_stock = stock;
        Ok(self)
    }

    pub(crate) fn tube_stock(&self) -> &BTreeMap<String, TubeStockDefinition> {
        &self.tube_stock
    }

    pub(crate) fn with_definitions(&self, definitions: Map<String, Value>) -> Result<Self, String> {
        let mut updated = Self::new(Value::Object(definitions))?;
        updated.tube_stock = self.tube_stock.clone();
        updated.with_datums(self.datum_definitions.clone())
    }

    pub(crate) fn with_datums(
        mut self,
        definitions: BTreeMap<String, DatumDefinition>,
    ) -> Result<Self, String> {
        let datums = datum::resolve(&definitions, |position| {
            resolve_tree(position, &mut |_| None, &self.tube_stock, &mut |name| {
                self.lookup(name)
            })
        })?;
        self.datum_definitions = definitions;
        self.datums = datums;
        Ok(self)
    }

    pub(crate) fn datum_definitions(&self) -> &BTreeMap<String, DatumDefinition> {
        &self.datum_definitions
    }

    pub(crate) fn datums(&self) -> &BTreeMap<String, ResolvedDatum> {
        &self.datums
    }

    pub(crate) fn nodes(&self) -> BTreeMap<String, [f64; 3]> {
        self.values
            .keys()
            .filter_map(|name| name.strip_prefix(NODE_PREFIX)?.strip_suffix("__x"))
            .filter_map(|encoded| {
                let name = encoded.replace('_', "-");
                if !valid_node_id(&name) {
                    return None;
                }
                let [x, y, z] = NODE_AXES.map(|axis| self.values.get(&node_axis(&name, axis)));
                Some((name, [*x?, *y?, *z?]))
            })
            .collect()
    }

    pub(crate) fn definitions(&self) -> &Map<String, Value> {
        &self.definitions
    }

    pub(crate) fn with_overrides(&self, overrides: &BTreeMap<String, f64>) -> Result<Self, String> {
        let mut definitions = self.definitions.clone();
        for (name, value) in overrides {
            if !definitions.contains_key(name) {
                return Err(missing_parameter(name));
            }
            let number = Number::from_f64(*value)
                .ok_or_else(|| format!("Parameter override '{name}' must be finite"))?;
            definitions.insert(name.clone(), Value::Number(number));
        }
        self.with_definitions(definitions)
    }

    pub(crate) fn values(&self) -> &BTreeMap<String, f64> {
        &self.values
    }

    pub(crate) fn lookup(&self, name: &str) -> Result<f64, String> {
        self.values
            .get(name)
            .copied()
            .ok_or_else(|| missing_parameter(name))
    }

    pub(crate) fn resolve(&self, input: &Value) -> Result<Value, String> {
        self.resolve_with_names(input).map(|(resolved, _)| resolved)
    }

    pub(crate) fn resolve_with_names(
        &self,
        input: &Value,
    ) -> Result<(Value, BTreeSet<String>), String> {
        let mut used = BTreeSet::new();
        let mut used_datums = Vec::new();
        let mut lookup_datum = |name: &str| {
            let resolved = self.datums.get(name).copied()?;
            used_datums.push(name.to_owned());
            Some(resolved)
        };
        let mut lookup = |name: &str| {
            let value = self.lookup(name)?;
            used.insert(name.to_owned());
            Ok(value)
        };
        let numeric = resolve_tree(input, &mut lookup_datum, &self.tube_stock, &mut lookup)?;

        let mut visited_datums = BTreeSet::new();
        while let Some(name) = used_datums.pop() {
            if !visited_datums.insert(name.clone()) {
                continue;
            }
            match &self.datum_definitions[&name] {
                DatumDefinition::Point { position_mm } => {
                    if let Some(alias) = datum::point_alias(position_mm) {
                        used_datums.push(alias.to_owned());
                    } else {
                        resolve_tree(position_mm, &mut |_| None, &self.tube_stock, &mut lookup)?;
                    }
                }
                DatumDefinition::Axis { from, to, roll } => {
                    used_datums.extend([from.clone(), to.clone(), roll.clone()]);
                }
            }
        }

        let mut pending: Vec<_> = used.iter().cloned().collect();
        while let Some(name) = pending.pop() {
            for reference in &self.dependencies[&name] {
                if used.insert(reference.clone()) {
                    pending.push(reference.clone());
                }
            }
        }

        Ok((numeric, used))
    }
}

pub(crate) fn node_updates(
    nodes: BTreeMap<String, [f64; 3]>,
) -> Result<Map<String, Value>, String> {
    if nodes.is_empty() {
        return Err("Supply at least one project node".into());
    }

    let mut updates = Map::new();
    for (name, point) in nodes {
        if !valid_node_id(&name) {
            return Err(format!("Invalid project node ID '{name}'"));
        }

        for (coordinate, axis) in point.into_iter().zip(NODE_AXES) {
            let coordinate = crate::model::mm(crate::model::micrometres(coordinate)?);
            updates.insert(node_axis(&name, axis), Value::from(coordinate));
        }
    }
    Ok(updates)
}

fn valid_node_id(name: &str) -> bool {
    crate::storage::valid_session_id(name) && !name.contains('_')
}

fn node_axis(name: &str, axis: &str) -> String {
    format!("{NODE_PREFIX}{}__{axis}", name.replace('-', "_"))
}

pub(crate) fn is_recipe_reference(fields: &Map<String, Value>) -> bool {
    is_expression(fields) || fields.contains_key("node") || fields.contains_key("datum_ref")
}

fn is_expression(fields: &Map<String, Value>) -> bool {
    fields.contains_key("param") || fields.contains_key("expr")
}

fn valid_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn missing_parameter(name: &str) -> String {
    format!("Unknown parameter '{name}'")
}

fn evaluate_definitions(
    definitions: &BTreeMap<&str, Scalar<'_>>,
    dependencies: &BTreeMap<String, BTreeSet<String>>,
) -> Result<BTreeMap<String, f64>, String> {
    let mut values = BTreeMap::new();
    let mut active = BTreeSet::new();
    let mut ancestry = Vec::new();
    let mut pending = Vec::new();
    for name in definitions.keys().copied() {
        pending.push((name, false));
        while let Some((name, expanded)) = pending.pop() {
            if expanded {
                let value = definitions[name]
                    .evaluate(&mut |reference| {
                        values
                            .get(reference)
                            .copied()
                            .ok_or_else(|| missing_parameter(reference))
                    })
                    .map_err(|error| format!("Parameter '{name}': {error}"))?;
                values.insert(name.to_owned(), value);
                active.remove(name);
                ancestry.pop();
                continue;
            }
            if values.contains_key(name) {
                continue;
            }
            if !active.insert(name) {
                let start = ancestry
                    .iter()
                    .position(|ancestor| *ancestor == name)
                    .unwrap_or_default();
                let mut cycle = ancestry[start..].to_vec();
                cycle.push(name);
                return Err(format!("Parameter cycle: {}", cycle.join(" -> ")));
            }

            ancestry.push(name);
            let references = &dependencies[name];
            pending.push((name, true));
            for reference in references.iter().rev() {
                if !definitions.contains_key(reference.as_str()) {
                    return Err(format!(
                        "Parameter '{name}': {}",
                        missing_parameter(reference)
                    ));
                }
                pending.push((reference.as_str(), false));
            }
        }
    }
    Ok(values)
}

fn resolve_tree(
    input: &Value,
    lookup_datum: &mut impl FnMut(&str) -> Option<ResolvedDatum>,
    tube_stock: &BTreeMap<String, TubeStockDefinition>,
    lookup: &mut impl FnMut(&str) -> Result<f64, String>,
) -> Result<Value, String> {
    match input {
        Value::Object(fields) if fields.contains_key("datum_ref") => {
            let name = fields["datum_ref"]
                .as_str()
                .ok_or("Datum reference must name a datum")?;
            if fields.len() > 2 || (fields.len() == 2 && !fields.contains_key("field")) {
                return Err("Datum reference takes a name and an optional field".into());
            }
            let field = fields.get("field").map_or(Ok("position_mm"), |value| {
                value
                    .as_str()
                    .ok_or("Datum reference field must be a string")
            })?;
            let datum = lookup_datum(name).ok_or_else(|| format!("Unknown datum '{name}'"))?;
            match (datum, field) {
                (ResolvedDatum::Point { position_mm }, "position_mm") => {
                    Ok(serde_json::json!(position_mm))
                }
                (ResolvedDatum::Axis { origin_mm, .. }, "origin_mm") => {
                    Ok(serde_json::json!(origin_mm))
                }
                (ResolvedDatum::Axis { length_mm, .. }, "length_mm") => {
                    let value = round_mm_to_model_grid(length_mm)
                        .map_err(|error| format!("Datum '{name}' length: {error}"))?;
                    Ok(Value::from(value))
                }
                (ResolvedDatum::Axis { basis, .. }, "basis") => Ok(serde_json::json!(basis)),
                _ => Err(format!("Datum '{name}' has no field '{field}'")),
            }
        }
        Value::Object(fields) if fields.contains_key("node") => {
            let name = fields["node"]
                .as_str()
                .filter(|name| fields.len() == 1 && valid_node_id(name))
                .ok_or("Node reference must name one project node")?;
            let [x, y, z] = NODE_AXES.map(|axis| lookup(&node_axis(name, axis)));
            let missing = |_| format!("Unknown project node '{name}'");
            Ok(serde_json::json!([
                x.map_err(missing)?,
                y.map_err(missing)?,
                z.map_err(missing)?
            ]))
        }
        Value::Object(fields) if is_expression(fields) => {
            let scalar = Scalar::parse(input)?;
            let number = scalar.evaluate(lookup)?;
            let number =
                Number::from_f64(number).ok_or("Expression did not produce a finite number")?;
            Ok(Value::Number(number))
        }
        Value::Object(fields) => {
            let mut resolved = Map::new();
            for (field, value) in fields {
                let value = resolve_tree(value, lookup_datum, tube_stock, lookup)
                    .map_err(|error| format!("{field}: {error}"))?;
                resolved.insert(field.clone(), value);
            }
            if let Some(reference) = resolved.remove("stock_ref") {
                let reference = reference
                    .as_str()
                    .ok_or("Tube stock reference must be a string")?;
                let shape = fields.get("shape").and_then(Value::as_str);
                if !matches!(shape, Some("round_tube" | "bent_round_tube")) {
                    return Err(
                        "stock_ref requires a round_tube or bent_round_tube primitive".into(),
                    );
                }
                if ["stock", "diameter_mm", "wall_mm"]
                    .iter()
                    .any(|key| resolved.contains_key(*key))
                {
                    return Err("Use stock_ref or individual tube stock and dimensions".into());
                }
                let stock = tube_stock
                    .get(reference)
                    .ok_or_else(|| format!("Unknown tube stock '{reference}'"))?;
                resolved.insert("stock".into(), serde_json::json!({"reference":reference,"material_grade":stock.material_grade,"condition":stock.condition}));
                resolved.insert("diameter_mm".into(), Value::from(stock.diameter_mm));
                resolved.insert("wall_mm".into(), Value::from(stock.wall_mm));
            }
            Ok(Value::Object(resolved))
        }
        Value::Array(values) => {
            let mut resolved = Vec::with_capacity(values.len());
            for (index, value) in values.iter().enumerate() {
                let value = resolve_tree(value, lookup_datum, tube_stock, lookup)
                    .map_err(|error| format!("[{index}]: {error}"))?;
                resolved.push(value);
            }
            Ok(Value::Array(resolved))
        }
        _ => Ok(input.clone()),
    }
}

impl<'a> Scalar<'a> {
    fn parse(value: &'a Value) -> Result<Self, String> {
        if let Some(number) = value.as_f64().filter(|number| number.is_finite()) {
            return Ok(Self::Literal(number));
        }

        let Some(fields) = value.as_object().filter(|fields| fields.len() == 1) else {
            return Err("Expected a number, a parameter reference, or a binary expression".into());
        };

        if let Some(reference) = fields.get("param") {
            let name = reference
                .as_str()
                .filter(|name| valid_name(name))
                .ok_or("Parameter reference must name an ASCII identifier")?;
            return Ok(Self::Reference(name));
        }

        let Some([operator, first, second]) = fields
            .get("expr")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
        else {
            return Err(
                "An expression must supply a binary operator and exactly two operands".into(),
            );
        };
        let operator = match operator.as_str() {
            Some("+") => Operator::Add,
            Some("-") => Operator::Subtract,
            Some("*") => Operator::Multiply,
            Some("/") => Operator::Divide,
            _ => return Err("Expression operator must be +, -, *, or /".into()),
        };
        let first = Self::parse(first)?;
        let second = Self::parse(second)?;
        Ok(Self::Operation(operator, Box::new([first, second])))
    }

    fn collect_references(&self, references: &mut BTreeSet<String>) {
        match self {
            Self::Literal(_) => (),
            Self::Reference(name) => {
                references.insert((*name).to_owned());
            }
            Self::Operation(_, operands) => {
                for operand in operands.iter() {
                    operand.collect_references(references);
                }
            }
        }
    }

    fn evaluate(
        &self,
        lookup: &mut impl FnMut(&str) -> Result<f64, String>,
    ) -> Result<f64, String> {
        let value = match self {
            Self::Literal(number) => *number,
            Self::Reference(name) => lookup(name)?,
            Self::Operation(operator, operands) => {
                let first = operands[0].evaluate(lookup)?;
                let second = operands[1].evaluate(lookup)?;
                match operator {
                    Operator::Add => first + second,
                    Operator::Subtract => first - second,
                    Operator::Multiply => first * second,
                    Operator::Divide if second != 0.0 => first / second,
                    Operator::Divide => {
                        return Err("Division by zero in parameter expression".into());
                    }
                }
            }
        };
        if !value.is_finite() {
            return Err("Parameter expression must evaluate to a finite number".into());
        }
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn axis_recipes_track_transitive_parameters_and_recompute_overrides() {
        let definitions = serde_json::from_value(json!({
            "start":{"kind":"point","position_mm":[0,0,0]},
            "end":{"kind":"point","position_mm":[{"param":"span_mm"},0,0]},
            "end_alias":{"kind":"point","position_mm":{"datum_ref":"end"}},
            "roll":{"kind":"point","position_mm":[0,1,0]},
            "link":{"kind":"axis","from":"start","to":"end_alias","roll":"roll"}
        }))
        .unwrap();
        let parameters = Parameters::new(json!({
            "span_mm":{"expr":["*",{"param":"half_span_mm"},2]},
            "half_span_mm":10,
            "unused_mm":1
        }))
        .unwrap()
        .with_datums(definitions)
        .unwrap();

        let recipe = json!({"datum_ref":"link","field":"length_mm"});
        let (length, dependencies) = parameters.resolve_with_names(&recipe).unwrap();
        assert_eq!(length, json!(20.0));
        assert_eq!(
            dependencies,
            ["half_span_mm", "span_mm"].map(str::to_owned).into()
        );

        let scoped = parameters
            .with_overrides(&BTreeMap::from([("half_span_mm".to_owned(), 15.0)]))
            .unwrap();
        assert_eq!(scoped.resolve(&recipe).unwrap(), json!(30.0));
        assert_eq!(parameters.resolve(&recipe).unwrap(), json!(20.0));
    }

    #[test]
    fn resolves_recipes_and_reports_distinct_transitive_dependencies() {
        let parameters = Parameters::new(json!({
            "span_mm":20,
            "half_span_mm":{"expr":["/",{"param":"span_mm"},2]},
            "reference_x_mm":{"param":"half_span_mm"},
            "unrelated":5
        }))
        .unwrap();
        let recipe = json!({"name":"Model","values":[{"param":"reference_x_mm"},
            {"expr":["+",{"param":"half_span_mm"},{"expr":["*",2,3]}]},-1]});
        assert!(contains_expressions(&recipe));
        assert!(!contains_expressions(&json!({"values":[1,2,3]})));

        let (numeric, names) = parameters.resolve_with_names(&recipe).unwrap();
        assert_eq!(numeric, json!({"name":"Model","values":[10.0,16.0,-1]}));
        assert_eq!(
            names,
            ["half_span_mm", "reference_x_mm", "span_mm"]
                .map(str::to_owned)
                .into()
        );
        assert_eq!(parameters.lookup("unrelated").unwrap(), 5.0);
    }

    #[test]
    fn rejects_invalid_definitions_and_numeric_failures() {
        let cycle = Parameters::new(json!({"a":{"param":"b"},"b":{"expr":["*",2,{"param":"a"}]}}));
        assert!(matches!(cycle, Err(error) if error.contains("a -> b -> a")));

        let missing = Parameters::new(json!({"width":{"param":"span"}}));
        assert!(matches!(missing, Err(error) if error.contains("Unknown parameter 'span'")));

        let invalid = Parameters::new(json!({"1dimension":2}));
        assert!(matches!(invalid, Err(error) if error.contains("Invalid parameter name")));

        let parameters = Parameters::default();
        let zero = parameters
            .resolve(&json!({"wall":{"expr":["/",1,0]}}))
            .unwrap_err();
        assert!(zero.contains("wall: Division by zero"));
        let overflow = parameters
            .resolve(&json!({"expr":["*",1e308,1e308]}))
            .unwrap_err();
        assert!(overflow.contains("finite number"));
        let malformed = parameters.resolve(&json!({"param":"a","extra":1}));
        assert!(malformed.is_err());
    }
}
