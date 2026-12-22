//! 聊天模型：会话快照 + 事件流 → 可渲染条目、挂起卡片与运行态。
//!
//! 每个分支对应内嵌 PWA `app.js#handleEvent` 的一个 `case`；流式输出（助手消息 / 思考 / 工具输出）
//! 通过槽位索引就地追加，避免界面层反复重建整段文本。

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use serde_json::Value;
use zhuye_protocol::{
    CustomEvent, Event, EventMsg, MessageRole, RolloutRecord, ToolCallBeginEvent, ToolCallEndEvent,
    ToolExecutionPhase,
};

use super::pending::{PendingCard, id_string};
use super::{extract_text, pretty_json};
use crate::protocol::{InFlightPreview, SessionSnapshot};

/// 消息来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
    System,
}

/// 工具调用的展示状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolState {
    Running,
    Done,
}

/// 一条可直接渲染的会话条目。
#[derive(Debug, Clone, PartialEq)]
pub enum ChatItem {
    Message {
        role: Role,
        text: String,
    },
    Thinking {
        text: String,
    },
    ToolCall {
        call_id: String,
        tool_name: String,
        args: String,
        output: String,
        state: ToolState,
        is_error: bool,
        elapsed_ms: Option<u64>,
    },
    Notice {
        text: String,
    },
    Error {
        code: String,
        message: String,
    },
}

/// 桌面端下发的模式 / 原因枚举的字符串形式。
fn enum_name<T: Serialize>(v: &T) -> String {
    match serde_json::to_value(v) {
        Ok(Value::String(s)) => s,
        Ok(other) => other.to_string(),
        Err(_) => String::new(),
    }
}

/// 聊天模型；每次变更 `revision` 自增，供界面层做廉价的脏检查。
#[derive(Debug, Clone, PartialEq)]
pub struct ChatModel {
    pub items: Vec<ChatItem>,
    pub pending: Vec<PendingCard>,
    pub running: bool,
    pub permission_mode: String,
    pub session_id: Option<String>,
    pub title: Option<String>,
    pub revision: u64,
    stream_msg: Option<usize>,
    stream_think: Option<usize>,
    tool_nodes: HashMap<String, usize>,
    seen_submissions: HashSet<String>,
    /// 最近一次变更里被就地改写的行（流式追加、工具输出等）。
    touched: Vec<usize>,
}

impl Default for ChatModel {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            pending: Vec::new(),
            running: false,
            permission_mode: "auto".into(),
            session_id: None,
            title: None,
            revision: 0,
            stream_msg: None,
            stream_think: None,
            tool_nodes: HashMap::new(),
            seen_submissions: HashSet::new(),
            touched: Vec::new(),
        }
    }
}

impl ChatModel {
    pub fn new() -> Self {
        Self::default()
    }

    /// 取走最近一次变更中就地改写的行下标（升序去重）。
    ///
    /// 行数增减可由调用方比较 `items.len()` 得到；这里补上的是内容变了但数量没变的行，
    /// 界面层据此让虚拟列表只重新测量这些行的高度。
    pub fn drain_touched(&mut self) -> Vec<usize> {
        let mut touched = std::mem::take(&mut self.touched);
        touched.sort_unstable();
        touched.dedup();
        touched
    }

