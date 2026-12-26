//! One log line -> one normalized request. Event ids must equal the Python ids
//! byte for byte: the frozen history is keyed by them.

use crate::pricing::Components;
use chrono::{DateTime, FixedOffset, NaiveDateTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

pub const PROVIDERS: [&str; 3] = ["codex", "claude", "grok"];

/// The time on this computer's clock. Days and hours are counted in it.
#[cfg(not(test))]
pub fn local(at: DateTime<Utc>) -> DateTime<FixedOffset> {
    at.with_timezone(&chrono::Local).fixed_offset()
}

/// Tests read the same everywhere: they run in Korea.
#[cfg(test)]
pub fn local(at: DateTime<Utc>) -> DateTime<FixedOffset> {
    at.with_timezone(&FixedOffset::east_opt(9 * 3600).unwrap())
}

/// Python `datetime.isoformat()` in UTC: microseconds only when present.
pub fn iso(at: DateTime<Utc>) -> String {
    let format = if at.timestamp_subsec_micros() == 0 {
        SecondsFormat::Secs
    } else {
        SecondsFormat::Micros
    };
    at.to_rfc3339_opts(format, false)
}

fn stamp(value: &Value) -> Option<DateTime<Utc>> {
    let text = value.as_str()?;
    DateTime::parse_from_rfc3339(text)
        .map(|t| t.with_timezone(&Utc))
        .or_else(|_| {
            NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f").map(|t| t.and_utc())
        })
        .ok()
}

/// `json.dumps(value, sort_keys=True, separators=(",", ":"))`, ASCII-escaped.
fn python_json(value: &Value, out: &mut String) {
    match value {
        Value::String(s) => python_string(s, out),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                python_json(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            // serde_json's default map is a BTreeMap, so keys are already sorted.
            out.push('{');
            for (i, (key, item)) in map.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                python_string(key, out);
                out.push(':');
                python_json(item, out);
            }
            out.push('}');
        }
        other => out.push_str(&other.to_string()),
    }
}

fn python_string(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            _ => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }
    out.push('"');
}

