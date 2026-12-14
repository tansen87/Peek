# Peek - AI 入口文档

> **这份文档是给 AI 读的,不是给人读的.**
>
> 目的:让一个没有上下文的模型在 3 分钟内知道"这是什么、代码在哪、改哪里、哪里会炸",从而少走弯路、少猜.
>
> 维护规则:
> 1. 只写**能被代码或命令验证**的事实.不确定就写"未验证",不要写"应该".
> 2. 新增/删除模块、改变不变量、修掉一个坑 → 同步改这里,并写上是哪个测试盯着的.
> 3. 不写教程,不写营销语.读者是模型,它只需要边界条件.
>
> 最后同步:2026-12-14(gpui-kit 升到 0.13 → 开窗改异步、工具链下限提到 rustc 1.100;搜索结束归还驻留页 `mem::trim_working_set`;标题弹层自加 `.occlude()` 修掉"卡片里的按钮全是死键",见 §9 坑 15;`cargo test -p peek` 122 lib + 1 集成全绿时的状态).

---

## 1. 这是什么

Peek 是一个 Windows 桌面大文件文本查看器(GB 级日志),单个 GPUI 原生进程.**不是 Electron、不是 WebView、不是 Tauri**--那个版本已在 2026-11-29 全量删除(`src-tauri/`、React 前端、`package.json` 都进了 git 历史).看到的任何"前端/`pnpm`/`vite`/`tauri.conf.json`"叙述,除 `docs/` 下两份历史迁移方案外,都属过时信息.

- 语言/框架:Rust edition 2024,**gpui-kit 0.13**(内部锁 `gpui-pre 0.3.16`)+ gpui-component 组件
- `rust-version = 1.100`--`gpui-pre-macros` 用了 unstable 的 `trim_prefix_suffix`,1.95 上直接 `error[E0658]`,所以**工具链有下限**:`rustc --version` 不够就先 `rustup default stable`(本机 1.100.1 已装,默认却钉在 1.95,仓库里用 `rustup override set stable` 指过去);工作区 `resolver = "2"`
- 只有 Windows 实测过.macOS / Linux 有代码分支但**未验证**
- Windows 有发布链路(`.github/workflows/release.yml` + `installer/peek.nsi`,推 `v*` tag);没有 `cargo-packager`,`build.rs` 只用于嵌图标(见 §3)

---

## 2. 30 秒速查

| 要做的事 | 命令 |
|---|---|
| 先看工具链 | `rustc --version`(必须 ≥ 1.100,否则解析期就报错) |
| 运行(开发) | `cargo run -p peek` |
| 带文件启动 | `cargo run -p peek -- "D:\logs\big.log"` |
| 开日志 | `RUST_LOG=debug cargo run -p peek`(bash)/ `$env:RUST_LOG="debug"`(PowerShell) |
| 全部测试 | `cargo test -p peek`(122 lib + 1 集成,约 2.5s) |
| 单个测试 | `cargo test -p peek --lib ensure_range` |
| 增量编译耗时 | 约 10 秒,时间基本花在链接 |

包名是 `peek`,**不是目录名 `peek-app`**:`cargo check -p peek-app` 会报 `did not match any packages`.

---

## 3. 目录地图

```
Cargo.toml                  workspace 成员 + 全局 profile(只为 GPUI 渲染栈开 opt-level=3)
Cargo.lock                  已提交
AGENTS.md                   AI 代理的入口:硬约束 + 静默失败清单 + 导航,细节指向本文件
README.md                   用户视角的功能与快捷键;「开发」章节是运行手册
docs/index.md               本文件
docs/design/0001_tauri-to-gpui-migration.md, docs/design/0002_gpui-migration-plan.md
                            历史迁移方案,描述的是已删除的旧栈,只能当背景资料
docs/design/0003_large-csv-workbench.md
                            一期 CSV 表格的设计稿与实现清单(含未做项)
docs/design/prototype/      设计原型(HTML):0001 CSV 工作台、0002 标题栏与菜单栏合并、
                            0004 查找耗时(状态栏左侧「N 处匹配 · 632 ms」,已实现)
crates/large-text-core/     纯文件引擎:零 UI、零 GPUI 依赖(edition 2021)
  src/file_reader.rs          mmap、编码检测(UTF-8/UTF-16/GBK/GB18030/BIG5…)
  src/line_indexer.rs         增量行索引
  src/block_index.rs          精确分块行索引(32KB/块):offset → 行号不靠估算,搜索计数时顺路产出
  src/search_engine.rs        多线程搜索
  src/replacer.rs             流式替换
  src/encoding_utils.rs       UTF-16 换行判定等
crates/peek-app/            GPUI 应用(包名 peek,edition 2024)
  src/main.rs                 进程入口:日志、窗口、键位、托盘;`#![windows_subsystem = "windows"]` 让双击 exe 不再挂一个黑窗口(从终端启动仍继承 stderr,`RUST_LOG` 照常可见).**开窗是异步的**(0.13 的 `open_window` 返回 `Task`),`platform::boot` 与启动文件都写在 `cx.spawn` 的续体里
  src/lib.rs                  模块导出、actions! 声明、Focusable/Render
  src/app.rs                  PeekApp 全部状态 + 开文件/取窗/标签/标题 + 表格状态
  src/csv.rs                  CSV 列模型:分隔符识别、RFC 4180 切分、列宽/数字列采样、筛选条件解析
  src/find_timing.rs          查找耗时:扫描计时、耗时格式化(纯状态,不 import GPUI)
  src/session_state.rs        工作区快照(打开的标签/编码/位置/书签/视图)与最近列表,逐行 key=value
  src/update.rs               更新引擎:latest.json、版本比较、流式下载、minisign 验签、安装器交接
  src/actions.rs              面板开关、搜索、跳转、换编码、替换 + Matcher
  src/session.rs              FileSession/SessionStore、行边界、流式替换、格式化
  src/text_ops.rs             原 8 个 tauri command 的纯函数版 + resolve_path
  src/mem.rs                  整文件扫描结束后归还驻留页:`trim_working_set()` → Windows `EmptyWorkingSet`(见 §9 坑 13)
  src/assets.rs               资源源:kit 默认图标之外再补四个(双箭头/跳到行/漏斗/书签)
  icons/ui/                   上述四个 lucide SVG 的原件
  src/views/main_view.rs      自绘标题栏(路径/动作/两个下拉/窗口按钮)、标签条、行网格、结果条、状态栏
  src/views/find_bar.rs       查找/替换/跳转共用的一条内联条（非模态）
  src/views/find_panel.rs     只剩编码选择的对话框
  src/views/tests.rs          视图级测试(真实窗口、真实键位)
  src/theme.rs                唯一色板 + 派生 token + 主题切换
  src/platform/mod.rs         boot:关窗保存并退出、托盘、焦点、启动文件参数
  src/platform/tray.rs        tray-icon 0.27 + 120ms MenuEvent 轮询(显示 / 退出)
  src/platform/window.rs      Win32 窗口辅助:activate_window、去掉 DWM 强调色描边
  build.rs                    把 peek.rc 编成资源:窗口/任务栏图标
  peek.rc                     `1 ICON "icons/icon.ico"`-id 必须是 1
  icons/                      托盘与打包图标;tray.rs 用 include_bytes!("../../icons/32x32.png")
