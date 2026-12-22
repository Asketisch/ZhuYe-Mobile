//! 终端流 `/v1/ws/pty`：`WsPtyFrame` 双向帧与增量解码。
//!
//! 协议（上游 `server/ws_bridge.rs#handle_ws_pty`）：需要桌面端开启 `share_workspaces` 与
//! `allow_remote_write`；服务端推 `output` / `exit` / `error`，客户端发 `input` / `resize`。
//! 终端会话不可恢复，连接断开后不自动重连，由界面层决定是否重开。

use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use futures::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use super::util::{IncrementalUtf8, describe_ws_error};
use crate::error::MobileError;
use crate::http::PeerClient;
use crate::protocol::WsPtyFrame;
use crate::runtime::RuntimeHandle;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// 界面层发给终端流的命令。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PtyCommand {
    Input(Vec<u8>),
    Resize { cols: u16, rows: u16 },
}

/// 终端流推给界面层的事件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PtyEvent {
    Output(String),
    Exit { code: Option<i32> },
    Error(String),
    Closed,
}

/// 一条运行中的终端流。
pub struct PtyStream {
    cmd_tx: mpsc::UnboundedSender<PtyCommand>,
    events: mpsc::UnboundedReceiver<PtyEvent>,
}

/// 终端流的发送端；可克隆，与事件接收端分开持有。
#[derive(Debug, Clone)]
pub struct PtySender {
    cmd_tx: mpsc::UnboundedSender<PtyCommand>,
}

impl PtySender {
    pub fn input(&self, bytes: Vec<u8>) -> Result<(), MobileError> {
        self.cmd_tx
            .send(PtyCommand::Input(bytes))
            .map_err(|_| MobileError::Stream("终端流已结束".into()))
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), MobileError> {
        self.cmd_tx
            .send(PtyCommand::Resize { cols, rows })
            .map_err(|_| MobileError::Stream("终端流已结束".into()))
    }
}

/// 终端流的事件接收端。
pub struct PtyEvents {
    events: mpsc::UnboundedReceiver<PtyEvent>,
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
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (ev_tx, ev_rx) = mpsc::unbounded_channel();
        let params = vec![
            ("workspace", workspace.trim().to_string()),
            ("cols", cols.max(10).to_string()),
            ("rows", rows.max(4).to_string()),
        ];
        let url = client.ws_url("/v1/ws/pty", &params);
        runtime.spawn_detached("pty-stream", run_loop(url, cmd_rx, ev_tx));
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
    url: String,
    mut cmds: mpsc::UnboundedReceiver<PtyCommand>,
    ev: mpsc::UnboundedSender<PtyEvent>,
) {
    let connected = tokio::time::timeout(
        CONNECT_TIMEOUT,
        tokio_tungstenite::connect_async_with_config(url.as_str(), None, true),
    )
    .await;
    let ws = match connected {
        Err(_) => {
            let _ = ev.send(PtyEvent::Error("连接超时（>10s）".into()));
            let _ = ev.send(PtyEvent::Closed);
            return;
        }
        Ok(Err(e)) => {
            let _ = ev.send(PtyEvent::Error(describe_ws_error(e)));
            let _ = ev.send(PtyEvent::Closed);
            return;
        }
        Ok(Ok((ws, _))) => ws,
    };

    let (mut sink, mut stream) = ws.split();
    let mut decoder = IncrementalUtf8::default();
    loop {
        tokio::select! {
            cmd = cmds.recv() => match cmd {
                Some(PtyCommand::Input(bytes)) => {
                    if send_frame(&mut sink, &WsPtyFrame::input_bytes(&bytes), &ev).await.is_err() {
                        break;
                    }
                }
                Some(PtyCommand::Resize { cols, rows }) => {
                    if send_frame(&mut sink, &WsPtyFrame::Resize { cols, rows }, &ev).await.is_err() {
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
                    let Some(frame) = serde_json::from_str::<WsPtyFrame>(txt.as_str()).ok() else {
                        continue;
                    };
                    match frame {
                        WsPtyFrame::Output { data_b64 } => {
                            match base64::engine::general_purpose::STANDARD.decode(data_b64.as_bytes()) {
                                Ok(bytes) => {
                                    let text = decoder.push(&bytes);
                                    if !text.is_empty()
                                        && ev.send(PtyEvent::Output(text)).is_err()
                                    {
                                        break;
                                    }
                                }
                                Err(e) => log::warn!("忽略无法解码的终端输出帧：{e}"),
                            }
                        }
                        WsPtyFrame::Exit { code } => {
                            let tail = decoder.flush();
                            if !tail.is_empty() {
                                let _ = ev.send(PtyEvent::Output(tail));
                            }
                            let _ = ev.send(PtyEvent::Exit { code });
                            break;
                        }
                        WsPtyFrame::Error { msg } => {
                            let _ = ev.send(PtyEvent::Error(msg));
                            break;
                        }
                        WsPtyFrame::Input { .. } | WsPtyFrame::Resize { .. } => {}
                    }
                }
                Some(Ok(Message::Close(_))) | None => break,
                Some(Ok(_)) => {}
                Some(Err(e)) => {
                    log::info!("终端流中断：{}", describe_ws_error(e));
                    break;
                }
            },
        }
    }
    let _ = ev.send(PtyEvent::Closed);
}

async fn send_frame(
    sink: &mut futures::stream::SplitSink<
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        Message,
    >,
    frame: &WsPtyFrame,
    ev: &mpsc::UnboundedSender<PtyEvent>,
) -> Result<(), ()> {
    let text = serde_json::to_string(frame).unwrap_or_default();
    if sink.send(Message::Text(text.into())).await.is_err() {
        let _ = ev.send(PtyEvent::Closed);
        return Err(());
    }
    Ok(())
}
