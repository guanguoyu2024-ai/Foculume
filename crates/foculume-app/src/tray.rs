use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{Menu, MenuEvent, MenuItem},
};

pub const ICON_SIZE: u32 = 32;

pub enum Event {
    Toggle,
    Hotkey,
    Quit,
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn sd_rounded_box(px: f32, py: f32, cx: f32, cy: f32, half: f32, radius: f32) -> f32 {
    let qx = (px - cx).abs() - half + radius;
    let qy = (py - cy).abs() - half + radius;
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius
}

fn sd_box(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    let hx = (x1 - x0) * 0.5;
    let hy = (y1 - y0) * 0.5;
    let dx = (px - cx).abs() - hx;
    let dy = (py - cy).abs() - hy;
    dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0)
}

fn sd_chamfered_bar(px: f32, py: f32) -> f32 {
    // 方案 A 几何字母 F 中横右端斜切，通过半平面与矩形交集获得精确有向距离。
    let base = sd_box(px, py, 12.6, 14.3, 21.0, 17.8);
    // 右侧斜边过点 (20.9, 14.3) 与 (19.1, 17.8)，法线指向右下方。
    let nx = 3.5_f32;
    let ny = 1.8_f32;
    let len = nx.hypot(ny);
    let slant = ((px - 20.9) * nx + (py - 14.3) * ny) / len;
    base.max(slant)
}

