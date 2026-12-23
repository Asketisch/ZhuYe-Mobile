//! 桌面预览专用启动种子（仅非移动端编译）：按环境变量种入设备并直达目标屏。

use std::time::Duration;

use gpui::{App, Context, Window};
use zhuye_mobile_core::PeerConfig;

use super::AppShell;
use super::screen::Screen;
use crate::platform;

/// 种子消息的延迟：等窗口打开、快照与握手完成后再发。
const SEND_DELAY: Duration = Duration::from_millis(2500);

pub(super) fn apply_seed(shell: &mut AppShell, window: &mut Window, cx: &mut Context<AppShell>) {
    let Some(app) = shell.app.clone() else {
        return;
    };
    let Some(seed) = platform::seed() else {
        return;
    };
    let peer_id = seed.peer.as_deref().and_then(|url| {
        let draft = match zhuye_mobile_core::pairing::parse_pairing_input(url) {
            Ok(draft) => draft,
            Err(e) => {
                log::error!("ZHUYE_MOBILE_PEER 无法解析：{e}");
                return None;
            }
        };
        let mut peer = PeerConfig::from_draft(&draft, Some("预览设备"));
        // 地址相同的旧记录沿用其 id，避免每次启动都多出一条。
        if let Some(existing) = app
            .read(cx)
            .peers
            .iter()
            .find(|p| p.base_url == peer.base_url)
        {
            peer.id = existing.id.clone();
        }
        let id = peer.id.clone();
        let saved = app.update(cx, |app, cx| app.upsert_peer(peer, cx));
        if let Err(e) = saved {
            log::error!("写入预览设备失败：{e}");
            return None;
        }
        Some(id)
    });
    if let Some(route) = platform::seed_route(&seed, peer_id.as_deref().unwrap_or_default()) {
        shell.push(route, window, cx);
    }
    let send = seed
        .send
        .filter(|_| matches!(shell.stack.last(), Some((Screen::Chat(_), _))));
    let search = seed
        .search
        .filter(|_| matches!(shell.stack.last(), Some((Screen::Search(_), _))));
    if send.is_none() && search.is_none() {
        return;
    }
    let window = shell.window;
    let shell_weak = cx.weak_entity();
    let target_id = shell.stack.last().map(|(s, _)| s.view().entity_id());
    cx.spawn(async move |_this, cx| {
        cx.background_executor().timer(SEND_DELAY).await;
        cx.update(|cx: &mut App| {
            let _ = window.update(cx, |_, window, cx| {
                let _ = shell_weak.update(cx, |shell, cx| {
                    let Some((top, _)) = shell.stack.last() else {
                        return;
                    };
                    // 若用户已离开该屏则不再触发自动发送/搜索。
                    if target_id != Some(top.view().entity_id()) {
                        return;
                    }
                    match (top, send, search) {
                        (Screen::Chat(view), Some(text), _) => {
                            view.update(cx, |chat, cx| chat.seed_send(text, window, cx))
                        }
                        (Screen::Search(view), _, Some(query)) => {
                            view.update(cx, |search, cx| search.seed_search(&query, window, cx))
                        }
                        _ => {}
                    }
                });
            });
        });
    })
    .detach();
}
