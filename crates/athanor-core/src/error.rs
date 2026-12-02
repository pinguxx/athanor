use crate::reagent::ReagentError;

/// Top-level error enumeration for core Athanor operations.
#[derive(Debug, thiserror::Error, Clone, PartialEq)]
pub enum AthanorError {
    /// Errors originating from reagent execution or schema validation.
    #[error("Reagent error: {0}")]
    Reagent(#[from] ReagentError),

    /// Errors in context storage or state retrieval.
    #[error("Context error: {0}")]
    Context(String),

    /// Errors in Artificer creation or configuration.
    #[error("Artificer configuration error: {0}")]
    Artificer(String),

    /// General configuration or serialization error.
    #[error("Configuration error: {0}")]
    Config(String),

    /// Errors returned by an LLM provider or HTTP transport.
    #[error("Model provider error: {0}")]
    Provider(String),

    /// Agent exceeded its configured `max_steps` without producing a final answer.
    #[error("Agent exceeded maximum reasoning steps ({0})")]
    MaxStepsExceeded(usize),

    /// Execution was halted via cooperative cancellation.
    #[error("Execution cancelled")]
    Cancelled,
}
