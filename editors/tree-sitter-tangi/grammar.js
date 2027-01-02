/// <reference types="tree-sitter-cli/dsl" />

module.exports = grammar({
  name: "tangi",

  extras: ($) => [/\s/, $.comment],

  word: ($) => $.identifier,

  conflicts: ($) => [
    [$.primary_expression, $.binding_pattern, $.lambda_parameter],
    [$.match_arm, $.call_expression],
    [$.array_literal, $.array_pattern],
    [$.match_arm, $.index_expression],
    [$.primary_expression, $.generic_function],
    [$._property_name, $.generic_function],
    [$.record_pattern_field, $.brace_construct_field],
    [$.object_pattern, $.brace_construct_field],
    [$.object_pattern, $.primary_expression],
    [$.object_pattern, $.record_pattern_field, $.brace_construct_field],
    [$.object_pattern, $.primary_expression, $.binding_pattern],
    [$.underscore, $.wildcard_pattern],
    [$.variant_field_pattern, $.brace_construct_field],
    [$._field_name, $.primary_expression],
    [$.keyword_property, $.todo],
    [$.keyword_property, $.unreachable],
    [$.pipe_match_expression, $.block],
    [$.primary_expression, $.variant_pattern, $.construct_expression],
    [$.primary_expression, $.variant_pattern, $.construct_expression, $.variant_expression],
    [$.primary_expression, $.variant_pattern, $.brace_construct_expression],
    [$.primary_expression, $.variant_pattern],
    [$.variant_pattern, $.variant_expression],
    [$.primary_expression, $.literal_pattern],
    [$.primary_expression, $.binding_pattern],
    [$.self, $.keyword_property],
    [$.null, $.keyword_property],
    [$.keyword_property, $.return_statement],
    [$.keyword_property, $.break_statement],
    [$.keyword_property, $.continue_statement],
    [$.keyword_property, $.primary_expression],
    [$.function_type_param, $.tuple_type],
    [$.function_type_param, $.grouped_type],
    [$.expression_statement, $.binary_expression],
    [$.match_arm, $.is_expression],
    [$.expression_statement, $.call_expression],
    [$.expression_statement, $.tagged_template_expression],
    [$.expression_statement, $.member_expression],
    [$.expression_statement, $.index_expression],
    [$._type_expression, $.qualified_type],
    [$.const_declaration, $.binary_expression],
    [$.const_declaration, $.call_expression],
    [$.const_declaration, $.tagged_template_expression],
    [$.const_declaration, $.member_expression],
    [$.const_declaration, $.index_expression],
    [$.let_declaration, $.binary_expression],
    [$.let_declaration, $.call_expression],
    [$.let_declaration, $.tagged_template_expression],
    [$.let_declaration, $.member_expression],
    [$.let_declaration, $.index_expression],
    [$.use_declaration, $.binary_expression],
    [$.use_declaration, $.call_expression],
    [$.use_declaration, $.tagged_template_expression],
    [$.use_declaration, $.member_expression],
    [$.use_declaration, $.index_expression],
    [$.primary_expression, $.construct_expression],
    [$.primary_expression, $.construct_expression, $.variant_expression],
    [$.primary_expression, $.brace_construct_expression],
    [$.assert_statement, $.call_expression],
    [$.assert_statement, $.tagged_template_expression],
    [$.assert_statement, $.member_expression],
    [$.assert_statement, $.binary_expression],
    [$.assert_statement, $.index_expression],
    [$.primary_expression, $.lambda_parameter],
    [$.impl_block],
  ],

  precedences: ($) => [
    [
      "member",
      "call",
      "construct",
      "unary",
      "multiply",
      "add",
      "compare",
      "equality",
      "and",
      "or",
      "pipe",
      "unwrap",
      "implies",
      "assign",
    ],
  ],

  rules: {
    source_file: ($) => repeat($._item),

    _item: ($) =>
      choice(
        $.attributed_declaration,
        $.import_declaration,
        $.export_declaration,
        $.internal_declaration,
        $.default_export_declaration,
        $.function_declaration,
        $.type_declaration,
        $.brand_declaration,
        $.struct_declaration,
        $.enum_declaration,
        $.const_declaration,
        $.impl_block,
        $.trait_declaration,
        $.test_block,
        $.property_block,
        $.use_declaration,
        $.expression_statement,
      ),

    attributed_declaration: ($) => seq(
      repeat1($.attribute),
      choice($.export_declaration, $.internal_declaration, $.function_declaration, $.const_declaration,
        $.type_declaration, $.brand_declaration, $.struct_declaration, $.enum_declaration),
    ),

    attribute: ($) => seq(
      "#[", field("name", $.identifier),
      optional(seq("(", commaSep($.attribute_argument), optional(","), ")")),
      "]",
    ),

    attribute_argument: ($) => choice(
      $._expression,
      seq(field("label", $.identifier), ":", field("value", $._expression)),
    ),

    // ── Imports ──────────────────────────────────────────────

    import_declaration: ($) =>
      seq(
        "import",
        optional(seq("{", commaSep1(choice($.import_specifier, $.import_for_specifier)), optional(","), "}")),
        "from",
        $.string,
      ),

    import_specifier: ($) =>
      seq(choice($.identifier, $.type_identifier), optional(seq("as", choice($.identifier, $.type_identifier)))),

    import_for_specifier: ($) =>
      seq("for", field("type", choice($.type_identifier, $.identifier))),

    // ── Implementations ─────────────────────────────────────

    impl_block: ($) =>
      seq(
        optional(choice("export", "internal")),
        "impl",
        choice(
          seq(
            field("trait", $.type_identifier),
            "for",
            field("type", $._type_expression),
            optional(seq("{", repeat(seq(repeat($.attribute), optional(choice("export", "internal")), $.function_declaration)), "}")),
          ),
          seq(
            field("type", $._type_expression),
            "{",
            repeat(seq(repeat($.attribute), optional(choice("export", "internal")), $.function_declaration)),
            "}",
          ),
        ),
      ),

    // ── Traits ──────────────────────────────────────────────

    trait_declaration: ($) =>
      seq(
        optional(choice("export", "internal")),
        "trait",
        field("name", $.type_identifier),
        "{",
        repeat($.trait_method),
        "}",
      ),

    trait_method: ($) =>
      seq(
        "fn",
        field("name", $.identifier),
        optional(field("type_parameters", $.type_parameters)),
        field("parameters", $.parameter_list),
        optional(seq(":", field("return_type", $._type_expression))),
        optional(choice(field("body", $.block), ";")),
      ),

    self: (_$) => "self",

    // ── Test Blocks ─────────────────────────────────────────

    test_block: ($) =>
      seq(
        "test",
        field("name", $.string),
        "{",
        repeat(choice($.assert_statement, $._item)),
        "}",
      ),

    property_block: ($) =>
      seq(
        "property",
        field("name", $.string),
        field("parameters", $.parameter_list),
        "{",
        repeat(choice($.assert_statement, $._item)),
        "}",
      ),

    assert_statement: ($) =>
      seq("assert", field("expression", $._expression)),

    // ── Exports ─────────────────────────────────────────────

    export_declaration: ($) =>
      seq("export", choice($.function_declaration, $.const_declaration, $.impl_block, $.type_declaration, $.brand_declaration, $.struct_declaration, $.enum_declaration)),

    internal_declaration: ($) =>
      seq("internal", choice($.function_declaration, $.const_declaration, $.type_declaration, $.brand_declaration, $.struct_declaration, $.enum_declaration)),

    // `export default foo` — promote a named binding to the default export.
    // Tangi deliberately rejects the anonymous TS forms (`export default <expr>`,
    // `export default function|class|{...}`); the grammar only covers the
    // bare-identifier form.
    default_export_declaration: ($) =>
      seq("export", "default", field("name", $.identifier)),

    // ── Functions ───────────────────────────────────────────

    function_declaration: ($) =>
      seq(
        optional("async"),
        "fn",
        field("name", choice($.identifier, $.type_identifier)),
        optional(field("type_parameters", $.type_parameters)),
        field("parameters", $.parameter_list),
        optional(seq(":", field("return_type", choice($._type_expression, $.type_predicate)))),
        repeat($.contract_clause),
        choice(field("body", $.block), ";"),
      ),

    contract_clause: ($) =>
      seq(
        field("kind", choice("requires", "ensures", "invariant")),
        field("condition", $._expression),
      ),

    parameter_list: ($) => seq("(", commaSep($.parameter), optional(","), ")"),

    parameter: ($) =>
      seq(
        optional("..."),
        field("name", choice($.identifier, $.self, $.constructor_field, $.object_pattern)),
        optional(seq(":", field("type", $._type_expression))),
        optional(seq("=", field("default", $._expression))),
      ),

    constructor_field: ($) => seq($.self, ".", field("name", $.identifier)),

    // ── Types ───────────────────────────────────────────────

    type_declaration: ($) =>
      seq(
        "type",
        field("name", $.type_identifier),
        optional($.type_parameters),
        "=",
        field("definition", $._type_expression),
        optional($.deriving_clause),
      ),

    brand_declaration: ($) => seq(
      "brand", field("name", $.type_identifier), optional($.type_parameters),
      "=", field("definition", $._type_expression),
    ),

    deriving_clause: ($) =>
      seq("deriving", "(", commaSep1($.type_identifier), ")"),

    struct_declaration: ($) =>
      seq(
        "struct",
        field("name", $.type_identifier),
        optional($.type_parameters),
        field("definition", $.record_type),
        optional($.deriving_clause),
      ),

    enum_declaration: ($) =>
      seq(
        "enum",
        field("name", $.type_identifier),
        optional($.type_parameters),
        "{",
        commaSep1($.variant),
        optional(","),
        "}",
        optional($.deriving_clause),
      ),

    variant: ($) =>
      prec.right(1, seq(
        field("name", $.type_identifier),
        optional(choice(
          // Named-field variants: `{ field: Type, ... }`
          seq("{", commaSep1($.variant_field), optional(","), "}"),
          // Positional variants: `(Type, ...)` — no field names
          seq("(", commaSep1($._type_expression), ")"),
        )),
      )),

    // Named field inside a brace-form variant. The name is required — the
    // Tangi parser rejects type-only fields inside `{ ... }` variants.
    variant_field: ($) =>
      seq(
        field("name", $._field_name),
        ":",
        field("type", $._type_expression),
      ),

    record_type: ($) => seq("{", commaSep(choice($.record_field, $.record_type_spread)), optional(","), "}"),

    record_type_spread: ($) => seq("...", $._type_expression),

    record_field: ($) =>
      seq(
        repeat($.attribute),
        repeat(choice("private", "readonly")),
        field("name", $._field_name),
        ":",
        field("type", $._type_expression),
        optional(seq("=", field("default", $._expression))),
      ),

    // Tangi accepts both lowercase (standard identifier) and uppercase
    // (type_identifier) names in field-name position, plus any keyword.
    _field_name: ($) =>
      choice($.identifier, $.type_identifier, $.keyword_property),

    // A keyword standing in a property position. Every word may name a
    // property in Tangi, exactly as in JavaScript, so a keyword may name a
    // record field, a member, a named argument and a JSX attribute. See
    // `IdentRole` in crates/tangi-core/src/lexer/token.rs: every word names a
    // property, and the role decides only whether it may also name a value.
    //
    // A word that is not a valid token in the state reaches the parser as an
    // `identifier` through tree-sitter keyword extraction, so it needs no
    // entry here. The entries below matter where the keyword token is also
    // valid, and extraction would otherwise win and break the parse: a
    // named argument labelled `match`, a record field named `for`.
    keyword_property: ($) =>
      choice(
        // JavaScript reserves these. `IdentRole::PropertyOnly`.
        "for",
        "while",
        "loop",
        "break",
        "continue",
        "const",
        "class",
        "throw",
        "new",
        "null",
        "undefined",
        "any",
        "as",
        "enum",
        "void",
        "function",
        "return",
        // Tangi reserves these. `IdentRole::Keyword`.
        "let",
        "fn",
        "export",
        "internal",
        "import",
        "from",
        "match",
        "if",
        "else",
        "struct",
        "impl",
        "trait",
        "assert",
        "when",
        "typeof",
        "async",
        "self",
        // Tangi reads these as identifiers outside their own position.
        // `IdentRole::Binding`.
        "type",
        "brand",
        "opaque",
        "try",
        "catch",
        "finally",
        "readonly",
        "never",
        "collect",
        "parse",
        "mock",
        "todo",
        "unreachable",
      ),

    // A name that reads a property: a member after `.`, a named argument
    // label, a dot shorthand, or a JSX attribute.
    _property_name: ($) => choice($.identifier, $.keyword_property),

    _type_expression: ($) =>
      choice(
        $.primitive_type,
        $.type_identifier,
        $.generic_type,
        $.qualified_type,
        $.function_type,
        $.unit_type,
        $.array_type,
        $.tuple_type,
        $.grouped_type,
        $.record_type,
        $.nullable_type,
        $.intersection_type,
        $.string,
        $.string_union_type,
        $.literal_union_type,
        $.number,
        $.boolean,
        $.readonly_type,
        $.typeof_type,
        $.indexed_type,
      ),

    nullable_type: ($) => prec.left(1, seq($._type_expression, "|", "null")),

    string_union_type: ($) => prec.left(1, seq($.string, repeat1(seq("|", $.string)))),

    intersection_type: ($) => prec.left(2, seq($._type_expression, "&", $._type_expression)),

    indexed_type: ($) => prec.left(4, seq($._type_expression, "[", $._type_expression, "]")),

    grouped_type: ($) => seq("(", $._type_expression, ")"),

    qualified_type: ($) =>
      prec.left(seq($.type_identifier, repeat1(seq(".", $.type_identifier)), optional($.type_arguments))),

    literal_union_type: ($) => prec.left(1, seq($._type_expression, "|", $._type_expression)),

    readonly_type: ($) => prec.right(3, seq("readonly", $._type_expression)),

    typeof_type: ($) => seq("typeof", choice($.identifier, $.type_identifier)),

    primitive_type: ($) => choice("number", "string", "bool", "boolean", "unknown", "null", "never"),

    type_identifier: ($) => /[A-Z][a-zA-Z0-9]*/,

    generic_type: ($) =>
      seq($.type_identifier, $.type_arguments),

    _less_than: ($) => token.immediate(prec(1, seq(/[ \t]*/, "<"))),

    type_arguments: ($) =>
      seq(alias($._less_than, "<"), commaSep1($._type_expression), optional(","), ">"),
    type_parameters: ($) =>
      seq("<", commaSep1(seq($.type_identifier, optional(seq(":", $._type_expression)), optional(seq("=", $._type_expression)))), optional(","), ">"),

    type_predicate: ($) => seq($.identifier, "is", $._runtime_type),

    function_type: ($) =>
      seq(
        optional($.type_parameters),
        "(",
        commaSep($.function_type_param),
        optional(","),
        ")",
        "->",
        $._type_expression,
      ),

    function_type_param: ($) =>
      choice(
        seq("...", $._type_expression),
        seq(field("label", $.identifier), ":", $._type_expression),
        $._type_expression,
      ),

    unit_type: ($) => seq("(", ")"),

    array_type: ($) => seq("Array", "<", $._type_expression, ">"),

    tuple_type: ($) => seq("(", $._type_expression, ",", commaSep1($._type_expression), optional(","), ")"),

    // ── Const ───────────────────────────────────────────────

    const_declaration: ($) =>
      seq(
        "const",
        choice(
          $.identifier,
          $.object_pattern,
          $.tuple_pattern,
          $.invalid_array_pattern,
        ),
        optional(seq(":", $._type_expression)),
        "=",
        $._expression,
      ),

    let_declaration: ($) =>
      seq(
        "let",
        field("name", $.identifier),
        optional(seq(":", $._type_expression)),
        "=",
        $._expression,
      ),

    object_pattern: ($) =>
      seq("{", commaSep1(seq(
        field("name", $._field_name),
        optional(seq(":", field("alias", $.identifier))),
      )), optional(","), "}"),

    tuple_pattern: ($) =>
      seq("(", commaSep1($.identifier), optional(","), ")"),

    // `const [a, b] = ...` is not valid Tangi (use tuple form `(a, b)` instead).
    // Parsing it as a dedicated node gives the LSP a targeted diagnostic
    // anchor rather than a generic ERROR.
    invalid_array_pattern: ($) =>
      seq("[", commaSep1($.identifier), optional(","), "]"),

    // ── Use (callback flattening) ───────────────────────────

    // `use` is a contextual keyword. Inside a block, `use x <- expr` is a
    // bind statement; bare `use` and `use(x)` / `foo.use` / `import { use }`
    // are plain identifier uses (React 19's `use()` hook, `@tangilang/hono`
    // middleware registration, etc). prec.dynamic(-1) lets call_expression
    // win when both would parse — which is only the case when there's no
    // `<-`, i.e. the non-bind reading.
    use_declaration: ($) =>
      prec.dynamic(
        -1,
        seq(
          "use",
          optional(
            choice(
              field("binding", $.identifier),
              seq(
                "(",
                commaSep1(field("binding", $.identifier)),
                ")",
              ),
              field("binding", $.object_pattern),
            ),
          ),
          "<-",
          field("call", $._expression),
        ),
      ),

    // ── Expressions ─────────────────────────────────────────

    expression_statement: ($) => $._expression,

    while_expression: ($) =>
      seq("while", field("condition", $._expression), field("body", $.block)),

    loop_expression: ($) => seq("loop", field("body", $.block)),

    break_statement: ($) => prec.right(seq("break", optional($._expression))),

    continue_statement: (_$) => "continue",

    _expression: ($) =>
      choice(
        $.primary_expression,
        $.binary_expression,
        $.is_expression,
        $.for_expression,
        $.while_expression,
        $.loop_expression,
        $.break_statement,
        $.continue_statement,
        $.implies_expression,
        $.unary_expression,
        $.pipe_expression,
        $.unwrap_expression,
        $.match_expression,
        $.if_expression,
        $.call_expression,
        $.tagged_template_expression,
        $.member_expression,
        $.index_expression,
        $.construct_expression,
        $.brace_construct_expression,
        $.variant_expression,
        $.arrow_closure,
        $.dot_shorthand,
        $.jsx_element,
        $.jsx_self_closing,
        $.jsx_fragment,
        $.block,
        $.collect_expression,
        $.return_statement,
      ),

    primary_expression: ($) =>
      choice(
        $.identifier,
        $.type_identifier,
        $.number,
        $.string,
        $.template_literal,
        $.boolean,
        $.null,
        $.array_literal,
        $.object_literal,
        $.tuple_expression,
        $.generic_function,
        $.parenthesized_expression,
        $.unit_value,
        $.clear,
        $.unchanged,
        $.todo,
        $.unreachable,
        $.mock_expression,
        $.throw_expression,
        $.try_expression,
        $.readonly_expression,
        $.typeof_expression,
        $.new_expression,
        $.self,
        $.underscore,
        $.reflection_expression,
      ),

    identifier: ($) => /(?:r#[a-zA-Z_$]|[a-z_$])[a-zA-Z0-9_$]*/,

    number: ($) =>
      choice(
        /\d[\d_]*(\.\d[\d_]*)?/,
        /0[xX][\da-fA-F_]+/,
        /0[bB][01_]+/,
        /0[oO][0-7_]+/,
      ),

    string: ($) =>
      seq('"', optional($.string_content), '"'),

    string_content: ($) => repeat1(choice(/[^"\\]+/, /\\./)),

    template_literal: ($) =>
      seq(
        "`",
        repeat(
          choice($.template_string_content, $.template_interpolation),
        ),
        "`",
      ),

    template_string_content: ($) => /[^`$\\]+|\\.|[$][^{`\\]/,

    template_interpolation: ($) =>
      seq("${", $._expression, "}"),
    boolean: ($) => choice("true", "false"),

    null: ($) => "null",

    array_literal: ($) => seq("[", commaSep($._expression), optional(","), "]"),

    parenthesized_expression: ($) => seq("(", $._expression, ")"),

    tuple_expression: ($) => seq("(", $._expression, ",", commaSep1($._expression), optional(","), ")"),

    object_literal: ($) => seq("{", commaSep1(choice(
      $.brace_construct_field,
      $.spread,
      seq(field("name", $.string), ":", field("value", $._expression)),
    )), optional(","), "}"),

    unit_value: ($) => prec(2, seq("(", ")")),

    // None is now a regular identifier, not a keyword

    clear: ($) => "Clear",

    unchanged: ($) => "Unchanged",

    todo: ($) => "todo",

    unreachable: ($) => "unreachable",

    mock_expression: ($) =>
      prec.right(seq(
        "mock",
        "<",
        $._type_expression,
        ">",
        optional(seq("(", commaSep($.argument), ")")),
      )),

    underscore: ($) => "_",


    implies_expression: ($) =>
      prec.right("implies", seq(
        field("left", $._expression),
        field("operator", "implies"),
        field("right", $._expression),
      )),
    // ── Binary expressions ──────────────────────────────────

    binary_expression: ($) =>
      choice(
        ...[
          ["+", "add"],
          ["-", "add"],
          ["*", "multiply"],
          ["/", "multiply"],
          ["%", "multiply"],
          ["<", "compare"],
          [">", "compare"],
          ["<=", "compare"],
          [">=", "compare"],
          ["==", "equality"],
          ["!=", "equality"],
          ["&&", "and"],
          ["||", "or"],
        ].map(([op, prec_name]) =>
          prec.left(
            prec_name,
            seq(
              field("left", $._expression),
              ...(prec_name === "compare" ? [repeat(alias($.comparison_comment, $.comment))] : []),
              // Like the compiler CST, comparison operators cannot start a
              // new line (which would consume the following JSX as `<`).
              field("operator", alias(
                op === "<" ? $._less_than : prec_name === "compare" ? token.immediate(seq(/[ \t]*/, op)) : op,
                $.operator,
              )),
              field("right", $._expression),
            ),
          ),
        ),
      ),

    comparison_comment: ($) => token.immediate(prec(1,
      /[ \t]*\/\*[^*\r\n]*\*+([^/*\r\n][^*\r\n]*\*+)*\//,
    )),

    unary_expression: ($) =>
      prec.left(
        "unary",
        seq(
          field("operator", $.unary_operator),
          field("operand", $._expression),
        ),
      ),

    unary_operator: ($) => choice("!", "-"),

    // ── Pipe ────────────────────────────────────────────────

    pipe_expression: ($) =>
      prec.left(
        "pipe",
        seq(
          field("left", $._expression),
          choice("|>", "|>?"),
          field("right", choice($._expression, $.pipe_match_expression)),
        ),
      ),

    unwrap_expression: ($) =>
      prec.left("unwrap", seq($._expression, "?")),

    if_expression: ($) =>
      seq(
        "if",
        field("condition", $._expression),
        field("consequence", $.block),
        "else",
        field("alternative", choice($.block, $.if_expression)),
      ),

    // ── Match ───────────────────────────────────────────────

    match_expression: ($) =>
      seq("match", field("subject", $._expression), "{", repeat($.match_arm), "}"),

    pipe_match_expression: ($) => seq("match", "{", repeat($.match_arm), "}"),

    match_arm: ($) =>
      seq(
        field("pattern", $._pattern),
        repeat(seq("|", field("pattern", $._pattern))),
        optional($.match_guard),
        "->",
        field("body", $._expression),
        optional(","),
      ),

    match_guard: ($) =>
      seq("when", field("condition", $._expression)),

    _pattern: ($) =>
      choice(
        seq("is", $._runtime_type),
        $.variant_pattern,
        $.literal_pattern,
        $.binding_pattern,
        $.wildcard_pattern,
        $.record_pattern,
        $.range_pattern,
        $.array_pattern,
        $.tuple_match_pattern,
      ),

    variant_pattern: ($) =>
      seq(
        optional(seq(field("qualifier", $.type_identifier), ".")),
        field("name", $.type_identifier),
        optional(choice(
          // Positional: `Variant(pat, ...)`
          seq("(", commaSep1($._pattern), ")"),
          // Named: `Variant { field, field: pat, ... }`
          seq("{", commaSep1($.variant_field_pattern), "}"),
        )),
      ),

    variant_field_pattern: ($) =>
      seq(
        field("name", $._field_name),
        optional(seq(":", field("pattern", $._pattern))),
      ),

    literal_pattern: ($) =>
      choice($.number, $.string, $.boolean, $.null),

    binding_pattern: ($) => $.identifier,

    wildcard_pattern: ($) => "_",

    array_pattern: ($) => seq("[", commaSep($._pattern), optional(seq(",", "..", $._pattern)), optional(","), "]"),

    tuple_match_pattern: ($) => seq("(", $._pattern, ",", commaSep1($._pattern), optional(","), ")"),

    record_pattern: ($) =>
      seq("{", commaSep1($.record_pattern_field), "}"),

    record_pattern_field: ($) =>
      seq(
        field("name", $._field_name),
        optional(seq(":", field("pattern", $._pattern))),
      ),

    range_pattern: ($) =>
      seq(field("start", $.number), "..", field("end", $.number)),

    // ── Calls ───────────────────────────────────────────────

    generic_function: ($) => prec("call", seq($.identifier, $.type_arguments)),

    call_expression: ($) =>
      prec.left(
        "call",
        seq(field("function", $._expression), optional("?."), $.argument_list),
      ),

    tagged_template_expression: ($) =>
      prec.left(
        "call",
        seq(field("tag", $._expression), field("template", $.template_literal)),
      ),

    argument_list: ($) =>
      seq("(", commaSep($.argument), optional(","), ")"),

    argument: ($) =>
      choice(
        seq(field("label", $.identifier), ":", optional(field("value", $._expression))),
        seq(field("label", $.keyword_property), ":", field("value", $._expression)),
        $.spread,
        $._expression,
      ),

    // ── Members ─────────────────────────────────────────────

    member_expression: ($) =>
      prec.left(
        "member",
        seq(field("object", $._expression), choice(".", "?."), field("property", choice($._property_name, $.type_identifier, $.generic_function, $.number))),
      ),

    index_expression: ($) =>
      prec.left(
        "member",
        seq(field("object", $._expression), optional("?."), "[", field("index", $._expression), "]"),
      ),

    // ── Constructors & Variants ─────────────────────────────

    construct_expression: ($) =>
      prec("construct", seq(
        field("type", $.type_identifier),
        optional(seq(".", field("variant_name", $.type_identifier))),
        "(",
        commaSep(choice($.construct_field, $.spread)),
        optional(","),
        ")",
      )),

    construct_field: ($) =>
      choice(
        seq(field("name", $.identifier), ":", optional(field("value", $._expression))),
        seq(field("name", choice($.type_identifier, $.keyword_property)), ":", field("value", $._expression)),
      ),

    // Brace-form record construction: `User { id: "1", name, ...base }`
    brace_construct_expression: ($) =>
      prec("construct", seq(
        field("type", $.type_identifier),
        "{",
        commaSep(choice($.brace_construct_field, $.spread)),
        optional(","),
        "}",
      )),

    brace_construct_field: ($) =>
      choice(
        seq(field("name", $._field_name), ":", field("value", $._expression)),
        // Punning: `{ name }` and `{ name: }` both desugar to `{ name: name }`
        seq(field("name", $._field_name), optional(":")),
      ),

    variant_expression: ($) =>
      choice(
        // Qualified: Filter.All (Type.Variant - both uppercase)
        prec.dynamic(1, prec("member", seq(
          field("type", $.type_identifier),
          ".",
          field("variant", $.type_identifier),
        ))),
        // Built-in constructor (Settable)
        seq("Value", "(", field("value", $._expression), ")"),
      ),

    // ── Lambdas ─────────────────────────────────────────────

    arrow_closure: ($) =>
      prec.right(
        "pipe",
        seq(
          choice($.identifier, seq("(", commaSep($.lambda_parameter), ")")),
          "=>",
          field("body", $._expression),
        ),
      ),

    lambda_parameter: ($) =>
      seq(
        optional("..."),
        field("name", choice($.identifier, $.object_pattern)),
        optional(seq(":", field("type", $._type_expression))),
      ),

    // ── Dot shorthand ───────────────────────────────────────

    dot_shorthand: ($) =>
      prec.left(
        "compare",
        seq(
          ".",
          field("field", $._property_name),
          optional(
            seq(
              field("operator", choice("==", "!=", "<", ">", "<=", ">=")),
              field("value", $._expression),
            ),
          ),
        ),
      ),

    // ── JSX ─────────────────────────────────────────────────

    jsx_element: ($) =>
      prec.dynamic(1, seq($.jsx_opening_element, repeat($._jsx_child), $.jsx_closing_element)),

    jsx_self_closing: ($) =>
      seq("<", field("name", $._jsx_name), repeat($.jsx_attribute), "/>"),

    jsx_fragment: ($) =>
      seq("<>", repeat($._jsx_child), "</>"),

    jsx_opening_element: ($) =>
      prec.dynamic(1, seq("<", field("name", $._jsx_name), repeat($.jsx_attribute), ">")),

    jsx_closing_element: ($) =>
      seq("</", field("name", $._jsx_name), ">"),

    _jsx_name: ($) =>
      choice($.jsx_member_expression, $.identifier, $.type_identifier),

    jsx_member_expression: ($) =>
      seq(
        field("object", choice($.identifier, $.type_identifier)),
        ".",
        field("property", choice($.identifier, $.type_identifier)),
      ),

    jsx_attribute_name: ($) => /[a-zA-Z_$][a-zA-Z0-9_$-]*/,
    throw_expression: ($) => prec.right(seq("throw", $._expression)),

    is_expression: ($) => prec.left("compare", seq($._expression, "is", $._runtime_type)),

    for_expression: ($) => seq("for", optional("await"),
      choice($.identifier, seq("(", $.identifier, ",", $.identifier, ")")),
      "in", $._expression, $.block),

    try_expression: ($) => seq(
      "try", $.block,
      choice(
        seq(repeat1(seq("catch", optional(choice(seq("(", field("binding", $.identifier), optional(seq(":", $._type_expression)), ")"), field("binding", $.identifier))), $.block)), optional(seq("finally", $.block))),
        seq("finally", $.block),
      ),
    ),

    readonly_expression: ($) => prec("unary", seq("readonly", $._expression)),

    _runtime_type: ($) => choice($.primitive_type, $.type_identifier, $.string, $.number, $.boolean),

    typeof_expression: ($) => prec("unary", seq("typeof", $._expression)),

    new_expression: ($) => prec("unary", seq("new", $._expression)),

    reflection_expression: ($) => prec("call", seq(
      "Type", ".", field("method", $.identifier), $.type_arguments, $.argument_list,
    )),
    jsx_attribute: ($) =>
      choice(
        seq(
          field("name", choice($._property_name, $.jsx_attribute_name)),
          "=",
          field("value", choice($.string, $.jsx_expression)),
        ),
        field("name", choice($._property_name, $.jsx_attribute_name)),
      ),

    jsx_expression: ($) =>
      seq("{", $._expression, "}"),

    _jsx_child: ($) =>
      choice($.jsx_text, $.jsx_expression, $.jsx_element, $.jsx_self_closing, $.jsx_fragment),

    jsx_text: ($) => /[^<>{]+/,

    // ── Blocks ──────────────────────────────────────────────

    block: ($) => seq("{", repeat(choice($._item, $.let_declaration, $.assignment_statement)), "}"),

    // ── Statements ──────────────────────────────────────────

    return_statement: ($) =>
      prec.right(seq("return", optional($._expression))),

    assignment_statement: ($) =>
      prec.right("assign", seq(field("left", choice($.identifier, $.member_expression, $.index_expression)), "=", field("right", $._expression))),

    collect_expression: ($) =>
      seq("collect", $.block),


    // ── Comments ────────────────────────────────────────────

    comment: ($) =>
      choice(
        seq("//", /[^\n]*/),
        seq("/*", /[^*]*\*+([^/*][^*]*\*+)*/, "/"),
      ),

    // ── Spread operator ─────────────────────────────────────

    spread: ($) => seq("...", $._expression),
  },
});

/**
 * Comma-separated list (zero or more)
 */
function commaSep(rule) {
  return optional(commaSep1(rule));
}

/**
 * Comma-separated list (one or more)
 */
function commaSep1(rule) {
  return seq(rule, repeat(seq(",", rule)));
}
