//! 添加设备（配对）：粘贴桌面端二维码页的配对链接，或手动填写地址与口令；测试连接后保存。
//!
//! 链接形如 `http(s)://主机:端口/mobile?token=…`，解析规则见 core 的 `parse_pairing_input`
//! （与桌面端 `p2p/probe.rs#normalize_manual_base_url` 一致）。

use gpui::{App, Context, Entity, EventEmitter, Subscription, Window, div, prelude::*, px};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{
    Disableable, IconName, Sizable, WindowExt as _,
    dialog::{DialogClose, DialogFooter},
    input::{InputEvent, InputState, Textarea, TextareaState},
};
use zhuye_mobile_core::{
    PairingDraft, PeerClient, PeerConfig,
    http::ProbeReport,
    pairing::{classify_endpoint, parse_pairing_input},
};

use super::add_peer_cards::{draft_box, field_row, report_box, scan_hero_card};
use crate::platform;
use crate::state::{AppState, Nav, ToastLevel, spawn_io};
use crate::theme;
use crate::ui::{card, error_box, grouped_card, hairline_divider, page, section_title};

/// 一次「测试连接」的结果。
type Report = Result<ProbeReport, String>;

pub struct AddPeerView {
    app: Entity<AppState>,
    /// 粘贴的配对链接（多行，方便长链接换行显示）。
    link: Entity<TextareaState>,
    manual_addr: Entity<InputState>,
    manual_token: Entity<InputState>,
    label: Entity<InputState>,
    /// 当前输入解析出的连接信息；`None` 表示还无法识别。
    draft: Option<PairingDraft>,
    /// 当新输入未带口令且命中已保存设备时，是否保留其既有口令。
    keep_existing_token: bool,
    link_error: Option<String>,
    report: Option<Report>,
    testing: bool,
    /// 测试连接请求代际号：输入变动或再次点击时递增，丢弃过期结果。
    probe_seq: u64,
    _subscriptions: Vec<Subscription>,
}