/// 生成方案 A 风格的 32×32 托盘 RGBA 图标：深炭圆角底 + 细暖金外圈 + 聚焦光环 + 几何 F + 右下聚焦光点。
/// 对 16×16 托盘缩放做了字重与光点光学微调，确保小尺寸依然清晰锐利。
pub(crate) fn render_tray_icon_rgba() -> Vec<u8> {
    let size = ICON_SIZE as usize;
    let mut rgba = Vec::with_capacity(size * size * 4);
    const SAMPLES: usize = 4;
    let inv_samples = 1.0 / (SAMPLES * SAMPLES) as f32;

    for py in 0..size {
        for px in 0..size {
            let (mut pr, mut pg, mut pb, mut pa) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let x = px as f32 + (sx as f32 + 0.5) / SAMPLES as f32;
                    let y = py as f32 + (sy as f32 + 0.5) / SAMPLES as f32;

                    let d_box = sd_rounded_box(x, y, 16.0, 16.0, 15.0, 7.2);
                    let cov_box = 1.0 - smoothstep(-0.35, 0.35, d_box);
                    if cov_box <= 0.0 {
                        continue;
                    }

                    // 深炭圆角底色（左上微亮、右下沉稳）+ 中心微弱暖金光晕
                    let t_bg = ((x + y) / 64.0).clamp(0.0, 1.0);
                    let mut r = mix(30.0 / 255.0, 15.0 / 255.0, t_bg);
                    let mut g = mix(31.0 / 255.0, 15.0 / 255.0, t_bg);
                    let mut b = mix(39.0 / 255.0, 19.0 / 255.0, t_bg);

                    let dist_center = (x - 16.0).hypot(y - 16.0);
                    let ambient = (1.0 - dist_center / 13.5).clamp(0.0, 1.0).powi(2) * 0.20;
                    r += (0xf5 as f32 / 255.0) * ambient;
                    g += (0x9e as f32 / 255.0) * ambient;
                    b += (0x0b as f32 / 255.0) * ambient;

                    // 细暖金外圈微光描边
                    let d_rim = (d_box + 0.55).abs() - 0.55;
                    let cov_rim = 1.0 - smoothstep(-0.35, 0.35, d_rim);
                    if cov_rim > 0.0 {
                        let diag = ((x + y - 4.0) / 56.0).clamp(0.0, 1.0);
                        let corner_boost = (1.0 - (diag * 2.0 - 1.0).abs()).powi(2);
                        let rim_alpha = cov_rim * mix(0.75, 0.28, corner_boost);
                        r = mix(r, 0xf6 as f32 / 255.0, rim_alpha);
                        g = mix(g, 0xca as f32 / 255.0, rim_alpha);
                        b = mix(b, 0x6b as f32 / 255.0, rim_alpha);
                    }

                    // 轻柔聚焦光环，保持低透明度避免 16×16 缩小后发糊
                    let d_ring = ((x - 16.0).hypot(y - 16.2) - 8.6).abs() - 0.38;
                    let cov_ring = 1.0 - smoothstep(-0.35, 0.35, d_ring);
                    if cov_ring > 0.0 {
                        let a = cov_ring * 0.36;
                        r = mix(r, 0xf5 as f32 / 255.0, a);
                        g = mix(g, 0x9e as f32 / 255.0, a);
                        b = mix(b, 0x0b as f32 / 255.0, a);
                    }

                    // 几何字母 F 与右下聚焦光点
                    let d_stem = sd_box(x, y, 9.4, 7.2, 13.4, 24.8);
                    let d_top = sd_box(x, y, 9.4, 7.2, 22.4, 11.0);
                    let d_mid = sd_chamfered_bar(x, y);
                    let d_letter = d_stem.min(d_top).min(d_mid);
                    let d_dot = (x - 22.2).hypot(y - 22.2) - 2.45;

                    // 字母与光点外缘极轻微暖金光晕，增强高对比识别度
                    let halo = (1.0 - (d_letter.min(d_dot).max(0.0) / 2.6))
                        .clamp(0.0, 1.0)
                        .powi(2)
                        * 0.30;
                    r += (0xf5 as f32 / 255.0) * halo;
                    g += (0x9e as f32 / 255.0) * halo;
                    b += (0x0b as f32 / 255.0) * halo;

                    let cov_f = 1.0 - smoothstep(-0.35, 0.35, d_letter);
                    if cov_f > 0.0 {
                        let t_f = ((y - 7.2) / 17.6).clamp(0.0, 1.0);
                        let fr = mix(0xfe as f32 / 255.0, 0xf5 as f32 / 255.0, t_f);
                        let fg = mix(0xf0 as f32 / 255.0, 0x9e as f32 / 255.0, t_f);
                        let fb = mix(0x9a as f32 / 255.0, 0x0b as f32 / 255.0, t_f);
                        r = mix(r, fr, cov_f);
                        g = mix(g, fg, cov_f);
                        b = mix(b, fb, cov_f);
                    }

                    let cov_dot = 1.0 - smoothstep(-0.35, 0.35, d_dot);
                    if cov_dot > 0.0 {
                        let t_d = ((x - 21.5).hypot(y - 21.4) / 3.2).clamp(0.0, 1.0);
                        let dr = mix(0xff as f32 / 255.0, 0xf5 as f32 / 255.0, t_d);
                        let dg = mix(0xf4 as f32 / 255.0, 0x9e as f32 / 255.0, t_d);
                        let db = mix(0xbd as f32 / 255.0, 0x0b as f32 / 255.0, t_d);
                        r = mix(r, dr, cov_dot);
                        g = mix(g, dg, cov_dot);
                        b = mix(b, db, cov_dot);
                    }

                    pr += r.clamp(0.0, 1.0) * cov_box;
                    pg += g.clamp(0.0, 1.0) * cov_box;
                    pb += b.clamp(0.0, 1.0) * cov_box;
                    pa += cov_box;
                }
            }

            let alpha = (pa * inv_samples).clamp(0.0, 1.0);
            if alpha <= 0.001 {
                rgba.extend([0, 0, 0, 0]);
            } else {
                let inv_a = inv_samples / alpha;
                rgba.extend([
                    ((pr * inv_a).clamp(0.0, 1.0) * 255.0).round() as u8,
                    ((pg * inv_a).clamp(0.0, 1.0) * 255.0).round() as u8,
                    ((pb * inv_a).clamp(0.0, 1.0) * 255.0).round() as u8,
                    (alpha * 255.0).round() as u8,
                ]);
            }
        }
    }
    rgba
}

