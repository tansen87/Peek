# AGENTS.md

**动手前先读 [`docs/index.md`](./docs/index.md).** 那份是仓库的权威上下文:目录地图、状态不变量、引擎契约、五个踩过的坑、改动落点、验证清单.本文件只放"不知道就会出事"的硬约束,细节一律以 `docs/index.md` 为准.

## 这是什么

单个 Rust + GPUI 原生进程的 Windows 大文件文本查看器.**旧的 Tauri 2 + React + Vite 栈已全量删除**-不要重新引入 `package.json`、`vite.config.ts`、`src-tauri/`,也不要按"前后端 + IPC"的思路理解这个仓库.

## 五条先决条件

1. 包名是 `peek`,不是目录名 `peek-app`:`cargo run -p peek`、`cargo test -p peek`.`-p peek-app` 会报 `did not match any packages`.
2. **不要跑 `cargo fmt`.** 代码是 2 空格手写、仓库没有 `rustfmt.toml`,而 rustfmt 默认 4 空格,`cargo fmt --check` 现在有 7000+ 行 diff.格式化会让整个 diff 变成噪音.
3. **不要在 `uniform_list` 的 item 闭包里做 IO 或改窗口状态.** 那个闭包每帧还会被 `measure_item` 用 `ix..ix+1` 调一次来量行高,把测量当成滚动会让应用每帧重读文件.
4. **测试里不要用 `run_until_parked()`**,它对本应用可能永不返回.用 `views/tests.rs` 里的 `settle()`(给后台线程墙钟时间)和 `drain()`(有上限的 tick 循环,livelock 会断言失败).
5. 关窗 = 隐藏到托盘,进程不退出.`peek.exe` 被占用时下次 `cargo run` 会在链接阶段报 `LNK1104: 无法打开文件`,先结束进程(托盘「退出」或终端 `Ctrl+C`).

## 改之前

- **不要删 `crates/peek-app/build.rs` 与 `peek.rc`**:窗口和任务栏图标靠它们在链接期嵌进 exe(`WindowOptions::icon` 仅 X11 有效).界面内的 lucide SVG 图标是另一套,走 `gpui_kit::assets`.
- 触及 `PeekApp` 的状态不变量(`docs/index.md` §5)或 `get_lines` 的引擎契约(§6,`lines.len()` 在文末合法地比 `line_count` 少 1),先补一个会失败的测试再改实现.
- UI 线程不读磁盘:重活一律 `cx.background_spawn`,结果用 `this.update_in` 落状态.同步孪生 `*_blocking` 只给测试用.
- 颜色只能来自 `cx.theme()` 或 `theme::*`,视图里不写十六进制.
- 在辅助函数里构造会进 a11y 树的元素(`Label`/`Button`/`Checkbox`)必须显式给 id:GPUI 默认拿**源码位置**当 id,辅助函数被调两次就会撞 id,debug 下直接 panic(`Duplicate a11y node id`),而测试不会激活 a11y、测不出来(§9 坑 6).

## 改完

```bash
cargo test -p peek           # 40 项全绿,约 0.1 秒;卡住或超时就是又 livelock 了
cargo check -p peek --bins   # 除 Windows 增量锁文件的环境噪音外不应有警告
```

## 文档索引

| 文件 | 用途 |
|---|---|
| `docs/index.md` | **权威上下文,先读** |
| `README.md` | 用户视角的功能、快捷键、运行手册 |
| `docs/tauri-to-gpui-migration.md`、`docs/gpui-migration-plan.md` | 历史迁移方案,描述的是已删除的旧栈,只能当背景 |
