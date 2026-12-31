# Foculume 工程规则

仅外层 Orca 调度器管理 worktree 和并行任务。worker 禁止自建 worktree、派生子代理、嵌套调度。使用中文分支名，提交信息使用英文前缀 + 中文描述，例如 `feat: 实现跨平台应用与文件索引引擎`。

先读上下文，核心行为按失败测试、实现、重构推进。复杂逻辑使用中文注释解释原因。核心库不得依赖 GUI。规则变更须同时修改 AGENTS.md 和 CLAUDE.md。

## Verification Gate

以下为唯一门禁。声明完成、提交或创建 PR 前逐条运行，核对完整输出和退出码。提交后用 `git status --short` 确认工作区干净。

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cmp AGENTS.md CLAUDE.md
git diff --check
```

PowerShell 中字节一致性检查可替换为 `if ((Get-FileHash AGENTS.md).Hash -ne (Get-FileHash CLAUDE.md).Hash) { exit 1 }`。
