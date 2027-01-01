//! Single-use, pipe-only OI Kit agent. No provider credentials or book handles.
//! The host retains the exact provider wire items (including opaque reasoning),
//! and independently validates every dispatch against the original response.
mod compute;

#[global_allocator]
static HEAP: kassiber_ipc::sandbox::WorkerAllocator = kassiber_ipc::sandbox::WorkerAllocator::new();

use anyhow::{Context, Result, ensure};
use async_trait::async_trait;
use oi_kit_agent::{
    inference::{
        InferenceEffect, InferenceRequestPreparer, InferenceRunner, PreparedInferenceRequest,
    },
    machine::{EffectHandler, MachineSession, SessionLoader, StateMachine, Step},
    max_turns::MaxTurnsOperation,
    operation::{Emitter, InferenceInput, MachineEffect, ends_turn, trailing_error},
    tool::{ToolOperation, ToolProvider},
};
use oi_kit_provider_types::{
    base::{MessageStream, Provider, stream_from_single_message},
    conversation::{
        Conversation,
        message::{Message, MessageErrorKind},
        token_usage::ProviderUsage,
    },
    errors::ProviderError,
    model::ModelConfig,
};
use rmcp::model::{CallToolRequestParams, CallToolResult, ErrorData, Tool};
use serde_json::{Value, json};
use std::io::{BufRead, Read, Write, stdin, stdout};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

fn read() -> Result<Value> {
    let mut line = String::new();
    stdin()
        .lock()
        .take(16 * 1024 * 1024 + 1)
        .read_line(&mut line)?;
    ensure!(line.ends_with('\n'));
    Ok(serde_json::from_str(&line)?)
}
fn send(request: Value) -> Result<()> {
    writeln!(stdout().lock(), "{request}")?;
    Ok(stdout().flush()?)
}
fn string(v: &Value) -> Result<&str> {
    v.as_str().context("missing string")
}

// Only native, ephemeral instructions cross the pipe. User history, system
// instructions and opaque provider items are bound to the turn by the host.
struct Instructions;
#[async_trait]
impl InferenceRequestPreparer<Session> for Instructions {
    async fn prepare(
        &self,
        _: &Session,
        _: &Conversation,
        input: InferenceInput,
    ) -> Result<PreparedInferenceRequest> {
        Ok(PreparedInferenceRequest {
            system_prompt: input.moim_parts.join("\n\n"),
            tools: input.tools,
            additional_messages: vec![],
        })
    }
}
// The last result of each batch records byte lengths of the large read
// projections released for replay. Keep the two newest batches even if
// they exceed the target. Receipts and other protected items have no index.
fn omitted_reads(messages: &[Message]) -> Result<usize> {
    let mut bytes = 0u64;
    let mut omitted = 0;
    for (age, batch) in messages
        .iter()
        .rev()
        .filter(|m| m.is_tool_response())
        .enumerate()
    {
        let response = batch
            .content
            .iter()
            .rev()
            .find_map(|c| c.as_tool_response())
            .context("batch")?;
        let result = response
            .tool_result
            .as_ref()
            .map_err(|_| anyhow::anyhow!("transport failed"))?;
        let sizes = result
            .structured_content
            .as_ref()
            .and_then(|v| v["reads"].as_array())
            .context("read sizes")?;
        for size in sizes.iter().rev() {
            bytes = bytes.saturating_add(size.as_u64().context("size")?);
            if age >= 2 && bytes > 96 * 1024 {
                omitted += 1;
            }
        }
    }
    Ok(omitted)
}

struct Transport;
#[async_trait]
impl Provider for Transport {
    fn get_name(&self) -> &str {
        "kassiber"
    }
    async fn stream(
        &self,
        model: &ModelConfig,
        system: &str,
        messages: &[Message],
        _: &[Tool],
    ) -> Result<MessageStream, ProviderError> {
        let infer = || -> Result<_> {
            send(json!({"infer":system, "omit":omitted_reads(messages)?}))?;
            // Only turn-local references and granted dispatch names cross
            // the pipe. An empty list ends inference, even for a text answer.
            let mut msg = Message::assistant();
            for item in read()?.as_array().context("calls")? {
                let call = CallToolRequestParams::new(string(&item["name"])?.to_owned());
                msg = msg.with_tool_request(string(&item["id"])?, Ok(call));
            }
            let usage = ProviderUsage::new(model.model_name.clone(), Default::default());
            Ok(stream_from_single_message(msg, usage))
        };
        infer().map_err(|_| ProviderError::ExecutionError("transport failed".into()))
    }
}

struct Session(Arc<Conversation>);
impl MachineSession for Session {
    fn id(&self) -> &str {
        "turn"
    }
    fn conversation(&self) -> Option<&Conversation> {
        Some(&self.0)
    }
}
fn catalog(names: &Value) -> Result<Vec<Tool>> {
    let names = names
        .as_array()
        .context("tools")?
        .iter()
        .map(string)
        .collect::<Result<std::collections::BTreeSet<_>>>()?;
    Ok(names
        .into_iter()
        .map(|name| Tool::new_with_raw(name.to_owned(), None, serde_json::Map::new()))
        .collect())
}

// The rejection handler gets no financial authority. It lets the host return
// the same validation, duplicate-ID and load hints as the rest of the catalog.
const REJECT: &str = "kassiber_rejected_call";

