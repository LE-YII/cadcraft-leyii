# CADCraft 当前架构

> 核对日期：2026-10-28。基于本分支 `07c6238f` 的功能代码及本次开发流程修订。
> 这是源码结构说明；功能成熟度和剩余工时需要独立评估，不能从命令数推算。
> 按任务找文件见 [开发地图](development-map.md)，验证范围见 [开发流程](development-workflow.md)。

## 产品与宿主

CADCraft 0.13.0 是以二维制图为主的 Rust CAD。workspace 使用 Rust 2024，
声明最低 Rust 1.95。共有 14 个库、3 个应用和一个 xtask 工具。

- `apps/cadcraft`：原生桌面，eframe/egui + wgpu；负责窗口、系统服务、
  文件选择器、文件 I/O hooks、控制服务、工作区持久化。
- `apps/cadcraft-cli`：clap 解析的无头入口，提供 `info`、`convert`、
  `run`、`commands`、`mcp`、`perf`、`sample`。
- `apps/cadcraft-web`：WASM 宿主，复用同一个 `CadApp`；文件通过浏览器
  上传/下载或同源父页面桥接；DWG 不可用。WebGPU / WebGL2，支持 CPU 画布回退。
- `xtask`：分层、素材、统计、测试、翻译报告、WASM、发布前完整检查等工具。

## 依赖分层

以 `xtask/src/layers.rs` 为准；高层依赖低层。不要将图中的层号理解为运行调用顺序。

| 层 | crate | 职责 |
|---|---|---|
| L0 | `geom` | f64 向量、矩阵、曲线、NURBS/拟合样条、求交、圆角、平面区域 |
| L0 | `color` | 索引色、真彩、ByLayer/ByBlock |
| L0 独立 | `dxf`、`dwg` | DXF tag 编解码；经 acadrust 的原生 DWG 字节桥接 |
| L1 | `doc` | Drawing、实体存储、符号表、块、布局、约束及未建模文件数据 |
| L2 | `fonts` | 原创单线字体、TTF/OTF/TTC、MTEXT 排版、塑形、字符回退 |
| L2 | `render` | 图形展开、DisplayList、填充、标注、线型、CPU 光栅化、图纸空间 |
| L2 | `constraints` | 参数表达式、约束推断、求解、自由度与冲突分析 |
| L3 | `io` | Drawing 与 DXF 映射、DWG 桥接、SVG/SVGZ 导入、PDF/SVG/PNG 导出、出图 |
| L3 | `plan` | 参数化建筑平面：轴线/墙/门窗/空间，图片识别初稿、墙体求解、高层编辑语言、`.cfplan` |
| L4 | `engine` | 会话、命令、交互机器、捕捉/追踪、选择/夹点、撤销、AutoLISP |
| L5 | `ui-egui` | 可替换前端：画布、面板、菜单、对话框、主题、国际化、控制分发 |
| L5 | `mcp` | JSON-RPC/stdio MCP、无头后端或运行中桌面的控制桥接 |
| 豁免 | 应用、`xtask` | 组装宿主能力和开发工具 |

`engine` 对 `io` 只有 **dev-dependency**。运行时通过
`cmd::file::IoHooks`、实体编解码和写出回调接入文件能力；宿主安装它们。
L5 以下不依赖 egui、eframe、winit、wgpu、rfd。

共享 UI、窗口、PDF、路径策略、更新能力来自固定修订的 `craft-libs`。
egui 0.37 家族和 winit 使用 `Cargo.toml` 中固定的 fork 修订，不是无补丁的 crates.io 组合。

## 状态、存储与一次编辑

`engine/src/lib.rs` 的 `Session` 管理多个 `DocState`、当前命令、提示流程、
捕捉/追踪、剪贴板和 LISP 状态。每个 `DocState` 持有 `Arc<Drawing>`、
选择集、视图、撤销/重做栈、保存快照、文档 UID 和 revision。