installer/peek.nsi            NSIS 每用户安装包(%LOCALAPPDATA%\Programs\Peek,无 UAC)
.github/workflows/release.yml v* tag:测试 → release 构建 → NSIS → minisign 签名 → latest.json → Release
```

**两套图标,别混.**
- **界面内的图标**(主题按钮的太阳/月亮、空状态的文件):lucide SVG,走 `gpui_kit::assets::Assets`,`Button::icon(IconName::X)`.
- **窗口与任务栏图标**:Windows 只认 exe 自己的资源(`WindowOptions::icon` 标注为 X11 only),所以由 `build.rs` + `peek.rc` 在链接期嵌入 `icons/icon.ico`.删掉这两个文件图标就退回系统默认.

---

## 4. 运行时架构

一个进程、一个线程模型,没有 IPC、没有 `serde` 边界:

```
键盘/鼠标
  → Action(main.rs 绑定)或 Button::on_click
  → PeekApp 的方法(&mut self, window, cx)          ← 只做状态决策,不碰磁盘
  → cx.spawn_in + cx.background_spawn(async move {   ← 重活:读行/搜索/替换
        text_ops::get_lines(..) })
  → this.update_in(cx, |this, window, cx| { 落状态; cx.notify() })
render → main_view() 读 cx.theme() 与 self 状态 → uniform_list 按可见 range 取行
```

关键点:**UI 线程永不读磁盘**.`text_ops::*` 是同步阻塞函数,调用方负责把它丢进 `background_spawn`.每个异步路径都有一个 `*_blocking` 同步孪生(`open_path_blocking`、`activate_blocking`、`replace_matches_blocking`、`apply_encoding_blocking`),测试用孪生版直接推进,省掉执行器时序.

---

## 5. 状态模型与不变量

`PeekApp`(`app.rs`)是唯一状态持有者,`Render for PeekApp` 直接委托 `main_view`.

| 字段 | 含义 / 不变量 |
|---|---|
| `tabs`, `active` | `active` 是 `tabs` 下标,不是身份;同一路径按 `path` 去重 |
| `lines`, `window_start` | `lines[0]` 的绝对行号(0-based)是 `window_start`;窗口外 `line_at` 返回 `None`,网格画空串 |
| `list_len()` | `max(line_count, window_start + lines.len())`,即网格行数 |
| `window_reaches_end()` | `window_start + lines.len() + 1 >= list_len()`,即"已到文末";那个 `+1` 见 §6 |
| `busy` | 有后台读/搜/替在飞;为 `true` 时 `ensure_range` 直接返回,不叠加请求 |
| `find_timing` | 上一轮扫描的耗时与是否在跑.**只报"结果真正上屏"的那一轮**:被新查询顶掉的扫描连耗时一起丢弃;清空查询/开新文件/换编码/替换写回都必须 `clear()`。左槽归属见 §7 的 `status_left()` |
| `status_claim` | 状态栏左槽的平局裁决(`StatusClaim::{Selection, Search}`):两个候选都在时,谁是新动作谁占位。扫描在飞时无条件归查找 |
| `status_left()` | 状态栏左槽的唯一决策点,返回 `StatusLeft::{Selection, Search, Message}`。视图只渲染,不自己判优先级 |
| `searching` | 整文件扫描正在飞(`sessions` 已被 `mem::take` 进扫描);期间的新查询只记不查,由完成回调按「查询 + 两个 flag」比对后重跑。**不要**用 `busy` 兼任这个守卫:它还被开文件/换编码占用 |
| `sessions` | `SessionStore`,按 `PathBuf` 缓存 mmap 与行索引;换编码/替换后必须 `reopen` |
| `scroll` | `UniformListScrollHandle`(列表自绘滚动) |
| `panel` | `Panel::{None, Find, Replace, Goto, Encoding}`,取代旧版的 5 个布尔 |
| `title_menu` | 标题栏里开着的下拉/面板(`TitleMenu::{Table, Encoding, Update}`),同一时刻只有一个 |
| `title_anchors` | 三个触发器(表格/编码/更新)在 prepaint 里量到的窗口坐标;弹层靠它挂在自己触发器下面 |
| `update` | `UpdateState`:更新阶段(`UpdatePhase`)、上次检查/失败时间、取消标志、自动检查是否已启动 |
| `view_mode` | `Text` / `Table`。`.csv`/`.tsv` 打开即 `Table`;工具栏「表格 / 文本」可切回原文 |
| `bottom_tab`, `bottom_open` | 底部面板的当前标签(匹配/书签)与开关;两者共用同一个分割高度 |
| `TabState.csv` | 列模型:分隔符、是否表头、列名/列宽/数字列、选区。`None` = 纯文本 |
| `TabState.marks` | 书签,1-based 行号、升序;表格模式下仍是行级(一行 = 一条记录) |
| 表头偏移 | 表格模式把第 1 行(表头)固定在上方,列表行数 = `list_len() - 1`;`line_at`/`ensure_range`/`scroll_to_item` 都要加/减这个偏移 |
| `filter`, `filter_scanning`, `filter_pending` | 列筛选结果(保留行的原行号 + 字节偏移)、扫描守卫、扫描期间输入的新查询 |
| `recent`, `pending_restore` | 最近 8 个文件;启动恢复时等待文件打开后补齐书签/位置/视图模式 |
| `pending_panel`, `pending_file_dialog`, `pending_path` | 只有 `&mut App` 没有 `Window` 时的请求,在**下一帧的 `main_view` 开头**消费 |
| `focus_handle` | 根节点必须有;否则窗口里只剩输入框时 `Ctrl+F` 之类进不了视图 |
| `_enter_*`, `_change_query`, `_encoding_pick` | 订阅,持有到 app 生命周期;删了会话框就不响应回车/输入 |
| (不在 PeekApp 里) | 网格与结果面板的分割高度归 `ResizablePanelGroup` 的元素状态,按 `peek-split` 这个 id 存;命中数从 0 变正时面板数变化,高度会回到默认 |

一次取窗上限:`MAX_LINES_PER_REQUEST = 1000`(`session.rs`).

---

## 6. 引擎契约(最容易改错的地方)

- `text_ops::get_lines(start_line, end_line)`:**1-based、左闭右开**、最多 1000 行;越界不报错,补空串.
- `line_count()` 把**结尾换行之后的位置也算一行**:20 行文本 → 21.而 `get_lines` 在文件末尾没有字节可读,**不会**造出那一行.所以"整文件都在一个窗口里"时 `lines.len()` 合法地比 `line_count` 少 1.
- 这是**故意的既有契约**,被两处测试钉着:`text_ops::tests::get_lines_*`("only the lines that exist come back")与 `views::tests::opens_a_file_into_the_grid`(断言 `line_count == 41` 但 `lines.len() == 40`).**不要为了"对齐"去给 `get_lines` 补空行**,那会让上述测试和 `list_len()` 语义同时崩.
- 上面那条不成对的 1 行,正是历史 bug 的源头(§9 坑 2),守卫写在 `ensure_range` 里,不在引擎里.
- **某一个字节偏移是第几行,只能问 `BlockIndex`**(见 §9 坑 14).`LineIndexer` 在 10MB 以上是稀疏采样,`find_line_at_offset` 就是 `offset / avg_line_length`:行宽不一致时会偏几万行,而且误差一路继承下去.`text_ops::search_file` 的计数 pass 顺路产出块表(32KB/块)挂到 `FileSession` 上,搜索结果与 `line_count()` 都从它取;`count_lines_accurate` 只剩"表还没建好"这一条退路.
- 替换走 `text_ops::replace_text` → `session::perform_streaming_replace`:逐行读写临时文件、`.bak` 兜底、原子改名;**行**是匹配单位,正则不跨行;`use_regex=true` 时在 `perform_streaming_replace` 里编译一次 `Regex` 并在每行上跑 `replace_all`/`replace`.

---

## 7. UI 层约定

- **颜色只能来自 `cx.theme()` 或 `theme::*`**.视图里出现十六进制就是错.色板集中在 `theme.rs`,派生量(`match_wash`、`hairline`、`gutter`)也是函数,便于跟主题一起变.
- **每个控件样式读自己那组 token,不读它"叫"的那个语义色.** `Button::danger` 画的是 `button_danger` / `button_danger_foreground`(以及 hover/active),不是 `danger`.`ThemeColor` 的未赋值字段是**全透明**的,所以漏一组就等于画了一个占位但看不见的按钮(§9 坑 8).改完色板跑 `every_button_style_has_a_visible_colour`.
- **主题切换必须分两步**:`Theme::change(mode, ..)` 先加载该模式的注册主题(顺带设置 `mode`),再用一次 `Theme::update` 铺我们自己的 `colors`.`change` 的加载**会覆盖 colors**,写在同一个闭包里等于白写.用 `change` 而不是 `update` 设 `mode`,是因为它即使 mode 没变也会重新加载——启动时 mode 恰好等于 `ThemeMode::default()`,用 `update` 会跳过加载,第一个调色板就和后续的不一致(§9 坑 1).
- **对话框一律走 `window.open_dialog`**(scrim、焦点陷阱、Esc、焦点恢复都由它管),`find_panel.rs` 只画字段.
- **对话框里的受控组件每帧都要读实时状态,不能用 `open()` 时捕获的快照.** builder 每帧重跑,但闭包捕获的 `bool` 是打开那一刻的副本:`Checkbox` 画 `checked`、点击上报**相反值**,于是勾选框永远不显示勾、每次点击都上报 `true`(§9 坑 7).正确写法是 `weak.upgrade()?.read(cx)`.
- **勾选框的文字是控件的一部分.** `flag()` 把 `on_click` 挂在包住 `Label` 的 `div` 上、按 `!checked` 取反,点击文字与点击方框同一语义;`div` 同时带 id 和 `.test_support()`(后者是组件自身也在用的注册方式,否则测试点不到它).不要在父容器上挂点击——点方框时会冒泡上去,一次点击变成两次取反.
- 面板数据用 `PanelContext` **按值传递**.持有 `&mut PeekApp` 时**不要** `entity.read(cx)` 同一个 app,会触发 GPUI 的 double-borrow panic.
- 快捷键链路:`main.rs` 的 `KeyBinding` → `lib.rs` 的 `actions!` → `main_view` 根节点 `on_action`.根节点的 `on_action` 是 **capture** 语义,否则 `InputState` 会在冒泡阶段吞掉 `Ctrl+F/H/G`.
- **网格里的一行是可选中文本,不是画上去的字形.** 每一行用 `gpui_kit::base::SelectableText`(`ElementId` = `("line", ix)`,用绝对行号,滚动时不换身份)而不是 `StyledText`:由此获得窗口级文本选择(拖选、双击选词、三击选整行)与 `Ctrl+C`.复制链路不在本仓库里——base `Root` 挂了 `TextSelectionLayer` 并把 `ctrl-c` 绑到 `Copy`,它取 `TextSelection::selected_text` 写剪贴板;`Ctrl+C` 落在输入框里时由输入框自己的 `Input` context 先接走,不会串到网格.选区底色用 `theme::selection_wash`(=`theme.selection` 的 35%):`selection` 本身是实心琥珀,直接铺会和"当前命中"的实心块撞脸.`views::tests::dragging_over_the_grid_selects_and_copies_text` 钉住"拖选出来的就是 Ctrl+C 复制到的".
- **点行号是"选中整行"的第二条路径**(`selected_row`).行号格子 `("gutter", ix)` 的点击把该行记进 `selected_row`,整行铺 `selection_wash`;**选中的行在 `.hover` 里不再上色**(否则 hover 盖住 wash,见 §9 坑 9),行号格子也不再画自己的 `gutter` 底,色带从行号连到文字;`Ctrl+C` 由 `main_view` 根节点的 `on_action::<input::Copy>` 处理:没有真实文本选择时才复制这一行.**Action 监听器默认消费 action**——不复制时必须 `cx.propagate()`,否则 base `Root` 的复制永远收不到,拖选复制会静默失效(踩过一次).反过来,在文本列按下(`("line-text", ix)` 的 `on_mouse_down`)或 `reveal_line`(箭头步进/结果行点击/跳行)都会清掉 `selected_row`,两条"选择"不会同时亮.
- **标题栏是自己画的,一行 36px**(`title_bar`).`WindowOptions.titlebar.appears_transparent = true` 让 Windows 不再绘制非客户区标题栏,于是原来的"系统标题栏 32 + 工具栏 32"合成一行:
  - A 段 = 六个动作(打开/查找/替换/跳到行/列筛选/标记),`Button::ghost().small().icon()` 24×24,图标 16px、1.5 描边,提示里带快捷键,`pl 8 / pr 4`.**按钮 id 保持 `open`/`find`/`replace`/`goto`/`filter`/`bookmark`**,`the_toolbar_buttons_are_evenly_spaced` 还在盯它们.
  - B 段 = `表格 ▾`(只对 CSV 出现).触发器显示当前表现(`表格`/`文本`),菜单里是「视图」两行(`("menu-view", ix)`,当前项带勾)+ 分隔线 + 「分隔符」五行(`("menu-delimiter", ix)`).视图与分隔符都只影响表格表现,所以合成一个菜单.它放在路径**左边**:右侧的编码/主题/窗口按钮比左侧动作组宽得多,放在右边会把居中的路径明显推左(实测偏 70px;放左边后约 14px).
  - C 段 = 路径居中的拖拽区(`title-path`,flex_1).没有 `Peek` 字标,路径是这一行唯一的主体:目录 muted、叶子正文色;超宽时目录先缩(`flex_shrink(999.)`),文件名保留(`flex_shrink(1.)`).整段挂 `WindowControlArea::Drag`,**路径两侧的空白也能拖动窗口**,双击最大化由系统处理.
  - D 段 = `编码 ▾` + 主题 + 三个窗口按钮 46×35,`WindowControlArea::{Min,Max,Close}`,关闭 hover 用 `danger`;点击处理只是非 Windows 平台的兜底,Windows 上走系统.
  - **路径居中的做法**:拖拽区 `justify_center`,里面的路径块 `min_w_0` 按内容宽度收缩;`the_title_bar_holds_everything_in_one_row` 断言路径块中心与拖拽区中心相差 <1px,且顺序是 动作 → 表格▾ → 路径 → 编码 → 主题.
  - **窗口没有系统描边**:系统开着「强调色用于标题栏和窗口边框」时,Windows 会给带原生边框的窗口描一圈 1px 强调色线(浅色下是一条蓝线,出现在左/右/下边缘).`platform::boot` 启动时调 `platform::window::remove_os_border`:Win11 用 `DWMWA_BORDER_COLOR = DWMWA_COLOR_NONE`;该属性在 Win10 上调用失败,退回 `DWMWA_NCRENDERING_POLICY = DWMNCRP_DISABLED`(代价见 §12).窗口缩放命中由 GPUI 自己的 `WM_NCHITTEST` 算,不依赖 DWM 的非客户区渲染.
  - **下拉是 `deferred` 之外的普通绝对层**:触发器在 prepaint 里用 `canvas` 记下自己的窗口坐标(`title_anchors`),弹层由根视图按这个坐标 `absolute().left(x).top(TITLE_BAR_HEIGHT+2)`,因为它是根节点的最后一个子节点,所以画在网格之上.`title_menu` 打开时根节点还插一层 `title-menu-scrim`(从 36px 往下,带 `.occlude()`),点别处就关,且点击/悬停都不会漏到下面的网格(§9 坑 12).**弹层自己也必须 `.occlude()`**:否则 scrim 在弹层底下仍算 hovered,按下就先把弹层关了,弹层里的 `Button`(click 落在 mouse-up)永远收不到(§9 坑 15).
  - 打开下拉时把焦点收回到 `focus_handle`:否则插入符可能停在查找框里,`Esc` 会被输入框自己的绑定吃掉,`close_panel` 收不到.`close_panel` 的第一件事就是关下拉,`Esc` 因此先关弹层再关条.
- **表格模式(`ViewMode::Table`)是另一套选择模型**.`.csv`/`.tsv` 打开自动进入:表头固定 28px、行号槽用 absolute 覆盖层冻结(只读 `base_handle.offset()`,不读文件),单元格按列宽排布.
  - 表头/行号槽是**纯布局层**:表头按 `offset().x` 平移,行号槽按 `offset().y` 定位;不要在渲染里取行、读磁盘或改 `window_start`.
  - **`offset()` 是"内容被平移了多少",所以它是负的**(向下/向右滚过之后).表头直接用它做 `ml`(`ml(px(offset.x))`,不要取反,§9 坑 10);行号槽要**先取反**得到 `scroll_top = -offset().y`,再 `floor` 成行号 + 取余做亚行位移.对它做 `as usize` 会饱和到 0(负数浮点转整数不是回绕),行号就永远停在文件开头——"序号总比内容晚一行"的成因.
  - 行号槽只画"够铺满视口"的行数:行数从 `base_handle.bounds().size.height / ROW_HEIGHT` 算,并保底 60 行(首帧列表还没上报视口).不要再写死 60:高分屏上会算不够,号列在半屏处断掉.
  - 表头占第 1 行,列表从第 2 行开始:`table_header_offset()` 是 1,`ensure_range` 收到的是 `range + offset`,`reveal_line` 的 `scroll_to_item` 减回去.
  - **选区的行号是"单元格的行键" `ix + offset`**(有表头时就是原文件行;筛选时 `offset` 为 0,即保留行下标).`select_cell`/`select_row` 存的、`selection_tsv`/`selected_block`/`bookmark_target` 读的都是它.行号槽的循环变量是**列表下标** `list_ix`,比行键小一个表头偏移——把它直接传给 `select_row` 或拿来和 `selection.top()` 比,点击"4"就会选中第 3 行的内容(§9 坑 10).
  - 单元格是选择单位:单击选中、`Shift` 单击扩成矩形、按住拖动继续扩;`Ctrl+C` 走 `selection_tsv()` 复制 TSV(`get_lines` 的窗口外那一截会被截断);状态栏左显示"已选 R 行 × C 列".
  - 表格模式**没有**自由文本拖选(与 `SelectableText` 互斥);`Ctrl+Shift+T` 或工具栏切回 `Text` 恢复原文选择.
  - 表头只显示列名与对齐方式,不响应点击:列统计已删除(整文件扫描太耗内存,统计另有工具),因此没有选中列,也没有表头下的横线.
  - 底部面板是匹配/书签两个标签,`bottom_open` 控制显隐;`clear-search` 这个 id 仍在关闭按钮上(测试用).
- **列筛选改变了"列表下标"的含义**.`filter.is_some()` 时 `list_len()` = 保留行数,`window_start` 是保留行下标,`line_at` 仍在列表空间;`absolute_row` 是唯一的翻译函数,行号槽/状态栏用 `line_number_at` 显示原文件行号.列表的行由 `load_filtered_window` 按字节偏移读取(`text_ops::read_lines_at_offsets`),不经过 `get_lines`,也不要求精确行号索引.
  - 筛选扫描(`text_ops::filter_file`)只保留 `line + offset`,上限 200 万行;UTF-16 直接拒绝.
  - `Esc` / 关闭条 = 清空筛选并回到当前保留行对应的原文件行;打开查找会先关筛选,两者不叠加.
  - 单元格选区/书签都按"列表下标"或"原行号"各自存储:选区跟列表走,书签跟文件走,`bookmark_target` 负责翻译.
- **查找/替换/跳转住在网格上方的条里，不是弹窗**（`Panel::{Find,Replace,Goto}` 走 `Panel::is_strip()`，只有编码还是对话框）。原因：模态盖住的正是被搜索的行，且焦点陷阱让网格不可用。条内交互：
  - 输入即搜，**搜的就是整个文件**（`Change` 订阅 → `search_whole_file`）。没有「当前窗口」这种范围：曾经有两条搜索路径，命中数和结果列表一滚动就对不上，而 `SearchEngine` 本来就是 GB 文件能搜的前提。同一时刻只跑一个扫描（`searching`），扫描期间的新改动由完成回调处理——它拿「查询 + `case_sensitive` + `use_regex`」跟启动时比对，变过就按最新的一次重跑，所以最后一个 pattern 一定赢
  - 查找/替换是同一个条的两行，字段左边的 `find-mode` 按钮切换（图标即去向：`Replace` 表示去替换、`Search` 表示回查找）;工具栏的 `Ctrl+F`/`Ctrl+H` 只是从外面选模式。原来的「全文件」按钮已删——唯一的搜索就是全文件
  - `↑` / `↓` = `step_match` 上一个/下一个，循环;结果行点击用 `reveal_line`（不关条），只有「跳转」按钮式的 `goto_line_number` 才关;点结果行的同时把 `current_match` 指到那一行，网格与结果面板因此永远报同一个"当前命中"
  - **耗时住在状态栏左侧,不在查找条里**。`1,284 处匹配 · 632 ms` 是一句话的两半(多少、多久),所以它接在 `status` 后面,用 `·` 连成一组(组内 7px),数字用 mono。查找条一像素都不改:放进去就要给数字留固定宽度,`↑↓` 会被推走。
    - 只在"上屏的那一轮"报数:扫描途中改了查询/flag,完成回调走 `moved_on` 重新扫描,**旧扫描的耗时直接丢掉**,不写进状态(`views::tests::an_abandoned_scan_reports_no_duration`).
    - 扫描中两处必须说同一句话:状态栏"查找中 · 0.42 s",查找条计数也是"查找中"(不能一边说查找中、一边把 0 命中染红成"无匹配").
    - 耗时与命中同生共死:清空查询、开新文件、切标签、换编码、替换写回、列筛选重置,每一处 `matches.clear()` 旁边都必须有 `find_timing.clear()`;否则新文件会继承上一个文件的毫秒数(`views::tests::the_timing_line_reads_as_one_sentence`、`a_rewritten_file_drops_the_previous_duration`).
    - 正则编译失败报"失败"且**不报耗时**:没有发生扫描,报 0 ms 会误导;那次失败也清掉旧命中。
    - **左槽只有一个,归属由 `status_left()` 一处决定**,`StatusLeft` 三选一(选区摘要 / 查找读数 / 普通消息)。裁决不看"谁更具体",看**谁是最新动作**(`status_claim`):扫描在飞永远归查找;否则上次点单元格就归选区、上次在查找条里输入就归查找。旧规则「选区无条件优先」在表格里是致命的——点一下单元格就留下 1×1 选区,而搜索路径从不清它,于是之后每次查找都被 `已选 1 行 × 1 列` 顶掉,看起来像"查找没反应"。三处交接点必须成对:点单元格 / `select_row` → `StatusClaim::Selection`;`search_whole_file` / `_blocking` 起步 → `claim_status_for_search()`;关条时若有选区 → 还回 `Selection`,`open_panel(Panel::Find)` 时若有读数 → 再取回 `Search`(`views::tests::a_selected_cell_does_not_hide_the_scan_readout`,把 `selection_owns_status_bar` 改回恒真即失败)。
  - **当前命中必须与其它命中长得不一样**：网格里 `matches[current_match]` 的那一段画实心 `warning` 底 + `warning_foreground` 字，其余命中仍是 `theme::match_wash` 的淡底;对应行在结果面板里带 `match_line_wash`。`current_hit()` 返回 `(行号, 行内字节区间)`，网格拿它跟 `Matcher::ranges` 重算出来的区间逐字比对——**换单位（字符而非字节）会让所有命中看起来一样，而测试不点界面就发现不了**，`views::tests::the_current_hit_is_the_range_the_grid_highlights` 用行首多字节字符钉住这件事
  - `↑` / `↓` 与 `Esc` 一样在条的容器上用 `on_key_down` 先截（输入框把 `up`/`down` 绑给了 `MoveUp`/`MoveDown`）;带修饰键的箭头（`Shift+↑` 等）与「跳转」面板不截
  - `Enter` 在查询框里重跑整文件搜索（与输入时的那次扫描合流），**不**收起条也**不**走命中——改一个字符就要再按一次 Enter，收起条等于每次都得重开 `Ctrl+F`;收起只有 `Esc` 与 × ;两个 flag 开关（`Aa` / `.*`）是组件的 `Toggle`（受控 `checked(true/false)`），点击后同样触发整文件重搜，它们的 tooltip 和按钮一样由托管 tooltip 定位在触发元素正上方;裸 `div().tooltip(..)` 是 GPUI 原生 tooltip，跟着鼠标走，别用
  - `Esc` 必须在条的容器上用 `on_key_down` 先行拦截（`cx.stop_propagation()` + `close_panel`）——输入框自己的 `escape` 绑定（`Input` context）比作用域绑定优先级高，`KeyBinding::new(.., Some("PeekFind"))` 抢不过它，别再走那条路
  - 收起条时 `close_panel` 把焦点还给 `self.focus_handle`，否则下一次 `Ctrl+F` 落空
- ⚠️ **Action 名不等于行为**:`CloseTab` 实际执行的是 `close_panel`(`Ctrl+W`、`Ctrl+F4`、`Esc` 都只关面板).**关标签页只有标签上的 × 按钮**(`close_tab`).README 的「关闭 Ctrl+W」是历史文案.
- ⚠️ **在辅助函数里构造的、会进 a11y 树的元素(带 role 的 `Label`、`Button`、`Checkbox`)必须给显式 id.** GPUI 对没写 id 的元素用**源码位置**当 `ElementId`;同一个辅助函数被调用两次,两个元素就共用一个 id(§9 坑 6,会直接崩进程).`Checkbox::new("peek-case")`、`Label::new(..).id("peek-case-label")` 这种写法是必需的,不是冗余.
- 同理:**同一帧不要重复 `open_panel` 同一个面板**.两个同名对话框里的元素 id 会撞在一起,后果同上.

---

## 8. 测试约定

- 用 `gpui_kit::open_window` 建窗口,**不要** `TestAppContext::add_window_view`--后者不注册 per-window component state,任何对话框都会 panic("component window state is missing").0.13 起它是**异步**的:`views::tests::boot()` 把 `(window.window_handle(), view)` 回填进 `Rc<RefCell<_>>`,再用 `cx.dispatcher.tick(false)` 循环等到填上.
- **不要对 `Task` 用 `block_on`**:测试调度器会直接 `panic!("Parking forbidden")`.要等异步结果就 tick 循环(带 10s 死线),或者走 `settle()`.
- `settle(app, cx, pred)`:后台读取跑在真实线程上,靠 `tick(false)` + 5ms sleep 给墙钟时间.判断条件不成立超过 10s 直接断言失败.
- `drain(cx)`:有上限的 tick 循环(300),返回"干过活的 tick 数".**livelock 会断言失败,不会挂死.**
- **不要用 `VisualTestContext::run_until_parked()`**.本应用有持续重绘,它可能永不返回(历史上把整个套件挂了 14 分钟才被杀).
- 测试模块**不要** `use gpui_kit::*`:glob 会把 `gpui::test` 带进作用域,shadow `#[test]`,报 "recursion limit reached".逐个名字导入.
- 测试用 `#[gpui_kit::test]`,参数是 `&mut TestAppContext`;收尾调 `teardown(&mut cx)`(先 `remove_window`,否则进程不退出).

