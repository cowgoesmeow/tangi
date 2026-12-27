use crate::interop::{FunctionParam, ObjectField, TsType, wrap_boundary_type};
use crate::checker::Type;

#[test]
fn optional_nullable_parameters_use_settable_without_changing_required_nullable() {
    let nullable = TsType::Union(vec![TsType::Primitive("boolean".into()), TsType::Null, TsType::Undefined]);
    let signature = TsType::Function {
        params: vec![
            FunctionParam { optional: false, ty: nullable.clone() },
            FunctionParam { optional: true, ty: nullable.clone() },
            FunctionParam { optional: true, ty: TsType::Primitive("number".into()) },
        ],
        return_type: Box::new(TsType::Primitive("void".into())),
    };
    let Type::Function { params, required_params, .. } = wrap_boundary_type(&signature) else { panic!("function") };
    assert_eq!(required_params, 1);
    assert_eq!(params[0], Type::option_of(Type::Bool));
    assert_eq!(params[1], Type::Settable(std::sync::Arc::new(Type::Bool)));
    assert_eq!(params[2], Type::option_of(Type::Number));
    let Type::Record(fields) = wrap_boundary_type(&TsType::Object(vec![ObjectField {
        name: "flag".into(), optional: true, ty: nullable,
    }])) else { panic!("record") };
    assert_eq!(fields[0].1, params[1]);
}
