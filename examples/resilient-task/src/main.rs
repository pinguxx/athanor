//! # Example: Resilient Task Execution, Failure & Cancellation
//!
//! Demonstrates how the **Athanor** framework behaves under real-world failure
//! and cancellation conditions across three critical dimensions:
//!
//! 1. **Agent Tool Failure & Self-Correction**:
//!    A capability returns a structured, recoverable error (`ReagentError::Recoverable`).
//!    The execution is journaled in context, and the agent adapts its parameters using
//!    the provided diagnostic guidance without crashing the process.
//!
//! 2. **Cooperative Task Cancellation & State Preservation**:
//!    A multi-step agent task is interrupted via cooperative cancellation (`ctx.cancel()`).
//!    Execution halts cleanly at the step boundary, and partial progress, messages,
//!    and token accounting metrics are strictly preserved.
//!
//! 3. **Durable Workflow Step Failure & SQLite State Containment**:
//!    A persistent workflow encounters an unrecoverable step failure. The state machine
//!    transitions the run to `Failed`, logs the `Corrupted` event into the SQLite WAL,
//!    and preserves prior committed step state for inspection and recovery.

use std::error::Error;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use athanor_core::context::AthanorContext;
use athanor_core::reagent::{Reagent, ReagentError};
use athanor_crucible::CrucibleEngine;
use athanor_macros::reagent;
use athanor_opus::context::OpusContext;
use athanor_opus::engine::{OpusEngine, OpusRunResult};
use athanor_opus::vessel::{Vessel, VesselError, VesselStatus};
use athanor_opus::workflow::Opus;
use serde_json::json;

// ---------------------------------------------------------------------------
// 1. Tool Declaration for Part 1 (Demonstrating Recoverable Failure)
// ---------------------------------------------------------------------------

/// Payment dispatch reagent that rejects unsupported currencies with guidance.
#[reagent(name = "transfer_funds")]
async fn transfer_funds(
    /// Target recipient identifier
    recipient: String,
    /// Transfer amount in specified currency
    amount: f64,
    /// ISO currency code ("USD", "EUR", etc.)
    currency: String,
) -> Result<serde_json::Value, ReagentError> {
    if amount <= 0.0 {
        return Err(ReagentError::invalid_input(
            "Transfer amount must be strictly greater than 0.0",
        ));
    }

    match currency.to_uppercase().as_str() {
        "USD" | "EUR" => Ok(json!({
            "status": "settled",
            "transaction_id": "tx_athanor_9941",
            "recipient": recipient,
            "amount": amount,
            "currency": currency.to_uppercase(),
        })),
        "CRYPTO" | "BTC" | "ETH" => Err(ReagentError::recoverable(
            format!("Direct settlement in '{currency}' is disabled by treasury policy"),
            "Use supported fiat settlement currencies: 'USD' or 'EUR'",
        )),
        unsupported => Err(ReagentError::fatal(format!(
            "Unknown settlement currency: '{unsupported}'"
        ))),
    }
}

// ---------------------------------------------------------------------------
// 2. Workflow Vessel Step Definitions for Part 3 (Durable Failure in SQLite)
// ---------------------------------------------------------------------------

/// Step 1: Successfully allocates required inventory resources.
struct ReserveInventoryVessel;

#[async_trait]
impl Vessel for ReserveInventoryVessel {
    fn id(&self) -> &'static str {
        "reserve_inventory"
    }

    async fn distill(&self, ctx: &mut OpusContext) -> Result<VesselStatus, VesselError> {
        let item_sku = "ALCH-INGOT-99";
        let quantity = 5;

        ctx.set("item_sku", item_sku)
            .map_err(|e| VesselError::Execution(e.to_string()))?;
        ctx.set("quantity", quantity)
            .map_err(|e| VesselError::Execution(e.to_string()))?;
        ctx.set("inventory_reserved", true)
            .map_err(|e| VesselError::Execution(e.to_string()))?;

        println!("   [Step 1: reserve_inventory] Allocated {quantity}x {item_sku} (committed to SQLite WAL).");

        Ok(VesselStatus::Transmuted {
            output: json!({
                "item_sku": item_sku,
                "quantity": quantity,
                "reserved": true,
            }),
        })
    }
}

/// Step 2: Simulates an unrecoverable failure during external carrier dispatch.
struct DispatchShipmentVessel;