---

## 9. 坑档案(症状 → 根因 → 守卫 → 测试)

**坑 1:深色模式切不动.**
`theme::install` 只写 `theme.colors` 不写 `theme.mode`;`ThemeMode` 默认 `Light`,于是 `toggle` 每次算出 "Dark"、又装一遍深色,画面不变、图标还反着.
→ 守卫:`install` 用 `Theme::change(mode, ..)` 加载注册主题(同时设好 `mode`),再第二次 `update` 铺色板.
→ 测试:`views::tests::toggling_the_theme_flips_the_mode_and_the_palette`、`installing_light_lands_on_a_light_page`(后者断言两个模式的 page 色值,盯住"启动即浅色"这条路径).

**坑 2:打开比视口矮的文件 / 滚到文末 → CPU 占满、每帧重读磁盘.**
两个源同时存在:(a)`UniformList::measure_item` 每帧用 `ix..ix+1`(默认 `0..1`)调**同一个 item builder** 量行高,`ensure_range` 把"量第 0 行"当成"用户滚到第 0 行",把窗口拉回顶部;(b)§6 那条多出来的行让"未覆盖"永远成立,于是每帧重读同一段.
→ 守卫(`ensure_range`):`range.end - range.start <= 1` 直接返回(测量不是滚动);`window_reaches_end()` + 请求起点在窗口内 → 直接返回(没事可读).
→ 测试:`a_file_shorter_than_the_viewport_settles`、`jumping_to_the_last_line_settles`、`a_viewport_beyond_the_window_loads_but_a_measurement_does_not`(后者同时证明真实翻页没被误杀).
→ **推论:不要在 `uniform_list` 的 item 闭包里做 IO 或改窗口状态,那个闭包同时被测量调用.**

