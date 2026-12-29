#[test]
fn memory_primitive_types_share_storage_across_64_open_snapshots() {
    let (_dir, uri) = scheduling_project();
    let source: String = (0..32)
        .map(|index| format!("export fn f{index}(x: number): number {{ x + {index} }}\n"))
        .collect();
    let source: Arc<str> = Arc::from(source);
    let baseline = analyse::analyse_module(&source, ModuleInputs::default());
    let mut baseline_types = Vec::new();
    tangi_core::walk::walk_program(&baseline.program, &mut |expr| {
        baseline_types.push(expr.ty.clone());
    });
    let baseline_allocations: HashSet<_> = baseline_types
        .iter()
        .filter(|ty| matches!(&***ty, Type::Number))
        .map(Arc::as_ptr)
        .collect();
    assert!(baseline_allocations.len() > 32);

    let mut cache = None;
    let mut snapshots = Vec::new();
    let mut allocations = HashSet::new();
    for _ in 0..64 {
        let (document, diagnostics) =
            TangiLsp::analyse_document(&mut cache, &HashMap::new(), &uri, &source, 1, || false)
                .unwrap();
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let mut types = Vec::new();
        tangi_core::walk::walk_program(document.typed_program.as_ref().unwrap(), &mut |expr| {
            types.push(expr.ty.clone());
            if matches!(&*expr.ty, Type::Number) {
                allocations.insert(Arc::as_ptr(&expr.ty));
            }
        });
        assert_eq!(types, baseline_types);
        let offset = source.rfind("x + 31").unwrap();
        assert_eq!(
            document.references.definition_at_offset(offset),
            baseline.references.definition_at_offset(offset),
        );
        assert_eq!(
            find_expr_type_at_offset(document.typed_program.as_ref().unwrap(), offset)
                .unwrap()
                .1,
            Type::Number
        );
        snapshots.push(document);
    }
    assert_eq!(allocations.len(), 1);
    let bytes = std::mem::size_of::<Type>() + 2 * std::mem::size_of::<usize>();
    eprintln!(
        "64 x 32-function snapshots: primitive Arc payload lower bound {} -> {} bytes (not RSS)",
        baseline_allocations.len() * 64 * bytes,
        bytes
    );
}

#[test]
fn memory_type_sharing_does_not_intern_inference_or_compound_types() {
    let mut program = analyse::analyse_module(
        "fn identity<T>(value: T): T { value }\nconst values = [identity(1)]",
        ModuleInputs::default(),
    )
    .program;
    let mut compounds = Vec::new();
    tangi_core::walk::walk_program(&program, &mut |expr| {
        if matches!(
            &*expr.ty,
            Type::Var(_) | Type::Function { .. } | Type::Array(_)
        ) {
            compounds.push(expr.ty.clone());
        }
    });
    assert!(!compounds.is_empty());
    share_primitive_expression_types(&mut program);
    let mut index = 0;
    tangi_core::walk::walk_program(&program, &mut |expr| {
        if matches!(
            &*expr.ty,
            Type::Var(_) | Type::Function { .. } | Type::Array(_)
        ) {
            assert!(Arc::ptr_eq(&compounds[index], &expr.ty));
            index += 1;
        }
    });
}
