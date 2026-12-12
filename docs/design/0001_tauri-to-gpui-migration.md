# Peek 迁移方案：Tauri 2 → GPUI + gpui-kit

> ⚠️ **历史文档（2026-11-29 定稿）。** 下面记的是当时的依赖基线（`gpui-kit 0.11` / `gpui-pre 0.3.14` / `rustc ≥ 1.90`）和迁移路径。**现状以 [`../index.md`](../index.md) 为准**：今天已是 gpui-kit 0.13 / gpui-pre 0.3.16 / `rustc ≥ 1.100`，开窗改成异步，搜索结束会归还驻留页。不要照本文的清单改代码。

| 项 | 值 |
|---|---|
| 文档版本 | v1.0（2026-11-29） |
| 迁移范围 | `src-tauri/` + `src/`（React 前端）整体替换；`crates/large-text-core/` 保持不变 |
| 目标依赖基线 | `gpui-kit = "0.11"`（内部锁 `gpui-pre = 0.3.14`）、Rust edition 2024、`rustc ≥ 1.90`（本机 1.95.0 已通过） |
| 当前代码量 | Rust 约 1.7k 行（含 core）、TS/TSX 约 2.5k 行,合计 4252 行 |
| 预估工作量 | 单人 12-16 人日（假设已具备 Rust 基础,GPUI 为初次上手） |

## 1. 结论摘要

1. **`large-text-core` 零改动复用**.它不依赖任何 Tauri crate（已 grep 确认）,是纯 `memmap2` + `encoding_rs` + `regex` 实现.这是本次迁移最大的确定性收益.
2. **8 个 `#[tauri::command]` 全部退化为普通 Rust 函数**.跨进程 IPC、`serde` 序列化、`tauri::State` 注入全部消失,改为「主线程持有 `Entity<AppState>`,重活走 `background_spawn`」.
3. **React 视图层需要重写**,但不是"从零设计"：`LargeTextView.tsx`（1082 行）里约 70% 是 DOM 布局与事件绑定的样板,GPUI 的 fluent builder 能压到 900-1100 行 Rust,且原来 5 个浮层（查找、替换、跳转、编码、文件信息）可收敛为 2 个.
4. **有三项能力 GPUI 本体不提供,必须引入第三方 crate**：
   - 系统托盘 → `tray-icon 0.27`
   - 全局快捷键 → `global-hotkey 0.10`（当前项目虽装了插件,但前端没有任何注册调用,可视为**零成本丢弃**）
   - **窗口隐藏**（关闭到托盘的核心）→ GPUI `Window` 没有 `hide()`,Windows 平台 `Platform::hide()` 是空实现,需用 `raw-window-handle` + `windows` crate 直接 `ShowWindow(SW_HIDE)`（探针已验证可编译）
5. **打包链路要换**.`tauri.conf.json` 里的 `fileAssociations: ["*"]`、MSI/DMG 产物、`identifier` 都属 Tauri 生态能力,改由 `cargo-packager` + 平台安装器承接.
6. **迁移应做成"就地重写 + 并行可回退"**：保留 `src-tauri/`、`src/` 不动,新 UI 落在独立 workspace 成员里,用独立二进制切换,待验收通过后再删除旧栈.

## 2. 现状盘点

### 2.1 技术栈

| 层 | 现用技术 | 版本 |
|---|---|---|
| 壳 | Tauri | 2.10.3（`tray-icon` feature） |
| 前端 | React + TypeScript + Vite | 18.3 / 5.9 / 8.0 |
| 样式 | Tailwind + Radix UI + lucide-react | 3.3 / 1.x |
| 状态 | zustand | 5.0 |
| 后端 | Rust（crate `text-view`,lib 名 `insight`） | edition 2024, rust-version 1.91 |
| 核心 | `large-text-core` | 本地 path 依赖 |

### 2.2 目录与代码量

```
Cargo.toml                 workspace: [src-tauri, crates/large-text-core]
src-tauri/
  Cargo.toml               crate text-view, [lib] name=insight (lib+staticlib+cdylib)
  tauri.conf.json          窗口 840x660 / 居中 / 托盘 / fileAssociations ["*"]
  capabilities/            desktop.json, migrated.json
  icons/                   Windows + macOS 图标集
  src/main.rs              130 行：插件注册、托盘、CLI 参数、关闭拦截、8 命令注册
  src/insight/view/text_view.rs        378 行：8 个 command
  src/insight/view/text_view_utils.rs  451 行：AppState / 会话缓存 / 流式替换
crates/large-text-core/src/            1244 行：file_reader / line_indexer / search_engine / replacer
src/
  views/LargeTextView.tsx  1082 行：唯一业务视图
  components/FloatingSearchPanel.tsx   213 行
  components/ui/*.tsx      8 个 Radix 包装组件
  store/largeTextStore.ts  112 行：zustand
  utils/{textOperations,view,message}.ts
```

### 2.3 八个命令的真实职责

