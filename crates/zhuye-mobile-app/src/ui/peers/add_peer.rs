//! 添加设备（配对）：粘贴桌面端二维码页的配对链接，或手动填写地址与口令；测试连接后保存。
//!
//! 链接形如 `http(s)://主机:端口/mobile?token=…`，解析规则见 core 的 `parse_pairing_input`
//! （与桌面端 `p2p/probe.rs#normalize_manual_base_url` 一致）。

use gpui::{AnyElement, App, Context, Entity, EventEmitter, Subscription, Window, div, prelude::*};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IconName, Sizable,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
};
use zhuye_mobile_core::{
    PairingDraft, PeerClient, PeerConfig, http::ProbeReport, pairing::parse_pairing_input,
};

use crate::platform;
use crate::state::{AppState, Nav, ToastLevel, spawn_io};
use crate::ui::{card, error_box, page, scan_qr_icon, section_title};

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
        if auto_probe && this.draft.is_some() {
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

    fn start_scan(&mut self, cx: &mut Context<Self>) {
        if let Err(err) = platform::start_qr_scan() {
            self.app
                .update(cx, |app, cx| app.toast(ToastLevel::Error, err, cx));
        }
    }

    fn clear_saved_token(&mut self, cx: &mut Context<Self>) {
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
        let theme = cx.theme().clone();
        let effective = self.effective_draft(cx);
        let can_save = effective.is_some() && !self.testing;
        page("add-peer-page")
            .child(section_title("扫码或粘贴配对链接", cx))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(Textarea::new(&self.link)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                Button::new("pair-scan")
                                    .outline()
                                    .small()
                                    .icon(scan_qr_icon())
                                    .label("扫码")
                                    .on_click(cx.listener(|this, _, _, cx| this.start_scan(cx))),
                            )
                            .child(
                                Button::new("pair-paste")
                                    .outline()
                                    .small()
                                    .icon(IconName::Copy)
                                    .label("粘贴")
                                    .on_click(
                                        cx.listener(|this, _, window, cx| {
                                            this.paste_link(window, cx)
                                        }),
                                    ),
                            ),
                    ),
            )
            .children(self.link_error.clone().map(|msg| error_box(msg, cx)))
            .child(section_title("或手动填写", cx))
            .child(
                card(cx)
                    .child(field_row("地址", &self.manual_addr, cx))
                    .child(field_row("口令", &self.manual_token, cx))
                    .child(field_row("名称", &self.label, cx)),
            )
            .children(
                effective
                    .as_ref()
                    .map(|(draft, reused)| self.draft_box(draft, *reused, cx)),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("pair-test")
                            .outline()
                            .flex_1()
                            .label(if self.testing { "连接中…" } else { "测试连接" })
                            .loading(self.testing)
                            .loading_icon(IconName::LoaderCircle)
                            .disabled(effective.is_none() || self.testing)
                            .on_click(cx.listener(|this, _, _, cx| this.test_connection(cx))),
                    )
                    .child(
                        Button::new("pair-save")
                            .primary()
                            .flex_1()
                            .label("保存")
                            .disabled(!can_save)
                            .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    ),
            )
            .children(self.report.as_ref().map(|report| match report {
                Ok(report) => report_box(report, cx),
                Err(message) => error_box(message.clone(), cx),
            }))
            .child(div().text_xs().text_color(theme.muted_foreground).child(
                "保存后鉴权会持久化在本机（iOS Keychain / Android Keystore），下次直接点击设备即可连接，无需重复扫码。",
            ))
    }
}

impl AddPeerView {
    /// 解析结果的摘要，保存前确认连到哪里与是否沿用已保存口令。
    fn draft_box(
        &self,
        draft: &PairingDraft,
        reused_saved_token: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let token_text = if reused_saved_token {
            "已沿用本机保存的口令"
        } else if draft.auth_token.is_some() {
            "带口令"
        } else {
            "不带口令"
        };
        div()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .p_3()
            .rounded(theme.radius_lg)
            .bg(theme.secondary)
            .text_sm()
            .child(
                Icon::new(IconName::CircleCheck)
                    .small()
                    .text_color(theme.success),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(div().truncate().child(draft.base_url.clone()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("{} · {}", draft.host_label, token_text)),
                    ),
            )
            .when(reused_saved_token, |d| {
                d.child(
                    Button::new("pair-clear-saved-token")
                        .ghost()
                        .small()
                        .label("清除旧口令")
                        .on_click(cx.listener(|this, _, _, cx| this.clear_saved_token(cx))),
                )
            })
            .into_any_element()
    }
}

fn field_row(name: &'static str, state: &Entity<InputState>, cx: &App) -> AnyElement {
    let theme = cx.theme().clone();
    div()
        .flex()
        .items_center()
        .gap_3()
        .child(
            div()
                .w_10()
                .flex_none()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(name),
        )
        .child(div().flex_1().min_w_0().child(Input::new(state)))
        .into_any_element()
}

fn report_box(report: &ProbeReport, cx: &App) -> AnyElement {
    let status = &report.status;
    let host = report
        .bootstrap
        .as_ref()
        .map(|boot| boot.host_name.as_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("桌面端可达");
    let mut lines: Vec<String> = vec![host.to_owned()];
    if !status.model.is_empty() {
        lines.push(format!("模型：{}", status.model));
    }
    let trust = status.trust_mode.as_str();
    lines.push(if trust.is_empty() {
        format!("版本：{}", status.version)
    } else {
        format!("版本：{} · 信任模式 {trust}", status.version)
    });
    lines.push(format!("延迟：{} ms", report.latency_ms));
    lines.push(if status.allow_remote_write {
        "允许远程写入".to_string()
    } else {
        "只读：桌面端未允许远程写入".to_string()
    });
    card(cx)
        .children(lines.into_iter().map(|line| div().text_sm().child(line)))
        .into_any_element()
}