    /// 应用一条实时事件。
    pub fn apply(&mut self, ev: &Event) {
        self.touched.clear();
        let base = self.items.len();
        match &ev.msg {
            EventMsg::SessionConfigured(e) => {
                if self.session_id.is_none() {
                    self.session_id = Some(id_string(&e.session_id));
                }
            }
            EventMsg::TurnStarted(_) => {
                self.running = true;
                self.reset_stream_buffers();
            }
            EventMsg::TurnComplete(_) => {
                self.running = false;
                self.reset_stream_buffers();
            }
            EventMsg::TurnAborted(e) => {
                self.running = false;
                self.reset_stream_buffers();
                self.items.push(ChatItem::Notice {
                    text: format!("回合已中止：{}", enum_name(&e.reason)),
                });
            }
            EventMsg::AgentMessageReset(_) => {
                for slot in [self.stream_msg, self.stream_think].into_iter().flatten() {
                    self.set_text(slot, "");
                }
            }
            EventMsg::ThinkingDelta(e) => {
                let slot = self.thinking_slot();
                self.append_text(slot, &e.delta);
            }
            EventMsg::AgentMessageDelta(e) => {
                let slot = self.assistant_slot();
                self.append_text(slot, &e.delta);
            }
            EventMsg::AgentMessage(e) => match self.stream_msg {
                Some(slot) => self.set_text(slot, &e.text),
                None => self.items.push(ChatItem::Message {
                    role: Role::Assistant,
                    text: e.text.clone(),
                }),
            },
            EventMsg::ToolCallBegin(e) => self.tool_begin(e),
            EventMsg::ToolCallArgsDelta(e) => {
                if let Some(slot) = self.tool_nodes.get(&e.call_id).copied()
                    && let Some(ChatItem::ToolCall { args, .. }) = self.items.get_mut(slot)
                {
                    args.push_str(&e.delta);
                    self.touched.push(slot);
                }
            }
            EventMsg::ToolCallOutputDelta(e) => {
                if let Some(slot) = self.tool_nodes.get(&e.call_id).copied()
                    && let Some(ChatItem::ToolCall { output, .. }) = self.items.get_mut(slot)
                {
                    output.push_str(&e.delta);
                    self.touched.push(slot);
                }
            }
            EventMsg::ToolCallEnd(e) => self.tool_end(e),
            EventMsg::ApprovalRequest(e) => self.upsert_pending(PendingCard::from_approval(e)),
            EventMsg::PlanRequest(e) => self.upsert_pending(PendingCard::from_plan_request(e)),
            EventMsg::PlanReady(e) => self.upsert_pending(PendingCard::from_plan_ready(e)),
            EventMsg::AskUserQuestion(e) => self.upsert_pending(PendingCard::from_question(e)),
            EventMsg::AskUserInput(e) => self.upsert_pending(PendingCard::from_ask_user(e)),
            EventMsg::McpElicitation(e) => self.upsert_pending(PendingCard::from_mcp(e)),
            EventMsg::InteractionResolved(e) => {
                self.pending.retain(|c| c.request_id != e.request_id)
            }
            EventMsg::PendingInteractions(e) => {
                self.pending = e
                    .interactions
                    .iter()
                    .map(PendingCard::from_snapshot)
                    .collect();
            }
            EventMsg::PermissionModeChanged(e) => self.permission_mode = enum_name(&e.to),
            EventMsg::SessionTitleUpdated(e) => self.title = Some(e.title.clone()),
            EventMsg::ContextCompacted(e) => self.items.push(ChatItem::Notice {
                text: format!("上下文已压缩（移除 {} 条）", e.removed_messages),
            }),
            EventMsg::Custom(c) => self.apply_remote_user_input(c),
            EventMsg::Error(e) => self.items.push(ChatItem::Error {
                code: e.code.clone(),
                message: e.message.clone(),
            }),
            EventMsg::StreamError(e) => self.items.push(ChatItem::Notice {
                text: format!("流式重试中：{}", e.message),
            }),
            _ => {}
        }
        // 本次新增的行由行数变化体现，不算就地改写。
        self.touched.retain(|slot| *slot < base);
        self.revision += 1;
    }

