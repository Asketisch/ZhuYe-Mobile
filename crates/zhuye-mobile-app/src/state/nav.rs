//! 导航：路由描述与屏幕发给导航壳（`ui::shell`）的事件。
//!
//! 屏幕之间不互相持有引用，只发出 [`Nav`]；由壳负责构造下一屏并维护栈。

use zhuye_mobile_core::ws::SessionTarget;

use super::app_state::ToastLevel;

/// 要打开的会话。与 PWA `openSession` 的三种来源一一对应。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatTarget {
    /// 在 `workspace` 下新建会话：首次提交后由 `SessionConfigured` 事件带回 `session_id`。
    New { workspace: String },
    /// 打开某工作区的历史会话。
    History {
        workspace: Option<String>,
        session_id: String,
        title: Option<String>,
    },
    /// 挂载桌面端台前 / 后台会话（`live=1`）。
    /// `readonly` 仅由 `slot == "remote"` 决定（桌面端正在查看另一台远端主机）：只拉快照，不连会话流；
    /// 桌面端关闭 `allow_remote_write` 时仍保留会话流，由 `AppState::can_write` 动态控制写入与只读提示。
    Live {
        workspace: Option<String>,
        session_id: String,
        title: Option<String>,
        readonly: bool,
    },
}

impl ChatTarget {
    pub fn session_id(&self) -> Option<&str> {
        match self {
            Self::New { .. } => None,
            Self::History { session_id, .. } | Self::Live { session_id, .. } => Some(session_id),
        }
    }

    pub fn workspace(&self) -> Option<&str> {
        match self {
            Self::New { workspace } => Some(workspace),
            Self::History { workspace, .. } | Self::Live { workspace, .. } => workspace.as_deref(),
        }
    }

    /// 界面标题的初值；拿到桌面端的会话标题前使用。
    pub fn title(&self) -> Option<&str> {
        match self {
            Self::New { .. } => None,
            Self::History { title, .. } | Self::Live { title, .. } => title.as_deref(),
        }
    }

    /// 桌面端正在查看远端主机时，该实时会话只能看、不能写，也不应挂上会话流。
    pub fn readonly(&self) -> bool {
        matches!(self, Self::Live { readonly: true, .. })
    }

    /// 转成会话流的连接目标。
    pub fn to_session_target(&self) -> SessionTarget {
        let (workspace, session_id, live) = match self {
            Self::New { workspace } => (Some(workspace.clone()), None, false),
            Self::History {
                workspace,
                session_id,
                ..
            } => (workspace.clone(), Some(session_id.clone()), false),
            Self::Live {
                workspace,
                session_id,
                ..
            } => (workspace.clone(), Some(session_id.clone()), true),
        };
        SessionTarget {
            workspace,
            session_id,
            live,
        }
    }
}

/// 可导航到的屏幕。只带构造下一屏所需的数据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// 设备详情（实时会话 / 工作区 / 历史会话）。
    PeerDetail {
        peer_id: String,
    },
    /// 添加设备；`prefill` 为深链或扫码带来的配对链接，`auto_probe` 为真时进入后自动测试连接。
    AddPeer {
        prefill: Option<String>,
        auto_probe: bool,
    },
    Chat {
        peer_id: String,
        chat: ChatTarget,
    },
    /// 工作区文件列表；`path` 为空表示工作区根目录。
    Files {
        peer_id: String,
        workspace: String,
        path: Option<String>,
    },
    File {
        peer_id: String,
        workspace: String,
        path: String,
    },
    Search {
        peer_id: String,
        workspace: String,
    },
    Git {
        peer_id: String,
        workspace: String,
    },
    Terminal {
        peer_id: String,
        workspace: String,
    },
}

/// 屏幕发给导航壳的事件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Nav {
    Push(Route),
    Pop,
    /// 用新屏幕替换栈顶（例如从文件列表进入搜索后，返回时不再回到旧列表）。
    Replace(Route),
    Toast {
        level: ToastLevel,
        message: String,
    },
}

impl Nav {
    pub fn info(message: impl Into<String>) -> Self {
        Self::Toast {
            level: ToastLevel::Info,
            message: message.into(),
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self::Toast {
            level: ToastLevel::Error,
            message: message.into(),
        }
    }
}
