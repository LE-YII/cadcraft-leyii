# CADCraft 开发地图

> 更新：2026-10-28。功能基线 `main@07c6238f`，包含本次工作流/构建修订。
> 本文负责快速定位；架构事实见 [architecture.md](architecture.md)，
> 按改动选择检查见 [development-workflow.md](development-workflow.md)。
> 不再要求 Agent 在每个任务开始时通读整套文档。

## 来源与分支

本仓库为 `LE-YII/cadcraft-leyii`，从上游 `storytold/cadcraft`
的 `56542407292b911ad30523cfcfa987923fe2f8e2`（0.13.0）独立开发。
它通过镜像建立，不是 GitHub fork 关系。

截至功能基线，本方已有 8 个提交：开发文档、简体中文补全、
隐藏菜单栏恢复入口、恢复对话框排版/双击交互、默认布局名显示修正，
以及移除 GitHub Actions。旧版“代码零修改、差异仅为文档”的描述已失效。

工作副本的 `origin` 是相邻本地裸仓库 `../cadcraft.git`；
2026-10-28 已修复搬迁前的失效绝对路径。裸仓库有独立的上游 fetch 与本方 push URL。
用 `git remote -v` 确认当前配置，不要把 upstream 和本方仓库混淆。
常规开发不使用 `push --mirror`；同步/提交/推送需用户明确请求。

## 先按任务定位

| 想改什么 | 入口 |
|---|---|
| 单个窗口/对话框排版 | `ui-egui/src/dialogs.rs`、`managers.rs` 或具体子模块；恢复窗口在 `autosave.rs` |
| 标题栏、文件标签、工具栏、状态栏 | `ui-egui/src/chrome.rs` |
| 面板停靠、显隐、工作区 | `ui-egui/src/docking.rs`、`panel_state.rs`；宿主持久化在 `apps/cadcraft/src/workspace.rs` |
| 菜单项、快捷键、UI-only 动作 | `ui-egui/src/menus.rs`；绘图命令菜单由 CommandSpec 提供 |
| 主题、字号、标准控件外观 | `ui-egui/src/theme.rs` |
| 代码绘制图标 | `ui-egui/src/icons.rs` |
| 中文与其他语言 | `ui-egui/src/i18n.rs`、`i18n/*.tsv`；中文 `i18n/zh.tsv` |
| 命令行输入体验 | `ui-egui/src/cmdline.rs` + `engine/src/session/cmdline.rs` |
| 新命令、已有绘图命令行为 | `engine/src/cmd/<分类>.rs`；注册入口 `cmd::command_specs()` |
| 逐点/关键词交互流程 | 对应命令的 Interactive 实现 + `engine/src/prompt.rs`、`session/interactive.rs` |
| 对象捕捉、极轴、追踪 | `engine/src/snap.rs`、`snap/` |
| 选择、夹点 | `engine/src/select.rs`、`grips.rs`；前端 `ui-egui/src/canvas/` |
| 块编辑器、原位编辑、外部参照 | `engine/src/cmd/blocks/{bedit,refedit,xref}.rs`、`engine/src/blockedit.rs` |
| 几何算法 | `geom/src/` |
| 实体定义和存储 | `doc/src/entity.rs`、`entity/`、`store.rs`、`lib.rs` |
| 约束与自由度 | `constraints/src/`；引擎联动 `engine/src/cmd/constraints.rs` |
| AutoLISP | `engine/src/lisp/`、`cmd/lisp.rs` |
| 显示列表、线型、填充、文字、标注 | `render/src/pipeline.rs` 及对应模块 |
| GPU、平移缩放、后台重建 | `render/src/mesh.rs`、`render/src/viewports.rs`、`ui-egui/src/gpu.rs`、`gpu/pan.rs`、`canvas/rebuild.rs`、`canvas/list.rs` |
| DXF 读写、未建模数据往返 | `io/src/dxf_read/`、`dxf_write/`、`dxf_raw.rs`、`doc/src/foreign.rs` |
| Windows 图纸占用、只读打开、另存 | `engine/src/drawlock/windows.rs`、`engine/src/cmd/file.rs`、`ui-egui/src/opening.rs`、`ui-egui/src/menus.rs` |
| DWG | `dwg/src/lib.rs` + `io/src/lib.rs` 的桥接；原生可用 |
| PDF/SVG/PNG、打印样式/设备 | `io/src/{pdf,svg,plotter}.rs`、`render/src/raster.rs` |
| 原生启动、文件/窗口服务 | `apps/cadcraft/src/main.rs`、`launch_args.rs`、`build.rs` |
| 控制接口 | `ui-egui/src/control.rs` + `apps/cadcraft/src/control_server.rs` |
| MCP | `mcp/src/{tools,server,backend,control_token}.rs` |
| CLI | `apps/cadcraft-cli/src/args.rs`、`commands.rs` 和各子命令文件 |
| 浏览器宿主 | `apps/cadcraft-web/src/main.rs`、`host.rs`、`upload.rs`、`download.rs` |
| 分层/素材/开发工具 | `xtask/src/{layers,assets,main}.rs` |
| 编译时贡献者信息 | `ui-egui/build.rs`；源数据在 `contributors/`，不手改生成统计 |

