use crate::{Kind, SearchItem};
use std::io;
use std::path::PathBuf;

#[derive(Debug, PartialEq, Eq)]
pub enum OpenAction {
    Default(PathBuf),
    Desktop(PathBuf),
}

pub fn launch_with(
    item: &SearchItem,
    run: impl FnOnce(OpenAction) -> io::Result<()>,
) -> io::Result<()> {
    let path = item.launch_target.clone();
    if item.kind == Kind::App
        && path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("desktop"))
    {
        run(OpenAction::Desktop(path))
    } else {
        run(OpenAction::Default(path))
    }
}

pub trait Launcher {
    fn launch(&self, item: &SearchItem) -> io::Result<()>;
}

pub struct SystemLauncher;
impl Launcher for SystemLauncher {
    fn launch(&self, item: &SearchItem) -> io::Result<()> {
        std::fs::metadata(&item.launch_target)?;
        launch_with(item, |action| match action {
            OpenAction::Default(path) => open::that(path),
            // 让桌面环境解析 Exec 占位符和引号，避免将桌面入口拼成 shell 命令。
            OpenAction::Desktop(path) => {
                run_desktop(std::process::Command::new("gio").arg("launch").arg(path))
            }
        })
    }
}

fn run_desktop(command: &mut std::process::Command) -> io::Result<()> {
    let status = command.status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("gio launch: {status}")))
    }
}

#[test]
fn desktop_adapter_propagates_nonzero_process_status() {
    #[cfg(windows)]
    let mut command = std::process::Command::new("cmd.exe");
    #[cfg(windows)]
    command.args(["/D", "/C", "exit 23"]);
    #[cfg(not(windows))]
    let mut command = std::process::Command::new("sh");
    #[cfg(not(windows))]
    command.args(["-c", "exit 23"]);
    let err = run_desktop(&mut command).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Other);
    assert!(err.to_string().contains("23"));
}