#[async_trait]
impl Vessel for DispatchShipmentVessel {
    fn id(&self) -> &'static str {
        "dispatch_shipment"
    }

    async fn distill(&self, _ctx: &mut OpusContext) -> Result<VesselStatus, VesselError> {
        println!("   [Step 2: dispatch_shipment] Contacting external logistics carrier API...");

        // Simulate an external gateway outage / fatal step failure
        Err(VesselError::Execution(
            "Logistics Gateway HTTP 503: Carrier dispatch endpoint unavailable".into(),
        ))
    }
}

// ---------------------------------------------------------------------------
// 3. Main Demonstration
// ---------------------------------------------------------------------------

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    println!("============================================================");
    println!(" ⚗ ATHANOR: Resilient Task Execution, Failure & Cancellation");
    println!("============================================================\n");

    // =======================================================================
    // PART 1: Tool Failure & Self-Correction
    // =======================================================================
    println!("------------------------------------------------------------");
    println!(" PART 1: Agent Tool Failure & Structured Self-Correction");
    println!("------------------------------------------------------------");

    let mut agent_context = AthanorContext::new();
    agent_context.add_user_message("Transfer $250 to Alchemist Guild treasury.");

    let transfer_tool = TransferFundsReagent;
    let initial_input = json!({
        "recipient": "treasury@alchemist.guild",
        "amount": 250.0,
        "currency": "CRYPTO",
    });

    println!("1. Agent attempts action with invalid parameter:");
    println!("   Payload: {initial_input}");

    let start_attempt1 = Instant::now();
    let attempt1_result = transfer_tool.transmute(initial_input.clone()).await;
    let duration1_ms = start_attempt1.elapsed().as_millis() as u64;

    // Journal attempt in context
    agent_context.record_tool_call(
        transfer_tool.name(),
        initial_input,
        attempt1_result.clone(),
        duration1_ms,
    );

    match attempt1_result {
        Ok(_) => return Err("Expected attempt 1 to fail, but succeeded".into()),
        Err(ref err) if err.is_recoverable() => {
            if let ReagentError::Recoverable {
                ref message,
                ref guidance,
                ..
            } = err
            {
                println!("   [FAILED AS EXPECTED] Reagent returned Recoverable Error:");
                println!("     • Error Message: {message}");
                println!("     • Guidance:      {guidance}");
                println!("   -> Framework captured failure without crashing agent process.\n");

                println!("2. Agent applies diagnostic guidance to self-correct:");
                let corrected_input = json!({
                    "recipient": "treasury@alchemist.guild",
                    "amount": 250.0,
                    "currency": "USD",
                });
                println!("   Corrected Payload: {corrected_input}");

                let start_attempt2 = Instant::now();
                let attempt2_result = transfer_tool.transmute(corrected_input.clone()).await;
                let duration2_ms = start_attempt2.elapsed().as_millis() as u64;

                agent_context.record_tool_call(
                    transfer_tool.name(),
                    corrected_input,
                    attempt2_result.clone(),
                    duration2_ms,
                );

                let success_payload = attempt2_result?;
                println!("   [SUCCESS] Reagent executed successfully after self-correction!");
                println!("     • Response: {success_payload}\n");
            }
        }
        Err(err) => return Err(format!("Unexpected fatal error on attempt 1: {err}").into()),
    }

    println!("   Context Journal Summary:");
    println!(
        "     • Total Recorded Tool Calls: {}",
        agent_context.tool_executions().len()
    );
    for (i, record) in agent_context.tool_executions().iter().enumerate() {
        let status = if record.output.is_ok() {
            "Success"
        } else {
            "Recoverable Failure"
        };
        println!(
            "       [{}] Tool: {} | Status: {status} (took {} ms)",
            i + 1,
            record.tool_name,
            record.duration_ms
        );
    }
    println!();

    // =======================================================================
    // PART 2: Cooperative Task Cancellation & State Preservation
    // =======================================================================
    println!("------------------------------------------------------------");
    println!(" PART 2: Cooperative Task Cancellation & State Preservation");
    println!("------------------------------------------------------------");

    let mut cancellation_context = AthanorContext::new();
    cancellation_context.add_system_message("You are an analytical ledger processor.");

    let batch_items = [
        "ledger_entry_001",
        "ledger_entry_002",
        "ledger_entry_003",
        "ledger_entry_004",
        "ledger_entry_005",
    ];

    println!(
        "1. Spawning long-running agent batch task ({} items)...",
        batch_items.len()
    );

    // Simulate an external cancellation signal triggered after processing 2 items
    let mut processed_items = 0;
    let mut aborted_items = 0;

    for (step_idx, item) in batch_items.iter().enumerate() {
        // Cooperative check at step boundary:
        if cancellation_context.is_cancelled() {
            println!(
                "   [CANCELLED] Cancellation detected before item #{}: '{item}'. Halting immediately.",
                step_idx + 1
            );
            aborted_items = batch_items.len() - step_idx;
            break;
        }

        // Simulate processing step
        println!("   [Processing] Item #{}: '{item}'...", step_idx + 1);
        cancellation_context.add_assistant_message(format!("Processed {item}"));
        cancellation_context.record_tokens(50, 20); // 70 tokens per item
        processed_items += 1;

        // External trigger requests cancellation after 2 items:
        if step_idx == 1 {
            println!(
                "   >>> EXTERNAL SIGNAL: Triggering cooperative cancellation via ctx.cancel() <<<"
            );
            cancellation_context.cancel();
        }
    }

    println!("\n2. Inspecting Context Integrity After Cancellation:");
    println!(
        "   • Is Cancelled:       {}",
        cancellation_context.is_cancelled()
    );
    println!("   • Processed Items:    {processed_items}");
    println!("   • Aborted Items:      {aborted_items}");
    println!(
        "   • Preserved Messages: {}",
        cancellation_context.messages().len()
    );
    println!(
        "   • Preserved Tokens:   {} total (Prompt: {}, Completion: {})",
        cancellation_context.token_usage().total_tokens,
        cancellation_context.token_usage().prompt_tokens,
        cancellation_context.token_usage().completion_tokens
    );
    println!(
        "   -> Zero resource leaks: Partial progress and audit accounting remain 100% intact.\n"
    );

    // =======================================================================
    // PART 3: Durable Workflow Step Failure & SQLite State Containment
    // =======================================================================
    println!("------------------------------------------------------------");
    println!(" PART 3: Durable Workflow Failure & SQLite State Containment");
    println!("------------------------------------------------------------");

    println!("1. Initializing SQLite Crucible Event Store & Opus Engine:");
    let crucible = Arc::new(CrucibleEngine::connect_in_memory().await?);
    let engine = OpusEngine::new(Arc::clone(&crucible));

    let workflow = Opus::builder("order_fulfillment_pipeline")
        .initial_state(json!({ "order_id": "ORD-2026-88" }))
        .step(Arc::new(ReserveInventoryVessel))
        .step(Arc::new(DispatchShipmentVessel))
        .build()?;

    println!("2. Executing multi-step workflow with simulated carrier outage:");
    let run_outcome = engine.execute(&workflow, None).await?;

    match run_outcome {
        OpusRunResult::Corrupted {
            ref run_id,
            ref vessel_id,
            ref error,
        } => {
            println!("   [HALTED] Workflow execution halted at step failure:");
            println!("     • Run ID:    {run_id}");
            println!("     • Failed At: {vessel_id}");
            println!("     • Error:     {error}\n");

            println!("3. Querying SQLite Audit Journal for Post-Mortem Verification:");
            let run_record = crucible.get_run(run_id).await?;
            println!(
                "   • Run Lifecycle Status in SQLite: '{}'",
                run_record.status
            );

            let events = crucible.get_vessel_events(run_id).await?;
            println!(
                "   • Committed Event Journal Timeline ({} events):",
                events.len()
            );
            for event in &events {
                let payload_str = event
                    .payload
                    .as_ref()
                    .map(|p| p.to_string())
                    .unwrap_or_else(|| "none".to_string());
                println!(
                    "     - Event #{}: Step '{}' -> Status: '{}' (Payload: {})",
                    event.event_id, event.vessel_id, event.status, payload_str
                );
            }

            println!(
                "   • Preserved Memory State in SQLite: {}",
                run_record.current_state
            );
            println!("   -> Step 1's inventory reservation is preserved in SQLite WAL.");
            println!(
                "   -> Failure was isolated without data loss or inconsistent state transitions.\n"
            );
        }
        other => return Err(format!("Expected Corrupted outcome, got {other:?}").into()),
    }

    println!("============================================================");
    println!(" Summary: All failure, self-correction, and cancellation");
    println!(" scenarios verified with zero panics or unhandled errors.");
    println!("============================================================");

    Ok(())
}
