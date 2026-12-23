// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! The provider: lookups of the OpenFeature SDK, answered by Ageris.

use std::sync::Arc;
use std::thread;
use std::time::Duration;

use ageris::{
    Ageris, ConfigManager, Error, Evaluation, FeatureFlagManager, Loader, Reason, Status,
};
use async_trait::async_trait;
use open_feature::provider::{
    FeatureProvider, ProviderMetadata, ProviderStatus, ResolutionDetails,
};
use open_feature::{
    EvaluationContext, EvaluationError, EvaluationErrorCode, EvaluationReason, EvaluationResult,
    StructValue,
};
use serde_json::Value as Json;
use tokio::sync::oneshot;

use crate::context::to_ageris;
use crate::values::{Unfit, json_type, to_struct};

const NAME: &str = "Ageris";

/// The context type of the targeting key, unless the builder was told otherwise.
const DEFAULT_KEY_TYPE: &str = "user";

/// How long `initialize` waits for the first attempt to load, unless the builder was told otherwise.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// Lets an application use Ageris through the OpenFeature API. Boolean lookups are answered from the feature flags, and
/// text, number and object lookups from the JSON configs.
///
/// The configs are read untyped, so give the provider a [`ConfigManager`] in which no type is registered.
///
/// With a [loader](AgerisProviderBuilder::loader), the provider starts it when the SDK initializes the provider, and
/// dropping the provider ends it. Without one it starts and stops nothing.
#[derive(Debug)]
pub struct AgerisProvider {
    metadata: ProviderMetadata,
    flags: FeatureFlagManager,
    configs: ConfigManager,
    key_type: String,
    timeout: Duration,
    /// Whether the provider was given a loader to start.
    loads: bool,
    /// The loader, until `initialize` starts it.
    pending: Option<Ageris>,
    /// The started loader. Dropping it ends the refresh.
    loader: Option<Arc<Loader>>,
    initialized: bool,
}

/// The settings of an [`AgerisProvider`].
#[derive(Debug)]
#[must_use = "a builder does nothing until it is built"]
pub struct AgerisProviderBuilder {
    flags: FeatureFlagManager,
    configs: ConfigManager,
    key_type: String,
    timeout: Duration,
    ageris: Option<Ageris>,
}

impl AgerisProvider {
    /// A provider that answers from `flags` and `configs`, with the default settings. The application keeps the two up
    /// to date.
    pub fn new(flags: FeatureFlagManager, configs: ConfigManager) -> Self {
        Self::builder(flags, configs).build()
    }

    /// The settings of a provider that answers from `flags` and `configs`.
    pub fn builder(flags: FeatureFlagManager, configs: ConfigManager) -> AgerisProviderBuilder {
        AgerisProviderBuilder {
            flags,
            configs,
            key_type: DEFAULT_KEY_TYPE.to_owned(),
            timeout: DEFAULT_TIMEOUT,
            ageris: None,
        }
    }

    /// Starts the loader and waits for its first attempt. A failure is logged, since the SDK gives a provider no way to
    /// report it.
    async fn start(&mut self, ageris: Ageris) {
        let waited = match ageris.start() {
            Ok(loader) => {
                let loader = Arc::new(loader);
                self.loader = Some(Arc::clone(&loader));
                first_attempt(loader, self.timeout).await
            }
            Err(error) => Err(error),
        };
        let statuses = [self.flags.status(), self.configs.status()];
        if statuses.iter().all(|status| *status == Status::Loaded) {
            return;
        }
        let failures: Vec<String> = statuses
            .iter()
            .filter(|status| {
                matches!(
                    status,
                    Status::NotLoaded { error: Some(_) } | Status::Stale { .. }
                )
            })
            .map(Status::to_string)
            .collect();
        let why = match waited {
            _ if !failures.is_empty() => failures.join("; "),
            Err(error) => error.to_string(),
            Ok(()) => "the loader does not load the provider's managers".to_owned(),
        };
        log::error!(target: "ageris", "{}", failed_start(&why, self.loader.is_some()));
    }

