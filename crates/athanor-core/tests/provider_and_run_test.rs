use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use athanor_core::artificer::Artificer;
use athanor_core::context::{AthanorContext, MessageRole, TokenUsage, ToolCall};
use athanor_core::error::AthanorError;
use athanor_core::provider::{
    CompletionRequest, CompletionResponse, ModelProvider, OpenAiCompatibleProvider,
};
use athanor_core::reagent::{Reagent, ReagentError};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

struct CalcTool;

#[async_trait]
impl Reagent for CalcTool {
    fn name(&self) -> &'static str {
        "calculator"
    }

    fn description(&self) -> &'static str {
        "Performs arithmetic"
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "op": { "type": "string" },
                "a": { "type": "number" },
                "b": { "type": "number" }
            },
            "required": ["op", "a", "b"]
        })
    }

    fn output_schema(&self) -> Value {
        json!({ "type": "number" })
    }

    async fn transmute(&self, input: Value) -> Result<Value, ReagentError> {
        let op = input
            .get("op")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ReagentError::invalid_input("Missing 'op'"))?;
        let a = input
            .get("a")
            .and_then(|v| v.as_f64())
            .ok_or_else(|| ReagentError::invalid_input("Missing 'a'"))?;
        let b = input
            .get("b")
            .and_then(|v| v.as_f64())
            .ok_or_else(|| ReagentError::invalid_input("Missing 'b'"))?;

        match op {
            "add" => Ok(json!(a + b)),
            "divide" if b.abs() < f64::EPSILON => Err(ReagentError::recoverable(
                "Division by zero",
                "Provide a non-zero denominator 'b'",
            )),
            "divide" => Ok(json!(a / b)),
            "explode" => Err(ReagentError::fatal("Unrecoverable hardware fault")),
            other => Err(ReagentError::invalid_input(format!("Unknown op: {other}"))),
        }
    }
}

struct ScriptedProvider {
    turns: Mutex<VecDeque<CompletionResponse>>,
    seen_requests: Mutex<Vec<CompletionRequest>>,
}

impl ScriptedProvider {
    fn new(turns: Vec<CompletionResponse>) -> Self {
        Self {
            turns: Mutex::new(VecDeque::from(turns)),
            seen_requests: Mutex::new(Vec::new()),
        }
    }

    fn recorded_requests(&self) -> Vec<CompletionRequest> {
        self.seen_requests.lock().unwrap().clone()
    }
}

#[async_trait]
impl ModelProvider for ScriptedProvider {
    async fn complete(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse, AthanorError> {
        self.seen_requests.lock().unwrap().push(request);
        self.turns
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| AthanorError::Provider("No scripted turns remaining".into()))
    }
}

fn usage(prompt: u64, completion: u64) -> TokenUsage {
    let mut u = TokenUsage::default();
    u.record(prompt, completion);
    u
}

#[tokio::test]
async fn test_artificer_run_multi_step_react_loop() {
    let provider = ScriptedProvider::new(vec![
        CompletionResponse {
            content: Some("Calling calculator".into()),
            tool_calls: vec![ToolCall {
                id: "call_1".into(),
                name: "calculator".into(),
                arguments: json!({ "op": "add", "a": 19.0, "b": 23.0 }),
            }],
            usage: usage(50, 20),
        },
        CompletionResponse {
            content: Some("The answer is 42.".into()),
            tool_calls: vec![],
            usage: usage(80, 15),
        },
    ]);

    let artificer = Artificer::builder()
        .name("MathAgent")
        .instructions("Solve math using the calculator tool.")
        .model("test-model")
        .max_steps(5)
        .reagent(Arc::new(CalcTool))
        .build()
        .unwrap();

    let mut ctx = AthanorContext::new();
    let res = artificer
        .run(&provider, "What is 19 + 23?", &mut ctx)
        .await
        .unwrap();

    assert_eq!(res.output, "The answer is 42.");
    assert_eq!(res.steps, 2);
    assert_eq!(res.usage.prompt_tokens, 130);
    assert_eq!(res.usage.completion_tokens, 35);
    assert_eq!(res.usage.total_tokens, 165);
    assert_eq!(ctx.tool_executions().len(), 1);
    assert_eq!(ctx.tool_executions()[0].output, Ok(json!(42.0)));

    let reqs = provider.recorded_requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].tools.len(), 1);
    assert_eq!(reqs[0].tools[0].name, "calculator");
    assert_eq!(reqs[1].messages.last().unwrap().role, MessageRole::Tool);
    assert_eq!(
        reqs[1].messages.last().unwrap().tool_call_id.as_deref(),
        Some("call_1")
    );
}