表中未标前缀的库路径均位于 `crates/` 下。用带标签/函数名的 `rg`
进一步定位，不依赖快照行号，也不为找一个控件扫描所有 crate。

## 核心扩展模式

**命令：** 在对应分类模块增加 CommandSpec，必要时注册 specs；
已有行为优先直接修改对应命令。绘图操作复用 Session 执行，保留 undo、
约束与关联更新。新增业务行为需覆盖 JSON 路径，交互式流程按需补齐。

**实体：** 增加 EntityKind 后，搜索现有相似类型的所有分发：
类型名/DXF 名、几何分解、变换、边界、夹点、有限性验证，再补渲染、
DXF 读写与往返测试；还需考虑选择/捕捉、约束及未支持行为。
不能把“修改固定 6 处”当成完整性保证。

**UI：** 复用已有窗口/控件和令牌，局部调尺寸/spacing 即可；
绘图动作走命令，复用的界面动作走 UI_COMMANDS。
改按钮间距不需要新建命令、重构组件系统或更新所有 parity 文档。

**渲染：** 同一展开体系服务 GPU、CPU 和矢量输出，但样式/裁剪有差别。
修改共享渲染时选择相关导出测试；修改普通对话框不用验证 PNG/PDF/SVG。

## 测试在哪里

- 单元测试通常在源模块的 `#[cfg(test)]` 中。
- 引擎和 I/O 集成测试主入口：`crates/engine/tests/it/main.rs`、
  `crates/io/tests/it/main.rs`。
- UI 集成主入口：`crates/ui-egui/tests/it/main.rs`；
  另有独立测试 target，先按文件名确认再运行。
- 本分支新增的恢复/菜单栏测试：
  `tests/it/recovery_dialog.rs`、`tests/it/tab_strip_menubar.rs`。
- 中文/语言机制：`ui-egui/src/i18n/tests.rs`。
- 测试数量、文件数会变，使用 `cargo xtask stats` 按需统计；
  不要求每个任务重新全仓计数。

## 常用命令

```powershell
cargo ui --sample                       # dev 桌面；普通 UI 迭代默认入口
cargo ui-build                          # 只构建桌面，不开窗口
cargo ui-check                          # 只检查编译；准备看效果时直接 build/run
cargo ui-it recovery_dialog::            # 单个集成测试区域
cargo ui-test i18n::tests::               # 单元测试区域
cargo run -p cadcraft-cli -- commands
cargo run -p cadcraft-cli -- info examples/apartment.dxf --compact
cargo run -p cadcraft-cli -- run --script-file drawing.scr --export out.png
```

发布才用 `cargo build --release -p cadcraft -p cadcraft-cli`。
跨层/发布前完整验证用 `cargo xtask ci`。
浏览器任务才需要 WASM target 与 trunk。详见 [开发流程](development-workflow.md)。

## 文档职责

| 文档 | 用途 |
|---|---|
| `AGENTS.md` | 唯一 Agent 规则；CLAUDE.md 只链接它 |
| [architecture.md](architecture.md) | 当前架构与能力边界 |
| [development-workflow.md](development-workflow.md) | 快速迭代、按风险验证、编译排查 |
| [ui-development-rules.md](ui-development-rules.md) | 现有 UI 的令牌、组件、命令与本地化约定 |
| [control-protocol.md](control-protocol.md)、[mcp.md](mcp.md)、[cli.md](cli.md) | 外部调用协议 |
| [localization.md](localization.md)、[autolisp.md](autolisp.md) | 对应机制/支持范围 |
| `ROADMAP.md`、`docs/*parity.md`、`gaps.md`、`roadmap.md` | 带日期的产品评估与缺口，不是日常任务的强制前置阅读 |

本地 `plan/`、共享 `craftrules` 和 AutoCAD 截图不是构建或小改动的前置条件。
