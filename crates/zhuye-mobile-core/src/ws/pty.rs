//! 终端流 `/v1/ws/pty`：`WsPtyFrame` 双向帧与增量解码。
//!
//! 协议（上游 `server/ws_bridge.rs#handle_ws_pty`）：需要桌面端开启 `share_workspaces` 与
//! `allow_remote_write`；服务端推 `output` / `exit` / `error`，客户端发 `input` / `resize`。
//! 终端会话不可恢复，连接断开后不自动重连，由界面层决定是否重开。

use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use super::util::{IncrementalUtf8, describe_ws_error};
use crate::error::{MobileError, translate_server_message};
use crate::http::PeerClient;
use crate::protocol::WsPtyFrame;
use crate::runtime::RuntimeHandle;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const PING_INTERVAL: Duration = Duration::from_secs(25);
const PONG_TIMEOUT: Duration = Duration::from_secs(50);
/// 终端最小列数（与桌面端 `ws_bridge.rs` 下限一致）。
pub const MIN_PTY_COLS: u16 = 10;
/// 终端最小行数（与桌面端 `ws_bridge.rs` 下限一致）。
pub const MIN_PTY_ROWS: u16 = 4;
/// 终端上行命令队列上限。
const CMD_CHANNEL_CAP: usize = 128;
/// 终端下行事件队列上限。
const EVENT_CHANNEL_CAP: usize = 256;
/// 界面消费跟不上时，在任务内合并连续输出的最大字节数；超限后主动断开防止 OOM。
const MAX_BACKLOG_BYTES: usize = 512 * 1024;
/// 终态事件与尾部刷新发送超时：防止接收端停止消费时流任务永久阻塞。
const TERMINAL_SEND_TIMEOUT: Duration = Duration::from_millis(200);

/// 界面层发给终端流的命令。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PtyCommand {
    Input(Vec<u8>),
    Resize { cols: u16, rows: u16 },
}

/// 终端流推给界面层的事件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PtyEvent {
    /// WS 握手已成功（服务端随后执行 `LocalPtyStart`，失败时仍会推 `Error` + `Closed`）。
    Opened,
    Output(String),
    Exit {
        code: Option<i32>,
    },
    Error(String),
    Closed,
}

/// 一条运行中的终端流。
pub struct PtyStream {
    cmd_tx: mpsc::Sender<PtyCommand>,
    events: mpsc::Receiver<PtyEvent>,
}

/// 终端流的发送端；可克隆，与事件接收端分开持有。
#[derive(Debug, Clone)]
pub struct PtySender {
    cmd_tx: mpsc::Sender<PtyCommand>,
}

impl PtySender {
    pub fn input(&self, bytes: Vec<u8>) -> Result<(), MobileError> {
        self.try_send(PtyCommand::Input(bytes))
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), MobileError> {
        self.try_send(PtyCommand::Resize { cols, rows })
    }

    fn try_send(&self, cmd: PtyCommand) -> Result<(), MobileError> {
        match self.cmd_tx.try_send(cmd) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => {
                Err(MobileError::Stream("终端发送队列已满，请稍后重试".into()))
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                Err(MobileError::Stream("终端流已结束".into()))
            }
        }
    }
}

/// 终端流的事件接收端。
pub struct PtyEvents {
    events: mpsc::Receiver<PtyEvent>,
}

impl PtyEvents {
    /// 等待下一条事件；流任务退出后返回 `None`。
    pub async fn recv(&mut self) -> Option<PtyEvent> {
        self.events.recv().await
    }

    pub fn try_recv(&mut self) -> Result<PtyEvent, mpsc::error::TryRecvError> {
        self.events.try_recv()
    }
}