| 命令 | 签名（简化） | 职责 | 迁移归属 |
|---|---|---|---|
| `open_file` | `(params: {path, encoding?}) -> FileInfo` | 强制重建会话、全量/稀疏索引 | Session 服务 |
| `get_file_content` | `(params: {path,start_line,end_line,encoding?}) -> Vec<String>` | 按行范围读取,UTF-16 偶数对齐,单次上限 1000 行 | Session 服务 |
| `search_file` | `(params) -> {total_matches, matches[], page, page_size}` | 先全量计数、再分页取匹配 | Search 服务（保留多线程） |
| `replace_text` | `(params) -> u32` | 释放 mmap → 流式写临时文件 → 备份 → 原子改名 | Replace 服务 |
| `close_file` | `(path) -> ()` | 从会话表移除（释放 mmap） | Session 服务 |
| `cleanup_sessions` | `() -> usize` | 清空会话表 | Session 服务 |
| `get_pending_file_path` | `() -> Option<String>` | 启动参数里的待打开文件 | 启动逻辑 |
| `set_window_title` | `(path?) -> ()` | `"<path> - Peek"` 或 `"Peek"` | 视图内联 |

> **关键观察**：`open_file` 与 `close_file` 本质是会话表增删；`replace_text` 内部先 `remove` 会话再重建.迁移后这套"路径作 key 的 `HashMap` 会话表"逻辑可以原样保留,只是 `Mutex` 从 `tauri::State` 挪进 `Entity`.

### 2.4 Tauri 能力使用清单（含证据）

| 能力 | 是否真用 | 证据 | GPUI 对应 |
|---|---|---|---|
| `tray-icon` | 是 | `main.rs:69-108` 左键唤出、右键菜单 show/quit | ❌ 需 `tray-icon` crate |
| 关闭到托盘 | 是 | `main.rs:112-117` `prevent_close` + `window.hide()` | ⚠️ 需 Win32 `ShowWindow(SW_HIDE)` |
| `plugin-dialog` | 是 | `view.ts:1` `open({multiple, filters})` | ✅ `cx.prompt_for_paths` |
| 拖放 | 是 | `LargeTextView.tsx:669-699` 监听 `tauri://drag-drop/enter/leave` | ✅ `Div::on_drop::<ExternalPaths>` |
| CLI 参数 | 是 | `main.rs:47-63` `args[1]` → 写 state + 发事件 | ✅ `std::env::args()` + 直接调用 |
| 窗口标题 | 是 | `text_view.rs:48` / `set_window_title` | ✅ `window.set_window_title()` |
| 全局快捷键 | **否** | `capabilities/desktop.json` 有权限,前端零调用 | ✅ 删除；若要则 `global-hotkey` |
| `plugin-notification` | **否** | 前端零调用（提示走自绘 `message.ts`） | ✅ 用 `push_notification` 更好 |
| `plugin-http` | **否** | 零调用 | ✅ 删除 |
| `plugin-shell` | **否** | 零调用 | ✅ 删除 |
| `plugin-process` | **否** | 零调用 | ✅ 删除 |
| `plugin-fs` | **否** | 零调用（文件读写全在 Rust 侧） | ✅ 删除 |
| `plugin-os` | **否** | 零调用 | ✅ 删除 |
| `plugin-clipboard-manager` | **否** | 零调用（`selectLineContent` 用的是 DOM Selection） | ✅ 改用 `cx.write_to_clipboard` |
| 文件关联 `["*"]` | 是（配置） | `tauri.conf.json` `fileAssociations` | ⚠️ 需 `cargo-packager` 配置 |
| 打包 MSI/DMG/deb/AppImage | 是 | `bundle.targets` | ⚠️ 换 `cargo-packager` |

> 结论：**6 个 Tauri 插件是死代码**,迁移时不要照搬.真正要补的只有 3 项系统集成.

### 2.5 现有数据流

```
React Component (useState/useRef)
   │ invoke("get_file_content", {params})
   ▼
tauri::State<AppState>  ──►  Mutex<HashMap<String, FileSession>>
   │                          ├─ Arc<FileReader>   (mmap)
   │                          └─ Arc<Mutex<LineIndexer>>
   ▼
Vec<String> ──JSON──► 前端 setState ──► 500 行/页,滚动阈值触发追加
```

迁移后：

```
Entity<PeekApp>  (全部 UI 状态)
   │ 方法调用（同线程,零序列化）
   ▼
HashMap<PathBuf, FileSession>  (同一 session 层,逻辑不变)
   │ background_spawn
   ▼
std::thread 池（search_engine 已自带）→ update_in 回前台
```

## 3. 目标架构

### 3.1 依赖分层（`gpui-kit/src/lib.rs` 已核对）

| 路径 | 实际 crate | 默认启用 |
|---|---|---|
| `gpui_kit::*` | `gpui-pre`（重导出为 `gpui`） | 总是 |
| `gpui_kit::platform` | `gpui-pre-platform` | 桌面/Web |
| `gpui_kit::base` | `gpui-base`（无样式行为层） | 总是 |
| `gpui_kit::component` | `gpui-component`（60+ 组件） | ✅ |
| `gpui_kit::assets` | `gpui-kit-assets`（Lucide） | ✅ |

**建议保留 `component` 层.** 本项目 80% UI 是标准控件.若走 `base` 自建设计系统,仅"下拉 + 可搜索列表 + 焦点管理"就要 2-3 人日,而 `gpui-component` 已提供 `Select`/`SelectState`/`SearchableVec`、`TabBar`/`Tab`、`WindowExt::open_dialog`.

