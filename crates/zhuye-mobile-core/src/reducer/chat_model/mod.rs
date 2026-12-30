//! 聊天模型：会话快照 + 事件流 → 可渲染条目、挂起卡片与运行态。
//!
//! 每个分支对应内嵌 PWA `app.js#handleEvent` 的一个 `case`；流式输出（助手消息 / 思考 / 工具输出）
//! 通过槽位索引就地追加，避免界面层反复重建整段文本。

mod apply;
mod replay;

use std::collections::{HashMap, HashSet, VecDeque};

use apply::append_capped;
use serde::Serialize;
use serde_json::Value;
use zhuye_protocol::{AbortReason, Event, EventMsg};

use super::pending::{PendingCard, id_string};
use crate::protocol::SessionSnapshot;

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

/// 把回合中止原因转为中文展示。
fn abort_reason_label(reason: &AbortReason) -> String {
    match reason {
        AbortReason::UserInterrupt => "用户中断".into(),
        AbortReason::Shutdown => "服务关闭".into(),
        AbortReason::Error { code, message } if !message.is_empty() => {
            format!("{message}（{code}）")
        }
        AbortReason::Error { code, .. } => format!("执行出错（{code}）"),
    }
}

const MAX_SEEN_SUBMISSIONS: usize = 1024;
/// 单条流式消息或思考块在内存中的最大字节数（1 MiB），超出后按 UTF-8 边界截断。
pub(super) const MAX_STREAM_TEXT_BYTES: usize = 1024 * 1024;
/// 单条工具调用参数或输出流式追加的最大字节数（512 KiB）。
pub(super) const MAX_TOOL_STREAM_BYTES: usize = 512 * 1024;
pub(super) const STREAM_TRUNCATED_SUFFIX: &str = "\n…（内容过长，已截断）";

