//! `ChatModel` 的快照 `RolloutRecord` 回放与工具生命周期归并（独立拆文件以严守单文件 500 行预算）。

use serde_json::Value;
use zhuye_protocol::{MessageRole, RolloutRecord, ToolExecutionPhase};

use super::super::{
    extract_text, has_goal_continuation_marker, pretty_json, strip_injected_system_blocks,
};
use super::{ChatItem, ChatModel, Role, ToolState};

impl ChatModel {
    fn upsert_tool_use(&mut self, call_id: String, tool_name: String, args: String) {
        if !call_id.is_empty()
            && let Some(slot) = self.tool_nodes.get(&call_id).copied()
            && let Some(ChatItem::ToolCall {
                tool_name: slot_name,
                args: slot_args,
                ..
            }) = self.items.get_mut(slot)
        {
            if !tool_name.is_empty() && (slot_name.is_empty() || slot_name == "tool") {
                *slot_name = tool_name;
            }
            if !args.is_empty() {
                *slot_args = args;
            }
            return;
        }
        let slot = self.items.len();
        self.items.push(ChatItem::ToolCall {
            call_id: call_id.clone(),
            tool_name: if tool_name.is_empty() {
                "tool".into()
            } else {
                tool_name
            },
            args,
            output: String::new(),
            state: ToolState::Done,
            is_error: false,
            elapsed_ms: None,
        });
        if !call_id.is_empty() {
            self.tool_nodes.insert(call_id, slot);
        }
    }

    fn apply_tool_result(
        &mut self,
        call_id: &str,
        content: &Value,
        is_error: bool,
        elapsed_ms: Option<u64>,
    ) {
        let output = extract_text(content);
        if !call_id.is_empty()
            && let Some(slot) = self.tool_nodes.get(call_id).copied()
            && let Some(ChatItem::ToolCall {
                output: slot_out,
                state,
                is_error: slot_err,
                elapsed_ms: slot_ms,
                ..
            }) = self.items.get_mut(slot)
        {
            if !output.is_empty() {
                *slot_out = output;
            }
            *state = ToolState::Done;
            if is_error {
                *slot_err = true;
            }
            if elapsed_ms.is_some() {
                *slot_ms = elapsed_ms;
            }
            return;
        }
        let slot = self.items.len();
        self.items.push(ChatItem::ToolCall {
            call_id: call_id.to_string(),
            tool_name: "tool".into(),
            args: String::new(),
            output,
            state: ToolState::Done,
            is_error,
            elapsed_ms,
        });
        if !call_id.is_empty() {
            self.tool_nodes.insert(call_id.to_string(), slot);
        }
    }

    pub(super) fn apply_record(&mut self, record: &RolloutRecord) {
        match record {
            RolloutRecord::Message { role, content, .. } => match role {
                MessageRole::User => {
                    let raw = extract_text(content);
                    let cleaned = strip_injected_system_blocks(&raw);
                    if cleaned.is_empty() {
                        if has_goal_continuation_marker(&raw) {
                            self.items.push(ChatItem::Notice {
                                text: "目标自动续跑".into(),
                            });
                        }
                        return;
                    }
                    self.items.push(ChatItem::Message {
                        role: Role::User,
                        text: cleaned,
                    });
                }
                MessageRole::Assistant => self.apply_assistant_content(content),
                MessageRole::System => {
                    let cleaned = strip_injected_system_blocks(&extract_text(content));
                    if !cleaned.is_empty() {
                        self.items.push(ChatItem::Message {
                            role: Role::System,
                            text: cleaned,
                        });
                    }
                }
                MessageRole::Tool => self.apply_tool_message_content(content),
            },
            RolloutRecord::ToolExecution {
                call_id,
                tool_name,
                phase,
                is_error,
                ..
            } => {
                let next_state = match phase {
                    ToolExecutionPhase::Started => ToolState::Running,
                    ToolExecutionPhase::Completed | ToolExecutionPhase::Unknown => ToolState::Done,
                };
                // 修复原因/依据：rollout 对每次调用成对写入 started/completed 生命周期记录，
                // 按 call_id 就地归并可避免重复渲染裸工具卡片。
                if let Some(slot) = self.tool_nodes.get(call_id).copied()
                    && let Some(ChatItem::ToolCall {
                        tool_name: slot_name,
                        state,
                        is_error: slot_err,
                        ..
                    }) = self.items.get_mut(slot)
                {
                    if !tool_name.is_empty() && (slot_name.is_empty() || slot_name == "tool") {
                        slot_name.clone_from(tool_name);
                    }
                    *state = next_state;
                    if let Some(err) = is_error {
                        *slot_err = *err || *slot_err;
                    }
                    return;
                }
                let slot = self.items.len();
                self.items.push(ChatItem::ToolCall {
                    call_id: call_id.clone(),
                    tool_name: tool_name.clone(),
                    args: String::new(),
                    output: String::new(),
                    state: next_state,
                    is_error: is_error.unwrap_or(false),
                    elapsed_ms: None,
                });
                self.tool_nodes.insert(call_id.clone(), slot);
            }
            RolloutRecord::Compaction { removed_count, .. } => self.items.push(ChatItem::Notice {
                text: format!("上下文已压缩（移除 {removed_count} 条）"),
            }),
            RolloutRecord::InputDisposition {
                disposition,
                reason,
                ..
            } if disposition == "promoted" => {
                if let Some(hint) = promoted_disposition_notice(reason) {
                    self.items.push(ChatItem::Notice { text: hint.into() });
                }
            }
            _ => {}
        }
    }

