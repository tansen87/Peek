# GPUI 迁移执行计划（基于 `tauri-to-gpui-migration.md`）

> ⚠️ **历史文档（2026-11 的执行计划）。** 里面的工具链与依赖事实（`rustc 1.95.0`、`gpui-kit 0.11`）是当时的快照。**现状以 [`../index.md`](../index.md) 为准**：`rustc ≥ 1.100`、gpui-kit 0.13、开窗异步。M0–M3 已完成，本文只作回顾。

## 目标

按 `docs/tauri-to-gpui-migration.md` 的 M0-M3 落地 `crates/peek-app`：`large-text-core` 零改动复用、8 个 tauri command 降为普通 Rust 函数、React 视图层重写为 GPUI 视图,并补齐托盘 / 关闭到托盘 / 打包三处系统集成.同时用 `unslop` 的工艺标准约束新 UI,避免把「AI 味」带进原生界面.

## 已确认的事实

| 项 | 证据 |
|---|---|
| `large-text-core` 不依赖 Tauri | `crates/large-text-core/src/*` 只用 `memmap2` / `encoding_rs` / `regex` / `anyhow` |
| 探针工程已编译通过 | `.box-agent-scratch/.../probe_gpui/src/{main,bin/*}.rs`,含 `uniform_list`、`Dialog`、`Select`、`TabBar`、`tray-icon`、`ShowWindow(SW_HIDE)`、`cx.spawn_in` |
| 工具链就绪 | rustc 1.95.0、cargo 1.95.0,`gpui-kit 0.11` 已在本机 registry 缓存 |
| 现有仓库状态 | `main` 分支,仅 `docs/tauri-to-gpui-migration.md`、`.box-agent-scratch/` 未跟踪 |

## 执行步骤

1. **M0 骨架** — workspace 追加 `crates/peek-app`；`profile.dev.package` 优化；`main.rs` 用 `application()/init()/open_window` 起 840×660 窗口；空视图可启动.
2. **M1 只读浏览** — `session.rs`（`SessionStore` + `FileSession`）、`text_ops.rs`（`open` / `get_lines` / `search` / `replace`,逐行平移不改变行为）；`uniform_list` 行列表 + 行号 + 状态栏 + TabBar；`Ctrl+O` 与拖放.
3. **M2 查找 / 替换 / 跳转** — `SearchEngine` 复用但搬到 `background_spawn`；`StyledText::with_highlights` 做子串高亮；查找面板用 `open_dialog` 承载；`Ctrl+G` 跳转；编码切换重开.
4. **M3 系统集成** — `tray-icon` 托盘、关闭拦截 + Win32 `SW_HIDE`、`Ctrl+W`、主题切换、`push_notification`.
5. **unslop 收尾** — 按 `unslop` 的九道 pass 检查新 UI：4px 间距、单中性色阶 + 一个强调色、无 emoji/渐变/发光、等宽数字、行高与图标对齐.

## 关键决策

- **不动 `src-tauri/` 与 `src/`**：新代码只进 `crates/peek-app/`,`cargo run -p peek` 与 `pnpm tauri dev` 并存,M3 验收前不删旧栈.
- **`panic = "abort"` 只在 workspace 根 `[profile.release]` 存在**：GPUI 用 `catch_unwind` 做借用诊断,`peek-app` 依赖 unwind,需要在根 profile 去掉 `panic = "abort"`（Tauri 侧也能接受）.
- **行列表单一真值**：不复制 React 的 `useRef + setState` 双写,改 `uniform_list` 直接映射「全局行号 → 已加载窗口」,滚动位置只由 `UniformListScrollHandle` 持有.
- **会话层保留路径键 HashMap**：原逻辑一行不改,只把 `String` 换 `PathBuf`、`Result<_, String>` 换 `anyhow::Result`.
- **重活进后台**：搜索/替换/打开走 `background_spawn`,`update_in` 回前台,避免阻塞渲染线程.

## 验收

| 检查 | 手段 |
|---|---|
| 编译 | `cargo check -p peek` / `cargo build -p peek` |
| core 回归 | `cargo test -p large-text-core` |
| 启动 | `cargo run -p peek` 起窗、`Ctrl+O` 打开文件、滚动、查找、跳转 |
| 托盘 | 点 X 窗口消失、进程存活,托盘 show/quit 生效 |