### 3.2 新 workspace 结构

```
Cargo.toml                      workspace: [crates/large-text-core, crates/peek-app]
crates/
  large-text-core/              保留,基本不动
  peek-app/
    Cargo.toml
    src/main.rs                 入口：application() / init() / 快捷键 / CLI
    src/app.rs                  PeekApp（根 Entity）：tabs、active、theme、sessions
    src/session.rs              SessionStore + FileSession
    src/text_ops.rs             get_lines / search / replace（从 command 抽出）
    src/views/
      main_view.rs              工具栏 + TabBar + 行列表 + 状态栏
      line_list.rs              uniform_list + 高亮 + 行号
      find_panel.rs             查找/替换（Dialog 承载）
      encoding_panel.rs         编码选择（Select + 重开）
    src/platform/
      tray.rs                   tray-icon + 菜单事件
      window.rs                 关闭拦截 + ShowWindow(SW_HIDE)
    icons/                      复用 src-tauri/icons
```

## 4. 依赖与构建配置

### 4.1 `crates/peek-app/Cargo.toml`

```toml
[package]
name = "peek"
version = "0.1.0"
edition = "2024"
rust-version = "1.90"
default-run = "peek"

[dependencies]
gpui-kit = "0.11"              # 唯一 GPUI 依赖,不要直接写 gpui
anyhow = "1"
encoding_rs = "0.8"
encoding_rs_io = "0.1"
log = "0.4"
env_logger = "0.11"
large-text-core = { path = "../large-text-core" }

tray-icon = "0.27"

[target.'cfg(windows)'.dependencies]
windows = { version = "0.58", features = [
  "Win32_Foundation",
  "Win32_UI_WindowsAndMessaging",
] }
raw-window-handle = "0.6"

[profile.release]
lto = "fat"
opt-level = 3
strip = true
debug = false
codegen-units = 1
# panic = "abort"   ← 见 §8 风险 3,首版务必保持 unwind
```

> `global-hotkey = "0.10"` 仅在确实需要全局快捷键时加入（README 未列该功能）.

### 4.2 调试构建性能（**必做**）

GPUI 在纯 debug 下渲染明显卡顿（布局/字体/光栅全走未优化路径）.按官方折中方案只给重依赖开优化：

```toml
[profile.dev]
codegen-units = 16
debug = "limited"

[profile.dev.package]
gpui-pre = { opt-level = 3 }
gpui-pre-macros = { opt-level = 3 }
gpui-pre-platform = { opt-level = 3 }
gpui-component = { opt-level = 3 }
gpui-base = { opt-level = 3 }
gpui-kit = { opt-level = 3 }
gpui-kit-assets = { opt-level = 3 }
rustybuzz = { opt-level = 3 }
taffy = { opt-level = 3 }
ttf-parser = { opt-level = 3 }
```

### 4.3 特性开关

默认 `component + assets + x11` 已够用.**不需要** `tree-sitter*`（本项目只做子串高亮,不做语法解析）、`speech`、`decimal`、`inspector`（仅调试临时开）.

### 4.4 实测构建成本（Windows + MSVC,本机实测）

| 指标 | 值 |
|---|---|
| 依赖 crate 数 | 537（含传递依赖） |
| 首次 `cargo build` | 2m22s |
| `cargo build --release` | 3m24s |
| `target/` 体积（debug+release 混合） | 约 7.0 GB |
| 是否需要 CMake | **否**（本机 PATH 无 `cmake`/`cl` 仍编译成功） |

> Linux 需：`libfontconfig-dev libwayland-dev libxkbcommon-x11-dev libx11-xcb-dev libvulkan1`.

## 5. 逐文件迁移映射

| 现有文件 | 目标 | 处理方式 |
|---|---|---|
| `src-tauri/src/main.rs` | `src/main.rs` | 重写；`invoke_handler` 删除 |
| `src-tauri/src/insight/view/text_view.rs` | `src/text_ops.rs` + `session.rs` | 去 `#[tauri::command]`/`tauri::State`；`Result<T,String>` → `anyhow::Result<T>` |
| `src-tauri/src/insight/view/text_view_utils.rs` | `src/session.rs` | `AppState{Mutex<HashMap>}` → `SessionStore`；数据结构去 `Serialize` |
| `src-tauri/tauri.conf.json` | `Cargo.toml` + packager 配置 | 窗口 840×660 居中 → `WindowOptions` |
| `src-tauri/capabilities/*.json` | 删除 | 无沙箱概念 |
| `src-tauri/icons/*` | `crates/peek-app/icons/` | 保留；`.ico` 用 `embed-resource` |
| `src/main.tsx` / `App.tsx` | `src/main.rs` | Router 无对应（单视图） |
| `src/views/LargeTextView.tsx` | `views/main_view.rs` + `line_list.rs` | 见 §6 |
| `components/FloatingSearchPanel.tsx` | `views/find_panel.rs` | 浮层 → `window.open_dialog` |
| `components/ui/button.tsx` | — | `Button::new(id).label().ghost()/.primary()` |
| `components/ui/badge.tsx` | — | `Tag`/`Label` + 自绘 `div` |
| `components/ui/select.tsx` | — | `Select::new(&SelectState)` + `SearchableVec` |
| `components/ui/checkbox.tsx` | — | `Checkbox::new(id).checked().on_change()` |
| `components/ui/dialog.tsx` | — | `window.open_dialog` / `open_alert_dialog` |
| `components/ui/scroll-area.tsx` | — | `uniform_list(...).track_scroll(&h)` |
| `components/ui/input.tsx` / `label.tsx` | — | `Input::new(&InputState)` / `Label::new()` |
| `store/largeTextStore.ts` | `PeekApp` 字段 | zustand 20 字段 → 单个 `Entity` |
| `utils/message.ts` | — | `window.push_notification(Notification::error(msg), cx)` |
| `utils/view.ts` | — | `cx.prompt_for_paths(...)` |
| `utils/textOperations.ts` | — | 直接调 `session.rs`/`text_ops.rs` |
| `index.css` | `theme.rs`（可选） | Tailwind 变量 → `Theme::colors`；首版用内置主题 |
| `package.json`/`vite.config.ts`/`tsconfig*`/`tailwind*`/`postcss*`/`index.html`/`global.d.ts` | 删除 | 前端构建链整体移除 |

