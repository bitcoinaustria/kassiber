use boa_engine::{Context, Source};
use serde_json::Value;
use std::io::{self, Read};

pub(super) fn run() -> Option<String> {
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
    // Parse the detached data in a separate evaluation. Book fields are
    // JSON data, never JavaScript object literal syntax or live callbacks.
    let json = serde_json::to_string(job["reads"].as_array()?).ok()?;
    let src = format!("JSON.parse({})", serde_json::to_string(&json).ok()?);
    let mut cx = Context::builder().can_block(false).build().ok()?;
    let limits = cx.runtime_limits_mut();
    limits.set_loop_iteration_limit(50000);
    limits.set_recursion_limit(64);
    limits.set_stack_size_limit(4096);
    let reads = cx.eval(Source::from_bytes(&src)).ok()?;
    let script = format!("(function(reads){{'use strict';\n{body}\n}})");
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
    let result = func
        .as_callable()?
        .call(&boa_engine::JsValue::undefined(), &[reads], &mut cx)
        .ok()?;
    // A promise would silently serialize as an empty object.
    if result.is_promise() {
        return None;
    }
    // A natural-language answer is displayed as plain text, never as Markdown.
    if let Some(text) = result.as_string() {
        return (text.len() <= 8192)
            .then(|| text.to_std_string().ok())
            .flatten();
    }
    if let Some(n) = result.as_bigint() {
        let decimal = n.to_string();
        return (decimal.len() <= 8192).then_some(decimal);
    }
    let json = stringify
        .as_callable()?
        .call(&boa_engine::JsValue::undefined(), &[result], &mut cx)
        .ok()?;
    let s = json.as_string()?;
    if s.len() > 8192 {
        return None;
    }
    let rendered = s.to_std_string().ok()?;
    if rendered.len() > 8192 {
        return None;
    }
    Some(rendered)
}
