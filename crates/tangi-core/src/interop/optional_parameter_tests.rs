use crate::checker::Type;
use crate::interop::{FunctionParam, ObjectField, TsType, wrap_boundary_type};

#[test]
fn optional_nullable_parameters_use_settable_without_changing_required_nullable() {
    let nullable = TsType::Union(vec![
        TsType::Primitive("boolean".into()),
        TsType::Null,
        TsType::Undefined,
    ]);
    let signature = TsType::Function {
        params: vec![
            FunctionParam {
                optional: false,
                ty: nullable.clone(),
            },
            FunctionParam {
                optional: true,
                ty: nullable.clone(),
            },
            FunctionParam {
                optional: true,
                ty: TsType::Primitive("number".into()),
            },
        ],
        return_type: Box::new(TsType::Primitive("void".into())),
    };
    let Type::Function {
        params,
        required_params,
        ..
    } = wrap_boundary_type(&signature)
    else {
        panic!("function")
    };
    assert_eq!(required_params, 1);
    assert_eq!(
        params[0],
        Type::option_of(Type::TsUnion(vec![Type::Bool, Type::Null]))
    );
    assert_eq!(params[1], Type::Settable(std::sync::Arc::new(Type::Bool)));
    assert_eq!(params[2], Type::option_of(Type::Number));
    let Type::Record(fields) = wrap_boundary_type(&TsType::Object(vec![ObjectField {
        name: "flag".into(),
        optional: true,
        ty: nullable,
    }])) else {
        panic!("record")
    };
    assert_eq!(fields[0].1, params[0]);
}

#[test]
fn optional_nullable_literal_union_retains_its_payload_members() {
    let mode = TsType::Union(vec![
        TsType::StringLiteral("read".into()),
        TsType::StringLiteral("write".into()),
        TsType::Null,
        TsType::Undefined,
    ]);
    let signature = TsType::Function {
        params: vec![FunctionParam {
            optional: true,
            ty: mode,
        }],
        return_type: Box::new(TsType::Primitive("void".into())),
    };
    let Type::Function { params, .. } = wrap_boundary_type(&signature) else {
        panic!("function")
    };
    assert_eq!(
        params[0],
        Type::Settable(std::sync::Arc::new(Type::TsUnion(vec![
            Type::StringLiteral("read".into()),
            Type::StringLiteral("write".into()),
        ])))
    );
}

#[test]
fn optional_field_unions_normalize_payloads_after_removing_absence() {
    for (parts, expected) in [
        (
            vec![
                TsType::BooleanLiteral(false),
                TsType::BooleanLiteral(true),
                TsType::Undefined,
            ],
            Type::Bool,
        ),
        (
            vec![
                TsType::StringLiteral("read".into()),
                TsType::StringLiteral("write".into()),
                TsType::Undefined,
            ],
            Type::TsUnion(vec![
                Type::StringLiteral("read".into()),
                Type::StringLiteral("write".into()),
            ]),
        ),
    ] {
        let Type::Record(fields) = wrap_boundary_type(&TsType::Object(vec![ObjectField {
            name: "value".into(),
            optional: true,
            ty: TsType::Union(parts),
        }])) else {
            panic!("record")
        };
        assert_eq!(
            fields.iter().find(|(name, _)| name == "value").unwrap().1,
            Type::option_of(expected)
        );
    }
}

#[test]
fn nullable_object_reads_and_patch_parameters_have_distinct_contracts() {
    let shape = TsType::Object(vec![ObjectField {
        name: "value".into(),
        optional: true,
        ty: TsType::Union(vec![TsType::Primitive("string".into()), TsType::Null]),
    }]);
    let signature = TsType::Function {
        params: vec![FunctionParam {
            ty: shape.clone(),
            optional: false,
        }],
        return_type: Box::new(shape),
    };
    let Type::Function {
        params,
        return_type,
        ..
    } = wrap_boundary_type(&signature)
    else {
        panic!("function");
    };
    let Type::Record(input) = &params[0] else {
        panic!("input record")
    };
    let Type::Record(output) = return_type.as_ref() else {
        panic!("output record")
    };
    assert_eq!(
        input[0].1,
        Type::Settable(std::sync::Arc::new(Type::String))
    );
    assert_eq!(
        output[0].1,
        Type::option_of(Type::TsUnion(vec![Type::String, Type::Null]))
    );
}
