//! The `Type` data structure and its inherent inspection/constructor
//! methods. Ancillary concerns that used to live here (the scope
//! stack, display formatting, prelude constructors) were split into
//! `environment.rs`, `printer.rs`, and `prelude.rs` as part of #1107.

use std::sync::Arc;

use super::printer::{TypeDisplay, TypeDisplayStyle};
use super::type_var::{self, TypeVarRef};

/// Shared arity and representation for both type-expression resolvers.
pub(crate) enum BuiltinGeneric {
    Array,
    Map,
    Record,
    Set,
    ReadonlyArray,
    ReadonlyMap,
    ReadonlySet,
    Promise,
    Awaited,
    Option,
    Settable,
    Result,
}

impl BuiltinGeneric {
    pub(crate) fn named(name: &str) -> Option<Self> {
        use crate::type_layout;
        Some(match name {
            type_layout::TYPE_ARRAY => Self::Array,
            type_layout::TYPE_MAP => Self::Map,
            type_layout::MOD_RECORD => Self::Record,
            type_layout::TYPE_SET => Self::Set,
            "ReadonlyArray" => Self::ReadonlyArray,
            "ReadonlyMap" => Self::ReadonlyMap,
            "ReadonlySet" => Self::ReadonlySet,
            type_layout::TYPE_PROMISE => Self::Promise,
            type_layout::TYPE_AWAITED => Self::Awaited,
            type_layout::TYPE_OPTION => Self::Option,
            type_layout::TYPE_SETTABLE => Self::Settable,
            type_layout::TYPE_RESULT => Self::Result,
            _ => return None,
        })
    }

    pub(crate) fn arity(&self) -> usize {
        match self {
            Self::Map | Self::ReadonlyMap | Self::Record | Self::Result => 2,
            _ => 1,
        }
    }

    pub(crate) fn resolve(&self, mut arg: impl FnMut(usize) -> Type) -> Type {
        match self {
            Self::Array => Type::Array(Arc::new(arg(0))),
            Self::ReadonlyArray => Type::readonly(Type::Array(Arc::new(arg(0)))),
            Self::ReadonlyMap => Type::readonly(Type::Map {
                key: Arc::new(arg(0)),
                value: Arc::new(arg(1)),
            }),
            Self::ReadonlySet => Type::readonly(Type::Set {
                element: Arc::new(arg(0)),
            }),
            Self::Map => Type::Map {
                key: Arc::new(arg(0)),
                value: Arc::new(arg(1)),
            },
            Self::Record => Type::RecordMap {
                key: Arc::new(arg(0)),
                value: Arc::new(arg(1)),
            },
            Self::Set => Type::Set {
                element: Arc::new(arg(0)),
            },
            Self::Promise => Type::Promise(Arc::new(arg(0))),
            Self::Awaited => arg(0).awaited_type(),
            Self::Option => Type::option_of(arg(0)),
            Self::Settable => Type::Settable(Arc::new(arg(0))),
            Self::Result => Type::result_of(arg(0), arg(1)),
        }
    }
}

// ── Types ────────────────────────────────────────────────────────