**坑 3:测试套件挂死而不是失败.** 见 §8 的 `run_until_parked` 与 `drain`.

**坑 4:关窗后 exe 仍被占用,下次 `cargo run` 链接报 `LNK1104: 无法打开文件`.**
关窗现在是"保存工作区并退出"(`QuitMode::LastWindowClosed` + `on_window_should_close` 返回 `true`).如果仍报占用,说明有一个没退干净的 `peek.exe`(常见于调试中断),先用任务管理器结束它.

**坑 5:本机沙箱里的 `git rm -r` 会波及无关文件.** 实测一条命令指定 8 个路径,导致 278 个无关的已跟踪文件从工作区消失.删文件用 `rm -f` 逐个/小批量,每步 `git status --short` 核对数量.

**坑 6:点「查找」直接闪退,报 `Duplicate a11y node id`.**
`find_panel.rs` 的 `flag()` 里 `Label::new(text)` 没写 id → GPUI 退回用源码位置当 `ElementId`;`flag()` 被调用两次(区分大小写 / 正则),两个 `Label` 拿到同一个 id、同一个父路径,于是同一个 a11y 节点被推两次.debug 构建里 `A11yNodeBuilder::can_push` 直接 panic(`0xc0000409`),release 里会静默丢节点.
→ 守卫:`flag()` 增加 `label_id` 参数,`Label::new(text).id(label_id)`.
→ **测试测不出来**:`#[gpui_kit::test]` 的窗口从不激活 a11y(它由 AccessKit 在系统有 AT 客户端时点亮),所以所有测试全绿也照样崩.复查方式:临时把 `gpui-pre/src/window.rs` 里的 `a11y_active_flag` 初始值改成 `true`、`cargo clean -p gpui-pre` 后重建,再手动点开每个面板(或让启动代码直接 `open_panel`);确认无 `Duplicate a11y node id` 后**务必还原**该文件并再 `cargo clean -p gpui-pre` 一次(cargo 不会因为 registry 源码被改而自动重编).
→ 已按此方法验过四个面板(find/replace/goto/encoding)且同时打开 30 行文件(覆盖行网格).

