//! `ChatModel` 的快照回放、工具生命周期与流式槽位辅助方法。

use serde_json::Value;
use zhuye_protocol::{
    CustomEvent, MessageRole, RolloutRecord, ToolCallBeginEvent, ToolCallEndEvent,
    ToolExecutionPhase,
};

use super::super::pending::PendingCard;
use super::super::{extract_text, pretty_json};
use super::{
    ChatItem, ChatModel, MAX_SEEN_SUBMISSIONS, MAX_STREAM_TEXT_BYTES, Role,
    STREAM_TRUNCATED_SUFFIX, ToolState,
};
use crate::protocol::InFlightPreview;

impl ChatModel {
    pub(super) fn apply_record(&mut self, record: &RolloutRecord) {
        match record {
            RolloutRecord::Message { role, content, .. } => {
                let text = extract_text(content);
                if text.trim().is_empty() {
                    return;
                }
                let role = match role {
                    MessageRole::User => Role::User,
                    MessageRole::Assistant => Role::Assistant,
                    MessageRole::System => Role::System,
                    MessageRole::Tool => return,
                };
                self.items.push(ChatItem::Message { role, text });
            }
            RolloutRecord::ToolExecution {
                call_id,
                tool_name,
                phase,
                is_error,
                ..
            } => {
                let slot = self.items.len();
                self.items.push(ChatItem::ToolCall {
                    call_id: call_id.clone(),
                    tool_name: tool_name.clone(),
                    args: String::new(),
                    output: String::new(),
                    state: match phase {
                        ToolExecutionPhase::Started => ToolState::Running,
                        ToolExecutionPhase::Completed | ToolExecutionPhase::Unknown => {
                            ToolState::Done
                        }
                    },
                    is_error: is_error.unwrap_or(false),
                    elapsed_ms: None,
                });
                self.tool_nodes.insert(call_id.clone(), slot);
            }
            RolloutRecord::Compaction { removed_count, .. } => self.items.push(ChatItem::Notice {
                text: format!("上下文已压缩（移除 {removed_count} 条）"),
            }),
            _ => {}
        }
    }

    /// 中途接入时的在途输出：作为仍在流式的槽位登记，后续增量直接续写。
    pub(super) fn apply_in_flight(&mut self, preview: &InFlightPreview) {
        let has_assistant_work = !preview.thinking_text.trim().is_empty()
            || !preview.assistant_text.trim().is_empty()
            || !preview.tool_calls.is_empty();
        // 与 PWA app.js:183 一致：仅有 user_text 时可能已由 records 持久化，避免重复上屏。
        if has_assistant_work && !preview.user_text.trim().is_empty() {
            self.items.push(ChatItem::Message {
                role: Role::User,
                text: preview.user_text.clone(),
            });
        }
        if !preview.thinking_text.trim().is_empty() {
            self.items.push(ChatItem::Thinking {
                text: preview.thinking_text.clone(),
            });
            self.stream_think = Some(self.items.len() - 1);
        }
        if !preview.assistant_text.trim().is_empty() {
            self.items.push(ChatItem::Message {
                role: Role::Assistant,
                text: preview.assistant_text.clone(),
            });
            self.stream_msg = Some(self.items.len() - 1);
        }
        for call in &preview.tool_calls {
            let slot = self.items.len();
            self.items.push(ChatItem::ToolCall {
                call_id: call.call_id.clone(),
                tool_name: call.tool_name.clone(),
                args: String::new(),
                output: String::new(),
                state: if call.done {
                    ToolState::Done
                } else {
                    ToolState::Running
                },
                is_error: call.is_error,
                elapsed_ms: None,
            });
            self.tool_nodes.insert(call.call_id.clone(), slot);
        }
    }

    pub(super) fn record_submission_id(&mut self, submission_id: &str) -> bool {
        if submission_id.is_empty() {
            return true;
        }
        if !self.seen_submissions.insert(submission_id.to_string()) {
            return false;
        }
        self.seen_order.push_back(submission_id.to_string());
        if self.seen_order.len() > MAX_SEEN_SUBMISSIONS
            && let Some(old) = self.seen_order.pop_front()
        {
            self.seen_submissions.remove(&old);
        }
        true
    }

    pub(super) fn apply_remote_user_input(&mut self, c: &CustomEvent) -> bool {
        if c.kind != "zhuye.remote_user_input" {
            return false;
        }
        let Some(text) = c.payload.get("text").and_then(Value::as_str) else {
            return false;
        };
        let submission_id = c
            .payload
            .get("submission_id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !self.record_submission_id(submission_id) {
            return false;
        }
        let is_steer = c
            .payload
            .get("is_steer")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        self.items.push(ChatItem::Message {
            role: Role::User,
            text: if is_steer {
                format!("[引导] {text}")
            } else {
                text.to_string()
            },
        });
        true
    }

