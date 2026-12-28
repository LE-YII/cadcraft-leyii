# CADCraft 开发与验证流程

> 目标：让普通 UI 修改尽快出现可验证结果，
> 将发布验证与编辑过程分开。Agent 入口规则在 [AGENTS.md](../AGENTS.md)。

## 一次普通 UI 修改

1. 搜索控件文字或相关文件，读取附近实现；不重新巡检全仓。
2. 在已有模式内一次完成相关修改，保留令牌、i18n、命令和安全边界。
3. 需要看效果时直接 `cargo ui --sample`；不要先 check、再 test、
   再 release build、再 run，重复支付编译成本。
4. 行为修复运行一个相关测试 target 和过滤器；纯文字/排版优先复用现有测试。
5. 查看受影响界面，集中修正；若改动后需复核，最多再确认一轮。
6. 说明改动、验证、实际限制。无需自动提交、推送或刷新全部进度文档。

没有 UI 改动的文档/构建工具任务，不需要为了“遵守 UI 流程”启动应用或截图。

## 常用入口

```powershell
cargo ui --sample                      # dev 构建并启动桌面
cargo ui --sample --control 7979       # 同一 dev 版本，带控制接口
cargo ui-build                         # dev 桌面构建，不打开窗口
cargo ui-check                         # 编译检查；不会生成可运行 exe
cargo ui-it recovery_dialog::           # 指定集成测试区域
cargo ui-it tab_strip_menubar::
cargo test --locked -p cadcraft-ui-egui --test gpu gpu_origin_stability::  # GPU 测试与打开文件的字体目录变化隔离
cargo ui-test i18n::tests::              # 指定单元测试区域
cargo xtask test                        # 固定使用 libtest，不按 PATH 切换 nextest
cargo xtask ci                          # 完整锁定依赖与 Web 编译门禁
cargo fmt --all -- --check             # 格式检查，不编译
```

`cargo ui-*` 别名定义在 `.cargo/config.toml`；其余参数按 Cargo 规则追加。
测试里的 `-- --nocapture`、`-- --test-threads=1` 是测试 harness 参数，
不能加在桌面 run 别名后当作 Cargo 参数。

只改 docs 不编译；只需编译检查时用 check；需要启动则直接 run/build，
不把三个命令全部当成固定步骤。

## 按范围选择验证

| 范围 | 验证 | 不自动追加 |
|---|---|---|
| 文档 | 链接、路径、事实、diff | Rust 编译、UI 截图 |
| 单个控件文案/间距 | 相关构建或现有测试；可运行时看一次 | 全仓 tests/clippy、WASM、release |
| 行为 bug | 相关回归测试；对照实际交互 | 所有无关 UI 测试 |
| 共享主题/组件 | 受影响界面和主题的测试/查看 | 每个平台和全部导出 |
| 引擎/几何/约束 | 对应模块测试；相关 undo/约束/关联行为 | 无关前端检查 |
| DXF/DWG/I/O | 对应格式往返、异常输入及兼容测试 | 与改动无关的格式全量检查 |
| Cargo 依赖/分层 | `cargo xtask layers`、受影响构建 | 素材检查（无素材变化时） |
| 文件素材 | `cargo xtask assets` | WASM（无相关变化时） |
| 公共接口/目标 cfg/Web | 相关依赖及 `cargo xtask wasm` | 全平台打包 |
| 发布/大范围跨层变更 | `cargo xtask ci` | 自动 push/publish |

崩溃修复必须有针对性回归。绘图修改保留文件数据、撤销和关联一致性。
小改动可以少跑无关检查，不能省略直接证明其正确性的检查。
本矩阵替代旧文档里的“每次 UI 修改都运行完整 CI”。

## Windows 本地图纸抽测

在仓库根目录用 PowerShell 7.2+ 运行。首次指定样本目录，之后不带参数复跑上次抽样；
不需要把图纸或清单放入 Git。默认先增量构建 CLI；用 `-Cli` 可指定已构建的可执行文件。

```powershell
$test = './packaging/windows/test-drawings.ps1'
& $test -Roots 'D:\样图一','D:\样图二' -PerRoot 5
& $test -FailedOnly                 # 上次抽样中未通过常规往返的文件
& $test                             # 同一批全部复跑，核对输入哈希
& $test -RequireNative              # 另要求 DWG 原生同版往返和 LTSCALE 编辑验证
& $test -CI                         # 再串行运行 cargo xtask ci，完整日志写入 ci.log
```