    fn apply_assistant_content(&mut self, content: &Value) {
        let Value::Array(blocks) = content else {
            let text = extract_text(content);
            if !text.trim().is_empty() {
                self.items.push(ChatItem::Message {
                    role: Role::Assistant,
                    text,
                });
            }
            return;
        };
        let mut text_buf = Vec::new();
        let flush = |items: &mut Vec<ChatItem>, buf: &mut Vec<String>| {
            if !buf.is_empty() {
                let joined = buf.join("\n");
                buf.clear();
                if !joined.trim().is_empty() {
                    items.push(ChatItem::Message {
                        role: Role::Assistant,
                        text: joined,
                    });
                }
            }
        };
        for block in blocks {
            if let Some(s) = block.as_str() {
                if !s.is_empty() {
                    text_buf.push(s.to_string());
                }
                continue;
            }
            let Some(obj) = block.as_object() else {
                continue;
            };
            let kind = obj.get("type").and_then(Value::as_str).unwrap_or("");
            match kind {
                "thinking" => {
                    flush(&mut self.items, &mut text_buf);
                    let t = obj
                        .get("thinking")
                        .or_else(|| obj.get("text"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if !t.trim().is_empty() {
                        self.items.push(ChatItem::Thinking {
                            text: t.to_string(),
                        });
                    }
                }
                "tool_use" => {
                    flush(&mut self.items, &mut text_buf);
                    let cid = obj
                        .get("id")
                        .or_else(|| obj.get("call_id"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let name = obj
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("tool")
                        .to_string();
                    let args = obj
                        .get("input")
                        .or_else(|| obj.get("args"))
                        .map(pretty_json)
                        .unwrap_or_default();
                    self.upsert_tool_use(cid, name, args);
                }
                "tool_result" => {
                    flush(&mut self.items, &mut text_buf);
                    let (cid, out, is_err, elapsed_ms) = extract_tool_result_fields(obj);
                    self.apply_tool_result(cid, out, is_err, elapsed_ms);
                }
                "diff" => {
                    if let Some(d) = obj.get("unified_diff").and_then(Value::as_str) {
                        text_buf.push(d.to_string());
                    }
                }
                _ => {
                    if let Some(t) = obj.get("text").and_then(Value::as_str) {
                        if !t.is_empty() {
                            text_buf.push(t.to_string());
                        }
                    } else if kind == "image" {
                        text_buf.push("[图片]".to_string());
                    }
                }
            }
        }
        flush(&mut self.items, &mut text_buf);
    }

    fn apply_tool_message_content(&mut self, content: &Value) {
        let Value::Array(blocks) = content else {
            return;
        };
        for block in blocks {
            if let Some(obj) = block.as_object()
                && obj.get("type").and_then(Value::as_str) == Some("tool_result")
            {
                let (cid, out, is_err, elapsed_ms) = extract_tool_result_fields(obj);
                self.apply_tool_result(cid, out, is_err, elapsed_ms);
            }
        }
    }
}

fn extract_tool_result_fields(
    obj: &serde_json::Map<String, Value>,
) -> (&str, &Value, bool, Option<u64>) {
    let cid = obj
        .get("call_id")
        .or_else(|| obj.get("tool_use_id"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if let Some(out_obj) = obj.get("output").and_then(Value::as_object) {
        let content = out_obj.get("content").unwrap_or(&Value::Null);
        let is_err = out_obj
            .get("is_error")
            .or_else(|| obj.get("is_error"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let elapsed_ms = out_obj.get("elapsed_ms").and_then(Value::as_u64);
        (cid, content, is_err, elapsed_ms)
    } else {
        let content = obj.get("content").unwrap_or(&Value::Null);
        let is_err = obj
            .get("is_error")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        (cid, content, is_err, None)
    }
}

/// 将 `InputDisposition("promoted", reason)` 中的未完成回合终态映射为中文提示。
fn promoted_disposition_notice(reason: &str) -> Option<&'static str> {
    match reason {
        "max_iterations" => {
            Some("本轮已达到迭代次数上限并提前停止，任务可能尚未完成。请先检查改动后再继续或提交。")
        }
        "token_budget_exceeded" => Some("已达到会话 Token 预算上限并提前停止，任务可能尚未完成。"),
        _ => None,
    }
}
