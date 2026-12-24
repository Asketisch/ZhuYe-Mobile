//! 面向 `mock_sidecar` 的进程内端到端契约测试（覆盖 HTTP、鉴权、会话流、工作区、Git 与终端）。

#[path = "../examples/mock_sidecar/data.rs"]
mod data;
#[path = "../examples/mock_sidecar/pty_ws.rs"]
mod pty_ws;
#[path = "../examples/mock_sidecar/server.rs"]
mod server;
#[path = "../examples/mock_sidecar/session_ws.rs"]
mod session_ws;
#[path = "../examples/mock_sidecar/util.rs"]
mod util;

use std::sync::Arc;
use std::time::Duration;

use tokio::net::TcpListener;
use zhuye_mobile_core::ws::{PtyEvent, PtyStream, SessionStream, SessionTarget, StreamEvent};
use zhuye_mobile_core::{PeerClient, RuntimeHandle, ops};
use zhuye_protocol::EventMsg;

use data::{FG, PROJECT};
use server::{MockConfig, serve_listener};

const WAIT: Duration = Duration::from_secs(6);

async fn spawn_mock(token: Option<&str>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("local_addr"));
    let cfg = MockConfig {
        token: token.map(str::to_owned),
    };
    tokio::spawn(serve_listener(listener, cfg));
    base
}

#[tokio::test]
async fn token_protected_mock_rejects_missing_or_wrong_credentials() {
    let base = spawn_mock(Some("demo-secret")).await;
    let runtime = RuntimeHandle::new().expect("runtime");

    let unauth = Arc::new(PeerClient::with_endpoint(&base, None).expect("client"));
    let err = unauth.status().await.unwrap_err();
    assert!(err.is_auth_rejected(), "expected 401, got {err}");

    let wrong = Arc::new(PeerClient::with_endpoint(&base, Some("bad")).expect("client"));
    assert!(wrong.status().await.unwrap_err().is_auth_rejected());

    // WS 握手缺口令也应返回 401 并终止（不进入无限重连）。
    let mut stream = SessionStream::connect(
        &runtime,
        unauth,
        SessionTarget {
            workspace: Some(PROJECT.into()),
            session_id: Some(FG.into()),
            live: true,
        },
    );
    let ev = tokio::time::timeout(WAIT, stream.recv())
        .await
        .expect("ws event")
        .expect("alive");
    assert!(
        matches!(ev, StreamEvent::Failed { ref code, .. } if code == "http_401"),
        "expected WS http_401 Failed, got {ev:?}"
    );
}

#[tokio::test]
async fn full_mock_sidecar_happy_path_over_core_client() {
    let base = spawn_mock(Some("demo-secret")).await;
    let runtime = RuntimeHandle::new().expect("runtime");
    let client = Arc::new(PeerClient::with_endpoint(&base, Some("demo-secret")).expect("client"));

    // 1. 探测与能力信息
    let report = client.probe().await.expect("probe");
    assert!(report.status.ready && report.status.mobile_web_enabled);
    let boot = report.bootstrap.expect("bootstrap");
    assert!(boot.auth_required);

    // 2. 工作区与历史快照
    let workspaces = client.workspaces().await.expect("workspaces");
    assert!(!workspaces.is_empty());
    let snap = client
        .session_snapshot(FG, Some(PROJECT))
        .await
        .expect("snapshot");
    assert_eq!(snap.session_id, FG);
    assert!(!snap.records.is_empty());

    // 3. 会话 WS：打开 → 首帧 SessionConfigured → 提交消息 → 收到事件
    let stream = SessionStream::connect(
        &runtime,
        client.clone(),
        SessionTarget {
            workspace: Some(PROJECT.into()),
            session_id: Some(FG.into()),
            live: true,
        },
    );
    let (submitter, mut events) = stream.into_parts();
    let mut opened = false;
    let mut configured = false;
    for _ in 0..8 {
        let ev = tokio::time::timeout(WAIT, events.recv())
            .await
            .expect("session event")
            .expect("channel open");
        match ev {
            StreamEvent::Opened => opened = true,
            StreamEvent::Event(e) if matches!(e.msg, EventMsg::SessionConfigured(_)) => {
                configured = true;
                break;
            }
            _ => {}
        }
    }
    assert!(
        opened && configured,
        "opened={opened} configured={configured}"
    );
    submitter
        .submit(ops::user_input("e2e hello"))
        .expect("submit");
    let mut saw_turn_event = false;
    for _ in 0..16 {
        let ev = tokio::time::timeout(WAIT, events.recv())
            .await
            .expect("turn event")
            .expect("channel open");
        if matches!(ev, StreamEvent::Event(_)) {
            saw_turn_event = true;
            break;
        }
    }
    assert!(saw_turn_event);

    // 4. 文件浏览、读写与搜索
    let listing = client
        .fs_list(PROJECT, None, Some(1))
        .await
        .expect("fs_list");
    assert!(!listing.direct_children().is_empty());
    let readme_path = format!("{PROJECT}/README.md");
    let readme = client
        .fs_read(PROJECT, &readme_path)
        .await
        .expect("fs_read");
    assert!(!readme.content.is_empty());
    let updated = format!("{}\n# e2e", readme.content);
    client
        .fs_write(PROJECT, &readme_path, &updated)
        .await
        .expect("fs_write");
    let reread = client
        .fs_read(PROJECT, &readme_path)
        .await
        .expect("fs_read 2");
    assert!(reread.content.ends_with("# e2e"));
    let hits = client
        .search(PROJECT, "main", Some(40))
        .await
        .expect("search");
    assert!(!hits.hits.is_empty());

    // 5. Git 状态、diff、暂存与提交
    let status = client.git_status(PROJECT).await.expect("git_status");
    assert!(status.is_repo);
    let diff = client
        .git_working_diff(PROJECT)
        .await
        .expect("git_working_diff");
    assert!(diff.contains("diff --git"));
    client
        .git_stage(PROJECT, &["README.md".into()])
        .await
        .expect("git_stage");
    let commit = client
        .git_commit(PROJECT, "e2e commit")
        .await
        .expect("git_commit");
    assert!(!commit.is_empty());

    // 6. 远程终端 PTY 握手
    let mut pty = PtyStream::connect(&runtime, client, PROJECT, 80, 24);
    let ev = tokio::time::timeout(WAIT, pty.recv())
        .await
        .expect("pty opened")
        .expect("pty channel");
    assert!(matches!(ev, PtyEvent::Opened), "got {ev:?}");
}
