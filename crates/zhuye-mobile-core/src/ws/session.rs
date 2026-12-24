//! 会话流 `/v1/ws/session`：连接、容错解码、提交与自动重连。
//!
//! 协议（上游 `server/ws_bridge.rs#handle_ws_session`）：服务端先推两帧（plugins 事件 + `SessionConfigured`），
//! 之后双向传输 —— 服务端推 `Event` JSON 文本帧，客户端发 `Submission` JSON 文本帧。桌面端关闭
//! `allow_remote_write` 时写操作会被丢弃或以 `error` 事件回执。未知（未来版本）事件用 `WireEvent`
//! 容错解码，不会中断流。

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use zhuye_protocol::{Event, EventMsg, Submission, WireEvent, WireEventMsg};

use super::util::describe_ws_error_with_status;
use crate::error::{MobileError, translate_server_message};
use crate::http::PeerClient;
use crate::runtime::RuntimeHandle;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// 空闲时定期 ping，及时暴露移动网络 / 隧道切换造成的半开连接。
const PING_INTERVAL: Duration = Duration::from_secs(25);
/// 超过两倍 ping 周期仍未收到任何入站帧（含 Pong），判定连接已半开断开。
const PONG_TIMEOUT: Duration = Duration::from_secs(50);
/// 连接至少健康存活该时长，或收到有效非拒绝帧后，才重置重连退避计数。
const HEALTHY_OPEN_DURATION: Duration = Duration::from_secs(3);
/// 重连退避：800ms · 2ⁿ，上限 10s（与 PWA 一致）。
const BACKOFF_BASE_MS: u64 = 800;
const BACKOFF_MAX_MS: u64 = 10_000;
/// 桌面端打开阶段失败的错误码（上游 `ws_bridge.rs`）。
const OPEN_FAILED_CODE: &str = "tailscale_ws_open_failed";
/// 会话上行命令与断线排队上限。
const CMD_CHANNEL_CAP: usize = 128;
/// 会话下行事件队列上限；界面未及时消费时主动断开重连并借快照对齐。
const EVENT_CHANNEL_CAP: usize = 512;

/// 会话流的目标会话。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionTarget {
    pub workspace: Option<String>,
    pub session_id: Option<String>,
    /// 挂载桌面端台前 / 后台会话时为 true（此时可省略 `workspace`）。
    pub live: bool,
}

impl SessionTarget {
    fn params(&self) -> Vec<(&'static str, String)> {
        let mut v = Vec::new();
        if let Some(ws) = self
            .workspace
            .as_deref()
            .map(str::trim)
            .filter(|w| !w.is_empty())
        {
            v.push(("workspace", ws.to_string()));
        }
        if let Some(sid) = self
            .session_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            v.push(("session_id", sid.to_string()));
        }
        if self.live {
            v.push(("live", "1".to_string()));
        }
        v
    }
}

/// 界面层发给会话流的命令。
#[derive(Debug, Clone)]
pub enum SessionCommand {
    Submit(Submission),
}

/// 会话流推给界面层的事件。
#[derive(Debug, Clone)]
pub enum StreamEvent {
    /// 连接建立（含自动重连成功）；界面层应据此重拉快照补齐断线期间遗漏的事件。
    Opened,
    /// 一条已知事件。
    Event(Event),
    /// 一条未知（未来版本）事件，保留原始载荷。
    Unknown { raw_type: String, payload: Value },
    /// 连接断开；任务将按指数退避自动重连。
    Closed { reason: String },
    /// 桌面端在打开阶段拒绝（会话不存在、共享已关闭等），不再重连。
    Failed { code: String, message: String },
}

/// 一条运行中的会话流。
pub struct SessionStream {
    cmd_tx: mpsc::Sender<SessionCommand>,
    events: mpsc::Receiver<StreamEvent>,
}

/// 会话流的提交端；可克隆，与事件接收端分开持有（界面层的收发任务与交互各自持有一端）。
#[derive(Debug, Clone)]
pub struct SessionSubmitter {
    cmd_tx: mpsc::Sender<SessionCommand>,
}