fn build(tx: async_channel::Sender<Event>) -> Result<TrayIcon, Box<dyn std::error::Error>> {
    let menu = Menu::new();
    let toggle = MenuItem::new("显示/隐藏 Foculume", true, None);
    let quit = MenuItem::new("退出", true, None);
    menu.append_items(&[&toggle, &quit])?;
    let toggle = toggle.id().clone();
    let quit = quit.id().clone();
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        if event.id == toggle {
            let _ = tx.try_send(Event::Toggle);
        } else if event.id == quit {
            let _ = tx.try_send(Event::Quit);
        }
    }));
    let rgba = render_tray_icon_rgba();
    Ok(TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("Foculume")
        .with_icon(Icon::from_rgba(rgba, ICON_SIZE, ICON_SIZE)?)
        .build()?)
}

#[cfg(not(target_os = "linux"))]
pub fn start(tx: async_channel::Sender<Event>) -> Option<TrayIcon> {
    build(tx).inspect_err(|e| eprintln!("托盘不可用：{e}")).ok()
}

#[cfg(target_os = "linux")]
pub struct Guard(
    std::sync::mpsc::Sender<()>,
    Option<std::thread::JoinHandle<()>>,
);
#[cfg(target_os = "linux")]
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.send(());
        if let Some(thread) = self.1.take() {
            let _ = thread.join();
        }
    }
}
#[cfg(target_os = "linux")]
pub fn start(tx: async_channel::Sender<Event>) -> Guard {
    // GPUI 的 Linux 后端不驱动 GTK，托盘须在同一线程创建、处理事件和销毁。
    let (stop, rx) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        if let Err(e) = gtk::init() {
            eprintln!("GTK 不可用：{e}");
            return;
        }
        let _tray = match build(tx) {
            Ok(icon) => icon,
            Err(e) => {
                eprintln!("托盘不可用：{e}");
                return;
            }
        };
        gtk::glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
            if rx.try_recv().is_ok() {
                gtk::main_quit();
                gtk::glib::ControlFlow::Break
            } else {
                gtk::glib::ControlFlow::Continue
            }
        });
        gtk::main();
    });
    Guard(stop, Some(thread))
}

#[cfg(test)]
mod tests {
    use super::{ICON_SIZE, Icon, render_tray_icon_rgba};

    fn pixel(rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
        let i = ((y * ICON_SIZE + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    }

    fn is_warm_gold(px: [u8; 4]) -> bool {
        let [r, g, b, a] = px;
        a == 255 && r >= 220 && g >= 145 && r > g && g > b
    }

    #[test]
    fn tray_icon_has_expected_dimensions_and_valid_rgba_buffer() {
        let rgba = render_tray_icon_rgba();
        assert_eq!(rgba.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
        assert!(Icon::from_rgba(rgba, ICON_SIZE, ICON_SIZE).is_ok());
    }

    #[test]
    fn tray_icon_uses_rounded_dark_charcoal_base_with_warm_gold_f_and_focus_dot() {
        let rgba = render_tray_icon_rgba();

        // 圆角透明底：四角完全透明
        for (x, y) in [(0, 0), (31, 0), (0, 31), (31, 31)] {
            assert_eq!(
                pixel(&rgba, x, y)[3],
                0,
                "圆角托盘图标角点 ({x}, {y}) 应为透明"
            );
        }

        // 深炭圆角内部背景像素
        let bg = pixel(&rgba, 25, 6);
        assert_eq!(bg[3], 255);
        assert!(
            bg[0] < 55 && bg[1] < 55 && bg[2] < 60,
            "背景应为深炭色，实际 {bg:?}"
        );

        // 几何字母 F 主竖笔、顶横、中横均为高对比度琥珀暖金
        for (x, y) in [(11, 12), (11, 21), (17, 9), (16, 16)] {
            let p = pixel(&rgba, x, y);
            assert!(
                is_warm_gold(p),
                "字母 F 像素 ({x}, {y}) 应为琥珀暖金，实际 {p:?}"
            );
        }

        // 右下聚焦光点清晰且与字母主干之间保持深炭间隔
        let dot = pixel(&rgba, 22, 22);
        assert!(is_warm_gold(dot), "右下聚焦光点应为琥珀暖金，实际 {dot:?}");

        let gap = pixel(&rgba, 17, 22);
        assert!(
            gap[0] < 90 && gap[1] < 80,
            "字母主干与右下聚焦光点间应保留深炭间隙，实际 {gap:?}"
        );
    }
}
