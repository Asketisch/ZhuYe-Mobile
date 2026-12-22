// ZhuYe Mobile 的 Android 工程：把 Rust 侧编译出的 `libzhuye_mobile_app.so` 打进 APK。
//
// Rust 库由 scripts/build-android.sh 用 cargo-ndk 预先编译并放进 app/src/main/jniLibs/<abi>/，
// 这里的 Gradle 只负责打包。Java 胶水直接引用 gpui-mobile 源码里的文件（路径经 GPUI_MOBILE_SRC 传入）。

pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}

rootProject.name = "ZhuYeMobile"
include(":app")