    /// The JSON of the config `key` for the caller, and why it is that one.
    fn config(
        &self,
        key: &str,
        caller: &EvaluationContext,
    ) -> EvaluationResult<Evaluation<Arc<Json>>> {
        let context = to_ageris(caller, &self.key_type);
        match self.configs.evaluate::<Json>(key, &context) {
            Ok(evaluation) if evaluation.reason() != Reason::NotFound => Ok(evaluation),
            Ok(_) | Err(Error::NotFound(_)) => Err(not_found("JSON config", key)),
            Err(Error::WrongType { .. }) => Err(error(
                EvaluationErrorCode::TypeMismatch,
                format!(
                    "JSON config {key} is registered with a type of its own; give the provider a ConfigManager in \
                     which nothing is registered"
                ),
            )),
            Err(other) => Err(error(
                EvaluationErrorCode::General(other.to_string()),
                other.to_string(),
            )),
        }
    }

    /// The config `key` as `read` reads it; `wanted` names what `read` accepts.
    fn scalar<T>(
        &self,
        key: &str,
        caller: &EvaluationContext,
        wanted: &str,
        read: impl FnOnce(&Json) -> Option<T>,
    ) -> EvaluationResult<ResolutionDetails<T>> {
        let evaluation = self.config(key, caller)?;
        let json = evaluation.value();
        let value = read(json).ok_or_else(|| mismatch(key, wanted, json))?;
        Ok(found(value, evaluation.reason()))
    }
}

impl AgerisProviderBuilder {
    /// The context type the targeting key of a caller is put under; `user` unless set.
    pub fn targeting_key_type(mut self, key_type: impl Into<String>) -> Self {
        self.key_type = key_type.into();
        self
    }

    /// The loader of the two managers, not started yet: the provider starts it, and dropping the provider ends it.
    pub fn loader(mut self, ageris: Ageris) -> Self {
        self.ageris = Some(ageris);
        self
    }

    /// How long initialization waits for the first attempt to load; 30 seconds unless set. An attempt that fails ends
    /// the wait at once.
    pub fn first_load_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// The provider.
    pub fn build(self) -> AgerisProvider {
        AgerisProvider {
            metadata: ProviderMetadata::new(NAME),
            flags: self.flags,
            configs: self.configs,
            key_type: self.key_type,
            timeout: self.timeout,
            loads: self.ageris.is_some(),
            pending: self.ageris,
            loader: None,
            initialized: false,
        }
    }
}

#[async_trait]
impl FeatureProvider for AgerisProvider {
    async fn initialize(&mut self, _: &EvaluationContext) {
        if let Some(ageris) = self.pending.take() {
            self.start(ageris).await;
        }
        self.initialized = true;
    }

    /// Read from the managers on each call.
    fn status(&self) -> ProviderStatus {
        let statuses = [self.flags.status(), self.configs.status()];
        if !self.initialized {
            ProviderStatus::NotReady
        } else if self.loads
            && statuses
                .iter()
                .any(|status| matches!(status, Status::NotLoaded { .. }))
        {
            // Before stale: as in Java, a provider is not stale while one of its files has never loaded.
            ProviderStatus::Error
        } else if statuses
            .iter()
            .any(|status| matches!(status, Status::Stale { .. }))
        {
            ProviderStatus::STALE
        } else {
            ProviderStatus::Ready
        }
    }

    fn metadata(&self) -> &ProviderMetadata {
        &self.metadata
    }

    async fn resolve_bool_value(
        &self,
        flag_key: &str,
        evaluation_context: &EvaluationContext,
    ) -> EvaluationResult<ResolutionDetails<bool>> {
        let context = to_ageris(evaluation_context, &self.key_type);
        let evaluation = self.flags.evaluate(flag_key, &context);
        if evaluation.reason() == Reason::NotFound {
            return Err(not_found("feature flag", flag_key));
        }
        Ok(found(*evaluation.value(), evaluation.reason()))
    }

    async fn resolve_int_value(
        &self,
        flag_key: &str,
        evaluation_context: &EvaluationContext,
    ) -> EvaluationResult<ResolutionDetails<i64>> {
        self.scalar(flag_key, evaluation_context, "a whole number", Json::as_i64)
    }