`Drawing` 持有模型空间、布局、图层/样式、块、约束等。
`doc/src/entity.rs` 当前有 **30 个 EntityKind 变体（含 Unknown）**；
Polyline3d、Face3d、Helix 的存在不代表已有完整的三维实体/曲面建模内核。

`EntityStore` 是分块写时复制存储：每块最多 1024 个实体，handle 索引分成 64 个
共享 shard。快照共享 Drawing、块与实体数据；编辑时复制受影响部分。
撤销/重做主要交换 Drawing 的 Arc 快照，避免每一步深拷贝整图。

```text
菜单 / 命令行 / 脚本 / CLI / 控制接口 / MCP
                    ↓
       Session::execute(id, JSON) 或交互式 start/input
                    ↓
       CommandSpec → 修改 Drawing
                    ↓
       组、参数约束、关联标注等后处理；记录撤销和 revision
                    ↓
       空间索引与画布缓存更新 → 显示 / 导出
```

重要区别：

- `doc_epoch` 标识活动文档身份切换，防止异步截图等落到另一文档；
  **不是每次编辑的版本号**。
- `DocState::revision` 随编辑及需重绘的状态变化更新。
- R-tree 以 EntityStore 的内容/块身份复用、局部更新，不简单依赖 revision。
- 程序命令和交互步骤有 panic guard；命令还检查非有限几何。
  不要将这些理解成所有普通错误都自动回滚整个 Session，命令自身仍须先验证输入。

## 命令与界面边界

`engine/src/cmd.rs` 的 `CommandSpec` 包含稳定命令 ID、标签、菜单路径、
别名/快捷键、参数文档、可用条件、JSON run、撤销属性和可选交互工厂。
当前注册 **444 个命令，其中 264 个有交互流程**；数量可通过 CLI 重测。

绘图业务进入命令系统；JSON 调用不打开对话框。UI 通过
`CadApp::run/start/cmdline` 进入同一逻辑。纯界面的可复用动作在
`menus::UI_COMMANDS`（包含有 cfg 条件的条目，当前列表以源码为准）；
焦点、局部选择状态、尺寸和排版无需包装成引擎命令。

`CadApp::logic` 处理控制队列、后台读取、自动保存等；
`CadApp::ui` 绘制界面。宿主通过 `Services` 注入平台能力。
面板停靠、主题/语言、配置持久化由前端处理，不下沉进图形数据库。
`UC` / `UCSMAN` 打开前端 UCS 设置窗口（工具菜单及左下角坐标图标菜单也可进入），
当前仅提供已实现的 UCS 图标显示开关，复用 `ui.toggle.ucsicon` 和已有工作区持久化。

工具集的分类数据仍在 `ui-egui/src/palettes.rs`；
`palettes/toolsets_ui.rs` 按面板可用宽度整组换行，每类外露最多四个常用命令，
底部分类下拉保留全部命令。齿轮只调整常用工具的显示，隐藏不会切断命令入口。
工具区仅显示二维绘图分类，不再显示绘图/建模切换；旧建模选择自动恢复为绘图。
分类折叠及隐藏工具随工作区保存。
`docking.rs` 支持左右停靠、浮动及图纸选项卡下方的顶部工具行。
顶部独立工具行省去工具集标题栏，高度随宽度和分类换行自动调整；左侧拖动柄保留停靠/浮动操作。
标准停靠树仍负责存储位置，顶部工具行仅从共享渲染视图中过滤，不改变面板权限。
工具集齿轮及「窗口 → 工具集位置」提供同样的明确入口，
对应 `ui.toolsets.top/left/float`；仍禁止画布浮动、与面板合并标签或被面板覆盖。

## 渲染与性能

`render::build` / `build_plot` 将实体、块、文字、线型、填充和标注展开为
世界坐标 DisplayList。列表保留实体 handle、颜色、图层等信息。
GPU 画布批量生成/上传顶点；CPU raster、PDF 和 SVG 复用该展开体系，
但输出各有裁剪、样式和文字处理，不能只测一个格式就保证所有格式正确。

