use foculume_core::Mode;
use gpui::{Rgba, rgb, rgba};

/// 琥珀暖光金深色主题语义色板，统一管理悬浮窗底色、边界、聚焦态、徽标与反馈色。
pub const WINDOW_BG: u32 = 0x141418;
pub const SURFACE_BG: u32 = 0x1c1c22;
pub const BORDER_SUBTLE: u32 = 0x2a2a32;
pub const BORDER_GLOW: u32 = 0xf59e0b38;
pub const DIVIDER: u32 = 0x25252d;
pub const TRANSPARENT: u32 = 0x00000000;

pub const ACCENT_AMBER: u32 = 0xf59e0b;
pub const ACCENT_GOLD: u32 = 0xfbbf24;
pub const ACCENT_PALE_GOLD: u32 = 0xfde68a;

pub const TEXT_PRIMARY: u32 = 0xf4f3f0;
pub const TEXT_SELECTED: u32 = 0xfffbf0;
pub const TEXT_SECONDARY: u32 = 0xa3a1ae;
pub const TEXT_MUTED: u32 = 0x8a8996;

pub const ROW_SELECTED_BG: u32 = 0xf59e0b24;
pub const ROW_SELECTED_BORDER: u32 = 0xf59e0b40;
pub const ROW_INDICATOR: u32 = ACCENT_AMBER;
pub const MATCH_HIGHLIGHT: u32 = ACCENT_GOLD;
pub const INPUT_SELECTION_BG: u32 = 0xf59e0b4d;
pub const INPUT_CARET: u32 = ACCENT_GOLD;

