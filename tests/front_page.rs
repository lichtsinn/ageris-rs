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
        "logo/ageris-logo-tagline-dark.svg",
        "logo/ageris-logo-tagline-light.svg",
        "examples/quickstart.rs",
    ] {
        assert!(targets.contains(&known), "no link to {known}");
    }
    for target in targets {
        if let Some(name) = target.strip_prefix('#') {
            assert!(
                anchors.iter().any(|anchor| anchor == name),
                "no heading for #{name}"
            );
        } else if !target.starts_with("https://") {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(target);
            assert!(path.is_file(), "no file {target}");
        }
    }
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
fn the_changelog_has_an_entry_for_this_version() {
    let heading = format!("\n## {}", env!("CARGO_PKG_VERSION"));
    assert!(include_str!("../CHANGELOG.md").contains(&heading));
}
