# 第三阶段：输入响应、应用发现与搜索体验
目标是连续输入不闪空、不误开，包应用可发现和启动，支持键盘编辑、分类和托盘退出。

1. 核心索引在评分前分类，每批检查取消。界面以单消费者合并请求，按代次提交结果，共享历史快照。
2. 发现层合并 AppsFolder，模型区分路径与 AUMID，启动层分派并限制目录操作。
3. 输入层分离组合与提交，复用 UTF-16 选区和安全复制。界面解析前缀、快捷键、退出命令和托盘事件。
4. 各项先验证失败测试再实现。验收包括中文与 Emoji 编辑、过期查询取消、同名保留、文档分类、Esc 复位、托盘切换和退出。三平台 CI 通过后报告，桌面交互单独标注。

验证依次运行 cargo fmt --all -- --check、cargo clippy --workspace --all-targets -- -D warnings、cargo test --workspace、cmp AGENTS.md CLAUDE.md（Windows 比较 SHA256）、git diff --check，提交后 git status --short。
