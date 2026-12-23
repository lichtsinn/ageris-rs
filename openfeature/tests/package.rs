// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! The package that goes to crates.io holds the sources and the files a reader of the package needs, and nothing else.

use std::process::Command;

/// The files at the top of the package, besides the sources.
const TOP_LEVEL: &[&str] = &[
    ".cargo_vcs_info.json",
    "CHANGELOG.md",
    "Cargo.lock",
    "Cargo.toml",
    "Cargo.toml.orig",
    "LICENSE",
    "README.md",
];

#[test]
fn package_holds_only_what_a_build_needs() {
    let output = Command::new(env!("CARGO"))
        .args([
            "package",
            "--list",
            "--allow-dirty",
            "-p",
            "ageris-openfeature",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let list = String::from_utf8(output.stdout).unwrap();
    let files: Vec<&str> = list.lines().collect();

    for file in &files {
        let wanted =
            TOP_LEVEL.contains(file) || (file.starts_with("src/") && file.ends_with(".rs"));
        assert!(
            wanted,
            "{file} is in the package, and a build does not need it"
        );
    }
    for file in ["src/lib.rs", "README.md", "CHANGELOG.md", "LICENSE"] {
        assert!(files.contains(&file), "{file} is missing from the package");
    }
}

#[test]
fn the_license_is_the_one_of_the_repository() {
    assert_eq!(
        include_str!("../LICENSE"),
        include_str!("../../LICENSE"),
        "the crate ships another license text than the repository"
    );
}
