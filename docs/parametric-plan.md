# 参数化建筑平面：图片 → 参数 → 建筑图

> 状态：实现中。本文描述 CADCraft 的「语义建筑层」（parametric building layer），
> 与既有 DXF/DWG 实体模型并存：墙、门窗、轴线、空间是参数对象，绘图文件里是
> 由它们生成的普通实体。参考对象是建筑 CAD 插件的“绘制墙体”行为，不复制其代码或资源。

## 为什么分两层

光栅图片里只有像素，没有“墙”。直接把像素拟合成线段，只能得到双线，软件依旧不知道
那是墙。因此流程拆成两段：

```text
PNG/JPG ──① 识别──▶ BuildingPlan（轴线/墙/门窗/空间，带 ID 与参数）
                              │
                              └──② 求解──▶ 普通 CAD 实体（LINE/ARC/TEXT/…）
```

- **①图片转参数**：本地几何识别给出初稿（正交墙线、配对墙厚、轴线、比例尺），
  难判断的部分（异形、遮挡、房间用途）交给 agent：agent 看带网格和编号的截图，
  用 `plan.edit` 高层指令修正参数。
- **②参数转绘图**：墙体求解器把轴线 + 厚度 + 对齐方式展开成两侧墙面，门窗按
  沿墙距离切掉墙面线段并补门扇/窗线；轴线单独成层。门窗覆盖处的墙线自动消失，
  不需要手工修剪。

参数与生成实体分离，带来三个能力：改参数即可重画（改墙厚、移门）；空间可以被
agent 按 ID 读取；保存为私有 `.cfplan`（JSON）不依赖 DXF 里的代理对象。

## 数据模型

`BuildingPlan`（`crates/plan/src/model.rs`）：

| 类型 | 关键字段 | 说明 |
|---|---|---|
| `Meta` | `name`, `mm_per_pixel`, `origin`, `revision` | 比例尺与图纸原点 |
| `Axis` | `id` (`A1`), `a`, `b`, `label`, `bubble` | 轴线，直线段；墙默认落在轴线上 |
| `Wall` | `id` (`W1`), `axis`, `path`, `thickness`, `justify`, `height`, `openings` | 墙可沿轴线，也可独立折线 |
| `Opening` | `id` (`O1`), `kind` (`door`/`window`/`opening`), `at`（沿墙距离）, `width`, `sill`, `height`, `swing` | 门窗挂在墙上，参数化切洞 |
| `Space` | `id` (`S1`), `name`, `polygon`, `area`, `centroid`, `seed` | 封闭区域，自动打标 |
| `Label` | `id` (`T1`), `at`, `text`, `height` | 房间名/编号等可编辑文字 |

ID 稳定：删除不重排；新建取当前最大序号 +1。所有长度单位为毫米（图纸单位），
角度为度。

### 墙体求解

`Wall` 的路径是折线，每段用左右偏移生成两条墙面。折线内部转角用相邻偏移线求交
得到斜接点（miter）；开放端按 `justify`（左/中/右）平移端面。多段墙在同一节点
相接时按端点坐标合并，斜接取相邻墙段偏移线交点。

门窗沿墙按弧长定位：`at` 是洞口中心到墙起点的距离，`width` 是洞宽。求解时把
`[at-width/2, at+width/2]` 从墙面线段中减去，剩余区间成为独立线段；洞口两端补
墙厚方向的侧壁线。门补门扇线（按 `swing` 角度）与开启弧；窗补窗框线（默认三线）。

这一步输出 `Vec<Generated>`：`{ layer, kind: EntityKind }`，由引擎按图层写入
Drawing。图层固定为：

| 图层 | 内容 | 颜色 |
|---|---|---|
| `A-AXIS` | 轴线（点划线） | 红 |
| `A-WALL` | 墙面、墙端、洞口侧壁 | 白/青 |
| `A-DOOR` | 门扇与开启弧 | 黄 |
| `A-WINDOW` | 窗框线 | 青 |
| `A-SPACE` | 空间名与编号 | 绿 |
| `A-ANNO` | 尺寸、轴号 | 灰 |

### 空间识别

`space.rs` 在生成墙体的栅格掩膜上做连通域填充：内部自由像素为一个区域，边界用
Moore 邻域追踪，Douglas–Peucker 简化后得到多边形；面积用鞋带公式。这样即使墙线
有 1–2 个像素缺口，也能通过膨胀半径参数闭合。也支持 `seed` 点手工指定房间。

## 高层编辑语言（agent 的“汇编→高级语言”）

agent 不下发坐标，只下发带 ID 的对象操作。语法一行一条，`#` 起注释：

```text
W1 offset +120            # 墙 1 向法线正方向偏移 120
W2 move 0,+300            # 墙 2 整体平移
A3 extend start 400       # 轴线 3 起点延长 400
W4 trim to W1             # 墙 4 修剪到与墙 1 相交
O2 move +150              # 门 2 沿墙移动 150
O3 set width 900          # 门 3 宽改 900
O4 set swing 90           # 开启角
W5 split at 3000          # 在距起点 3000 处打断
W6 join W7                # 合并
S1 name 客厅              # 空间命名
W8 thickness 240          # 改墙厚
W9 reset                  # 恢复默认
```

解析器（`edit.rs`）把每条指令翻译成对 `BuildingPlan` 的确定性修改，返回
`{applied, rejected}`；拒绝项带原因和对象 ID，agent 可以据此重试。

## 识别（图片转参数初稿）

`raster.rs` 的本地管线，不依赖外部服务：