/// Internal type representation used by the checker.
///
/// Sub-types are stored behind `Arc<Type>` for cheap cloning — type trees
/// are cloned frequently during inference. Arc refcount bumps replace the
/// deep copies that `Box<Type>` required.
#[derive(Debug, Clone)]
pub enum Type {
    /// Primitive types: number, string, boolean
    Number,
    String,
    Bool,
    /// The undefined type (used for None)
    Undefined,
    /// JavaScript null, distinct from undefined and Option absence.
    Null,
    /// A named/user-defined type (locally defined in Tangi)
    Named(String),
    /// A nominal generic application. Keeping arguments on references makes
    /// recursive ADT edges finite without erasing their specialization.
    Applied {
        name: String,
        args: Arc<[Type]>,
    },
    /// A foreign type from npm imports — structure unknown to Tangi,
    /// but TypeScript validated it at the source.
    Foreign {
        name: String,
        // Keep inference evidence even when the display name omits placeholders.
        args: Arc<[Type]>,
    },
    /// Promise<T> — async return type, unwrapped by `Promise.await`
    Promise(Arc<Type>),
    /// Opaque type: only the defining module can construct/destructure
    Opaque {
        name: String,
        base: Arc<Type>,
    },
    // Result<T, E> is now represented as Type::Union { name: "Result", variants: [("Ok", [T]), ("Err", [E])] }
    // Use Type::result_of(ok, err) to construct, ty.is_result() / ty.result_ok() / ty.result_err() to inspect.
    // Option<T> is now represented as Type::Union { name: "Option", variants: [("Some", [T]), ("None", [])] }
    // Use Type::option_of(inner) to construct, ty.is_option() / ty.option_inner() to inspect.
    /// Settable<T> = Set(T) | Clear | Unchanged
    Settable(Arc<Type>),
    /// Function type. `required_params` is how many leading params the caller
    /// must provide; trailing params beyond that index have defaults and can be omitted.
    Function {
        params: Vec<Type>,
        required_params: usize,
        return_type: Arc<Type>,
    },
    /// Array type
    Array(Arc<Type>),
    /// Map type: Map<K, V> (JS Map at runtime)
    Map {
        key: Arc<Type>,
        value: Arc<Type>,
    },
    /// TS Record<K, V> — plain object at runtime, supports Map operations
    /// via bracket access codegen instead of JS Map API
    RecordMap {
        key: Arc<Type>,
        value: Arc<Type>,
    },
    /// Set type: Set<T>
    Set {
        element: Arc<Type>,
    },
    /// Tuple type
    Tuple(Vec<Type>),
    /// Record/struct type
    Record(Vec<(String, Type)>),
    /// Union (tagged discriminated union)
    Union {
        name: String,
        variants: Vec<(String, Vec<Type>)>,
    },
    /// Untagged union: `Date | number | string` or `"GET" | "POST"`
    /// Compatible if the value matches any member type.
    TsUnion(Vec<Type>),
    /// String literal type: `"GET"`, `"POST"`, etc.
    StringLiteral(String),
    /// Exact primitive values retained by immutable bindings and literal unions.
    NumberLiteral(String),
    BoolLiteral(bool),
    /// Type variable for Hindley-Milner inference. Unbound vars get Linked to
    /// concrete types by `unify`; Generic vars are polymorphic markers that
    /// `instantiate` replaces with fresh Unbound vars at each call site.
    Var(TypeVarRef),
    /// The unknown/any escape hatch — used for genuinely unknown external types
    /// (e.g. npm imports without type probes). Compatible with everything as expected,
    /// but not as actual (same as TypeScript's `unknown`).
    Unknown,
    /// Error sentinel — type resolution failed and an error was already emitted.
    /// Compatible with all types in both directions to suppress cascading errors.
    /// Should never reach codegen; if it does, that indicates a checker bug.
    Error,
    /// Unit type () — replaces void, a real value usable in generics
    Unit,
    /// The never type — used for `todo` and `unreachable`, compatible with any type
    Never,
}

impl Type {
    /// Public callable intersections retain complete signatures, not unions
    /// of independent parameter slots or an implementation signature.
    pub(crate) fn overloaded(signatures: Vec<Type>) -> Self {
        Self::Applied {
            name: "__Overload".into(),
            args: signatures.into(),
        }
    }

    pub(crate) fn overload_signatures(&self) -> Option<&[Type]> {
        match self {
            Self::Applied { name, args } if name == "__Overload" => Some(args),
            _ => None,
        }
    }

    /// Internal parameter-tuple splice. It is not a user-visible nominal type.
    pub(crate) fn rest(tuple: Type) -> Self {
        Self::Applied {
            name: "__Rest".into(),
            args: vec![tuple].into(),
        }
    }

    pub(crate) fn rest_tuple(&self) -> Option<&Type> {
        match self {
            Self::Applied { name, args } if name == "__Rest" => args.first(),
            _ => None,
        }
    }
    pub(crate) fn optional_tuple_slot(value: Type) -> Self {
        Self::Applied {
            name: "__OptionalSlot".into(),
            args: vec![value].into(),
        }
    }

    pub(crate) fn tuple_slot_payload(&self) -> Option<&Type> {
        match self {
            Self::Applied { name, args } if name == "__OptionalSlot" => args.first(),
            _ => None,
        }
    }

