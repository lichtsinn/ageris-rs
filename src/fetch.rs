// Copyright 2018 Medallia, Inc.
// Modifications copyright 2026 Mario Lichtsinn; this file differs from the version
// released by Medallia, Inc. See NOTICE.
// SPDX-License-Identifier: Apache-2.0

//! Where files come from: the trait a loader reads through, and the one for the file system.

use std::fs;
use std::path::PathBuf;

use crate::Error;

/// Fetches the content of files for the loader.
///
/// The loader calls [`fetch`](Self::fetch) on its own thread, for one file at a time, on every refresh. The next
/// refresh of every manager waits for it, and so does shutting the loader down, so it should give up after a time of
/// its own. An error, or a panic, counts as a failed refresh: the manager keeps what it has and reports
/// [`Error::Fetch`] or the error returned in its status.
pub trait Fetcher: Send + Sync + 'static {
    /// The content of `file`, as it is now. Return [`Error::Fetch`] if it cannot be had; an empty content is an
    /// invalid file, not a missing one.
    fn fetch(&self, file: &str) -> Result<String, Error>;
}

/// Reads files below a directory.
///
/// A file name means the same with and without a leading slash. Each refresh opens the file again, so a file or a
/// symbolic link that was replaced is picked up, as in a mounted Kubernetes ConfigMap. Files are read as UTF-8;
/// bytes that are not valid UTF-8 become U+FFFD, as in Java.
#[derive(Debug, Clone)]
pub struct FileFetcher {
    base: PathBuf,
}

impl FileFetcher {
    /// Reads files below the directory `base`.
    pub fn new(base: impl Into<PathBuf>) -> Self {
        Self { base: base.into() }
    }
}

impl Fetcher for FileFetcher {
    fn fetch(&self, file: &str) -> Result<String, Error> {
        // Joined with its leading slash, the name would replace the base.
        let path = self.base.join(file.trim_start_matches('/'));
        let bytes = fs::read(&path)
            .map_err(|error| Error::Fetch(format!("Cannot read {}: {error}", path.display())))?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}