    /// 用会话快照整体替换模型内容（打开会话、重连后重新对齐时调用）。
    pub fn apply_snapshot(&mut self, snap: &SessionSnapshot) {
        self.touched.clear();
        self.items.clear();
        self.pending.clear();
        self.seen_submissions.clear();
        self.reset_stream_buffers();
        if !snap.session_id.is_empty() {
            self.session_id = Some(snap.session_id.clone());
        }
        if let Some(title) = &snap.title {
            self.title = Some(title.clone());
        }
        if let Some(mode) = &snap.permission_mode {
            self.permission_mode = mode.clone();
        }
        self.running = snap.running;
        for record in &snap.records {
            self.apply_record(record);
        }
        if let Some(preview) = snap.in_flight() {
            self.apply_in_flight(&preview);
        }
        self.pending = snap
            .pending_interactions
            .iter()
            .map(PendingCard::from_snapshot)
            .collect();
        // 整体重建后所有行都是新的。
        self.touched.clear();
        self.revision += 1;
    }

    /// 本机刚发出的用户输入立即上屏（与 PWA 一致），并记住提交 id 以去重桌面端的回显。
    pub fn note_user_input(&mut self, text: &str, steer: bool, submission_id: &str) {
        self.touched.clear();
        if !submission_id.is_empty() {
            self.seen_submissions.insert(submission_id.to_string());
        }
        self.items.push(ChatItem::Message {
            role: Role::User,
            text: if steer {
                format!("[引导] {text}")
            } else {
                text.to_string()
            },
        });
        self.revision += 1;
    }

    pub fn pending(&self, request_id: &str) -> Option<&PendingCard> {
        self.pending.iter().find(|c| c.request_id == request_id)
    }

    fn apply_record(&mut self, record: &RolloutRecord) {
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
    fn apply_in_flight(&mut self, preview: &InFlightPreview) {
        if !preview.user_text.trim().is_empty() {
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

    fn apply_remote_user_input(&mut self, c: &CustomEvent) {
        if c.kind != "zhuye.remote_user_input" {
            return;
        }
        let Some(text) = c.payload.get("text").and_then(Value::as_str) else {
            return;
        };
        let submission_id = c
            .payload
            .get("submission_id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !submission_id.is_empty() && !self.seen_submissions.insert(submission_id.to_string()) {
            return;
        }
        self.items.push(ChatItem::Message {
            role: Role::User,
            text: text.to_string(),
        });
    }

    fn tool_begin(&mut self, e: &ToolCallBeginEvent) {
        let slot = self.items.len();
        self.items.push(ChatItem::ToolCall {
            call_id: e.call_id.clone(),
            tool_name: e.tool_name.clone(),
            args: pretty_json(&e.args),
            output: String::new(),
            state: ToolState::Running,
            is_error: false,
            elapsed_ms: None,
        });
        self.tool_nodes.insert(e.call_id.clone(), slot);
    }

    fn tool_end(&mut self, e: &ToolCallEndEvent) {
        let Ok(content) = serde_json::to_value(&e.output.content) else {
            return;
        };
        let output = extract_text(&content);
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

    fn upsert_pending(&mut self, card: PendingCard) {
        match self
            .pending
            .iter_mut()
            .find(|c| c.request_id == card.request_id)
        {
            Some(slot) => *slot = card,
            None => self.pending.push(card),
        }
    }

    fn reset_stream_buffers(&mut self) {
        self.stream_msg = None;
        self.stream_think = None;
        self.tool_nodes.clear();
    }

    fn thinking_slot(&mut self) -> usize {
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

    fn assistant_slot(&mut self) -> usize {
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

    fn append_text(&mut self, slot: usize, delta: &str) {
        match self.items.get_mut(slot) {
            Some(ChatItem::Message { text, .. }) | Some(ChatItem::Thinking { text }) => {
                text.push_str(delta);
                self.touched.push(slot);
            }
            _ => self.reset_stream_buffers(),
        }
    }

    fn set_text(&mut self, slot: usize, text: &str) {
        match self.items.get_mut(slot) {
            Some(ChatItem::Message { text: t, .. }) | Some(ChatItem::Thinking { text: t }) => {
                t.clone_from(&text.to_string());
                self.touched.push(slot);
            }
            _ => self.reset_stream_buffers(),
        }
    }
}