/// 聊天模型；每次变更 `revision` 自增，供界面层做廉价的脏检查。
#[derive(Debug, Clone, PartialEq)]
pub struct ChatModel {
    pub items: Vec<ChatItem>,
    pub pending: Vec<PendingCard>,
    pub running: bool,
    pub permission_mode: String,
    pub session_id: Option<String>,
    pub title: Option<String>,
    pub records_truncated: bool,
    pub truncated_loaded_count: usize,
    pub revision: u64,
    stream_msg: Option<usize>,
    stream_think: Option<usize>,
    tool_nodes: HashMap<String, usize>,
    seen_submissions: HashSet<String>,
    seen_order: VecDeque<String>,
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
            records_truncated: false,
            truncated_loaded_count: 0,
            revision: 0,
            stream_msg: None,
            stream_think: None,
            tool_nodes: HashMap::new(),
            seen_submissions: HashSet::new(),
            seen_order: VecDeque::new(),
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
        let mut changed = true;
        match &ev.msg {
            EventMsg::SessionConfigured(e) if self.session_id.is_none() => {
                self.session_id = Some(id_string(&e.session_id));
            }
            EventMsg::SessionConfigured(_) => changed = false,
            EventMsg::TurnStarted(_) => {
                self.running = true;
                self.reset_stream_buffers();
            }
            EventMsg::TurnComplete(e) => {
                self.running = e.has_pending_continuation;
                self.finish_running_tools();
                self.reset_stream_buffers();
                if let Some(hint) = turn_status_notice(&e.status) {
                    self.items.push(ChatItem::Notice { text: hint.into() });
                }
            }
            EventMsg::TurnAborted(e) => {
                self.running = false;
                self.finish_running_tools();
                self.reset_stream_buffers();
                self.items.push(ChatItem::Notice {
                    text: format!("回合已中止：{}", abort_reason_label(&e.reason)),
                });
            }
            EventMsg::AgentMessageReset(_) => {
                for slot in [self.stream_msg, self.stream_think].into_iter().flatten() {
                    self.set_text(slot, "");
                }
            }
            EventMsg::ThinkingDelta(e) => {
                let len_before = self.items.len();
                let slot = self.thinking_slot();
                changed = self.append_text(slot, &e.delta) || self.items.len() != len_before;
            }
            EventMsg::AgentMessageDelta(e) => {
                let len_before = self.items.len();
                let slot = self.assistant_slot();
                changed = self.append_text(slot, &e.delta) || self.items.len() != len_before;
            }
            EventMsg::AgentMessage(e) => {
                match self.stream_msg {
                    Some(slot) => self.set_text(slot, &e.text),
                    None => self.items.push(ChatItem::Message {
                        role: Role::Assistant,
                        text: e.text.clone(),
                    }),
                }
                // 与 PWA app.js 一致：完整消息落地后关闭当前流式槽位，避免后续 delta 覆盖旧气泡。
                self.stream_msg = None;
            }
            EventMsg::ToolCallBegin(e) => self.tool_begin(e),
            EventMsg::ToolCallArgsDelta(e) => {
                if let Some(slot) = self.tool_nodes.get(&e.call_id).copied()
                    && let Some(ChatItem::ToolCall { args, .. }) = self.items.get_mut(slot)
                    && append_capped(args, &e.delta, MAX_TOOL_STREAM_BYTES)
                {
                    self.touched.push(slot);
                } else {
                    changed = false;
                }
            }
            EventMsg::ToolCallOutputDelta(e) => {
                if let Some(slot) = self.tool_nodes.get(&e.call_id).copied()
                    && let Some(ChatItem::ToolCall { output, .. }) = self.items.get_mut(slot)
                    && append_capped(output, &e.delta, MAX_TOOL_STREAM_BYTES)
                {
                    self.touched.push(slot);
                } else {
                    changed = false;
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
                let before = self.pending.len();
                self.pending.retain(|c| c.request_id != e.request_id);
                changed = self.pending.len() != before;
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
            EventMsg::Custom(c) => changed = self.apply_remote_user_input(c),
            EventMsg::Error(e) if is_stream_lagged_code(&e.code) => {
                self.items.push(ChatItem::Notice {
                    text: "事件流落后，正在自动重新同步会话快照…".into(),
                });
            }
            EventMsg::Error(e) => self.items.push(ChatItem::Error {
                code: e.code.clone(),
                message: crate::error::translate_server_message(&e.message),
            }),
            EventMsg::StreamError(e) => self.items.push(ChatItem::Notice {
                text: format!(
                    "流式重试中：{}",
                    crate::error::translate_server_message(&e.message)
                ),
            }),
            _ => changed = false,
        }
        // 本次新增的行由行数变化体现，不算就地改写。
        self.touched.retain(|slot| *slot < base);
        if changed {
            self.revision += 1;
        }
    }

    /// 用会话快照整体替换模型内容（打开会话、重连后重新对齐时调用）。
    pub fn apply_snapshot(&mut self, snap: &SessionSnapshot) {
        self.touched.clear();
        self.items.clear();
        self.pending.clear();
        self.seen_submissions.clear();
        self.seen_order.clear();
        self.reset_stream_buffers();
        if !snap.session_id.is_empty() {
            self.session_id = Some(snap.session_id.clone());
        }
        self.title = snap.title.clone();
        if let Some(mode) = &snap.permission_mode {
            self.permission_mode = mode.clone();
        }
        self.running = snap.running;
        self.records_truncated = snap.records_truncated;
        self.truncated_loaded_count = snap.records.len();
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
        self.record_submission_id(submission_id);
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

    pub(super) fn remember_submission_id(&mut self, submission_id: &str) {
        self.record_submission_id(submission_id);
    }

    pub(super) fn stream_msg_slot(&self) -> Option<usize> {
        self.stream_msg
    }

    pub fn pending(&self, request_id: &str) -> Option<&PendingCard> {
        self.pending.iter().find(|c| c.request_id == request_id)
    }
}

/// 将非 `Success` 的回合终态映射为与桌面端一致的中文提示。
pub(super) fn turn_status_notice(status: &zhuye_protocol::TurnStatus) -> Option<&'static str> {
    match status {
        zhuye_protocol::TurnStatus::MaxIterations => {
            Some("本轮已达到迭代次数上限并提前停止，任务可能尚未完成。请先检查改动后再继续或提交。")
        }
        zhuye_protocol::TurnStatus::TokenBudgetExceeded => {
            Some("已达到会话 Token 预算上限并提前停止，任务可能尚未完成。")
        }
        zhuye_protocol::TurnStatus::Stopped => Some("本轮提前停止，输出可能不完整。"),
        zhuye_protocol::TurnStatus::Success => None,
    }
}

/// 识别上游广播缓冲溢出错误码（Desktop 为 `stream_lagged`，Plugins 为 `event_stream_lagged`）。
pub fn is_stream_lagged_code(code: &str) -> bool {
    matches!(code, "stream_lagged" | "event_stream_lagged")
}

/// 判断实时事件是否为上游事件流落后通知。
pub fn is_stream_lagged_event(ev: &Event) -> bool {
    matches!(&ev.msg, EventMsg::Error(e) if is_stream_lagged_code(&e.code))
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
