# Peek

Peek 是一款高效的大文件文本查看器,基于 Rust + GPUI 构建,支持快速打开和浏览超大文本文件

## 截图

![light](./docs/img/light.png)
![dark](./docs/img/dark.png)

## 功能特性

### 核心功能
- **大文件支持**: 采用内存映射技术,可快速打开和浏览 GB 级别的超大文本文件
- **多标签浏览**: 支持同时打开多个文件,通过标签页快速切换
- **编码检测**: 自动检测文件编码,支持 UTF-8、UTF-16、GBK、GB18030、BIG5 等多种编码

### 搜索与替换
- **快速搜索**: 支持在文件中快速查找文本
- **正则表达式**: 支持正则表达式模式进行高级搜索
- **区分大小写**: 可选择是否区分大小写进行搜索
- **文本替换**: 支持查找并替换文件中的文本内容

### 文件导航
- **行号跳转**: 快速跳转到指定行号
- **搜索结果高亮**: 在文件中突出显示所有匹配项
- **当前行指示**: 清晰显示当前光标所在行

### CSV 表格
- **自动识别**: `.csv` / `.tsv` 打开即进入表格视图,自动识别分隔符与表头
- **冻结表头与行号**: 纵向滚动时表头不动,横向滚动时行号列不动
- **单元格框选**: 单击 / Shift 单击 / 拖动选择矩形,`Ctrl+C` 复制为 TSV
- **列筛选**: `Ctrl+L`,支持 `列名:值`、`列名=值`、`-列名:值`;保留原行号,关闭回到原位置
- **行书签**: 标记可疑行,`F2` 在书签之间跳转
- **会话恢复**: 重开时回到上次的文件、位置、书签与视图;空窗口列出最近打开
- **表格 / 文本切换**: 在标题栏的 `表格 ▾` 菜单里切回纯文本视图(同一菜单里也能换分隔符)

### 用户界面
- **深色/浅色模式**: 支持主题切换
- **系统托盘**: 托盘菜单可显示窗口或退出程序(关闭窗口本身会保存工作区并直接退出)
- **流畅滚动**: 即使大文件也能保持流畅的滚动体验

## 安装与更新

Windows x64 从 [Releases](https://github.com/tansen87/Peek/releases/latest) 下载 `Peek_<版本>_x64-setup.exe` 安装。
每用户安装到 `%LOCALAPPDATA%\Programs\Peek`,不需要管理员权限。

应用启动 30 秒后会静默检查一次更新,此后每天一次;也可以点标题栏的刷新图标手动检查。
发现新版本后由你决定是否下载;下载完成并通过签名校验后,点「安装并退出」会先保存当前工作区,再启动安装程序。

## 使用方法

1. 启动 Peek 应用
2. 点击标题栏上的文件夹图标选择要打开的文件（标题栏就是菜单栏：左边是路径，右边是动作与设置，按住空白处可拖动窗口）
3. 也可以直接将文件拖拽到 Peek 窗口中打开

### 文件操作

| 操作 | 说明 |
|------|------|
| 打开文件 | 点击标题栏的文件夹图标,或通过命令行传递文件路径 |
| 切换标签 | 点击标签页或使用快捷键 |
| 关闭标签 | 点击标签页上的关闭按钮 |
| 搜索文本 | 点击标题栏的放大镜图标或使用快捷键 |
| 跳转行号 | 点击标题栏的"跳到行"图标,输入目标行号 |
| 切换编码 | 点击标题栏的 `UTF-8` 下拉,六个常用编码之外走「更多编码…」 |
| 换分隔符 | 点击标题栏的 `表格` 下拉,在「分隔符」里选逗号 / 制表符 / 分号 / 竖线 / 尖号 |
| 标记行 | 点击标题栏的书签图标,或 `Alt + M` |

### 快捷操作

- **打开**: `Ctrl + O`
- **搜索**: `Ctrl + F`
- **替换**: `Ctrl + H`
- **跳转**: `Ctrl + G`
- **筛选**: `Ctrl + L`
- **关闭**: `Ctrl + W`
- **主题**: `Ctrl + T`
- **表格 / 文本**: `Ctrl + Shift + T`
- **标记 / 取消标记当前行**: `Alt + M`
- **下一个 / 上一个书签**: `F2` / `Shift + F2`

## 开发

> 用 AI 改这个仓库前,先让它读 [`docs/index.md`](./docs/index.md):那里有目录地图、状态不变量、引擎契约、踩过的坑和验证清单。

环境:**Rust ≥ 1.100**(见 `crates/peek-app/Cargo.toml` 的 `rust-version`)。gpui-kit 0.13 的宏用到 unstable 特性 `trim_prefix_suffix`,1.95 上会 `error[E0658]`——工具链不够就先 `rustup default stable`。前端已随 Tauri 一起移除,整个应用是一个 GPUI 进程,没有 `pnpm dev` / `tauri dev` 这层壳。

### 运行

```bash
cargo run -p peek                       # 空窗口
cargo run -p peek -- "D:\logs\big.log"  # 顺带打开一个文件
```

首次编译要构建 GPUI 渲染栈(`Cargo.toml` 里那几个 `opt-level = 3` 的包),较慢;之后改代码的增量编译约 10 秒,主要在链接。等价于直接跑 `target/debug/peek.exe`:`dev` profile 不做 LTO、带行号信息,panic 有 backtrace。

### 日志

应用用 `env_logger`,默认过滤级别 `warn`。验证功能是否真的触发时先开日志:

```powershell
$env:RUST_LOG="debug"; cargo run -p peek   # PowerShell
```

```bash
RUST_LOG=debug cargo run -p peek           # Git Bash
RUST_LOG=peek=debug cargo run -p peek      # 只看本 crate
```

托盘初始化失败、行加载失败这类问题走 `log::error!`,默认级别下也能看到。

### 两个坑

- **关闭窗口 = 保存工作区并退出进程**(`QuitMode::LastWindowClosed` + `on_window_should_close`)。若关窗后仍提示 `peek.exe` 被占用(下次 `cargo run` 报 `LNK1104: 无法打开文件`),说明有调试中断遗留的进程,用任务管理器结束即可。
- 想用调试器看局部变量时:`[profile.dev]` 现在是 `debug = "limited"`(只有行号表,能断点、看不到变量值),临时改成 `debug = 2` 即可。

### 测试

```bash
cargo test -p peek                        # 全部,含真实窗口/键盘事件/对话框
cargo test -p peek --lib ensure_range     # 按名字过滤单个用例
```

### 发布

先改 `crates/peek-app/Cargo.toml` 的 `version`,再推一个与它完全一致的 tag:

```bash
git tag v0.1.2
git push origin v0.1.2
```

`.github/workflows/release.yml` 会跑测试、构建 release、用 NSIS 打安装包、minisign 签名,并发布
`Peek_<版本>_x64-setup.exe`、`.minisig` 与 `latest.json`。仓库 secret 需要 `PEEK_MINISIGN_KEY`
(本机 `%USERPROFILE%\.peek\release\peek-minisign.key` 的内容,切勿提交)。

视图测试用 `visual_test_context`:`settle()` 给后台读取线程真实时间,`drain()` 是有上限的 tick 循环(出现"每帧重算"的 livelock 会断言失败,不会挂死)。不要用 `run_until_parked()` —— 本应用有持续重绘,它可能永不返回。
