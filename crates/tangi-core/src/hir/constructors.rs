use super::{TypeId, VariantId};

/// The runtime representation selected by the checker, independent of spelling.
#[derive(Clone, Debug, PartialEq)]
pub enum Constructor {
    Variant {
        owner: TypeId,
        variant: VariantId,
        tag: String,
        fields: Vec<String>,
    },
    Some,
    None,
    Ok,
    Err,
    Record {
        owner: TypeId,
        factory: Option<String>,
    },
    Foreign {
        construct: bool,
    },
}
