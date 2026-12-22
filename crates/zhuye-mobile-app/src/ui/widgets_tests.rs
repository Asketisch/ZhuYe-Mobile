//! 纯格式化函数的测试。

use super::{civil_date, human_size, permission_mode_label, relative_time, slot_label};

#[test]
fn sizes_use_binary_units() {
    assert_eq!(human_size(0), "0 B");
    assert_eq!(human_size(1023), "1023 B");
    assert_eq!(human_size(1024), "1.0 KB");
    assert_eq!(human_size(1536 * 1024), "1.5 MB");
}

#[test]
fn civil_date_matches_known_days() {
    assert_eq!(civil_date(0), "1970-01-01");
    assert_eq!(civil_date(951_782_400), "2000-02-29");
    assert_eq!(civil_date(1_735_689_600), "2025-01-01");
}

#[test]
fn relative_time_buckets() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    assert_eq!(relative_time(now), "刚刚");
    assert_eq!(relative_time(now - 5 * 60), "5 分钟前");
    assert_eq!(relative_time(now - 3 * 3600), "3 小时前");
    assert_eq!(relative_time(now - 2 * 86_400), "2 天前");
    // 一周以前与未来时间都退回日期；极端值不溢出。
    assert!(relative_time(now - 30 * 86_400).starts_with("20"));
    assert!(relative_time(now + 86_400).starts_with("20"));
    assert!(relative_time(i64::MIN).contains('-'));
}

#[test]
fn labels_follow_pwa_wording() {
    assert_eq!(permission_mode_label("auto"), "自动");
    assert_eq!(permission_mode_label("prompt"), "询问");
    assert_eq!(permission_mode_label("plan"), "计划");
    assert_eq!(permission_mode_label("other"), "未知");
    assert_eq!(slot_label("foreground"), "前台");
    assert_eq!(slot_label("hosted"), "独立");
    assert_eq!(slot_label("custom"), "custom");
}