**净删除**约 1.3k 行 TSX/TS + 6 个插件依赖 + 整条 Node 构建链.

## 6. 核心代码骨架（均已编译验证）

### 6.1 入口

```rust
// crates/peek-app/src/main.rs
use gpui_kit::*;
use peek_app::app::PeekApp;

actions!(peek, [OpenFile, Find, Replace, GotoLine, CloseTab, ToggleTheme]);

fn main() {
  env_logger::init();

  gpui_kit::application()
    .with_assets(gpui_kit::assets::Assets)
    .with_quit_mode(QuitMode::Explicit)   // 关窗不退出,与现有关闭到托盘一致
    .run(|cx| {
      gpui_kit::init(cx);
      gpui_kit::component::set_locale("zh-CN");

      cx.bind_keys([
        KeyBinding::new("ctrl-o", OpenFile, None),
        KeyBinding::new("ctrl-f", Find, None),
        KeyBinding::new("ctrl-h", Replace, None),
        KeyBinding::new("ctrl-g", GotoLine, None),
        KeyBinding::new("ctrl-w", CloseTab, None),
        KeyBinding::new("ctrl-t", ToggleTheme, None),
      ]);

      let bounds = Bounds::centered(None, size(px(840.), px(660.)), cx);
      let (handle, view) = gpui_kit::open_window(
        WindowOptions {
          window_bounds: Some(WindowBounds::Windowed(bounds)),
          titlebar: Some(TitlebarOptions { title: Some("Peek".into()), ..Default::default() }),
          ..Default::default()
        },
        cx,
        |window, cx| cx.new(|cx| PeekApp::new(window, cx)),
      )
      .expect("failed to open window");

      peek_app::platform::boot(handle, view, cx); // 托盘 / 关闭拦截 / CLI
    });
}
```

### 6.2 八个必须记住的 API 事实（探针踩坑记录）

| 坑 | 事实 | 正确写法 |
|---|---|---|
| glob 导入不完整 | `Button`/`Tab`/`Select`/`Notification`/`SearchableVec` **不在** `component::*` 里 | 按模块引：`use gpui_kit::component::button::{Button, ButtonVariants};` |
| `InputState` 路径 | 只重导出了 `Rope/RopeExt/RopeLines` | `use gpui_kit::component::input::{Input, InputState};` |
| `Entity<InputState>` 无 `.focus()` | `focus` 在 `FocusHandle` 上 | `entity.read(cx).focus_handle(cx).focus(window, cx)` |
| `.when()` 需 trait | 来自 prelude | `use gpui_kit::prelude::FluentBuilder as _;` |
| `App::on_action` ≠ `Div::on_action` | `App` 版是全局且签名 `Fn(&A, &mut App)` | 视图级用 `div().on_action(cx.listener(...))` |
| `cx.spawn` 内不能 `update_in` | `AsyncApp` 不实现 `VisualContext` | 用 `cx.spawn_in(window, ...)` |
| 主题 token 名 | 无 `search_match_background` | `cx.theme().warning.opacity(0.35)` 或 `list_highlight_foreground` |
| `Progress::new` | 需要 id | `Progress::new("load").value(40.)` |

### 6.3 根 Entity 状态

```rust
pub struct PeekApp {
  // 文件与标签
  pub tabs: Vec<TabState>,
  pub active: Option<usize>,

  // 行数据
  pub lines: Vec<String>,
  pub window_start: usize,
  pub loading_lines: bool,

  // 查找
  pub query: Entity<InputState>,
  pub replace: Entity<InputState>,
  pub case_sensitive: bool,
  pub use_regex: bool,
  pub matches: Vec<SearchMatch>,
  pub total_matches: usize,
  pub searching: bool,

  // 跳转 / 编码
  pub goto: Entity<InputState>,
  pub encoding: Entity<SelectState<SearchableVec<EncodingItem>>>,

  // 会话与滚动
  pub sessions: SessionStore,
  pub scroll: UniformListScrollHandle,
}

pub struct TabState {
  pub path: PathBuf,
  pub filename: SharedString,
  pub info: FileInfo,
}
```

