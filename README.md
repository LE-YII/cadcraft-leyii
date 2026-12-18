# CADCraft 中文分支

相较于 [CADCraft 0.22.1](https://github.com/storytold/cadcraft/tree/8a193eab)，这个分支对相关画图手感进行了调优，尽可能接近cad原版、能够无学习成本上手并替代cad。
（写在后面的话，autodesk我X你妈，你就和傻篮子一样年年更新年年搓屎山，优化是不优化的，恶心人是要恶心的）

- **界面和输入**　增加经典工具栏和可停靠的命令行，补充十字光标旁的中文提示。遇到“是 / 否”时，直接输入 `Y` 或 `N` 即可。
- **绘图**　修剪和延伸时复用边界计算结果，减少鼠标移过线段时的卡顿。调整了 UCS 和填充面板中空格、回车的行为。
- **图案填充**　按 AutoCAD 实测线距校准了 16 种常用图案，改进了预览和密集图案的拾取。画地砖时可以自定间距、开启双向网格。软件关闭前会记住上一次的填充参数。
- **打印**　重新排列纸张、范围和比例等选项。可以沿用上一次的打印设置，也可以把常用设置保存为方案并设为默认。

## 本地运行

安装 Rust 后，在仓库根目录运行 `cargo ui`。用 `cargo ui --sample` 打开示例图纸。

[开发说明](docs/development-workflow.md) · [项目结构](docs/development-map.md) · [命令行](docs/cli.md) · [MCP](docs/mcp.md)

## 来源与许可

本分支从 [storytold/cadcraft](https://github.com/storytold/cadcraft) 的 `5654240` 分出，已同步至 `8a193eab`。

**相对 CADCraft 0.22.1 的主要改动**

- **中文界面与绘图习惯**：默认使用单行经典工具栏和底部命令行，补全浮动面板和光标提示的中文翻译。草图设置按捕捉、追踪、动态输入等分为七个选项卡。
- **图层快捷键**：`GBTC` 关闭所选对象所在的图层，`GBQT` 关闭其他图层，`TCQK` 或 `QBDK` 打开全部图层。支持自定义别名和冲突提示。
- **绘图与出图**：减少修剪、延伸预览时的重复计算，校准 16 种填充图案的线距，支持编辑打印样式和保存常用打印方案。
- **开发中**：优化大图纸平移、缩放和多视口布局重绘，完善 `B` 块定义窗口、`OP` 选项和图层下拉框，降低 `SCALE` 拖动灵敏度。Windows 版在图纸被占用时可只读打开、另存副本。

Copyright (c) 2026 ArtCraft Team and the CADCraft contributors.

代码采用 [MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE) 许可，任选其一。详见 [NOTICE](NOTICE)、[素材授权与署名](ATTRIBUTION.md) 和 [品牌使用条款](docs/brand/LICENSE-brand.txt)。
