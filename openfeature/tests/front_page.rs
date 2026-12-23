// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! The front page of the crate agrees with the repository: its links lead somewhere, it states what `Cargo.toml` says,
//! the changelog has an entry for the version, and the example prints what it should.

use std::path::Path;
use std::process::Command;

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

#[test]
fn links_are_absolute_and_lead_to_a_file() {
    let prose = prose();
    let targets = targets(&prose);
    assert!(!targets.is_empty());
    for target in targets {
        // crates.io and rustdoc show the README away from the repository, so a relative path leads nowhere.
        assert!(target.starts_with("https://"), "{target} is not absolute");
        let file = [
            "https://github.com/lichtsinn/ageris-rs/blob/main/",
            "https://raw.githubusercontent.com/lichtsinn/ageris-rs/main/",
        ]
        .iter()
        .find_map(|prefix| target.strip_prefix(prefix));
        if let Some(file) = file {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(file);
            assert!(path.is_file(), "no file {file}");
        }
    }
}

#[test]
fn the_readme_says_how_to_use_the_crate() {
    let minor = format!(
        "{}.{}",
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR")
    );
    assert!(README.contains("logo/ageris-logo-tagline-light.svg"));
    assert!(README.contains(&format!("ageris-openfeature = \"{minor}\"")));
    let msrv = env!("CARGO_PKG_RUST_VERSION");
    assert!(README.contains(&format!("Rust {msrv} or later")));
    assert!(README.contains("\n## Differences from Java\n"));
}

/// The guard of `singleton_mut` is the write lock of the global API. A reader who keeps it in a variable blocks every
/// later use of that API, so neither the README nor the example does.
#[test]
fn the_global_api_is_not_kept_locked() {
    for text in [README, include_str!("../examples/openfeature.rs")] {
        assert!(text.contains("OpenFeature::singleton_mut()"));
        assert!(!text.contains("= OpenFeature::singleton_mut()"));
    }
}

/// An application that copies the start example learns of either file that did not load.
#[test]
fn the_start_example_checks_both_managers() {
    assert!(README.contains("[flags.status(), configs.status()]"));
}

#[test]
fn the_changelog_has_a_dated_entry_for_this_version() {
    let heading = format!("\n## {} (", env!("CARGO_PKG_VERSION"));
    let changelog = include_str!("../CHANGELOG.md");
    let (_, after) = changelog
        .split_once(&heading)
        .expect("an entry for this version");
    let date = after.split(')').next().unwrap();
    let shape: String = date
        .chars()
        .map(|c| if c.is_ascii_digit() { '9' } else { c })
        .collect();
    assert_eq!(shape, "9999-99-99", "{date}");
}

#[test]
fn the_example_runs() {
    let output = Command::new(env!("CARGO"))
        .args([
            "run",
            "--quiet",
            "-p",
            "ageris-openfeature",
            "--example",
            "openfeature",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "enable-international-welcome for joe in qa: true\n\
         Requests per second for joe in qa: 10\n"
    );
}