**坑 7:「区分大小写」「正则表达式」两个勾选框点了没反应.**
`find_panel::open` 的 builder 闭包捕获了 `case_sensitive` / `use_regex` 两个 `bool`,它们是**打开对话框那一刻**的副本.`Checkbox` 是受控元素:画 `checked`、点击上报相反值.于是每次都拿 `false` 去画 → 永远不显示勾;每次点击都算出 `true` → 第二次也点不回 `false`,看起来就是"死"的(但搜索其实真的用了 `true`).
→ 守卫:builder 每帧 `weak_for_build.upgrade()?.read(cx)` 读实时值,快照只当兜底.
→ 测试:`views::tests::the_find_flags_toggle_from_live_state`(点一次开、重画后点第二次关,验证两个 flag 互不牵连,最后点文字同样能开关).去掉守卫后该测试立即失败.

**坑 8:「替换全部」按钮看不见,于是「当前窗口 / 整个文件」离右边缘差一截.**
`theme.rs` 只给 `danger` / `danger_foreground` 赋了值,没有 `button_danger` 一组.`Button::danger` 画的是 `button_danger`,而 `ThemeColor` 未赋值的字段是 **alpha = 0**,于是这个按钮透明、但仍占位——它一直压在最右边,把两个可见按钮挡在了离边缘 50px 的地方.用户看到的"按钮没靠右"其实是"右边有个隐形按钮".
→ 守卫:`theme.rs` 里把 `button` / `button_primary` / `button_secondary` / `button_danger` / `button_warning` / `button_success` / `button_info` 各组的 base+hover+active+foreground 全部赋值(两套色板都要),语义色也补齐 `*_hover` / `*_active`.
→ 测试:`views::tests::every_button_style_has_a_visible_colour`(逐组断言 alpha > 0,去掉任意一组立刻失败)、`the_scope_buttons_keep_the_right_edge`(有无危险按钮时,「整个文件」的右边缘必须一致).

