use boa_engine::{Context, Source};
use serde_json::Value;
use std::io::{self, Read};

const TABLE_LIMIT: usize = 256 * 1024;

pub(super) fn run() -> Option<Value> {
    let mut input = Vec::new();
    io::stdin().take(262145).read_to_end(&mut input).ok()?;
    if input.len() > 262144 {
        return None;
    }
    let job: Value = serde_json::from_slice(&input).ok()?;
    let body = job["body"].as_str()?;
    if body.len() > 12000 {
        return None;
    }
    let script = format!("(function(reads, quotes, decimal){{'use strict';\n{body}\n}})");
    let mut cx = Context::builder().can_block(false).build().ok()?;
    if job["mode"] == "syntax" {
        // Parse the exact same wrapper without evaluating any guest code.
        return Some(Value::Bool(
            boa_engine::Script::parse(Source::from_bytes(&script), None, &mut cx).is_ok(),
        ));
    }
    // Parse the detached data in a separate evaluation. Book fields are
    // JSON data, never JavaScript object literal syntax or live callbacks.
    let json = serde_json::to_string(&(job["reads"].as_array()?, &job["quotes"])).ok()?;
    let src = format!("JSON.parse({})", serde_json::to_string(&json).ok()?);
    let limits = cx.runtime_limits_mut();
    limits.set_loop_iteration_limit(50000);
    limits.set_recursion_limit(64);
    limits.set_stack_size_limit(4096);
    let data = cx.eval(Source::from_bytes(&src)).ok()?.as_object()?.clone();
    let reads = data.get(0u32, &mut cx).ok()?;
    let quotes = data.get(1u32, &mut cx).ok()?;
    let decimal = cx
        .eval(Source::from_bytes(include_str!("decimal.js")))
        .ok()?;
    // Capture intrinsics before the guest runs. Plain JSON would silently
    // replace nonfinite results with null and throw on exact integers.
    let stringify = cx
        .eval(Source::from_bytes(
            r#"
        ((encode, finite, integer, safe, decimal, unbox) => value => encode(value, (_, v) => {
            // JSON unboxes Number objects *after* its replacer runs. Extract
            // the intrinsic value first, ignoring guest conversion hooks.
            if (v !== null && typeof v === 'object') {
                try { v = unbox(v); } catch { /* ordinary object */ }
            }
            if (typeof v === 'number' && (!finite(v) || (integer(v) && !safe(v)))) {
                throw new Error('unsafe number');
            }
            return typeof v === 'bigint' ? decimal(v) : v;
        }))(JSON.stringify, Number.isFinite, Number.isInteger, Number.isSafeInteger, String, Function.prototype.call.bind(Number.prototype.valueOf))
    "#,
        ))
        .ok()?;
    let func = cx.eval(Source::from_bytes(&script)).ok()?;
    let Ok(result) = func.as_callable()?.call(
        &boa_engine::JsValue::undefined(),
        &[reads, quotes, decimal],
        &mut cx,
    ) else {
        // Never send a thrown value or stack trace through the pipe.
        return Some(serde_json::json!({"script_failed": true}));
    };
    encode_result(&job, result, stringify, &mut cx)
        .or_else(|| Some(serde_json::json!({"invalid_result": true})))
}

fn encode_result(
    job: &Value,
    result: boa_engine::JsValue,
    stringify: boa_engine::JsValue,
    cx: &mut Context,
) -> Option<Value> {
    // A promise would silently serialize as an empty object.
    let mode = job["mode"].as_str().unwrap_or("answer");
    if result.is_promise() || (mode != "answer" && (result.is_string() || result.is_bigint())) {
        return None;
    }
    // A natural-language answer is displayed as plain text, never as Markdown.
    if let Some(text) = result.as_string() {
        return (text.len() <= 8192)
            .then(|| text.to_std_string().ok())
            .flatten()
            .map(Value::String);
    }
    if let Some(n) = result.as_bigint() {
        let decimal = n.to_string();
        return (decimal.len() <= 8192).then_some(Value::String(decimal));
    }
    let json = stringify
        .as_callable()?
        .call(&boa_engine::JsValue::undefined(), &[result], cx)
        .ok()?;
    let s = json.as_string()?;
    if mode != "answer" {
        // A successful guest result always travels as a string. Only the
        // worker can send this control object, never guest-provided JSON.
        let overflow = || (mode == "table").then(|| serde_json::json!({"output_too_large": true}));
        if s.len() > TABLE_LIMIT {
            return overflow();
        }
        let value: Value = serde_json::from_str(&s.to_std_string().ok()?).ok()?;
        let flat = flat_output(mode, &value)?;
        // Boa counts UTF-16 code units. The host limits UTF-8 bytes.
        if flat.len() > TABLE_LIMIT {
            return overflow();
        }
        return Some(Value::String(flat));
    }
    if s.len() > 8192 {
        return None;
    }
    let rendered = s.to_std_string().ok()?;
    if rendered.len() > 8192 {
        return None;
    }
    Some(Value::String(rendered))
}

// Send inert rows, never nested guest JSON for the parent to parse. The
// parent validates dimensions, limits and format independently.
fn flat_output(mode: &str, value: &Value) -> Option<String> {
    let rows = value.as_array()?;
    let mut output = Vec::new();
    for row in rows {
        let cells = match mode {
            "timestamps" => vec![row.as_str()?.to_owned()],
            "table" => row
                .as_array()?
                .iter()
                .map(|cell| match cell {
                    Value::String(v) => Some(v.clone()),
                    Value::Number(_) | Value::Bool(_) => Some(cell.to_string()),
                    Value::Null => Some(String::new()),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?,
            _ => return None,
        };
        if cells.is_empty() || cells.iter().any(|v| v.chars().any(char::is_control)) {
            return None;
        }
        output.push(cells.join("\t"));
    }
    Some(output.join("\n"))
}
