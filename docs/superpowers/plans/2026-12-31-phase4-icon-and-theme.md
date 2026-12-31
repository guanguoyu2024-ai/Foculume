# 第四阶段：品牌图标资产与琥珀暖光金深色主题

基于选定的 **方案 A（聚焦光环 + 几何字母 F）** 与 **琥珀暖光金深色主题**，完成 Foculume 品牌图标资产构建、多端图标接入以及 GPUI 悬浮窗主题色系统升级，保持核心引擎无 GUI 依赖与三平台零告警构建。

## 视觉规范（方案 A）

- **外框容器**：圆角方底（圆角约 22.5%），深炭渐变表面（`#1E1F25` → `#141418` → `#101014`），四周附极细暖金外圈微光描边（左上与右下呈香槟金高光 `#FDE68A` / `#D4A959`，中段柔和收敛至 `#4A4235`）。
- **聚焦光环**：位于字母后方的细圆形聚焦环，暖琥珀金低透明描边配合柔和中心暖光晕，强化“聚焦检索”意象。
- **几何字母 `F`**：稳重利落的几何无衬线 `F`，中横右端带斜切收口，垂直方向呈现 `#FDE68A` → `#FBBF24` → `#F59E0B` 发光暖金渐变与外发光。
- **聚焦光点**：右下象限沿聚焦光环落位的发光琥珀金圆点（`#FEF3C7` → `#FBBF24` → `#F59E0B`），与 `F` 构成清晰的品牌识别锚点。

## 语义化深色暖金色板

| 语义角色 | 色值 | 用途说明 |
| --- | --- | --- |
| 主底色 `WINDOW_BG` | `#141418` | 悬浮窗深炭主底色 |
| 表面色 `SURFACE_BG` | `#1C1C22` | 搜索框卡片与容器底色 |
| 细腻边界 `BORDER_SUBTLE` | `#2A2A32` | 搜索框、分隔线及卡片细边 |
| 暖金外框微光 `BORDER_GLOW` | `#F59E0B38` | 窗口外框与聚焦容器微光点缀 |
| 品牌主强调 `ACCENT_AMBER` | `#F59E0B` | 选中行左侧聚焦指示条、主品牌色 |
| 亮金高亮 `ACCENT_GOLD` / `ACCENT_PALE_GOLD` | `#FBBF24` / `#FDE68A` | 搜索命中高亮词、输入框光标与成功提示 |
| 主 / 选中文字 `TEXT_PRIMARY` / `TEXT_SELECTED` | `#F4F3F0` / `#FFFBF0` | 条目标题与输入文本（对比度 > 13:1） |
| 次要 / 弱提示文字 `TEXT_SECONDARY` / `TEXT_MUTED` | `#A3A1AE` / `#8A8996` | 路径副标题、占位符与底部快捷键提示（对比度 ≥ 4.5:1） |
| 选中行背景 / 边框 `ROW_SELECTED_BG` / `ROW_SELECTED_BORDER` | `#F59E0B24` / `#F59E0B40` | 柔和暖金微透光选中态 |
| 输入框选区 / 光标 `INPUT_SELECTION_BG` / `INPUT_CARET` | `#F59E0B4D` / `#FBBF24` | 半透明琥珀金选区与暖金光标 |
| 错误提示 `ERROR_TEXT` / `ERROR_BG` / `ERROR_BORDER` | `#FCA5A5` / `#F871711A` / `#F871714D` | 柔和珊瑚红错误反馈，与深炭底高对比协调 |
| 模式徽标（全部 / 仅应用 / 仅文档 / 仅文件 / 计算器 / 剪贴板） | 深炭底 + 克制暖金/蜜金/香槟/暖铜阶梯边框与高亮字 | 顶部模式胶囊与结果分类标签统一深炭暖金层级 |

## 资产与代码结构

1. **静态品牌资产**：
   - `assets/foculume-icon.svg`：方案 A 矢量源图（512×512 viewBox）。
   - `assets/foculume-icon.png`：512×512 透明背景圆角高清 PNG，供 README 展示与图标构建复用。
   - `assets/foculume.ico`：包含 16 / 24 / 32 / 48 / 64 / 128 / 256 px 的标准多尺寸 Windows 图标。
2. **多端图标接入**：
   - `crates/foculume-app/build.rs`：通过仅限 Windows 平台的 `winresource` 构建依赖嵌入 `assets/foculume.ico`，声明 `cargo:rerun-if-changed=../../assets/foculume.ico`，保证 Windows / macOS / Linux 三平台零告警编译。
   - `crates/foculume-app/src/tray.rs`：将原占位像素替换为方案 A 风格 32×32 RGBA 图标（透明圆角深炭底 + 细暖金外圈 + 高对比度几何 `F` + 右下聚焦光点），兼顾 16×16 托盘锐度。
   - `README.md`：头部展示品牌图标，并同步更新包目录职责树以覆盖全部 `git ls-files` 跟踪文件。
3. **主题模块与界面迁移**：
   - `crates/foculume-app/src/theme.rs`：集中定义语义色板、模式/分类徽标样式及对比度校验辅助函数。
   - `crates/foculume-app/src/main.rs` 与 `crates/foculume-app/src/input.rs`：移除散落的硬编码 RGB 颜色，全部迁移至 `theme.rs`。

## 实施顺序与验收标准

1. **TDD 先行**：先编写 `theme` 色板对比度与语义一致性测试、以及 `tray` 图标尺寸/透明度/暖金像素与焦点覆盖测试，运行 `cargo test` 确认红灯失败。
2. **资产与实现**：生成 `assets/foculume-icon.svg`、`assets/foculume-icon.png`、`assets/foculume.ico` 并核验多尺寸视觉质量；实现 `theme.rs`、`tray.rs`、`build.rs`，迁移 `main.rs` 与 `input.rs` 样式，使全部测试转绿。
3. **文档与门禁**：更新 `README.md`，依次执行并核对：
   - `cargo fmt --all -- --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo test --workspace`
   - `cargo build -p foculume-app --release`
   - `AGENTS.md` 与 `CLAUDE.md` SHA256 一致性校验
   - `git diff --check` 与提交后 `git status --short`
4. **远端验证与真机范围**：推送中文分支并创建 PR，确认 GitHub Actions Windows / macOS / Ubuntu 全部 CI 通过；桌面端悬浮窗、托盘图标与 Windows 资源管理器 `.exe` 图标视觉效果标注需真机图形会话复核。
