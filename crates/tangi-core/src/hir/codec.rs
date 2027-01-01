//! Validated boundary representation; JavaScript generation belongs to codegen.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CodecPlan {
    pub definitions: Vec<CodecSchema>,
    pub fields: Vec<(String, bool, CodecSchema)>,
    pub nested_history: std::collections::BTreeMap<String, String>,
    pub history: bool,
    pub plain: bool,
    pub asynchronous: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CodecSchema {
    Primitive(&'static str),
    StringLiteral(String),
    NumberLiteral(String),
    BoolLiteral(bool),
    Option(Box<Self>),
    Array(Box<Self>),
    Tuple(Vec<Self>),
    Mutation(Vec<(String, bool, Self)>, bool),
    Union(Vec<Self>),
    Record(Vec<(String, Self)>),
    Ref(usize),
    Brand {
        representation: Box<Self>,
        constructor: String,
        fallible: bool,
    },
}
