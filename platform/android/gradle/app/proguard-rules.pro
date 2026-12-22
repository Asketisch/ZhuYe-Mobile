# ProGuard / R8 规则。
#
# 这是纯原生（Rust）应用：没有需要收缩或混淆的 Java 业务代码。

# NativeActivity 在清单里按名字引用，保留。
-keep class android.app.NativeActivity { *; }

# Java 胶水由 Rust 通过 JNI 按类名查找，不能被重命名或移除。
-keep class dev.gpui.mobile.** { *; }
-keep class com.asketisch.zhuyemobile.** { *; }
