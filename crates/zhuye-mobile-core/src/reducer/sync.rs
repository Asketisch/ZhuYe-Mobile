//! 快照与实时事件流的同步状态机（零 GUI，可在 `zhuye-mobile-core` 单测）。
//!
//! 对齐桌面端契约：
//! - 首开会话应先拉快照、再连 WS（见上层 `ChatView::open`），避免并行时历史被丢弃。
//! - 重连或手动刷新时 WS 已在推流，拉取快照期间先缓冲入站事件（合并连续 delta），
//!   快照落地后以快照为底并重放缓冲事件；同时保留尚未被快照确认的本地乐观用户输入。
//! - 已知上游限制：`SessionSnapshot` 暂未携带 `seq` 水位字段，且 `RolloutRecord::Message`
//!   不携带 `submission_id`。因此重连缓冲阶段仅在见到新的 `TurnStarted` 后或预览为空时应用
//!   `*Delta` 事件，避免同一在途回合内重复拼接字符；本地乐观发送在完整快照下按同文本出现次数
//!   水位线（`expected_rank`）叠加回显 `submission_id` 去重，在裁剪快照（`records_truncated`）
//!   下改按发送前连续消息锚点（`anchor_tail`）核对锚点后的同文本出现序号，避免头部旧消息
//!   被裁掉后重复画出已入快照的发送。完整消息 / 工具结束 / 交互 / 状态变更均属幂等或权威事件，
//!   一律重放。

use std::collections::{HashSet, VecDeque};

use zhuye_protocol::{Event, EventMsg};

use super::chat_model::{ChatItem, ChatModel, Role, is_stream_lagged_event};
use crate::protocol::SessionSnapshot;

/// 拉快照期间最多缓冲的事件数；连续 delta 会先就地合并，正常不会触及上限。
pub(super) const MAX_BUFFERED_EVENTS: usize = 512;
/// 单条合并 delta 事件允许的最大字节数（512 KiB），防止单个缓冲项无限膨胀。
pub(super) const MAX_BUFFERED_DELTA_BYTES: usize = 512 * 1024;
/// 拉快照期间全部缓冲 delta 合计允许的最大字节数（2 MiB）。
pub(super) const MAX_BUFFERED_BYTES: usize = 2 * 1024 * 1024;
/// 最多追踪的本地乐观提交数。
const MAX_LOCAL_INPUTS: usize = 64;
/// 裁剪快照锚点最多取发送前连续的权威消息条数。
const ANCHOR_TAIL_LEN: usize = 4;

type MsgKey = (Role, String);

#[derive(Debug, Clone)]
struct LocalInput {
    id: String,
    steer: bool,
    text: String,
    /// 完整快照下，本次发送落地后模型中同文本用户消息至少应达到的出现次数。
    expected_rank: usize,
    /// 裁剪快照下，发送前最近一段连续权威消息锚点（排除未确认本地气泡与在途流式槽位）。
    anchor_tail: Vec<MsgKey>,
    /// 本条发送落地后，在 `anchor_tail` 之后同文本用户消息至少应达到的出现次数。
    pending_ordinal_after_anchor: usize,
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
    buffered_bytes: usize,
    pending_local: VecDeque<LocalInput>,
    /// 当前 `model.items` 中由本地乐观输入插入的行下标（快照重置前只追加不移位）。
    local_indices: HashSet<usize>,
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

    #[cfg(test)]
    pub(crate) fn buffered_bytes(&self) -> usize {
        self.buffered_bytes
    }

    /// 开始一次在途快照请求：之后到达的实时事件先缓冲，等快照返回后统一合并。
    pub fn begin_snapshot(&mut self) {
        self.buffering = true;
        self.buffered.clear();
        self.buffered_bytes = 0;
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
        let cutoff = self
            .local_indices
            .iter()
            .copied()
            .min()
            .unwrap_or(model.items.len());
        let streaming = model.stream_msg_slot();
        let (anchor_tail, anchor_end) = capture_anchor_tail(&model.items[..cutoff], streaming);
        let pending_ordinal_after_anchor =
            count_user_text(&model.items[anchor_end..], text).saturating_add(1);

        let inserted_at = model.items.len();
        model.note_user_input(text, steer, submission_id);
        if !normalize_user_text(text).is_empty() {
            self.local_indices.insert(inserted_at);
            if !submission_id.is_empty() {
                if self.pending_local.len() >= MAX_LOCAL_INPUTS {
                    self.pending_local.pop_front();
                }
                self.pending_local.push_back(LocalInput {
                    id: submission_id.to_owned(),
                    steer,
                    text: text.to_owned(),
                    expected_rank,
                    anchor_tail,
                    pending_ordinal_after_anchor,
                });
            }
        }
    }

