// app 模块：把预先编译好的 Rust 库打包成使用 NativeActivity 的 APK。
//
// 必要的输入：
//   - app/src/main/jniLibs/<abi>/libzhuye_mobile_app.so   （scripts/build-android.sh 生成）
//   - -PGPUI_MOBILE_SRC=<gpui-mobile 源码目录>              （Java 胶水的来源，脚本用 cargo metadata 解析）
//
// 可选：-Pzhuye.abis=arm64-v8a,x86_64 决定打包哪些 ABI（默认只有 arm64-v8a；x86_64 供模拟器调试）。

plugins {
    id("com.android.application")
}

val gpuiMobileSrc = (project.findProperty("GPUI_MOBILE_SRC") as String?)
    ?: error("需要 -PGPUI_MOBILE_SRC=<gpui-mobile 源码目录>（scripts/build-android.sh 会自动传入）")
val abis = ((project.findProperty("zhuye.abis") as String?) ?: "arm64-v8a")
    .split(',')
    .map { it.trim() }
    .filter { it.isNotEmpty() }

val releaseKeystorePath = System.getenv("ANDROID_KEYSTORE_PATH")?.trim().orEmpty()
val releaseKeystorePassword = System.getenv("ANDROID_KEYSTORE_PASSWORD").orEmpty()
val releaseKeyAlias = System.getenv("ANDROID_KEY_ALIAS")?.trim().orEmpty()
val releaseKeyPassword = System.getenv("ANDROID_KEY_PASSWORD").orEmpty()
val hasAnyReleaseSigningEnv = releaseKeystorePath.isNotEmpty() ||
    releaseKeystorePassword.isNotEmpty() ||
    releaseKeyAlias.isNotEmpty() ||
    releaseKeyPassword.isNotEmpty()
val hasReleaseSigning = releaseKeystorePath.isNotEmpty() &&
    releaseKeystorePassword.isNotEmpty() &&
    releaseKeyAlias.isNotEmpty() &&
    releaseKeyPassword.isNotEmpty()
if (hasAnyReleaseSigningEnv && !hasReleaseSigning) {
    error("Android 正式签名环境变量不完整：须同时提供 ANDROID_KEYSTORE_PATH、ANDROID_KEYSTORE_PASSWORD、ANDROID_KEY_ALIAS、ANDROID_KEY_PASSWORD。")
}
if (hasReleaseSigning && !File(releaseKeystorePath).isFile) {
    error("ANDROID_KEYSTORE_PATH 指向的 keystore 不存在：$releaseKeystorePath")
}

android {
    namespace = "com.asketisch.zhuyemobile"
    compileSdk = 34

    defaultConfig {
        applicationId = "com.asketisch.zhuyemobile"
        minSdk = 26 // Vulkan 1.0 从 API 26 起才是硬性要求
        targetSdk = 34
        versionCode = 2
        versionName = "0.0.2"

        ndk {
            abiFilters += abis
        }

        // 清单里的 ${nativeLibraryName}：NativeActivity 据此加载 Rust 的 cdylib。
        manifestPlaceholders["nativeLibraryName"] = "zhuye_mobile_app"
    }

    signingConfigs {
        if (hasReleaseSigning) {
            create("release") {
                storeFile = File(releaseKeystorePath)
                storePassword = releaseKeystorePassword
                keyAlias = releaseKeyAlias
                keyPassword = releaseKeyPassword
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
            // 已配齐环境变量时走正式签名；否则回退 debug keystore 签名，保证 APK 可直接安装（Android 拒装未签名包）。
            signingConfig = if (hasReleaseSigning) {
                signingConfigs.getByName("release")
            } else {
                logger.warn("未配置 ANDROID_KEYSTORE_* 正式签名，Release APK 回退使用 debug keystore 签名。")
                signingConfigs.getByName("debug")
            }
        }
        debug {
            isDebuggable = true
        }
    }

    // 不用 CMake / ndk-build：Rust 库由 cargo-ndk 在 Gradle 之外编译。
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    sourceSets {
        getByName("main") {
            jniLibs.srcDirs("src/main/jniLibs")
            // gpui-mobile 的 Java 胶水：核心（GpuiActivity / 输入法 / 平台视图）加上本项目启用了的包。
            // 它们位于 gpui-mobile 源码树的 src/ 之下（与上游示例的 crateSrc 指向一致），
            // 不复制到仓库里，升级 gpui-mobile 时自动跟随。
            val crateSrc = File(gpuiMobileSrc, "src")
            java.srcDirs(
                "src/main/java",
                File(crateSrc, "android/java"),
                File(crateSrc, "packages/clipboard/java"),
                File(crateSrc, "packages/deeplink/java"),
            )
        }
    }

    packaging {
        // Rust 库在 release 下已经由 cargo strip 过，Gradle 再 strip 会破坏回溯符号。
        // 同时排除 cargo-ndk 一并产出的未引用 libgpui_mobile.so（静态链接已合入主库）。
        jniLibs {
            keepDebugSymbols += abis.map { "*/$it/libzhuye_mobile_app.so" }
            excludes += listOf("**/libgpui_mobile.so")
        }
    }

    lint {
        abortOnError = false
        checkReleaseBuilds = false
    }
}

dependencies {
    // GpuiActivity 用 SplashScreen 兼容库把启动画面保持到 Rust 侧初始化完成。
    implementation("androidx.core:core:1.12.0")
    implementation("androidx.core:core-splashscreen:1.0.1")
    // 离线 QR 码解码（纯 Java，Apache-2.0，不依赖 Google Play Services）。
    implementation("com.google.zxing:core:3.5.3")
}
