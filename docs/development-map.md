# CADCraft 开发地图（Agent 版）

> 目的：让 agent 在几分钟内从「我想改 X」定位到「改哪个 crate / 哪个文件 / 哪个函数」。
> 本文所有数字与路径均**从当前 main 分支代码实测**（2026-10-28，快照 `5654240`）。
> 上一版 `docs/architecture.md` 写于 2026-10-10（约 5.7 万行），已明显过时，本文替代它作为定位入口。
>
> **做界面改动前，另读 [ui-development-rules.md](ui-development-rules.md)**（主题令牌、图标绘制、薄 UI 铁律）。

## 来源与分叉关系

这份文档描述的是**本仓库 `cadcraft-leyii`**，它从上游独立出来开发，血统如下：

| 项 | 值 |
|---|---|
| 上游项目 | [`storytold/cadcraft`](https://github.com/storytold/cadcraft)（公开仓库，MIT OR Apache-2.0） |
| 上游约定分支 | `main` |
| **分叉基点** | `56542407292b911ad30523cfcfa987923fe2f8e2` |
| 基点提交时间 | 2026-10-27 21:28:53 -0400 |
| 基点提交信息 | `refactor(cli): parse cadcraft-cli arguments with clap, following RFC-0012 (#2268)` |
| 基点作者 | aiongg &lt;67543387+aiongg@users.noreply.github.com&gt; |
| 上游版本号 | 0.13.0 |
| 本方仓库 | [`LE-YII/cadcraft-leyii`](https://github.com/LE-YII/cadcraft-leyii)（私有） |

**镜像方式**：不是 GitHub 的 fork 功能（API 中 `parent` 为 `null`），而是 `git clone --mirror` 后 `git push --mirror` 推送全部 refs。
后果：GitHub 不会提供 "Sync fork" 按钮，与上游同步要靠本地命令行（见下）。

**分叉时的完整度**：34 个分支、11 个标签全部同步，与上游 ref 逐一哈希比对一致。`refs/pull/*`（约 1900 条）是 GitHub 服务端隐藏 ref，任何 push 都无法复制，不影响代码完整性。

**本方相对上游新增的提交**（分叉后仅有文档）：

```
383f0216  docs: add UI development rules extracted from theme and icon code
58a274e3  docs: add agent-oriented development map
```

即：**代码本身与上游 `main@5654240` 完全一致，零修改**；差异只在 `docs/` 下新增的这两份文档。

### 与上游同步的方式

**危险点**：裸镜像的 fetch 源是上游，`push --mirror` 会用它**当前持有的 ref** 覆盖远端。
若曾 `git fetch origin` 取过上游更新再 `push --mirror`，`main` 就被推回基点，**文档提交从远端消失**。
所以同步上游要按下面情形一走，不要直接在裸镜像里 mirror。

正确做法：

```sh
# 情形一：取上游新代码（推荐，保留本方文档提交）
cd cadcraft-work
git fetch https://github.com/storytold/cadcraft.git main
git rebase FETCH_HEAD
# 冲突只会落在 docs/ 新增文件上，正常解决即可
git push https://github.com/LE-YII/cadcraft-leyii.git main

# 情形二：让裸镜像重新与 GitHub 对齐（顺序不能反）
cd cadcraft-work && git push https://github.com/LE-YII/cadcraft-leyii.git main
cd ../cadcraft.git
git fetch https://github.com/LE-YII/cadcraft-leyii.git '+refs/heads/*:refs/heads/*'
git push --mirror https://github.com/LE-YII/cadcraft-leyii.git

# ✗ 不要做的：在裸镜像里 fetch 上游后直接 push --mirror。
#   裸镜像的 origin 是上游，--mirror 会把 main 覆盖回基点，文档提交从远端消失。
```

若改用 GitHub fork 方式，可用网页 "Sync fork" 按钮，但那会创建一个新的 fork 仓库而非当前的独立私有仓库。

### 引用本文件时的注意事项

- 文中所有行号、文件数、命令数均以 **`5654240`** 为准。上游继续前进后，行号会漂移；文件路径与架构分层相对稳定。
- 上游是活跃开发项目（分叉时 CRATES 版本 0.13.0，状态标注 early development）。上游若重构 `cmd/` 或 `theme.rs`，本文的定位表需重新核对。

---

## 0. 三十秒速查表

| 你想改的东西 | 去哪里 |
|---|---|
| 加一个新命令（如 `MYCMD`） | `crates/engine/src/cmd/<功能分类>.rs` 加 `CommandSpec` + 在 `crates/engine/src/cmd.rs:171` 的 `command_specs()` 里 `v.extend(...)` |
| 改某个已有命令的行为 | `crates/engine/src/cmd/` 下对应模块；先 `cadcraft-cli commands \| grep <id>` 确认 id |
| 命令的交互式提示流程（逐点提示） | 同模块 + `crates/engine/src/prompt.rs`（prompt 机器） |
| 加一种实体类型 | `crates/doc/src/entity.rs` 的 `EntityKind`，再补 6 处分发点（见 §5.2） |
| 改几何算法（交点、样条、圆角） | `crates/geom/` |
| 改渲染（颜色、线型、填充、文字绘制） | `crates/render/`，入口 `pipeline.rs` 的 `build()` |
| 改 GPU 绘制 / 画面卡顿 | `crates/ui-egui/src/gpu.rs`（批量上传），`canvas/rebuild.rs`（重建时机） |
| 改 DXF 读 | `crates/io/src/dxf_read/` |
| 改 DXF 写 | `crates/io/src/dxf_write/` |
| 改 DWG 支持 | `crates/io/` + `crates/dwg/`（经 acadrust 转 DXF） |
| 加导出格式（PDF/SVG/PNG） | `crates/io/src/pdf.rs`、`svg.rs`、`crates/render/src/raster.rs` |
| 改菜单项 / 快捷键 | `crates/ui-egui/src/menus.rs`（`MENUS`、`UI_COMMANDS`） |
| 加面板 / 对话框 | `crates/ui-egui/src/docking.rs`（停靠）、`dialogs.rs`、`managers.rs`、`palettes/` |
| 改命令行输入体验 | `crates/ui-egui/src/cmdline.rs` + `crates/engine/src/session/cmdline.rs` |
| 改对象捕捉 / 极轴 | `crates/engine/src/snap.rs` 及 `snap/` 子目录 |
| 改选择集 / 夹点 | `crates/engine/src/select.rs`、`grips.rs` |
| 改参数化约束求解 | `crates/constraints/`（`lm.rs` 是求解器） |
| 改 AutoLISP | `crates/engine/src/lisp/` |
| 改标题栏/窗口/启动参数 | `apps/cadcraft/src/launch_args.rs`、`main.rs` |
| 改控制通道（agent 接口） | `crates/ui-egui/src/control.rs` + `apps/cadcraft/src/control_server.rs` |
| 改 MCP 工具集 | `crates/mcp/src/tools.rs`、`server.rs` |
| 改 CLI 子命令 | `apps/cadcraft-cli/src/args.rs` + `commands.rs` |
| 加界面翻译 | `crates/ui-egui/src/i18n/` |
| 改分层规则本身 | `xtask/src/layers.rs` 的 `TABLE` |
| 加/改测试 | 单元测试在模块内 `#[cfg(test)]`；集成测试在 `crates/<crate>/tests/it/`（engine 148 个、io 64 个、ui-egui 40 个文件） |

---

## 1. 分层架构图

依赖只能**向上**（高层依赖低层）。`cargo xtask layers` 强制执行，当前 16 个 crate 全通过。

```
┌──────────────────────────────────────────────────────────────────────────┐
│ L6+  应用 / 工具（豁免分层检查）                                          │
│                                                                          │
│   apps/cadcraft          apps/cadcraft-cli        apps/cadcraft-web      │
│   桌面 GUI (eframe/wgpu)  无头 CLI + MCP          WASM 版同一套 UI       │
│   --control 端口          info/convert/run/       (无 DWG、无文件系统)    │
│                           commands/mcp/perf/sample                       │
│        │                        │                        │              │
│        └────────────┬───────────┴────────────┬───────────┘              │
└─────────────────────│────────────────────────│──────────────────────────┘
                      ▼                        ▼
┌──────────────────────────────────────────────────────────────────────────┐
│ L5  前端层（唯一允许依赖 egui/eframe/wgpu/winit/rfd 的层）                │
│                                                                          │
│  crates/ui-egui  (27.4k 行, 68 文件)        crates/mcp (1.4k 行)         │
│   ├─ lib.rs       CadApp：每帧 logic() → ui()                            │
│   ├─ gpu.rs       DisplayList → wgpu 顶点缓冲                            │
│   ├─ canvas/      13 个子模块：拾取、网格、夹点、橡皮筋、重建            │
│   ├─ cmdline.rs   命令行 UI          ├─ menus.rs   菜单/快捷键           │
│   ├─ chrome.rs    标题栏/工具栏/状态栏  ├─ dialogs.rs 各类对话框          │
│   ├─ docking.rs   面板停靠布局       ├─ palettes/  面板实现              │
│   ├─ control.rs   JSON-lines 控制通道（agent 主入口）                    │
│   └─ i18n/        界面字符串（15 种语言的 .tsv）                         │
└──────────────────────────────────│───────────────────────────────────────┘
                                   ▼
┌──────────────────────────────────────────────────────────────────────────┐
│ L4  引擎层：命令、会话状态、交互（82k 行 / 216 文件，最大的一块）         │
│                                                                          │
│  crates/engine                                                           │
│   ├─ lib.rs        Session（全局状态机，见 §3）                          │
│   ├─ cmd.rs        CommandSpec + command_specs() 命令注册表（444 条）    │
│   ├─ cmd/          ← 按功能区分子目录，改命令基本都在这里                │
│   │   draw/ draw2/ modify/ modify2/ annotate/ annotate_*/ hatch/         │
│   │   blocks/ layer/ layout/ props/ table/ constraints/ lisp/ file/      │
│   │   view/ inquiry/ settings/ utility/ groups/ array/ mleader_edit/ …   │
│   ├─ session/      cmdline.rs execute.rs interactive.rs picking.rs       │
│   │                files.rs zoom.rs（Session 的分块实现）                │
│   ├─ snap/         对象捕捉、极轴追踪、等轴测、视口捕捉                   │
│   ├─ lisp/         AutoLISP 解释器（read/eval/value/builtins/drawing）   │
│   ├─ select.rs grips.rs assoc.rs spatial.rs undoctl.rs sysvars.rs        │
│   └─ prompt.rs guard.rs running.rs（交互机器与 panic 守卫）              │
└──────────────────────────────────│───────────────────────────────────────┘
                                   ▼
┌──────────────────────────────────────────────────────────────────────────┐
│ L3  文件 I/O 层（15.5k 行）                                              │
│                                                                          │
│  crates/io       DXF ⇄ Drawing 映射、PDF、SVG、plotter                   │
│   ├─ dxf_read/   分成 common/document/entities/hatch/objects/tables/…    │
│   ├─ dxf_write/  分成 assoc/blocks/common/ctx/entity/header/layout/…     │
│   ├─ dxf_ext.rs  CADCraft 私有数据（xdata 命名空间）                     │
│   ├─ pdf.rs svg.rs svg_read.rs                                           │
│   └─ DWG 走 crates/dwg → acadrust 转 DXF 字节，再走上面的 DXF 路径       │
└──────────────────────────────────│───────────────────────────────────────┘
                                   ▼
┌──────────────────────────────────────────────────────────────────────────┐
│ L2  领域服务层                                                           │
│                                                                          │
│  crates/render (8.9k)      crates/fonts (4.6k)     crates/constraints    │
│   build() → DisplayList     单线制图字体            (4.5k)               │
│   线型/填充/文字/标注展开    TTF/OTF/TTC 轮廓        LM 求解器 lm.rs      │
│   raster.rs CPU 光栅化       MTEXT 排版/回退         几何+尺寸约束        │
│   paper.rs 图纸布局         per-char fallback        AutoConstrain        │
└──────────────────────────────────│───────────────────────────────────────┘
                                   ▼
┌──────────────────────────────────────────────────────────────────────────┐
│ L1  crates/doc (10.8k 行)  图形数据库                                    │
│   header.rs 符号表(tables/) 块定义 模型/图纸空间 约束                    │
│   store.rs 写时复制 EntityStore → 撤销 = 整图快照，代价极低              │
│   entity.rs EntityKind(29 种) + 6 处分发点（§5.2）                       │
│   library.rs 自带填充图案与线型库                                        │
└──────────────────────────────────│───────────────────────────────────────┘
                                   ▼
┌──────────────────────────────────────────────────────────────────────────┐
│ L0  基础（不含任何 workspace 依赖）                                      │
│   crates/geom (5.8k)  Vec2/Mat3/Mat4、Bounds、曲线、样条、求交、区域追踪  │
│   crates/color        ACI 索引色 / 真彩 / ByLayer                        │
│   crates/dxf          DXF tag 读写（ASCII+二进制），独立无依赖            │
│   crates/dwg          DWG 适配（独立，经 acadrust）                      │
└──────────────────────────────────────────────────────────────────────────┘
```

**层内先后顺序**（`INTRA_LAYER_ORDER`）：`geom` → `color`；`fonts` → `render`。

**实测依赖边**（供校验用）：`doc→{color,geom}`、`constraints→{doc,geom}`、`fonts→geom`、`render→{color,doc,fonts,geom}`、`io→{color,doc,dwg,dxf,fonts,geom,render}`、`engine→{color,constraints,doc,dxf,fonts,geom,render}`（`io` 仅为 dev-dependency）、`ui-egui→{color,doc,engine,fonts,geom,render}`、`mcp→{engine,io,render}`。

> 注意：`engine` 对 `io` 只是 **dev-dependency**（测试用）。用 grep 扫 Cargo.toml 时容易误判成运行时依赖，务必以 `cargo xtask layers` 输出为准。

---

## 2. 数据流：一次编辑的完整路径

```
用户输入（命令行键入 / 菜单点击 / JSON 控制 / MCP / 脚本）
        │
        ▼
┌─ 入口归一化 ────────────────────────────────────────┐
│ 命令行 → Session::typed / execute                    │
│ 菜单   → CadApp 把菜单项映射成同一个 command id       │
│ 控制   → control.rs 收 JSON → 转成命令调用            │
│ MCP    → mcp/server.rs → 同一引擎                     │
└──────────────────────────┬──────────────────────────┘
                           ▼
              Session::execute(cmd_id, params)
              （crates/engine/src/session/execute.rs）
                           ▼
        find_command(id) → CommandSpec.run(&mut Session, &Value)
                           ▼
              命令修改 Drawing（DocumentStore，写时复制）
                           ▼
          doc_epoch += 1，R-tree 局部 patch（spatial.rs）
                           ▼
        ┌──────────────────┴──────────────────┐
        ▼                                     ▼
   UI 路径                               导出路径
   canvas/rebuild.rs 检测到变更            io::pdf / svg / render::raster
   → render::build() → DisplayList        → 复用同一个 DisplayList
   → gpu.rs 转顶点 → wgpu 上传
   → 每帧只更新 view uniform
```

关键点：**同一份 `DisplayList` 服务屏幕显示、PNG、SVG、PDF 和打印预览**。改渲染逻辑不必分别改导出。

---

## 3. `Session`：全局状态机

位置：`crates/engine/src/lib.rs:78`，实现分散在 `crates/engine/src/session/`。

写命令时几乎只跟 `Session` 打交道。主要字段：

| 字段 | 用途 |
|---|---|
| `docs: Vec<DocState>`, `active: usize` | 多文档；`state()` 取当前绘图 |
| `doc_epoch: u64` | 变更计数，用于失效判断 |
| `settings: Settings` | 运行设置 |
| `running: Option<Running>` | 当前正在执行的命令及其进度 |
| `suspended: Option<Running>` | 透明命令（`'ZOOM`）挂起的父命令，只有一层 |
| `log: Vec<String>` | 命令行历史输出 |
| `last_point`, `last_segment`, `last_polar` | LASTPOINT、极轴/直接距离输入 |
| `point_mods` | 挂在点提示上的修饰符（`FROM`、`M2P`、`.x`） |
| `cursor`, `cursor_deferred` | 当前光标世界坐标、延迟切线捕捉 |
| `tracking` | 对象捕捉追踪路径 |
| `clipboard`, `clipboard_source` | 剪贴板与其依赖的图层/样式/块 |
| `select_mode`, `select_single` | 选择提示中的 W/C/F/WP/CP、SIngle |
| `last_used`, `last_dim` | 跨调用记忆的选项、上一个标注 |
| `lisp` | AutoLISP 符号表与运行状态 |

**安全性**：生产 crate 全局 `deny(unwrap_used, expect_used, panic, todo, unimplemented, unreachable)` 且 `forbid(unsafe_code)`。`Session::execute` 与交互输入跑在 `catch_unwind` 下，panic 会回滚绘图。写新代码不要用 `unwrap()`。

---

## 4. 命令模型（最重要的扩展点）

定义：`crates/engine/src/cmd.rs:65` 的 `CommandSpec`。

```rust
pub struct CommandSpec {
    pub id: &'static str,              // AutoCAD 命令名小写，如 "line"
    pub label: &'static str,           // 菜单显示名
    pub menu: &'static [&'static str], // 菜单路径 ["Draw","Circle","Center, Radius"]
    pub shortcut: Option<&'static str>,
    pub aliases: &'static [&'static str],  // 如 ["l"]
    pub params: &'static str,          // JSON 参数文档
    pub enabled: Enabled,              // fn(&Session) -> Result<(), String>
    pub run: Run,                      // fn(&mut Session, &Value) -> Result<Value>
    pub undoable: bool,
    pub interactive: Option<Factory>,  // 逐点提示的交互机器
    pub transparent: bool,             // 能否以 ' 前缀在别的命令内运行
}
```

实测：**444 条命令，其中 264 条带交互式提示**。另有 **58 条 UI-only 命令**在 `crates/ui-egui/src/menus.rs` 的 `UI_COMMANDS`（对话框、面板开关等只在界面存在的动作）。

一件事同时供命令行、菜单、工具栏、脚本、CLI、控制通道、MCP 使用——所以**加了 CommandSpec 就自动对所有入口可用**，不需要每个入口单独接。

### 4.1 新增命令的最小改动

1. 在 `crates/engine/src/cmd/<分类>.rs`（如 `draw.rs`）里写：

```rust
pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("mycmd", "My Command", run_mycmd)
            .alias(&["mc"])
            .menu(&["Draw", "My Command"])
            .params(r#"{"radius": "number"}"#),
    ]
}

fn run_mycmd(s: &mut Session, p: &Value) -> Result<Value> {
    let r = f64_req("mycmd", p, "radius")?;
    // ... 修改 s.state_mut()?.drawing
    Ok(json!({ "ok": true }))
}
```

2. 若是新模块，在 `crates/engine/src/cmd.rs` 顶部加 `mod mycmd;`，并在 `command_specs()`（:171）里加 `v.extend(mycmd::specs());`。

3. 验证：`cargo xtask ci`，以及 `cadcraft-cli commands | grep mycmd`。

### 4.2 加交互式提示

`CommandSpec::interactive(factory)`，factory 返回 `Box<dyn Interactive>`。参考 `crates/engine/src/prompt.rs` 与 `crates/engine/src/cmd/draw.rs` 里 LINE/CIRCLE 的写法。交互机器消费点、关键词、回车，并把结果写回 `Session`。

---

## 5. 数据模型

### 5.1 分层位置

- `crates/doc`（L1）是唯一的图形数据库。上层只读写它，不自己存图。
- 坐标是 f64 世界坐标（WCS）。**目前没有 UCS**。

### 5.2 新增实体类型必须同步的 6 处

`EntityKind` 在 `crates/doc/src/entity.rs:63`，当前 29 个变体。加变体后，编译器会逼你补这些 `match`，但顺序上建议主动一次改完：

| # | 位置（`crates/doc/src/entity.rs`） | 方法 | 作用 |
|---|---|---|---|
| 1 | :63 | `enum EntityKind` | 加变体 |
| 2 | :116 | `type_name()` | 属性面板显示名 |
| 3 | :151 | `dxf_name()` | DXF 实体类型名 |
| 4 | :188 | `prims()` | 分解成图元，供捕捉/选择/修剪/渲染 |
| 5 | :265 | `transform()` | MOVE/ROTATE/SCALE/MIRROR 变换 |
| 6 | :471 | `grips()` | 夹点位置 |

之后还要补：
- `crates/render/src/draw.rs` 的 `entity()` —— 怎么画。
- `crates/io/src/dxf_read/entities.rs` 与 `dxf_write/entity.rs` —— 怎么读写。
- `crates/render/src/outline.rs` / `props.rs` —— 若是可填充/有属性的对象。

### 5.3 撤销机制

`EntityStore` 写时复制，因此撤销 = 整图快照，开销很低。新实体的数据只要放进 `Drawing`，撤销自动生效——不需要手写 undo 记录。

---

## 6. 渲染管线

```
Drawing ──build(Options)──▶ DisplayList ──┬──▶ gpu.rs ──▶ wgpu 顶点缓冲 ──▶ 屏幕
  (render/pipeline.rs)                    ├──▶ render/raster.rs ──▶ PNG / 打印预览
                                          └──▶ io/svg.rs, io/pdf.rs ──▶ 矢量导出
```

- 入口：`crates/render/src/pipeline.rs` 的 `build()`；选项 `Options`（弦高容差、线宽、文字、填充、视图范围）。
- 输出：`DisplayList`，由带实体 handle 的折线/三角形/点组成。
- GPU 细节在 `crates/ui-egui/src/gpu.rs`：每批分三角形、1px 细线、实例化宽线；位置用相对原点的 f32 保精度；大坐标场景见 `choose_origin`。
- 重建时机在 `crates/ui-egui/src/canvas/rebuild.rs`——**画面卡顿先看这里**，而不是 gpu.rs。
- 无限长线（xline/ray）与叠加层仍走 egui 图元；没有 wgpu 时回退 CPU 路径。

---

## 7. 文件 I/O

- **DXF 是原生路径**：`crates/dxf` 解析 tag → `crates/io/src/dxf_read/` 映射成 `Drawing`；写回 `dxf_write/` 输出 R2000（AC1015）。
- **DWG**：`crates/dwg` 用 `acadrust`（MPL-2.0，未修改）在内存里 DWG⇄DXF，再走同一条 DXF 路径。**原生平台才有**，WASM 没有。
- **CADCraft 私有数据**（约束、关联性、表格标志）放在自有 xdata 命名空间，见 `dxf_ext.rs`。
- 按文件拆分的读取顺序：`document.rs`（头变量/符号表）→ `tables.rs` → `entities.rs` → `hatch.rs` / `mtext_dxf.rs` 等特殊实体 → `objects.rs`（字典/样式对象）。
- 兼容性细节与已知缺口：`docs/file-format-parity.md`。

---

## 8. 前端（ui-egui）

每帧流程：`CadApp::logic(ctx)`（`lib.rs:622`）→ 处理命令、控制请求、自动保存 → `CadApp::ui(ui)`（`lib.rs:733`）→ 画界面。

| 关注点 | 文件 |
|---|---|
| 主结构 `CadApp` | `lib.rs:211`（含 `session`、`ui`、`options`、`services`、`canvas`、`cmd`） |
| 菜单树 / 快捷键 / UI-only 命令 | `menus.rs`（`MENUS`、`UI_COMMANDS`） |
| 标题栏 / 工具栏 / 文件标签 / 状态栏 / 起始页 | `chrome.rs`（`TOOLBAR` 常量定义工具栏按钮） |
| 面板停靠与布局 | `docking.rs`、`panel_state.rs` |
| 各类对话框 | `dialogs.rs`、`hatchdlg.rs`、`aliasdlg.rs`、`mtext_editor.rs`、`bedit.rs` |
| 属性 / 图层 / 管理器 | `managers.rs`（`managers/` 下有 `battman.rs` 块属性、`named_vports.rs`）、`layers.rs` |
| 命令行 | `cmdline.rs` |
| 画布（拾取/网格/夹点/橡皮筋） | `canvas/`：`pick.rs`、`grid.rs`、`grips.rs`、`draw.rs`、`cursor.rs`、`cycle.rs`、`rebuild.rs`、`viewport.rs` |
| 控件面板 | `palettes/`（`patterns.rs` 填充图案、`quickcalc.rs` 快速计算器）、`palettes.rs`、`quick.rs`、`parametric.rs` |
| 主题 / 图标 | `theme.rs`、`icons.rs`（图标用代码画） |
| 界面文本 | `i18n/`（15 种语言 .tsv：ar cs de el es fr hu it ko pt_br ru sv tr uk zh）→ 见 `docs/localization.md` |
| GPU 画布 | `gpu.rs` |

---

## 9. Agent 接口（控制通道 / MCP / CLI）

三者在同一台引擎上，都能调到全部 444 条命令。

### 9.1 控制通道（驱动运行中的 GUI）

启动：`cadcraft --control 7979`（或 `CADCRAFT_CONTROL_PORT`）。

- 传输：**loopback TCP，JSON-lines**，一行请求一行回复。
- 鉴权：会话令牌写入 `%LOCALAPPDATA%\cadcraft-control-<port>.token`（Windows）/ 平台对应目录，请求必须带 `token` 字段。实测无 token 返回 `{"error":"unauthorized: ...","ok":false}`。
- 实现：`crates/ui-egui/src/control.rs`（方法）+ `apps/cadcraft/src/control_server.rs`（传输、限流：16 连接、64 队列、60s 回复超时）。

常用方法（`control.methods` 列全量）：

| 方法 | 作用 |
|---|---|
| `cmdline.input {text}` | 像用户一样在命令行键入一行 |
| `cmdline.script {text}` | 跑多行 .scr 风格脚本 |
| `cmdline.key {key}` | 回车 / Esc |
| `cmdline.state` | 当前提示符、关键词、历史 |
| `engine.execute {command, params}` | 用 JSON 调任意命令（不弹对话框） |
| `engine.commands` | 全部命令元数据 |
| `drawing.inspect {entities?, limit?}` | 绘图摘要与实体几何 |
| `ui.inspect` / `ui.elements` | 视图状态、可见控件与 egui id |
| `ui.screenshot` / `ui.render` | 截图 / 渲染 |

协议全文：`docs/control-protocol.md`。

最小可用请求：

```json
{"id":1,"method":"cmdline.input","params":{"text":"circle 0,0 25"},"token":"<令牌内容>"}
```

### 9.2 MCP

```sh
cadcraft-cli mcp                      # 无头会话（自带一个 Drawing）
cadcraft-cli mcp --connect 127.0.0.1:7979           # 桥接到运行中的 app
cadcraft-cli mcp --connect 127.0.0.1:7979 --lazy    # 首次调用才连接
```

实现：`crates/mcp/src/`（`server.rs` 传输、`tools.rs` 工具集、`backend.rs` 后端抽象、`control_token.rs` 令牌读取）。详见 `docs/mcp.md`。

### 9.3 CLI

```sh
cadcraft-cli info <file>                 # JSON 摘要
cadcraft-cli convert <in> <out>          # 格式由扩展名决定：dxf dwg dwt svg png pdf
cadcraft-cli run --script x.scr --export out.png
cadcraft-cli commands                    # 命令目录 JSON
cadcraft-cli sample <bracket|floorplan> <out>
cadcraft-cli perf [N|file]
```

参数定义：`apps/cadcraft-cli/src/args.rs`；实现：`commands.rs` / `convert.rs` / `run.rs` / `info.rs` / `mcp.rs`。详见 `docs/cli.md`。

---

## 10. 三层地图：从功能域找代码

| 功能域 | 引擎（L4） | 渲染（L2） | I/O（L3） | UI（L5） |
|---|---|---|---|---|
| 绘制 | `cmd/draw.rs`, `cmd/draw2.rs`, `cmd/curves.rs` | `draw.rs`, `linetype.rs` | — | `canvas/draw.rs` |
| 修改 | `cmd/modify.rs`, `cmd/modify2.rs`, `cmd/trimextend.rs`, `cmd/overkill.rs` | — | — | `canvas/grips.rs`, `grips.rs` |
| 标注 | `cmd/annotate.rs`, `cmd/annotate_*.rs`, `cmd/table.rs` | `dim/`, `dim_draw.rs`, `table.rs`, `tolerance.rs` | `dxf_read/text.rs` | `dyninput.rs` |
| 填充 | `cmd/hatch.rs` | `hatch.rs`, `fill.rs` | `dxf_read/hatch.rs` | `hatchdlg.rs` |
| 块 | `cmd/blocks.rs`, `blockedit.rs` | `blocks.rs` | `dxf_write/blocks.rs` | `bedit.rs` |
| 图层/属性 | `cmd/layer.rs`, `cmd/props.rs` | `props.rs`, `plotstyle.rs` | `dxf_read/tables.rs` | `layers.rs`, `managers.rs` |
| 布局/出图 | `cmd/layout.rs`, `cmd/plotters.rs` | `paper.rs`, `viewports.rs` | `pdf.rs`, `plotter.rs` | `vpscale.rs` |
| 捕捉/选择 | `snap/`, `select.rs` | — | — | `canvas/pick.rs`, `cycle.rs` |
| 约束 | `cmd/constraints.rs`, `crates/constraints/` | — | `dxf_read/dimassoc.rs` | `parametric.rs` |
| LISP | `lisp/`, `cmd/lisp.rs` | — | — | — |
| 视图/导航 | `cmd/view.rs`, `view.rs` | — | — | `viewcube.rs`, `canvas/viewport.rs` |

---

## 11. 加一个功能的完整检查清单

改完代码后按顺序自检（大部分由 `cargo xtask ci` 覆盖）：

1. `cargo xtask layers` —— 没引入越层依赖。
2. `cargo xtask ci` —— 格式、clippy（`cognitive_complexity`、`too_many_arguments`、`wildcard_imports` 是 deny）、测试。
3. 命令是否出现在 `cadcraft-cli commands` 里，`enabled` 逻辑是否正确。
4. 菜单项是否出现在 `menus.rs` 的路径下。
5. 若加实体：6 处分发点 + 渲染 + DXF 读写 + 往返测试（读进来再写出去要等价）。
6. 若改渲染：屏幕、PNG、PDF、SVG 四条路径都看一眼（共用 DisplayList，但格式各有权重/裁剪差异）。
7. 若加界面文本：进 `i18n/`，否则会漏翻译。
8. 撤销/重做是否正常（复制新实体后 `doc_epoch` 与 R-tree 是否更新）。

---

## 12. 硬约束（改代码前必读）

| 约束 | 内容 | 违反后果 |
|---|---|---|
| 无 `unsafe` | 所有生产 crate `forbid(unsafe_code)` | 编译失败 |
| 无 panic | `unwrap/expect/panic!/todo!/unimplemented!/unreachable!` 全部 deny | clippy 失败 |
| 分层 | 见 §1 与 `xtask/src/layers.rs` | `cargo xtask layers` 失败 |
| 全命令化 | 任何用户可见动作都要是 `CommandSpec` | 菜单/脚本/MCP/控制通道不一致 |
| JSON 不弹窗 | `run` 路径永远不打开对话框 | 无头/agent 调用会挂住 |
| clean-room | 不得查阅或复制 AutoCAD 反编译产物 | 法律问题，见 `AGENTS.md` |
| 输入上限 | DXF tag 数、DWG 尺寸、填充段数都有上限 | 恶意输入可耗尽内存 |

`AGENTS.md` 是给 agent 的规则原文，改代码前应读一遍。

---

## 13. 构建与运行

```sh
# 需要 Rust >= 1.95
cargo build --release -p cadcraft -p cadcraft-cli     # 实测约 5 分钟
./target/release/cadcraft --control 7979 --sample     # 桌面 + 控制端口
./target/release/cadcraft-cli commands                # 无头

cargo xtask layers      # 分层检查
cargo xtask ci          # 完整检查
cargo xtask stats       # 代码量统计
cargo xtask parity      # 与 AutoCAD 的对齐度
```

WASM：`cargo install trunk` + `cd apps/cadcraft-web && trunk serve`（需 `wasm32-unknown-unknown` target；本项目不提供 DWG）。

日志：`%APPDATA%\CADCraft\logs\cadcraft.log`（Windows），`RUST_LOG` 控制级别。

---

## 14. 现有文档索引

| 文档 | 内容 |
|---|---|
| `AGENTS.md` | 给 agent 的硬性规则（分层、永不崩溃、全命令化、clean-room） |
| `docs/ui-development-rules.md` | **UI 开发规范**：令牌、字号、图标 24×24 三色语义、薄 UI 铁律、新增面板流程 |
| `docs/architecture.md` | 旧版架构说明（2026-10-10，体量与命令数已过时，概念部分仍有效） |
| `docs/control-protocol.md` | 控制通道完整协议 |
| `docs/mcp.md` | MCP 服务器 |
| `docs/cli.md` | CLI 全部子命令 |
| `docs/file-format-parity.md` | DXF/DWG 读写覆盖度与缺口 |
| `docs/geometry-parity.md` | 几何功能对齐度 |
| `docs/ui-parity.md` / `target-app-parity.md` | UI 与 AutoCAD 的对齐度 |
| `docs/parity-checklist.md` / `gaps.md` | 缺口清单 |
| `docs/autolisp.md` | LISP 支持范围 |
| `docs/customization.md` | 自定义项、别名、系统变量 |
| `docs/plot-styles.md` / `plotters.md` | 打印样式与绘图仪配置 |
| `docs/localization.md` | 界面翻译机制 |
| `ROADMAP.md` | 路线图 |

---

## 15. 规模参考（实测 2026-10-28）

| crate | 文件 | 行数 | 层 |
|---|---:|---:|---|
| `engine` | 216 | 82,025 | L4 |
| `ui-egui` | 68 | 27,394 | L5 |
| `io` | 35 | 15,495 | L3 |
| `doc` | 34 | 10,820 | L1 |
| `render` | 33 | 8,858 | L2 |
| `geom` | 14 | 5,772 | L0 |
| `constraints` | 9 | 4,518 | L2 |
| `fonts` | 9 | 4,554 | L2 |
| `cadcraft` (app) | 12 | 3,347 | — |
| `cadcraft-cli` | 12 | 1,818 | — |
| `mcp` | 7 | 1,421 | L5 |
| `xtask` | 7 | 1,203 | — |
| `dxf` | 3 | 1,108 | L0 |
| `dwg` | 1 | 914 | L0 |
| `web` | 4 | 672 | — |
| `color` | 1 | 311 | L0 |
| **合计** | **465** | **约 154,000** | |

命令 444 条（264 条交互式），实体 29 种，UI-only 命令 58 条。

**测试代码在 `src/` 之外**：上面的行数只算 `*/src/`。另有约 **350 个测试文件**在 `crates/*/tests/`，其中 `crates/engine/tests/it/` 有 148 个文件（集成测试的主战场），`crates/io/tests/it/` 64 个，`crates/ui-egui/tests/it/` 40 个。全仓 `.rs` 文件合计约 **817** 个。
