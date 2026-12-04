//! One product version, declared once per surface.
//!
//! `release.yml` refuses a tag whose version does not equal `Cargo.toml`'s, the binary and the panel
//! report that version to an operator, and the release notes name it in their heading and in every
//! published artifact. A bump that lands in one file and not the others either fails at tag time or
//! ships artifacts whose names, metadata and notes disagree — so these checks fail the same way.

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The `[package]` version, which is the first `version = "…"` line in the manifest.
fn manifest_version() -> String {
    let manifest = include_str!("../Cargo.toml");
    let line = manifest
        .lines()
        .find(|line| line.starts_with("version = \""))
        .expect("Cargo.toml names a package version");
    line.trim_start_matches("version = \"")
        .trim_end_matches('"')
        .to_string()
}

/// The six files the release workflow stages, then the two it derives from them.
fn published_artifacts() -> [String; 8] {
    let tag = format!("v{VERSION}");
    [
        format!("baft-tunnel-{tag}-linux-x86_64"),
        format!("baft-tunnel-{tag}-linux-x86_64.tar.gz"),
        format!("baft-engine-{tag}-linux-amd64"),
        format!("baft-engine-{tag}-licenses.tar.gz"),
        format!("engine-manifest-{tag}.json"),
        format!("baft-tunnel-{tag}.sbom.cdx.json"),
        "SHA256SUMS".to_string(),
        "SHA256SUMS.cosign.bundle".to_string(),
    ]
}

#[test]
fn the_crate_panel_and_release_notes_name_one_version() {
    assert_eq!(
        manifest_version(),
        VERSION,
        "Cargo.toml and CARGO_PKG_VERSION"
    );

    let panel: serde_json::Value =
        serde_json::from_str(include_str!("../panel-react/package.json"))
            .expect("panel-react/package.json parses");
    assert_eq!(
        panel["version"], VERSION,
        "panel-react/package.json version"
    );

    let lock: serde_json::Value =
        serde_json::from_str(include_str!("../panel-react/package-lock.json"))
            .expect("panel-react/package-lock.json parses");
    assert_eq!(
        lock["version"], VERSION,
        "panel lockfile's top-level version"
    );
    assert_eq!(
        lock["packages"][""]["version"], VERSION,
        "panel lockfile's root package version"
    );

    let notes = include_str!("../docs/RELEASE_NOTES_0.6.0.md");
    let heading = notes.lines().next().unwrap_or_default();
    assert!(
        heading.contains(&format!("v{VERSION}")),
        "the release notes heading names the version, got: {heading}"
    );
}

#[test]
fn the_notes_name_every_artifact_the_release_workflow_publishes() {
    let workflow = include_str!("../.github/workflows/release.yml");
    assert!(
        workflow.contains(r#"[[ "$(find dist -mindepth 1 | wc -l)" == 6 ]]"#),
        "the release workflow stages exactly six files; update this test and the notes together"
    );

    let notes = include_str!("../docs/RELEASE_NOTES_0.6.0.md");
    let tag = format!("v{VERSION}");
    for artifact in published_artifacts() {
        assert!(
            notes.contains(&artifact),
            "the release notes must name the published artifact {artifact}"
        );
        // Staged names carry the workflow's tag variable, so match the template shape as well.
        let template = artifact.replace(&tag, "${TAG}");
        let lowercase = template.replace("${TAG}", "${tag}");
        assert!(
            workflow.contains(&template) || workflow.contains(&lowercase),
            "the release workflow must stage {artifact}"
        );
    }
}