> 与 React 版的关键差异：**不要保留"两份真值"**.原版靠 `useRef` + `setState` 混合维持滚动位置,GPUI 里用 `scroll_handle` + `window_start` 单一真值即可,可消掉 `handleCodeScroll` 里 30 行双向同步与 `isSyncing` 标志.

### 6.4 会话层（从 `text_view_utils.rs` 平移）

```rust
pub struct SessionStore {
  sessions: HashMap<PathBuf, FileSession>,
}

#[derive(Clone)]
pub struct FileSession {
  pub reader: Arc<FileReader>,
  pub indexer: Arc<Mutex<LineIndexer>>,
}

impl SessionStore {
  pub fn insert(&mut self, path: PathBuf, s: FileSession) { self.sessions.insert(path, s); }
  pub fn remove(&mut self, path: &Path) -> Option<FileSession> { self.sessions.remove(path) }
  pub fn clear(&mut self) -> usize { let n = self.sessions.len(); self.sessions.clear(); n }
  pub fn get_or_create(&mut self, path: &Path, enc: Option<&str>) -> anyhow::Result<FileSession>;
}
```

`create_session` / `create_session_for_path` / `get_encoding` / `scan_line_from_offset` / `count_lines_accurate` / `perform_streaming_replace` / `replace_in_line` **逻辑一行不改**,只把 `String` 路径换 `PathBuf`、`Result<_, String>` 换 `anyhow::Result`.

### 6.5 行列表：`uniform_list` 替代手写虚拟滚动

原实现：500 行/页,距底 2 屏时追加,向上滚动补前段.GPUI 改成分段窗口 + 滚动驱动：

```rust
impl Render for PeekApp {
  fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let total = self.active_tab().map(|t| t.info.line_count).unwrap_or(0);
    let bg = cx.theme().background;
    let fg = cx.theme().foreground;
    let hl = cx.theme().warning.opacity(0.35);
    let lines = self.lines.clone();
    let start = self.window_start;
    let q = self.query.read(cx).value().to_string();

    v_flex().size_full().bg(bg).text_color(fg)
      .child(self.toolbar(cx))
      .child(self.tab_bar(cx))
      .child(
        uniform_list("lines", total, cx.processor(move |this, range: Range<usize>, _, cx| {
          this.maybe_extend(range.clone(), cx);   // 不要在 paint 里做 IO
          range.filter_map(|ix| {
            let local = ix.checked_sub(start)?;
            let text = lines.get(local)?;
            Some(render_line(ix, text, &q, hl, fg))
          }).collect::<Vec<_>>()
        }))
        .track_scroll(&self.scroll)
        .flex_1(),
      )
      .child(self.status_bar(cx))
  }
}
```

单行渲染 + 子串高亮（替代 `dangerouslySetInnerHTML` + `<mark>`）：

```rust
fn render_line(ix: usize, text: &str, q: &str, hl: Hsla, fg: Hsla) -> AnyElement {
  let highlights: Vec<(Range<usize>, HighlightStyle)> = if q.is_empty() {
    vec![]
  } else {
    text.match_indices(q)
      .map(|(s, m)| (s..s + m.len(), HighlightStyle { background_color: Some(hl), ..Default::default() }))
      .collect()
  };
  h_flex()
    .h(px(24.))
    .child(div().w(px(96.)).text_right().pr_2()
      .text_color(fg.opacity(0.55)).child((ix + 1).to_string()))
    .child(div().flex_1().child(StyledText::new(text.to_string()).with_highlights(highlights)))
    .into_any_element()
}
```

> **行高固定前提**：`uniform_list` 要求等高.本项目原本就是 `h-6`（24px）单行不折行,完全匹配.若将来支持软换行,改 `v_virtual_list` + `Rc<Vec<Size<Pixels>>>`.

### 6.6 标签页

```rust
fn tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
  TabBar::new("main-tabs")
    .selected_index(self.active.unwrap_or(0))
    .on_click(cx.listener(|this, ix, _, cx| { this.active = Some(*ix); this.reload_window(cx); }))
    .children(self.tabs.iter().enumerate().map(|(ix, tab)| {
      Tab::new()
        .label(tab.filename.clone())
        .suffix(
          Button::new(("close", ix)).ghost().icon(IconName::Close)
            .on_click(cx.processor(move |this, _, _, cx| this.close_tab(ix, cx))),
        )
    }))
}
```

> `TabBar::on_click` 会**接管**子元素点击（文档明确说明）.关闭按钮需用 `cx.processor` 把 `ix` 带回 Entity,并处理"关完为空 → `cleanup_sessions()` + 标题复位".

### 6.7 查找 / 替换：浮层 → Dialog

原 `FloatingSearchPanel` 是绝对定位 `div`（`top-2 right-2 w-96`）+ 自定义焦点逻辑.`open_dialog` 自带遮罩、焦点陷阱、Esc 关闭、关闭后焦点归还.这是**代码量下降最多**的一处（213 行 TSX → 约 90 行 Rust）.