impl AddPeerView {
    pub fn new(
        app: Entity<AppState>,
        prefill: Option<String>,
        auto_probe: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let link = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx)
                .auto_grow(2, 6)
                .placeholder("http://主机:4732/mobile?token=…");
            if let Some(text) = prefill.as_deref() {
                state.set_value(text, window, cx);
            }
            state
        });
        let manual_addr = cx.new(|cx| {
            InputState::new(window, cx).placeholder("主机名或 IP:端口，如 100.64.0.1:4732")
        });
        let manual_token = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("访问口令（桌面端要求时填写）")
        });
        let label = cx.new(|cx| InputState::new(window, cx).placeholder("可选，默认用主机名"));
        let subscriptions = vec![
            cx.subscribe_in(&link, window, |this, _, ev, window, cx| {
                this.on_input_event(ev, window, cx)
            }),
            cx.subscribe_in(&manual_addr, window, |this, _, ev, window, cx| {
                this.on_input_event(ev, window, cx)
            }),
            cx.subscribe_in(&manual_token, window, |this, _, ev, window, cx| {
                this.on_input_event(ev, window, cx)
            }),
            cx.subscribe_in(&label, window, |this, _, ev, window, cx| {
                this.on_label_event(ev, window, cx)
            }),
        ];
        let mut this = Self {
            app,
            link,
            manual_addr,
            manual_token,
            label,
            draft: None,
            keep_existing_token: true,
            link_error: None,
            report: None,
            testing: false,
            probe_seq: 0,
            _subscriptions: subscriptions,
        };
        this.reparse(cx);
        if auto_probe
            && this
                .draft
                .as_ref()
                .is_some_and(|d| !classify_endpoint(&d.base_url).is_plain_public())
        {
            this.test_connection(cx);
        }
        this
    }

    fn on_input_event(&mut self, ev: &InputEvent, _: &mut Window, cx: &mut Context<Self>) {
        match ev {
            InputEvent::Change => self.reparse(cx),
            InputEvent::Focus => platform::show_keyboard(),
            InputEvent::Blur => platform::hide_keyboard(),
            InputEvent::PressEnter { .. } => {}
        }
    }

    fn on_label_event(&mut self, ev: &InputEvent, _: &mut Window, _: &mut Context<Self>) {
        match ev {
            InputEvent::Focus => platform::show_keyboard(),
            InputEvent::Blur => platform::hide_keyboard(),
            InputEvent::Change | InputEvent::PressEnter { .. } => {}
        }
    }

    /// 根据当前输入重新解析：链接优先；没有链接时用「地址 + 口令」手动表单。
    fn reparse(&mut self, cx: &mut Context<Self>) {
        let link_text = self.link.read(cx).value().trim().to_owned();
        let addr = self.manual_addr.read(cx).value().trim().to_owned();
        let token = self.manual_token.read(cx).value().trim().to_owned();
        let (parsed, err_msg) = if !link_text.is_empty() {
            match parse_pairing_input(&link_text) {
                Ok(mut draft) => {
                    // 链接本身未带 token 时，允许用户通过下方「口令」栏补填一次。
                    if draft.auth_token.is_none() && !token.is_empty() {
                        draft.auth_token = Some(token);
                    }
                    (Some(draft), None)
                }
                Err(e) => (None, Some(e.to_string())),
            }
        } else if !addr.is_empty() {
            match parse_pairing_input(&addr) {
                Ok(mut draft) => {
                    if !token.is_empty() {
                        draft.auth_token = Some(token);
                    }
                    (Some(draft), None)
                }
                Err(e) => (None, Some(e.to_string())),
            }
        } else {
            (None, None)
        };
        self.link_error = err_msg;
        self.keep_existing_token = true;
        // 任何修改都让上次的测试结果与在途探测失效。
        self.probe_seq = self.probe_seq.wrapping_add(1);
        self.testing = false;
        self.report = None;
        self.draft = parsed;
        cx.notify();
    }

    fn existing_peer(&self, base_url: &str, cx: &App) -> Option<PeerConfig> {
        self.app
            .read(cx)
            .peers
            .iter()
            .find(|p| p.base_url == base_url)
            .cloned()
    }

    /// 计算实际生效的草稿，并标记是否沿用了本机已保存的口令。
    fn effective_draft(&self, cx: &App) -> Option<(PairingDraft, bool)> {
        let mut draft = self.draft.clone()?;
        let reused = if draft.auth_token.is_none() && self.keep_existing_token {
            if let Some(tok) = self
                .existing_peer(&draft.base_url, cx)
                .and_then(|p| p.auth_token)
                .filter(|t| !t.trim().is_empty())
            {
                draft.auth_token = Some(tok);
                true
            } else {
                false
            }
        } else {
            false
        };
        Some((draft, reused))
    }

    fn paste_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match platform::clipboard_read() {
            Some(text) => {
                self.link
                    .update(cx, |state, cx| state.set_value(text, window, cx));
                // `InputBaseState::set_value` 不发 InputEvent::Change，需显式重新解析。
                self.reparse(cx);
            }
            None => self.app.update(cx, |app, cx| {
                app.toast(ToastLevel::Info, "剪贴板里没有文本", cx)
            }),
        }
    }

    pub(super) fn start_scan(&mut self, cx: &mut Context<Self>) {
        if let Err(err) = platform::start_qr_scan() {
            self.app
                .update(cx, |app, cx| app.toast(ToastLevel::Error, err, cx));
        }
    }

    pub(super) fn clear_saved_token(&mut self, cx: &mut Context<Self>) {
        self.keep_existing_token = false;
        self.probe_seq = self.probe_seq.wrapping_add(1);
        self.testing = false;
        self.report = None;
        cx.notify();
    }

    /// `GET /status` + `GET /mobile/api/bootstrap`：验证可达、鉴权，并显示桌面端信息。
    fn test_connection(&mut self, cx: &mut Context<Self>) {
        let Some((draft, _)) = self.effective_draft(cx) else {
            return;
        };
        let has_token = draft.auth_token.is_some();
        self.probe_seq = self.probe_seq.wrapping_add(1);
        let seq = self.probe_seq;
        match PeerClient::with_endpoint(&draft.base_url, draft.auth_token.as_deref()) {
            Err(e) => self.report = Some(Err(e.to_string())),
            Ok(client) => {
                self.testing = true;
                let runtime = self.app.read(cx).runtime.clone();
                spawn_io(
                    cx,
                    &runtime,
                    async move { client.probe().await },
                    move |this, result, cx| {
                        if this.probe_seq != seq {
                            return;
                        }
                        this.testing = false;
                        this.report = Some(result.map_err(|e| {
                            if e.is_auth_rejected() && !has_token {
                                "桌面端要求口令：请在桌面端开启「二维码包含 Token」后重新扫码，或在上方「口令」栏填写一次（保存后免重扫）。".to_string()
                            } else {
                                e.to_string()
                            }
                        }));
                        cx.notify();
                    },
                );
            }
        }
        cx.notify();
    }

    fn request_test_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((draft, reused)) = self.effective_draft(cx) else {
            return;
        };
        if !classify_endpoint(&draft.base_url).is_plain_public() {
            self.test_connection(cx);
            return;
        }
        let view = cx.weak_entity();
        let detail = if reused {
            "目标地址为公网明文 HTTP，继续探测将把本机已保存的访问口令明文发往该地址，确认继续吗？"
        } else {
            "目标地址为公网明文 HTTP，口令与会话内容可能被监听，确认继续探测吗？"
        };
        window.open_dialog(cx, move |dialog, _, _| {
            let view = view.clone();
            dialog.title("公网明文连接风险").child(detail).footer(
                DialogFooter::new()
                    .child(DialogClose::new().child(Button::new("probe-cancel").label("取消")))
                    .child(Button::new("probe-ok").danger().label("继续探测").on_click(
                        move |_, window, cx| {
                            let _ = view.update(cx, |this, cx| this.test_connection(cx));
                            window.close_dialog(cx);
                        },
                    )),
            )
        });
    }

    fn request_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.draft.clone() else {
            return;
        };
        let is_public = classify_endpoint(&draft.base_url).is_plain_public();
        let verified = matches!(self.report, Some(Ok(_)));
        if !is_public && verified {
            self.save(cx);
            return;
        }
        let (title, message, ok_label) = if is_public && !verified {
            (
                "公网明文且未验证连接",
                "目标地址为公网明文 HTTP 且尚未验证连接成功，保存后口令与会话可能暴露。确定仍要保存吗？",
                "仍要保存",
            )
        } else if is_public {
            (
                "公网明文连接风险",
                "目标地址为公网明文 HTTP，口令与会话内容可能被监听。建议走 Tailscale 或 HTTPS，确定仍要保存吗？",
                "仍要保存",
            )
        } else {
            (
                "尚未验证连接",
                "当前地址尚未探测成功，保存后可能在连接时失败（适用于桌面端休眠或离线预填）。确定保存吗？",
                "确认保存",
            )
        };
        let view = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let view = view.clone();
            dialog.title(title).child(message).footer(
                DialogFooter::new()
                    .child(DialogClose::new().child(Button::new("save-cancel").label("取消")))
                    .child(Button::new("save-ok").danger().label(ok_label).on_click(
                        move |_, window, cx| {
                            let _ = view.update(cx, |this, cx| this.save(cx));
                            window.close_dialog(cx);
                        },
                    )),
            )
        });
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.draft.clone() else {
            return;
        };
        let existing = self.existing_peer(&draft.base_url, cx);
        let label = self.label.read(cx).value().trim().to_owned();
        let report_host = match &self.report {
            Some(Ok(report)) => report
                .bootstrap
                .as_ref()
                .map(|b| b.host_name.trim())
                .filter(|n| !n.is_empty()),
            _ => None,
        };
        let explicit_label = if !label.is_empty() {
            Some(label.as_str())
        } else if existing.is_none() {
            report_host
        } else {
            None
        };
        let peer = PeerConfig::merge_from_draft(
            existing.as_ref(),
            &draft,
            explicit_label,
            self.keep_existing_token,
        );
        let status = match &self.report {
            Some(Ok(report)) => Some(report.status.clone()),
            _ => None,
        };
        let peer_id = peer.id.clone();
        let saved = self.app.update(cx, |app, cx| {
            let result = app.upsert_peer(peer, cx);
            if result.is_ok() {
                match status {
                    Some(status) => app.note_status(&peer_id, status, cx),
                    None => {
                        app.status.remove(&peer_id);
                    }
                }
            }
            result
        });
        match saved {
            Ok(()) => cx.emit(Nav::Pop),
            Err(e) => self.app.update(cx, |app, cx| app.toast_error(&e, cx)),
        }
    }
}