#[tokio::test]
async fn test_artificer_run_recoverable_error_self_correction() {
    let provider = ScriptedProvider::new(vec![
        CompletionResponse {
            content: None,
            tool_calls: vec![ToolCall {
                id: "call_zero".into(),
                name: "calculator".into(),
                arguments: json!({ "op": "divide", "a": 10.0, "b": 0.0 }),
            }],
            usage: usage(40, 15),
        },
        CompletionResponse {
            content: None,
            tool_calls: vec![ToolCall {
                id: "call_fixed".into(),
                name: "calculator".into(),
                arguments: json!({ "op": "divide", "a": 10.0, "b": 2.0 }),
            }],
            usage: usage(60, 15),
        },
        CompletionResponse {
            content: Some("Corrected result is 5.".into()),
            tool_calls: vec![],
            usage: usage(75, 10),
        },
    ]);

    let artificer = Artificer::builder()
        .name("SelfCorrector")
        .model("test-model")
        .max_steps(5)
        .reagent(Arc::new(CalcTool))
        .build()
        .unwrap();

    let mut ctx = AthanorContext::new();
    let res = artificer
        .run(&provider, "Divide 10 by 2", &mut ctx)
        .await
        .unwrap();

    assert_eq!(res.output, "Corrected result is 5.");
    assert_eq!(res.steps, 3);
    assert_eq!(ctx.tool_executions().len(), 2);
    assert!(ctx.tool_executions()[0].output.is_err());
    assert_eq!(ctx.tool_executions()[1].output, Ok(json!(5.0)));

    let reqs = provider.recorded_requests();
    let error_msg = &reqs[1].messages.last().unwrap().content;
    assert!(error_msg.contains("Division by zero"));
    assert!(error_msg.contains("Provide a non-zero denominator"));
}

#[tokio::test]
async fn test_artificer_run_fatal_error_short_circuits() {
    let provider = ScriptedProvider::new(vec![CompletionResponse {
        content: None,
        tool_calls: vec![ToolCall {
            id: "call_fatal".into(),
            name: "calculator".into(),
            arguments: json!({ "op": "explode", "a": 1.0, "b": 1.0 }),
        }],
        usage: usage(20, 10),
    }]);

    let artificer = Artificer::builder()
        .name("FatalAgent")
        .model("test-model")
        .reagent(Arc::new(CalcTool))
        .build()
        .unwrap();

    let mut ctx = AthanorContext::new();
    let err = artificer
        .run(&provider, "Trigger fault", &mut ctx)
        .await
        .unwrap_err();

    assert!(matches!(err, AthanorError::Reagent(ReagentError::Fatal(_))));
    assert_eq!(ctx.tool_executions().len(), 1);
}

#[tokio::test]
async fn test_artificer_run_unknown_tool_feeds_back_error() {
    let provider = ScriptedProvider::new(vec![
        CompletionResponse {
            content: None,
            tool_calls: vec![ToolCall {
                id: "call_missing".into(),
                name: "nonexistent".into(),
                arguments: json!({}),
            }],
            usage: usage(20, 10),
        },
        CompletionResponse {
            content: Some("Recovered after missing tool.".into()),
            tool_calls: vec![],
            usage: usage(30, 10),
        },
    ]);

    let artificer = Artificer::builder()
        .name("RecoveryAgent")
        .model("test-model")
        .reagent(Arc::new(CalcTool))
        .build()
        .unwrap();

    let mut ctx = AthanorContext::new();
    let res = artificer.run(&provider, "Hello", &mut ctx).await.unwrap();
    assert_eq!(res.output, "Recovered after missing tool.");
    assert_eq!(ctx.tool_executions().len(), 1);
    assert!(ctx.tool_executions()[0].output.is_err());
}