```rust
fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
  let query = self.query.clone();
  let replace = self.replace.clone();
  window.open_dialog(cx, move |dialog, _, _| {
    dialog
      .title("查找 / 替换")
      .w(px(460.))
      .child(v_flex().gap_2()
        .child(Input::new(&query))
        .child(Input::new(&replace))
        .child(h_flex().gap_2().justify_end()
          .child(Button::new("find-all").label("全部查找"))
          .child(Button::new("replace-all").label("全部替换").primary())))
      .on_ok(|_, _, _| true)
  });
}
```

### 6.8 编码选择

19 项 `ENCODING_OPTIONS` → `SearchableVec<EncodingItem>`：

```rust
pub struct EncodingItem { pub label: &'static str, pub value: &'static str }

impl SearchableListItem for EncodingItem {
  type Value = &'static str;
  fn title(&self) -> SharedString { self.label.into() }
  fn value(&self) -> &&'static str { &self.value }
}

// 初始化
let enc = cx.new(|cx| SelectState::new(SearchableVec::new(ENCODINGS.to_vec()), None, window, cx));

// 渲染
Select::new(&self.encoding).w(px(180.))
```

选中后与现有 `openFile({path, encoding})` 流程一致：`sessions.remove` → `create_session_for_path(path, Some(enc))` → `window_start=0` → `reload_window`.

### 6.9 拖放打开

```rust
v_flex()
  .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
    if let Some(p) = paths.paths().first() {
      this.open_path(p.clone(), window, cx);
    }
  }))
```

> 原版还需 `drag-enter/leave` 做高亮.GPUI 侧用 `cx.has_active_drag()` 在 render 时判断,或 `Div::can_drop` 谓词,不需要三套事件.

### 6.10 关闭拦截 + 隐藏到托盘（Windows 需补 Win32）

```rust
// src/platform/window.rs
use raw_window_handle::HasWindowHandle;

pub fn hide_window(window: &Window) {
  #[cfg(windows)]
  if let Ok(handle) = HasWindowHandle::window_handle(window) {
    if let raw_window_handle::RawWindowHandle::Win32(w) = handle.as_raw() {
      use windows::Win32::Foundation::HWND;
      use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
      unsafe { let _ = ShowWindow(HWND(w.hwnd.get() as *mut _), SW_HIDE); }
    }
  }
}
```

```rust
// 构造视图时
window.on_window_should_close(cx, |window, _cx| {
  hide_window(window);
  false            // false → 阻止关闭
});
```

> **全迁移风险最高的一段**：GPUI 无公开 `Window::hide()`.备选（按推荐度）：
> 1. Win32 `ShowWindow(SW_HIDE)`（已编译验证,最贴近原行为）
> 2. 改"最小化到任务栏" `window.minimize_window()`（零风险,但改变交互语义）
> 3. 关闭即退出、不做托盘（最省事,需产品确认）
>
> macOS 无此问题（`App::hide()` 可用）,但产物含 dmg,需分支处理.

### 6.11 托盘

```rust
// src/platform/tray.rs
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIconBuilder};

pub fn build_tray(icon_rgba: Vec<u8>) -> anyhow::Result<tray_icon::TrayIcon> {
  let menu = Menu::new();
  let show = MenuItem::new("显示主窗口", true, None);
  let quit = MenuItem::new("退出", true, None);
  menu.append_items(&[&show, &PredefinedMenuItem::separator(), &quit])?;

  let tray = TrayIconBuilder::new()
    .with_menu(Box::new(menu))
    .with_tooltip("Peek")
    .with_icon(Icon::from_rgba(icon_rgba, 32, 32)?)
    .build()?;
  Ok(tray)
}
```

菜单事件跨线程 → 主线程：用 `MenuEvent::receiver()` + `cx.foreground_executor().to_send()` 投递,或更简单地在 `cx.spawn` 里轮询 `try_recv`.

> **约束**：`tray-icon` 要求创建线程上有事件循环.GPUI 在 Windows 跑 `GetMessageW` 消息泵（`gpui-pre-windows/src/platform.rs:583` 已确认）,因此在 `run` 闭包内创建满足条件.**编译已验证；运行时行为需 M3 人工验收.**

### 6.12 主题切换

```rust
fn toggle_theme(&mut self, cx: &mut Context<Self>) {
  let next = match Theme::global(cx).mode {
    ThemeMode::Dark => ThemeMode::Light,
    _ => ThemeMode::Dark,
  };
  Theme::change(next, None, cx);
  cx.notify();
}
```

原 `index.css` 的 `bloom` 圆心扩散动画：可用 `Animation`/`AnimationExt` 做 `opacity`/`scale` 过渡；**首版建议省略**,主题瞬切即可,动画留到 M4.

### 6.13 复制行内容

```rust
cx.write_to_clipboard(ClipboardItem::new_string(text));
window.push_notification(Notification::success("已复制"), cx);
```

## 7. Tauri → gpui-kit API 对照