原生模型空间显示列表可通过 rayon 分块并行生成。原生画布的视图驱动重建
在后台运行，可取消过期任务；旧列表继续显示，平移缩放主要更新视图 uniform。
编辑需要及时显示更新。WASM 的相应重建路径同步执行。

开发时 UI crate 和桌面壳使用 opt-level 0；引擎/渲染和第三方依赖保留优化。
这降低的是**开发编译开销**，不是图纸算法复杂度；release 优化设置保持独立。

## 文件兼容性与安全边界

- DXF：低层解析 tag，`io/src/dxf_read/` / `dxf_write/` 与 Drawing 映射；
  支持 ASCII/二进制，写出版本可选。新图默认 2018，旧图默认沿用可写的原版本。
- Unknown、foreign objects、扩展字典、xdata、reactors 等有保留/handle 重映射机制；
  不能再笼统写成“DXF 所有未知数据保存时丢失”。具体编辑仍有兼容边界。
- DWG：`acadrust 0.6.5` 原生读取/写出，通过内存 DXF 桥接；
  可写 2000–2018。默认至少使用 DWG 2004，以保留真彩、透明等能力。
  未支持的第三方对象仍可能丢失，不能承诺无损保存。
- 解码有输入/输出上限和 panic 捕获；第三方解码器按文件内部声明尺寸分配内存的
  风险尚未完全隔离，分配失败 abort 不能由 catch_unwind 恢复。
- 约束求解为自研的带权最小位移阻尼 Gauss–Newton/LM 求解器，按连接分量求解，
  检测冗余/冲突，并限制规模和迭代。
- 生产代码禁止 unsafe 和显式 panic 类用法；递归、外部输入和分配都需有边界。
  保留 clean-room、素材版权和生成贡献者资料的来源规则。

## 参数化建筑平面（PLAN）

`crates/plan` 是架在普通实体之上的语义层：轴线（A1…）、墙（W1…）、门窗（O1…）、
空间（S1…）与标签（T1…）以参数保存，`plan.build` 再由参数生成普通实体。
墙体求解把轴线与厚度展开成两侧墙面，门窗沿墙按弧长切洞——墙线在洞口处自然断开，
不需要修剪。空间识别在墙体掩膜上做连通域填充与边界追踪，得到可命名的房间。
详见 [parametric-plan.md](parametric-plan.md)。

`engine/src/cmd/plan.rs` 提供 `plan.*` 命令；`crates/agent` 是内置 agent 的工具循环，
`crates/mcp` 暴露同名工具。三者与命令行走同一条命令路径。

## 自动化与本地化

控制服务器仅监听 loopback，JSON lines 请求携带会话 token；连接数、队列、
请求长度和等待时间有上限。MCP 的 Backend 可连接桌面或使用无头 Session。
详情见 [控制协议](control-protocol.md)、[MCP](mcp.md)、[CLI](cli.md)。

界面有英文及 **15 个 TSV 翻译目录**（16 种语言），使用英文源字符串查表、
上下文/复数规则、实时切换及字体覆盖检查。中文目录本次检查未发现被采集键缺译；
这不代表引擎诊断、CLI/MCP 消息或全部动态文本已经中文化。

## 复核方式与范围

`cargo xtask layers` 验证分层；`cargo xtask stats` 输出包含测试的文件/行数，
其 `#[test]` 计数是源码标记数，不是成功执行测试的数量。
2026-10-28 流程修订前的参考快照为 819 个 Rust 文件、218,165 行。
不要求每次 UI 修改重新统计或修改此数值；功能源码变化时更新相关架构段落即可。

旧的 parity 百分比、工时和上游 issue/PR 数是带日期的历史评估。
本次没有重新测量产品就绪度，也没有声明完成 AutoCAD 兼容性验证。
