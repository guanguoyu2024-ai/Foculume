<p align="center">
  <img src="assets/foculume-icon.png" alt="Foculume 应用图标" width="96" height="96" />
</p>

# Foculume

极速、极简的跨平台本地文件与应用聚焦搜索工具（纯 Rust 原生 GUI，琥珀暖光金深色主题）。

Ctrl（macOS 用 Cmd）+ A 全选、C 复制、1/2/3/4 切换全部、仅应用、仅文档、仅文件。Tab 或点击徽标向前切换，Shift+Tab 反向切换。单次查询可用 `app `、`doc `、`file ` 前缀。Esc 先退出分类，再隐藏窗口。输入 `:quit` 回车或使用托盘菜单退出。Linux 托盘依赖 GTK3、Ayatana AppIndicator 和桌面的指示器支持。Windows 通过独立 STA 线程上的原生 COM 接口枚举 AppsFolder，包应用不支持定位目录。

## 下载与发布

### macOS Homebrew 一键安装（推荐）

```bash
brew install --cask --no-quarantine guanguoyu2024-ai/tap/foculume
```

后续升级可执行：

```bash
brew upgrade --cask foculume
```

### GitHub Releases 手动下载

也可直接前往 [GitHub Releases](https://github.com/guanguoyu2024-ai/Foculume/releases) 下载三平台预构建产物（推送 `v*` 标签后由工作流自动构建并附带 `SHA256SUMS.txt` 校验文件）：

- **Windows (x64)**：`foculume-<ver>-windows-x64.exe`（免安装单文件）或 `foculume-<ver>-windows-x64.zip`（含可执行文件、说明与开源协议）。
- **macOS (Apple Silicon / arm64)**：`foculume-<ver>-macos-arm64.dmg`，打开后将 `Foculume.app` 拖入 `Applications` 即可。
- **Linux (x64)**：`foculume-<ver>-linux-x64.tar.gz`，解压后运行 `foculume-app`（托盘功能需系统提供 GTK3 与 Ayatana AppIndicator 支持）。

macOS 安装包已采用 Ad-hoc 签名但尚未进行 Apple 公证；若通过 `.dmg` 手动安装后首次打开提示无法验证开发者，请在「系统设置 → 隐私与安全性」点击「仍要打开」，或在终端执行 `xattr -dr com.apple.quarantine /Applications/Foculume.app`。

## 包目录与职责

```text
Foculume/                                         # 跨平台本地搜索工具
├── .github/                                      # GitHub 项目配置
│   └── workflows/                                # 自动化工作流
│       ├── ci.yml                                # 三平台格式、静态检查、测试与仓库一致性验证
│       └── release.yml                           # 标签触发的三平台自动构建、打包与 Release 发布
├── .gitignore                                    # 排除构建产物和本地配置
├── AGENTS.md                                     # 工程约定与提交前门禁
├── CLAUDE.md                                     # 与 AGENTS.md 保持字节一致的工程规则
├── Cargo.lock                                    # 锁定工作区依赖版本
├── Cargo.toml                                    # 定义工作区、开发配置和依赖补丁
├── LICENSE-APACHE                                # Apache License 2.0 全文
├── LICENSE-MIT                                   # MIT 许可证全文
├── README.md                                     # 项目介绍、品牌图标与包目录职责图
├── assets/                                       # 品牌图标静态资产
│   ├── foculume-icon.png                         # 512×512 透明圆角高清品牌图标
│   ├── foculume-icon.svg                         # 方案 A（聚焦光环 + 几何字母 F）矢量源图
│   └── foculume.ico                              # 包含 16–256px 的多尺寸 Windows 应用图标
├── compat/                                       # 第三方依赖兼容层
│   └── xattr/                                    # Unix 扩展属性兼容包
│       ├── Cargo.toml                            # 声明旧版接口与新版依赖
│       └── src/                                  # 兼容接口源码
│           └── lib.rs                            # 向 zed-async-tar 转发扩展属性写入接口
├── crates/                                       # Rust 工作区成员
│   ├── foculume-app/                             # 原生桌面应用
│   │   ├── Cargo.toml                            # 声明 GPUI、热键、剪贴板、托盘、Windows 图标嵌入与 Linux GTK 依赖
│   │   ├── build.rs                              # Windows 构建期将多尺寸图标嵌入可执行文件资源
│   │   └── src/                                  # 桌面交互模块
│   │       ├── clipboard.rs                      # 启动首采、核验 Windows 排除标记并回传写入历史
│   │       ├── input/                            # 单行输入框
│   │       │   ├── mod.rs                        # GPUI 焦点、快捷键、剪贴板、帧调度和固定基线绘制
│   │       │   ├── state.rs                      # 单行编辑、双向选区与预编辑事务
│   │       │   ├── undo.rs                       # 限长历史、合并连续编辑和重做
│   │       │   └── word.rs                       # 词边界与 UTF-8、UTF-16 偏移转换
│   │       ├── main.rs                           # 管理分阶段索引刷新、窗口、分类、可取消查询与热键、结果选择与刷新、暖金主题界面，后台记录启动事件
│   │       ├── opening.rs                        # 隔离异步请求并测试过期回调
│   │       ├── theme.rs                          # 统一管理琥珀暖光金深色语义色板与徽标样式
│   │       └── tray.rs                           # 生成方案 A 风格 32×32 托盘图标与菜单，转发显示与退出事件
│   └── foculume-core/                            # 无 GUI 依赖的核心引擎
│       ├── Cargo.toml                            # 声明索引、启动、存储与 Windows Shell 依赖
│       ├── src/                                  # 核心功能模块
│       │   ├── cache.rs                          # 校验、读取和原子替换本地索引快照
│       │   ├── calculator.rs                     # 解析数学表达式并格式化结果
│       │   ├── discovery.rs                      # 枚举桌面与 Windows 包应用，按根目录配额扫描文件
│       │   ├── history.rs                        # 管理内存剪贴板历史、摘要与检索
│       │   ├── index.rs                          # 分阶段发布与原子替换分类快照、相对路径匹配、定容 Top-K 与高亮
│       │   ├── launch.rs                         # 启动实体和虚拟条目或在文件管理器中定位
│       │   ├── lib.rs                            # 定义搜索条目与公开核心接口
│       │   └── usage.rs                          # 跨进程合并使用增量、原子保存并计算衰减分数
│       └── tests/                                # 核心库集成测试
│           ├── search.rs                         # 验证发现、检索、快照更新与启动行为
│           └── tools.rs                          # 验证计算器、历史、并发写入与恢复、排序、高亮与定位参数
└── docs/                                         # 工程文档
    └── superpowers/                              # 项目设计与实施记录
        └── plans/                                # 分阶段实施计划
            ├── 2026-12-31-phase1-mvp.md          # 第一阶段最小可用版本计划
            ├── 2026-12-31-phase2-experience-and-tools.md # 第二阶段体验升级、工具与验收计划
            ├── 2026-12-31-phase3-bugfix-and-ux.md # 第三阶段卡顿、漏索与交互升级计划
            ├── 2026-12-31-phase4-icon-and-theme.md # 第四阶段品牌图标资产与琥珀暖光金主题计划
            ├── 2026-12-31-phase5-desktop-ux-fixes.md # 第五阶段桌面搜索、定位与输入体验修复计划
            ├── 2026-12-31-phase6-navigation-and-shortcuts.md # 第六阶段列表导航与模式快捷键计划
            ├── 2026-12-31-phase7-text-input-architecture.md # 第七阶段输入框架构计划
            └── 2027-01-01-phase8-part1-startup-acceleration.md # 第八阶段冷启动与索引刷新计划
```

## 剪贴板与隐私

应用启动后即使窗口隐藏，也会约每 500 毫秒读取一次系统剪贴板，首次采样可能包含启动前复制的文本。输入 `cb` 查看历史，追加空格和关键词可搜索本次运行的历史，按回车写回完整文本。后台刷新按原文保留选择，选项被淘汰后需用方向键重新选择。

- 仅在内存中保留最近 100 条非空白文本，超过 64 KiB 的单条不收录。退出应用清空历史，隐藏窗口或清空系统剪贴板不会清除已收录的条目。
- Windows 跳过带 `ExcludeClipboardContentFromMonitorProcessing` 标记的快照，检查或读取失败时也跳过。此规则不会追溯删除此前未标记的同文条目。其他平台未检查此标记。未标记的密码和令牌仍可能被记录，处理敏感信息前请退出应用。
- Linux 剪贴板依赖 X11 或可用的 XWayland 桥接。纯 Wayland 无 X11 时无法采样历史或复制历史和计算结果，搜索与计算仍可用。

应用在系统缓存目录（不可用时使用本地数据目录）的 `Foculume/index-v1.bin` 保存根目录、标题、标识和启动目标，不保存文件内容。启动时先显示上次索引，后台扫描完成前可能出现已删除的条目。退出后可删除该文件，下次启动会重新扫描。

成功打开的条目路径、使用次数和时间另存于本地数据目录的 `Foculume/usage.json`。无法编码为 Unicode 的路径仅在本次运行计分。

多个实例通过同目录的 `usage.json.lock` 串行更新。锁文件会保留，退出或写完时由系统释放锁，运行期间请勿删除。后台线程在锁内重读并合并本次尚未保存的次数，搜索使用内存快照。文件不存在或 JSON 损坏时从空记录开始。读取或保存失败时保留待写增量，下次记录可编码路径时重试。退出时尚未落盘的增量可能丢失。

## 开源协议

本项目采用双协议（`MIT OR Apache-2.0`），你可以选择遵循 [MIT 许可证](LICENSE-MIT) 或 [Apache License 2.0](LICENSE-APACHE) 中的任意一种。
