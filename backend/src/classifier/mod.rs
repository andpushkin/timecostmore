//! AI classification: decides whether an `ai`-policy message is shown.

use crate::model::IncomingMessage;
use futures::future::BoxFuture;
pub mod claude;

use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub show: bool,
    pub reason: String,
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum ClassifyError {
    #[error("http error: {0}")]
    Http(String),
    #[error("model refused to classify")]
    Refused,
    #[error("unexpected response: {0}")]
    BadResponse(String),
    #[error("AI filter disabled: {0}")]
    Disabled(String),
}

pub trait Classifier: Send + Sync {
    fn classify<'a>(
        &'a self,
        msg: &'a IncomingMessage,
        instructions: &'a str,
    ) -> BoxFuture<'a, Result<Decision, ClassifyError>>;
}

/// Returns the same result every time and counts calls.
/// Used in tests, and as the "disabled" classifier when no API key is configured
/// (with an `Err`, so every `ai` message fails open).
pub struct Fixed {
    result: Result<Decision, ClassifyError>,
    calls: AtomicUsize,
    last_instructions: std::sync::Mutex<Option<String>>,
}

impl Fixed {
    pub fn new(result: Result<Decision, ClassifyError>) -> Self {
        Self { result, calls: AtomicUsize::new(0), last_instructions: Default::default() }
    }
    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
    /// The instructions of the latest call.
    pub fn instructions(&self) -> Option<String> {
        self.last_instructions.lock().unwrap().clone()
    }
}

impl Classifier for Fixed {
    fn classify<'a>(&'a self, _: &'a IncomingMessage, instructions: &'a str) -> BoxFuture<'a, Result<Decision, ClassifyError>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        *self.last_instructions.lock().unwrap() = Some(instructions.to_owned());
        let r = self.result.clone();
        Box::pin(async move { r })
    }
}
