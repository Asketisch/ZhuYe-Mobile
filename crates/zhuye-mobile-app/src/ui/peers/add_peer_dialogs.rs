//! 添加设备页的风险确认文案与决策纯函数（自 `add_peer.rs` 拆分，便于单测并保持文件精简）。

use zhuye_mobile_core::pairing::EndpointSecurity;

/// 确认弹窗的文案与危险样式配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ConfirmCopy {
    pub title: &'static str,
    pub message: &'static str,
    pub ok_label: &'static str,
    pub danger: bool,
}

/// 探测前的风险分级确认（M6）：仅 `PlainLan` / `PlainPublic` 需要弹窗确认。
pub(super) fn probe_confirm_copy(
    security: EndpointSecurity,
    reused_saved_token: bool,
) -> Option<ConfirmCopy> {
    match security {
        EndpointSecurity::Https | EndpointSecurity::PlainTailnetOrLoopback => None,
        EndpointSecurity::PlainLan => Some(ConfirmCopy {
            title: "局域网明文连接风险",
            message: if reused_saved_token {
                "目标地址为局域网明文 HTTP，继续探测将把本机已保存的访问口令明文发往该地址，建议优先走 Tailscale 或 HTTPS。确定继续吗？"
            } else {
                "目标地址为局域网明文 HTTP，口令与会话内容可能被同网段监听，建议优先走 Tailscale 或 HTTPS。确定继续吗？"
            },
            ok_label: "继续探测",
            danger: false,
        }),
        EndpointSecurity::PlainPublic => Some(ConfirmCopy {
            title: "公网明文连接风险",
            message: if reused_saved_token {
                "目标地址为公网明文 HTTP，继续探测将把本机已保存的访问口令明文发往该地址，确认继续吗？"
            } else {
                "目标地址为公网明文 HTTP，口令与会话内容可能被监听，确认继续吗？"
            },
            ok_label: "继续探测",
            danger: true,
        }),
    }
}

/// 保存前的风险与连通性确认（M6 + L2）：区分公网 / 局域网明文，以及「尚未测试 / 上次探测失败」。
pub(super) fn save_confirm_copy(
    security: EndpointSecurity,
    probe: Option<Result<(), ()>>,
) -> Option<ConfirmCopy> {
    let verified = matches!(probe, Some(Ok(())));
    let failed = matches!(probe, Some(Err(())));
    match (security, verified) {
        (EndpointSecurity::Https | EndpointSecurity::PlainTailnetOrLoopback, true) => None,
        (EndpointSecurity::PlainPublic, false) => Some(ConfirmCopy {
            title: "公网明文且未验证连接",
            message: if failed {
                "目标地址为公网明文 HTTP 且上次探测未成功，保存后口令与会话可能暴露且连接失败。确定仍要保存吗？"
            } else {
                "目标地址为公网明文 HTTP 且尚未验证连接成功，保存后口令与会话可能暴露。确定仍要保存吗？"
            },
            ok_label: "仍要保存",
            danger: true,
        }),
        (EndpointSecurity::PlainPublic, true) => Some(ConfirmCopy {
            title: "公网明文连接风险",
            message: "目标地址为公网明文 HTTP，口令与会话内容可能被监听。建议走 Tailscale 或 HTTPS，确定仍要保存吗？",
            ok_label: "仍要保存",
            danger: true,
        }),
        (EndpointSecurity::PlainLan, false) => Some(ConfirmCopy {
            title: "局域网明文且未验证连接",
            message: if failed {
                "目标地址为局域网明文 HTTP 且上次探测未成功，建议优先走 Tailscale 或 HTTPS。确定仍要保存吗？"
            } else {
                "目标地址为局域网明文 HTTP 且尚未测试连接，建议优先走 Tailscale 或 HTTPS。确定仍要保存吗？"
            },
            ok_label: "仍要保存",
            danger: false,
        }),
        (EndpointSecurity::PlainLan, true) => Some(ConfirmCopy {
            title: "局域网明文连接风险",
            message: "目标地址为局域网明文 HTTP，口令与会话内容可能被同网段监听。建议优先走 Tailscale 或 HTTPS，确定仍要保存吗？",
            ok_label: "仍要保存",
            danger: false,
        }),
        (EndpointSecurity::Https | EndpointSecurity::PlainTailnetOrLoopback, false) => {
            if failed {
                Some(ConfirmCopy {
                    title: "上次探测未成功",
                    message: "上次连接探测失败，保存后可能在连接时仍不可达（适用于桌面端休眠或稍后排查）。确定保存吗？",
                    ok_label: "确认保存",
                    danger: false,
                })
            } else {
                Some(ConfirmCopy {
                    title: "尚未测试连接",
                    message: "当前地址尚未执行连接测试，保存后可能在连接时失败（适用于离线预填）。确定保存吗？",
                    ok_label: "确认保存",
                    danger: false,
                })
            }
        }
    }
}

#[cfg(test)]
#[path = "add_peer_dialogs_tests.rs"]
mod tests;
