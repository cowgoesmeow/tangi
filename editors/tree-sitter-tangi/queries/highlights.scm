; ── Keywords ──────────────────────────────────────────────
"let" @keyword
"const" @keyword
"fn" @keyword
"async" @keyword
"type" @keyword
"struct" @keyword
"enum" @keyword
"match" @keyword
"if" @keyword
"else" @keyword
"import" @keyword
"from" @keyword
"export" @keyword
"internal" @keyword
"default" @keyword
"throw" @keyword
"try" @keyword
"catch" @keyword
"finally" @keyword
"readonly" @keyword
"typeof" @keyword
"is" @keyword
"private" @keyword
"in" @keyword
"await" @keyword
"new" @keyword
"for" @keyword
"while" @keyword
"loop" @keyword
"break" @keyword
(continue_statement) @keyword
"?." @operator
"impl" @keyword
"trait" @keyword
(brand_declaration "brand" @keyword)
(brand_declaration name: (type_identifier) @type.definition)
(attribute name: (identifier) @attribute)
(attribute "#[" @punctuation.special "]" @punctuation.special)
(attribute_argument label: (identifier) @property)
"test" @keyword
"assert" @keyword
"when" @keyword
"collect" @keyword
"use" @keyword
(property_block "property" @keyword)
(contract_clause kind: _ @keyword)
(implies_expression "implies" @operator)

; ── Self ────────────────────────────────────────────────
(self) @variable.builtin

; ── Built-in constructors ────────────────────────────────
"Value" @constructor
(clear) @constant.builtin
(unchanged) @constant.builtin
(todo) @keyword
(unreachable) @keyword
(mock_expression "mock" @keyword)

; ── Literals ─────────────────────────────────────────────
(number) @number
(string) @string
(template_literal) @string
(template_interpolation
  "${" @punctuation.special
  "}" @punctuation.special)
(boolean) @boolean
(null) @constant.builtin
(underscore) @variable.builtin
(unit_value) @constant.builtin

; ── Types ────────────────────────────────────────────────
(primitive_type) @type.builtin
(type_identifier) @type
(struct_declaration name: (type_identifier) @type.definition)
(enum_declaration name: (type_identifier) @type.definition)
(type_parameters "<" @punctuation.bracket ">" @punctuation.bracket)
(type_arguments "<" @punctuation.bracket ">" @punctuation.bracket)

; ── Functions ────────────────────────────────────────────
(function_declaration
  name: (identifier) @function)

(function_declaration
  name: (type_identifier) @function)

; Generic function type parameters: fn identity<T>(...)
(function_declaration
  type_parameters: (type_parameters
    (type_identifier) @type.parameter))

(call_expression
  function: (primary_expression
    (identifier) @function.call))

(generic_function (identifier) @function.call)

(member_expression
  property: (generic_function (identifier) @function.method))

(call_expression
  function: (member_expression
    property: (identifier) @function.method))

(tagged_template_expression
  tag: (primary_expression
    (identifier) @function.call))

(tagged_template_expression
  tag: (member_expression
    property: (identifier) @function.method))

; ── Parameters ───────────────────────────────────────────
(parameter
  name: (identifier) @variable.parameter)
(constructor_field name: (identifier) @property)

(lambda_parameter
  name: (identifier) @variable.parameter)

; ── Arrow closure ────────────────────────────────────────
(arrow_closure "=>" @operator)

; ── Function type arrow ─────────────────────
(function_type "->" @operator)

; ── Dot shorthand ────────────────────────────────────────
(dot_shorthand
  "." @punctuation.delimiter
  field: (identifier) @property)

