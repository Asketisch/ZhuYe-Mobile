//! 快照与实时事件流的同步状态机（零 GUI，可在 `zhuye-mobile-core` 单测）。
//!
//! 对齐桌面端契约：
//! - 首开会话应先拉快照、再连 WS（见上层 `ChatView::open`），避免并行时历史被丢弃。
//! - 重连或手动刷新时 WS 已在推流，拉取快照期间先缓冲入站事件（合并连续 delta），
//!   快照落地后以快照为底并重放缓冲事件；同时保留尚未被快照确认的本地乐观用户输入。
//! - 已知上游限制：`SessionSnapshot` 暂未携带 `seq` 水位字段，且 `RolloutRecord::Message`
//!   不携带 `submission_id`。因此重连缓冲阶段仅在见到新的 `TurnStarted` 后或预览为空时应用
//!   `*Delta` 事件，避免同一在途回合内重复拼接字符；本地乐观发送则按同文本在 `model.items`
//!   中的出现次数水位线（`expected_rank`）叠加回显 `submission_id` 去重。完整消息 / 工具结束 /
//!   交互 / 状态变更均属幂等或权威事件，一律重放。

use std::collections::VecDeque;

use zhuye_protocol::{Event, EventMsg};

use super::chat_model::{ChatItem, ChatModel, Role};
use crate::protocol::SessionSnapshot;

/// 拉快照期间最多缓冲的事件数；连续 delta 会先就地合并，正常不会触及上限。
pub(super) const MAX_BUFFERED_EVENTS: usize = 512;
/// 最多追踪的本地乐观提交数。
const MAX_LOCAL_INPUTS: usize = 64;

#[derive(Debug, Clone)]
struct LocalInput {
    id: String,
    steer: bool,
    text: String,
    /// 本次发送落地后，模型中同文本用户消息至少应达到的出现次数。
    expected_rank: usize,
}

/// 一次 `on_event` / `finish_snapshot` / `abort_snapshot` 调用产生的副作用摘要。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SyncOutcome {
    /// 事件是否已被应用到 `ChatModel`（`false` 表示暂存在快照缓冲队列中）。
    pub applied: bool,
    /// 本次应用过程中已解决的挂起交互 `request_id`，界面层据此清理草稿输入。
    pub resolved_ids: Vec<String>,
    /// 本次缓冲队列发生溢出，调用方已提前按 `abort_snapshot` 语义 flush。
    pub overflowed: bool,
}

/// 管理快照拉取期间的事件缓冲、本地乐观发送保留与重放。
#[derive(Debug, Default)]
pub struct SnapshotSync {
    buffering: bool,
    buffered: VecDeque<Event>,
    pending_local: VecDeque<LocalInput>,
}

impl SnapshotSync {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_buffering(&self) -> bool {
        self.buffering
    }

    #[cfg(test)]
    pub(crate) fn buffered_len(&self) -> usize {
        self.buffered.len()
    }

    /// 开始一次在途快照请求：之后到达的实时事件先缓冲，等快照返回后统一合并。
    pub fn begin_snapshot(&mut self) {
        self.buffering = true;
        self.buffered.clear();
    }

    /// 记录一次本地乐观发送：先立即上屏并记住 ID，避免快照返回时被清空或重复回显。
    pub fn note_local_input(
        &mut self,
        model: &mut ChatModel,
        text: &str,
        steer: bool,
        submission_id: &str,
    ) {
        let expected_rank = count_user_text(&model.items, text).saturating_add(1);
        model.note_user_input(text, steer, submission_id);
        if !submission_id.is_empty() && !normalize_user_text(text).is_empty() {
            if self.pending_local.len() >= MAX_LOCAL_INPUTS {
                self.pending_local.pop_front();
            }
            self.pending_local.push_back(LocalInput {
                id: submission_id.to_owned(),
                steer,
                text: text.to_owned(),
                expected_rank,
            });
        }
    }

    /// 处理一条实时事件。缓冲态下入队（合并连续 delta）；溢出时自动 flush 回退为纯流模式。
    pub fn on_event(&mut self, model: &mut ChatModel, ev: Event) -> SyncOutcome {
        if self.buffering {
            if is_metadata(&ev.msg) {
                model.apply(&ev);
                return SyncOutcome {
                    applied: true,
                    ..Default::default()
                };
            }
            if !try_coalesce_delta(&mut self.buffered, &ev) {
                if self.buffered.len() >= MAX_BUFFERED_EVENTS {
                    let mut outcome = self.abort_snapshot(model);
                    let extra = self.apply_live(model, &ev);
                    outcome.resolved_ids.extend(extra.resolved_ids);
                    outcome.overflowed = true;
                    return outcome;
                }
                self.buffered.push_back(ev);
            }
            return SyncOutcome::default();
        }
        self.apply_live(model, &ev)
    }

