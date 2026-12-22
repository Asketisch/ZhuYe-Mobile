//! 导航栈屏幕枚举及元信息。

use gpui::{AnyView, Entity};

use crate::ui::peers::{AddPeerView, PeersView};
use crate::ui::session::{ChatView, PeerDetailView};
use crate::ui::terminal::TerminalView;
use crate::ui::workspace::{FileView, FilesView, GitView, SearchView};

/// 栈中的一屏。
#[derive(Clone)]
pub(super) enum Screen {
    Peers(Entity<PeersView>),
    AddPeer(Entity<AddPeerView>),
    PeerDetail(Entity<PeerDetailView>),
    Chat(Entity<ChatView>),
    Files(Entity<FilesView>),
    File(Entity<FileView>),
    Search(Entity<SearchView>),
    Git(Entity<GitView>),
    Terminal(Entity<TerminalView>),
}

impl Screen {
    pub(super) fn view(&self) -> AnyView {
        match self {
            Self::Peers(v) => v.clone().into(),
            Self::AddPeer(v) => v.clone().into(),
            Self::PeerDetail(v) => v.clone().into(),
            Self::Chat(v) => v.clone().into(),
            Self::Files(v) => v.clone().into(),
            Self::File(v) => v.clone().into(),
            Self::Search(v) => v.clone().into(),
            Self::Git(v) => v.clone().into(),
            Self::Terminal(v) => v.clone().into(),
        }
    }

    /// 顶栏标题。会话标题等动态信息由各屏在内容区自己展示。
    pub(super) fn title(&self) -> &'static str {
        match self {
            Self::Peers(_) => "设备",
            Self::AddPeer(_) => "添加设备",
            Self::PeerDetail(_) => "设备详情",
            Self::Chat(_) => "会话",
            Self::Files(_) => "文件",
            Self::File(_) => "文件预览",
            Self::Search(_) => "搜索",
            Self::Git(_) => "Git",
            Self::Terminal(_) => "终端",
        }
    }

    /// 这些屏幕自带一体式单层顶栏（含返回按钮），避免外壳再叠一层通用顶栏。
    pub(super) fn uses_own_header(&self) -> bool {
        matches!(self, Self::Chat(_) | Self::Terminal(_) | Self::File(_))
    }
}
