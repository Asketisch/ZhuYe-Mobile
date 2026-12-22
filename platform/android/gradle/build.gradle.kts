// 根构建脚本：与 gpui-mobile 示例相同的 Android Gradle Plugin 版本（示例 CI 验证过的组合）。

buildscript {
    repositories {
        google()
        mavenCentral()
    }
    dependencies {
        classpath("com.android.tools.build:gradle:9.1.0")
    }
}

tasks.register("clean", Delete::class) {
    delete(rootProject.layout.buildDirectory)
}
