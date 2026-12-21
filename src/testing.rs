// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! Managers for tests, built from a JSON string or from values, with no files and no background thread.

use std::sync::Arc;

use crate::feature_flags::Flag;
use crate::{ConfigManager, Error, FeatureFlagManager};

/// Feature flags and configs for tests, loaded from a JSON string or set in code. Nothing refreshes them.
///
/// The managers count as loaded from the start. Every call that loads, sets or removes entries calls their update
/// listeners, on the calling thread and even when nothing changed by it. A load that fails calls none.
///
/// Clones share the same flags and configs.
#[derive(Debug, Clone)]
pub struct InMemory {
    flags: FeatureFlagManager,
    configs: ConfigManager,
}

impl Default for InMemory {
    fn default() -> Self {
        let memory = Self {
            flags: FeatureFlagManager::default(),
            configs: ConfigManager::default(),
        };
        memory.flags.watch().loaded();
        memory.configs.watch().loaded();
        memory
    }
}

impl InMemory {
    /// Holds no flags and no configs yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// A manager that answers from the flags of this object; it sees every later change.
    pub fn feature_flags(&self) -> FeatureFlagManager {
        self.flags.clone()
    }

    /// Replaces all flags with those of `json`, the content of a feature flag file. On an error the flags stay as they
    /// were.
    ///
    /// # Errors
    ///
    /// [`Error::Json`] if `json` is not valid JSON, or has an unpaired surrogate escape in a text that is read, and
    /// [`Error::Format`] if it is not a valid Ageris file or exceeds Jackson's limits.
    pub fn load_feature_flags(&self, json: &str) -> Result<(), Error> {
        self.flags.load(json)?;
        self.flags_updated();
        Ok(())
    }

    /// A manager that answers from the configs of this object; it sees every later change. Register types on it before
    /// loading.
    pub fn configs(&self) -> ConfigManager {
        self.configs.clone()
    }

    /// Replaces all configs with those of `json`, the content of a config file. On an error the configs stay as they
    /// were.
    ///
    /// # Errors
    ///
    /// The errors of [`load_feature_flags`](Self::load_feature_flags), and [`Error::Format`] for a value that does not
    /// fit the type registered for its config, or a number `serde_json` cannot hold as Java does.
    pub fn load_configs(&self, json: &str) -> Result<(), Error> {
        self.configs.load(json)?;
        self.configs_updated();
        Ok(())
    }

    /// Sets the config `key` to `value` for every context, keeping the other configs.
    ///
    /// # Errors
    ///
    /// [`Error::AlreadyRegistered`] if `key` is registered with another type than `T`.
    pub fn set_config<T: Send + Sync + 'static>(
        &self,
        key: impl Into<String>,
        value: T,
    ) -> Result<&Self, Error> {
        self.configs.set(key.into(), value)?;
        self.configs_updated();
        Ok(self)
    }

    /// Removes the config `key`, which then answers as a config the file does not define: [`Error::NotFound`] for a
    /// type, an empty object for a [`serde_json::Value`].
    pub fn remove_config(&self, key: &str) -> &Self {
        self.configs.remove(key);
        self.configs_updated();
        self
    }

    /// Sets the flag `name` to `active` for every context, keeping the other flags.
    pub fn set_flag(&self, name: impl Into<String>, active: bool) -> &Self {
        let name = name.into();
        let flag = Arc::new(Flag::fixed(&name, active));
        self.flags.change(|flags| {
            flags.flags.insert(name.clone(), Some(Arc::clone(&flag)));
        });
        self.flags_updated();
        self
    }

    /// Removes the flag `name`, which is then unknown: it answers the caller's default.
    pub fn remove_flag(&self, name: &str) -> &Self {
        self.flags.change(|flags| {
            flags.flags.remove(name);
        });
        self.flags_updated();
        self
    }

    fn flags_updated(&self) {
        self.flags.watch().updated(self.flags.names());
    }

    fn configs_updated(&self) {
        self.configs.watch().updated(self.configs.names());
    }
}
