// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! Reading files from disk, with the bytes turned into text as Java does it.

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use ageris::testing::InMemory;
use ageris::{Ageris, Context, Error, Fetcher, FileFetcher};

/// An empty directory of the test `name`.
fn directory(name: &str) -> PathBuf {
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("file_fetcher")
        .join(name);
    if directory.exists() {
        fs::remove_dir_all(&directory).unwrap();
    }
    fs::create_dir_all(&directory).unwrap();
    directory
}

#[test]
fn reads_a_file_below_the_base() {
    let base = directory("reads");
    fs::create_dir(base.join("team")).unwrap();
    fs::write(base.join("team/flags.json"), "content ü").unwrap();

    let content = FileFetcher::new(base).fetch("team/flags.json");

    assert_eq!(content.unwrap(), "content ü");
}

#[test]
fn leading_slash_means_the_same_file() {
    let base = directory("slash");
    fs::write(base.join("flags.json"), "content").unwrap();

    let content = FileFetcher::new(base).fetch("/flags.json");

    assert_eq!(content.unwrap(), "content");
}

#[test]
fn missing_file_is_an_error_naming_the_path() {
    let base = directory("missing");
    let path = base.join("flags.json");

    let refused = FileFetcher::new(base).fetch("flags.json").unwrap_err();

    assert!(matches!(refused, Error::Fetch(_)));
    let expected = format!("cannot read {}: ", path.display());
    assert!(refused.to_string().starts_with(&expected), "{refused}");
}

#[test]
fn invalid_utf8_is_replaced_as_java_does() {
    let base = directory("utf8");
    let bytes = b"{\"feature-flags\":{\"a\xff\":{\"value\":true}}}";
    fs::write(base.join("flags.json"), bytes).unwrap();

    let content = FileFetcher::new(base).fetch("flags.json").unwrap();

    let memory = InMemory::new();
    memory.load_feature_flags(&content).unwrap();
    let flags = memory.feature_flags();
    assert!(flags.is_active("a\u{FFFD}", &Context::new()));
}

#[test]
fn bom_is_refused_as_java_does() {
    let base = directory("bom");
    fs::write(base.join("flags.json"), "\u{FEFF}{\"feature-flags\":{}}").unwrap();

    let content = FileFetcher::new(base).fetch("flags.json").unwrap();

    let refused = InMemory::new().load_feature_flags(&content);
    assert!(matches!(refused, Err(Error::Json(_))), "{refused:?}");
}

/// The layout of a mounted Kubernetes ConfigMap, which switches to a new version by replacing the link `..data`.
#[cfg(unix)]
#[test]
fn reads_through_a_switched_symlink() {
    use std::os::unix::fs::symlink;

    let base = directory("configmap");
    for version in ["..v1", "..v2"] {
        fs::create_dir(base.join(version)).unwrap();
        fs::write(base.join(version).join("flags.json"), version).unwrap();
    }
    symlink("..v1", base.join("..data")).unwrap();
    symlink("..data/flags.json", base.join("flags.json")).unwrap();
    let fetcher = FileFetcher::new(&base);
    assert_eq!(fetcher.fetch("flags.json").unwrap(), "..v1");

    symlink("..v2", base.join("..data_tmp")).unwrap();
    fs::rename(base.join("..data_tmp"), base.join("..data")).unwrap();

    assert_eq!(fetcher.fetch("flags.json").unwrap(), "..v2");
}

/// Answers the name of the file it is asked for.
struct Echo;

impl Fetcher for Echo {
    fn fetch(&self, file: &str) -> Result<String, Error> {
        Ok(file.to_owned())
    }
}

#[test]
fn boxed_and_shared_fetchers_are_fetchers() {
    fn fetched(fetcher: impl Fetcher) -> Result<String, Error> {
        fetcher.fetch("a.json")
    }
    let boxed: Box<dyn Fetcher> = Box::new(Echo);
    let shared: Arc<dyn Fetcher> = Arc::new(Echo);
    assert_eq!(fetched(boxed), Ok("a.json".to_owned()));
    assert_eq!(fetched(Arc::clone(&shared)), Ok("a.json".to_owned()));
    assert_eq!(fetched(Arc::new(Echo)), Ok("a.json".to_owned()));
    assert!(Ageris::builder().fetcher(shared).build().is_ok());
}

#[test]
fn file_fetchers_of_one_directory_are_equal() {
    assert_eq!(FileFetcher::new("config"), FileFetcher::new("config"));
    assert_ne!(FileFetcher::new("config"), FileFetcher::new("other"));
    let set = HashSet::from([FileFetcher::new("config"), FileFetcher::new("config")]);
    assert_eq!(set.len(), 1);
}
