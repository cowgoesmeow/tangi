use super::{StdlibFn, Type, array_of, option_of, record_of, stdlib_fn, tv};

#[rustfmt::skip]
pub fn register(fns: &mut Vec<StdlibFn>) {
    let t = tv(0);
    let key = Type::String;
    let sparse = record_of(key.clone(), t.clone());
    let change = Type::Record(vec![("before".into(), t.clone()), ("after".into(), t.clone())]);
    let history = record_of(key.clone(), change.clone());
    let clear = Type::Record(vec![("tag".into(), Type::StringLiteral("Clear".into()))]);
    let unchanged = Type::Record(vec![("tag".into(), Type::StringLiteral("Unchanged".into()))]);
    let assign = Type::Record(vec![("tag".into(), Type::StringLiteral("Assign".into())), ("value".into(), t.clone())]);
    let on_none = Type::TsUnion(vec![clear.clone(), unchanged.clone()]);
    let field_mutation = Type::TsUnion(vec![assign.clone(), clear.clone(), unchanged.clone()]);
    for owner in ["Mutation", "Changes"] {
        fns.extend([
            stdlib_fn!(owner, "keys", [sparse.clone()], array_of(key.clone()), "Object.keys($0)"),
            stdlib_fn!(owner, "entries", [sparse.clone()], array_of(Type::Tuple(vec![key.clone(), t.clone()])), "Object.entries($0)"),
            stdlib_fn!(owner, "touches", [sparse.clone(), key.clone()], Type::Bool, "Object.prototype.hasOwnProperty.call($0, $1)"),
            stdlib_fn!(owner, "isEmpty", [sparse.clone()], Type::Bool, "Object.keys($0).length === 0"),
            stdlib_fn!(owner, "pick", [sparse.clone(), array_of(key.clone())], sparse.clone(), "(<T extends object>(source: T, keys: string[]) => Object.fromEntries(keys.filter(key => Object.prototype.hasOwnProperty.call(source, key)).map(key => [key, source[key as keyof T]])))($0, $1)"),
        ]);
    }
    fns.extend([
        stdlib_fn!("Mutation", "merge", [sparse.clone(), sparse.clone()], sparse.clone(), "Object.assign(Object.create(null), $0, $1)"),
        stdlib_fn!("Changes", "forward", [history.clone()], sparse.clone(), "Object.fromEntries(Object.entries($0).map(([k, v]) => [k, (v as typeof v & { [key: symbol]: ((value: typeof v.after) => unknown) | undefined })[Symbol.for('tangi.mutation.replay')]?.(v.after) ?? v.after]))"),
        stdlib_fn!("Changes", "reverse", [history.clone()], sparse.clone(), "Object.fromEntries(Object.entries($0).map(([k, v]) => [k, (v as typeof v & { [key: symbol]: ((value: typeof v.before) => unknown) | undefined })[Symbol.for('tangi.mutation.replay')]?.(v.before) ?? v.before]))"),
        stdlib_fn!("Changes", "compose", [history.clone(), history.clone()], history, include_str!("mutation_compose.ts.inc")),
        stdlib_fn!("Change", "forward", [change.clone()], t.clone(), "($0).after"),
        stdlib_fn!("Change", "reverse", [change], t.clone(), "($0).before"),
        stdlib_fn!("FieldMutation", "assign", [t.clone()], assign, "({ tag: 'Assign' as const, value: $0 })"),
        stdlib_fn!("FieldMutation", "clear", [], clear, "({ tag: 'Clear' as const })"),
        stdlib_fn!("FieldMutation", "unchanged", [], unchanged, "({ tag: 'Unchanged' as const })"),
        stdlib_fn!("FieldMutation", "fromOption", [option_of(t.clone()), on_none], field_mutation, "(($0) === undefined ? $1 : { tag: 'Assign' as const, value: $0 })"),
    ]);
}
