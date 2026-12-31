use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{Menu, MenuEvent, MenuItem},
};
pub enum Event {
    Toggle,
    Hotkey,
    Quit,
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
    let mut rgba = Vec::new();
    for y in 0..32 {
        for x in 0..32 {
            let glyph = (7..12).contains(&x) && (6..27).contains(&y)
                || (7..25).contains(&x) && (6..11).contains(&y)
                || (7..21).contains(&x) && (15..19).contains(&y);
            rgba.extend(if glyph {
                [127, 228, 205, 255]
            } else {
                [23, 27, 35, 255]
            });
        }
    }
    Ok(TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("Foculume")
        .with_icon(Icon::from_rgba(rgba, 32, 32)?)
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
