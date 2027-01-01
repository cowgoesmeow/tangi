use super::TsType;
use crate::checker::Type;

pub(crate) fn admits_undefined(ty: &TsType) -> bool {
    match ty {
        TsType::Undefined => true,
        TsType::Union(parts) => parts.iter().any(admits_undefined),
        _ => false,
    }
}

/// Check key presence independently of value assignability. An Option payload
/// permits an explicit undefined value, not omission of a required foreign key.
pub(crate) fn missing_required_fields(
    expected: &TsType,
    actual: &Type,
    resolve: &mut impl FnMut(&Type, Option<&TsType>) -> Option<Type>,
) -> Vec<String> {
    fn visit(
        expected: &TsType,
        actual: &Type,
        path: &str,
        missing: &mut Vec<String>,
        resolve: &mut impl FnMut(&Type, Option<&TsType>) -> Option<Type>,
        depth: usize,
    ) {
        if depth >= 64 {
            return;
        }
        let Some(actual) = resolve(&actual.deep_resolved(), None) else {
            return;
        };
        match (expected, &actual) {
            (
                TsType::Object(fields) | TsType::NamedIntersection { fields, .. },
                Type::Record(values),
            ) => {
                for field in fields {
                    let key = if path.is_empty() {
                        field.name.clone()
                    } else {
                        format!("{path}.{}", field.name)
                    };
                    if let Some((_, value)) = values.iter().find(|(name, _)| name == &field.name) {
                        visit(&field.ty, value, &key, missing, resolve, depth + 1);
                    } else if !field.optional && admits_undefined(&field.ty) {
                        missing.push(key);
                    }
                }
            }
            (TsType::Rest(element), _) => {
                visit(element, &actual, path, missing, resolve, depth + 1)
            }
            (TsType::Array(element), Type::Array(value)) => {
                visit(
                    element,
                    value,
                    &format!("{path}[]"),
                    missing,
                    resolve,
                    depth + 1,
                );
            }
            (TsType::Tuple(elements), Type::Tuple(values)) => {
                for (i, (element, value)) in elements.iter().zip(values).enumerate() {
                    visit(
                        element,
                        value,
                        &format!("{path}[{i}]"),
                        missing,
                        resolve,
                        depth + 1,
                    );
                }
            }
            // A union accepts any branch. Report only when every branch is
            // structurally applicable and requires keys absent from the value.
            (TsType::Union(parts), _) => {
                let present = if parts.contains(&TsType::Undefined) {
                    actual.option_inner().unwrap_or(&actual)
                } else {
                    &actual
                };
                let mut shortest: Option<Vec<String>> = None;
                for part in parts {
                    if matches!(part, TsType::Null | TsType::Undefined) {
                        continue;
                    }
                    let Some(branch_actual) = resolve(present, Some(part)) else {
                        continue;
                    };
                    let mut branch = Vec::new();
                    visit(part, &branch_actual, path, &mut branch, resolve, depth + 1);
                    if branch.is_empty() {
                        return;
                    }
                    if shortest
                        .as_ref()
                        .is_none_or(|current| branch.len() < current.len())
                    {
                        shortest = Some(branch);
                    }
                }
                if let Some(branch) = shortest {
                    missing.extend(branch);
                }
            }
            _ => {}
        }
    }
    let mut missing = Vec::new();
    visit(expected, actual, "", &mut missing, resolve, 0);
    missing
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interop::ObjectField;

    #[test]
    fn optional_record_payload_still_requires_undefined_capable_keys() {
        let expected = TsType::Object(vec![ObjectField {
            name: "child".into(),
            optional: false,
            ty: TsType::Union(vec![
                TsType::Object(vec![
                    ObjectField {
                        name: "id".into(),
                        optional: false,
                        ty: TsType::Primitive("number".into()),
                    },
                    ObjectField {
                        name: "key".into(),
                        optional: false,
                        ty: TsType::Union(vec![
                            TsType::Primitive("string".into()),
                            TsType::Undefined,
                        ]),
                    },
                ]),
                TsType::Undefined,
            ]),
        }]);
        let missing = Type::Record(vec![(
            "child".into(),
            Type::option_of(Type::Record(vec![("id".into(), Type::Number)])),
        )]);
        assert_eq!(
            missing_required_fields(&expected, &missing, &mut |ty, _| Some(ty.clone())),
            vec!["child.key"]
        );
        let present = Type::Record(vec![(
            "child".into(),
            Type::option_of(Type::Record(vec![
                ("id".into(), Type::Number),
                ("key".into(), Type::option_of(Type::String)),
            ])),
        )]);
        assert!(
            missing_required_fields(&expected, &present, &mut |ty, _| Some(ty.clone())).is_empty()
        );
        let absent = Type::Record(vec![("child".into(), Type::option_of(Type::Unknown))]);
        assert!(
            missing_required_fields(&expected, &absent, &mut |ty, _| Some(ty.clone())).is_empty()
        );
    }
}
