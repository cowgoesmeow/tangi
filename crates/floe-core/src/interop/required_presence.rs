use super::TsType;
use crate::checker::Type;

fn admits_undefined(ty: &TsType) -> bool {
    match ty {
        TsType::Undefined => true,
        TsType::Union(parts) => parts.iter().any(admits_undefined),
        _ => false,
    }
}

/// Check key presence independently of value assignability. An Option payload
/// permits an explicit undefined value, not omission of a required foreign key.
pub(crate) fn missing_required_fields(expected: &TsType, actual: &Type) -> Vec<String> {
    fn visit(expected: &TsType, actual: &Type, path: &str, missing: &mut Vec<String>) {
        let actual = actual.deep_resolved();
        match (expected, &actual) {
            (TsType::Object(fields) | TsType::NamedIntersection { fields, .. }, Type::Record(values)) => {
                for field in fields {
                    let key = if path.is_empty() { field.name.clone() } else { format!("{path}.{}", field.name) };
                    if let Some((_, value)) = values.iter().find(|(name, _)| name == &field.name) {
                        visit(&field.ty, value, &key, missing);
                    } else if !field.optional && admits_undefined(&field.ty) {
                        missing.push(key);
                    }
                }
            }
            (TsType::Rest(element), _) => visit(element, &actual, path, missing),
            (TsType::Array(element), Type::Array(value)) => {
                visit(element, value, &format!("{path}[]"), missing);
            }
            (TsType::Tuple(elements), Type::Tuple(values)) => {
                for (i, (element, value)) in elements.iter().zip(values).enumerate() {
                    visit(element, value, &format!("{path}[{i}]"), missing);
                }
            }
            // A union accepts any branch. Report only when every branch is
            // structurally applicable and requires keys absent from the value.
            (TsType::Union(parts), _) => {
                let mut shortest: Option<Vec<String>> = None;
                for part in parts {
                    if matches!(part, TsType::Null | TsType::Undefined) {
                        continue;
                    }
                    let mut branch = Vec::new();
                    visit(part, &actual, path, &mut branch);
                    if branch.is_empty() { return; }
                    if shortest.as_ref().is_none_or(|current| branch.len() < current.len()) {
                        shortest = Some(branch);
                    }
                }
                if let Some(branch) = shortest { missing.extend(branch); }
            }
            _ => {}
        }
    }
    let mut missing = Vec::new();
    visit(expected, actual, "", &mut missing);
    missing
}
