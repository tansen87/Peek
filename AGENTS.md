# AGENTS.md

给 AI 代理的入口文档。**人**看的在 [`README.md`](./README.md),**细节**在 [`docs/index.md`](./docs/index.md)。

本文件只写两件事:不知道就会出事 / 会白跑一遍的硬约束,以及"想改 X 该读哪"。冲突时以 `docs/index.md` 为准-它是权威上下文,本文件是它的门禁摘要。

> 最后校验:2026-12-12。`cargo test -p peek` = 121 个 lib 测试 + 1 个集成测试(`crates/peek-app/tests/probe_min.rs`),约 0.5s 全绿;`cargo build -p peek --bins` 无告警。

---

## 1. 这是什么

单个 **Rust + GPUI 原生进程**的 Windows 大文件文本查看器(GB 级日志、CSV 表格)。约 10.5k 行,两个 crate。

- `crates/large-text-core` - 纯引擎:文件读取、编码识别、行索引、搜索、替换。**零 UI、零 GPUI 依赖**(edition 2021)。
- `crates/peek-app` - GPUI 应用,**包名是 `peek`**(edition 2024,`rust-version 1.100`),依赖 `gpui-kit 0.13`。

**工具链有下限:rustc ≥ 1.100。** `gpui-pre-macros 0.3.16` 用了 unstable 的 `trim_prefix_suffix`,1.95 上直接 `error[E0658]`,和代码无关。本机装好了 stable(1.100.1),但默认被钉在 1.95,所以仓库用 `rustup override set stable` 指定;换机器先确认 `rustc --version`,不够就先 `rustup default stable`。

**没有前端。** Tauri 2 + React + Vite 已在 2026-11-29 全量删除:`src-tauri/`、`package.json`、`vite.config.ts` 都不在了,git 历史里有。不要重新引入,也不要按"前后端 + IPC + serde 边界"理解这个仓库-它没有 IPC。`docs/design/` 下两份迁移方案描述的是已删除的旧栈,只能当背景。

只有 Windows 实测过。macOS / Linux 有 `#[cfg]` 分支但未验证。Windows 有 GitHub Actions 发布链路:推 `v*` tag 触发测试、构建、NSIS 打包、minisign 签名与 GitHub Release;应用内带自动更新(`crates/peek-app/src/update.rs`)。

---

## 2. 30 秒速查

```bash
rustc --version                          # 必须 ≥ 1.100,否则 cargo 在解析期就拒绝
cargo run -p peek                        # 空窗口
cargo run -p peek -- "D:\logs\big.log"   # 顺带打开一个文件
cargo test -p peek                       # 121 + 1 项,约 0.5s;卡住 = 又 livelock 了
cargo test -p peek --lib ensure_range    # 单个用例按名字过滤
cargo check -p peek --bins               # 不应有警告(含 profile 里的失效 package 项)
RUST_LOG=peek=debug cargo run -p peek    # 开日志
```

包名是 `peek`,**不是目录名 `peek-app`**:`-p peek-app` 会报 `did not match any packages`。增量编译约 10 秒,时间基本花在链接。

---

## 3. 目录地图(只列你会动的)