impl SessionSubmitter {
    /// 发送一条提交；连接未建立时会排队到建立后发出，队列满或流已结束时返回错误。
    pub fn submit(&self, sub: Submission) -> Result<(), MobileError> {
        match self.cmd_tx.try_send(SessionCommand::Submit(sub)) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => {
                Err(MobileError::Stream("提交队列已满，请稍后重试".into()))
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                Err(MobileError::Stream("会话流已结束".into()))
            }
        }
    }
}

/// 会话流的事件接收端。
pub struct SessionEvents {
    events: mpsc::Receiver<StreamEvent>,
}

impl SessionEvents {
    /// 等待下一条事件；流任务退出后返回 `None`。
    pub async fn recv(&mut self) -> Option<StreamEvent> {
        self.events.recv().await
    }

    /// 非阻塞读取一条事件。
    pub fn try_recv(&mut self) -> Result<StreamEvent, mpsc::error::TryRecvError> {
        self.events.try_recv()
    }
}

impl SessionStream {
    /// 在 `runtime` 上启动会话流任务；`client` 提供地址与鉴权。
    pub fn connect(
        runtime: &RuntimeHandle,
        client: Arc<PeerClient>,
        target: SessionTarget,
    ) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel(CMD_CHANNEL_CAP);
        let (ev_tx, ev_rx) = mpsc::channel(EVENT_CHANNEL_CAP);
        runtime.spawn_detached("session-stream", run_loop(client, target, cmd_rx, ev_tx));
        Self {
            cmd_tx,
            events: ev_rx,
        }
    }

    /// 发送一条提交；连接未建立时会排队到建立后发出，队列满或流已结束时返回错误。
    pub fn submit(&self, sub: Submission) -> Result<(), MobileError> {
        self.submitter().submit(sub)
    }

    /// 等待下一条事件；流任务退出后返回 `None`。
    pub async fn recv(&mut self) -> Option<StreamEvent> {
        self.events.recv().await
    }

    /// 非阻塞读取一条事件。
    pub fn try_recv(&mut self) -> Result<StreamEvent, mpsc::error::TryRecvError> {
        self.events.try_recv()
    }

    /// 单独取出提交端，事件仍留在 `self` 里接收。
    pub fn submitter(&self) -> SessionSubmitter {
        SessionSubmitter {
            cmd_tx: self.cmd_tx.clone(),
        }
    }

    /// 拆成提交端与事件接收端：接收端交给收事件的任务独占，提交端留在界面层。
    ///
    /// 两端都丢弃后流任务才会关闭连接。
    pub fn into_parts(self) -> (SessionSubmitter, SessionEvents) {
        (
            SessionSubmitter {
                cmd_tx: self.cmd_tx,
            },
            SessionEvents {
                events: self.events,
            },
        )
    }
}

enum Outcome {
    Closed { reason: String, healthy: bool },
    Failed { code: String, message: String },
    Shutdown,
}

async fn run_loop(
    client: Arc<PeerClient>,
    mut target: SessionTarget,
    mut cmds: mpsc::Receiver<SessionCommand>,
    ev: mpsc::Sender<StreamEvent>,
) {
    let mut retry: u32 = 0;
    let mut pending: VecDeque<SessionCommand> = VecDeque::new();
    loop {
        // 每次重连都按当前目标拼 URL（不含 token）：新建会话在首连后会记住桌面端分配的 id。
        let req = match client.ws_request("/v1/ws/session", &target.params()) {
            Ok(req) => req,
            Err(e) => {
                let _ = ev.try_send(StreamEvent::Failed {
                    code: "invalid_request".into(),
                    message: e.to_string(),
                });
                break;
            }
        };
        match connect_once(req, &mut target, &mut cmds, &mut pending, &ev).await {
            Outcome::Shutdown => break,
            Outcome::Failed { code, message } => {
                log::warn!("会话流被桌面端拒绝（{code}）：{message}");
                let _ = ev.try_send(StreamEvent::Failed { code, message });
                break;
            }
            Outcome::Closed { reason, healthy } => {
                if healthy {
                    retry = 0;
                }
                let delay = Duration::from_millis(
                    BACKOFF_BASE_MS
                        .saturating_mul(1u64 << retry.min(4))
                        .min(BACKOFF_MAX_MS),
                );
                retry = retry.saturating_add(1);
                log::info!("会话流断开（{reason}），{} ms 后重连", delay.as_millis());
                if matches!(
                    ev.try_send(StreamEvent::Closed { reason }),
                    Err(mpsc::error::TrySendError::Closed(_))
                ) {
                    break;
                }
                // 退避期不丢弃用户提交，也不提前中断退避；先入队等重连成功后补发。
                let deadline = tokio::time::Instant::now() + delay;
                loop {
                    tokio::select! {
                        _ = tokio::time::sleep_until(deadline) => break,
                        cmd = cmds.recv() => match cmd {
                            Some(cmd) if pending.len() < CMD_CHANNEL_CAP => {
                                pending.push_back(cmd);
                            }
                            Some(_) => {
                                log::warn!("会话退避排队已满，丢弃超出上限的提交");
                            }
                            None => return,
                        }
                    }
                }
            }
        }
    }
}