| Tauri | gpui-kit | 备注 |
|---|---|---|
| `tauri::Builder::default()` | `gpui_kit::application()` | — |
| `.plugin(...)` × 8 | 删除（6 个是死代码） | — |
| `.setup(\|app\| ...)` | `application().run(\|cx\| { init(cx); ... })` | `init` 必须最先调 |
| `.manage(AppState)` | `Entity<PeekApp>` 字段 | 无需全局单例 |
| `#[tauri::command]` | 普通 `fn` + `&mut Context<T>` | 零序列化 |
| `invoke("cmd", {params})` | `app.method(...)` | 同线程或 `spawn_in` |
| `tauri::State<'_, T>` | `&mut self` / `&mut Context<Self>` | — |
| `emit("open-text-file", path)` | 直接调方法 / `cx.emit(Event)` | 无需事件名 |
| `listen("tauri://drag-drop")` | `.on_drop::<ExternalPaths>()` | — |
| `getCurrentWindow().show()/setFocus()` | `window.activate_window()` | — |
| `set_window_title` | `window.set_window_title(&s)` | — |
| `window.hide()` | 无（需 Win32） | **最大缺口** |
| `WindowEvent::CloseRequested` + `prevent_close` | `window.on_window_should_close(cx, \|..\| false)` | — |
| `TrayIconBuilder` | `tray_icon::TrayIconBuilder` | 第三方 |
| `MenuItem::with_id` | `tray_icon::menu::MenuItem::new` | — |
| `app.exit(0)` | `cx.quit()` | — |
| `plugin_dialog::open()` | `cx.prompt_for_paths(PathPromptOptions{..})` | 返回 oneshot,`.await` 后剥两层 |
| `plugin_clipboard::writeText` | `cx.write_to_clipboard(ClipboardItem::new_string(..))` | — |
| `plugin_notification` | `window.push_notification(Notification::.., cx)` | 应用内通知更贴合 |
| `tauri.conf.json` 窗口配置 | `WindowOptions { window_bounds, titlebar, .. }` | `Bounds::centered` |
| `bundle.targets` | `cargo-packager` | msi/nsis/dmg/deb/AppImage |
| `fileAssociations` | packager `file_associations` | Windows 需注册表 |
| `identifier` | packager `identifier` / `WindowOptions.app_id` | — |

## 8. 缺口与风险

| # | 项 | 现状 | 方案 | 风险 |
|---|---|---|---|---|
| 1 | **窗口隐藏** | GPUI 无 `Window::hide`；Windows `Platform::hide()` 空实现 | Win32 `ShowWindow(SW_HIDE)` | **高**：`platform_window` 是 `pub(crate)`,只能走 `HasWindowHandle`；跨平台需分支 |
| 2 | **系统托盘** | GPUI 无 | `tray-icon 0.27` | 中：须在 `run` 内创建；Linux 需 GTK3/libappindicator 或 ksni |
| 3 | `panic = "abort"` | 现 `profile.release` 设了 abort | **首版改回 unwind** | 中：GPUI 用 `catch_unwind` 做 borrow 诊断,abort 会让"双重借用"变成进程静默消失 |
| 4 | 全局快捷键 | 有插件权限但零调用 | 删除；如需 `global-hotkey 0.10` | 低 |
| 5 | 文件关联 `["*"]` | Tauri 配置 | `cargo-packager` `file_associations` | 中：Windows 需写注册表并刷新 shell |
| 6 | 单实例 | 当前也没做 | `interprocess 2.4` 或 `fslock` | 低：原行为就是多开 |
| 7 | IME 中文输入 | WebView 由浏览器处理 | GPUI 内建 IME（`WM_IME_*`） | 中：需实测候选框定位 |
| 8 | 可访问性 | DOM 语义 | `accesskit` 内建（`Role`/`accessibility_label`） | 低 |
| 9 | 编译时间/体积 | 无（复用系统 WebView） | 537 crates,7GB target | 中：CI 需缓存；产物变大 |
| 10 | 字体渲染差异 | 浏览器子像素 | GPUI 自绘 + `rustybuzz`/`ttf-parser` | 低：需目视对照截图 |
| 11 | 大文件性能 | mmap + 稀疏索引 | **不变** | 低：core 不动 |
| 12 | 高 DPI | WebView 自动 | 逻辑像素 + `scale_factor` | 低：需 125%/150% 验收 |
| 13 | macOS/Linux | 配置含 dmg/deb/AppImage | 分别验证关闭拦截与托盘后端 | 中：本机仅 Windows 可验证 |

## 9. 分阶段实施计划

| 里程碑 | 内容 | 验收标准 | 估时 |
|---|---|---|---|
| **M0 骨架** | workspace 加 `crates/peek-app`；`application/init/open_window`；空壳视图；`profile.dev.package` | `cargo run` 起空窗口 <3s（二次编译后） | 0.5d |
| **M1 只读浏览** | `session.rs` + `get_lines`；`uniform_list`；TabBar；状态栏；`Ctrl+O`；拖放 | 打开 1GB 日志 <2s；滚动流畅；行号与内容严格对齐 | 3-4d |
| **M2 查找/替换/跳转** | `search_file` 复用；`StyledText` 高亮；Dialog 承载；`Ctrl+G`；编码重开 | 搜索结果行号与 `line_number` 完全一致；替换后 diff 仅目标串 | 3-4d |
| **M3 系统集成** | 托盘、关闭到托盘、`Ctrl+W`、主题切换、通知 | 点 X → 窗口消失但进程存活；托盘 show/quit 生效 | 2-3d |
| **M4 打磨** | 主题 token（对齐 Tailwind 色板）、bloom（可选）、可访问性、空状态 | 与 `docs/img/light.png`、`dark.png` 并排比对 | 2d |
| **M5 打包回归** | `cargo-packager`；`fileAssociations`；CI；全量回归 | 安装后双击 `.txt` 唤起 Peek 并打开 | 1-2d |