    /// 处理一条实时事件。缓冲态下入队（合并连续 delta 并受字节上限约束）；溢出时自动 flush 回退为纯流模式。
    pub fn on_event(&mut self, model: &mut ChatModel, ev: Event) -> SyncOutcome {
        if self.buffering {
            if is_metadata(&ev.msg) {
                model.apply(&ev);
                return SyncOutcome {
                    applied: true,
                    ..Default::default()
                };
            }
            let delta_bytes = delta_len(&ev.msg);
            if self.buffered_bytes.saturating_add(delta_bytes) > MAX_BUFFERED_BYTES {
                let mut outcome = self.abort_snapshot(model);
                let extra = self.apply_live(model, &ev);
                outcome.resolved_ids.extend(extra.resolved_ids);
                outcome.overflowed = true;
                return outcome;
            }
            if try_coalesce_delta(&mut self.buffered, &ev) {
                self.buffered_bytes = self.buffered_bytes.saturating_add(delta_bytes);
                return SyncOutcome::default();
            }
            if self.buffered.len() >= MAX_BUFFERED_EVENTS {
                let mut outcome = self.abort_snapshot(model);
                let extra = self.apply_live(model, &ev);
                outcome.resolved_ids.extend(extra.resolved_ids);
                outcome.overflowed = true;
                return outcome;
            }
            self.buffered_bytes = self.buffered_bytes.saturating_add(delta_bytes);
            self.buffered.push_back(ev);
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
        self.buffered_bytes = 0;
        let buffered = std::mem::take(&mut self.buffered);
        model.apply_snapshot(snap);
        self.local_indices.clear();

        // 仅按权威快照本身产生的条目校验，避免重加的乐观气泡影响后续条目的判断。
        let snap_len = model.items.len();
        let snap_msgs = if snap.records_truncated {
            collect_msg_keys(&model.items[..snap_len], None)
        } else {
            Vec::new()
        };
        let mut still_pending = VecDeque::new();
        for item in self.pending_local.drain(..) {
            match reconcile_status(
                snap.records_truncated,
                &model.items[..snap_len],
                &snap_msgs,
                &item,
            ) {
                ReconcileStatus::Confirmed => {
                    model.remember_submission_id(&item.id);
                }
                ReconcileStatus::EvictedFromWindow => {
                    // 锚点已滑出裁剪窗口，视为远端已推进很久，不再把旧气泡复活到新历史底部。
                }
                ReconcileStatus::Pending => {
                    let inserted_at = model.items.len();
                    model.note_user_input(&item.text, item.steer, &item.id);
                    self.local_indices.insert(inserted_at);
                    still_pending.push_back(item);
                }
            }
        }
        self.pending_local = still_pending;

        let in_flight = snap.in_flight();
        let in_flight_empty = in_flight.as_ref().is_none_or(|p| {
            p.thinking_text.trim().is_empty()
                && p.assistant_text.trim().is_empty()
                && p.tool_calls.is_empty()
        });
        let snap_tool_ids: HashSet<String> = in_flight
            .as_ref()
            .map(|p| p.tool_calls.iter().map(|c| c.call_id.clone()).collect())
            .unwrap_or_default();
        let mut saw_new_turn = false;
        let mut skip_msg_delta = !in_flight_empty;
        let mut skip_think_delta = !in_flight_empty;
        let mut resolved_ids = Vec::new();
        for ev in buffered {
            // 快照本身即重新同步结果，跳过缓冲期内收到的过期 lag 提示避免误导用户。
            if is_metadata(&ev.msg) || is_stream_lagged_event(&ev) {
                continue;
            }
            if matches!(ev.msg, EventMsg::TurnStarted(_)) {
                saw_new_turn = true;
                skip_msg_delta = false;
                skip_think_delta = false;
            }
            if is_delta(&ev.msg) && !saw_new_turn && !in_flight_empty {
                // 仅跳过快照在途预览已涵盖的工具增量，以及旧流式槽位关闭前的文本/思考增量。
                let skip_delta = match &ev.msg {
                    EventMsg::ToolCallArgsDelta(d) => snap_tool_ids.contains(&d.call_id),
                    EventMsg::ToolCallOutputDelta(d) => snap_tool_ids.contains(&d.call_id),
                    EventMsg::AgentMessageDelta(_) => skip_msg_delta,
                    EventMsg::ThinkingDelta(_) => skip_think_delta,
                    _ => false,
                };
                if skip_delta {
                    continue;
                }
            }
            let closes_old_stream =
                matches!(ev.msg, EventMsg::AgentMessage(_) | EventMsg::ToolCallEnd(_));
            let out = self.apply_live(model, &ev);
            if closes_old_stream {
                // 完整消息或工具结束关闭旧槽位后，不再跳过后续新段的文本/思考增量。
                skip_msg_delta = false;
                skip_think_delta = false;
            }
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
        self.buffered_bytes = 0;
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

enum ReconcileStatus {
    Confirmed,
    Pending,
    EvictedFromWindow,
}

fn reconcile_status(
    records_truncated: bool,
    snap_items: &[ChatItem],
    snap_msgs: &[MsgKey],
    item: &LocalInput,
) -> ReconcileStatus {
    if !records_truncated || item.anchor_tail.is_empty() {
        // 快照被裁剪且发送前无任何权威消息锚点（例如首条发送或历史全为工具记录）时，
        // 保守退回按 `expected_rank` 的同文本计数对账；若服务端恰好已存在足够多的同文本旧消息，
        // 会提前视为已确认以免重复；否则保留乐观气泡直到回显或后续带锚点快照消除。
        return if count_user_text(snap_items, &item.text) >= item.expected_rank {
            ReconcileStatus::Confirmed
        } else {
            ReconcileStatus::Pending
        };
    }
    let anchor = &item.anchor_tail;
    let Some(pos) = snap_msgs
        .windows(anchor.len())
        .rposition(|window| window == anchor.as_slice())
    else {
        return ReconcileStatus::EvictedFromWindow;
    };
    let target = normalize_user_text(&item.text);
    let after_anchor_count = snap_msgs[pos + anchor.len()..]
        .iter()
        .filter(|(role, text)| *role == Role::User && text == target)
        .count();
    if after_anchor_count >= item.pending_ordinal_after_anchor {
        ReconcileStatus::Confirmed
    } else {
        ReconcileStatus::Pending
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

fn delta_len(msg: &EventMsg) -> usize {
    match msg {
        EventMsg::AgentMessageDelta(d) => d.delta.len(),
        EventMsg::ThinkingDelta(d) => d.delta.len(),
        EventMsg::ToolCallArgsDelta(d) => d.delta.len(),
        EventMsg::ToolCallOutputDelta(d) => d.delta.len(),
        _ => 0,
    }
}

/// 合并队尾同类型流式增量，同时受 `MAX_BUFFERED_DELTA_BYTES` 单条字节上限约束。
fn try_coalesce_delta(queue: &mut VecDeque<Event>, ev: &Event) -> bool {
    let Some(last) = queue.back_mut() else {
        return false;
    };
    let fits =
        |prev: &str, cur: &str| prev.len().saturating_add(cur.len()) <= MAX_BUFFERED_DELTA_BYTES;
    match (&mut last.msg, &ev.msg) {
        (EventMsg::AgentMessageDelta(prev), EventMsg::AgentMessageDelta(cur))
            if fits(&prev.delta, &cur.delta) =>
        {
            prev.delta.push_str(&cur.delta);
            true
        }
        (EventMsg::ThinkingDelta(prev), EventMsg::ThinkingDelta(cur))
            if fits(&prev.delta, &cur.delta) =>
        {
            prev.delta.push_str(&cur.delta);
            true
        }
        (EventMsg::ToolCallArgsDelta(prev), EventMsg::ToolCallArgsDelta(cur))
            if prev.call_id == cur.call_id && fits(&prev.delta, &cur.delta) =>
        {
            prev.delta.push_str(&cur.delta);
            true
        }
        (EventMsg::ToolCallOutputDelta(prev), EventMsg::ToolCallOutputDelta(cur))
            if prev.call_id == cur.call_id && fits(&prev.delta, &cur.delta) =>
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

fn normalize_msg_key(role: Role, raw: &str) -> MsgKey {
    let text = match role {
        Role::User => normalize_user_text(raw).to_owned(),
        Role::Assistant | Role::System => raw.trim().to_owned(),
    };
    (role, text)
}

fn collect_msg_keys(items: &[ChatItem], skip_slot: Option<usize>) -> Vec<MsgKey> {
    items
        .iter()
        .enumerate()
        .filter(|(ix, _)| Some(*ix) != skip_slot)
        .filter_map(|(_, item)| match item {
            ChatItem::Message { role, text } => Some(normalize_msg_key(*role, text)),
            _ => None,
        })
        .collect()
}

/// 取 `items` 末尾最多 `ANCHOR_TAIL_LEN` 条非流式消息作为锚点，并返回锚点末尾后的下标。
fn capture_anchor_tail(items: &[ChatItem], skip_slot: Option<usize>) -> (Vec<MsgKey>, usize) {
    let mut anchor = Vec::with_capacity(ANCHOR_TAIL_LEN);
    let mut anchor_end = 0usize;
    for (ix, item) in items.iter().enumerate().rev() {
        if Some(ix) == skip_slot {
            continue;
        }
        if let ChatItem::Message { role, text } = item {
            if anchor.is_empty() {
                anchor_end = ix + 1;
            }
            anchor.push(normalize_msg_key(*role, text));
            if anchor.len() >= ANCHOR_TAIL_LEN {
                break;
            }
        }
    }
    anchor.reverse();
    (anchor, anchor_end)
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
