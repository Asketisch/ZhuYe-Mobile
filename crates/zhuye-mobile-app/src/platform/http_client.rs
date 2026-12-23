//! 本地最小 `gpui::http_client::HttpClient` 适配器（默认禁用第三方远程图片加载）。
//!
//! 审查报告 M7：助手 Markdown 可包含任意外链 `![](https://...)`，若无限制发起请求会带来
//! 隐私追踪、重定向链与超大响应内存风险。默认直接拒绝远程请求；保留适配器仅避免
//! 引入 `gpui-kit-native-http`（其默认特性会拉进 `rustls-tls-native-roots` 等依赖，违背红线 #2）。

use std::sync::Arc;

use futures::FutureExt as _;
use futures::future::BoxFuture;
use gpui::http_client::{AsyncBody, HttpClient, Request, Response, Url, http::HeaderValue};
use zhuye_mobile_core::RuntimeHandle;

pub(super) struct DisabledRemoteHttpClient;

impl HttpClient for DisabledRemoteHttpClient {
    fn user_agent(&self) -> Option<&HeaderValue> {
        None
    }

    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(
        &self,
        _req: Request<AsyncBody>,
    ) -> BoxFuture<'static, gpui::Result<Response<AsyncBody>>> {
        let err = std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "已禁用第三方远程图片加载",
        );
        futures::future::ready(Err(err.into())).boxed()
    }
}

pub(super) fn install(_runtime: RuntimeHandle, cx: &mut gpui::App) {
    cx.set_http_client(Arc::new(DisabledRemoteHttpClient));
}
