# 小水獭输入法 (Lutra)

100% 离线、隐私优先的 Windows 64 位中文输入法，纯 Rust 自研，内置轻量级字符级神经网络重排（GRU）与可选 ONNX (`ort`) 插件接口。

专为金融、内网办公等对数据安全有严格要求的场景设计：

- **零联网依赖**：Workspace 依赖树中不包含任何 HTTP/Socket 网络库，可通过 `Cargo.lock` 静态审计。
- **双进程隔离架构**：借鉴小狼毫（Weasel）工程经验，将极薄的 TSF COM DLL（注入宿主进程）与单实例后台引擎/候选窗彻底分离，避免模型在多进程重复加载或崩溃拖垮办公软件。
- **纯 CPU 离线神经重排**：内置纯 Rust 字符级 GRU 语言模型（支持共享前文隐状态批量打分、可加载外部训练权重），并预留 `--features onnx` 接入 INT8 量化外部模型。
- **隐私无痕护栏**：支持敏感窗口/密码框无痕模式（关闭自学习与清空内存上下文），绝不记忆纯数字串。

## 架构概览

```text
[Excel / Chrome / UWP / 业务终端]
        │ 加载极薄 COM DLL
        ▼
  lutra-tsf.dll (x64, windows-rs)
    · OnTestKeyDown 只读判定，不改状态
    · 全 COM 回调 catch_unwind 兜底防崩溃
    · 80ms 管道超时，后端离线瞬间退化为英文直通
        │ Named Pipe (\\.\pipe\lutra-ime-v1, SDDL 放行 UWP/AppContainer)
        ▼
  lutra-daemon.exe (全机单实例)
    · lutra-core: 拼音 DAG + 词典 + N-gram + 纯 Rust GRU 神经重排
    · Per-Monitor DPI Aware V2 + 不抢焦点置顶候选窗 (WS_EX_NOACTIVATE)
```

## 目录结构

- `crates/lutra-protocol`：前后端共享 IPC 协议（长度前缀 + bincode）。
- `crates/lutra-core`：M1 核心引擎（拼音切分、词典、N-gram、纯 Rust GRU 神经重排、可选 ONNX 接口、隐私词典）。
- `crates/lutra-cli`：命令行交互试打与逐键延迟压测工具。
- `crates/lutra-daemon`：M2 Windows 64 位后台守护进程与候选悬浮窗。
- `crates/lutra-tsf`：M2 Windows 64 位 TSF COM DLL（含 `IMMERSIVESUPPORT` 与 `SYSTRAYSUPPORT` 注册）。

## 接入开源大词库（雾凇拼音 `rime-ice`）

仓库内置精简演示词表以便零外部文件直接单测；日用推荐编译开源的 **雾凇拼音（`rime-ice`）** 词库（约 55 万词条）为单个紧凑的二进制 `data/lutra.ltrd`（启动加载 < 100ms，运行时 100% 离线）：

```bash
# macOS / Linux（仅构建阶段下载词表，运行时零联网）
./scripts/build-rime-ice-dict.sh

# Windows PowerShell
.\scripts\build-rime-ice-dict.ps1
```

也可以用 `lutra-dict-builder` 叠加企业/金融专属 TSV 词表并提高权重：

```bash
cargo run --release -p lutra-dict-builder -- \
  --output data/lutra.ltrd \
  --rime data/rime-ice/8105.dict.yaml \
  --rime data/rime-ice/base.dict.yaml \
  --weight 2.5 --tsv path/to/finance_terms.tsv
```

`lutra-cli` 和 `lutra-daemon` 启动时会自动加载同级目录或 `data/lutra.ltrd`（也可通过 `--dict` 或 `LUTRA_DICT_PATH` 指定）。

### 自定义词库模板（可下载使用）

仓库提供了 3 种可直接下载修改的词库模板（详见 [`examples/dict/README.md`](examples/dict/README.md)）：

- [`examples/dict/lutra_dict_template.tsv`](examples/dict/lutra_dict_template.tsv) — **推荐**，`拼音<TAB>词语<TAB>词频`，支持精确控制多音字与权重
- [`examples/dict/lutra_dict_template.txt`](examples/dict/lutra_dict_template.txt) — 每行一个纯中文词（可选 `<TAB>词频`），导入时自动注音
- [`examples/dict/lutra_dict_template.dict.yaml`](examples/dict/lutra_dict_template.dict.yaml) — Rime 兼容格式（`词语<TAB>拼音<TAB>权重`）

在「设置（词库 / 快捷键）… → 导入词库…」中选择上述文件即可自动编译、启用并热加载。

## 快速体验（M1 离线引擎与延迟压测）

在 macOS / Linux / Windows 均可直接运行：

```bash
# 运行单元测试
cargo test --workspace

# 交互式试打
cargo run --release -p lutra-cli

# 运行逐键延迟压测 (P50 / P95 / P99)
cargo run --release -p lutra-cli -- --bench
```

## Windows 64 位使用方式

### 方式一：免注册、零管理员权限绿色体验模式（推荐先试）

适合没有管理员权限的办公电脑，下载 [Releases](https://github.com/ginuim/lutra/releases) 或 Actions 中的 `lutra-windows-x64-portable.zip` 解压后：

1. 直接双击 **`start-portable.bat`**（或命令行执行 `lutra-daemon.exe --portable`）；
2. 切到记事本 / 浏览器 / 聊天窗口直接打拼音即可体验（自带 55 万词离线词库）；
3. **默认收起在任务栏托盘区 & 默认支持轻按 `Shift`**：
   - 轻按 `Shift`：输入拼音时直接原样上屏字母并切英文；空闲时切换中/英文模式（如需关闭可加 `--no-shift-toggle`）。
   - 任务栏托盘图标：左键点击切换 `中 / En`（橙点为中文、灰点为英文），双击或右键托盘菜单可勾选「显示悬浮状态条」或退出；悬浮条支持点击 `—` 一键收起到任务栏、拖拽「小水獭」徽标移动位置、点击 `×` 退出，并会记住显示/收起偏好（可用 `--float-bar` 或 `--tray` 覆盖）。

### 方式二：正式 TSF 输入法模式（需管理员权限）

正式在系统语言栏与 UWP 应用中启用完整 TSF 输入法：

```powershell
# 1. 启动后台引擎守护进程
.\lutra-daemon.exe

# 2. 以管理员身份注册 64 位 TSF COM DLL
regsvr32 .\lutra_tsf.dll

# 卸载时执行：
regsvr32 /u .\lutra_tsf.dll
```

## License

MIT