**总计 12-16 人日**.M1 结束设 Go/No-Go：若 `uniform_list` 在目标规模下滚动不达标,此时切换成本最低.

## 10. 测试策略

| 层级 | 手段 | 覆盖 |
|---|---|---|
| core 单测 | 保留 `cargo test -p large-text-core`（现有 10 个 `#[test]`） | 编码、索引、搜索、替换 |
| 命令层 | 新写 `#[test]`：`get_lines` 边界（0 行、越界、UTF-16 奇偏移）、`replace` 原子性（备份/回滚） | 逻辑回归 |
| UI 交互 | `gpui-kit` `test-support` + `#[gpui_kit::test]`：`cx.add_window_view`、`simulate_keystrokes` | 输入订阅、Tab 切换、Dialog |
| 快照 | `gpui_kit::test::ElementSnapshot` | 布局/焦点 |
| 人工验收 | 三平台 × 明暗 × DPI 125/150 | 视觉、IME、托盘、拖放 |

```toml
[dev-dependencies]
gpui-kit = { version = "0.11", features = ["test-support"] }
```

```rust
#[gpui_kit::test]
fn typing_updates_preview(cx: &mut TestAppContext) {
  cx.update(gpui_kit::init);
  let (_root, cx) = cx.add_window_view(|window, cx| PeekApp::new(window, cx));
  cx.simulate_keystrokes("ctrl-f");
  // assert dialog 打开、查询框获得焦点
}
```

## 11. 回滚方案

1. **分支**：`feat/gpui` 承载全部新代码；`main` 保持 Tauri 可发布.
2. **目录隔离**：新代码只出现在 `crates/peek-app/`,`src-tauri/`、`src/` 一律不动（除 workspace `members` 追加）.
3. **可切换**：M0-M2 期间 `cargo run -p peek` 与 `pnpm tauri dev` 并存互不影响.
4. **删除时机**：M5 验收通过后单独一个 commit 删除 `src-tauri/`、`src/`、`package.json`、`pnpm-lock.yaml`、`vite.config.ts`、`tsconfig*`、`tailwind*`、`postcss*`、`index.html`、`global.d.ts`.
5. **触发回滚**：M1 滚动帧率不达标且 3 天内无解；或 M3 窗口隐藏不可靠且产品不接受"最小化"替代.

## 12. 参考资料

- `gpui-kit 0.11.0` 源码（crates.io 包内 `src/lib.rs`、`README.md`）：门面结构、`init`/`open_window` 契约、`actions!` 重实现
- `gpui-component 0.11.0`：`Root`/`WindowExt`/`TabBar`/`Select`/`Notification`/`theme`
- `gpui-pre 0.3.14`：`WindowOptions`、`on_window_should_close`、`prompt_for_paths`、`uniform_list`、`StyledText`、`ExternalPaths`、`QuitMode`
- `gpui-pre-windows 0.3.14`：`GetMessageW` 消息泵（托盘可共存的依据）
- 官方站点：<https://gpui-kit.com>、<https://gpui.rs>
- `tray-icon 0.27` README（线程/事件循环约束）

## 附录：本文档的验证记录

| 验证项 | 方式 | 结果 |
|---|---|---|
| gpui-kit 0.11 可编译 | 本机探针工程 `cargo build` | ✅ 2m22s |
| Release 构建 | `cargo build --release` | ✅ 3m24s |
| 窗口可启动 | 运行 8s 无崩溃 | ✅ |
| 主视图骨架 | `application/init/open_window` + `uniform_list` + `Input` + `Checkbox` + `TabBar` + `Select` + `Dialog` + `Notification` | ✅ 编译通过 |
| 高亮渲染 | `StyledText::with_highlights` | ✅ 编译通过 |
| 异步读文件 | `cx.spawn_in` + `background_spawn` + `update_in` | ✅ 编译通过 |
| 托盘 | `tray-icon 0.27` + GPUI 同线程 | ✅ 编译通过（运行时未验） |
| Win32 隐藏窗口 | `HasWindowHandle` + `ShowWindow(SW_HIDE)` | ✅ 编译通过（效果未验） |
| 自定义 AssetSource | 组合 `gpui_kit::assets::Assets` | ✅ 编译通过 |
| 13 个图标名 | `FolderOpen`/`Search`/`Replace`/`ArrowRight`/`Moon`/`Sun`/`Delete`/`Close`/`CaseSensitive`/`FileText`/`LoaderCircle`/`ChevronUp`/`ChevronDown` | ✅ 全部存在 |
| CMake 依赖 | PATH 无 `cmake`/`cl` | ✅ 仍可编译 |

**未验证**（文档中已标为风险）：托盘运行时行为、`SW_HIDE` 实际隐藏效果、IME 中文输入、macOS/Linux 平台.