    fn apply_live(&mut self, model: &mut ChatModel, ev: &Event) -> SyncOutcome {
        let mut resolved_ids = Vec::new();
        if let EventMsg::InteractionResolved(e) = &ev.msg {
            resolved_ids.push(e.request_id.clone());
        }
        if let EventMsg::Custom(c) = &ev.msg
            && c.kind == "zhuye.remote_user_input"
            && let Some(sub_id) = c.payload.get("submission_id").and_then(|v| v.as_str())
        {
            self.pending_local.retain(|item| item.id != sub_id);
        }
        model.apply(ev);
        SyncOutcome {
            applied: true,
            resolved_ids,
            overflowed: false,
        }
    }

    /// 快照成功返回：以快照为底，保留未确认的本地输入，再按安全规则重放缓冲事件。
    pub fn finish_snapshot(
        &mut self,
        model: &mut ChatModel,
        snap: &SessionSnapshot,
    ) -> SyncOutcome {
        self.buffering = false;
        let buffered = std::mem::take(&mut self.buffered);
        model.apply_snapshot(snap);

        // 仅按权威快照本身产生的条目数校验水位线，避免重加的乐观气泡影响后续条目的判断。
        let snap_len = model.items.len();
        let mut still_pending = VecDeque::new();
        for item in self.pending_local.drain(..) {
            if count_user_text(&model.items[..snap_len], &item.text) >= item.expected_rank {
                model.remember_submission_id(&item.id);
            } else {
                model.note_user_input(&item.text, item.steer, &item.id);
                still_pending.push_back(item);
            }
        }
        self.pending_local = still_pending;

        let in_flight_empty = snap.in_flight().is_none_or(|p| {
            p.thinking_text.trim().is_empty()
                && p.assistant_text.trim().is_empty()
                && p.tool_calls.is_empty()
        });
        let mut saw_new_turn = false;
        let mut resolved_ids = Vec::new();
        for ev in buffered {
            if is_metadata(&ev.msg) {
                continue;
            }
            if matches!(ev.msg, EventMsg::TurnStarted(_)) {
                saw_new_turn = true;
            }
            if is_delta(&ev.msg) && !saw_new_turn && !in_flight_empty {
                continue;
            }
            let out = self.apply_live(model, &ev);
            resolved_ids.extend(out.resolved_ids);
        }
        SyncOutcome {
            applied: true,
            resolved_ids,
            overflowed: false,
        }
    }

    /// 快照请求失败或被取消：退出缓冲态并按原顺序应用全部缓冲事件，不丢增量。
    pub fn abort_snapshot(&mut self, model: &mut ChatModel) -> SyncOutcome {
        self.buffering = false;
        let buffered = std::mem::take(&mut self.buffered);
        let mut applied = false;
        let mut resolved_ids = Vec::new();
        for ev in buffered {
            let out = self.apply_live(model, &ev);
            applied |= out.applied;
            resolved_ids.extend(out.resolved_ids);
        }
        SyncOutcome {
            applied,
            resolved_ids,
            overflowed: false,
        }
    }
}

fn is_metadata(msg: &EventMsg) -> bool {
    matches!(
        msg,
        EventMsg::SessionConfigured(_) | EventMsg::PluginsConfigured(_)
    )
}

fn is_delta(msg: &EventMsg) -> bool {
    matches!(
        msg,
        EventMsg::AgentMessageDelta(_)
            | EventMsg::ThinkingDelta(_)
            | EventMsg::ToolCallArgsDelta(_)
            | EventMsg::ToolCallOutputDelta(_)
    )
}

/// 合并队尾同类型流式增量，避免高速吐字占满缓冲队列。
fn try_coalesce_delta(queue: &mut VecDeque<Event>, ev: &Event) -> bool {
    let Some(last) = queue.back_mut() else {
        return false;
    };
    match (&mut last.msg, &ev.msg) {
        (EventMsg::AgentMessageDelta(prev), EventMsg::AgentMessageDelta(cur)) => {
            prev.delta.push_str(&cur.delta);
            true
        }
        (EventMsg::ThinkingDelta(prev), EventMsg::ThinkingDelta(cur)) => {
            prev.delta.push_str(&cur.delta);
            true
        }
        (EventMsg::ToolCallArgsDelta(prev), EventMsg::ToolCallArgsDelta(cur))
            if prev.call_id == cur.call_id =>
        {
            prev.delta.push_str(&cur.delta);
            true
        }
        (EventMsg::ToolCallOutputDelta(prev), EventMsg::ToolCallOutputDelta(cur))
            if prev.call_id == cur.call_id =>
        {
            prev.delta.push_str(&cur.delta);
            true
        }
        _ => false,
    }
}

fn normalize_user_text(raw: &str) -> &str {
    let s = raw.trim();
    s.strip_prefix("[引导] ").map_or(s, str::trim)
}

fn count_user_text(items: &[ChatItem], raw_target: &str) -> usize {
    let target = normalize_user_text(raw_target);
    if target.is_empty() {
        return usize::MAX;
    }
    items
        .iter()
        .filter(|item| {
            matches!(
                item,
                ChatItem::Message {
                    role: Role::User,
                    text,
                } if normalize_user_text(text) == target
            )
        })
        .count()
}