    pub(crate) fn function_required(params: &[Type], required: usize) -> usize {
        if let Some(tuple) = params.last().and_then(Self::rest_tuple)
            && let Self::Tuple(elements) = tuple.resolved()
        {
            return params.len() - 1
                + elements
                    .iter()
                    .take_while(|element| element.tuple_slot_payload().is_none())
                    .count();
        }
        required
    }

    /// Construct a fresh unbound type variable with the given id.
    pub fn unbound(id: u64) -> Type {
        Type::Var(type_var::unbound(id))
    }

    /// Construct a foreign type from a JavaScript or TypeScript import.
    pub fn foreign(name: impl Into<String>) -> Type {
        Type::Foreign {
            name: name.into(),
            args: Arc::default(),
        }
    }

    pub(crate) fn foreign_application(name: String, args: Vec<Type>) -> Type {
        Type::Foreign {
            name,
            args: args.into(),
        }
    }

    pub(crate) fn iterable_element(&self, is_async: bool) -> Option<Type> {
        let item = match self.without_readonly() {
            Type::Array(element) | Type::Set { element } => (**element).clone(),
            Type::Tuple(elements) => Type::TsUnion(elements.clone()),
            Type::Map { key, value } => Type::Tuple(vec![(**key).clone(), (**value).clone()]),
            Type::String | Type::StringLiteral(_) => Type::String,
            Type::Foreign { name, args } | Type::Applied { name, args }
                if matches!(
                    name.as_str(),
                    "Iterable"
                        | "IterableIterator"
                        | "ArrayIterator"
                        | "MapIterator"
                        | "SetIterator"
                        | "Generator"
                ) || (is_async
                    && matches!(
                        name.as_str(),
                        "AsyncIterable" | "AsyncIterableIterator" | "AsyncGenerator"
                    )) =>
            {
                args.first().cloned().unwrap_or(Type::Unknown)
            }
            Type::Error => Type::Error,
            _ => return None,
        };
        Some(if is_async { item.awaited_type() } else { item })
    }

