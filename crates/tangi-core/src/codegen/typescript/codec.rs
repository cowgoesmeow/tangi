use crate::hir::codec::{CodecPlan, CodecSchema};

pub(super) fn emit(
    generator: &super::generator::TypeScriptGenerator<'_>,
    plan: &CodecPlan,
) -> String {
    let definitions = plan
        .definitions
        .iter()
        .map(schema)
        .collect::<Vec<_>>()
        .join(",");
    let fields = plan
        .fields
        .iter()
        .map(|(key, optional, value)| {
            let replay = plan
                .nested_history
                .get(key)
                .map(|owner| {
                    format!(
                        ",(value: any) => {}",
                        generator.replay_mutation(owner, "value")
                    )
                })
                .unwrap_or_default();
            format!("[{},{optional},{}{replay}]", quote(key), schema(value))
        })
        .collect::<Vec<_>>()
        .join(",");
    include_str!("codec_runtime.ts.inc")
        .replace("$DEFINITIONS", &definitions)
        .replace("$FIELDS", &fields)
        .replace("$HISTORY", if plan.history { "true" } else { "false" })
        .replace("$PLAIN", if plan.plain { "true" } else { "false" })
        .replace(
            "$WALKRETURN",
            if plan.asynchronous {
                "Promise<any>"
            } else {
                "any"
            },
        )
        .replace(
            "$DECODERETURN",
            if plan.asynchronous {
                "Promise<any>"
            } else {
                "any"
            },
        )
        .replace("$ASYNC", if plan.asynchronous { "async " } else { "" })
        .replace("$AWAIT", if plan.asynchronous { "await " } else { "" })
}

fn schema(value: &CodecSchema) -> String {
    match value {
        CodecSchema::Primitive(kind) => format!("[{}]", quote(kind)),
        CodecSchema::StringLiteral(value) => format!("['literal',{}]", quote(value)),
        CodecSchema::NumberLiteral(value) => format!("['literal',{value}]"),
        CodecSchema::BoolLiteral(value) => format!("['literal',{value}]"),
        CodecSchema::Ref(index) => format!("['ref',{index}]"),
        CodecSchema::Option(value) => format!("['option',{}]", schema(value)),
        CodecSchema::Array(value) => format!("['array',{}]", schema(value)),
        CodecSchema::Tuple(parts) | CodecSchema::Union(parts) => format!(
            "['{}',[{}]]",
            if matches!(value, CodecSchema::Tuple(_)) {
                "tuple"
            } else {
                "union"
            },
            parts.iter().map(schema).collect::<Vec<_>>().join(",")
        ),
        CodecSchema::Record(fields) => format!(
            "['record',[{}]]",
            fields
                .iter()
                .map(|(key, value)| format!("[{},{}]", quote(key), schema(value)))
                .collect::<Vec<_>>()
                .join(",")
        ),
        CodecSchema::Brand {
            representation,
            constructor,
            fallible,
        } => format!(
            "['brand',{},(value: any) => {constructor}(value),{fallible}]",
            schema(representation)
        ),
        CodecSchema::Mutation(fields, plain) => format!(
            "['mutation',[{}],{plain}]",
            fields
                .iter()
                .map(|(key, optional, value)| format!(
                    "[{},{optional},{}]",
                    quote(key),
                    schema(value)
                ))
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

fn quote(value: &str) -> String {
    serde_json::to_string(value).expect("string serializes")
}