impl EventEmitter<Nav> for AddPeerView {}

impl Render for AddPeerView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette();
        let effective = self.effective_draft(cx);
        let can_save = effective.is_some() && !self.testing;
        page("add-peer-page")
            .child(scan_hero_card(cx))
            .child(section_title("或粘贴配对链接", cx))
            .child(
                card(cx)
                    .child(Textarea::new(&self.link).appearance(false))
                    .child(
                        div().flex().justify_end().child(
                            Button::new("pair-paste")
                                .outline()
                                .small()
                                .icon(IconName::Copy)
                                .label("从剪贴板粘贴")
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.paste_link(window, cx)),
                                ),
                        ),
                    ),
            )
            .children(self.link_error.clone().map(|msg| error_box(msg, cx)))
            .child(section_title("或手动填写", cx))
            .child(
                grouped_card()
                    .child(field_row("地址", &self.manual_addr))
                    .child(hairline_divider())
                    .child(field_row("口令", &self.manual_token))
                    .child(hairline_divider())
                    .child(field_row("名称", &self.label)),
            )
            .children(
                effective
                    .as_ref()
                    .map(|(draft, reused)| draft_box(draft, *reused, cx)),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .pt(px(2.0))
                    .child(
                        Button::new("pair-test")
                            .outline()
                            .flex_1()
                            .label(if self.testing { "连接中…" } else { "测试连接" })
                            .loading(self.testing)
                            .loading_icon(IconName::LoaderCircle)
                            .disabled(effective.is_none() || self.testing)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.request_test_connection(window, cx)
                            })),
                    )
                    .child(
                        Button::new("pair-save")
                            .primary()
                            .flex_1()
                            .label("保存")
                            .disabled(!can_save)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.request_save(window, cx)),
                            ),
                    ),
            )
            .children(self.report.as_ref().map(|report| match report {
                Ok(report) => report_box(report, cx),
                Err(message) => error_box(message.clone(), cx),
            }))
            .child(div().px(px(2.0)).text_xs().text_color(p.fg_4).child(
                "保存后鉴权会持久化在本机（iOS Keychain / Android Keystore），下次直接点击设备即可连接，无需重复扫码。",
            ))
    }
}
