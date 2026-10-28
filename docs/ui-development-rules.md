# CADCraft UI 开发规范

> 新增或修改任何界面元素前必读。本文从**代码实测**提取（2026-10-28，`main` @ `5654240`），
> 不是设计意图，而是这个仓库**当前实际遵守**的规则。
> 配套文档：[development-map.md](development-map.md)（改哪里，含来源与分叉关系）、[ui-parity.md](ui-parity.md)（与 AutoCAD 的对齐度）。
>
> **代码出处**：本规范描述的是 [`LE-YII/cadcraft-leyii`](https://github.com/LE-YII/cadcraft-leyii)，
> 从上游 [`storytold/cadcraft`](https://github.com/storytold/cadcraft) 的 `main` 分支
> 基点 `5654240`（0.13.0，2026-10-27）独立出来的副本，代码与该基点完全一致。
> 文中行号以该基点为准；上游继续演进后行号会漂移。

---

## 0. 一句话总则

> **UI 是薄的，颜色来自令牌，图标用代码画，动作走命令。**

任何新增界面都必须满足这四条，否则视为不合规（后文逐条展开）。

| # | 铁律 | 违反后果 |
|---|---|---|
| 1 | **UI 薄**：面板只读引擎状态，动作一律走 `app.run()` / `app.start()` / `app.cmdline()` | 逻辑散落进 UI 层，`cargo xtask layers` 的架构意图被破坏；其他入口（CLI/MCP/控制通道）拿不到该功能 |
| 2 | **颜色只从 `theme::Tokens` 取** | 硬编码色值在另一套主题下不可读；亮/暗主题、自定义画布背景都会失效 |
| 3 | **图标一律代码绘制**（`icons.rs` 的 `Pen`） | 引入外部图标 = 违反 AGENTS.md 最严重的一条（素材版权），`cargo xtask assets` 会拦 |
| 4 | **用户可见动作必须先是 `CommandSpec`** | 该动作无法被脚本、CLI、MCP、agent 调用 |

---

## 1. 主题令牌：唯一的颜色来源

位置：`crates/ui-egui/src/theme.rs`。两套常量 `Tokens::DARK`（:130）/ `Tokens::LIGHT`（:179），`Tokens::get()` 返回当前生效值。

### 1.1 硬编码颜色是违规

```rust
// ✗ 违规：另一套主题下会不可读
ui.painter().rect_filled(rect, 4.0, egui::Color32::from_rgb(0x3c, 0x44, 0x52));

// ✓ 正确
let t = crate::theme::Tokens::get();
ui.painter().rect_filled(rect, 4.0, t.panel);
```

### 1.2 完整令牌表（44 个）

**外框与面板**

| 令牌 | 用途 |
|---|---|
| `chrome` | 窗口外框、窗口背景 |
| `chrome_dark` | 更深一层的外框（分隔区、faint 背景） |
| `panel` | 停靠面板背景 |
| `tab_active` | 活动标签页、选中态按钮底色 |
| `control` / `control_hover` | 控件常态 / 悬停底色 |
| `border` | 所有边框线 |
| `field` | 输入框、下拉框底色 |
| `list_bg` / `list_row` | 列表底色 / 列表行交替色 |

**文字**

| 令牌 | 用途 |
|---|---|
| `text` | 主文字（全局 `override_text_color`） |
| `text_dim` | 次要文字、说明 |
| `text_faint` | 最弱提示、占位符 |

**画布（绘图区）**

| 令牌 | 用途 |
|---|---|
| `canvas` | 模型空间背景 |
| `grid_minor` / `grid_major` | 网格线 |
| `axis_x` / `axis_y` | UCS 轴（红/绿） |
| `canvas_ink` | 画布上的 UI 线条 |
| `crosshair` | 十字光标（按背景亮度自动反色） |
| `paper` | 图纸空间背景（白） |

**语义色（亮暗主题共用）**

| 令牌 | 用途 |
|---|---|
| `accent` | 强调色（活动控件、焦点框） |
| `icon` / `icon_accent` / `icon_point` | 图标基色 / 新建几何 / 拾取点 |
| `selection` / `hover` | 选中高亮 / 悬停高亮 |
| `grip` / `grip_hot` / `grip_dyn` | 夹点 / 热夹点 / 动态夹点 |
| `snap` | 捕捉标记（绿） |
| `window_stroke` / `crossing_stroke` | 窗选（蓝）/ 交叉选（绿）框 |
| `warn` | 警告文字 |
| `toggle_on` | 开关打开态 |
| `select_bg` | 文本选中背景 |
| `compare_this` / `compare_other` / `compare_area` | 图纸比较：本图/他图/差异区 |

**命令行**

| 令牌 | 用途 |
|---|---|
| `cmd_bg` | 命令行背景（半透明） |
| `cmd_border` | 命令行边框 |
| `cmd_history` | 历史区背景 |
| `cmd_keyword` / `cmd_keyword_hover` | `[关键词]` 文字 / 悬停底色 |

### 1.3 亮色主题的继承规则

`Tokens::LIGHT` 末尾用 `..Tokens::DARK` 继承**画布相关色**（canvas、grid、axes、selection、grips、snap、window/crossing stroke 等）。
含义：**绘图区在两种主题下外观一致**，只有外框和文字反色。新增画布类令牌时，通常也应让它继承，不要在两套里各写一遍。

### 1.4 自定义画布背景

用户可在 Options ▸ Display 改绘图区颜色。此时不走 `Tokens::DARK/LIGHT`，而是 `Tokens::with_model_background(bg)` 重算：
网格用 `mix(bg, ink, 0.05)` / `0.11`，轴用 30% 混合，十字光标按亮度反转。

**新增任何"画在画布上的"颜色，必须经由 `with_model_background` 参与重算**，否则用户换背景后会看不见。

---

## 2. 全局样式：新增控件自动继承

位置：`crates/ui-egui/src/theme.rs` 的 `apply()`（:720）。

```rust
s.spacing.item_spacing = egui::vec2(6.0, 4.0);      // 控件间距
s.spacing.button_padding = egui::vec2(6.0, 3.0);    // 按钮内边距
s.spacing.interact_size.y = 20.0;                   // 控件行高
```

**这三行决定了整个应用面板的紧凑程度**。新增面板只要用标准 egui 控件，就自动符合；**不要**在自己的面板里改这些全局值。

例外情况（实测存在的局部覆盖）：列表类面板为了做无缝行，会临时设 `item_spacing = vec2(0.0, 0.0)`（`layers.rs:102`、`palettes.rs:185`），行内再设 `vec2(6.0, 4.0)` 恢复标准节奏（`layers.rs:123`）。这是允许的局部手法，但要**在作用域内改、用完即弃**。

### 2.1 排版

| 用途 | 函数 | 字号 |
|---|---|---|
| 正文、按钮 | `theme::body()` | 12.5 |
| 次要信息 | `theme::small()` | 11.5 |
| 命令行、等宽 | `theme::mono()` | 12.0 |

三者已注册为 egui 的 `TextStyle::Body` / `Button` / `Small` / `Monospace`。**不要直接写 `FontId::new(13.0, ...)`**，用这三个函数。

### 2.2 圆角与阴影

| 元素 | 值 | 来源 |
|---|---|---|
| 窗口圆角 | 6 | `window_corner_radius` |
| 菜单圆角 | 5 | `menu_corner_radius` |
| 图标按钮圆角 | 3 | `icons::button` 的 `IconButtonStyle` |
| 弹出阴影 | offset `[0,4]`，blur 12，暗色 alpha 90 / 亮色 40 | `popup_shadow` |
| 边框线宽 | 1.0 | `window_stroke` |

---

## 3. 图标：24×24 网格 + 三色语义

位置：`crates/ui-egui/src/icons.rs`（1071 行，**139 个图标**）。文件头即规范：

> Icons are line drawings on a 24×24 design grid: light strokes for existing geometry,
> blue for the geometry a command creates and orange dots for picked points.

### 3.1 三色语义（核心视觉语言）

| 颜色 | 令牌 | 含义 |
|---|---|---|
| 浅色描边 | `t.icon` | **既有几何**（已存在的线、轮廓、边框） |
| 蓝色描边 | `t.icon_accent` | **该命令新建的几何**（新画的线、结果圆） |
| 橙色实心点 | `t.icon_point` | **用户拾取的点**（单击位置、端点） |

这条规则让图标"自解释"：看图就知道命令是干什么的。新增图标必须遵守。

示例（`Icon::Circle`）：蓝圈 + 蓝半径线 + 橙色圆心点。

### 3.2 绘制原语

`Pen` 结构体提供（坐标以 24×24 网格为单位，自动按实际尺寸缩放）：

| 方法 | 作用 |
|---|---|
| `at(x, y)` | 网格坐标 → 屏幕坐标 |
| `l(x1,y1,x2,y2)` | 基色线段 |
| `la(x1,y1,x2,y2)` | 强调色（蓝）线段 |
| `poly(&[(x,y); N], closed, color)` | 折线/多边形 |
| `c(x,y,r,color)` | 圆（描边） |
| `fill_c(x,y,r,color)` | 圆（填充） |
| `arc(x,y,r,a0,a1,color)` | 圆弧，角度制，屏幕逆时针为正 |
| `rect(x,y,w,h,color)` | 矩形（描边） |
| `fill_rect(x,y,w,h,color)` | 矩形（填充） |
| `dot(x,y)` | 橙色拾取点（半径固定 1.6 网格单位） |
| `tri([(x,y);3], color)` | 实心三角形 |
| `text(x,y,s,size,color)` | 文字（仅用于 `?` 之类极简符号） |

### 3.3 尺寸与描边

```rust
// paint() 里：描边宽度按图标尺寸自适应
w: (rect.width() / 16.0).clamp(1.0, 1.6)
// 绘制区域向内收缩 8%
rect.shrink(size * 0.08)
// 禁用态整体压暗 40%
alpha = |c| if dim { c.gamma_multiply(0.4) } else { c }
```

### 3.4 新增图标的三步

1. 在 `enum Icon`（:12）加变体。
2. 在合适的分类函数里加 `match` 分支。分类函数共 10 个：
   `paint_file_view` / `paint_document_tools` / `paint_draw_tools` / `paint_edit_tools` /
   `paint_dimensions` / `paint_block_tools` / `paint_layer_tools` / `paint_display_toggles` /
   `paint_navigation_controls` / `paint_constraints`。
3. 用 `icons::button(ui, Icon::Xxx, size, "tooltip", selected)` 挂到界面。

> 注意：`match` 有 `_ => {}` 兜底，**漏写分支不会编译报错，只会画不出东西**。加完图标务必实际看一眼（`ui.screenshot`）。

### 3.5 严禁

- 禁止引入任何图片文件、SVG、字体图标作为 UI 图标（AGENTS.md 第 26 条，`cargo xtask assets` 强制）。
- 禁止模仿或复制 Autodesk/Adobe/Avid 的图标图形。
- 禁止硬编码图标色，必须走 `t.icon` / `t.icon_accent` / `t.icon_point`。

### 3.6 按钮样式（实测值）

```rust
normal:   透明填充，无描边
hovered:  t.control_hover.gamma_multiply(0.6)
selected: t.tab_active
corner_radius: 3
focus_stroke: 1.0 px, t.accent
```

---

## 4. 薄 UI：动作的唯一通道

位置：`crates/ui-egui/src/lib.rs` 的 `CadApp`。

面板**不能**自己改图形数据，只能调这三个：

| 方法 | 位置 | 用途 |
|---|---|---|
| `app.run(id, params)` | `lib.rs:372` | 用 JSON 参数跑命令（不弹对话框） |
| `app.start(name)` | `lib.rs:391` | 像用户键入一样启动命令（有提示就进入交互） |
| `app.cmdline(text)` | `lib.rs:402` | 提交一整行命令行文本 |

```rust
// ✗ 违规：UI 直接操作绘图数据
app.session.state_mut()?.drawing.add_entity(...);

// ✓ 正确
app.run("line", json!({ "points": [[0,0],[10,0]] }))?;
```

理由不只是分层洁癖：这三条路径同时被菜单、工具栏、Tool Sets、脚本、CLI、控制通道、MCP 使用。绕过它们，该功能就只存在于鼠标点击，agent 和脚本都调不到。

### 4.1 UI-only 命令

纯界面的动作（开对话框、切面板）不进引擎，放 `menus.rs:17` 的 `UI_COMMANDS`：

```rust
pub const UI_COMMANDS: &[(&str, &str, &[&str], Option<&str>)] = &[
    ("ui.dock", "Arrange Panel", &[], None),
    ("ui.dock.reset", "Reset Panel Layout", &["Window", "Reset Panel Layout"], None),
    // ...
];
```

实测 58 条。分发在 `menus::run_ui_command()`，`run` / `start` / `cmdline` 都会先查它。

**判断标准**：能在无头环境有意义地执行 → 引擎命令；必须有人看着才能做 → UI-only。

### 4.2 位置要求

这条同时是规则也是约束：`UI_COMMANDS` 来自 AGENTS.md 第 29 条 —— UI-only 命令**只**放 `crates/ui-egui/src/menus.rs`，不要另起炉灶。

---

## 5. 菜单与快捷键

位置：`crates/ui-egui/src/menus.rs`。

顶层菜单顺序固定（`MENUS`，`menus.rs:9`）：

```
File  Edit  View  Insert  Format  Tools  Draw  Dimension  Modify  Window  Help
```

- 引擎命令的菜单位置由 `CommandSpec.menu` 决定，如 `&["Draw", "Circle", "Center, Radius"]`，三级即子菜单。
- `menu` 为空 = 不出现在菜单里（仍可命令行调用）。
- macOS 原生菜单由同一棵树生成，**不要**为 macOS 单独写菜单代码。
- 快捷键在 `CommandSpec.shortcut`，格式如 `"Cmd+O"`。`Cmd` 在 Windows 上映射为 `Ctrl`。

新增菜单项 = 给命令加 `CommandSpec`，不要在菜单代码里手写 UI。

---

## 6. 面板结构

| 文件 | 职责 |
|---|---|
| `chrome.rs` | 标题栏、**工具栏**（`TOOLBAR` 常量：分组的 `(Icon, tooltip, command_id, shortcut)`）、文件标签、状态栏、起始页 |
| `docking.rs` | 面板停靠布局（447 行） |
| `panel_state.rs` | 面板可见性/尺寸持久化 |
| `dialogs.rs` | 模态对话框 |
| `managers.rs` | 管理器类面板（`managers/battman.rs` 块属性、`managers/named_vports.rs` 命名视口） |
| `palettes/` | 面板实现（`patterns.rs` 填充图案、`quickcalc.rs` 快速计算器） |
| `palettes.rs` | 面板注册与调度 |
| `layers.rs` | 图层面板与图层属性管理器 |
| `canvas/` | 绘图区（14 个文件：`pick.rs` 拾取、`grid.rs` 网格、`grips.rs` 夹点、`cursor.rs` 光标、`cycle.rs` 重叠循环、`rebuild.rs` 重建时机、`viewport.rs` 视口、`draw.rs` 叠加层绘制、`dyn_boxes.rs` 动态框、`blockedit.rs`、`compare.rs`、`list.rs`、`widgets.rs`） |

### 6.1 工具栏按钮的定义方式

`chrome.rs`（`TOOLBAR`，:12）是纯声明式常量，每项 `(图标, 提示文字, 命令 id, 快捷键)`。加按钮只需加一条，**不需要写点击逻辑** —— 点击即 `run(command_id)`。

---

## 7. 文本：必须可翻译

位置：`crates/ui-egui/src/i18n/`（15 种语言 `.tsv`：ar cs de el es fr hu it ko pt_br ru sv tr uk zh）。

- **英文原文即 key**：代码里写英文，显示时查表替换。
- 界面上一律 `crate::i18n::t("English text")`，禁止直接显示裸字符串。
- 新增文本要在 `.tsv` 加行；不加不会崩，但该语言下显示英文。
- 命令 id、绘图数据、自动化接口**不翻译**（保持稳定标识）。
- 加一门语言：加 `.tsv` + `LANGUAGES` 一行 + `Preference` 变体。详见 `docs/localization.md`。

---

## 8. 新增一个面板的完整流程

以"新增一个 X 管理器面板"为例：

1. **先问是不是命令**。面板里的每个动作都应是引擎命令（或 UI-only）。先把命令写好并注册到 `command_specs()`。
2. **建面板文件**：`crates/ui-egui/src/managers/xmanager.rs`（或 `palettes/`，视复杂度）。
3. **取令牌**：函数开头 `let t = crate::theme::Tokens::get();`，之后所有颜色用 `t.xxx`。
4. **用标准控件**：不要改全局 `spacing`；行内节奏用默认的 6×4。
5. **接动作**：`app.run("xcmd", json!({...}))`。
6. **文本进 i18n**：所有可见文字包 `i18n::t(...)`。
7. **注册到停靠系统**：`palettes.rs` / `docking.rs` / `panel_state.rs`。
8. **加菜单入口**：需要的话在 `UI_COMMANDS` 加一条开面板的 UI-only 命令。
9. **验证**：
   - 亮色 + 暗色主题各看一眼（`ui.screenshot`）。
   - 改自定义画布背景再看一眼（若面板画在画布上）。
   - `cargo xtask ci`（含 `assets` 与 `layers` 检查）。

---

## 9. 常见违规与正确写法

| 违规 | 正确 |
|---|---|
| `Color32::from_rgb(0x4a, 0x8f, 0xff)` | `Tokens::get().selection` |
| `FontId::new(14.0, Proportional)` | `theme::body()` / `small()` / `mono()` |
| `ui.spacing_mut().item_spacing = vec2(10.0, 8.0)` 在面板顶层 | 用默认 6×4；只有列表行内部临时覆盖 |
| 面板里 `drawing.add_entity(...)` | `app.run("mycmd", json!(...))` |
| 贴一个 PNG/SVG 当图标 | 在 `icons.rs` 用 `Pen` 画 |
| 图标里用绿色表示新几何 | 蓝 = 新建，橙 = 拾取，浅 = 既有 |
| 菜单里写 `if clicked { do_something() }` | 加 `CommandSpec`，菜单自动生成 |
| 直接显示 `"Layer Properties"` | `i18n::t("Layer Properties")` |
| 只测暗色主题 | 亮暗两套 + 自定义画布背景都要看 |

---

## 10. 验证命令

```sh
cargo xtask ci        # fmt + clippy + tests + assets + layers + wasm
cargo xtask layers    # 分层（UI 不得被低层依赖）
cargo xtask assets    # 素材合规（新增图片文件会被拦）

# 看实际效果（桌面版运行中，--control 端口）
# 控制通道发 {"id":1,"method":"ui.screenshot","params":{...}}
```

AGENTS.md 第 44 条明确要求：**做 UI 改动必须实际看结果**（截图或 `ui.render`），不要凭想象交付。

---

## 附：本规范的事实来源

| 规范项 | 来源文件 | 核实方式 |
|---|---|---|
| 44 个令牌及色值 | `crates/ui-egui/src/theme.rs:130-206`（DARK :130、LIGHT :179） | 直接读取常量 + 字段计数 |
| 间距 6×4 / 内边距 6×3 / 行高 20 | `theme.rs:728-730` | 直接读取 |
| 字号 12.5 / 11.5 / 12.0 | `theme.rs:300-308` | 直接读取 |
| 圆角 6 / 5、阴影参数 | `theme.rs:711-713`；图标按钮圆角 3 见 `icons.rs` | 直接读取 |
| 24×24 网格与三色语义 | `icons.rs:1-4` 文件头注释 | 直接读取 |
| 描边 `(w/16).clamp(1.0,1.6)`、暗化 0.4 | `icons.rs:230-231` | 直接读取 |
| 139 个图标 / 10 个分类函数 | `icons.rs` | 枚举计数 + grep |
| 58 条 UI-only 命令 | `menus.rs` `UI_COMMANDS` | 计数 |
| 薄 UI 三入口 | `lib.rs:372,391,402` | 直接读取 |
| 15 种 i18n 语言 | `i18n/*.tsv` | 目录列举 |
| UI 铁律原文 | `AGENTS.md:26,29,30,31,32,44` | 直接读取 |