| 路径 | 内容 |
|---|---|
| `crates/large-text-core/src/file_reader.rs` | mmap、编码检测(UTF-8/UTF-16/GBK/GB18030/BIG5…) |
| `crates/large-text-core/src/line_indexer.rs` / `search_engine.rs` / `replacer.rs` | 增量行索引 / 多线程搜索 / 流式替换 |
| `crates/large-text-core/src/block_index.rs` | **精确**的 32KB 分块行索引:`offset → 行号`不靠估算,搜索的计数pass 顺路产出 |
| `crates/peek-app/src/main.rs` | 进程入口:日志、窗口、**键位表**(`KeyBinding`)、托盘、`QuitMode::LastWindowClosed` |
| `crates/peek-app/src/lib.rs` | 模块导出、`actions!` 声明 |
| `crates/peek-app/src/app.rs` | `PeekApp`-**唯一状态持有者**,开文件/取窗/标签/表格状态 |
| `crates/peek-app/src/actions.rs` | 面板开关、搜索、跳转、换编码、替换 |
| `crates/peek-app/src/text_ops.rs` | 原 tauri command 的纯函数版(同步阻塞,调用方负责丢进后台) |
| `crates/peek-app/src/mem.rs` | `trim_working_set()`:整文件扫描结束后把驻留的 mmap 页还给系统(Windows `EmptyWorkingSet`) |
| `crates/peek-app/src/session.rs` / `session_state.rs` | 文件会话/行边界/流式替换 · 工作区快照与最近列表 |
| `crates/peek-app/src/csv.rs` | 分隔符识别、RFC 4180 切分、列宽/数字列、筛选条件解析(纯函数) |
| `crates/peek-app/src/views/main_view.rs` | 自绘标题栏(含更新入口/面板)、标签条、行网格、表格模式、结果面板、状态栏 |
| `crates/peek-app/src/views/find_bar.rs` / `find_panel.rs` | 查找/替换/跳转的内联条 · 只剩编码选择的对话框 |
| `crates/peek-app/src/views/tests.rs` | 视图级测试(真实窗口、真实键位,2700 行) |
| `crates/peek-app/src/theme.rs` | 唯一色板 + 派生 token + 主题切换 |
| `crates/peek-app/src/update.rs` | 更新引擎:`latest.json` 解析/版本比较/下载/minisign 验签/安装器交接;不 import GPUI |
| `crates/peek-app/build.rs` + `peek.rc` | 链接期把 `icons/icon.ico` 嵌进 exe(窗口/任务栏图标) |
| `installer/peek.nsi` | NSIS 每用户安装包(`%LOCALAPPDATA%\Programs\Peek`) |
| `.github/workflows/release.yml` | `v*` tag:测试 → 构建 → NSIS → 签名 → `latest.json` → Release |

---

## 4. 硬约束(违反就出事,不是风格偏好)

1. **不要跑 `cargo fmt`。** 仓库有 `rustfmt.toml`(`tab_spaces = 2`),但代码是手写风格:2026-12-12 实测 `cargo fmt --check` 在 24 个文件上仍有数千行 diff(最集中的是 `views/tests.rs`、`main_view.rs`、`app.rs`,另有 `large-text-core` 里的旧 4 空格缩进)。格式化一次就把整个 diff 变成噪音。
2. **不要在 `uniform_list` 的 item 闭包里做 IO 或改窗口状态。** 那个闭包每帧还会被 `measure_item` 用 `ix..ix+1` 调一次来量行高,把测量当滚动 = 每帧重读文件(坑 2)。
3. **UI 线程不读磁盘。** 重活一律 `cx.background_spawn`,结果用 `this.update_in` 落状态;每个异步路径都有一个 `*_blocking` 同步孪生,只给测试用。
4. **测试里不要用 `run_until_parked()`**,它对本应用可能永不返回。用 `views/tests.rs` 的 `settle()`(给后台线程墙钟时间)和 `drain()`(有上限的 tick 循环,livelock 会断言失败)。
5. **测试模块不要 `use gpui_kit::*`**,glob 会把 `gpui::test` 带进作用域 shadow `#[test]`,报 "recursion limit reached"。逐个名字导入。
6. **辅助函数里构造的、会进 a11y 树的元素必须显式给 id**(`Label`/`Button`/`Checkbox`)。GPUI 默认拿**源码位置**当 `ElementId`,同一辅助函数被调两次就撞 id,debug 下直接 panic(`Duplicate a11y node id`)。见 §5。
7. **不要删 `build.rs` 与 `peek.rc`。** 窗口/任务栏图标靠它们在链接期嵌进 exe(`WindowOptions::icon` 仅 X11 有效)。界面内的 lucide SVG 是另一套,走 `gpui_kit::assets`。
8. **颜色只能来自 `cx.theme()` 或 `theme::*`**,视图里不写十六进制。
9. **持有 `&mut PeekApp` 时不要 `entity.read(cx)` 同一个 app**,会触发 GPUI double-borrow panic。面板数据用 `PanelContext` 按值传。
10. **关窗 = 保存工作区并退出进程。** `QuitMode::LastWindowClosed` + `on_window_should_close` 返回 `true`;托盘「退出」是第二条退出路径,不再有"隐藏到托盘".若下次 `cargo run` 仍报 `LNK1104: 无法打开文件`,说明上一次进程没退干净,先用任务管理器结束残留 `peek.exe`。
11. **触及状态不变量或引擎契约时,先补一个会失败的测试,再改实现。**
12. 非测试代码不 `unwrap()`、也不 `expect()`(开窗失败也只 `log::error!` 后返回);错误用 `anyhow::Result`;加依赖前先问(现在只有 gpui-kit、tray-icon、png、encoding_rs(_io)、regex、log、env_logger、anyhow、windows/raw-window-handle,以及更新链路的 serde/serde_json/semver/minisign-verify/ureq)。
13. **更新公钥与清单地址是编译期常量。** `update.rs` 的 `UPDATE_PUBKEY` / `UPDATE_ENDPOINTS` 不接受设置项或环境变量:能改配置就能让应用接受任意安装包。发布私钥只放 CI secret(`PEEK_MINISIGN_KEY`),绝不进仓库。
14. **开窗是异步的**(gpui-kit 0.13 起)。`gpui_kit::open_window` 返回 `Task<Result<(AnyWindowHandle, Entity<V>)>>`,0.11 那个同步 `Result` 已经删除,`Task` 上也没有 `expect`。启动顺序(boot、托盘、启动文件)因此整段在 `main.rs` 的 `cx.spawn(async move |cx| …)` 里;要在同步位置拿到窗口,只能像 `views::tests::boot()` 那样把 `(window.window_handle(), view)` 塞进 `Rc<RefCell<_>>`、由 build 闭包回填。**测试里禁止对 `Task` 用 `block_on`**:测试调度器会 `panic!("Parking forbidden")`,要么 tick 循环等,要么走 `settle()`。
15. **行号只能来自 `BlockIndex`,不要退回 `LineIndexer` 的估算。** 10MB 以上 `LineIndexer` 只有稀疏采样,`find_line_at_offset` 就是 `offset / avg_line_length`;行宽一变,搜索结果能偏几万行(实测 24MB 文件偏 9.3 万行)。搜索的计数 pass 顺路产出块表并挂在会话上,`count_lines_accurate` 只是"表还没建好"时的退路。改搜索/取窗/跳行时别绕过它。