#[tokio::test]
async fn test_artificer_run_max_steps_exceeded() {
    let provider = ScriptedProvider::new(vec![
        CompletionResponse {
            content: None,
            tool_calls: vec![ToolCall {
                id: "c1".into(),
                name: "calculator".into(),
                arguments: json!({ "op": "add", "a": 1.0, "b": 1.0 }),
            }],
            usage: usage(10, 5),
        },
        CompletionResponse {
            content: None,
            tool_calls: vec![ToolCall {
                id: "c2".into(),
                name: "calculator".into(),
                arguments: json!({ "op": "add", "a": 2.0, "b": 2.0 }),
            }],
            usage: usage(10, 5),
        },
    ]);

    let artificer = Artificer::builder()
        .name("BoundedAgent")
        .model("test-model")
        .max_steps(2)
        .reagent(Arc::new(CalcTool))
        .build()
        .unwrap();

    let mut ctx = AthanorContext::new();
    let err = artificer
        .run(&provider, "Loop forever", &mut ctx)
        .await
        .unwrap_err();

    assert_eq!(err, AthanorError::MaxStepsExceeded(2));
}

#[tokio::test]
async fn test_artificer_run_cancellation() {
    let provider = ScriptedProvider::new(vec![]);
    let artificer = Artificer::builder()
        .name("CancelAgent")
        .model("test-model")
        .build()
        .unwrap();

    let mut ctx = AthanorContext::new();
    ctx.cancel();

    let err = artificer
        .run(&provider, "Should not run", &mut ctx)
        .await
        .unwrap_err();
    assert_eq!(err, AthanorError::Cancelled);
}

async fn spawn_mock_openai_server(
    status: &'static str,
    body: String,
) -> (String, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let handle = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 8192];
        let n = socket.read(&mut buf).await.unwrap();
        let raw_request = String::from_utf8_lossy(&buf[..n]).to_string();

        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
        raw_request
    });

    (format!("http://{addr}/v1"), handle)
}

#[tokio::test]
async fn test_openai_compatible_provider_tool_call_roundtrip() {
    let mock_body = json!({
        "id": "chatcmpl-test",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": "call_abc",
                    "type": "function",
                    "function": {
                        "name": "calculator",
                        "arguments": "{\"op\":\"add\",\"a\":2,\"b\":3}"
                    }
                }]
            }
        }],
        "usage": {
            "prompt_tokens": 42,
            "completion_tokens": 11
        }
    })
    .to_string();

    let (base_url, server_handle) = spawn_mock_openai_server("200 OK", mock_body).await;
    let provider = OpenAiCompatibleProvider::with_api_key(format!("{base_url}/"), "sk-test-key");
    assert_eq!(provider.base_url(), base_url);

    let artificer = Artificer::builder()
        .name("HttpAgent")
        .model("gpt-4o-mini")
        .reagent(Arc::new(CalcTool))
        .build()
        .unwrap();

    let req = CompletionRequest {
        model: artificer.model.clone(),
        messages: vec![athanor_core::context::Message::new(
            MessageRole::User,
            "Add 2 and 3",
        )],
        tools: artificer.tool_definitions(),
    };

    let resp = provider.complete(req).await.unwrap();
    assert_eq!(resp.content, None);
    assert_eq!(resp.tool_calls.len(), 1);
    assert_eq!(resp.tool_calls[0].id, "call_abc");
    assert_eq!(resp.tool_calls[0].name, "calculator");
    assert_eq!(
        resp.tool_calls[0].arguments,
        json!({ "op": "add", "a": 2, "b": 3 })
    );
    assert_eq!(resp.usage.prompt_tokens, 42);
    assert_eq!(resp.usage.completion_tokens, 11);

    let raw_req = server_handle.await.unwrap();
    assert!(raw_req.contains("POST /v1/chat/completions HTTP/1.1"));
    assert!(raw_req
        .to_lowercase()
        .contains("authorization: bearer sk-test-key"));
}

#[tokio::test]
async fn test_openai_compatible_provider_http_error() {
    let (base_url, _server_handle) =
        spawn_mock_openai_server("401 Unauthorized", r#"{"error":"invalid api key"}"#.into()).await;
    let provider = OpenAiCompatibleProvider::new(base_url);

    let req = CompletionRequest {
        model: "llama3.2".into(),
        messages: vec![],
        tools: vec![],
    };

    let err = provider.complete(req).await.unwrap_err();
    match err {
        AthanorError::Provider(msg) => {
            assert!(msg.contains("401"));
            assert!(msg.contains("invalid api key"));
        }
        other => panic!("Expected Provider error, got {other:?}"),
    }
}
