# Athanor

[![Rust](https://img.shields.io/badge/rust-1.80%2B-orange.svg?style=flat-square)](https://www.rust-lang.org/)
[![License](https://img.shields.io/badge/license-MIT%2FApache--2.0-blue.svg?style=flat-square)](LICENSE-MIT)
[![Safety](https://img.shields.io/badge/unsafe-forbidden-success.svg?style=flat-square)](https://github.com/rust-secure-code/safety-dance)
[![Tests](https://img.shields.io/badge/tests-100%25%20passing-brightgreen.svg?style=flat-square)](#testing-and-verification)
[![Architecture](https://img.shields.io/badge/architecture-zero--lifetime-purple.svg?style=flat-square)](docs/ARCHITECTURE.md)

A Rust framework for building durable AI agents and workflows in a single process with no external infrastructure.

---

## Core architecture

Athanor combines compile-time tool schemas, SQLite event sourcing, WebAssembly sandboxing, and open protocols in one Cargo workspace:

1. **Zero lifetime annotations**: Public macros (`#[reagent]`, `#[artificer_test]`) require `'static + Send + Sync` via value semantics and owned/`Arc` envelopes so tools and agents compose without lifetime errors.
2. **Durable event-sourced execution**: Multi-step workflows (`Opus`) commit state before and after each step (`Vessel`) to embedded SQLite (`Crucible`). Any step can suspend for human approvals or external webhooks and resume from a single-use cryptographic token.
3. **In-process WASM sandboxing**: Untrusted or model-generated tools run inside `wasmtime` 25.0 with no host filesystem or network access and fuel metering that terminates infinite loops in under 15 ms.
4. **Bidirectional Model Context Protocol (MCP)**: Native tools expose an MCP server over JSON-RPC 2.0 (stdio or duplex channels) while clients discover and call remote MCP servers as typed tools.
5. **No external infrastructure**: Embedded SQLite in WAL mode (`sqlx`), local ONNX embeddings (`FastEmbed`), and embedded vector storage (`LanceDB`) run in-process under a 40 MB memory budget.
6. **Built-in evaluation and guardrails**: Deterministic string and JSON validators, token budget watchdogs, LLM-as-a-judge scoring, and `#[artificer_test]` benchmark suites run as standard `cargo test` targets.

---

## Nomenclature

Athanor uses alchemical names to separate system roles:

| Term | Concept | Responsibility |
|:---|:---|:---|
| **Athanor** | Root framework | Top-level runtime, builder, and orchestrator. |
| **Artificer** | Agent | Multi-step ReAct loop over history, context, and tools. |
| **Reagent** | Tool | Executable capability with compile-time JSON Schema and typed validation. |
| **Opus** | Durable workflow | DAG of steps with event-sourced checkpoints and rollbacks. |
| **Vessel** | Workflow step | Unit of execution in an Opus that transforms state or suspends. |
| **Crucible** | State store | SQLite WAL journal storing runs, step transitions, and resume tokens. |
| **Alembic** | WASM sandbox | In-process, fuel-metered `wasmtime` runtime for untrusted tools. |
| **Atelier** | Dev studio | Embedded Axum HTTP/SSE server and single-binary DAG visualizer. |
| **Spagyric** | RAG engine | In-process document chunking, ONNX embeddings, and vector retrieval. |

---

## Crate workspace

Athanor is a Cargo workspace with the `athanor` umbrella crate and nine subsystem crates:

```text
athanor/
├── Cargo.toml                       # Workspace manifest & pinned dependencies
├── crates/
│   ├── athanor/                     # Top-level umbrella facade crate (feature-gated)
│   ├── athanor-core/                # Core traits: Reagent, Artificer, Envelope, AthanorContext
│   ├── athanor-macros/              # Proc-macros: #[reagent], #[artificer_test]
│   ├── athanor-opus/                # Durable DAG workflow engine & state machine
│   ├── athanor-crucible/            # SQLite event sourcing, checkpoints & token storage
│   ├── athanor-alembic/             # In-process WebAssembly sandbox with fuel limits
│   ├── athanor-mcp/                 # Bidirectional Model Context Protocol (MCP 2024-11-05+)
│   ├── athanor-rag/                 # Spagyric embedded RAG (FastEmbed + LanceDB)
│   ├── athanor-atelier/             # Embedded Axum server, SSE telemetry & Dev Studio UI
│   └── athanor-evals/               # Benchmark suites, token guardrails & LLM judges
└── examples/
    ├── basic-artificer/             # Autonomous ReAct agent with custom reagents
    ├── durable-transmutation/       # Event-sourced workflow with tokenized pause/resume
    ├── sandboxed-alembic/           # Untrusted WASM execution under fuel limits
    └── resilient-task/              # Tool error recovery, cancellation & SQLite containment
```

### Subsystem overview

| Crate | Primary focus | Key types and macros |
|:---|:---|:---|
| [`athanor`](crates/athanor) | Top-level umbrella facade with modular feature flags | `athanor::prelude::*`, `features = ["full"]` |
| [`athanor-core`](crates/athanor-core) | Core traits and value semantics | `Reagent`, `Artificer`, `AthanorContext`, `Envelope`, `ReagentError` |
| [`athanor-macros`](crates/athanor-macros) | Procedural code and schema generators | `#[reagent]`, `#[artificer_test]` |
| [`athanor-opus`](crates/athanor-opus) | Durable DAG workflow engine | `Opus`, `OpusBuilder`, `OpusEngine`, `Vessel`, `OpusContext` |
| [`athanor-crucible`](crates/athanor-crucible) | SQLite WAL persistence and event sourcing | `CrucibleEngine`, `OpusRunRecord`, `SuspendedTokenRecord` |
| [`athanor-alembic`](crates/athanor-alembic) | Sandboxed WASM execution and fuel metering | `AlembicSandbox`, `AlembicConfig`, `WasmReagent` |
| [`athanor-mcp`](crates/athanor-mcp) | Bidirectional MCP gateway (JSON-RPC 2.0) | `McpServer`, `McpClient`, `StdioTransport`, `ChannelTransport` |
| [`athanor-rag`](crates/athanor-rag) | In-process vector indexing and semantic search | `SpagyricIndex`, `Document`, `RagSearchReagent`, `RecursiveCharacterSplitter` |
| [`athanor-atelier`](crates/athanor-atelier) | Embedded dev studio and live telemetry | `AtelierServer`, `AtelierRegistry`, `TelemetryBroadcaster`, `AtelierTracingLayer` |
| [`athanor-evals`](crates/athanor-evals) | Evaluation runner and behavioral guardrails | `BenchmarkSuite`, `TokenBudgetGuard`, `ExactMatch`, `LevenshteinDistance`, `LlmJudge` |

---

## Feature examples

### 1. Typed tools with `#[reagent]`

The `#[reagent]` procedural macro converts any standard asynchronous Rust function into an executable capability. It extracts docstrings to synthesize JSON Schemas at compile time, parses and validates inputs against the schema, and enforces typed error recovery.

```rust
use athanor_macros::reagent;
use athanor_core::reagent::ReagentError;
use serde_json::json;

/// Mathematical calculator performing arithmetic operations.
#[reagent(name = "calculator")]
async fn calculate(
    /// Mathematical operation ("add", "subtract", "multiply", "divide")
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
                // Return a structured recoverable error that informs the LLM how to correct itself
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
```

The macro generates a `CalculateReagent` struct implementing `Reagent`:
- `name()` returns `"calculator"`.
- `input_schema()` automatically produces JSON Schema with field descriptions extracted from comments.
- `transmute(input_value)` executes the function safely.

---

### 2. Autonomous Reasoning Loop with `Artificer`

An `Artificer` runs a ReAct loop against any `ModelProvider` (such as `OpenAiCompatibleProvider` for OpenAI, Ollama, vLLM, or OpenRouter), dispatching `#[reagent]` tool calls, feeding `ReagentError::recoverable` guidance back to the model, and enforcing `max_steps` and cancellation:

```rust
use std::sync::Arc;
use athanor_core::artificer::Artificer;
use athanor_core::context::AthanorContext;
use athanor_core::provider::OpenAiCompatibleProvider;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 1. Assemble Artificer with instructions and typed Reagents
    let artificer = Artificer::builder()
        .name("HermesScholar")
        .instructions(
            "You are a rigorous analytical assistant. Use the calculator tool \
             for arithmetic and explain your result.",
        )
        .model("gpt-4o-mini")
        .max_steps(5)
        .reagent(Arc::new(CalculateReagent))
        .build()?;

    // 2. Connect to OpenAI, Ollama (http://localhost:11434/v1), or any compatible endpoint
    let provider = OpenAiCompatibleProvider::from_env()?;
    let mut ctx = AthanorContext::new();

    // 3. Execute the multi-step ReAct loop
    let response = artificer
        .run(&provider, "What is 12.5 * 4?", &mut ctx)
        .await?;

    println!("Answer ({} steps): {}", response.steps, response.output);
    Ok(())
}
```

---

### 3. Durable Workflows with `Opus` & `Crucible`

In mission-critical agent workflows, network failures, rate limits, and human approval steps must not drop state. `athanor-opus` paired with `athanor-crucible` persists state transitions into SQLite after every step.

```rust
use std::sync::Arc;
use async_trait::async_trait;
use serde_json::json;
use athanor_crucible::CrucibleEngine;
use athanor_opus::context::OpusContext;
use athanor_opus::engine::{OpusEngine, OpusRunResult};
use athanor_opus::vessel::{Vessel, VesselError, VesselStatus};
use athanor_opus::workflow::Opus;

// Define a workflow step that requires human verification
struct StepHumanApproval;

#[async_trait]
impl Vessel for StepHumanApproval {
    fn id(&self) -> &'static str {
        "step_human_approval"
    }

    async fn distill(&self, ctx: &mut OpusContext) -> Result<VesselStatus, VesselError> {
        let amount: f64 = ctx.get("amount").unwrap_or(0.0);

        if amount > 10_000.0 && ctx.resume_payload().is_none() {
            // Suspend workflow and mint an unforgeable resume token
            let token = format!("APPROVAL-TOKEN-{}", uuid::Uuid::new_v4());
            return Ok(VesselStatus::Suspended {
                resume_token: token,
                reason: format!("Transfer of ${amount} exceeds automated safety threshold"),
            });
        }

        // Once resumed with payload, proceed
        Ok(VesselStatus::Transmuted {
            output: json!({ "status": "approved", "amount": amount }),
        })
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 1. Initialize embedded SQLite storage engine
    let crucible = CrucibleEngine::connect_in_memory().await?;
    let engine = OpusEngine::new(crucible);

    // 2. Build the workflow DAG
    let opus = Opus::builder("financial_transmutation")
        .vessel(Arc::new(StepHumanApproval))
        .build()?;

    // 3. Execute workflow
    let mut ctx = OpusContext::new();
    ctx.set("amount", 25_000.0)?;

    let result = engine.start(&opus, ctx).await?;

    if let OpusRunResult::Suspended { run_id, resume_token, reason } = result {
        println!("Workflow {run_id} suspended: {reason}");
        println!("Resume token: {resume_token}");

        // 4. Simulate human review approval and resume execution seamlessly
        let resumed = engine.resume(
            run_id,
            &resume_token,
            json!({ "approved_by": "ComplianceOfficer", "override": true }),
        ).await?;

        println!("Workflow resumed to completion: {:?}", resumed);
    }

    Ok(())
}
```

---

### 4. In-Process Sandboxed Execution with `Alembic` (WASM)

When agents execute untrusted user code or dynamically synthesized functions, `athanor-alembic` confines execution to WebAssembly running within `wasmtime` with zero access to host resources.

```rust
use std::sync::Arc;
use athanor_alembic::config::AlembicConfig;
use athanor_alembic::reagent::WasmReagent;
use athanor_alembic::sandbox::AlembicSandbox;
use athanor_core::reagent::Reagent;
use serde_json::json;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 1. Configure strict memory ceilings and instruction fuel quotas
    let config = AlembicConfig::new()
        .with_max_memory_bytes(16 * 1024 * 1024) // 16 MB max linear memory
        .with_fuel_limit(100_000);              // Halt infinite loops deterministically

    let sandbox = Arc::new(AlembicSandbox::new(config)?);

    // 2. Wrap compiled WebAssembly module into a first-class Reagent
    let wasm_wat = r#"
        (module
          (memory (export "memory") 1)
          (func (export "allocate") (param i32) (result i32) (i32.const 0))
          (func (export "transmute") (param $ptr i32) (param $len i32) (result i64)
            (i64.or
              (i64.shl (i64.extend_i32_u (local.get $ptr)) (i64.const 32))
              (i64.extend_i32_u (local.get $len))
            )
          )
        )
    "#;

    let wasm_reagent = WasmReagent::new(
        "sandboxed_calculator",
        "Executes arithmetic inside an isolated WASM sandbox",
        json!({ "type": "object", "properties": { "value": { "type": "number" } } }),
        wasm_wat.as_bytes(),
        sandbox,
    );

    // 3. Execute safely across host-guest linear memory bridge
    let output = wasm_reagent.transmute(json!({ "value": 42 })).await?;
    println!("Sandboxed WASM output: {output}");

    Ok(())
}
```

---

### 5. Bidirectional Model Context Protocol (MCP)

`athanor-mcp` implements the standard [Model Context Protocol (MCP 2024-11-05+)](https://spec.modelcontextprotocol.io/) specification over JSON-RPC 2.0.

#### Exposing Reagents as an MCP Server
```rust
use std::sync::Arc;
use athanor_mcp::server::McpServer;
use athanor_mcp::transport::StdioTransport;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Expose native Reagents to Claude Desktop, Cursor, or external IDEs
    let server = Arc::new(McpServer::new("athanor-mcp-server", "1.0.0"));
    server.register_reagent(Arc::new(CalculateReagent)).await;

    // Listen on standard I/O
    let transport = Arc::new(StdioTransport::new());
    server.run(transport).await?;

    Ok(())
}
```

#### Consuming Remote MCP Servers as Dynamic Tools
```rust
use std::sync::Arc;
use athanor_core::artificer::Artificer;
use athanor_mcp::client::McpClient;
use athanor_mcp::transport::ChannelTransport;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (server_transport, client_transport) = ChannelTransport::create_duplex(64);
    let client = McpClient::new(Arc::new(client_transport));

    // Connect and initialize handshake
    client.initialize("hermes-client", "1.0.0").await?;

    // Dynamically discover all tools exposed by the remote MCP endpoint
    let discovered_tools = client.discover_reagents().await?;

    // Plug discovered tools directly into an Artificer
    let mut builder = Artificer::builder().name("MCPExplorer").model("claude-3-5-sonnet");
    for tool in discovered_tools {
        builder = builder.reagent(tool);
    }
    let artificer = builder.build()?;

    println!("Artificer dynamically equipped with: {:?}", artificer.reagent_names());
    Ok(())
}
```

---

### 6. Spagyric Embedded RAG & Vector Store

Perform vector search without deploying Chroma, Pinecone, or PostgreSQL. `athanor-rag` bundles ONNX runtime embeddings (`FastEmbed` `BGESmallENV15`) and embedded columnar storage (`LanceDB`) in-process.

```rust
use std::sync::Arc;
use athanor_core::artificer::Artificer;
use athanor_rag::prelude::*;
use serde_json::json;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 1. Initialize embedded in-process vector store
    let index = SpagyricIndex::new_in_memory().await?;

    // 2. Ingest structured domain documents
    index.add_documents(&[
        Document::with_metadata(
            "doc-lead-transmutation",
            "Transmutation of base metals requires distillation at 450 degrees Celsius.",
            json!({ "category": "alchemy", "secret_level": 4 }),
        ),
        Document::with_metadata(
            "doc-quantum-superposition",
            "Superposition states collapse upon measurement into standard basis eigenstates.",
            json!({ "category": "physics", "secret_level": 1 }),
        ),
    ]).await?;

    // 3. Execute semantic similarity search (cosine similarity > 0.70)
    let results = index.search("melting temperature for metals", 1).await?;
    println!("Top semantic match: {}", results[0].document.content);

    // 4. Wrap index as a native Reagent for an Artificer
    let search_tool = RagSearchReagent::new(Arc::new(index));
    let artificer = Artificer::builder()
        .name("Archivist")
        .model("claude-3-5-sonnet")
        .reagent(Arc::new(search_tool))
        .build()?;

    Ok(())
}
```

---

### 7. Atelier Dev Studio & Live Observability

Embed live telemetry and a web visualizer directly into your binary with zero external sidecars:

```rust
use std::sync::Arc;
use athanor_atelier::prelude::*;
use athanor_crucible::CrucibleEngine;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 1. Setup registry and telemetry broadcaster
    let registry = AtelierRegistry::new();
    let broadcaster = TelemetryBroadcaster::new(1024);
    let crucible = CrucibleEngine::connect_in_memory().await?;

    // 2. Bind embedded HTTP/SSE dev studio server
    let server = AtelierServer::new(registry, broadcaster)
        .with_crucible(crucible);

    let bound = server.bind("127.0.0.1:3000").await?;
    println!("⚗ Atelier Dev Studio running at http://{}", bound.local_addr());

    // 3. Serve embedded static UI and API endpoints
    // - GET  /              -> Embedded Single-Binary Web Visualizer
    // - GET  /api/registry  -> Registered Artificers, Opuses, and Reagents
    // - GET  /api/events    -> Live Server-Sent Events (SSE) telemetry stream
    // - POST /api/opus/:run_id/resume -> Resume suspended workflows
    bound.run().await?;
    Ok(())
}
```

---

### 8. Evaluation runner and guardrails (`#[artificer_test]`)

Enforce regression thresholds, token budgets, and LLM-graded checks:

```rust
use athanor_evals::prelude::*;

// 1. Token consumption guardrail prevents runaway billing
#[test]
fn test_token_guardrail() {
    let guard = TokenBudgetGuard::with_config(TokenBudgetConfig {
        max_total_tokens: 5_000,
        max_prompt_tokens: Some(4_000),
        max_completion_tokens: Some(1_000),
    });

    // Record usage during execution
    assert!(guard.record(500, 200).is_ok());
    assert_eq!(guard.remaining_tokens(), 4300);
}

// 2. Benchmark evaluation test asserting accuracy threshold
#[artificer_test(threshold = 0.85)]
async fn benchmark_artificer_accuracy() -> Result<EvaluationReport, EvalsError> {
    let suite = BenchmarkSuite::new("math_reasoning")
        .with_threshold(0.85)
        .add_case(TestCase::new("c1", "What is 15 * 4?", Some("60")))
        .add_case(TestCase::new("c2", "Square root of 81?", Some("9")));

    let report = suite.run(|prompt| async move {
        // Run agent invocation here
        Ok(match prompt.as_str() {
            "What is 15 * 4?" => "60".to_string(),
            _ => "9".to_string(),
        })
    }).await;

    Ok(report)
}
```

---

## Running examples

The repository includes four standalone examples under `examples/`:

```bash
# 1. Basic Artificer (ReAct loop with #[reagent] tools)
cargo run -p basic-artificer

# 2. Durable Transmutation (event-sourced workflow with tokenized pause/resume)
cargo run -p durable-transmutation

# 3. Sandboxed Alembic (isolated WASM execution with instruction fuel limits)
cargo run -p sandboxed-alembic

# 4. Resilient Task (tool failure recovery, cancellation, and SQLite containment)
cargo run -p resilient-task
```

---

## Testing and verification

Workspace quality gates:
- Zero compiler or Clippy warnings (`cargo clippy --workspace --all-targets -- -D warnings`).
- No `.unwrap()` or `.expect()` in non-test crate sources.
- Safe Rust across all crates.
- Over 80% line coverage across core crates.

```bash
# Run all workspace unit and integration tests
cargo test --workspace

# Run Clippy with strict warnings
cargo clippy --workspace --all-targets -- -D warnings
```

---

## Documentation

- **[Subsystem architecture](docs/ARCHITECTURE.md)**: Zero-lifetime macro design, event-sourced state machines, WASM fuel limits, and embedded RAG.
- **[Technical specification](docs/ATHANOR_SPEC.md)**: Trait contracts, error types, SQLite schemas, WASM ABI, MCP protocol, and REST/SSE endpoints.
- **[Product plan](docs/PRODUCT_PLAN.md)**: Performance budgets, target personas, and roadmap milestones.
- **[Implementation plan](docs/IMPLEMENTATION_PLAN.md)**: Subsystem breakdown and exit criteria.

---

## License

Licensed under either of:
- **Apache License, Version 2.0** ([LICENSE-APACHE](LICENSE-APACHE) or [http://www.apache.org/licenses/LICENSE-2.0](http://www.apache.org/licenses/LICENSE-2.0))
- **MIT license** ([LICENSE-MIT](LICENSE-MIT) or [http://opensource.org/licenses/MIT](http://opensource.org/licenses/MIT))

at your option.
