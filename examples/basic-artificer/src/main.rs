//! # Example: Basic Artificer
//!
//! Demonstrates running an autonomous [`Artificer`] ReAct loop equipped with
//! `#[reagent]` tools.
//!
//! - If `OPENAI_API_KEY` or `ATHANOR_BASE_URL` (e.g. `http://localhost:11434/v1` for Ollama)
//!   is set, this example executes against the live [`OpenAiCompatibleProvider`].
//! - Otherwise, it runs the exact same [`Artificer::run`] loop against a local scripted
//!   [`ModelProvider`] so `cargo run -p basic-artificer` works offline out of the box.

use std::collections::VecDeque;
use std::error::Error;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use athanor_core::artificer::Artificer;
use athanor_core::context::{AthanorContext, TokenUsage, ToolCall};
use athanor_core::error::AthanorError;
use athanor_core::provider::{
    CompletionRequest, CompletionResponse, ModelProvider, OpenAiCompatibleProvider,
};
use athanor_core::reagent::ReagentError;
use athanor_macros::reagent;
use serde_json::json;

/// Mathematical calculator performing arithmetic operations.
#[reagent(name = "calculator")]
async fn calculate(
    /// Mathematical operation to perform ("add", "subtract", "multiply", "divide")
    operation: String,
    /// First numeric operand
    a: f64,
    /// Second numeric operand
    b: f64,
) -> Result<f64, ReagentError> {
    match operation.to_lowercase().as_str() {
        "add" => Ok(a + b),
        "subtract" => Ok(a - b),
        "multiply" => Ok(a * b),
        "divide" => {
            if b.abs() < f64::EPSILON {
                Err(ReagentError::recoverable(
                    "Division by zero is undefined",
                    "Provide a non-zero denominator operand 'b'",
                ))
            } else {
                Ok(a / b)
            }
        }
        unknown => Err(ReagentError::invalid_input(format!(
            "Unsupported operation '{unknown}'. Supported: add, subtract, multiply, divide"
        ))),
    }
}

/// Meteorological weather lookup service for global cities.
#[reagent(name = "fetch_weather")]
async fn fetch_weather(
    /// Name of the city to look up weather conditions for
    city: String,
) -> Result<serde_json::Value, ReagentError> {
    match city.to_lowercase().trim() {
        "athens" => Ok(json!({
            "city": "Athens",
            "temperature_celsius": 28.5,
            "condition": "Sunny",
            "humidity": 42
        })),
        "cairo" => Ok(json!({
            "city": "Cairo",
            "temperature_celsius": 34.5,
            "condition": "Clear",
            "humidity": 28
        })),
        "london" => Ok(json!({
            "city": "London",
            "temperature_celsius": 16.0,
            "condition": "Overcast",
            "humidity": 75
        })),
        unknown => Err(ReagentError::recoverable(
            format!("No meteorological sensor data available for '{unknown}'"),
            "Supported cities in this station: Athens, Cairo, London",
        )),
    }
}

/// Deterministic offline provider used when no live API key or base URL is configured.
struct DemoProvider {
    turns: Mutex<VecDeque<CompletionResponse>>,
}

impl DemoProvider {
    fn new() -> Self {
        let mut u1 = TokenUsage::default();
        u1.record(95, 28);
        let mut u2 = TokenUsage::default();
        u2.record(140, 24);
        let mut u3 = TokenUsage::default();
        u3.record(185, 26);
        let mut u4 = TokenUsage::default();
        u4.record(220, 32);

        Self {
            turns: Mutex::new(VecDeque::from(vec![
                CompletionResponse {
                    content: None,
                    tool_calls: vec![
                        ToolCall {
                            id: "call_1".into(),
                            name: "fetch_weather".into(),
                            arguments: json!({ "city": "Athens" }),
                        },
                        ToolCall {
                            id: "call_2".into(),
                            name: "fetch_weather".into(),
                            arguments: json!({ "city": "Cairo" }),
                        },
                    ],
                    usage: u1,
                },
                CompletionResponse {
                    content: None,
                    tool_calls: vec![ToolCall {
                        id: "call_3".into(),
                        name: "calculator".into(),
                        arguments: json!({ "operation": "add", "a": 28.5, "b": 34.5 }),
                    }],
                    usage: u2,
                },
                CompletionResponse {
                    content: None,
                    tool_calls: vec![ToolCall {
                        id: "call_4".into(),
                        name: "calculator".into(),
                        arguments: json!({ "operation": "divide", "a": 63.0, "b": 2.0 }),
                    }],
                    usage: u3,
                },
                CompletionResponse {
                    content: Some(
                        "The average temperature between Athens (28.5°C) and Cairo (34.5°C) is 31.5°C."
                            .into(),
                    ),
                    tool_calls: vec![],
                    usage: u4,
                },
            ])),
        }
    }
}

#[async_trait]
impl ModelProvider for DemoProvider {
    async fn complete(
        &self,
        _request: CompletionRequest,
    ) -> Result<CompletionResponse, AthanorError> {
        self.turns
            .lock()
            .map_err(|_| AthanorError::Provider("Demo provider lock poisoned".into()))?
            .pop_front()
            .ok_or_else(|| AthanorError::Provider("Demo turns exhausted".into()))
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let model = std::env::var("ATHANOR_MODEL").unwrap_or_else(|_| "gpt-4o-mini".into());

    let artificer = Artificer::builder()
        .name("HermesScholar")
        .instructions(
            "You are an analytical research assistant. Use the registered tools to look up \
             weather data and compute exact arithmetic before answering.",
        )
        .model(&model)
        .max_steps(8)
        .reagent(Arc::new(CalculateReagent))
        .reagent(Arc::new(FetchWeatherReagent))
        .build()?;

    let (provider, mode): (Box<dyn ModelProvider>, String) =
        match OpenAiCompatibleProvider::from_env() {
            Ok(live) => {
                let label = format!("live ({}, model={model})", live.base_url());
                (Box::new(live), label)
            }
            Err(_) => (
                Box::new(DemoProvider::new()),
                "offline demo (set OPENAI_API_KEY or ATHANOR_BASE_URL for live LLM)".into(),
            ),
        };

    println!("Athanor Artificer: {} [{}]", artificer.name, mode);
    println!("Registered tools:  {:?}\n", artificer.reagent_names());

    let query = "What is the average temperature between Athens and Cairo?";
    println!("Prompt: {query}\n");

    let mut ctx = AthanorContext::new();
    let response = artificer.run(provider.as_ref(), query, &mut ctx).await?;

    for (idx, record) in ctx.tool_executions().iter().enumerate() {
        println!(
            "  [Tool {}] {}({}) -> {:?}",
            idx + 1,
            record.tool_name,
            record.input,
            record.output
        );
    }

    println!(
        "\nAnswer ({} steps, {} tokens): {}",
        response.steps, response.usage.total_tokens, response.output
    );
    Ok(())
}
