use std::fmt;

/// Central registry of all checker error codes.
///
/// Each variant maps to a unique `ENNN` string code used in diagnostics.
/// Grouped by category for readability.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    // ── Type mismatches ──────────────────────────────────────────────
    /// Type mismatch between expected and actual types.
    TypeMismatch,

    // ── Name resolution ──────────────────────────────────────────────
    /// Name is not defined in scope (value or type).
    UndefinedName,
    /// Opaque type constructed outside its defining module.
    OpaqueConstruction,
    /// Non-exhaustive match expression.
    NonExhaustiveMatch,

    // ── Operator / expression errors ─────────────────────────────────
    /// `?` used on non-Result/Option, or outside a function returning Result/Option.
    InvalidTryOperator,
    /// Result value not handled or retained.
    UnhandledResult,
    /// Cannot access field on Result - use `match` or `?` first.
    FieldAccessOnResult,
    /// Cannot compare incompatible types.
    InvalidComparison,
    /// Unused import.
    UnusedImport,
    /// Function must return a value of the declared type.
    MissingReturnValue,

    // ── Import / module errors ───────────────────────────────────────
    /// Module file not found during import resolution.
    ModuleNotFound,
    /// npm package not found.
    PackageNotFound,
    /// Named export not found in module.
    ExportNotFound,

    // ── Field / property access ──────────────────────────────────────
    /// Unknown field on a type (record, union, etc.).
    UnknownField,
    /// Name already defined in the current scope.
    DuplicateDefinition,
    /// Ambiguous variant name - defined in multiple unions.
    AmbiguousVariant,
    /// Array index must be `number`.
    InvalidArrayIndex,
    /// Tuple index out of bounds or not a valid literal.
    InvalidTupleIndex,
    /// Cannot use bracket access on a type.
    InvalidBracketAccess,
    /// Cannot access field on this type.
    InvalidFieldAccess,

    // ── Trait / for-block errors ─────────────────────────────────────
    /// Unknown trait name.
    UnknownTrait,
    /// Missing required trait method in a for-block.
    MissingTraitMethod,
    /// Trait method implementation has wrong parameter types or return type.
    TraitMethodSignatureMismatch,
    /// Unsafe narrowing from `unknown` - use runtime validation.
    UnsafeNarrowing,
    /// Access on `unknown` type.
    AccessOnUnknown,
    /// Access on promise - use `Promise.await` first.
    AccessOnPromise,

    // ── Type registration errors ─────────────────────────────────────
    /// Type name must start with uppercase letter.
    TypeNameCase,
    /// Enum variants cannot use record spread syntax.
    InvalidEnumSpread,
    /// Duplicate field in record type.
    DuplicateField,
    /// Spread field conflicts with existing field.
    SpreadFieldConflict,
    /// Cannot spread union type into record type.
    InvalidSpreadType,
    /// Trait cannot be derived for this type.
    InvalidDerive,
    /// Assert expression must be boolean.
    AssertNotBoolean,
    /// A known input violates a precondition or entry invariant.
    ContractViolation,
    /// A property parameter has no finite generator schema.
    UnsupportedGenerator,

    // ── Control flow ────────────────────────────────────────────────
    /// String pattern on non-string type in match.
    StringPatternOnNonString,
    /// Tuple pattern arity mismatch in match.
    TuplePatternArity,
    /// Variant pattern field count mismatch in match.
    VariantPatternArity,
    /// Literal pattern type mismatch (e.g. `true` on a string).
    LiteralPatternMismatch,

    // ── Call-site errors ───────────────────────────────────────────────
    /// Callee has unknown type - arguments are not type-checked (error).
    UncheckedArguments,

    // ── Warnings ─────────────────────────────────────────────────────
    /// `todo` placeholder will panic at runtime.
    TodoPlaceholder,
    /// Foreign callee has unknown type - arguments are not type-checked (warning).
    UncheckedForeignArguments,
    /// Binding pattern on a finite type (boolean, union) - likely a typo.
    SuspiciousBinding,
    /// Binding resolved to `unknown` type.
    UnknownBinding,
    /// `try` used on a Tangi function (which never throws).
    TryOnTangiFunction,
    /// Function uses `await` but return type is not `Promise<T>`.
    MissingPromiseReturn,
    /// Wrong number of type arguments for a generic type.
    TypeArgumentArity,
    /// Type name used where a value is expected.
    TypeUsedAsValue,
    /// Value of this type cannot be called as a function.
    NotCallable,
    /// Trait name used in a type position.
    TraitUsedAsType,
    /// An impl method value or non-struct extension requires pipe syntax.
    DotCallOnForBlockMethod,
    /// Trait imported without the `for` prefix — must be `import { for Trait }`.
    TraitImportWithoutFor,
    /// Inline record type in function signature — declare a named type first.
    InlineRecordTypeInSignature,
    /// `export default <name>` references a name that isn't declared at the
    /// top of this module, or the module declares more than one default export.
    InvalidDefaultExport,
    /// `impl Trait for Type` where both Trait and Type are foreign — at
    /// least one must be declared locally (orphan rule).
    OrphanImpl,
    /// Duplicate `impl Trait for Type` — same trait implemented on the
    /// same type by two different modules in scope.
    DuplicateImpl,
    /// `impl Trait for <structural type>` — tuples, inline records,
    /// function types, intersections can't anchor an impl. Wrap in a
    /// named `type` first.
    StructuralImpl,
    /// `parse<T>` where `T` is a type parameter. The emitted validation
    /// runs inside the generic function and cannot know what `T` is, so
    /// it would return `Ok` for every value while the checker and
    /// TypeScript both call that value a `T`.
    UnvalidatableParseType,
    /// Codegen reached an expression the checker had already rejected,
    /// so there is no TypeScript it can stand for.
    UnemittableExpression,
    InvalidAssignment,
    UnnecessaryMutability,
    SparseArrayWrite,
    /// A promise in statement position is neither awaited nor retained.
    DiscardedPromise,
    /// Sensitive data is passed to a statically recognized logging sink.
    SensitiveLogging,
    UnsafeFinallyExit,
    ThrowBypassesResult,
    KnownUnhandledException,
    AsyncVoidCallback,
}

