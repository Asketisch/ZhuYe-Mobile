//! 移动端动效原语纯函数单测。

use super::{
    diff_ratio_widths, ease_out_quart, ease_spring_pop, format_elapsed_ms, stagger_delay_ms,
    twinkle_cell_alpha,
};

#[test]
fn mobile_motion_math_bounds() {
    assert!((ease_out_quart(-1.0) - 0.0).abs() < 1e-6);
    assert!((ease_out_quart(1.0) - 1.0).abs() < 1e-6);
    assert!(ease_out_quart(0.5) > 0.8);
    assert!(ease_spring_pop(0.75) > 1.0);
    assert_eq!(stagger_delay_ms(4, 30, 100), 100);
    assert_eq!(format_elapsed_ms(240), "240ms");
    assert_eq!(format_elapsed_ms(2_340), "2.3s");
    for r in 0..3 {
        for c in 0..3 {
            let a = twinkle_cell_alpha(r, c, 0.25);
            assert!((0.22..=1.0).contains(&a));
        }
    }
}

#[test]
fn diff_ratio_widths_clamp_and_guard_invalid_widths() {
    assert_eq!(diff_ratio_widths(0, 0, 32.0), (0.0, 0.0));
    assert_eq!(diff_ratio_widths(10, 5, 0.0), (0.0, 0.0));
    assert_eq!(diff_ratio_widths(10, 5, -4.0), (0.0, 0.0));
    assert_eq!(diff_ratio_widths(10, 5, f32::NAN), (0.0, 0.0));
    assert_eq!(diff_ratio_widths(10, 5, f32::INFINITY), (0.0, 0.0));

    // width = 1.0 时最小可见段宽受 width * 0.5 封顶，总宽不越界。
    let (add_tiny, del_tiny) = diff_ratio_widths(10, 5, 1.0);
    assert!((add_tiny - 0.5).abs() < 1e-5);
    assert!((del_tiny - 0.5).abs() < 1e-5);
    assert!((add_tiny + del_tiny - 1.0).abs() < 1e-5);

    // 极端比例 1000:1 与 1:1000 时，较小一侧保留 2px 且总宽等于 32px。
    let (add_hi, del_lo) = diff_ratio_widths(1000, 1, 32.0);
    assert!((add_hi - 30.0).abs() < 1e-5);
    assert!((del_lo - 2.0).abs() < 1e-5);
    assert!((add_hi + del_lo - 32.0).abs() < 1e-5);

    let (add_lo, del_hi) = diff_ratio_widths(1, 1000, 32.0);
    assert!((add_lo - 2.0).abs() < 1e-5);
    assert!((del_hi - 30.0).abs() < 1e-5);
    assert!((add_lo + del_hi - 32.0).abs() < 1e-5);

    // 单边改动占满总宽。
    assert_eq!(diff_ratio_widths(10, 0, 32.0), (32.0, 0.0));
    assert_eq!(diff_ratio_widths(0, 10, 32.0), (0.0, 32.0));
}
