use super::*;

#[test]
fn publication_handoff_tracks_owned_paths_and_preserves_protections() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let artifacts =
        |name: &str, value: &str| BTreeMap::from([(PathBuf::from(name), value.to_owned())]);
    let mut paths = [root.join("previous.js")].into_iter().collect();
    publish_excluding_tracked(
        root,
        Path::new(""),
        &artifacts("a.js", "one"),
        &[],
        Path::new(""),
        &mut paths,
    )?;
    assert_eq!(
        paths,
        [root.join("previous.js"), root.join("a.js")]
            .into_iter()
            .collect()
    );
    fs::remove_file(root.join("a.js"))?;
    publish_excluding_tracked(
        root,
        Path::new(""),
        &artifacts("a.js", "one"),
        &[],
        Path::new(""),
        &mut paths,
    )?;
    assert_eq!(fs::read_to_string(root.join("a.js"))?, "one");
    fs::write(root.join("a.js"), "tampered")?;
    let before_failure = paths.clone();
    assert!(
        publish_excluding_tracked(
            root,
            Path::new(""),
            &artifacts("a.js", "two"),
            &[],
            Path::new(""),
            &mut paths
        )
        .is_err()
    );
    assert_eq!(paths, before_failure);
    assert_eq!(fs::read_to_string(root.join("a.js"))?, "tampered");
    fs::write(root.join("a.js"), "one")?;
    publish_excluding_tracked(
        root,
        Path::new(""),
        &BTreeMap::new(),
        &[],
        Path::new(""),
        &mut paths,
    )?;
    assert_eq!(paths, before_failure);
    assert!(!root.join("a.js").exists());
    fs::write(root.join("unowned.js"), "mine")?;
    assert!(
        publish_excluding_tracked(
            root,
            Path::new(""),
            &artifacts("unowned.js", "two"),
            &[],
            Path::new(""),
            &mut paths
        )
        .is_err()
    );
    assert_eq!(paths, before_failure);
    Ok(())
}
