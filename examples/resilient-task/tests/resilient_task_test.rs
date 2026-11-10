use std::sync::Arc;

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

#[reagent(name = "transfer_funds")]
async fn transfer_funds(
    recipient: String,
    amount: f64,
    currency: String,
) -> Result<serde_json::Value, ReagentError> {
    if amount <= 0.0 {
        return Err(ReagentError::invalid_input("Amount must be positive"));
    }

    match currency.to_uppercase().as_str() {
        "USD" | "EUR" => Ok(json!({
            "status": "settled",
            "recipient": recipient,
            "amount": amount,
            "currency": currency.to_uppercase(),
        })),
        "CRYPTO" => Err(ReagentError::recoverable(
            "Crypto settlement currently disabled",
            "Use fiat currency 'USD' or 'EUR'",
        )),
        unsupported => Err(ReagentError::fatal(format!(
            "Unsupported currency '{unsupported}'"
        ))),
    }
}

struct StepOnePass;

#[async_trait]
impl Vessel for StepOnePass {
    fn id(&self) -> &'static str {
        "step_one_pass"
    }

    async fn distill(&self, ctx: &mut OpusContext) -> Result<VesselStatus, VesselError> {
        ctx.set("allocated_resource", true)
            .map_err(|e| VesselError::Execution(e.to_string()))?;

        Ok(VesselStatus::Transmuted {
            output: json!({ "allocated": true }),
        })
    }
}

struct StepTwoFail;

#[async_trait]
impl Vessel for StepTwoFail {
    fn id(&self) -> &'static str {
        "step_two_fail"
    }

    async fn distill(&self, _ctx: &mut OpusContext) -> Result<VesselStatus, VesselError> {
        Err(VesselError::Execution(
            "Simulated network timeout during step two".into(),
        ))
    }
}

#[tokio::test]
async fn test_recoverable_tool_error_and_self_correction() {
    let tool = TransferFundsReagent;
    let mut ctx = AthanorContext::new();

    // 1. Initial attempt with invalid currency
    let bad_input = json!({
        "recipient": "treasury@test.org",
        "amount": 100.0,
        "currency": "CRYPTO",
    });

    let res1 = tool.transmute(bad_input.clone()).await;
    assert!(res1.is_err());
    let err = res1.unwrap_err();
    assert!(err.is_recoverable());

    if let ReagentError::Recoverable { guidance, .. } = &err {
        assert!(guidance.contains("Use fiat currency 'USD' or 'EUR'"));
    } else {
        panic!("Expected Recoverable error");
    }

    ctx.record_tool_call("transfer_funds", bad_input, Err(err), 15);

    // 2. Self-corrected attempt with USD
    let good_input = json!({
        "recipient": "treasury@test.org",
        "amount": 100.0,
        "currency": "USD",
    });

    let res2 = tool.transmute(good_input.clone()).await;
    assert!(res2.is_ok());
    let output = res2.unwrap();
    assert_eq!(output["status"], "settled");
    assert_eq!(output["currency"], "USD");

    ctx.record_tool_call("transfer_funds", good_input, Ok(output), 12);

    assert_eq!(ctx.tool_executions().len(), 2);
    assert!(ctx.tool_executions()[0].output.is_err());
    assert!(ctx.tool_executions()[1].output.is_ok());
}

#[test]
fn test_context_cooperative_cancellation_preserves_state() {
    let mut ctx = AthanorContext::new();
    assert!(!ctx.is_cancelled());

    ctx.add_user_message("Process batch");
    ctx.record_tokens(100, 50);

    // Trigger cooperative cancellation
    ctx.cancel();
    assert!(ctx.is_cancelled());

    // Verify context state is preserved
    assert_eq!(ctx.messages().len(), 1);
    assert_eq!(ctx.token_usage().total_tokens, 150);
    assert_eq!(ctx.token_usage().prompt_tokens, 100);
    assert_eq!(ctx.token_usage().completion_tokens, 50);
}

#[tokio::test]
async fn test_durable_workflow_failure_persists_sqlite_event_log() {
    let crucible = Arc::new(
        CrucibleEngine::connect_in_memory()
            .await
            .expect("Crucible in-memory connection"),
    );
    let engine = OpusEngine::new(Arc::clone(&crucible));

    let workflow = Opus::builder("test_resilient_workflow")
        .initial_state(json!({ "started": true }))
        .step(Arc::new(StepOnePass))
        .step(Arc::new(StepTwoFail))
        .build()
        .expect("Build workflow");

    let result = engine.execute(&workflow, None).await.expect("Execute run");

    match result {
        OpusRunResult::Corrupted {
            run_id,
            vessel_id,
            error,
        } => {
            assert_eq!(vessel_id, "step_two_fail");
            assert!(error.contains("Simulated network timeout"));

            // Verify run record in SQLite
            let run = crucible.get_run(&run_id).await.expect("Get run");
            assert_eq!(run.status, "Failed");

            // Verify prior state was preserved
            assert_eq!(run.current_state["allocated_resource"], true);

            // Verify event timeline in SQLite
            let events = crucible
                .get_vessel_events(&run_id)
                .await
                .expect("Get events");
            assert!(events.len() >= 4);

            let last_event = events.last().unwrap();
            assert_eq!(last_event.status, "Corrupted");
            assert_eq!(last_event.vessel_id, "step_two_fail");
        }
        other => panic!("Expected Corrupted result, got: {:?}", other),
    }
}
