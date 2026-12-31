fn main() {
    println!("cargo:rerun-if-changed=../../assets/foculume.ico");

    // 仅在 Windows 目标平台将多尺寸品牌图标嵌入可执行文件资源。
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/foculume.ico");
        if let Err(err) = res.compile() {
            panic!("嵌入 Windows 应用图标失败：{err}");
        }
    }
}