**坑 9:点行号后整行不变色,按一下 `Ctrl+C` 才"好".**
行背景走 `.when(picked, bg(selection_wash))`,同一行还有 `.hover(bg(list_hover))`.hover 是**状态样式,永远画在基样式之上**,而刚点完行号时光标正停在这一行,于是 wash 被 hover 盖住;按键之后看起来"变对了",是因为 GPUI 默认在键盘输入后抑制 hover(直到下一次鼠标移动),hover 一撤,基样式才露出来.两个症状(点了没反应、按键才变色)是同一个原因.
→ 守卫:`.hover` 闭包里判断 `picked`,选中的行不再画 hover;行号格子在选中时也不画自己的 `gutter` 底(否则那一列的悬停/底色会截断色带),让 wash 从行号一直铺到文字.
→ 测试:`views::tests::a_picked_row_shows_its_wash_while_hovered`(先让鼠标停在该行,再点行号,直接读 `painted_quads` 里这一行的填充色).把 `.hover` 改回无条件上色,该断言立即失败——这类"画出来才知道"的 bug,状态断言是抓不住的.

**坑 10:表格模式里序号总比内容晚一行;拖横向滚动条时表头往反方向跑;点序号 4 却选中第 3 行的内容.**
三个独立错误,都出在"冻结层"跟列表对不齐的地方.
(a) 行号槽:`offset().y` 滚下去之后是**负数**,`rows_scrolled as usize` 会饱和成 0(浮点转整数是截断+饱和,不是回绕/补码),于是 `first` 恒为 0、`frac` 恒为负的亚行余量(还被 `mt(px(-frac))` 变成向下推),行号永远从文件第一行开始画.表现:小滚一格正好晚一行,滚得越多差得越远.
(b) 表头:列表把内容画在 `origin + offset.x`,所以表头也应该 `ml(px(offset.x))`;写成 `ml(px(-offset.x))` 之后表头与列反向平移,拖动条时"表头跟着动"且差距累加.
(c) 行号槽的点击与高亮用的是循环变量 `list_ix`(列表下标),而单元格/`select_row`/`selection_tsv` 用的是**行键 `ix + offset`**;有表头时两者差 1,于是点"4"存下的是 3 —— 内容行全被上移一格(§7 的"选区的行号"那条).
→ 守卫:`scroll_top = (-offset().y)` 取正后再 `floor` + 取余;表头直接用 `offset().x`;行号槽统一用 `row = list_ix + offset` 做 `select_row` 与 `picked` 判据(`line` 只用于显示和书签比对,筛选时走 `absolute_row`).号列行数按视口高度算(见 §7).
→ 测试:`views::tests::the_frozen_numbers_track_their_rows_while_the_table_scrolls`(在 `0 / -24 / -100 / -1036` 四个位置逐行比 `("tgutter", ix)` 与 `("trow", ix+1)` 的 y,含亚行,差 >0.5px 即失败)、`the_frozen_header_follows_the_columns_sideways`(在四个横向偏移下比 `("th", col)` 与 `("cell", 1024+col)` 的 x)、`clicking_a_table_row_number_picks_that_row`(点 `("tgutter", 2)` 后断言 `selection.focus.row == 3`、`selection_tsv()` 是那一行的记录,并从 `painted_quads` 断言 wash 落在第 4 行/号 4 上而不是上面一行).三者都**取元素布局 bounds 或画出来的色块**,不是状态断言;把任一处改回去立即失败(报 `-24 时行号在 140px 而单元格在 92px` / `表头在 130px 而列在 30px` / `focus.row 是 2 期望 3`).

**坑 11:自绘标题栏上线时的三个"静默"问题.**
(a) 图标空白:`gpui_kit::assets::Assets` 只打包 `default-icons.txt` 里那 106 个 lucide 图标,而 `IconName` 枚举覆盖全部 1800+.用到未打包的名字时 GPUI **什么都不画也不报错**(只有 debug 构建里 `warn_missing_icon` 会给一条 tracing 警告,而测试里没有订阅者).`icons/funnel.svg`、`icons/bookmark.svg`、`icons/corner-down-right.svg`、`icons/arrow-left-right.svg`、`icons/x.svg` 都不在默认集里.
→ 守卫:`src/assets.rs` 的 `Assets` 先答自己的四个图标、其余转交 kit;`main.rs` 换成 `peek::assets::Assets`.
→ 测试:`views::tests::the_title_bar_icons_are_bundled`(逐个 `Assets.load(path)`,缺一个就报路径).
(b) 弹层位置:`deferred(anchored().position(..))` 的坐标是"deferred 元素在父容器里的位置 + position",不是窗口坐标;放在行内时菜单会飘到行中间往下 30px.
→ 守卫:触发器用 `canvas(|bounds, ..| 写 title_anchors)` 量到窗口坐标,弹层放**根节点最后**,`absolute().left(x).top(36+2)`.
→ 测试:`the_table_menu_rehangs_and_resplits_the_table`(菜单左边 == 触发器左边、上边 == `TITLE_BAR_HEIGHT+2`).
(c) `Esc` 落空:焦点在查找框里时,输入框自己的 `escape` 绑定先吃掉按键,`close_panel` 根本收不到(条容器上的 `on_key_down` 也救不了,焦点不在条里).
→ 守卫:打开下拉时 `focus_handle.focus(window, cx)`(弹层接管键盘),`close_panel` 第一件事是 `close_title_menu`.
→ 测试:`escape_closes_the_dropdown_before_the_strip`(直接派发 `CloseTab`,因为键位表在 `main.rs`、测试 harness 没装).

