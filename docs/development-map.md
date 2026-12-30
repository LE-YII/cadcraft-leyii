# CADCraft 开发地图

> 本文负责快速定位；架构事实见 [architecture.md](architecture.md)，
> 按改动选择检查见 [development-workflow.md](development-workflow.md)。
> 不再要求 Agent 在每个任务开始时通读整套文档。

## 来源与分支

本仓库为 `LE-YII/cadcraft-leyii`，从上游 `storytold/cadcraft`
的 `56542407292b911ad30523cfcfa987923fe2f8e2`（0.13.0）独立开发。
它通过镜像建立，不是 GitHub fork 关系。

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
| 新命令、已有绘图命令行为 | `engine/src/cmd/` 分类模块；注册入口 `engine/src/cmd.rs` 的 `command_specs()` |
| 逐点/关键词交互流程 | 对应命令的 Interactive 实现 + `engine/src/prompt.rs`、`engine/src/session/interactive.rs` |
| 填充、渐变、边界与面域 | `engine/src/cmd/hatch.rs` 注册命令；`hatch/{create,settings,interactive}.rs` 负责创建、参数及提示；`hatch/patfile.rs` 管理共享图案（显式加载立即生效，随 HATCH 传入的定义在创建成功后共享），`hatch/boundary.rs` 处理 BOUNDARY 和 REGION |
| 填充边界追踪与关联更新 | `engine/src/cmd/hatch/trace.rs` 共用曲线展开、吸附与圆弧还原；`assoc.rs` 负责关联更新，`edit.rs` 和 `pick.rs` 分别处理编辑和拾取 |
| 对象捕捉、极轴、追踪 | `engine/src/snap.rs`、`snap/` |
| 选择、夹点 | `engine/src/select.rs`、`engine/src/grips.rs`；前端 `ui-egui/src/canvas/` |
| 距离、坐标、面积与体积 | `engine/src/cmd/inquiry.rs` 注册；`inquiry/{distance,point,area}.rs` 处理测量，`measure.rs` 共用单位格式和长度输入，`arcs.rs` 处理圆弧 |
| 对象与文字查询、分析报告 | `engine/src/cmd/inquiry/query.rs` 处理 `drawing.inspect`、`entities`、`texts`；`list.rs` 格式化 LIST 和状态，`self_check.rs` 汇总分析诊断 |
| COUNT 与 COMPARE | `engine/src/cmd/inquiry/count.rs` 和 `file/compare.rs` 分别定义几何签名，只共用 `helpers::round_geometry` 的精度规则 |
| 图层、线型与标注样式引用 | `engine/src/cmd/resources.rs`；重命名、删除和清理共用引用规则，核对 `inquiry/usage.rs` 与 `blocks/purge.rs` |
| 块定义、列表与动态属性 | `engine/src/cmd/blocks.rs` 注册并校验块名；`blocks/definition.rs` 定义与重定义，`blocks/catalog.rs` 列表、面板与动态属性，`blocks/wblock_pick.rs` 交互拾取 |
| INSERT、MINSERT、ATTDEF | `engine/src/cmd/blocks/insert.rs` 先校验放置与阵列参数，`insert_file.rs` 导入图纸，`attribs.rs` 共用 INSERT 与 ATTSYNC 的属性构造；`blocks/insert/{interactive,attributes}.rs` 处理交互与属性核对；属性定义在 `blocks/attdef.rs` |
| 块依赖与文字样式引用 | `engine/src/cmd/blocks/references.rs`、`props.rs`；跨空间修改复用 `resources::repoint` |
| 块编辑器、原位编辑、外部参照 | `engine/src/cmd/blocks/{bedit,refedit,xref}.rs`、`engine/src/blockedit.rs` |
| 几何算法 | `geom/src/` |
| 实体定义和存储 | `doc/src/entity.rs`、`entity/`、`store.rs`、`lib.rs` |
| 约束与自由度 | `constraints/src/`；引擎联动 `engine/src/cmd/constraints.rs` |
| AutoLISP | `engine/src/lisp/`、`engine/src/cmd/lisp.rs` |
| 显示列表、线型、填充、文字、标注 | `render/src/pipeline.rs` 及对应模块 |
| Windows 触摸看图 | `ui-egui/src/lib.rs` 的 `raw_input_hook` 分流画布触摸；`canvas/touch.rs` 处理单指平移和双指中心缩放；`engine/src/doc_state.rs` 的 `pan_zoom_display` 只移动显示视图，不编辑布局视口 |
| GPU、平移缩放、后台重建 | `render/src/mesh.rs`、`render/src/viewports.rs`、`ui-egui/src/gpu.rs`、`gpu/pan.rs`、`canvas/rebuild.rs`、`canvas/list.rs` |
| DXF 读写、未建模数据往返 | `io/src/dxf_read/`、`dxf_write/`、`dxf_raw.rs`、`doc/src/foreign.rs` |
| 文件模态框优先级 | `ui-egui/src/modal.rs` 的 `FilePrompt`；业务状态留在 `closing`、`save_loss`、`save_changed`、`opening`、`autosave` |
| 文件命令与文档切换 | `engine/src/cmd/file.rs` 负责注册、公共入口、浏览器文件交付和文档生命周期；脚本在 `file/script.rs` |
| OPEN、后台读取与 RECOVER 来源状态 | `engine/src/cmd/file/open.rs` 的 `DrawingSource`；恢复入口 `engine/src/cmd/audit.rs` |
| QSAVE、SAVEAS、document.bytes | `engine/src/cmd/file/save.rs`；保存图纸时由 `plotstyle_folder::save_snapshot` 暂存引用表，交付成功才提交；备份策略 `file/backup.rs`，版本及格式丢失提示 `file/loss.rs` |
| ARCHIVE（桌面） | `engine/src/cmd/file/archive.rs` 与 `archive/{data,rewrite,support}.rs`；`ui-egui/src/archive.rs` 后台核对、打包和取消。省略 `path` 预览，从 `availableDataLinks` 显式勾选 `dataLinks` 后重新预览；创建时回传最终 `files` 和 `snapshot`，核对路径及内容。界面默认按类型整理文件，只改写副本中的引用路径。仅在版本不支持或副本校验失败时，才提供保留原路径打包的选项。 |
| 原版本 DWG 快速保存 | `engine/src/disk_stamp.rs` 记录实际版本，`save.rs` 拒绝原路径覆盖早于 DWG 2000 的图纸；`engine/src/cmd/file/loss.rs`、`save.rs` 共用版本选择，`dwg2000.rs` 拦截不兼容内容；[子进程回归](../apps/cadcraft-cli/tests/legacy_dwg_save.rs) |
| 旧版 DWG 丢失警告与受检副本 | `ui-egui/src/save_loss.rs` 提供 DWG 2018 新文件入口；`engine/src/cmd/file/checked_copy.rs` 核对代理与视觉样式并排他创建；真实样图验收见 [分支待办](leyii-backlog.md) |
| IMPORT、PDFIMPORT、EXPORT | `engine/src/cmd/exchange.rs` 注册，`exchange/{import,export}.rs` 负责命令；与 OPEN 共用 `file/pdf.rs`，与保存共用 `file/save.rs` 的 `encode_output` |
| 布局、图纸空间视口 | `engine/src/cmd/layout.rs` 注册；`layout/{tabs,prompts,saveas}.rs` 管理布局，`params.rs` 共用名称解析及默认布局；`viewport_ops.rs` 负责视口构造、命中测试与批量修改，`viewports.rs` 处理 MVIEW 选项和裁剪，`vplayer.rs` 处理图层提示 |
| PAGESETUP、PLOT、EXPORTPDF | `engine/src/cmd/layout/{pagesetup,plot,plot_prompts}.rs`；设备和样式见 `engine/src/cmd/plotters.rs`、`layout/plotstyle.rs` |
| PREVIEW、PUBLISH、PDFBOOK | `engine/src/cmd/exchange/preview.rs` 生成预览；`exchange/publish.rs` 按布局或图框分组；PUBLISH 在调用第一个 PLOT 前检查整批输出文件名冲突 |
| Windows 图纸占用、只读打开、另存 | `engine/src/drawlock/windows.rs`、`engine/src/cmd/file/{open,save}.rs`、`ui-egui/src/opening.rs`、`ui-egui/src/menus.rs` |
| 插件图形缺失提示 | `ui-egui/src/opening/proxies.rs` 统计可绘制性、按图纸排队；`modal.rs` 负责与其他文件提示互斥 |
| DWG 原生增量保存 | [计算变更](../crates/io/src/dwg_delta.rs)、[隔离合并与回读](../vendor/craft-dwg/src/merge.rs)、[引用保护](../vendor/craft-dwg/src/merge/links.rs)；`engine/src/autosave.rs` 选择恢复格式 |
| DWG 插件对象保留 | [未知实体核对](../vendor/craft-dwg/src/records/opaque.rs)、[原生类表字段](../vendor/craft-dwg/src/records/classes.rs)、[六版对象对照](../crates/io/src/dxf_write/dwg_stages/plugin.rs)、[独立验收边界](leyii-backlog.md#dwg-p2) |
| DWG 文档属性与文件依赖 | [原生记录与回读校验](../vendor/craft-dwg/src/records.rs)、`worker.rs` 协议 v19、[桌面六类几何直传](../vendor/craft-dwg/src/direct/desktop/linear.rs)；`doc/src/foreign.rs` 按图纸保留，`io/src/desktop_read.rs` 处理缓存；[子进程测试](../apps/cadcraft-cli/tests/dwg_records.rs) |
| DWG 桌面打开加速 | [代理对象二进制载荷及纯文本 XDATA 直接传输](../vendor/craft-dwg/src/direct/desktop.rs)、[按句柄合入及单图缓存](../crates/io/src/desktop_read.rs)、[对照与回写测试](../crates/io/src/dxf_write/dwg_stages/plugin.rs)；审计仍使用完整 DXF |
| DWG 非模板数据库 | [原生数据库准入、局部修改与回读](../vendor/craft-dwg/src/direct/database.rs)、[句柄、字典、属性和阵列测试](../crates/io/src/dwg/direct/tests/database.rs)；区别于按模板创建和未知插件对象 MERGE |
| DWG 工程图验收 | [准入原因码](../vendor/craft-dwg/src/fallback.rs)、[往返报告](../crates/io/src/roundtrip/corpus.rs)、[命令行门禁](../apps/cadcraft-cli/src/roundtrip.rs) `roundtrip --same-format --require-native-dwg`；内存编辑试验见 `io/src/dwg.rs::probe_edit` |
| DWG 工程图对象 | [填充](../vendor/craft-dwg/src/direct/hatch.rs)、[尺寸与标注样式](../vendor/craft-dwg/src/direct/dimension.rs)、[关联与显示块](../vendor/craft-dwg/src/direct/links.rs)、[曲线与三维网格](../vendor/craft-dwg/src/direct/curves.rs)、[图纸空间与视口](../vendor/craft-dwg/src/direct/sheets.rs)、[单位与多布局源图](../vendor/craft-dwg/src/direct/settings.rs)；编辑模型投影在 `io/src/dwg/direct.rs` 及同名子模块，范围见[当前支持清单](leyii-backlog.md#dwg-direct) |
| DWG | [格式分流](../crates/io/src/dwg.rs)、[保留原图的读取与同版修订](../vendor/craft-dwg/src/direct/source.rs)；[原生模型映射](../crates/io/src/dwg/direct.rs)、[独立编解码](../vendor/craft-dwg/src/direct.rs)、[原生普通文字](../vendor/craft-dwg/src/direct/text.rs)、[文字样式与字体引用](../vendor/craft-dwg/src/direct/styles.rs)、[线型和显示属性](../vendor/craft-dwg/src/direct/lines.rs)、[块与嵌套参照](../vendor/craft-dwg/src/direct/blocks.rs)、[单行块属性](../vendor/craft-dwg/src/direct/attributes.rs)、[读写与 DXF 隔离测试](../crates/io/src/dwg/direct/tests.rs)；旧版预检和类表筛选 `io/src/dxf_write.rs`、`io/src/dxf_raw.rs`；[本地 craft-dwg 补丁](../vendor/craft-dwg/CADCRAFT.md) 在工作进程校验候选文件 |
| PDF/SVG/PNG、打印样式/设备 | `io/src/{pdf,svg,plotter}.rs`、`render/src/raster.rs` |
| 三端共享文件适配器 | `apps/cadcraft-host/src/lib.rs` + `engine/src/cmd/file/services.rs`；各格式接口和可选回退在 `file/hooks.rs` |
| 原生启动、文件/窗口服务 | `apps/cadcraft/src/main.rs`、`launch_args.rs`、`apps/cadcraft/build.rs` |
| 控制接口 | 桌面和无界面共用 `engine/src/control.rs`；桌面入口 `ui-egui/src/control.rs` + `apps/cadcraft/src/control_server.rs` |
| MCP | `mcp/src/{live,tools,server,backend,control_token}.rs`；桌面连接、状态栏绿灯及权限 `ui-egui/src/{agents,chrome,options/dialog}.rs` 和 `engine/src/agent_settings.rs`；`drawing.list/select/request` 见 `ui-egui/src/control.rs` |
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
在 `engine/tests/it/entity_capabilities.rs` 增加代表用例（穷尽匹配会提示缺行），
运行 `cargo test --locked -p cadcraft-engine --test it entity_capabilities::`。
矩阵检查渲染、框选、平移及 R2018 DXF 往返，不替代子类型、旧版降级或 DWG 测试。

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
  `ui-egui/tests/it/recovery_dialog.rs`、`ui-egui/tests/it/tab_strip_menubar.rs`。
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
完整检查及 Web 编译需要 WASM target；运行浏览器应用另需 trunk。详见 [开发流程](development-workflow.md)。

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