// The forward mapping stays exhaustive; adding a variant requires an explanation.
macro_rules! diagnostics {
    ($($kind:ident => $code:literal, $help:literal;)*) => {
        impl ErrorCode {
            pub fn code(&self) -> &'static str {
                match self { $(Self::$kind => $code,)* }
            }

            pub fn explain(code: &str) -> Option<&'static str> {
                match code {
                    $($code => Some($help),)*
                    "W001" => Some("Remove the unused binding or use it. Preserve any side effects of its initializer."),
                    "W012" => Some("Declare the public function's return type. Complete contextual contracts and inferred overloads are exempt. Automatic edits require a nameable type and unchanged checked semantics."),
                    _ => None,
                }
            }
        }
    };
}

// E010 was retired when return types became inferable. Never reuse its number.
diagnostics! {
    TypeMismatch => "E001", "Check the annotated boundary first. Convert the value or correct the annotation; avoid casting away a mismatch.";
    UndefinedName => "E002", "Check spelling, scope and imports. Import a named export with the same spelling or use its local alias.";
    OpaqueConstruction => "E003", "Construct the value through a public function in the module that defines the opaque type.";
    NonExhaustiveMatch => "E004", "Handle each missing case. For Option, cover both Some(value) and None, including when a present value is false.";
    InvalidTryOperator => "E005", "Use ? on a Result or Option in a compatible return context. For a promised Result, use value.await?; for a plain value, remove ?. A rejected promise is distinct from Err.";
    UnhandledResult => "E006", "Match Ok and Err locally, propagate with ?, return the result, or retain it in a binding. Use const _ignored = expression only when intentionally ignoring success and failure.";
    FieldAccessOnResult => "E007", "Handle the failure before accessing the success value. Use match when the caller must choose a fallback.";
    InvalidComparison => "E008", "Compare values of compatible types; convert external strings before comparing them to numbers.";
    UnusedImport => "E009", "Remove the unused binding. Preserve a side-effect-only import if initialization matters.";
    MissingReturnValue => "E011", "Return a value of the declared type on every path. Check the final expression and each match arm.";
    ModuleNotFound => "E012", "Check the relative path and filename case against the importing file, not your shell’s working directory.";
    PackageNotFound => "E013", "Check package.json in the importing package and restore its locked dependencies. Verify the package exports the requested subpath and declarations.";
    UnknownField => "E015", "Check the declared field name. Narrow a union before reading a variant-specific field.";
    DuplicateDefinition => "E016", "Rename one binding or give the import a local alias.";
    AmbiguousVariant => "E017", "Qualify the constructor or provide the expected union type so only one variant matches.";
    InvalidArrayIndex => "E018", "Use a numeric index. For keyed data use a record or map.";
    InvalidTupleIndex => "E019", "Use a literal index within the declared tuple length.";
    InvalidBracketAccess => "E020", "Narrow the receiver to an indexable value before using brackets.";
    InvalidFieldAccess => "E021", "Check the receiver type. Handle absence or failure before accessing a field.";
    UnknownTrait => "E022", "Check the trait spelling and import it with the for prefix.";
    MissingTraitMethod => "E023", "Implement every required method with the declared parameter and return types.";
    TraitMethodSignatureMismatch => "E048", "Match the declared trait parameters, receiver and return type exactly.";
    UnsafeNarrowing => "E024", "Check the value at runtime before assigning it a narrower type. A type annotation alone is not validation.";
    AccessOnUnknown => "E025", "Validate the shape before reading fields from unknown input.";
    AccessOnPromise => "E026", "Wait for the promise with .await before reading the resolved value.";
    TypeNameCase => "E028", "Start type names with an uppercase letter and rename their references.";
    InvalidEnumSpread => "E029", "List the variants explicitly rather than spreading them into an enum.";
    DuplicateField => "E030", "Keep one declaration for each field.";
    SpreadFieldConflict => "E031", "Resolve the conflicting field types before combining the records.";
    InvalidSpreadType => "E032", "Match the union first and spread a concrete record inside the appropriate branch.";
    InvalidDerive => "E033", "Check that the type and all its fields support the requested derivation.";
    AssertNotBoolean => "E034", "Pass a boolean condition. Compare the value explicitly rather than relying on truthiness.";
    ContractViolation => "E061", "Check the callee's requires and invariant clauses. Validate dynamic arguments before making the call.";
    UnsupportedGenerator => "E062", "Use a concrete, non-recursive data type with a generator for each field or payload.";
    StringPatternOnNonString => "E037", "Use a pattern matching the subject type, or parse the subject before matching.";
    TuplePatternArity => "E038", "Match exactly the number of tuple elements; use _ for elements you ignore.";
    VariantPatternArity => "E039", "Check the variant declaration and supply a pattern for each payload field.";
    LiteralPatternMismatch => "E040", "Match a literal of the same type as the subject.";
    TodoPlaceholder => "W002", "Replace the placeholder with a real value or an explicit failure before running the program.";
    UncheckedForeignArguments => "W004", "Provide the foreign function’s declaration so its arguments can be checked.";
    UncheckedArguments => "E051", "Provide a callable type at the import or parameter boundary before calling this value.";
    SuspiciousBinding => "W005", "Check spelling and case: a bare binding accepts every remaining value instead of testing a variant.";
    UnknownBinding => "W006", "Validate the unknown value at the boundary before using it as a specific type.";
    TryOnTangiFunction => "W007", "Call the Tangi function directly and handle its declared return value.";
    MissingPromiseReturn => "E041", "Use a Promise return type when the function awaits a value.";
    ExportNotFound => "E044", "Check the module’s named and default exports. Re-export a symbol explicitly from a barrel if needed.";
    TypeArgumentArity => "E045", "Supply the number of type arguments in the declaration, in declaration order.";
    TypeUsedAsValue => "E046", "Construct a value of the type instead of referring to the type name as a value.";
    NotCallable => "E047", "Inspect the callee. Select a callable member or use the value directly.";
    TraitUsedAsType => "E049", "Use a concrete type and express the trait as a constraint.";
    DotCallOnForBlockMethod => "E050", "Pipe the receiver into the method rather than accessing it as a field.";
    TraitImportWithoutFor => "E053", "Use import { for Trait } to bring the implementation methods into scope.";
    InlineRecordTypeInSignature => "E202", "Give the record a name and use that name in the signature.";
    InvalidDefaultExport => "E054", "Declare the exported value at module scope and choose exactly one default export.";
    OrphanImpl => "E055", "Define the implementation in the module that owns the trait or type.";
    DuplicateImpl => "E056", "Keep one implementation for this trait and type in scope.";
    StructuralImpl => "E057", "Declare a named type before attaching an implementation.";
    UnvalidatableParseType => "E058", "Parse into a concrete type at the boundary or pass a validator into the generic function.";
    UnemittableExpression => "E059", "Fix the earlier source diagnostic before retrying emission.";
    InvalidAssignment => "E060", "Assign only to mutable bindings; create a new binding for a derived value.";
    UnnecessaryMutability => "W008", "Use an immutable binding when the value is never reassigned.";
    SparseArrayWrite => "W020", "Write within the known length, append at length, or use push to keep arrays dense.";
    DiscardedPromise => "W009", "Await or return the promise, use Promise.detach with a rejection handler, or deliberately suppress rejection with Promise.ignore.";
    SensitiveLogging => "W010", "Use Debug.inspect for redacted presentation or explicitly project public fields.";
    UnsafeFinallyExit => "E063", "Cleanup must not explicitly throw or propagate with ?. Such an exit replaces a pending return or exception. Move the fallible operation outside finally.";
    ThrowBypassesResult => "W011", "A native throw does not become Err. Catch it explicitly or return Err to use the declared Result error channel.";
    KnownUnhandledException => "W013", "Catch identifiable failures, explicitly convert them to Result, or expose them at an exported boundary. Foreign failure inference is intentionally incomplete.";
    AsyncVoidCallback => "W014", "This callback's caller discards its returned promise. Use a promise-aware API, or a synchronous callback that explicitly transfers ownership with Promise.detach or Promise.ignore.";
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}
