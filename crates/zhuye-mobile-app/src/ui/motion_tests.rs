//! 移动端动效原语纯函数单测。

use super::{
    ease_out_quart, ease_spring_pop, format_elapsed_ms, stagger_delay_ms, twinkle_cell_alpha,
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