1. 解码 PNG/JPEG，灰度化，按长边缩放到 ≤ 2400 px，Otsu 阈值二值化。
2. 行/列扫描提取长暗线段（默认 ≥ 40 px），合并相邻行/列的同向线段。
3. 近似平行且间距在墙厚范围（默认 80–400 mm，按比例尺换算）的线段配对，得到
   墙中心线与厚度。
4. 共线中心线合并成轴线；交叉处打断，生成轴线网。
5. 正交化：与水平/垂直夹角 ≤ 3° 的线吸附到正交；其余保留并在报告中列出。

输出 `ImportReport`（识别到的墙数、轴线数、被丢弃的斜线数、建议比例尺）。图片
里的文字、家具、填充不参与识别，避免误判。

## 与 Agent 的接口

引擎命令（`engine/src/cmd/plan.rs`）：

| 命令 | 作用 |
|---|---|
| `plan.new` | 新建空参数平面 |
| `plan.import {path, mmPerPixel?, minWallLen?}` | 图片识别初稿，返回统计与初稿 |
| `plan.inspect {detail?}` | 读全部参数对象（ID、几何、参数、空间） |
| `plan.view {width?, grid?, labels?}` | 生成带网格/编号的 PNG 截图，供 agent 看 |
| `plan.edit {commands}` | 执行高层编辑指令 |
| `plan.space {auto?, seeds?}` | 空间重算/手工指定 |
| `plan.build {layers?, replace?}` | 参数展开为普通实体 |
| `plan.save/open {path}` | 私有 `.cfplan` |
| `plan.calibrate {p1, p2, distance}` | 用已知尺寸标定比例尺 |

MCP 工具同名转发；`plan.view` 直接返回图像内容块。agent 的循环是：看
`plan.view` → 判断 → `plan.edit` → 再看，直到 `plan.inspect` 与截图一致，最后
`plan.build` 出图。

## 分层与实现位置

| 层 | crate | 内容 |
|---|---|---|
| L2 | `cadcraft-plan` | 模型、墙体求解、识别、空间、DSL、私有格式、标注视图 |
| L4 | `cadcraft-engine` | `cmd/plan.rs` 命令，参数平面随文档保存 |
| L5 | `cadcraft-mcp` | 工具定义与转发 |
| L5 | `cadcraft-agent` | OpenAI 兼容端点的工具调用循环，宿主可复用 |
| 宿主 | `apps/cadcraft-cli` | `agent` 子命令（无头或连接桌面） |

`cadcraft-plan` 只依赖 `geom`、`doc`、`render`，不依赖 UI。

## 保存格式

`.cfplan` 是 UTF-8 JSON：`{schema, plan}`，schema 为 1；未知字段忽略，读取后
`revision` 递增。DXF/DWG 仍保存生成的普通实体，其他 CAD 可以打开；参数平面另存
`.cfplan`，两者用 `plan.build` 同步。

## CLI 用法

```bash
# 图片 → 参数（比例尺 25 mm/px），同时导出初稿截图与 DXF
cadcraft-cli plan import floor.png --mm-per-pixel 25     --plan plan.cfplan --view draft.png --drawing plan.dxf

# 按对象 ID 精调（可重复 -c，或用 --script 读文件）
cadcraft-cli plan edit plan.cfplan     -c "O1 add W1 window 2400 1500"     -c "O2 add W3 door 900 900"     -c "S1 name 客厅"     --output plan.cfplan

# 房间识别、看图、出图
cadcraft-cli plan spaces plan.cfplan --close-pixels 2 --output plan.cfplan
cadcraft-cli plan view plan.cfplan final.png --width 1600
cadcraft-cli plan build plan.cfplan -o plan.dxf
```

带模型时用内置 agent：

```bash
set CADCRAFT_AGENT_ENDPOINT=https://your-gateway/v1/chat/completions
set CADCRAFT_AGENT_MODEL=your-model
set CADCRAFT_AGENT_KEY=...
cadcraft-cli agent --image floor.png --mm-per-pixel 25     --plan plan.cfplan --view final.png --drawing plan.dxf --verbose

# 无模型时跑确定性部分（识别 + 房间 + 出图）
cadcraft-cli agent --image floor.png --draft-only --drawing plan.dxf
```

## 实现要点（与本文前面描述的对应）

- 墙体端部连接：`plan/src/network.rs` 把每段墙端延伸到相邻墙中心线的交点，
  这样从图上识别出的“十字相交”墙在出图时是干净的墙角，房间也能闭合。
- 识别断口：`plan/src/import.rs` 在行/列游程上桥接 ≤4 px 的断点（扫描噪点），
  真正的大门洞（≥1 m）不会被桥接。
- 墙体求解：`plan/src/build.rs` 用相邻偏移线求交做斜接，门窗按弧长切段，
  门画门扇 + 开启弧，窗画窗台线 + 中梃。
- 空间标注：`plan/src/view.rs` 在房间内用“离墙最远点”网格搜索放置文字，
  避免文字压在隔墙或轴线上。
- 参数随文档保存：`PlanState` 挂在 `DocState` 上，切换图纸即切换平面；
  `plan.build` 记录自己写入的 handle，重建时只替换自己写的那批实体。

## 边界

- 本地识别只处理正交墙；斜墙、弧墙由 agent 用 DSL 添加。
- 不识别图框、标注、家具、填充图案。
- 空间识别依赖墙体闭合；缺口大于膨胀半径时需要 agent 补墙。
- 参数与实体是两份数据，`plan.build` 是单向的（参数 → 实体）；实体上的手工修改
  不回写参数。
