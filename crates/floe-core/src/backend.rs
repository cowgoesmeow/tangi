//! Backends share checked input and publish one implementation/declaration pair.
#[cfg(feature = "native")]
mod oxc;

use std::collections::HashMap;
use std::path::Path;

use crate::codegen::{Codegen, CodegenOutput};
use crate::parser::ast::TypedProgram;
use crate::resolve::ResolvedImports;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backend {
    #[default]
    Legacy,
    #[cfg(feature = "native")]
    Oxc,
}

struct Module<'a> {
    program: &'a TypedProgram,
    imports: &'a HashMap<String, ResolvedImports>,
    #[cfg(feature = "native")]
    path: &'a Path,
    #[cfg(feature = "native")]
    source: &'a str,
}

trait Emit {
    fn emit(&self, module: Module<'_>) -> CodegenOutput;
}

struct Legacy;
impl Emit for Legacy {
    fn emit(&self, module: Module<'_>) -> CodegenOutput {
        let codegen = Codegen::with_imports(module.imports);
        #[cfg(feature = "native")]
        return codegen.generate_mapped(module.program, module.path, module.source);
        #[cfg(not(feature = "native"))]
        codegen.generate(module.program)
    }
}

impl Backend {
    pub fn generate(
        self,
        program: &TypedProgram,
        imports: &HashMap<String, ResolvedImports>,
        path: &Path,
        source: &str,
    ) -> CodegenOutput {
        #[cfg(not(feature = "native"))]
        let _ = (path, source);
        let module = Module {
            program,
            imports,
            #[cfg(feature = "native")]
            path,
            #[cfg(feature = "native")]
            source,
        };
        match self {
            Self::Legacy => Legacy.emit(module),
            #[cfg(feature = "native")]
            Self::Oxc => oxc::Oxc.emit(module),
        }
    }
}
