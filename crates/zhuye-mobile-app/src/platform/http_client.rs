//! 本地最小 `gpui::http_client::HttpClient` 适配器（仅用于 markdown 远程图片加载）。
//!
//! 直接复用工作区 `reqwest`（仅启用 `rustls-tls-webpki-roots`），不引入 `gpui-kit-native-http`，
//! 避免特性合并把 `rustls-tls-native-roots`、`macos-system-configuration` 与 `socks` 拉进安装包。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use futures::{AsyncReadExt as _, FutureExt as _};
use gpui::http_client::{
    AsyncBody, HttpClient, Inner, RedirectPolicy, Request, RequestTimeout, Response, Url,
    http::{self, HeaderValue},
};
use reqwest::redirect;
use zhuye_mobile_core::RuntimeHandle;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum PolicyKey {
    NoFollow,
    Limited(usize),
}

pub(super) struct RustlsHttpClient {
    runtime: RuntimeHandle,
    default_client: reqwest::Client,
    by_policy: Mutex<HashMap<PolicyKey, reqwest::Client>>,
}

impl RustlsHttpClient {
    pub(super) fn new(runtime: RuntimeHandle) -> Result<Self, reqwest::Error> {
        let default_client = build_client(redirect::Policy::default())?;
        Ok(Self {
            runtime,
            default_client,
            by_policy: Mutex::default(),
        })
    }

    fn client_for(
        &self,
        policy: Option<&RedirectPolicy>,
    ) -> Result<reqwest::Client, reqwest::Error> {
        let Some(policy) = policy else {
            return Ok(self.default_client.clone());
        };
        let (key, reqwest_policy) = match policy {
            RedirectPolicy::NoFollow => (PolicyKey::NoFollow, redirect::Policy::none()),
            RedirectPolicy::FollowLimit(limit) => (
                PolicyKey::Limited(*limit as usize),
                redirect::Policy::limited(*limit as usize),
            ),
            RedirectPolicy::FollowAll => (PolicyKey::Limited(100), redirect::Policy::limited(100)),
        };
        let mut map = self.by_policy.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(client) = map.get(&key) {
            return Ok(client.clone());
        }
        let client = build_client(reqwest_policy)?;
        map.insert(key, client.clone());
        Ok(client)
    }
}

fn build_client(policy: redirect::Policy) -> Result<reqwest::Client, reqwest::Error> {
    reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(CONNECT_TIMEOUT)
        .redirect(policy)
        .build()
}

impl HttpClient for RustlsHttpClient {
    fn user_agent(&self) -> Option<&HeaderValue> {
        None
    }

    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(
        &self,
        req: Request<AsyncBody>,
    ) -> BoxFuture<'static, gpui::Result<Response<AsyncBody>>> {
        let (parts, body) = req.into_parts();
        let client = match self.client_for(parts.extensions.get::<RedirectPolicy>()) {
            Ok(client) => client,
            Err(e) => return futures::future::ready(Err(e.into())).boxed(),
        };
        let runtime = self.runtime.clone();
        let timeout = parts.extensions.get::<RequestTimeout>().map(|t| t.0);
        let uri = parts.uri.to_string();
        let method = parts.method;
        let headers = parts.headers;

        async move {
            let payload: Vec<u8> = match body.0 {
                Inner::Empty => Vec::new(),
                Inner::Bytes(cursor) => cursor.into_inner().to_vec(),
                Inner::AsyncReader(mut reader) => {
                    let mut buf = Vec::new();
                    reader.read_to_end(&mut buf).await?;
                    buf
                }
            };
            let result = runtime
                .spawn(async move {
                    let mut builder = client.request(method, uri).headers(headers);
                    if let Some(timeout) = timeout {
                        builder = builder.timeout(timeout);
                    }
                    if !payload.is_empty() {
                        builder = builder.body(payload);
                    }
                    let resp = builder.send().await?;
                    let status = resp.status().as_u16();
                    let version = resp.version();
                    let headers = resp.headers().clone();
                    let bytes = resp.bytes().await?;
                    Ok::<_, reqwest::Error>((status, version, headers, bytes))
                })
                .await??;

            let (status, version, headers, bytes) = result;
            let mut builder = http::Response::builder().status(status).version(version);
            if let Some(map) = builder.headers_mut() {
                *map = headers;
            }
            Ok(builder.body(AsyncBody::from(bytes.to_vec()))?)
        }
        .boxed()
    }
}

pub(super) fn install(runtime: RuntimeHandle, cx: &mut gpui::App) {
    match RustlsHttpClient::new(runtime) {
        Ok(client) => cx.set_http_client(Arc::new(client)),
        Err(e) => log::error!("HTTP 客户端初始化失败：{e}"),
    }
}
