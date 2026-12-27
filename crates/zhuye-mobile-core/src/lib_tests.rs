//! `zhuye-mobile-core` 基础版本号测试。

use super::version;

#[test]
fn version_is_semver_like() {
    assert_eq!(version().split('.').count(), 3);
}