async fn send_submission(
    sink: &mut futures::stream::SplitSink<
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        Message,
    >,
    sub: &Submission,
) -> Result<bool, ()> {
    let text = match serde_json::to_string(sub) {
        Ok(text) => text,
        Err(e) => {
            log::warn!("跳过无法序列化的会话提交：{e}");
            return Ok(false);
        }
    };
    if sink.send(Message::Text(text.into())).await.is_err() {
        return Err(());
    }
    Ok(true)
}

async fn connect_once(
    req: tokio_tungstenite::tungstenite::handshake::client::Request,
    target: &mut SessionTarget,
    cmds: &mut mpsc::Receiver<SessionCommand>,
    pending: &mut VecDeque<SessionCommand>,
    ev: &mpsc::Sender<StreamEvent>,
) -> Outcome {
    let connected = tokio::time::timeout(
        CONNECT_TIMEOUT,
        tokio_tungstenite::connect_async_with_config(
            req,
            Some(super::util::ws_config(
                super::util::SESSION_WS_MAX_MESSAGE_BYTES,
                super::util::SESSION_WS_MAX_FRAME_BYTES,
            )),
            true,
        ),
    )
    .await;
    let (ws, _resp) = match connected {
        Err(_) => {
            return Outcome::Closed {
                reason: "连接超时（>10s，可能经 DERP 中继或桌面端服务未开启）".into(),
                healthy: false,
            };
        }
        Ok(Err(e)) => {
            let (status, message) = describe_ws_error_with_status(&e);
            if matches!(status, Some(401 | 403 | 404 | 426)) {
                return Outcome::Failed {
                    code: format!("http_{}", status.unwrap_or_default()),
                    message,
                };
            }
            return Outcome::Closed {
                reason: message,
                healthy: false,
            };
        }
        Ok(Ok(pair)) => pair,
    };
    match ev.try_send(StreamEvent::Opened) {
        Ok(()) => {}
        Err(mpsc::error::TrySendError::Closed(_)) => return Outcome::Shutdown,
        Err(mpsc::error::TrySendError::Full(_)) => {
            return Outcome::Closed {
                reason: "事件积压过多，正在重连对齐".into(),
                healthy: false,
            };
        }
    }

    let opened_at = Instant::now();
    let mut last_rx = opened_at;
    let mut received_valid_frame = false;
    let (mut sink, mut stream) = ws.split();

    // 重连成功后按原顺序补发退避期间排队的提交；发送失败则放回队首等待下次重连。
    while let Some(cmd) = pending.pop_front() {
        let SessionCommand::Submit(sub) = cmd;
        if send_submission(&mut sink, &sub).await.is_err() {
            pending.push_front(SessionCommand::Submit(sub));
            return Outcome::Closed {
                reason: "补发排队消息失败".into(),
                healthy: false,
            };
        }
    }

    let mut ping = tokio::time::interval(PING_INTERVAL);
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ping.tick().await; // interval 的首个 tick 立即完成，跳过。
    let mut first_frame = true;

    let is_healthy = |rx_ok: bool| rx_ok || opened_at.elapsed() >= HEALTHY_OPEN_DURATION;

    loop {
        tokio::select! {
            cmd = cmds.recv() => match cmd {
                Some(SessionCommand::Submit(sub)) => {
                    if send_submission(&mut sink, &sub).await.is_err() {
                        if pending.len() < CMD_CHANNEL_CAP {
                            pending.push_front(SessionCommand::Submit(sub));
                        }
                        return Outcome::Closed {
                            reason: "发送提交失败".into(),
                            healthy: is_healthy(received_valid_frame),
                        };
                    }
                }
                None => {
                    let _ = sink.send(Message::Close(None)).await;
                    return Outcome::Shutdown;
                }
            },
            msg = stream.next() => match msg {
                Some(Ok(Message::Text(txt))) => {
                    last_rx = Instant::now();
                    let txt = txt.as_str();
                    if first_frame
                        && let Some(rejected) = open_rejection(txt)
                    {
                        return rejected;
                    }
                    first_frame = false;
                    let delivered = match serde_json::from_str::<WireEvent>(txt) {
                        Ok(we) => {
                            received_valid_frame = true;
                            match we.msg {
                                WireEventMsg::Known(msg) => {
                                    // 新建会话首连不带 session_id；桌面端用 SessionConfigured 分配。
                                    // 记住它，断线重连时才能回到同一个会话，而不是再开一个。
                                    if let EventMsg::SessionConfigured(cfg) = msg.as_ref() {
                                        bind_session_id(target, &cfg.session_id.to_string());
                                    }
                                    ev.try_send(StreamEvent::Event(Event {
                                        id: we.id,
                                        msg: *msg,
                                        seq: we.seq,
                                    }))
                                }
                                WireEventMsg::Unknown(u) => ev.try_send(StreamEvent::Unknown {
                                    raw_type: u.raw_type,
                                    payload: u.payload,
                                }),
                            }
                        }
                        Err(e) => {
                            log::warn!("忽略无法解析的会话帧：{e}");
                            Ok(())
                        }
                    };
                    match delivered {
                        Ok(()) => {}
                        Err(mpsc::error::TrySendError::Closed(_)) => return Outcome::Shutdown,
                        Err(mpsc::error::TrySendError::Full(_)) => {
                            return Outcome::Closed {
                                reason: "事件积压过多，正在重连对齐".into(),
                                healthy: false,
                            };
                        }
                    }
                }
                Some(Ok(Message::Close(_))) => {
                    return Outcome::Closed {
                        reason: "桌面端关闭了会话流".into(),
                        healthy: is_healthy(received_valid_frame),
                    };
                }
                Some(Ok(_)) => {
                    last_rx = Instant::now();
                }
                Some(Err(e)) => {
                    return Outcome::Closed {
                        reason: describe_ws_error_with_status(&e).1,
                        healthy: is_healthy(received_valid_frame),
                    };
                }
                None => {
                    return Outcome::Closed {
                        reason: "连接已断开".into(),
                        healthy: is_healthy(received_valid_frame),
                    };
                }
            },
            _ = ping.tick() => {
                if last_rx.elapsed() >= PONG_TIMEOUT {
                    return Outcome::Closed {
                        reason: "连接心跳超时".into(),
                        healthy: false,
                    };
                }
                if sink.send(Message::Ping(Vec::new().into())).await.is_err() {
                    return Outcome::Closed {
                        reason: "连接已失效".into(),
                        healthy: is_healthy(received_valid_frame),
                    };
                }
            }
        }
    }
}

