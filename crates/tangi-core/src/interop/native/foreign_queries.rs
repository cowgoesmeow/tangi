use super::*;

#[test]
fn identical_queries_reuse_revision_and_retire_edited_queries() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("query.ts");
    let mut project = Project::open(dir.path()).unwrap();
    let first = project
        .snapshot(&file, "export const value = { id: 1 };")
        .unwrap()
        .id;
    let retained = Arc::downgrade(project.current.as_ref().unwrap());
    let warm = project
        .snapshot(&file, "export const value = { id: 1 };")
        .unwrap()
        .id;
    assert_eq!(
        first, warm,
        "unchanged queries should not allocate another revision"
    );
    for i in 0..24 {
        let source = format!("export const value = {{ id: {i}, name: 'row' }};");
        let snapshot = project.snapshot(&file, &source).unwrap();
        assert!(snapshot.diagnostics().unwrap().is_empty());
        drop(snapshot);
        assert_eq!(
            Arc::strong_count(project.current.as_ref().unwrap()),
            1,
            "project must not retain an edit history"
        );
    }
    assert!(
        retained.upgrade().is_none(),
        "unreferenced checker revisions must be released"
    );
}

#[test]
fn retained_foreign_reference_keeps_only_its_own_revision() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("query.ts");
    let mut project = Project::open(dir.path()).unwrap();
    let source = "export const value = { id: 1 };";
    let snapshot = project.snapshot(&file, source).unwrap();
    let reference = snapshot
        .type_at(source.find("value").unwrap())
        .unwrap()
        .reference()
        .unwrap();
    let retained = Arc::downgrade(snapshot.revision.as_ref().unwrap());
    drop(snapshot);
    project
        .snapshot(&file, "export const value = { title: 'new' };")
        .unwrap();
    assert!(
        retained.upgrade().is_some(),
        "editor evidence must keep its allocating revision alive"
    );
    drop(reference);
    assert!(
        retained.upgrade().is_none(),
        "releasing editor evidence must release its old revision"
    );
}
