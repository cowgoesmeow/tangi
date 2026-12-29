use std::collections::HashMap;

use crate::parser::ast::{
    ExprId, ExprKind, Pattern, PatternKind, StringPatternSegment, TypedExpr, TypedProgram,
};

/// Evaluation and lexical-scope decisions shared by code generation targets.
#[derive(Debug, Default)]
pub struct Matches {
    plans: HashMap<ExprId, MatchPlan>,
}

#[derive(Debug)]
pub struct MatchPlan {
    /// A hygienic reference with the checked subject's type and source span.
    pub subject: Option<TypedExpr>,
    /// Guard bindings must end before trying the next arm.
    pub scoped_arms: bool,
}

impl Matches {
    pub fn new(program: &TypedProgram) -> Self {
        let mut plans = HashMap::new();
        crate::walk::walk_program(program, &mut |expr| {
            let ExprKind::Match { subject, arms } = &expr.kind else {
                return;
            };
            let simple = match &subject.kind {
                ExprKind::Identifier(name) => !arms.iter().any(|arm| binds(&arm.pattern, name)),
                ExprKind::Number(_) | ExprKind::String(_) | ExprKind::Bool(_) | ExprKind::Null => {
                    true
                }
                _ => false,
            };
            plans.insert(
                subject.id,
                MatchPlan {
                    subject: (!simple).then(|| {
                        TypedExpr::synthetic_with_type(
                            ExprKind::Identifier(format!("$match{}", subject.id.0)),
                            subject.ty.clone(),
                            subject.span,
                        )
                    }),
                    scoped_arms: arms.iter().any(|arm| arm.guard.is_some()),
                },
            );
        });
        Self { plans }
    }

    pub fn plan(&self, subject: ExprId) -> Option<&MatchPlan> {
        self.plans.get(&subject)
    }
}

fn binds(pattern: &Pattern, name: &str) -> bool {
    match &pattern.kind {
        PatternKind::Binding(binding) => binding == name,
        PatternKind::Variant { fields, .. } => fields.entries().any(|(_, _, pat)| binds(pat, name)),
        PatternKind::Record { fields } => fields.iter().any(|(_, pat)| binds(pat, name)),
        PatternKind::Tuple(patterns) => patterns.iter().any(|pat| binds(pat, name)),
        PatternKind::Array { elements, rest } => {
            rest.as_deref() == Some(name) || elements.iter().any(|pat| binds(pat, name))
        }
        PatternKind::StringPattern { segments } => segments.iter().any(
            |segment| matches!(segment, StringPatternSegment::Capture(binding) if binding == name),
        ),
        PatternKind::Wildcard | PatternKind::Literal(_) | PatternKind::Range { .. } => false,
    }
}