    /// JavaScript members available without an import-name probe.
    pub fn native_member_type(&self, field: &str) -> Option<Type> {
        if field == "map" {
            let element = match self.without_readonly() {
                Type::Array(element) => (**element).clone(),
                Type::Tuple(elements) => super::overload::overload_union(elements.clone()),
                _ => return None,
            };
            let output = Type::generic(u64::MAX - 5);
            return Some(Type::Function {
                params: vec![
                    Type::Function {
                        params: vec![element, Type::Number, self.clone()],
                        required_params: 3,
                        return_type: Arc::new(output.clone()),
                    },
                    Type::Unknown,
                ],
                required_params: 1,
                return_type: Arc::new(Type::Array(Arc::new(output))),
            });
        }
        if let Some(inner) = self.readonly_inner() {
            if matches!(
                field,
                "push"
                    | "pop"
                    | "shift"
                    | "unshift"
                    | "splice"
                    | "sort"
                    | "reverse"
                    | "fill"
                    | "copyWithin"
                    | "set"
                    | "add"
                    | "delete"
                    | "clear"
                    | "getOrInsert"
                    | "getOrInsertComputed"
            ) {
                return None;
            }
            return inner.native_member_type(field);
        }
        if let Type::Promise(inner) = self {
            let value = Type::generic(u64::MAX - 1);
            let callback = |params: Vec<Type>, result: Type| Type::Function {
                required_params: params.len(),
                params,
                return_type: Arc::new(result),
            };
            let (params, result, required_params) = match field {
                "then" => (
                    vec![callback(vec![(**inner).clone()], value.clone())],
                    Type::Promise(Arc::new(value)),
                    1,
                ),
                "catch" => (
                    vec![callback(vec![Type::Unknown], value.clone())],
                    Type::Promise(Arc::new(Type::TsUnion(vec![(**inner).clone(), value]))),
                    1,
                ),
                "finally" => (vec![callback(vec![], Type::Unknown)], self.clone(), 1),
                _ => return None,
            };
            return Some(Type::Function {
                params,
                return_type: Arc::new(result),
                required_params,
            });
        }
        if let Type::Function {
            params,
            return_type,
            required_params,
        } = self
        {
            let (params, result, required) = match field {
                "call" => {
                    let mut inputs = Vec::with_capacity(params.len() + 1);
                    inputs.push(Type::Unknown);
                    inputs.extend(params.iter().cloned());
                    (inputs, (**return_type).clone(), required_params + 1)
                }
                "apply" => {
                    let tuples: Vec<_> = (*required_params..=params.len())
                        .map(|count| Type::Tuple(params[..count].to_vec()))
                        .collect();
                    let arguments = if tuples.len() == 1 {
                        tuples.into_iter().next().unwrap()
                    } else {
                        Type::TsUnion(tuples)
                    };
                    (
                        vec![Type::Unknown, arguments],
                        (**return_type).clone(),
                        if *required_params == 0 { 1 } else { 2 },
                    )
                }
                "bind" => {
                    let mut inputs = Vec::with_capacity(params.len() + 1);
                    inputs.push(Type::Unknown);
                    inputs.extend(params.iter().cloned());
                    (inputs, self.clone(), 1)
                }
                _ => return None,
            };
            return Some(Type::Function {
                params,
                return_type: Arc::new(result),
                required_params: required,
            });
        }
        if field == "slice" {
            let result = match self {
                Type::Array(_) => self.clone(),
                Type::Tuple(elements) => Type::Array(Arc::new(match elements.as_slice() {
                    [] => Type::Never,
                    [element] => element.clone(),
                    _ => Type::TsUnion(elements.clone()),
                })),
                Type::String | Type::StringLiteral(_) => Type::String,
                _ => return None,
            };
            let bound = Type::TsUnion(vec![Type::Number, Type::Undefined]);
            return Some(Type::Function {
                params: vec![bound.clone(), bound],
                required_params: 0,
                return_type: Arc::new(result),
            });
        }
        if let Type::Array(element) = self {
            let (params, result) = match field {
                "push" | "unshift" => (vec![(**element).clone()], Type::Number),
                "pop" | "shift" => (vec![], Type::option_of((**element).clone())),
                "reverse" => (vec![], self.clone()),
                "splice" => (
                    vec![Type::Number, Type::Number, (**element).clone()],
                    self.clone(),
                ),
                "fill" => (
                    vec![(**element).clone(), Type::Number, Type::Number],
                    self.clone(),
                ),
                "copyWithin" => (vec![Type::Number, Type::Number, Type::Number], self.clone()),
                "sort" => (
                    vec![Type::Function {
                        params: vec![(**element).clone(), (**element).clone()],
                        required_params: 2,
                        return_type: Arc::new(Type::Number),
                    }],
                    self.clone(),
                ),
                _ => return (field == "length").then_some(Type::Number),
            };
            return Some(Type::Function {
                required_params: match field {
                    "sort" | "push" | "unshift" => 0,
                    "splice" | "fill" => 1,
                    "copyWithin" => 2,
                    _ => params.len(),
                },
                params,
                return_type: Arc::new(result),
            });
        }
        if let Type::Set { element } = self {
            let (params, result) = match field {
                "size" => return Some(Type::Number),
                "has" | "delete" => (vec![(**element).clone()], Type::Bool),
                "add" => (vec![(**element).clone()], self.clone()),
                "clear" => (vec![], Type::Unit),
                "values" | "keys" => (
                    vec![],
                    Type::foreign_application("SetIterator".into(), vec![(**element).clone()]),
                ),
                "entries" => (
                    vec![],
                    Type::foreign_application(
                        "SetIterator".into(),
                        vec![Type::Tuple(vec![(**element).clone(), (**element).clone()])],
                    ),
                ),
                _ => return None,
            };
            return Some(Type::Function {
                required_params: params.len(),
                params,
                return_type: Arc::new(result),
            });
        }
        if field == "length"
            && matches!(
                self,
                Type::String | Type::StringLiteral(_) | Type::Array(_) | Type::Tuple(_)
            )
        {
            return Some(Type::Number);
        }
        if matches!(self.resolved(), Type::Number) && field == "toString" {
            return Some(Type::Function {
                params: vec![Type::Number],
                required_params: 0,
                return_type: Arc::new(Type::String),
            });
        }
        self.native_map_member_type(field)
    }

