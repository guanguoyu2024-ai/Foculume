use crate::{Kind, LaunchTarget, SearchItem};
use std::io;
use std::path::PathBuf;

#[derive(Debug, PartialEq, Eq)]
pub enum OpenAction {
    Default(PathBuf),
    Package(String),
    Desktop(PathBuf),
}

pub fn launch_with(
    item: &SearchItem,
    run: impl FnOnce(OpenAction) -> io::Result<()>,
) -> io::Result<()> {
    let path = match item.launch_target.clone() {
        LaunchTarget::Path(p) => p,
        LaunchTarget::Package(id) => return run(OpenAction::Package(id)),
    };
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

pub fn reveal_command(
    platform: crate::Platform,
    path: &std::path::Path,
) -> io::Result<std::process::Command> {
    use crate::Platform;
    use std::process::Command;
    let mut cmd = match platform {
        Platform::Windows => Command::new("explorer.exe"),
        Platform::Mac => Command::new("open"),
        Platform::Linux => Command::new("xdg-open"),
    };
    match platform {
        Platform::Windows => {
            let clean = path.to_string_lossy().replace('/', "\\");
            if clean.contains('"') {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "路径包含引号"));
            }
            let arg = format!(r#"/select,"{clean}""#);
            // Explorer 要求开关紧贴带引号的路径，普通 arg 会再次转义引号。
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.raw_arg(arg)
            }
            #[cfg(not(windows))]
            cmd.arg(arg)
        }
        Platform::Mac => cmd.arg("-R").arg(path),
        Platform::Linux => cmd.arg(
            path.parent()
                .ok_or_else(|| io::Error::other("没有父目录"))?,
        ),
    };
    Ok(cmd)
}
pub trait Launcher {
    fn reveal(&self, item: &SearchItem) -> io::Result<()> {
        let LaunchTarget::Path(path) = &item.launch_target else {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "商店或打包应用安装目录受系统保护，无法直接定位",
            ));
        };
        std::fs::metadata(path)?;
        let platform = if cfg!(windows) {
            crate::Platform::Windows
        } else if cfg!(target_os = "macos") {
            crate::Platform::Mac
        } else {
            crate::Platform::Linux
        };
        let mut cmd = reveal_command(platform, path)?;
        // Explorer 可能把请求转交已有进程，退出码不表示定位结果。
        if cfg!(windows) {
            cmd.spawn()?;
            Ok(())
        } else {
            run_desktop(&mut cmd)
        }
    }
    fn launch(&self, item: &SearchItem) -> io::Result<()>;
}

pub(crate) fn is_valid_aumid(id: &str) -> bool {
    id.split_once('!')
        .is_some_and(|(family, app)| !family.is_empty() && !app.is_empty() && !app.contains('!'))
        && !id.contains(['/', '\\', ':', ',', '"'])
        && !id.contains("..")
        && !id.chars().any(|ch| ch.is_whitespace() || ch.is_control())
}

pub struct SystemLauncher;
impl Launcher for SystemLauncher {
    fn launch(&self, item: &SearchItem) -> io::Result<()> {
        if let LaunchTarget::Path(path) = &item.launch_target {
            std::fs::metadata(path)?;
        }
        launch_with(item, |action| match action {
            OpenAction::Package(id) => {
                if !is_valid_aumid(&id) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "无效的应用标识",
                    ));
                }
                #[cfg(windows)]
                {
                    std::process::Command::new("explorer.exe")
                        .arg(format!(r"shell:AppsFolder\{id}"))
                        .spawn()?;
                    Ok(())
                }
                #[cfg(not(windows))]
                {
                    Err(io::Error::new(io::ErrorKind::Unsupported, id))
                }
            }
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
        Err(io::Error::other(format!(
            "{:?}: {status}",
            command.get_program()
        )))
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
