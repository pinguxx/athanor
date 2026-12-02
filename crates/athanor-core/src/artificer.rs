use serde_json::{json, Value};
use std::fmt;
use std::sync::Arc;
use std::time::Instant;

use crate::context::{AthanorContext, MessageRole, TokenUsage};
use crate::error::AthanorError;
use crate::provider::{CompletionRequest, ModelProvider, ToolDefinition};
use crate::reagent::{Reagent, ReagentError};

/// Final result returned by [`Artificer::run`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtificerResponse {
    /// Final assistant output produced after reasoning and tool execution.
    pub output: String,
    /// Number of model completion steps executed.
    pub steps: usize,
    /// Cumulative token usage recorded on the context after this run.
    pub usage: TokenUsage,
}

/// An autonomous reasoning loop executing over history, context, and reagents.
pub struct Artificer {
    /// Identifier or persona name of this Artificer.
    pub name: String,
    /// System instructions or prompting guidelines.
    pub instructions: String,
    /// Identifier of the target LLM model (e.g., "claude-3-5-sonnet", "gpt-4o").
    pub model: String,
    /// Available executable tools (Reagents) accessible to this Artificer.
    pub reagents: Vec<Arc<dyn Reagent>>,
    /// Maximum number of iterative reasoning steps before terminating.
    pub max_steps: usize,
}

impl fmt::Debug for Artificer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reagent_names: Vec<&str> = self.reagents.iter().map(|r| r.name()).collect();
        f.debug_struct("Artificer")
            .field("name", &self.name)
            .field("instructions", &self.instructions)
            .field("model", &self.model)
            .field("reagents", &reagent_names)
            .field("max_steps", &self.max_steps)
            .finish()
    }
}

impl Artificer {
    /// Create a fluent builder for configuring an `Artificer`.
    pub fn builder() -> ArtificerBuilder {
        ArtificerBuilder::default()
    }

    /// Add an executable Reagent capability to this Artificer.
    pub fn add_reagent(&mut self, reagent: Arc<dyn Reagent>) {
        self.reagents.push(reagent);
    }

    /// Check if a Reagent with the specified name is registered.
    pub fn has_reagent(&self, name: &str) -> bool {
        self.reagents.iter().any(|r| r.name() == name)
    }

    /// Retrieve a reference to a registered Reagent by name.
    pub fn get_reagent(&self, name: &str) -> Option<Arc<dyn Reagent>> {
        self.reagents.iter().find(|r| r.name() == name).cloned()
    }