---

## 5. 测试抓不到的"静默失败"

这些不会让 `cargo test` 变红,只会让界面看起来"怪"或让 debug 构建闪退。**改 UI 前先看完这张表**,细节与守卫在 `docs/index.md` §9(坑 6–12)。

| 症状 | 真因 | 正确做法 |
|---|---|---|
| 点「查找」闪退 `Duplicate a11y node id` | 无 id 的 `Label` 用源码位置当 id,辅助函数调两次撞车;测试不激活 a11y,测不出来 | 显式 `Label::new(..).id("...")` / `Checkbox::new("...")` |
| 图标处一片空白,无报错 | `gpui_kit::assets` 只打包 106 个图标,`IconName` 有 1800+;缺的静默不画 | 在 `src/assets.rs` 补自己的图标,并加进 `the_title_bar_icons_are_bundled` |
| 行号/表头与内容差一行、拖条往反方向跑 | `offset()` 是**负数**;浮点负转 `usize` 饱和成 0,不是回绕 | 行号槽先 `(-offset().y)` 再 floor,表头直接 `ml(px(offset.x))` |
| 按钮"没靠右",右边空一截 | `ThemeColor` 未赋值字段 alpha = 0:按钮透明但占位 | 每组 `button_*` 的 base/hover/active/foreground 全赋值,跑 `every_button_style_has_a_visible_colour` |
| 点行号后整行不变色,按一下键才"好" | `.hover` 是状态样式,永远画在基样式之上,盖住 wash | `.hover` 里判断 `picked`,选中行不再上色 |
| `Ctrl+C` 复制整行失效 / 串到别处 | action 监听器默认**消费** action | 不处理时必须 `cx.propagate()` |
| 弹层位置飘到行中间往下 30px | `deferred(anchored)` 的坐标是父容器相对位置,不是窗口坐标 | 触发器 prepaint 用 `canvas` 记 `title_anchors`,弹层挂根节点末尾 |
| `Esc` 关不掉面板 | `InputState` 自己的 `escape` 绑定优先级高于作用域绑定 | 在容器上 `on_key_down` 先截 + `stop_propagation()`;打开下拉时把焦点还给 `focus_handle` |
| 勾选框点了没反应 / 永远显示不勾 | 对话框 builder 捕获了 `open()` 那一刻的 `bool` 快照 | 每帧 `weak.upgrade()?.read(cx)` 读实时值 |
| 选完分隔符,下面那格像被 hover | 透明 scrim 不加 `.occlude()`,点击穿透到网格 | scrim 加 `.occlude()` |
| 弹层里的按钮点了没反应(「下载更新」等) | scrim 的 BlockMouse 只截断它**下面**的 hitbox,自己仍算 hovered,按下先把弹层关了;`Button` 的 click 在 mouse-up,弹层已没了 | 弹层自己也加 `.occlude()`;`a_button_inside_the_title_popup_receives_the_click` 钉住 |
| 表格最右列被竖向滚动条盖住,或横向条拖到头仍差一截 | ①竖向滚动条是右缘 overlay,内容没留它;②滚动条 hitbox 是整块表格区域,比列表视口多出行号槽/表头 | 内容尾部留 `Scrollbar::width()`(行宽 + 表头右 padding);并给表格滚动条 `.scroll_size(content + 行号槽/表头)` 补偿,否则拖到头仍差 80/28px;`the_last_table_column_scrolls_clear_of_the_scrollbar` 钉住 |
| 文本模式横滚把行号一起带走了 | 行号原本是 `uniform_list` 行的一部分,只有一个横向滚动面 | 行号由固定的 `text_gutter` 覆盖层画(列表左侧留 80px 空槽);不要放回行内;`the_text_gutter_stays_put_when_the_lines_scroll_sideways` 钉住 |
| 查过一次 GB 级文件后内存一直占着,关闭应用才降 | 计数阶段把整份文件扫了一遍,mmap 的文件页全部进工作集;会话映射与标签页同寿,Windows 又不会主动裁剪 | `search_file` 的两个出口(0 命中提前返回、正常返回)都调 `mem::trim_working_set()`;别删。这些页之后从 standby 软故障回来,不读磁盘 |

