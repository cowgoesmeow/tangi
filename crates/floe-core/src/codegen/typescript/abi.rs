use crate::interop::TsType;

pub(super) fn ty(t: &TsType, floe: bool) -> String {
    match t {
        TsType::Union(parts) => {
            let mut types: Vec<_> = parts.iter().map(|t| ty(t, floe)).collect();
            if floe && t.is_nullable() {
                if !parts.contains(&TsType::Null) {
                    types.push("null".into());
                }
                if !parts.contains(&TsType::Undefined) {
                    types.push("undefined".into());
                }
            }
            types.join(" | ")
        }
        TsType::Array(t) | TsType::Rest(t) => format!("Array<{}>", ty(t, floe)),
        TsType::Tuple(ts) => format!(
            "[{}]",
            ts.iter()
                .map(|t| ty(t, floe))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        TsType::Object(fields) => format!(
            "{{ {} }}",
            fields
                .iter()
                .map(|f| format!(
                    "{}{}: {}",
                    serde_json::Value::from(f.name.as_str()),
                    if f.optional { "?" } else { "" },
                    ty(&f.ty, floe)
                ))
                .collect::<Vec<_>>()
                .join("; ")
        ),
        TsType::Generic { name, args } => format!(
            "{name}<{}>",
            args.iter()
                .map(|t| ty(t, floe))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        TsType::Function {
            params,
            return_type,
        } => format!(
            "({}) => {}",
            params
                .iter()
                .enumerate()
                .map(|(i, p)| format!(
                    "{}p{i}{}: {}",
                    if matches!(p.ty, TsType::Rest(_)) {
                        "..."
                    } else {
                        ""
                    },
                    if p.optional { "?" } else { "" },
                    ty(&p.ty, floe)
                ))
                .collect::<Vec<_>>()
                .join(", "),
            ty(return_type, floe)
        ),
        TsType::Any | TsType::Unknown => "unknown".into(),
        _ => crate::interop::ts_type_to_string(t),
    }
}

pub(super) fn needs_conversion(t: &TsType) -> bool {
    match t {
        TsType::Array(inner) | TsType::Rest(inner) => needs_conversion(inner),
        TsType::Tuple(items) => items.iter().any(needs_conversion),
        TsType::Object(fields) => fields.iter().any(|f| f.optional || needs_conversion(&f.ty)),
        _ => t.is_nullable(),
    }
}

/// None is directional; Settable's null is a distinct, preserved state.
pub(super) fn convert(t: &TsType, value: &str, outbound: bool) -> String {
    match t {
        TsType::Union(parts) if t.is_nullable() => {
            let mut payload = parts
                .iter()
                .filter(|t| !matches!(t, TsType::Null | TsType::Undefined));
            let inner = if let (Some(inner), None) = (payload.next(), payload.next()) {
                convert(inner, value, outbound)
            } else {
                value.into()
            };
            let absent = if outbound && !parts.iter().any(|t| matches!(t, TsType::Undefined)) {
                "null"
            } else {
                "undefined"
            };
            format!("({value} == null ? {absent} : {inner})")
        }
        TsType::Array(inner) | TsType::Rest(inner) => {
            let converted = convert(inner, "$item", outbound);
            if converted == "$item" {
                value.into()
            } else {
                format!("{value}.map($item => {converted})")
            }
        }
        TsType::Tuple(parts) => {
            if !needs_conversion(t) {
                return value.into();
            }
            format!(
                "[{}]",
                parts
                    .iter()
                    .enumerate()
                    .map(|(i, t)| convert(t, &format!("{value}[{i}]"), outbound))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        TsType::Object(fields) => {
            if !needs_conversion(t) {
                return value.into();
            }
            format!("({{ {} }})", fields.iter().map(|f| {
                let key = serde_json::Value::from(f.name.as_str());
                let field = format!("{value}[{key}]");
                let converted = if f.optional && matches!(&f.ty, TsType::Union(parts) if parts.iter().any(|t| matches!(t, TsType::Null))) {
                    // Optional nullable fields are Settable: null means Clear.
                    format!("({field} === null ? null : {})", convert(&f.ty, &field, outbound))
                } else { convert(&f.ty, &field, outbound) };
                if f.optional { format!("...({field} === undefined ? {{}} : {{ [{key}]: {converted} }})") }
                else { format!("[{key}]: {converted}") }
            }).collect::<Vec<_>>().join(", "))
        }
        _ => value.into(),
    }
}