fn tool_result(reply: &Value) -> Result<CallToolResult> {
    let result = json!({"reads": reply["reads"].as_array().context("read sizes")?});
    Ok(if reply["ok"].as_bool().context("outcome")? {
        CallToolResult::structured(result)
    } else {
        CallToolResult::structured_error(result)
    })
}

#[test]
fn native_operations_see_failed_tools_even_at_the_end_of_a_batch() {
    use oi_kit_agent::inference::ends_with_successful_tool_response;
    let success = tool_result(&json!({"ok":true,"reads":[]})).unwrap();
    let failure = tool_result(&json!({"ok":false,"reads":[2048]})).unwrap();
    let batch = Message::user().with_tool_response("first", Ok(success));
    assert!(ends_with_successful_tool_response(std::slice::from_ref(
        &batch
    )));
    let mixed = batch.with_tool_response("second", Ok(failure));
    assert!(!ends_with_successful_tool_response(&[mixed]));
}

struct Catalog(Mutex<Vec<Tool>>);
#[async_trait]
impl ToolProvider<Session> for Catalog {
    async fn tools(&self, _: &Session) -> Result<Vec<Tool>> {
        let mut tools = self.0.lock().unwrap().clone();
        tools.push(Tool::new_with_raw(REJECT, None, serde_json::Map::new()));
        Ok(tools)
    }
    async fn call(
        &self,
        _: &Session,
        id: &str,
        call: CallToolRequestParams,
        _: &Emitter,
    ) -> Result<CallToolResult, ErrorData> {
        let execute = || -> Result<_> {
            send(json!({"id":id,"name":call.name}))?;
            // The host releases newly loaded definitions together, after
            // every call against the previous advertisement has finished.
            let reply = read()?;
            if !reply["tools"].is_null() {
                *self.0.lock().unwrap() = catalog(&reply["tools"])?;
            }
            tool_result(&reply)
        };
        execute().map_err(|_| ErrorData::internal_error("host failed", None))
    }
}
// The machine owns the loop. Apply its messages on the next load, once
// the previous immutable snapshot has dropped, without copying history.
struct Runtime(Mutex<(Arc<Conversation>, Vec<Message>)>);
#[async_trait]
impl SessionLoader<Session> for Runtime {
    async fn load(&self, _: &str) -> Result<Session> {
        let mut state = self.0.lock().unwrap();
        let (history, pending) = &mut *state;
        Arc::make_mut(history).extend(pending.drain(..));
        Ok(Session(history.clone()))
    }
}
#[async_trait]
impl EffectHandler<Session, Effect> for Runtime {
    async fn apply_effects(&self, _: &Session, effects: &mut [Effect], _: &Emitter) -> Result<()> {
        self.0
            .lock()
            .unwrap()
            .1
            .extend(effects.iter_mut().filter_map(|e| e.0.take()));
        Ok(())
    }
}
struct Effect(Option<Message>);
impl From<Message> for Effect {
    fn from(m: Message) -> Self {
        Self(Some(m.with_generated_id_if_missing()))
    }
}
impl MachineEffect for Effect {
    fn ensure_message_ids(&mut self) {}
}
impl InferenceEffect for Effect {
    fn record_usage(_: ProviderUsage) -> Self {
        // The host records real usage and receipts at the network boundary.
        Self(None)
    }
}

async fn agent() -> Result<()> {
    let init = read()?;
    let tools = catalog(&init["tools"])?;
    let limit = init["limit"].as_u64().context("limit")?;
    ensure!((1..=100).contains(&limit));
    // The entire pre-turn transcript is one immutable host reference.
    let history = vec![Message::user().with_text("[host transcript]")];
    let runtime = Runtime(Mutex::new((
        Arc::new(Conversation::new_unvalidated(history)),
        Vec::new(),
    )));
    let catalog = Arc::new(Catalog(Mutex::new(tools)));
    let cancel = CancellationToken::new();
    let emit = Emitter::new(tokio::sync::mpsc::unbounded_channel().0, cancel.clone());
    let machine = StateMachine::<Session, Effect>::new(
        vec![
            Step::Operation(Arc::new(ToolOperation::new().with_provider(catalog))),
            Step::Operation(Arc::new(MaxTurnsOperation::new(limit as u32))),
            Step::Inference(Arc::new(
                InferenceRunner::new(Arc::new(Transport), ModelConfig::new("kassiber"))
                    .with_request_preparer(Arc::new(Instructions)),
            )),
        ],
        cancel,
    );
    let Session(history) = machine.run(&runtime, "turn", &emit).await?;
    let exhausted = trailing_error(&history) == Some(MessageErrorKind::ResourceExhausted);
    ensure!(exhausted || ends_turn(history.messages()));
    send(json!({"done":exhausted}))
}

fn main() -> std::process::ExitCode {
    let compute = std::env::args_os().nth(1).is_some_and(|s| s == "compute");
    let ok = kassiber_ipc::sandbox::restrict_worker().is_ok()
        && if compute {
            // Same cumulative Rust heap limit under every OS sandbox.
            HEAP.limit(512 * 1024 * 1024);
            compute::run().is_some_and(|value| !HEAP.denied() && send(Value::String(value)).is_ok())
        } else {
            futures::executor::block_on(agent()).is_ok()
        };
    if ok {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}
