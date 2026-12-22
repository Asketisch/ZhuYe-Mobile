# 第三方来源说明（iOS 宿主）

- `gpui_ios.h` 逐字复制自 [itsbalamurali/gpui-mobile](https://github.com/itsbalamurali/gpui-mobile)
  的 `example/ios/gpui_ios.h`（钉住的提交 `e6d13324f26fda51a78ff8ecdad6794e65c33878`），用于声明其 C 接口。
  gpui-mobile 以 `GPL-3.0-or-later OR AGPL-3.0-or-later OR Apache-2.0` 三重许可发布，本仓库按 Apache-2.0 使用。
- `App.swift` 的嵌入模式结构参考同一示例的 `example/ios/App.swift` 改写：入口换成
  `zhuye_ios_register_app` / `zhuye_ios_run`，并增加了帧唤醒暂停与深链转发。