**坑 12:选完分隔符,下面那一格亮起来(像 hover).**
`title-menu-scrim` 只是一层透明的绝对 div,不加 `.occlude()` 时 GPUI 的命中测试会把**它下面的所有 hitbox 也列进去**:点击菜单项的那次 mouse-down 会一路走到网格,把光标下那个单元格 `select_cell` 了.于是分隔符换好了,同时某格带上了 `selection_wash`(以及行号槽那条),看起来像"内容被 hover".编码下拉看不出来,是因为重开文件时 `TabState::from_info` 把整张表的选区一起换掉了.
→ 守卫:scrim 加 `.occlude()`(`HitboxBehavior::BlockMouse`),命中的 hitbox 列表在 scrim 处截断;顺带菜单打开期间网格也不再有 hover.
→ 测试:`views::tests::picking_a_delimiter_does_not_press_the_cell_beneath_the_menu`(用宽列让菜单项正压在单元格上;点完后断言 `table.selection == None` 且 `painted_quads` 里没有 `selection_wash`).去掉 `.occlude()` 立即失败在 `table.selection`.

**坑 13:查过一次 GB 级文件后,内存一直占着,只有关应用才降.**
`search_whole_file` 的计数阶段把整份文件从头扫到尾,每一页都经 `FileSession` 的 mmap 读进**工作集**;而映射跟标签页同寿,Windows 在内存宽裕时又不会主动裁剪,于是任务管理器里那几百 MB 一直挂着,直到关标签页或退进程.实测 512MB 文件扫一遍:工作集 82MB → 607MB,**私有内存只涨 12MB**——是文件页,不是堆泄漏.另一路 24 线程 ×(4MB 批次 + 4MB string)是峰值,释放后回落(私有 +192MB → 回到基线).
→ 守卫:`text_ops::search_file` 的两个出口(0 命中提前返回、正常返回)各调一次 `mem::trim_working_set()`(`EmptyWorkingSet`).页之后从 standby 软故障回来,不读磁盘,所以滚动不会卡.
→ **无测试**:工作集是进程级 OS 状态,`cargo test` 摸不到.回归方式是真跑一次 `cargo run -p peek`,搜一个大文件,再看任务管理器;删掉那次调用,内存立刻回到"只增不减".连带结论:**别把整文件扫描塞进会长期驻留的会话里**,统计类功能(已删的列统计)就是踩这个才删的.

**坑 14:大文件的搜索结果行号比真实行号小几万,而且越往后偏得越多.**
`LineIndexer::index_file` 只在 ≤10MB 时建全量索引,更大就走 `sparse_sample_index`:只记"每 10MB 一个采样点",行号靠 `find_line_at_offset` 的 `offset / avg_line_length` 估.`count_lines_accurate` 拿这个估算当**起点**再从估算位置数换行,于是误差不是局部抖动,而是从第一次偏差开始整段继承——搜索面板、结果行点击、状态栏总行数全跟着错.实测 24MB 文件(前 12MB 行宽 50B、后 12MB 行宽 500B):偏移 13,631,488 处真实行号 243,262,估算 149,946,**差 93,316 行**.测试抓不到是因为所有用例都小于 10MB,走的是全量索引.
→ 守卫:`large-text-core/src/block_index.rs` 的 `BlockIndex`(32KB/块,块首累计行号),由 `search_engine::count_matches` 在本来就有的全文件扫描里顺路统计,`search_file` 组装后挂进 `FileSession`;`line_at`/`line_from` 二选一,`line_count()` 也改读它.`count_lines_accurate` 退回"表还没建好"的兜底.
→ 测试:`text_ops::tests::search_reports_true_line_numbers_on_a_file_too_big_to_index`(12MB 宽窄混排,逐行核对行号并核对总数 110,001)、`views::tests::a_search_on_a_big_file_replaces_the_estimated_line_count`(改前 `tab.line_count` 是估算,改后是精确值)、`block_index` 的 5 个单测(跨块边界、UTF-16、前进游标).把 `block_index` 从 `search_file` 里摘掉,前两条立即失败.
→ 注意:`BlockIndex` 只在"计数 pass 覆盖了全部块"时才组装,部分覆盖一律丢弃——半张表看起来精确,比没有表更危险.

**坑 15:更新卡片里所有按钮都是死键「下载更新」点了没反应.**
scrim 的 `HitboxBehavior::BlockMouse` 只截断**它下面**的 hitbox,scrim 自己仍被算作 hovered(`Window::hit_test` 的 `hover_hitbox_count` 在最后被置成 `ids.len()`,包含这个 BlockMouse 的那个),所以它的 `on_mouse_down` 在弹层里也会触发:mouse-down 先把弹层关掉,`Button` 的 click 等到 mouse-up 时已经没有可命中的 hitbox(`div.rs` 的 click 判定是 `pending_mouse_down.is_some() && hitbox.is_hovered(window)`),`on_click` 一次都不跑.表现是卡片里的下载/安装/再次检查/取消全是死键;表格菜单看不出来,因为它的行走 `on_mouse_down`,按下那一刻就生效.
→ 守卫:`title_popup` 的 `div().id("title-popup")` 加 `.occlude()`,命中列表在弹层处截断,scrim 不再 hovered、不再收事件;弹层内部空白因此也不会把卡片关掉,卡片外仍然靠 scrim 关.
→ 测试:`views::tests::a_button_inside_the_title_popup_receives_the_click`(点「下载更新」必须进 `Downloading` 且卡片还开着;点卡片内部空白不关卡片;点网格行仍关卡片).去掉 `.occlude()` 立即失败在"点击「下载更新」必须真的开始下载".

---

## 10. 代码风格硬约束

- **2 空格缩进**,行长不硬性(现存最长约 118 列).仓库**有** `rustfmt.toml`(`tab_spaces = 2`),但代码是手写风格:2026-12-12 实测 `cargo fmt --check` 在 24 个文件上仍有数千行 diff(最密集的是 `views/tests.rs`、`main_view.rs`、`app.rs`).**不要跑 `cargo fmt`**,那会把整个仓库重排成噪音.
- 注释写"为什么"(英文),用户可见字符串用中文.已有注释里引用的旧实现(React/Tauri)是**历史对照**,不是待办.
- 错误用 `anyhow::Result`;UI 线程不做磁盘 IO;非测试代码既不 `unwrap()` 也不 `expect()`(开窗失败只 `log::error!` 后返回,界面此时还不存在).
- 平台分支:`#[cfg(windows)]` 之外**必须**留可用的 fallback,因为只有 Windows 被实测.
- 依赖克制:目前只有 `gpui-kit`、`tray-icon`、`png`、`encoding_rs(_io)`、`regex`、`log`、`env_logger`、`anyhow`、`windows`/`raw-window-handle`,以及更新链路的 `serde`/`serde_json`/`semver`/`minisign-verify`/`ureq`;build-dependencies 只有 `embed-resource`(嵌图标).加依赖前先问一下.

---

## 11. 常见改动落点