    /// Return the list of registered Reagent names.
    pub fn reagent_names(&self) -> Vec<&'static str> {
        self.reagents.iter().map(|r| r.name()).collect()
    }

    /// Collect input JSON schemas for all registered Reagents.
    pub fn reagent_schemas(&self) -> Vec<Value> {
        self.reagents
            .iter()
            .map(|r| {
                json!({
                    "name": r.name(),
                    "description": r.description(),
                    "input_schema": r.input_schema(),
                    "output_schema": r.output_schema(),
                })
            })
            .collect()
    }

    /// Collect provider-ready [`ToolDefinition`] entries for all registered Reagents.
    pub fn tool_definitions(&self) -> Vec<ToolDefinition> {
        self.reagents
            .iter()
            .map(|r| ToolDefinition {
                name: r.name().to_string(),
                description: r.description().to_string(),
                parameters: r.input_schema(),
            })
            .collect()
    }

    /// Execute a multi-step ReAct loop against `provider` until the model returns a final
    /// answer, hits `max_steps`, encounters a fatal Reagent error, or is cancelled via `ctx`.
    ///
    /// Recoverable and invalid-input Reagent errors are serialized with their corrective
    /// guidance and returned to the model as tool responses so it can self-correct.
    pub async fn run(
        &self,
        provider: &dyn ModelProvider,
        prompt: impl Into<String>,
        ctx: &mut AthanorContext,
    ) -> Result<ArtificerResponse, AthanorError> {
        let has_system = ctx.messages().iter().any(|m| m.role == MessageRole::System);
        if !has_system && !self.instructions.is_empty() {
            ctx.add_system_message(self.instructions.clone());
        }
        ctx.add_user_message(prompt);

        let tools = self.tool_definitions();

        for step in 1..=self.max_steps {
            if ctx.is_cancelled() {
                return Err(AthanorError::Cancelled);
            }

            let request = CompletionRequest {
                model: self.model.clone(),
                messages: ctx.messages().to_vec(),
                tools: tools.clone(),
            };

            let response = provider.complete(request).await?;
            ctx.record_tokens(
                response.usage.prompt_tokens,
                response.usage.completion_tokens,
            );

            if response.tool_calls.is_empty() {
                let output = response.content.unwrap_or_default();
                ctx.add_assistant_message(&output);
                return Ok(ArtificerResponse {
                    output,
                    steps: step,
                    usage: ctx.token_usage(),
                });
            }

            let assistant_text = response.content.unwrap_or_default();
            ctx.add_assistant_tool_calls(assistant_text, response.tool_calls.clone());

            for call in response.tool_calls {
                if ctx.is_cancelled() {
                    return Err(AthanorError::Cancelled);
                }

                let start = Instant::now();
                let Some(reagent) = self.get_reagent(&call.name) else {
                    let available = self.reagent_names().join(", ");
                    let err = ReagentError::invalid_input(format!(
                        "Unknown tool '{}'. Available tools: {}",
                        call.name, available
                    ));
                    let payload = format_reagent_error(&err);
                    ctx.record_tool_call(
                        &call.name,
                        call.arguments,
                        Err(err),
                        start.elapsed().as_millis() as u64,
                    );
                    ctx.add_tool_call_result(&call.id, &call.name, payload);
                    continue;
                };

                let result = reagent.transmute(call.arguments.clone()).await;
                let elapsed_ms = start.elapsed().as_millis() as u64;

                match result {
                    Ok(value) => {
                        let serialized = value.to_string();
                        ctx.record_tool_call(&call.name, call.arguments, Ok(value), elapsed_ms);
                        ctx.add_tool_call_result(&call.id, &call.name, serialized);
                    }
                    Err(err) if err.is_fatal() => {
                        ctx.record_tool_call(
                            &call.name,
                            call.arguments,
                            Err(err.clone()),
                            elapsed_ms,
                        );
                        return Err(AthanorError::Reagent(err));
                    }
                    Err(err) => {
                        let payload = format_reagent_error(&err);
                        ctx.record_tool_call(&call.name, call.arguments, Err(err), elapsed_ms);
                        ctx.add_tool_call_result(&call.id, &call.name, payload);
                    }
                }
            }
        }

        Err(AthanorError::MaxStepsExceeded(self.max_steps))
    }
}

fn format_reagent_error(err: &ReagentError) -> String {
    match err {
        ReagentError::Recoverable {
            message,
            guidance,
            suggested_fix,
        } => json!({
            "error": message,
            "recoverable": true,
            "guidance": guidance,
            "suggested_fix": suggested_fix,
        })
        .to_string(),
        ReagentError::InvalidInput(msg) => json!({
            "error": msg,
            "recoverable": true,
        })
        .to_string(),
        ReagentError::Fatal(msg) => json!({
            "error": msg,
            "recoverable": false,
        })
        .to_string(),
    }
}

/// Fluent builder for constructing an [`Artificer`].
#[derive(Default)]
pub struct ArtificerBuilder {
    name: Option<String>,
    instructions: Option<String>,
    model: Option<String>,
    reagents: Vec<Arc<dyn Reagent>>,
    max_steps: Option<usize>,
}

impl ArtificerBuilder {
    /// Set the Artificer name.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Set the system instructions for this Artificer.
    pub fn instructions(mut self, instructions: impl Into<String>) -> Self {
        self.instructions = Some(instructions.into());
        self
    }

    /// Set the model identifier.
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
        self
    }

    /// Attach a single Reagent capability.
    pub fn reagent(mut self, reagent: Arc<dyn Reagent>) -> Self {
        self.reagents.push(reagent);
        self
    }

    /// Attach multiple Reagents.
    pub fn reagents(mut self, reagents: impl IntoIterator<Item = Arc<dyn Reagent>>) -> Self {
        self.reagents.extend(reagents);
        self
    }

    /// Set the maximum reasoning step budget.
    pub fn max_steps(mut self, max_steps: usize) -> Self {
        self.max_steps = Some(max_steps);
        self
    }

    /// Finalize and build the [`Artificer`].
    pub fn build(self) -> Result<Artificer, AthanorError> {
        let name = self
            .name
            .ok_or_else(|| AthanorError::Artificer("Artificer 'name' is required".into()))?;
        let instructions = self.instructions.unwrap_or_default();
        let model = self
            .model
            .ok_or_else(|| AthanorError::Artificer("Artificer 'model' is required".into()))?;
        let max_steps = self.max_steps.unwrap_or(25);

        Ok(Artificer {
            name,
            instructions,
            model,
            reagents: self.reagents,
            max_steps,
        })
    }
}