    pub(super) fn tool_begin(&mut self, e: &ToolCallBeginEvent) {
        let args = pretty_json(&e.args);
        if let Some(slot) = self.tool_nodes.get(&e.call_id).copied()
            && let Some(ChatItem::ToolCall {
                tool_name,
                args: slot_args,
                state,
                ..
            }) = self.items.get_mut(slot)
        {
            tool_name.clone_from(&e.tool_name);
            *slot_args = args;
            *state = ToolState::Running;
            self.touched.push(slot);
            return;
        }
        let slot = self.items.len();
        self.items.push(ChatItem::ToolCall {
            call_id: e.call_id.clone(),
            tool_name: e.tool_name.clone(),
            args,
            output: String::new(),
            state: ToolState::Running,
            is_error: false,
            elapsed_ms: None,
        });
        self.tool_nodes.insert(e.call_id.clone(), slot);
    }

    pub(super) fn tool_end(&mut self, e: &ToolCallEndEvent) {
        let output = serde_json::to_value(&e.output.content)
            .map(|content| extract_text(&content))
            .unwrap_or_default();
        match self.tool_nodes.get(&e.call_id).copied() {
            Some(slot) => {
                if let Some(ChatItem::ToolCall {
                    output: slot_output,
                    state,
                    is_error,
                    elapsed_ms,
                    ..
                }) = self.items.get_mut(slot)
                {
                    slot_output.clone_from(&output);
                    *state = ToolState::Done;
                    *is_error = e.is_error;
                    *elapsed_ms = Some(e.elapsed_ms);
                    self.touched.push(slot);
                }
            }
            None => self.items.push(ChatItem::ToolCall {
                call_id: e.call_id.clone(),
                tool_name: "tool".into(),
                args: String::new(),
                output,
                state: ToolState::Done,
                is_error: e.is_error,
                elapsed_ms: Some(e.elapsed_ms),
            }),
        }
        self.stream_msg = None;
    }

    pub(super) fn finish_running_tools(&mut self) {
        for slot in self.tool_nodes.values().copied() {
            if let Some(ChatItem::ToolCall { state, .. }) = self.items.get_mut(slot)
                && *state == ToolState::Running
            {
                *state = ToolState::Done;
                self.touched.push(slot);
            }
        }
    }

    pub(super) fn upsert_pending(&mut self, card: PendingCard) {
        match self
            .pending
            .iter_mut()
            .find(|c| c.request_id == card.request_id)
        {
            Some(slot) => *slot = card,
            None => self.pending.push(card),
        }
    }

    pub(super) fn reset_stream_buffers(&mut self) {
        self.stream_msg = None;
        self.stream_think = None;
        self.tool_nodes.clear();
    }

    pub(super) fn thinking_slot(&mut self) -> usize {
        if let Some(slot) = self.stream_think {
            return slot;
        }
        self.items.push(ChatItem::Thinking {
            text: String::new(),
        });
        let slot = self.items.len() - 1;
        self.stream_think = Some(slot);
        slot
    }

    pub(super) fn assistant_slot(&mut self) -> usize {
        if let Some(slot) = self.stream_msg {
            return slot;
        }
        self.items.push(ChatItem::Message {
            role: Role::Assistant,
            text: String::new(),
        });
        let slot = self.items.len() - 1;
        self.stream_msg = Some(slot);
        slot
    }

    pub(super) fn append_text(&mut self, slot: usize, delta: &str) -> bool {
        match self.items.get_mut(slot) {
            Some(ChatItem::Message { text, .. }) | Some(ChatItem::Thinking { text }) => {
                if append_capped(text, delta, MAX_STREAM_TEXT_BYTES) {
                    self.touched.push(slot);
                    true
                } else {
                    false
                }
            }
            _ => {
                self.reset_stream_buffers();
                false
            }
        }
    }

    pub(super) fn set_text(&mut self, slot: usize, text: &str) {
        match self.items.get_mut(slot) {
            Some(ChatItem::Message { text: t, .. }) | Some(ChatItem::Thinking { text: t }) => {
                t.clear();
                let _ = append_capped(t, text, MAX_STREAM_TEXT_BYTES);
                self.touched.push(slot);
            }
            _ => self.reset_stream_buffers(),
        }
    }
}

/// 按字节上限安全追加流式片段（沿 UTF-8 字符边界截断），首次超限时附加截断尾标。
pub(super) fn append_capped(target: &mut String, delta: &str, max_bytes: usize) -> bool {
    if delta.is_empty() {
        return false;
    }
    let content_cap = max_bytes.saturating_sub(STREAM_TRUNCATED_SUFFIX.len());
    if target.len() >= content_cap && target.ends_with(STREAM_TRUNCATED_SUFFIX) {
        return false;
    }
    if target.len().saturating_add(delta.len()) <= content_cap {
        target.push_str(delta);
        return true;
    }
    let remaining = content_cap.saturating_sub(target.len());
    if remaining > 0 {
        let mut end = remaining.min(delta.len());
        while end > 0 && !delta.is_char_boundary(end) {
            end -= 1;
        }
        if end > 0 {
            target.push_str(&delta[..end]);
        }
    }
    target.push_str(STREAM_TRUNCATED_SUFFIX);
    true
}