| 想改 | 去这几个文件 |
|---|---|
| 行网格的样子(行高、行号列、命中高亮、拖选复制) | `views/main_view.rs`(`ROW_HEIGHT`、`GUTTER_WIDTH`、`line_grid`)+ `theme.rs` 的派生函数 |
| 表格模式(表头、列宽、冻结行号、单元格选区) | `views/main_view.rs` 的 `table_area`/`table_header`/`table_list`/`table_gutter` + `app.rs` 的 `CellRange`/`table_header_offset` |
| CSV 分隔符、切分、列宽与数字列判定 | `crates/peek-app/src/csv.rs`(纯函数,先加单测) |
| 列统计(全文件扫描、Top 值、直方图) | 已删除;统计改用外部工具 |
| 书签(Alt+M / F2) | `app.rs` 的 `toggle_bookmark`/`step_bookmark` + 行号槽标记道 |
| 列筛选(扫描、保留行号、关闭恢复) | `text_ops::filter_file` + `app.rs` 的 `start_filter`/`clear_filter`/`load_filtered_window` + `views/find_bar.rs` 的 Filter 行 |
| 会话恢复/最近打开 | `src/session_state.rs` + `app.rs` 的 `session_snapshot`/`restore_session`;关窗与托盘退出是同步保存点 |
| 结果面板的高度与拖拽分割线 | `views/main_view.rs` 的 `body`(`v_resizable` + `resizable_panel().size/size_range`)、`results_strip` 的 `h_full`/`flex_1` |
| 行网格的滚动条 / 横向滚动 | `views/main_view.rs` 的 `grid_area`(两条 `Scrollbar` 共用列表的 `base_handle`)、`line_grid` 里 `with_width_from_item` + `ListHorizontalSizingBehavior::Unconstrained`、`app.rs` 的 `longest_line_row` |
| 窗口/任务栏图标 | `build.rs` + `peek.rc` + `icons/icon.ico` |
| 窗口系统描边(强调色 1px 线) | `platform/window.rs` 的 `remove_os_border`(由 `platform/mod.rs` 的 `boot` 在启动时调用) |
| 工具栏/标签条/状态栏文案与按钮 | `views/main_view.rs`(`toolbar`/`tab_strip`/`status_bar`/`meta_text`) |
| 查找耗时(计时、格式化、落点) | `find_timing.rs`(纯状态与格式)+ `actions.rs` 的 `search_whole_file` 计时 + `views/main_view.rs` 的 `status_bar`;`app.rs` 的 `status_bar_left()` |
| 搜索后的内存归还 | `text_ops::search_file` 两个出口的 `mem::trim_working_set()`(为什么必须有,见 §9 坑 13) |
| 某个对话框的字段与交互 | `views/find_panel.rs`(只画字段)+ `actions.rs`(`open_panel`/`close_panel` 的状态机) |
| 快捷键 | `main.rs` 的 `bind_keys` + `lib.rs` 的 `actions!` + `main_view` 的 `on_action` |
| 取窗/滚动策略 | `app.rs` 的 `ensure_range`、`load_window`、`window_reaches_end` |
| 配色 | 只改 `theme.rs`(`install`、`toggle`、`dark()`、`light()`) |
| 编码识别、行索引、搜索、替换的算法 | `crates/large-text-core/src/*`(改这里要连带跑 `text_ops` 与 `session` 的测试) |
| 托盘菜单项 | `platform/tray.rs`(`show_id` / `quit_id` + 120ms 轮询) |
| 窗口关闭行为 | `platform/mod.rs` 的 `boot` + `platform/window.rs` |

---

## 12. 已知缺口(别当成 bug 去"修")

- 仅 Windows 实测.Linux 要起托盘需给 `tray-icon` 加 `ksni` 或 `libappindicator` feature;macOS 完全未验证.
- **自动更新只认 `windows-x86_64`**:`update.rs::current_target` 对其它平台返回 `unsupported`,清单里缺该平台时面板报"没有发布 Windows 安装包",不是"已是最新".
- 更新安装器是 NSIS 向导(不静默),点"安装并退出"后应用先落盘工作区再退出;安装失败时只能手动重跑 `%LOCALAPPDATA%\Peek\updates` 里的安装包(下次启动会清空该目录).
- 主题选择、最近打开列表**不持久化**;每次启动固定浅色(`main.rs` 里 `install(cx, ThemeMode::Light)`),`Ctrl+T` 可切到深色但重启会回到浅色.
- 全局快捷键未重新实现(旧 Tauri 插件装了但前端从未注册,等于零成本丢弃).
- 「关标签页」没有键盘路径(§7 的 `CloseTab` 命名坑).
- **查找只有整文件一种范围**,所以查找行里没有「当前窗口 / 整个文件」的选择,也没有单独的「全文件」按钮;代价是输入时每次都扫整个文件(一次一个,见 §5 的 `searching`),GB 文件里打字会有可感知的等待.
- **替换只有「全部替换」**(`replace_text` 固定 `replace_all = true`),所以替换行里同样没有范围选择;`use_regex` 与「区分大小写」都真正生效.
- **替换是逐行匹配的**:`perform_streaming_replace` 用 `reader.lines()`,正则**不能跨行**(与搜索的命中单位一致).替换串在正则模式下支持 `$1` / `${name}` 引用分组,字面模式不动 `$`.正则写错时错误从 `InvalidInput` 冒到状态栏「替换失败: …」.计数是"被改动的行数",不是命中次数.
- **单击行号=选中整行,Ctrl+C 复制这一行**;单击正文是清空选区,正文里的整行复制用三击或从左拖到右.行号与"当前命中"的实心块是两套含义(前者 35% 洗色,后者实心),别把它们的底色对调.
- 两种模式的行号都已冻结:表格用 `table_gutter`,文本用 `text_gutter`,行号不再随横向滚动左移.新增滚动容器时注意滚动条 hitbox 比列表视口大(行号槽 80px / 表头 28px),必须用 `Scrollbar::scroll_size` 补偿,否则拖到头仍差一截.
- **筛选是列条件的 AND**,只支持 `列名:值` / `列名=值` / `-列名:值`;没有布尔表达式,不跨行.结果上限 200 万行,UTF-16 暂不支持.引号内换行仍按物理行处理(按记录解析未做).
- Windows 10 上为了去掉强调色描边,窗口关掉了 DWM 非客户区渲染,**因此没有系统投影**(Win11 走 `DWMWA_BORDER_COLOR`,投影保留).
- **会话文件**在 `%APPDATA%\peek\session`,只恢复"上次活动的标签"的位置/书签/视图模式;其它标签重新打开时从顶部开始.测试下(`cfg!(test)`)不读写该文件.
- `docs/` 下两份迁移方案描述的是已删除的旧栈,不能当作现状依据.

---

## 13. 改完之后的验证清单

```bash
cargo test -p peek            # 122 lib + 1 集成,必须全绿,且应在 3 秒内结束(挂住 = 又 livelock 了)
cargo check -p peek --bins    # 不应有警告(profile 里的失效 package 项也算)
cargo run -p peek -- <一个 20 行内的文件>   # 短文件路径:CPU 应立刻归零
cargo run -p peek -- <一个 GB 级文件>       # 滚到末尾、跳行、搜索、替换
cargo run -p peek -- <超长行文件>          # 横向滚动:行号必须固定,正文在行号右侧被裁切
cargo run -p peek -- <一个 .csv>            # 表头/列宽、框选 Ctrl+C 贴表格、Alt+M 书签、Ctrl+L 筛选;
                                            # 再纵向滚几格(序号必须贴着内容)、拖横向条(表头必须跟着列左移)
cargo run -p peek                          # 关窗再启动:应恢复上次的文件、位置、书签与视图
# 更新链路(需要能访问 GitHub):点标题栏的刷新图标 → 检查/下载/安装;
# 卡片里的四个按钮(检查/下载/取消/安装)都要真点一遍——它们曾是死键(§9 坑 15);
# 离线时应显示"检查更新失败"而不是卡在"正在检查".
```

改动若触及 §5 的不变量或 §6 的契约,**先**补一个会失败的测试,再改实现.

动到**开窗路径或启动顺序**时,`cargo test` 不算数:测试里的窗口是靠 tick 循环喂出来的,生产走真事件循环,两条路不一样,必须真跑一次 `cargo run -p peek` 看到窗口起来.
