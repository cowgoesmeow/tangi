use crate::codegen::binop_str;
use crate::parser::ast::BinOp;
use crate::pretty::{self, Document};

use super::generator::TypeScriptGenerator;

impl TypeScriptGenerator<'_> {
    pub(super) fn equality(&mut self, op: BinOp, left: Document, right: Document) -> Document {
        pretty::concat([
            pretty::str("(("),
            left,
            pretty::str(format!(") {} (", binop_str(op))),
            right,
            pretty::str("))"),
        ])
    }
}
