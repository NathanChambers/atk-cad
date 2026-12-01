use serde::Deserialize;
use serde_json::{Map, Number, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const PARAMETERS_VERSION: u32 = 1;

#[derive(Default)]
pub(crate) struct Parameters {
    definitions: Map<String, Value>,
    values: BTreeMap<String, f64>,
    dependencies: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ParameterDocument {
    version: u32,
    parameters: Value,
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
        Value::Object(fields) => is_expression(fields) || fields.values().any(contains_expressions),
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

        Self::new(document.parameters)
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
        })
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
        Self::new(Value::Object(definitions))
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
        let numeric = resolve_tree(input, &mut |name| {
            let value = self.lookup(name)?;
            used.insert(name.to_owned());
            Ok(value)
        })?;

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
    lookup: &mut impl FnMut(&str) -> Result<f64, String>,
) -> Result<Value, String> {
    match input {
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
                let value =
                    resolve_tree(value, lookup).map_err(|error| format!("{field}: {error}"))?;
                resolved.insert(field.clone(), value);
            }
            Ok(Value::Object(resolved))
        }
        Value::Array(values) => {
            let mut resolved = Vec::with_capacity(values.len());
            for (index, value) in values.iter().enumerate() {
                let value =
                    resolve_tree(value, lookup).map_err(|error| format!("[{index}]: {error}"))?;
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