    fn native_map_member_type(&self, field: &str) -> Option<Type> {
        let Type::Map { key, value } = self else {
            return None;
        };
        let (params, return_type) = match field {
            "size" => return Some(Type::Number),
            "get" => (vec![(**key).clone()], Type::option_of((**value).clone())),
            "has" | "delete" => (vec![(**key).clone()], Type::Bool),
            "set" => (vec![(**key).clone(), (**value).clone()], self.clone()),
            "getOrInsert" => (vec![(**key).clone(), (**value).clone()], (**value).clone()),
            "getOrInsertComputed" => (
                vec![
                    (**key).clone(),
                    Type::Function {
                        params: vec![(**key).clone()],
                        required_params: 1,
                        return_type: Arc::new((**value).clone()),
                    },
                ],
                (**value).clone(),
            ),
            "clear" => (vec![], Type::Unit),
            "keys" | "values" | "entries" => {
                let item = match field {
                    "keys" => (**key).clone(),
                    "values" => (**value).clone(),
                    _ => Type::Tuple(vec![(**key).clone(), (**value).clone()]),
                };
                (
                    vec![],
                    Type::foreign_application("MapIterator".into(), vec![item]),
                )
            }
            "forEach" => (
                vec![
                    Type::Function {
                        params: vec![(**value).clone(), (**key).clone(), self.clone()],
                        return_type: Arc::new(Type::Unit),
                        required_params: 3,
                    },
                    Type::Unknown,
                ],
                Type::Unit,
            ),
            _ => return None,
        };
        Some(Type::Function {
            required_params: if field == "forEach" { 1 } else { params.len() },
            params,
            return_type: Arc::new(return_type),
        })
    }

    /// True if this resolves to any foreign type.
    pub fn is_foreign(&self) -> bool {
        matches!(self.resolved(), Type::Foreign { .. })
    }

    /// The foreign type's name if this resolves to a `Type::Foreign`.
    pub fn foreign_name(&self) -> Option<String> {
        match self.resolved() {
            Type::Foreign { name, .. } => Some(name),
            _ => None,
        }
    }

    /// Construct a polymorphic (generalized) type variable with the given id.
    pub fn generic(id: u64) -> Type {
        Type::Var(type_var::generic(id))
    }

    /// Follow any `Link` chain on this type, returning the underlying type.
    /// Returns the original type when no links exist.
    pub fn resolved(&self) -> Type {
        type_var::resolve(self)
    }

    /// Recursively resolve all `Type::Var` `Link` chains in the tree — use
    /// when passing a type across a boundary (pattern binding, error message,
    /// stored type map) so downstream consumers don't walk past unresolved
    /// links.
    pub fn deep_resolved(&self) -> Type {
        type_var::deep_resolve(self)
    }

    /// Keep adoption deferred when the returned value is still polymorphic.
    pub(crate) fn awaited_type(&self) -> Type {
        let payload = self.resolved();
        match payload {
            Type::Promise(inner) => inner.awaited_type(),
            Type::Applied { ref name, ref args }
                if matches!(BuiltinGeneric::named(name), Some(BuiltinGeneric::Awaited)) =>
            {
                args[0].awaited_type()
            }
            Type::Var(_) => Type::Applied {
                name: crate::type_layout::TYPE_AWAITED.into(),
                args: vec![payload].into(),
            },
            Type::TsUnion(items) => Type::TsUnion(items.iter().map(Type::awaited_type).collect()),
            _ => payload,
        }
    }

    /// JavaScript async functions recursively adopt returned promises.
    pub(crate) fn async_return_type(&self) -> Type {
        Type::Promise(Arc::new(self.awaited_type()))
    }

    /// Is this an unbound type variable after resolving links?
    pub fn is_unbound(&self) -> bool {
        type_var::is_unbound(&self.resolved())
    }

    /// Is this a generic (polymorphic) type variable after resolving links?
    pub fn is_generic_var(&self) -> bool {
        type_var::is_generic(&self.resolved())
    }

    /// The id of the underlying unbound or generic variable, if this is one.
    pub fn var_id(&self) -> Option<u64> {
        type_var::var_id(&self.resolved())
    }