    async fn resolve_float_value(
        &self,
        flag_key: &str,
        evaluation_context: &EvaluationContext,
    ) -> EvaluationResult<ResolutionDetails<f64>> {
        self.scalar(flag_key, evaluation_context, "a number", Json::as_f64)
    }

    async fn resolve_string_value(
        &self,
        flag_key: &str,
        evaluation_context: &EvaluationContext,
    ) -> EvaluationResult<ResolutionDetails<String>> {
        self.scalar(flag_key, evaluation_context, "a text", |json| {
            json.as_str().map(str::to_owned)
        })
    }

    async fn resolve_struct_value(
        &self,
        flag_key: &str,
        evaluation_context: &EvaluationContext,
    ) -> EvaluationResult<ResolutionDetails<StructValue>> {
        let evaluation = self.config(flag_key, evaluation_context)?;
        match to_struct(evaluation.value()) {
            Ok(value) => Ok(found(value, evaluation.reason())),
            Err(Unfit::NotAnObject) => Err(mismatch(flag_key, "an object", evaluation.value())),
            Err(Unfit::NullInList) => Err(error(
                EvaluationErrorCode::TypeMismatch,
                format!(
                    "JSON config {flag_key} has a null inside a list, which an OpenFeature value cannot hold"
                ),
            )),
        }
    }
}

/// What is logged for a start that failed; `running` says whether there is a loader that will try again.
fn failed_start(why: &str, running: bool) -> String {
    let next = if running {
        "; the loader keeps trying"
    } else {
        ""
    };
    format!("OpenFeature provider: {why}{next}")
}

/// Waits for the first attempt on a thread of its own, so that the runtime of the caller, if it has one, keeps running.
async fn first_attempt(loader: Arc<Loader>, timeout: Duration) -> Result<(), Error> {
    let (tell, told) = oneshot::channel();
    thread::Builder::new()
        .name("ageris-openfeature-init".to_owned())
        .spawn(move || {
            let attempted = loader.await_first_attempt(timeout);
            // Before the answer, so that the provider holds the loader alone once the wait is over.
            drop(loader);
            // Nobody listens any more when the initialization was canceled.
            let _ = tell.send(attempted);
        })
        .map_err(|error| {
            Error::Thread(format!(
                "cannot start the thread that waits for the first load: {error}"
            ))
        })?;
    told.await.unwrap_or_else(|_| {
        Err(Error::Thread(
            "the thread that waits for the first load ended without an answer".to_owned(),
        ))
    })
}

fn found<T>(value: T, reason: Reason) -> ResolutionDetails<T> {
    let reason = match reason {
        Reason::Static => EvaluationReason::Static,
        Reason::Default => EvaluationReason::Default,
        _ => EvaluationReason::TargetingMatch,
    };
    ResolutionDetails::builder()
        .value(value)
        .reason(reason)
        .build()
}

fn error(code: EvaluationErrorCode, message: String) -> EvaluationError {
    EvaluationError::builder()
        .code(code)
        .message(message)
        .build()
}

fn not_found(what: &str, key: &str) -> EvaluationError {
    error(
        EvaluationErrorCode::FlagNotFound,
        format!("No {what} named {key}"),
    )
}

/// Without the value itself: a message ends up in logs and telemetry, and the value may be the caller's own.
fn mismatch(key: &str, wanted: &str, json: &Json) -> EvaluationError {
    error(
        EvaluationErrorCode::TypeMismatch,
        format!(
            "JSON config {key} is not {wanted} but of the JSON type {}",
            json_type(json)
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::failed_start;

    // A loader that cannot be started cannot be had in a test: it takes an operating system out of threads.
    #[test]
    fn only_a_running_loader_is_said_to_keep_trying() {
        assert_eq!(
            failed_start("gone", true),
            "OpenFeature provider: gone; the loader keeps trying"
        );
        assert_eq!(failed_start("gone", false), "OpenFeature provider: gone");
    }
}