按大小分层、SHA-256 去重；默认每张上限 32 MiB、超时 90 秒。仅对临时副本执行
`roundtrip --same-format`，不复制外部参照。这里的同格式指 DWG 转 DWG 或 DXF 转 DXF，
不保证同版本，也不等同于桌面快速保存。验证 `QSAVE` 时另取副本，编辑后核对文件头及
备份；早于 DWG 2000 的原图须另存新文件，不能覆盖。`Compatibility` 仅表示使用兼容路径且
往返比较未报差异，不代表原生编辑已通过。初读计数差异单独报告，不作为对象丢失的定论。
失败返回非零；控制台最多列十个重点问题。`%LOCALAPPDATA%\CADCraft-leyii\drawing-tests`
保存本地报告，`-Replay <results.csv>` 可复跑指定批次。CSV 有原始路径，明细可能含图纸内容，
勿对外上传。该抽测不能替代 `cargo xtask ci`、外部软件复核及打印和触屏实测。

### 固定回归集与对照

```powershell
& $test -Replay 'D:\本地测试\results.csv' -PinAs core-v1  # 仅首次建集；已有名字不可覆盖
& $test -Suite core-v1                            # 全量列出该集当前差异
& $test -Suite core-v1 -Compare                   # 检查相对基准的退步
& $test -Suite core-v1 -OnlyId '0003','0010'          # 仅复测指定编号（字符串）
```

基准在报告根目录的 `suites/<名称>`，只固定原路径、SHA-256、编号及检测数据，不复制原图。
改名、替换或删除原图后会报错，不另选文件凑数。`-Compare` 按文件检查初读及回读各类
丢失、新增、变化的计数是否增加，以及原生读取/编辑能力是否退步。`KnownDifferences` 是
已有差异，并非无损；相同数量但涉及不同对象仍需看明细。超时、打不开、保存或回读失败、
未写出记录、DWG 版本变化仍会失败。若基准当时超时等、没有可比指标，首次成功往返会标记为 `NeedsBaseline`，
需人工核对后建立新基准，不算通过。严格原生检查请另跑 `-RequireNative`。修复后核对
新报告，再用新名称固定更严格的基准；不要让日常测试自动覆盖它。

### Windows 大图看图压力测试

`./packaging/windows/test-view.ps1` 使用本机单独保留的只读样本 `view-0055-v1`，不是
`-PinAs` 创建的普通清单。图纸位于本机 `drawing-tests/suites/view-0055-v1/`，脚本核对清单和
图纸 SHA-256，缺失或不一致直接停止。不要提交图纸或上传本机报告。

测试串行构建 CLI 隔离解码进程和 `view_perf`，由桌面读取器读图，不执行保存。预热空窗口后，
在 1600 × 1000 的离屏 GPU 画布上按全图范围绘制，注入 32 帧单指平移和 32 帧双指缩放。
`view-*/view.txt` 记录读图、首帧、逐帧等待 GPU 完成的耗时、松手后细化、主测试进程峰值工作集
（不含解码子进程和独立显存）。对比时使用同一设备、构建和样本。数字不是屏幕帧率或实际触屏延迟；
仍须真机验收。该测试只验证操作和渲染，不代替往返、保存和外部参照测试。

测打开速度时，把首次打开和同进程再次打开分开记录。桌面读取器按文件内容逐字节比对，
只缓存最近一份符合条件的 DWG 转换结果，不缓存可编辑图纸，也不落盘。源文件上限为 48 MiB，
较大的中间 DXF（最多 384 MiB）分块压缩，原件、转换结果及原生记录合计不超过 128 MiB。
缓存命中仍会重新解析图纸；重启、文件内容变化或超限时仍需隔离转换。CLI 往返审计不走该缓存。

## 可重复的交付检查

- `rust-toolchain.toml` 固定开发工具链、Clippy 和 rustfmt，`Cargo.toml` 的 `rust-version`
  表示最低版本，两者用途不同。完整检查还需 `rustup target add wasm32-unknown-unknown`。