impl PtyStream {
    /// 在 `workspace` 目录下开一个 `cols × rows` 的终端。
    pub fn connect(
        runtime: &RuntimeHandle,
        client: Arc<PeerClient>,
        workspace: &str,
        cols: u16,
        rows: u16,
    ) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel(CMD_CHANNEL_CAP);
        let (ev_tx, ev_rx) = mpsc::channel(EVENT_CHANNEL_CAP);
        let params = vec![
            ("workspace", workspace.trim().to_string()),
            ("cols", cols.max(MIN_PTY_COLS).to_string()),
            ("rows", rows.max(MIN_PTY_ROWS).to_string()),
        ];
        let req = match client.ws_request("/v1/ws/pty", &params) {
            Ok(req) => req,
            Err(e) => {
                let msg = e.to_string();
                runtime.spawn_detached("pty-stream-err", async move {
                    send_terminal_event(&ev_tx, PtyEvent::Error(msg)).await;
                    send_terminal_event(&ev_tx, PtyEvent::Closed).await;
                });
                return Self {
                    cmd_tx,
                    events: ev_rx,
                };
            }
        };
        runtime.spawn_detached("pty-stream", run_loop(req, cmd_rx, ev_tx));
        Self {
            cmd_tx,
            events: ev_rx,
        }
    }

    pub fn input(&self, bytes: Vec<u8>) -> Result<(), MobileError> {
        self.sender().input(bytes)
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), MobileError> {
        self.sender().resize(cols, rows)
    }

    /// 等待下一条事件；流任务退出后返回 `None`。
    pub async fn recv(&mut self) -> Option<PtyEvent> {
        self.events.recv().await
    }

    pub fn try_recv(&mut self) -> Result<PtyEvent, mpsc::error::TryRecvError> {
        self.events.try_recv()
    }

    /// 单独取出发送端。
    pub fn sender(&self) -> PtySender {
        PtySender {
            cmd_tx: self.cmd_tx.clone(),
        }
    }

    /// 拆成发送端与事件接收端：接收端交给收事件的任务独占，发送端留在界面层。
    ///
    /// 两端都丢弃后流任务才会关闭连接。
    pub fn into_parts(self) -> (PtySender, PtyEvents) {
        (
            PtySender {
                cmd_tx: self.cmd_tx,
            },
            PtyEvents {
                events: self.events,
            },
        )
    }
}

async fn run_loop(
    req: tokio_tungstenite::tungstenite::handshake::client::Request,
    mut cmds: mpsc::Receiver<PtyCommand>,
    ev: mpsc::Sender<PtyEvent>,
) {
    let connected = tokio::time::timeout(
        CONNECT_TIMEOUT,
        tokio_tungstenite::connect_async_with_config(
            req,
            Some(super::util::ws_config(
                super::util::PTY_WS_MAX_MESSAGE_BYTES,
                super::util::PTY_WS_MAX_FRAME_BYTES,
            )),
            true,
        ),
    )
    .await;
    let ws = match connected {
        Err(_) => {
            send_terminal_event(&ev, PtyEvent::Error("连接超时（>10s）".into())).await;
            send_terminal_event(&ev, PtyEvent::Closed).await;
            return;
        }
        Ok(Err(e)) => {
            send_terminal_event(&ev, PtyEvent::Error(describe_ws_error(e))).await;
            send_terminal_event(&ev, PtyEvent::Closed).await;
            return;
        }
        Ok(Ok((ws, _))) => ws,
    };
    if ev.send(PtyEvent::Opened).await.is_err() {
        return;
    }

    let (mut sink, mut stream) = ws.split();
    let mut decoder = IncrementalUtf8::default();
    let mut backlog = String::new();
    let mut last_rx = Instant::now();
    let mut ping = tokio::time::interval(PING_INTERVAL);
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ping.tick().await;
    loop {
        if !flush_backlog(&mut backlog, &ev) {
            let _ = ev.try_send(PtyEvent::Error("终端输出过快，连接已断开".into()));
            break;
        }
        tokio::select! {
            // 积压非空且通道出现空位时立即唤醒排空，避免服务端静默后积压长期滞留。
            reserved = ev.reserve(), if !backlog.is_empty() => match reserved {
                Ok(permit) => {
                    permit.send(PtyEvent::Output(std::mem::take(&mut backlog)));
                }
                Err(_) => break,
            },
            cmd = cmds.recv() => match cmd {
                Some(PtyCommand::Input(bytes)) => {
                    if send_frame(&mut sink, &WsPtyFrame::input_bytes(&bytes)).await.is_err() {
                        break;
                    }
                }
                Some(PtyCommand::Resize { cols, rows }) => {
                    let frame = WsPtyFrame::Resize {
                        cols: cols.max(MIN_PTY_COLS),
                        rows: rows.max(MIN_PTY_ROWS),
                    };
                    if send_frame(&mut sink, &frame).await.is_err() {
                        break;
                    }
                }
                None => {
                    let _ = sink.send(Message::Close(None)).await;
                    break;
                }
            },
            msg = stream.next() => match msg {
                Some(Ok(Message::Text(txt))) => {
                    last_rx = Instant::now();
                    let frame = match serde_json::from_str::<WsPtyFrame>(txt.as_str()) {
                        Ok(frame) => frame,
                        Err(e) => {
                            log::warn!("忽略无法解析的终端帧：{e}");
                            continue;
                        }
                    };
                    match frame {
                        frame @ WsPtyFrame::Output { .. } => {
                            if let Some(bytes) = frame.output_bytes() {
                                let text = decoder.push(&bytes);
                                if !push_output(&text, &mut backlog, &ev) {
                                    let _ = ev.try_send(PtyEvent::Error("终端输出过快，连接已断开".into()));
                                    break;
                                }
                            } else {
                                log::warn!("忽略无法解码的终端输出帧（非法 base64）");
                            }
                        }
                        WsPtyFrame::Exit { code } => {
                            flush_decoder(&mut decoder, &mut backlog, &ev).await;
                            send_terminal_event(&ev, PtyEvent::Exit { code }).await;
                            break;
                        }
                        WsPtyFrame::Error { msg } => {
                            flush_decoder(&mut decoder, &mut backlog, &ev).await;
                            send_terminal_event(&ev, PtyEvent::Error(translate_server_message(&msg)))
                                .await;
                            break;
                        }
                        WsPtyFrame::Input { .. } | WsPtyFrame::Resize { .. } => {}
                    }
                }
                Some(Ok(Message::Close(_))) | None => {
                    flush_decoder(&mut decoder, &mut backlog, &ev).await;
                    break;
                }
                Some(Ok(_)) => {
                    last_rx = Instant::now();
                }
                Some(Err(e)) => {
                    flush_decoder(&mut decoder, &mut backlog, &ev).await;
                    let reason = describe_ws_error(e);
                    log::info!("终端流中断：{reason}");
                    send_terminal_event(&ev, PtyEvent::Error(reason)).await;
                    break;
                }
            },
            _ = ping.tick() => {
                if last_rx.elapsed() >= PONG_TIMEOUT {
                    flush_decoder(&mut decoder, &mut backlog, &ev).await;
                    send_terminal_event(&ev, PtyEvent::Error("连接心跳超时".into())).await;
                    break;
                }
                if sink.send(Message::Ping(Vec::new().into())).await.is_err() {
                    flush_decoder(&mut decoder, &mut backlog, &ev).await;
                    break;
                }
            }
        }
    }
    send_terminal_event(&ev, PtyEvent::Closed).await;
}

