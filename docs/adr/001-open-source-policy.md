# ADR-001：开源组件使用策略

## 状态

已采纳 · 2026-09-18

## 背景

用户计划开源 NextDesktop，暂无闭源需求。需要明确「能用就用」的边界，保证质量且符合开发计划。

## 决策

1. **主仓许可**：LiuFenCN NonCommercial Attribution License 1.0（2026-12-30 起；此前版本为 AGPL-3.0-only）。
2. **可直接引入**：MIT / Apache-2.0 / BSD / Unlicense 等宽松许可依赖。
3. **只读参考、不拷贝源码**：GPL-3.0 / AGPL 项目（如 Lively、komorebi、latte-dock）。
   - 可以阅读其公开架构与文档思路
   - 不把 GPL 源文件复制进主仓
   - 不在实现上「逐行翻译」GPL 代码
4. **可选双轨**：若未来必须复用 GPL 逻辑，单独开 GPL 子进程/插件仓，主仓通过 IPC 调用，不静态链接。
5. **质量门槛**：任何第三方组件引入前必须：
   - 许可兼容
   - 与 Phase 计划模块边界一致
   - 有明确维护状态（stars 不是唯一标准，但过时/无维护需写风险）
   - 性能可测（壁纸/FX 场景必须可 profile）

## 参考项目用法

| 项目 | 许可 | 用法 |
|------|------|------|
| WallpaperEM | MIT | 架构参考 + 可研究桌面层实现 |
| DeskMakeover | MIT | 盒子/快照产品设计参考 |
| lwe | Apache-2.0 | Linux/Wayland 路线参考 |
| Zebar | GPL-3.0 | Provider 模型概念参考，不拷贝代码 |
| Lively | GPL-3.0 | 省电/多屏策略只读参考 |

## 后果

- 主仓可自由分发
- 桌面层与天气 FX 以自研 + 宽松许可组合为主
- 开发速度略慢于直接 fork GPL，但合规清晰