    /// Construct an Option<T> as a Union type.
    pub fn option_of(inner: Type) -> Type {
        Type::Union {
            name: crate::type_layout::TYPE_OPTION.to_string(),
            variants: vec![
                (crate::type_layout::VARIANT_SOME.to_string(), vec![inner]),
                (crate::type_layout::VARIANT_NONE.to_string(), vec![]),
            ],
        }
    }

    /// Construct a Result<T, E> as a Union type.
    pub fn result_of(ok: Type, err: Type) -> Type {
        Type::Union {
            name: crate::type_layout::TYPE_RESULT.to_string(),
            variants: vec![
                (crate::type_layout::VARIANT_OK.to_string(), vec![ok]),
                (crate::type_layout::VARIANT_ERR.to_string(), vec![err]),
            ],
        }
    }

    pub(crate) fn is_result(&self) -> bool {
        matches!(
            self,
            Type::Union { name, .. } if name == crate::type_layout::TYPE_RESULT
        )
    }

    /// Extract T from Result<T, E> (the Union representation). Returns None if not a Result.
    pub fn result_ok(&self) -> Option<&Type> {
        if let Type::Union { name, variants } = self
            && name == crate::type_layout::TYPE_RESULT
        {
            variants
                .iter()
                .find(|(n, _)| n == crate::type_layout::VARIANT_OK)
                .and_then(|(_, fields)| fields.first())
        } else {
            None
        }
    }

    /// Extract E from Result<T, E> (the Union representation). Returns None if not a Result.
    pub fn result_err(&self) -> Option<&Type> {
        if let Type::Union { name, variants } = self
            && name == crate::type_layout::TYPE_RESULT
        {
            variants
                .iter()
                .find(|(n, _)| n == crate::type_layout::VARIANT_ERR)
                .and_then(|(_, fields)| fields.first())
        } else {
            None
        }
    }

    pub(crate) fn is_option(&self) -> bool {
        if let Some(inner) = self.readonly_field_inner() {
            return inner.is_option();
        }
        matches!(
            self,
            Type::Union { name, .. } if name == crate::type_layout::TYPE_OPTION
        )
    }

    pub(crate) fn is_settable(&self) -> bool {
        if let Some(inner) = self.readonly_field_inner() {
            return inner.is_settable();
        }
        matches!(self, Type::Settable(_))
    }

    /// Extract T from Option<T> (the Union representation). Returns None if not an Option.
    pub fn option_inner(&self) -> Option<&Type> {
        if let Some(inner) = self.readonly_field_inner() {
            return inner.option_inner();
        }
        if let Type::Union { name, variants } = self
            && name == crate::type_layout::TYPE_OPTION
        {
            variants
                .iter()
                .find(|(n, _)| n == crate::type_layout::VARIANT_SOME)
                .and_then(|(_, fields)| fields.first())
        } else {
            None
        }
    }

    /// Unwrap Option<T> → T. If not an Option, return self.
    pub fn unwrap_option(self) -> Type {
        if let Type::Union { name, variants } = self {
            if name == crate::type_layout::TYPE_OPTION {
                return variants
                    .into_iter()
                    .find(|(n, _)| n == crate::type_layout::VARIANT_SOME)
                    .and_then(|(_, mut fields)| fields.pop())
                    .unwrap_or(Type::Unknown);
            }
            Type::Union { name, variants }
        } else {
            self
        }
    }

    /// Returns true if the type is still being resolved (Unknown, Error, or a type
    /// variable). Guards on this pattern prevent emitting cascading diagnostics when
    /// there is not yet enough type information to report a meaningful error.
    pub fn is_undetermined(&self) -> bool {
        let r = self.resolved();
        matches!(r, Type::Unknown | Type::Error | Type::Var(_))
    }

    pub(crate) fn is_numeric(&self) -> bool {
        match self.resolved() {
            Type::Number | Type::NumberLiteral(_) => true,
            Type::TsUnion(parts) => !parts.is_empty() && parts.iter().all(Type::is_numeric),
            _ => false,
        }
    }

    pub(crate) fn is_boolean(&self) -> bool {
        matches!(self.resolved(), Type::Bool | Type::BoolLiteral(_))
    }

    pub(crate) fn is_primitive(&self) -> bool {
        matches!(
            self.resolved(),
            Type::Number
                | Type::String
                | Type::Bool
                | Type::Unit
                | Type::Undefined
                | Type::Null
                | Type::StringLiteral(_)
        )
    }