; ── Operators ────────────────────────────────────────────
"|>" @operator
"|>?" @operator
"->" @operator
"?" @operator
(nullable_type "|" @operator)
(string_union_type "|" @operator)
(intersection_type "&" @operator)
(literal_union_type "|" @operator)
((type_identifier) @type.builtin
  (#match? @type.builtin "^(Std|Type)$"))
(reflection_expression "Type" @type.builtin method: (identifier) @function.builtin)
".." @operator
"..." @operator
(operator) @operator
(unary_operator) @operator

; ── Variants ─────────────────────────────────────────────
(variant
  name: (type_identifier) @constructor)

(variant_field
  name: [(identifier) (type_identifier) (keyword_property)] @property)

(variant_pattern
  name: (type_identifier) @constructor)

(variant_pattern
  qualifier: (type_identifier) @type)

(variant_field_pattern
  name: [(identifier) (type_identifier) (keyword_property)] @property)

(variant_expression
  variant: (type_identifier) @constructor)

(construct_expression
  type: (type_identifier) @constructor)

(brace_construct_expression
  type: (type_identifier) @constructor)

(brace_construct_field
  name: [(identifier) (type_identifier) (keyword_property)] @property)

; ── Traits ──────────────────────────────────────────────
(trait_declaration
  name: (type_identifier) @type.definition)

(trait_method
  name: (identifier) @function)

; ── Record fields ────────────────────────────────────────
(record_field
  name: [(identifier) (type_identifier) (keyword_property)] @property)

; ── Match ────────────────────────────────────────────────
(match_arm
  "->" @operator)

; ── JSX ──────────────────────────────────────────────────
(jsx_opening_element
  "<" @tag.delimiter
  name: (identifier) @tag
  ">" @tag.delimiter)

(jsx_opening_element
  name: (type_identifier) @tag)

(jsx_closing_element
  "</" @tag.delimiter
  name: (identifier) @tag
  ">" @tag.delimiter)

(jsx_closing_element
  name: (type_identifier) @tag)

(jsx_self_closing
  "<" @tag.delimiter
  name: (identifier) @tag
  "/>" @tag.delimiter)

(jsx_self_closing
  name: (type_identifier) @tag)

(jsx_member_expression
  object: (identifier) @tag
  "." @tag.delimiter
  property: (identifier) @tag)

(jsx_member_expression
  object: (type_identifier) @tag
  "." @tag.delimiter
  property: (type_identifier) @tag)

(jsx_member_expression
  object: (type_identifier) @tag
  "." @tag.delimiter
  property: (identifier) @tag)

(jsx_member_expression
  object: (identifier) @tag
  "." @tag.delimiter
  property: (type_identifier) @tag)

(jsx_attribute
  name: [(identifier) (keyword_property) (jsx_attribute_name)] @tag.attribute)

(jsx_expression
  "{" @punctuation.special
  "}" @punctuation.special)

; ── Punctuation ──────────────────────────────────────────
"(" @punctuation.bracket
")" @punctuation.bracket
"{" @punctuation.bracket
"}" @punctuation.bracket
"[" @punctuation.bracket
"]" @punctuation.bracket
"," @punctuation.delimiter
":" @punctuation.delimiter
"." @punctuation.delimiter
";" @punctuation.delimiter
"=" @operator

; ── Comments ─────────────────────────────────────────────
(comment) @comment

; ── Identifiers (last) ───────────────────────────────────
(identifier) @variable

; ── Import specifiers ────────────────────────────────────
(import_specifier
  (identifier) @variable)

(import_for_specifier
  type: (type_identifier) @type)

(import_for_specifier
  type: (identifier) @type)

(member_expression
  property: [(identifier) (keyword_property) (number)] @property)

((member_expression property: (identifier) @keyword)
  (#eq? @keyword "await"))

; A projected input is a value parameter, not a dot-shorthand callback.
(member_expression
  object: (primary_expression (underscore) @variable.parameter))

; A keyword standing in a property position reads as a property, not as a keyword.
; This pattern comes last so it wins over the keyword patterns above.
(keyword_property) @property

(argument label: [(identifier) (keyword_property)] @property)
(record_pattern_field name: [(identifier) (type_identifier) (keyword_property)] @property)