/// 目标还没有会话 id 时，记下桌面端分配的 id；已有 id 的会话不改写。
fn bind_session_id(target: &mut SessionTarget, session_id: &str) {
    let session_id = session_id.trim();
    if session_id.is_empty() {
        return;
    }
    if target
        .session_id
        .as_deref()
        .map(str::trim)
        .is_none_or(str::is_empty)
    {
        target.session_id = Some(session_id.to_owned());
    }
}

/// 首帧若是打开阶段拒绝（`tailscale_ws_open_failed` 错误事件或 `{"error": …}`），返回终止结果。
fn open_rejection(txt: &str) -> Option<Outcome> {
    let v: Value = serde_json::from_str(txt).ok()?;
    let msg = v.get("msg");
    if msg.and_then(|m| m.get("type")).and_then(Value::as_str) == Some("error")
        && msg.and_then(|m| m.get("code")).and_then(Value::as_str) == Some(OPEN_FAILED_CODE)
    {
        let raw = msg
            .and_then(|m| m.get("message"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        return Some(Outcome::Failed {
            code: OPEN_FAILED_CODE.into(),
            message: translate_server_message(raw),
        });
    }
    let error = v.get("error").and_then(Value::as_str)?;
    Some(Outcome::Failed {
        code: "open_rejected".into(),
        message: translate_server_message(error),
    })
}