- `cargo xtask ci` 按序执行格式、严格 Clippy、测试、翻译报告、资产、分层和 WASM。
  检查使用锁定依赖。翻译缺口只报告，不阻塞。`cargo xtask wasm` 包含真实 `cadcraft-web`，
  不能用原生 `--all-targets` 代替；编译通过不等于验证了浏览器交互。
- `cargo xtask test` 固定使用 `cargo test`，先汇总各测试程序的失败，再在通过后运行 doctest。
  不因 PATH 中有 nextest 而切换。
  同一测试程序共享进程级钩子，不能因钩子冲突跳过断言。使用同一套夹具；需要不同
  接口的测试放入独立集成测试程序。Windows 上应覆盖文件占用、取消、恢复和只读保存。
  `xtask` 自身的测试放在 `xtask/src` 下作为单元测试；为它增加集成测试程序会令 Cargo
  在 Windows 上尝试覆盖正在执行 `ci` 的 `xtask.exe`。
- 为规避 MSVC 测试链接时 IO 对象的内部符号丢失，仅在 test 配置禁用 `cadcraft-io`
  的增量编译。更换工具链后，可用 `cargo test --locked -p cadcraft-engine --lib` 对照复核。
- 升级工具链或依赖时，单独审阅清单、锁文件、Git revision 和本地补丁的差异；
  共享库要一致更新，运行完整检查，区分平台故障与源码变化，不为普通功能修改顺带升级。

### 长期回归样本

- 文件往返优先复用 `crates/io/tests/it` 的 DXF/DWG 用例。新增问题用最小合法样本或
  测试生成数据重现，验证句柄、未知标签和已知转换损失。大型真实图纸不入库；需要时用
  `cargo xtask corpus DIR --out OUT` 对照报告，不能将“成功读回”解释为无损。
- 性能对照用 `cargo run --locked -p cadcraft-cli -- perf 10000`。固定机器、工具链、
  构建配置和实体数量，预热后取三次中位数，比较显示列表、选择、捕捉和 DXF 读写；
  先核对命中数和实体数，再分析时间。基准数据单独记载，不使用跨机器绝对耗时阻断 CI。

### 本机性能快照（2026-12-19）

Windows x86_64 MSVC，Ryzen 5 7600，Rust 1.96.1；`10910f0b` 上的维护工作区。
使用 `cargo xtask ci` 测试构建产出的 `target/debug/cadcraft-cli.exe perf 10000`，
独立进程预热一次后再测三次。此表是相同配置的回归参考，不是发布版性能承诺。

| 操作 | 中位数（ms） | 核对项 |
|---|---:|---|
| 合成图纸 | 4.29 | 10,000 实体 |
| 建显示列表 | 3.66 | 20,978 图元，93,872 线段 |
| 首次点选（含索引） | 4.98 | 未命中 |
| 点选 1,000 次 | 0.79 | 命中 20 次 |
| 单次编辑后点选 | 1.25 | 增量重建索引 |
| 窗口/交叉选择 20 次 | 0.52 | 累计选中 1,844 个 |
| 栏选 | 2.24 | 选中 70 个 |
| 捕捉 1,000 次 | 1.19 | 命中 19 次 |
| DXF 写入 / 读回 | 28.55 / 32.10 | 约 2.3 MB，读回 10,000 实体 |

## 为什么原流程慢，改了什么

| 原因 | 当前处理 |
|---|---|
| 默认示例都是 release，opt-level 3 + thin LTO | 普通修改默认 dev；release 留给发布或性能验证 |
| dev 对整个 UI crate 也做 opt-level 1 优化 | `cadcraft-ui-egui`、桌面壳设为 0；引擎/渲染仍为 1，第三方依赖仍为 2 |
| 每次小改动必须 fmt + 全仓 all-target clippy + 全仓 tests + i18n + assets + layers + WASM | 按上表选择；完整门禁保留为独立入口 |
| AGENTS.md / CLAUDE.md 两份完整规则 | 只有 AGENTS.md 为规则源，CLAUDE.md 仅链接 |
| 开始任务需读不存在的 plan/craftrules | 改为可选参考，直接用仓库内开发地图 |
| 强制对照 AutoCAD 截图、每次检查全部主题/背景 | 只检查受影响界面；共享样式/画布变化再增加对应检查 |
| UI 布局细节也被误解为必须注册命令 | 业务动作/复用 UI 动作/局部控件状态区分清楚 |
| 本地 spacing/字号全被当成违规 | 允许有作用域的局部排版，禁止的是无关的全局改动 |
| 每次完成一小段就 commit/push 并更新整套进度表 | 仅用户要求才提交/推送；只更新受影响文档 |
| 移动 checkout 后工具仍嵌入旧绝对路径 | xtask 优先从调用目录找当前 workspace；贡献者 build script 读取 Cargo 运行时目录 |

