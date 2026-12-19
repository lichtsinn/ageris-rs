// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! Every Rust file of the repository begins with a copyright notice and the license.

use std::fs;
use std::path::{Path, PathBuf};

/// For files with no origin at Medallia.
const OWN: &[&str] = &[
    "// Copyright 2026 Mario Lichtsinn",
    "// SPDX-License-Identifier: Apache-2.0",
];

/// For files that port a Java file with Medallia's notice: that notice, and the license.
const PORTED: &[&str] = &[
    "// Copyright 2018 Medallia, Inc.",
    "// Modifications copyright 2026 Mario Lichtsinn; this file differs from the version",
    "// released by Medallia, Inc. See NOTICE.",
    "// SPDX-License-Identifier: Apache-2.0",
];

fn has_header(text: &str) -> bool {
    [OWN, PORTED]
        .iter()
        .any(|form| text.lines().take(form.len()).eq(form.iter().copied()))
}

/// The `.rs` files below `dir`, without hidden directories and without `target`.
fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy();
        if path.is_dir() {
            if !name.starts_with('.') && name != "target" {
                rust_files(&path, found);
            }
        } else if name.ends_with(".rs") {
            found.push(path);
        }
    }
}

#[test]
fn every_rust_file_has_the_header() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(root, &mut files);
    // A walk that finds nothing must not pass.
    for known in [
        "src/lib.rs",
        "tests/common/mod.rs",
        "examples/quickstart.rs",
    ] {
        assert!(files.contains(&root.join(known)), "{known} was not checked");
    }
    let missing: Vec<_> = files
        .iter()
        .filter(|file| !has_header(&fs::read_to_string(file).unwrap()))
        .collect();
    assert!(missing.is_empty(), "no license header in {missing:#?}");
}

#[test]
fn the_header_is_the_first_lines_in_one_of_two_forms() {
    for form in [OWN, PORTED] {
        let header = form.join("\n");
        assert!(has_header(&format!("{header}\n\n//! Docs.\n")));
        assert!(has_header(&form.join("\r\n")));
        assert!(!has_header(&format!("//! Docs.\n{header}\n")));
        assert!(!has_header(&header.replace("Apache-2.0", "MIT")));
        assert!(!has_header(&form[..form.len() - 1].join("\n")));
    }
    assert!(!has_header(""));
    // Medallia's copyright without the line on modifications.
    assert!(!has_header(&format!("{}\n{}", PORTED[0], OWN[1])));
}