/// 发送终态事件或退出前输出；若界面停止消费导致通道持续满载，超时后放弃避免任务永久挂起。
async fn send_terminal_event(ev: &mpsc::Sender<PtyEvent>, event: PtyEvent) {
    let _ = tokio::time::timeout(TERMINAL_SEND_TIMEOUT, ev.send(event)).await;
}

/// 尝试发送输出；队列暂满时合并进限额 `backlog`，超过上限则返回 `false` 通知上层断开。
fn push_output(text: &str, backlog: &mut String, ev: &mpsc::Sender<PtyEvent>) -> bool {
    if text.is_empty() {
        return true;
    }
    if !flush_backlog(backlog, ev) {
        return false;
    }
    if backlog.is_empty() {
        match ev.try_send(PtyEvent::Output(text.to_owned())) {
            Ok(()) | Err(mpsc::error::TrySendError::Closed(_)) => return true,
            Err(mpsc::error::TrySendError::Full(_)) => {}
        }
    }
    if backlog.len().saturating_add(text.len()) > MAX_BACKLOG_BYTES {
        return false;
    }
    backlog.push_str(text);
    true
}

fn flush_backlog(backlog: &mut String, ev: &mpsc::Sender<PtyEvent>) -> bool {
    if backlog.is_empty() {
        return true;
    }
    let pending = std::mem::take(backlog);
    match ev.try_send(PtyEvent::Output(pending)) {
        Ok(()) | Err(mpsc::error::TrySendError::Closed(_)) => true,
        Err(mpsc::error::TrySendError::Full(PtyEvent::Output(pending))) => {
            *backlog = pending;
            backlog.len() <= MAX_BACKLOG_BYTES
        }
        Err(mpsc::error::TrySendError::Full(_)) => true,
    }
}

async fn flush_decoder(
    decoder: &mut IncrementalUtf8,
    backlog: &mut String,
    ev: &mpsc::Sender<PtyEvent>,
) {
    let tail = decoder.flush();
    if !tail.is_empty() && backlog.len().saturating_add(tail.len()) <= MAX_BACKLOG_BYTES {
        backlog.push_str(&tail);
    }
    if !backlog.is_empty() && backlog.len() <= MAX_BACKLOG_BYTES {
        let pending = std::mem::take(backlog);
        send_terminal_event(ev, PtyEvent::Output(pending)).await;
    }
}

async fn send_frame(
    sink: &mut futures::stream::SplitSink<
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        Message,
    >,
    frame: &WsPtyFrame,
) -> Result<(), ()> {
    let text = match serde_json::to_string(frame) {
        Ok(text) => text,
        Err(e) => {
            log::warn!("跳过无法序列化的终端帧：{e}");
            return Ok(());
        }
    };
    if sink.send(Message::Text(text.into())).await.is_err() {
        return Err(());
    }
    Ok(())
}
