use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::context::{Message, MessageRole, TokenUsage, ToolCall};
use crate::error::AthanorError;

/// Tool schema advertised to an LLM provider during completion.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolDefinition {
    /// Canonical Reagent name.
    pub name: String,
    /// Human- and LLM-readable description of what the Reagent does.
    pub description: String,
    /// JSON Schema describing the Reagent input parameters.
    pub parameters: Value,
}

/// Request payload sent to a [`ModelProvider`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CompletionRequest {
    /// Model identifier (for example, `"gpt-4o-mini"` or `"llama3.2"`).
    pub model: String,
    /// Ordered conversation history including system, user, assistant, and tool turns.
    pub messages: Vec<Message>,
    /// Available tools the model may invoke.
    pub tools: Vec<ToolDefinition>,
}

/// Normalized completion response returned by a [`ModelProvider`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CompletionResponse {
    /// Assistant text content, if present.
    pub content: Option<String>,
    /// Tool invocations requested by the model for this turn.
    pub tool_calls: Vec<ToolCall>,
    /// Token usage reported by the provider for this single call.
    pub usage: TokenUsage,
}

/// Asynchronous interface for LLM inference backends.
///
/// Implementations must be `'static + Send + Sync` to preserve Athanor's
/// zero-lifetime ergonomics across multi-step agent runs.
#[async_trait]
pub trait ModelProvider: Send + Sync + 'static {
    /// Execute a single chat completion turn and return either text or tool calls.
    async fn complete(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse, AthanorError>;
}

/// HTTP client for OpenAI-compatible `/chat/completions` endpoints.
///
/// Works out of the box with OpenAI, Ollama (`/v1`), vLLM, OpenRouter,
/// and any gateway implementing the OpenAI Chat Completions tool-calling wire format.
#[derive(Debug, Clone)]
pub struct OpenAiCompatibleProvider {
    client: reqwest::Client,
    base_url: String,
    api_key: Option<String>,
}

impl OpenAiCompatibleProvider {
    /// Create a provider targeting `base_url` without an API key (for example, local Ollama or vLLM).
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            client: reqwest::Client::new(),
            base_url: normalize_base_url(base_url.into()),
            api_key: None,
        }
    }

    /// Create a provider targeting `base_url` authenticated with a Bearer token.
    pub fn with_api_key(base_url: impl Into<String>, api_key: impl Into<String>) -> Self {
        Self {
            client: reqwest::Client::new(),
            base_url: normalize_base_url(base_url.into()),
            api_key: Some(api_key.into()),
        }
    }

    /// Create a provider targeting the official OpenAI API (`https://api.openai.com/v1`).
    pub fn openai(api_key: impl Into<String>) -> Self {
        Self::with_api_key("https://api.openai.com/v1", api_key)
    }

    /// Create a provider targeting a local Ollama server (`http://localhost:11434/v1`).
    pub fn ollama() -> Self {
        Self::new("http://localhost:11434/v1")
    }

    /// Build a provider from environment variables.
    ///
    /// Reads `ATHANOR_BASE_URL` or `OPENAI_BASE_URL` (defaulting to `https://api.openai.com/v1`)
    /// and `OPENAI_API_KEY`. When targeting the default OpenAI URL, `OPENAI_API_KEY` is required.
    pub fn from_env() -> Result<Self, AthanorError> {
        let custom_base = std::env::var("ATHANOR_BASE_URL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| {
                std::env::var("OPENAI_BASE_URL")
                    .ok()
                    .filter(|v| !v.trim().is_empty())
            });
        let api_key = std::env::var("OPENAI_API_KEY")
            .ok()
            .filter(|v| !v.trim().is_empty());

        match (custom_base, api_key) {
            (Some(base), Some(key)) => Ok(Self::with_api_key(base, key)),
            (Some(base), None) => Ok(Self::new(base)),
            (None, Some(key)) => Ok(Self::openai(key)),
            (None, None) => Err(AthanorError::Config(
                "Set OPENAI_API_KEY or ATHANOR_BASE_URL (e.g. http://localhost:11434/v1)".into(),
            )),
        }
    }

    /// Return the normalized base URL configured on this provider.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }
}

fn normalize_base_url(url: String) -> String {
    url.trim_end_matches('/').to_string()
}