这些是迭代开销的来源；没有证据把每次延迟都归因于某一条规则。
UI 库自身仍是一个包含大量模块的 crate，改一处也要重新编译该 crate；
没有引入复杂的热重载或未经测量的大规模拆库。

## 缓存与测试注意事项

### 本地编译对比（2026-10-28，单次样本）

同一份 UI 源码、Rust 1.96.1 / Windows MSVC、同一 target，分别强制编译 UI 库。
两个命令都附加相同的 `-C metadata=cadcraft-ui-workflow-bench`，避免把
“Cargo 发现没有改动、直接复用输出”误算成编译提速。Cargo timing 结果：

| 配置 | UI 库编译单元 | 命令总耗时 |
|---|---:|---:|
| 原 dev UI opt-level 1 | 23.00 秒 | 27.97 秒 |
| 当前 dev UI opt-level 0 | 7.02 秒 | 7.55 秒 |

UI 编译单元这一样本减少约 69.5%。第一次命令还包含少量依赖/build-script 工作，
因此优先比较 UI 单元，不把总耗时差异全部归因于 opt-level。
这是库编译，不含桌面最终链接、窗口启动、测试执行或整套 CI；不承诺每次修改都同样快。
release 配置未变。首次 dev 桌面构建包含依赖补建，耗时 43.79 秒，不能用来代表热修改。

复现只在诊断编译速度时需要，不是日常步骤：

```powershell
cargo rustc --offline -p cadcraft-ui-egui --lib --timings --config 'profile.dev.package.cadcraft-ui-egui.opt-level=1' -- -C metadata=cadcraft-ui-workflow-bench
cargo rustc --offline -p cadcraft-ui-egui --lib --timings -- -C metadata=cadcraft-ui-workflow-bench
```

Cargo 的本地报告在 `target/cargo-timings/`；缓存目录不提交。

### 保持缓存可复用

- 保持在同一 checkout、同一默认 target、同一 dev 配置迭代；
  不为一个按钮清理缓存、重建新 target 或修改全局 RUSTFLAGS。
- 首次切换优化配置、feature 组合或移动目录可能重建部分包；
  不要把冷缓存整次时间当成单次热修改时间。
- 普通构建和测试可能因 dev-dependencies/features 产生不同依赖图。
  优先选一个真正相关的 test target，避免来回编译全部组合。
- Cargo 在同一 target 内串行锁定构建；同时运行多条 cargo 命令通常只是在排队。
  文档阅读/编辑可以与单个构建并行；独立并发构建才考虑独立 target。
- `cargo xtask stats` 的测试数量是源码标记计数，不是通过数。
- `cargo xtask i18n` 是完整流程里的跨 workspace 报告。
  普通中文修改可直接运行：
  `cargo ui-test i18n::tests::translation_gaps -- --ignored --exact --nocapture`。
- `ui.render` 和 CLI 导出验证图纸渲染；应用界面需要
  `ui.screenshot`、实际窗口观察或相关 egui headless 测试。

## 移动工作副本与 Git

用 `git rev-parse --show-toplevel` 和 `git remote -v` 确认当前目录和远端，
不假定路径、相邻裸仓库或镜像配置。日常开发不运行 mirror push。
提交或交付补丁前检查 `git status --short --untracked-files=all` 和 `git diff --check`。
`cargo xtask ci` 在 Git 工作副本中提示未跟踪的 Rust 源码、清单和工具链文件，不改索引。
仅 `git diff` 或 `git commit -am` 不会包含新文件。

贡献者目录保留在 `contributors/`。build script 根据 Cargo 本次运行提供的
CARGO_MANIFEST_DIR 定位，避免从已搬迁 build-script 程序读取旧绝对路径。
发现旧缓存问题时先修定位逻辑或重编译对应包，不默认清空整个 target。

可选 `plan/`、共享标准目录和本地 AutoCAD 不在这个 checkout 中也能完成开发。
不要为修一个窗口下载这些内容。