fn digest(value: &Value) -> String {
    let mut text = String::new();
    python_json(value, &mut text);
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Python truthiness, for the `a or b or c` fallbacks.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn first(values: &[&Value]) -> Value {
    values
        .iter()
        .find(|v| truthy(v))
        .map_or(Value::Null, |v| (*v).clone())
}

/// A required count: a non-negative integer, or the record is invalid.
fn count(value: &Value) -> Option<i64> {
    value.as_i64().filter(|n| *n >= 0)
}

fn number(value: &Value) -> i64 {
    count(value).unwrap_or(0)
}

// Prompt and tool content is skipped by the parser, never decoded or kept.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Line<'a> {
    r#type: Value,
    timestamp: Value,
    #[serde(borrow)]
    payload: Option<&'a RawValue>,
    #[serde(borrow)]
    message: Option<&'a RawValue>,
    ctx: Value,
    #[serde(rename = "requestId")]
    request_id_camel: Value,
    request_id: Value,
    #[serde(rename = "sessionId")]
    session_id_camel: Value,
    session_id: Value,
    #[serde(rename = "_audit_timestamp")]
    audit_timestamp: Value,
    sid: Value,
    model_id: Value,
    msg: Value,
    ts: Value,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Payload {
    r#type: Value,
    id: Value,
    model: Value,
    turn_id: Value,
    timestamp: Value,
    info: Value,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Message {
    id: Value,
    model: Value,
    timestamp: Value,
    usage: Value,
}

fn nested<'a, T: Deserialize<'a> + Default>(raw: Option<&'a RawValue>) -> T {
    raw.and_then(|r| serde_json::from_str(r.get()).ok())
        .unwrap_or_default()
}

#[derive(Debug, Clone)]
pub struct Event {
    pub id: String,
    pub provider: &'static str,
    pub model: String,
    pub timestamp: String,
    pub day: String,
    pub tokens: Components,
    pub total: i64,
    pub uncertain: bool,
}

pub enum Outcome {
    /// Not a usage record.
    Skip,
    /// A usage record left out, counted under this reason.
    Reason(&'static str),
    Event(Event),
}

/// Parse one complete line. `Err` means the line is not valid JSON.
pub fn normalize(
    line: &[u8],
    provider: &'static str,
    state: &mut Map<String, Value>,
    source: &str,
) -> Result<Outcome, serde_json::Error> {
    if line.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        serde_json::from_slice::<serde::de::IgnoredAny>(line)?;
        return Ok(Outcome::Skip);
    }
    let record: Line = serde_json::from_slice(line)?;
    Ok(match provider {
        "codex" => codex(&record, state, source),
        "grok" => grok(&record, state, source),
        _ => claude(&record, source),
    })
}

fn codex(record: &Line, state: &mut Map<String, Value>, source: &str) -> Outcome {
    let kind = record.r#type.as_str().unwrap_or("");
    if !matches!(kind, "session_meta" | "turn_context" | "event_msg") {
        return Outcome::Skip;
    }
    let payload: Payload = nested(record.payload);
    if kind == "session_meta" {
        state.insert("session".into(), payload.id);
        if truthy(&payload.model) {
            state.insert("model".into(), payload.model);
        }
        return Outcome::Skip;
    }
    if kind == "turn_context" {
        for (key, value) in [("model", payload.model), ("turn", payload.turn_id)] {
            if truthy(&value) {
                state.insert(key.into(), value);
            }
        }
        return Outcome::Skip;
    }
    if payload.r#type != "token_count" {
        return Outcome::Skip;
    }
    let usage = &payload.info["last_token_usage"];
    if !usage.is_object() {
        return Outcome::Reason("missing_usage");
    }
    // Rate-limit updates repeat last_token_usage with unchanged cumulative usage.
    let cumulative = &payload.info["total_token_usage"];
    let signature = if cumulative.is_object() {
        Value::String(digest(cumulative))
    } else {
        Value::Null
    };
    if !signature.is_null() && state.get("cumulative") == Some(&signature) {
        return Outcome::Reason("repeat");
    }
    state.insert("cumulative".into(), signature.clone());
    let (Some(input), Some(output)) = (
        count(&usage["input_tokens"]),
        count(&usage["output_tokens"]),
    ) else {
        return Outcome::Reason("invalid_usage");
    };
    let cached = number(&usage["cached_input_tokens"]);
    let write = number(&usage["cache_write_input_tokens"]);
    if cached + write > input {
        return Outcome::Reason("invalid_usage");
    }
    let tokens = [input - cached - write, cached, 0, 0, write, output];
    let kept = |key: &str| state.get(key).cloned().unwrap_or(Value::Null);
    let model = first(&[&payload.model, &payload.info["model"], &kept("model")]);
    let at = stamp(&first(&[&record.timestamp, &payload.timestamp]));
    let turn = first(&[&payload.turn_id, &kept("turn")]);
    // Copied fork prefixes keep their original turn, so turn + counter identifies a
    // request. Without a turn the session (or file) scopes it.
    let identity = if !signature.is_null() && truthy(&turn) {
        json!([turn, signature])
    } else {
        let scope = first(&[&turn, &kept("session"), &json!(source)]);
        json!([scope, signature, at.map(iso), tokens])
    };
    finish("codex", identity, model, at, tokens, !truthy(&turn))
}

fn grok(record: &Line, state: &mut Map<String, Value>, source: &str) -> Outcome {
    let ctx = &record.ctx;
    let sid = first(&[&record.sid, &record.session_id]);
    let mut model = first(&[&ctx["model"], &ctx["model_id"], &record.model_id]);
    if let (true, Some(key)) = (truthy(&model), sid.as_str()) {
        let models = state.entry("models").or_insert_with(|| json!({}));
        models[key] = model.clone();
    }
    if first(&[&record.msg, &record.r#type]) != "shell.turn.inference_done" {
        return Outcome::Skip;
    }
    let (Some(input), Some(output)) = (
        count(&ctx["prompt_tokens"]),
        count(&ctx["completion_tokens"]),
    ) else {
        return Outcome::Reason("invalid_usage");
    };
    let cached = number(&first(&[
        &ctx["cached_prompt_tokens"],
        &ctx["cached_input_tokens"],
    ]));
    if cached > input {
        return Outcome::Reason("invalid_usage");
    }
    let tokens = [input - cached, cached, 0, 0, 0, output];
    if let (false, Some(key)) = (truthy(&model), sid.as_str()) {
        model = state
            .get("models")
            .and_then(|m| m.get(key))
            .cloned()
            .unwrap_or(Value::Null);
    }
    let at = stamp(&first(&[&record.ts, &record.timestamp]));
    let scope = first(&[&sid, &json!(source)]);
    let identity = json!([scope, record.ts, ctx["loop_index"], tokens]);
    let uncertain = !truthy(&sid) || ctx["loop_index"].is_null();
    finish("grok", identity, model, at, tokens, uncertain)
}

fn claude(record: &Line, source: &str) -> Outcome {
    if record.r#type != "assistant" {
        return Outcome::Skip;
    }
    let message: Message = nested(record.message);
    let usage = &message.usage;
    if !usage.is_object() {
        return Outcome::Skip;
    }
    let (Some(input), Some(output)) = (
        count(&usage["input_tokens"]),
        count(&usage["output_tokens"]),
    ) else {
        return Outcome::Reason("invalid_usage");
    };
    let detail = &usage["cache_creation"];
    let write_5m = number(&detail["ephemeral_5m_input_tokens"]);
    let write_1h = number(&detail["ephemeral_1h_input_tokens"]);
    let write = number(&usage["cache_creation_input_tokens"]);
    if write_5m + write_1h > write {
        return Outcome::Reason("invalid_usage");
    }
    let tokens = [
        input,
        number(&usage["cache_read_input_tokens"]),
        write_5m,
        write_1h,
        write - write_5m - write_1h,
        output,
    ];
    let recorded_at = [&record.timestamp, &message.timestamp]
        .into_iter()
        .find(|v| truthy(v))
        .unwrap_or(&record.audit_timestamp);
    let request = first(&[&message.id, &record.request_id_camel, &record.request_id]);
    let uncertain = !truthy(&request);
    let identity = if uncertain {
        let scope = first(&[&record.session_id_camel, &json!(source)]);
        json!([scope, recorded_at, tokens])
    } else {
        request
    };
    finish(
        "claude",
        identity,
        message.model,
        stamp(recorded_at),
        tokens,
        uncertain,
    )
}

fn finish(
    provider: &'static str,
    identity: Value,
    model: Value,
    at: Option<DateTime<Utc>>,
    tokens: Components,
    uncertain: bool,
) -> Outcome {
    let Some(at) = at else {
        return Outcome::Reason("invalid_timestamp");
    };
    let total = tokens.iter().sum();
    if total == 0 {
        return Outcome::Reason("zero");
    }
    Outcome::Event(Event {
        id: format!("{provider}:{}", digest(&identity)),
        provider,
        model: model
            .as_str()
            .filter(|m| !m.is_empty())
            .unwrap_or("unknown")
            .to_string(),
        timestamp: iso(at),
        day: local(at).date_naive().to_string(),
        tokens,
        total,
        uncertain,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(provider: &'static str, state: &mut Map<String, Value>, line: &str) -> Outcome {
        normalize(line.as_bytes(), provider, state, "/tmp/a.jsonl").unwrap()
    }

    #[test]
    fn python_compatible_digest() {
        // python3: digest({"b":[1,None],"a":"한\x7f\n😀"})
        let mut out = String::new();
        python_json(&json!({"b":[1,null],"a":"한\u{7f}\n😀"}), &mut out);
        assert_eq!(out, r#"{"a":"\ud55c\u007f\n\ud83d\ude00","b":[1,null]}"#);
    }

    #[test]
    fn isoformat_matches_python() {
        let at = |s: &str| iso(stamp(&json!(s)).unwrap());
        assert_eq!(at("2026-09-21T10:00:00Z"), "2026-09-21T10:00:00+00:00");
        assert_eq!(
            at("2026-09-21T19:00:00.120+09:00"),
            "2026-09-21T10:00:00.120000+00:00"
        );
        assert_eq!(
            at("2026-09-21T10:00:00.5"),
            "2026-09-21T10:00:00.500000+00:00"
        );
    }

    #[test]
    fn codex_repeats_and_fork_copies() {
        let usage = r#"{"type":"event_msg","timestamp":"2026-09-21T10:00:00Z","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":100,"output_tokens":10,"cached_input_tokens":20},"total_token_usage":{"total_tokens":110}}}}"#;
        let turn = r#"{"type":"turn_context","payload":{"model":"gpt-6-astra","turn_id":"t"}}"#;
        let (mut a, mut b) = (Map::new(), Map::new());
        run("codex", &mut a, turn);
        run("codex", &mut b, turn);
        let (Outcome::Event(x), Outcome::Event(y)) =
            (run("codex", &mut a, usage), run("codex", &mut b, usage))
        else {
            panic!()
        };
        assert_eq!(x.id, y.id);
        assert_eq!(
            (x.tokens, x.model.as_str()),
            ([80, 20, 0, 0, 0, 10], "gpt-6-astra")
        );
        assert!(matches!(
            run("codex", &mut a, usage),
            Outcome::Reason("repeat")
        ));
    }

    #[test]
    fn claude_content_with_a_broken_surrogate_is_still_counted() {
        let line = r#"{"type":"assistant","timestamp":"2026-09-21T16:00:00Z","message":{"id":"m","model":"claude-opus-5-6","content":[{"text":"\ud83d"}],"usage":{"input_tokens":1,"output_tokens":2,"cache_creation_input_tokens":5,"cache_creation":{"ephemeral_1h_input_tokens":3}}}}"#;
        let Outcome::Event(e) = run("claude", &mut Map::new(), line) else {
            panic!()
        };
        assert_eq!(e.tokens, [1, 0, 0, 3, 2, 2]);
        assert_eq!(e.day, "2026-09-22"); // Korean date
        assert!(!e.uncertain);
    }

    #[test]
    fn negative_or_fractional_counts_are_invalid() {
        for n in ["-1", "1.5", "true"] {
            let line = format!(
                r#"{{"type":"assistant","message":{{"usage":{{"input_tokens":{n},"output_tokens":2}}}}}}"#
            );
            assert!(matches!(
                run("claude", &mut Map::new(), &line),
                Outcome::Reason("invalid_usage")
            ));
        }
    }
}
