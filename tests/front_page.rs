// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! The front page agrees with the repository: its links lead somewhere, its badges state what `Cargo.toml` says, and the
//! changelog has an entry for the version.

use std::path::Path;

const README: &str = include_str!("../README.md");

/// The README without its code blocks.
fn prose() -> String {
    README.split("```").step_by(2).collect()
}

/// The targets of Markdown links, and of `src` and `srcset` in HTML.
fn targets(text: &str) -> Vec<&str> {
    [("](", ')'), ("src=\"", '"'), ("srcset=\"", '"')]
        .iter()
        .flat_map(|(open, close)| {
            text.split(open)
                .skip(1)
                .filter_map(|rest| rest.split(*close).next())
        })
        .collect()
}

/// The anchor GitHub gives a heading.
fn anchor(heading: &str) -> String {
    heading
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

#[test]
fn links_lead_to_a_heading_or_a_file() {
    let prose = prose();
    let anchors: Vec<String> = prose
        .lines()
        .filter(|line| line.starts_with('#'))
        .map(|line| anchor(line.trim_start_matches('#').trim()))
        .collect();
    let targets = targets(&prose);
    for known in [
        "https://raw.githubusercontent.com/lichtsinn/ageris-rs/main/logo/ageris-logo-tagline-dark.svg",
        "https://raw.githubusercontent.com/lichtsinn/ageris-rs/main/logo/ageris-logo-tagline-light.svg",
        "https://github.com/lichtsinn/ageris-rs/blob/main/examples/quickstart.rs",
    ] {
        assert!(targets.contains(&known), "no link to {known}");
    }
    for target in targets {
        if let Some(name) = target.strip_prefix('#') {
            assert!(
                anchors.iter().any(|anchor| anchor == name),
                "no heading for #{name}"
            );
        } else {
            // Rustdoc and crates.io show the README away from the repository, so a relative path leads nowhere.
            assert!(target.starts_with("https://"), "{target} is not absolute");
            if let Some(file) = in_repository(target) {
                let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
                assert!(path.is_file(), "no file {file}");
            }
        }
    }
}

/// The path inside this repository that an absolute link names, if it names one.
fn in_repository(target: &str) -> Option<&str> {
    [
        "https://github.com/lichtsinn/ageris-rs/blob/main/",
        "https://raw.githubusercontent.com/lichtsinn/ageris-rs/main/",
    ]
    .iter()
    .find_map(|prefix| target.strip_prefix(prefix))
}

#[test]
fn docs_rs_builds_every_feature() {
    let manifest = include_str!("../Cargo.toml");
    assert!(manifest.contains("[package.metadata.docs.rs]\nall-features = true"));
}

#[test]
fn the_description_names_flags_configuration_and_policies() {
    assert_eq!(
        env!("CARGO_PKG_DESCRIPTION"),
        "Feature flags, configuration and policies from Ageris JSON files, evaluated locally with the same answers as Ageris for Java"
    );
}

#[test]
fn the_crate_can_be_published() {
    let manifest = include_str!("../Cargo.toml");
    assert!(
        !manifest
            .lines()
            .any(|line| line.trim() == "publish = false"),
        "Cargo.toml still says publish = false"
    );
}

#[test]
fn badges_state_what_cargo_toml_says() {
    let msrv = env!("CARGO_PKG_RUST_VERSION");
    assert!(README.contains(&format!("badge/MSRV-{msrv}-blue")));
    assert!(README.contains(&format!("Rust {msrv} or later")));
    // shields.io writes a hyphen as two.
    let license = env!("CARGO_PKG_LICENSE").replace('-', "--");
    assert!(README.contains(&format!("badge/license-{license}-blue")));
}

#[test]
fn the_readme_installs_from_crates_io() {
    let minor = format!(
        "{}.{}",
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR")
    );
    assert!(README.contains(&format!("ageris = \"{minor}\"")));
    assert!(README.contains(&format!(
        "ageris = {{ version = \"{minor}\", features = [\"http\"] }}"
    )));
    assert!(!README.contains("not on crates.io"));
    assert!(!README.contains("git = \"https://github.com/lichtsinn/ageris-rs\""));
}

#[test]
fn the_changelog_has_a_dated_entry_for_this_version() {
    let heading = format!("\n## {} (", env!("CARGO_PKG_VERSION"));
    let changelog = include_str!("../CHANGELOG.md");
    let (_, after) = changelog
        .split_once(&heading)
        .expect("an entry for this version");
    let date = after.split(')').next().unwrap();
    let shape: Vec<bool> = date.chars().map(|c| c.is_ascii_digit()).collect();
    assert!(
        date.len() == 10
            && date.chars().nth(4) == Some('-')
            && date.chars().nth(7) == Some('-')
            && shape
                .iter()
                .enumerate()
                .all(|(index, digit)| *digit || index == 4 || index == 7),
        "the heading of this version has no date such as 2026-12-21: {date:?}"
    );
}

#[test]
fn listener_handles_are_a_breaking_change_with_their_fix() {
    // Pinned to the version that introduced the handles: later versions have entries of their own.
    let changelog = include_str!("../CHANGELOG.md");
    let entry = changelog
        .split("\n## ")
        .find(|entry| entry.starts_with("0.1.2 ("))
        .expect("an entry for 0.1.2");
    let (breaking, _) = entry
        .split_once("Other changes:")
        .expect("an entry with a list of other changes");
    assert!(breaking.contains("Breaking changes:"));
    assert!(breaking.contains("flags.on_update(listener).keep();"));
}