    /// Check if this is a TsUnion of all StringLiterals (non-allocating).
    pub(crate) fn is_string_literal_union(&self) -> bool {
        if let Some(inner) = self.readonly_field_inner() {
            return inner.is_string_literal_union();
        }
        if let Type::TsUnion(members) = self {
            !members.is_empty() && members.iter().all(|m| matches!(m, Type::StringLiteral(_)))
        } else {
            false
        }
    }

    pub(crate) fn has_string_literal_constraint(&self) -> bool {
        if let Some(inner) = self.readonly_field_inner() {
            return inner.has_string_literal_constraint();
        }
        matches!(self, Type::StringLiteral(_)) || self.is_string_literal_union()
    }

    /// If this is a TsUnion of all StringLiterals, return the string values.
    pub(crate) fn as_string_literal_variants(&self) -> Option<Vec<&str>> {
        if let Type::TsUnion(members) = self {
            let strings: Vec<&str> = members
                .iter()
                .filter_map(|m| {
                    if let Type::StringLiteral(s) = m {
                        Some(s.as_str())
                    } else {
                        None
                    }
                })
                .collect();
            if strings.len() == members.len() && !strings.is_empty() {
                return Some(strings);
            }
        }
        None
    }

    /// Return a display wrapper that formats type variables as readable letters
    /// (T, U, V, ...) instead of internal IDs. Used for stdlib hover/completion display.
    pub fn display_for_stdlib(&self) -> TypeDisplay<'_> {
        TypeDisplay {
            ty: self,
            style: TypeDisplayStyle::Stdlib,
        }
    }
}

impl PartialEq for Type {
    fn eq(&self, other: &Self) -> bool {
        // Resolve both sides through any `Link` chains before comparing.
        let a = self.resolved();
        let b = other.resolved();
        match (&a, &b) {
            (Type::Number, Type::Number)
            | (Type::String, Type::String)
            | (Type::Bool, Type::Bool)
            | (Type::Undefined, Type::Undefined)
            | (Type::Null, Type::Null)
            | (Type::Unknown, Type::Unknown)
            | (Type::Error, Type::Error)
            | (Type::Unit, Type::Unit)
            | (Type::Never, Type::Never) => true,
            (Type::BoolLiteral(a), Type::BoolLiteral(b)) => a == b,
            (Type::NumberLiteral(a), Type::NumberLiteral(b))
            | (Type::Named(a), Type::Named(b))
            | (Type::Foreign { name: a, .. }, Type::Foreign { name: b, .. })
            | (Type::StringLiteral(a), Type::StringLiteral(b)) => a == b,
            (Type::Applied { name: a, args: xs }, Type::Applied { name: b, args: ys }) => {
                a == b && xs == ys
            }
            (Type::Promise(a), Type::Promise(b))
            | (Type::Settable(a), Type::Settable(b))
            | (Type::Array(a), Type::Array(b))
            | (Type::Set { element: a }, Type::Set { element: b }) => **a == **b,
            (Type::Opaque { name: na, base: ba }, Type::Opaque { name: nb, base: bb }) => {
                na == nb && **ba == **bb
            }
            (
                Type::Function {
                    params: pa,
                    required_params: ra,
                    return_type: rta,
                },
                Type::Function {
                    params: pb,
                    required_params: rb,
                    return_type: rtb,
                },
            ) => pa == pb && ra == rb && **rta == **rtb,
            (Type::Map { key: ka, value: va }, Type::Map { key: kb, value: vb })
            | (Type::RecordMap { key: ka, value: va }, Type::RecordMap { key: kb, value: vb }) => {
                **ka == **kb && **va == **vb
            }
            (Type::Tuple(a), Type::Tuple(b)) | (Type::TsUnion(a), Type::TsUnion(b)) => a == b,
            (Type::Record(a), Type::Record(b)) => a == b,
            (
                Type::Union {
                    name: na,
                    variants: va,
                },
                Type::Union {
                    name: nb,
                    variants: vb,
                },
            ) => na == nb && va == vb,
            // Type variables compare by identity: same Arc means same variable.
            (Type::Var(a), Type::Var(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}
