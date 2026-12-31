# Foculume

极速、极简的跨平台本地文件与应用聚焦搜索工具（纯 Rust 原生 GUI）。

## 包目录与职责

```text
Foculume/                                         # 跨平台本地搜索工具
├── .github/                                      # GitHub 项目配置
│   └── workflows/                                # 自动化工作流
│       └── ci.yml                                # 三平台格式、静态检查、测试与仓库一致性验证
├── .gitignore                                    # 排除构建产物和本地配置
├── AGENTS.md                                     # 工程约定与提交前门禁
├── CLAUDE.md                                     # 与 AGENTS.md 保持字节一致的工程规则
├── Cargo.lock                                    # 锁定工作区依赖版本
├── Cargo.toml                                    # 定义工作区、开发配置和依赖补丁
├── README.md                                     # 项目介绍与包目录职责图
├── compat/                                       # 第三方依赖兼容层
│   └── xattr/                                    # Unix 扩展属性兼容包
│       ├── Cargo.toml                            # 声明旧版接口与新版依赖
│       └── src/                                  # 兼容接口源码
│           └── lib.rs                            # 向 zed-async-tar 转发扩展属性写入接口
├── crates/                                       # Rust 工作区成员
│   ├── foculume-app/                             # 原生桌面应用
│   │   ├── Cargo.toml                            # 声明 GPUI、热键和剪贴板依赖
│   │   └── src/                                  # 桌面交互模块
│   │       ├── clipboard.rs                      # 后台轮询系统剪贴板并串行写回
│   │       ├── input.rs                          # 文本编辑、输入法组合与光标定位
│   │       ├── main.rs                           # 创建搜索窗口、注册热键、渲染结果并分派操作
│   │       └── opening.rs                        # 隔离异步请求并测试过期回调
│   └── foculume-core/                            # 无 GUI 依赖的核心引擎
│       ├── Cargo.toml                            # 声明索引、启动和存储依赖
│       ├── src/                                  # 核心功能模块
│       │   ├── calculator.rs                     # 解析数学表达式并格式化结果
│       │   ├── discovery.rs                      # 发现各平台应用和指定范围内的文件
│       │   ├── history.rs                        # 管理内存剪贴板历史、摘要与检索
│       │   ├── index.rs                          # 构建索引快照、排序和计算高亮区间
│       │   ├── launch.rs                         # 启动条目或在文件管理器中定位
│       │   ├── lib.rs                            # 定义搜索条目与公开核心接口
│       │   └── usage.rs                          # 保存使用记录并计算时间衰减分数
│       └── tests/                                # 核心库集成测试
│           ├── search.rs                         # 验证发现、检索、快照更新与启动行为
│           └── tools.rs                          # 验证计算器、历史、排序、高亮与定位参数
└── docs/                                         # 工程文档
    └── superpowers/                              # 项目设计与实施记录
        └── plans/                                # 分阶段实施计划
            ├── 2026-12-31-phase1-mvp.md          # 第一阶段最小可用版本计划
            └── 2026-12-31-phase2-experience-and-tools.md # 第二阶段体验升级、工具与验收计划
```