---

## 6. 两个契约,别"顺手对齐"

- **`get_lines(start, end)`**:1-based、左闭右开、最多 1000 行(`MAX_LINES_PER_REQUEST`);越界不报错,补空串。
- **`line_count()` 把结尾换行之后的位置也算一行**:20 行文本 → 21。而文件末尾没有字节可读,`get_lines` **不会**造出那一行,所以"整文件在一个窗口里"时 `lines.len()` 合法地比 `line_count` 少 1。这是故意的既有契约,被 `text_ops::tests::get_lines_*` 与 `views::tests::opens_a_file_into_the_grid` 钉着。**不要为了"对齐"给 `get_lines` 补空行**-那会让 `list_len()`、`window_reaches_end()` 的语义同时崩,历史 CPU 占满的 bug(坑 2)就由此而来。

其余状态不变量(`busy` vs `searching`、`window_start`、表头偏移、筛选后的列表下标、`pending_*` 下一帧消费)见 `docs/index.md` §5。

---

## 7. 改完

```bash
cargo test -p peek           # 121 + 1 项全绿,约 0.5s;挂住或超时就是又 livelock 了
cargo check -p peek --bins   # 不应有警告
```

动到取窗/滚动/表格时还要开真窗口看:`20 行内的短文件`(CPU 应立刻归零)、`GB 级文件`(滚到末尾、跳行、搜索、替换)、`.csv`(表头跟着列左移、序号贴着内容)、关窗再启动(会话恢复)。

动到**开窗路径或启动顺序**时,`cargo test` 不算数:测试里窗口是靠 tick 循环喂出来的,生产走的是真事件循环,两条路不一样,必须真跑一次 `cargo run -p peek` 看到窗口起来。

注释写"为什么"(英文),用户可见字符串写中文。提交信息沿用现有风格:`type(scope): english summary`(`feat(titlebar): …`、`refactor(table): …`)。

### 发布(v* tag)

1. 改 `crates/peek-app/Cargo.toml` 的 `version`(必须与 tag 去掉 `v` 后完全一致,CI 会拒绝不匹配);
2. 仓库 secret 里放 `PEEK_MINISIGN_KEY`(本机 `%USERPROFILE%\.peek\release\peek-minisign.key` 的内容,勿提交);
3. `git tag v0.1.2 && git push origin v0.1.2`,工作流产出 `Peek_<版本>_x64-setup.exe`、`.minisig` 和 `latest.json`;
4. 应用内「检查更新」走 `https://github.com/tansen87/Peek/releases/latest/download/latest.json`。

---

## 8. 文档地图

| 文件 | 用途 |
|---|---|
| `docs/index.md` | **权威上下文,先读**:目录地图、状态不变量、引擎契约、13 个坑、改动落点、验证清单 |
| `README.md` | 用户视角的功能、快捷键、运行手册 |
| `docs/design/0003_large-csv-workbench.md` | 一期 CSV 表格的设计稿与实现清单(含未做项) |
| `docs/design/0001_*`、`0002_*` | 历史迁移方案,描述已删除的 Tauri 栈,只能当背景 |
| `docs/design/prototype/` | 设计原型(HTML):CSV 工作台、标题栏与菜单栏合并、0004 查找耗时(状态栏) |
