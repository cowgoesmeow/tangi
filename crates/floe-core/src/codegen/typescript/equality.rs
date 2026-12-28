use crate::codegen::DEEP_EQUAL_FN;
use crate::parser::ast::BinOp;
use crate::pretty::{self, Document};

use super::generator::TypeScriptGenerator;

impl TypeScriptGenerator<'_> {
    pub(super) fn equality(
        &mut self,
        op: BinOp,
        left: Document,
        right: Document,
    ) -> Document {
        self.needs_deep_equal = true;
        let not = if op == BinOp::NotEq { "!" } else { "" };
        pretty::concat([
            pretty::str(format!("{not}{DEEP_EQUAL_FN}(")),
            left,
            pretty::str(", "),
            right,
            pretty::str(")"),
        ])
    }
}