pub const STATUS_TEXT: u32 = 0x9b99a6;
pub const NOTICE_TEXT: u32 = ACCENT_PALE_GOLD;
pub const ERROR_TEXT: u32 = 0xfca5a5;
pub const ERROR_BG: u32 = 0xf871711a;
pub const ERROR_BORDER: u32 = 0xf871714d;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeKind {
    All,
    Apps,
    Documents,
    Files,
    Calculator,
    Clipboard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadgeStyle {
    pub bg: u32,
    pub border: u32,
    pub text: u32,
}

pub fn color(hex: u32) -> Rgba {
    rgb(hex)
}

pub fn color_alpha(hex: u32) -> Rgba {
    rgba(hex)
}

pub fn badge_kind_for_mode(mode: Mode) -> BadgeKind {
    match mode {
        Mode::All => BadgeKind::All,
        Mode::Apps => BadgeKind::Apps,
        Mode::Documents => BadgeKind::Documents,
        Mode::Files => BadgeKind::Files,
    }
}

pub fn badge_kind_for_label(label: &str) -> BadgeKind {
    match label {
        "应用" => BadgeKind::Apps,
        "文档" => BadgeKind::Documents,
        "文件" => BadgeKind::Files,
        "计算" => BadgeKind::Calculator,
        "剪贴板" => BadgeKind::Clipboard,
        _ => BadgeKind::All,
    }
}

pub fn badge_style(kind: BadgeKind) -> BadgeStyle {
    // 全部徽标采用克制深炭暖金阶梯，保证文字对比度 >= 7:1 且避免刺眼冷色冲突。
    match kind {
        BadgeKind::All => BadgeStyle {
            bg: 0x22222a,
            border: 0x353542ff,
            text: 0xd8d6e0,
        },
        BadgeKind::Apps => BadgeStyle {
            bg: 0x2a2215,
            border: 0xf59e0b66,
            text: ACCENT_GOLD,
        },
        BadgeKind::Documents => BadgeStyle {
            bg: 0x262119,
            border: 0xd9770659,
            text: 0xf3c37a,
        },
        BadgeKind::Files => BadgeStyle {
            bg: 0x222229,
            border: 0x9ca3af47,
            text: 0xd6cfc2,
        },
        BadgeKind::Calculator => BadgeStyle {
            bg: 0x2d2514,
            border: 0xfbbf2473,
            text: ACCENT_PALE_GOLD,
        },
        BadgeKind::Clipboard => BadgeStyle {
            bg: 0x29201b,
            border: 0xea8c5559,
            text: 0xf5b895,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel_linear(byte: u8) -> f64 {
        let s = f64::from(byte) / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }

    fn luminance(rgb_hex: u32) -> f64 {
        let [_, r, g, b] = rgb_hex.to_be_bytes();
        0.2126 * channel_linear(r) + 0.7152 * channel_linear(g) + 0.0722 * channel_linear(b)
    }

    fn contrast_ratio(fg_rgb: u32, bg_rgb: u32) -> f64 {
        let l1 = luminance(fg_rgb);
        let l2 = luminance(bg_rgb);
        let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }

    fn blend_over(fg_rgba: u32, bg_rgb: u32) -> u32 {
        let [fr, fg, fb, fa] = fg_rgba.to_be_bytes();
        let [_, br, bg, bb] = bg_rgb.to_be_bytes();
        let a = f64::from(fa) / 255.0;
        let mix =
            |f: u8, b: u8| -> u8 { (f64::from(f) * a + f64::from(b) * (1.0 - a)).round() as u8 };
        u32::from_be_bytes([0, mix(fr, br), mix(fg, bg), mix(fb, bb)])
    }

    #[test]
    fn brand_and_surface_tokens_follow_warm_amber_gold_spec() {
        assert_eq!(WINDOW_BG, 0x141418);
        assert_eq!(SURFACE_BG, 0x1c1c22);
        assert_eq!(BORDER_SUBTLE, 0x2a2a32);
        assert_eq!(ACCENT_AMBER, 0xf59e0b);
        assert_eq!(ACCENT_GOLD, 0xfbbf24);
        assert_eq!(ACCENT_PALE_GOLD, 0xfde68a);

        for translucent in [
            BORDER_GLOW,
            ROW_SELECTED_BG,
            ROW_SELECTED_BORDER,
            INPUT_SELECTION_BG,
            ERROR_BG,
            ERROR_BORDER,
        ] {
            let alpha = translucent & 0xff;
            assert!(
                alpha > 0 && alpha < 255,
                "透明色令牌 0x{translucent:08x} 的 alpha 应在 (0, 255) 内"
            );
        }
    }

    #[test]
    fn text_and_highlights_meet_wcag_contrast_ratios() {
        let selected_surface = blend_over(ROW_SELECTED_BG, WINDOW_BG);
        let error_surface = blend_over(ERROR_BG, WINDOW_BG);

        assert!(contrast_ratio(TEXT_PRIMARY, WINDOW_BG) >= 10.0);
        assert!(contrast_ratio(TEXT_PRIMARY, SURFACE_BG) >= 10.0);
        assert!(contrast_ratio(TEXT_SELECTED, selected_surface) >= 10.0);
        assert!(contrast_ratio(TEXT_SECONDARY, WINDOW_BG) >= 4.5);
        assert!(contrast_ratio(TEXT_SECONDARY, SURFACE_BG) >= 4.5);
        assert!(contrast_ratio(TEXT_MUTED, WINDOW_BG) >= 4.5);
        assert!(contrast_ratio(TEXT_MUTED, SURFACE_BG) >= 4.5);
        assert!(contrast_ratio(STATUS_TEXT, WINDOW_BG) >= 4.5);

        assert!(contrast_ratio(MATCH_HIGHLIGHT, WINDOW_BG) >= 7.0);
        assert!(contrast_ratio(MATCH_HIGHLIGHT, selected_surface) >= 7.0);
        assert!(contrast_ratio(INPUT_CARET, SURFACE_BG) >= 7.0);
        assert!(contrast_ratio(NOTICE_TEXT, WINDOW_BG) >= 7.0);
        assert!(contrast_ratio(ERROR_TEXT, WINDOW_BG) >= 4.5);
        assert!(contrast_ratio(ERROR_TEXT, error_surface) >= 4.5);
    }

    #[test]
    fn badges_maintain_dark_charcoal_warm_gold_hierarchy_and_mapping() {
        assert_eq!(badge_kind_for_mode(Mode::All), BadgeKind::All);
        assert_eq!(badge_kind_for_mode(Mode::Apps), BadgeKind::Apps);
        assert_eq!(badge_kind_for_mode(Mode::Documents), BadgeKind::Documents);
        assert_eq!(badge_kind_for_mode(Mode::Files), BadgeKind::Files);
        assert_eq!(badge_kind_for_label("应用"), BadgeKind::Apps);
        assert_eq!(badge_kind_for_label("文档"), BadgeKind::Documents);
        assert_eq!(badge_kind_for_label("文件"), BadgeKind::Files);
        assert_eq!(badge_kind_for_label("计算"), BadgeKind::Calculator);
        assert_eq!(badge_kind_for_label("剪贴板"), BadgeKind::Clipboard);

        let all_kinds = [
            BadgeKind::All,
            BadgeKind::Apps,
            BadgeKind::Documents,
            BadgeKind::Files,
            BadgeKind::Calculator,
            BadgeKind::Clipboard,
        ];
        for kind in all_kinds {
            let style = badge_style(kind);
            let [_, r, g, b] = style.bg.to_be_bytes();
            assert!(
                r <= 0x38 && g <= 0x38 && b <= 0x38,
                "{kind:?} 徽标底色应保持克制深炭层级，实际 0x{:06x}",
                style.bg
            );
            assert!(
                contrast_ratio(style.text, style.bg) >= 7.0,
                "{kind:?} 徽标文字对比度不足"
            );
        }
        assert_ne!(badge_style(BadgeKind::All), badge_style(BadgeKind::Apps));
        assert_ne!(
            badge_style(BadgeKind::Calculator),
            badge_style(BadgeKind::Clipboard)
        );
    }
}
