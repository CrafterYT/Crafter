//! The error taxonomy (build spec, section 25.1).

use serde::{Deserialize, Serialize};

pub type Result<T, E = CrafterError> = std::result::Result<T, E>;

/// What kind of failure happened. Handling is chosen by class, never by message text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ErrorClass {
    AgentFailure,
    ProviderFailure,
    AuthenticationFailure,
    PermissionDenied,
    TaskTimeout,
    ResourceExhausted,
    InvalidOutput,
    LoopDetected,
    DependencyFailure,
    ConnectionFailure,
    ApplicationFailure,
}

impl ErrorClass {
    /// Only provider failures may be retried without asking, and only when no
    /// consequential step ran since the last checkpoint.
    pub fn may_retry(self, consequential_since_checkpoint: bool) -> bool {
        self == Self::ProviderFailure && !consequential_since_checkpoint
    }
}

/// An error with a message written for the user.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct CrafterError {
    pub class: ErrorClass,
    pub message: String,
    #[source]
    pub source: Option<Box<dyn std::error::Error + Send + Sync>>,
}

impl CrafterError {
    pub fn new(class: ErrorClass, message: impl Into<String>) -> Self {
        Self {
            class,
            message: message.into(),
            source: None,
        }
    }

    /// A fault in Crafter itself or its environment.
    pub fn app(message: impl Into<String>) -> Self {
        Self::new(ErrorClass::ApplicationFailure, message)
    }

    pub fn with_source(
        mut self,
        source: impl Into<Box<dyn std::error::Error + Send + Sync>>,
    ) -> Self {
        self.source = Some(source.into());
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_provider_failures_retry_and_never_after_a_consequential_step() {
        assert!(ErrorClass::ProviderFailure.may_retry(false));
        assert!(!ErrorClass::ProviderFailure.may_retry(true));
        for class in [
            ErrorClass::AgentFailure,
            ErrorClass::AuthenticationFailure,
            ErrorClass::PermissionDenied,
            ErrorClass::ApplicationFailure,
        ] {
            assert!(!class.may_retry(false), "{class:?}");
        }
    }
}