fn serialize_message(msg: &Message) -> Value {
    match msg.role {
        MessageRole::System => json!({
            "role": "system",
            "content": msg.content,
        }),
        MessageRole::User => json!({
            "role": "user",
            "content": msg.content,
        }),
        MessageRole::Assistant => {
            if msg.tool_calls.is_empty() {
                json!({
                    "role": "assistant",
                    "content": msg.content,
                })
            } else {
                let calls: Vec<Value> = msg
                    .tool_calls
                    .iter()
                    .map(|tc| {
                        json!({
                            "id": tc.id,
                            "type": "function",
                            "function": {
                                "name": tc.name,
                                "arguments": tc.arguments.to_string(),
                            }
                        })
                    })
                    .collect();
                let content = if msg.content.is_empty() {
                    Value::Null
                } else {
                    Value::String(msg.content.clone())
                };
                json!({
                    "role": "assistant",
                    "content": content,
                    "tool_calls": calls,
                })
            }
        }
        MessageRole::Tool => {
            let mut obj = json!({
                "role": "tool",
                "content": msg.content,
            });
            if let Some(id) = &msg.tool_call_id {
                obj["tool_call_id"] = Value::String(id.clone());
            }
            if let Some(name) = &msg.tool_name {
                obj["name"] = Value::String(name.clone());
            }
            obj
        }
    }
}

#[derive(Deserialize)]
struct WireChatResponse {
    choices: Vec<WireChoice>,
    #[serde(default)]
    usage: Option<WireUsage>,
}

#[derive(Deserialize)]
struct WireChoice {
    message: WireMessage,
}

#[derive(Deserialize)]
struct WireMessage {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<WireToolCall>>,
}

#[derive(Deserialize)]
struct WireToolCall {
    id: String,
    function: WireFunctionCall,
}

#[derive(Deserialize)]
struct WireFunctionCall {
    name: String,
    arguments: Value,
}

#[derive(Deserialize)]
struct WireUsage {
    #[serde(default)]
    prompt_tokens: u64,
    #[serde(default)]
    completion_tokens: u64,
}

fn parse_tool_arguments(raw: Value) -> Result<Value, AthanorError> {
    match raw {
        Value::String(s) => {
            if s.trim().is_empty() {
                Ok(json!({}))
            } else {
                serde_json::from_str(&s).map_err(|e| {
                    AthanorError::Provider(format!("Invalid JSON in tool call arguments: {e}"))
                })
            }
        }
        other => Ok(other),
    }
}

#[async_trait]
impl ModelProvider for OpenAiCompatibleProvider {
    async fn complete(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse, AthanorError> {
        let messages: Vec<Value> = request.messages.iter().map(serialize_message).collect();

        let mut body = json!({
            "model": request.model,
            "messages": messages,
        });

        if !request.tools.is_empty() {
            let tools: Vec<Value> = request
                .tools
                .iter()
                .map(|tool| {
                    json!({
                        "type": "function",
                        "function": {
                            "name": tool.name,
                            "description": tool.description,
                            "parameters": tool.parameters,
                        }
                    })
                })
                .collect();
            body["tools"] = Value::Array(tools);
        }

        let endpoint = format!("{}/chat/completions", self.base_url);
        let mut req_builder = self.client.post(&endpoint).json(&body);
        if let Some(key) = &self.api_key {
            req_builder = req_builder.bearer_auth(key);
        }

        let response = req_builder.send().await.map_err(|e| {
            AthanorError::Provider(format!("HTTP request to {endpoint} failed: {e}"))
        })?;

        let status = response.status();
        if !status.is_success() {
            let err_body = response.text().await.unwrap_or_default();
            return Err(AthanorError::Provider(format!(
                "Provider returned HTTP {status}: {err_body}"
            )));
        }

        let wire: WireChatResponse = response.json().await.map_err(|e| {
            AthanorError::Provider(format!("Failed to decode chat completion response: {e}"))
        })?;

        let choice = wire.choices.into_iter().next().ok_or_else(|| {
            AthanorError::Provider("Provider returned empty choices array".into())
        })?;

        let mut tool_calls = Vec::new();
        for wire_call in choice.message.tool_calls.unwrap_or_default() {
            let arguments = parse_tool_arguments(wire_call.function.arguments)?;
            tool_calls.push(ToolCall {
                id: wire_call.id,
                name: wire_call.function.name,
                arguments,
            });
        }

        let mut usage = TokenUsage::default();
        if let Some(wire_usage) = wire.usage {
            usage.record(wire_usage.prompt_tokens, wire_usage.completion_tokens);
        }

        Ok(CompletionResponse {
            content: choice.message.content,
            tool_calls,
            usage,
        })
    }
}
