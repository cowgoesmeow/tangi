use super::{StdlibFn, Type, err_value, ok_value, result_of, stdlib_fn};

// String readers in config/codec should reuse these templates rather than JS
// coercion: lexical validation must precede conversion.
macro_rules! parser {
    ($module:literal, $name:literal, $ty:expr, $pattern:literal, $convert:literal, $valid:literal, $expected:literal) => {
        stdlib_fn!(
            $module,
            $name,
            [Type::String],
            result_of($ty, Type::Named("ParseError".to_string())),
            concat!(
                "((_input: string) => { const _text = _input.trim(); if (!/",
                $pattern,
                "/.test(_text)) return ",
                err_value!(concat!(
                    "{ message: `Expected ",
                    $expected,
                    "; received \"${_input}\"` }"
                )),
                "; const _value = ",
                $convert,
                "; return ",
                $valid,
                " ? ",
                ok_value!("_value"),
                " : ",
                err_value!(concat!(
                    "{ message: `Expected ",
                    $expected,
                    "; received \"${_input}\"` }"
                )),
                "; })($0)"
            )
        )
    };
}

pub fn register(fns: &mut Vec<StdlibFn>) {
    fns.extend([
        parser!(
            "Number",
            "parse",
            Type::Number,
            r"^[+-]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:[eE][+-]?[0-9]+)?$",
            "globalThis.Number(_text)",
            "globalThis.Number.isFinite(_value)",
            "a finite signed decimal number"
        ),
        parser!(
            "Number",
            "parseInteger",
            Type::Number,
            r"^[+-]?[0-9]+$",
            "globalThis.Number(_text)",
            "globalThis.Number.isSafeInteger(_value)",
            "a safe signed decimal integer"
        ),
        parser!(
            "BigInt",
            "parse",
            Type::Named("bigint".to_string()),
            r"^[+-]?[0-9]+$",
            "globalThis.BigInt(_text)",
            "true",
            "a signed decimal integer"
        ),
        parser!(
            "Boolean",
            "parse",
            Type::Bool,
            "^(?:[tT][rR][uU][eE]|[fF][aA][lL][sS][eE])$",
            "_text.toLowerCase() === \"true\"",
            "true",
            "true or false"
        ),
    ]);
}
