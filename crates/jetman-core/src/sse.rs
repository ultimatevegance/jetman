use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SseFrame {
    pub id: Option<String>,
    pub event: Option<String>,
    pub data: String,
    pub is_done: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallSummary {
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SseStreamSummary {
    pub provider_hint: Option<String>,
    pub frames: Vec<SseFrame>,
    pub assembled_text: String,
    pub reasoning_text: String,
    pub tool_calls: Vec<ToolCallSummary>,
    pub mcp_methods: Vec<String>,
    pub prompt_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
}

/// Parses an SSE (`text/event-stream`) or NDJSON stream into frames and
/// reconstructs LLM delta tokens, tool calls, and MCP JSON-RPC notifications.
pub fn parse_sse_stream(raw: &str) -> SseStreamSummary {
    let mut summary = SseStreamSummary::default();
    let mut cur_id: Option<String> = None;
    let mut cur_event: Option<String> = None;
    let mut cur_data: Vec<String> = Vec::new();

    let flush = |summary: &mut SseStreamSummary,
                 cur_id: &mut Option<String>,
                 cur_event: &mut Option<String>,
                 cur_data: &mut Vec<String>| {
        if cur_data.is_empty() && cur_event.is_none() {
            return;
        }
        let data = cur_data.join("\n");
        let is_done = data.trim() == "[DONE]";
        let frame = SseFrame {
            id: cur_id.take(),
            event: cur_event.take(),
            data: data.clone(),
            is_done,
        };
        cur_data.clear();
        if !is_done && let Ok(val) = serde_json::from_str::<serde_json::Value>(&data) {
            extract_semantic_fields(summary, &val);
        }
        summary.frames.push(frame);
    };

    for line in raw.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            flush(&mut summary, &mut cur_id, &mut cur_event, &mut cur_data);
            continue;
        }
        if line.starts_with(':') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("data:") {
            cur_data.push(rest.trim_start().to_string());
        } else if let Some(rest) = line.strip_prefix("event:") {
            cur_event = Some(rest.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("id:") {
            cur_id = Some(rest.trim().to_string());
        }
    }
    flush(&mut summary, &mut cur_id, &mut cur_event, &mut cur_data);
    summary
}

fn extract_semantic_fields(summary: &mut SseStreamSummary, val: &serde_json::Value) {
    // OpenAI / OpenAI-compatible Chat Completions chunks
    if let Some(choices) = val.get("choices").and_then(|c| c.as_array()) {
        if summary.provider_hint.is_none() {
            summary.provider_hint = Some("OpenAI-compatible SSE".into());
        }
        for choice in choices {
            if let Some(delta) = choice.get("delta") {
                if let Some(text) = delta.get("content").and_then(|v| v.as_str()) {
                    summary.assembled_text.push_str(text);
                }
                if let Some(reasoning) = delta
                    .get("reasoning_content")
                    .or_else(|| delta.get("reasoning"))
                    .and_then(|v| v.as_str())
                {
                    summary.reasoning_text.push_str(reasoning);
                }
                if let Some(calls) = delta.get("tool_calls").and_then(|v| v.as_array()) {
                    for call in calls {
                        let idx = call.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                        while summary.tool_calls.len() <= idx {
                            summary.tool_calls.push(ToolCallSummary {
                                name: String::new(),
                                arguments: String::new(),
                            });
                        }
                        if let Some(func) = call.get("function") {
                            if let Some(name) = func.get("name").and_then(|v| v.as_str()) {
                                summary.tool_calls[idx].name.push_str(name);
                            }
                            if let Some(args) = func.get("arguments").and_then(|v| v.as_str()) {
                                summary.tool_calls[idx].arguments.push_str(args);
                            }
                        }
                    }
                }
            }
        }
    }

    // Anthropic Messages SSE
    if let Some(kind) = val.get("type").and_then(|v| v.as_str())
        && kind == "content_block_delta"
    {
        if summary.provider_hint.is_none() {
            summary.provider_hint = Some("Anthropic SSE".into());
        }
        if let Some(delta) = val.get("delta") {
            if let Some(text) = delta.get("text").and_then(|v| v.as_str()) {
                summary.assembled_text.push_str(text);
            }
            if let Some(thinking) = delta.get("thinking").and_then(|v| v.as_str()) {
                summary.reasoning_text.push_str(thinking);
            }
        }
    }

    // Gemini SSE
    if let Some(candidates) = val.get("candidates").and_then(|v| v.as_array()) {
        if summary.provider_hint.is_none() {
            summary.provider_hint = Some("Gemini SSE".into());
        }
        for cand in candidates {
            if let Some(parts) = cand
                .get("content")
                .and_then(|c| c.get("parts"))
                .and_then(|p| p.as_array())
            {
                for part in parts {
                    if let Some(text) = part.get("text").and_then(|v| v.as_str()) {
                        summary.assembled_text.push_str(text);
                    }
                }
            }
        }
    }

    // MCP / JSON-RPC 2.0 over SSE
    if val.get("jsonrpc").and_then(|v| v.as_str()) == Some("2.0") {
        summary.provider_hint = Some("MCP / JSON-RPC 2.0".into());
        if let Some(method) = val.get("method").and_then(|v| v.as_str()) {
            summary.mcp_methods.push(method.to_string());
        }
    }

    // Token usage if reported
    if let Some(usage) = val.get("usage") {
        if let Some(p) = usage
            .get("prompt_tokens")
            .or_else(|| usage.get("input_tokens"))
            .and_then(|v| v.as_u64())
        {
            summary.prompt_tokens = Some(p);
        }
        if let Some(c) = usage
            .get("completion_tokens")
            .or_else(|| usage.get("output_tokens"))
            .and_then(|v| v.as_u64())
        {
            summary.completion_tokens = Some(c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reassembles_openai_sse_text_tool_calls_and_usage() {
        let stream = "\
data: {\"choices\":[{\"delta\":{\"content\":\"Hello \"}}]}\n\n\
data: {\"choices\":[{\"delta\":{\"content\":\"JetMan!\"}}]}\n\n\
data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"name\":\"get_weather\",\"arguments\":\"{\\\"city\\\":\"}}]}}]}\n\n\
data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"Tokyo\\\"}\"}}]}}],\"usage\":{\"prompt_tokens\":42,\"completion_tokens\":18}}\n\n\
data: [DONE]\n\n";

        let summary = parse_sse_stream(stream);
        assert_eq!(
            summary.provider_hint.as_deref(),
            Some("OpenAI-compatible SSE")
        );
        assert_eq!(summary.assembled_text, "Hello JetMan!");
        assert_eq!(summary.tool_calls.len(), 1);
        assert_eq!(summary.tool_calls[0].name, "get_weather");
        assert_eq!(summary.tool_calls[0].arguments, r#"{"city":"Tokyo"}"#);
        assert_eq!(summary.prompt_tokens, Some(42));
        assert_eq!(summary.completion_tokens, Some(18));
        assert_eq!(summary.frames.len(), 5);
        assert!(summary.frames[4].is_done);
    }
}
