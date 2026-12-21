# Off-CCD (OCCD) v2

轻量级 Windows CPU 亲和性与优先级管理工具，专为 AMD 多 CCD 处理器优化，现已使用 **Rust + 原生 Win32** 彻底重构。

Lightweight Windows CPU affinity and priority manager optimized for AMD multi-CCD processors, rewritten in **Rust + native Win32**.

[中文说明](#中文说明) | [English Description](#english-description)

---

## 中文说明

Off-CCD (OCCD) v2 是一款面向性能玩家与工作站用户的轻量级 CPU 调度辅助工具。通过将指定进程精准绑定到目标 CCD、关闭超线程（SMT）或调整进程优先级，降低跨 CCD 通信延迟与调度抖动。

### v2 核心升级

- **原生重构与极简架构：** 采用 Rust + 原生 Win32 + Direct2D / DirectWrite 渲染，启用 Windows 11 DWM 圆角、沉浸式暗色标题栏与 `DWMSBT_MAINWINDOW` 提示，客户区采用 S2 不透明中性石墨底色（避免跨显卡与远程桌面黑屏闪烁，Windows 10 下同样一致）。
- **彻底告别 WMI 轮询：** 监控引擎改用单次 `CreateToolhelp32Snapshot` 进程快照配合内存哈希索引，每周期 O(1) 查找规则，消除 v1 的 WMI `N+1` 查询风暴。
- **零泄漏资源管理：** 全链路使用 RAII 句柄与 GDI/COM 守卫（`OwnedHandle`、`OwnedIcon`、`OwnedMenu`、`OwnedBrush`、`OwnedFont`、`OwnedMutex`、`ComGuard`），确保异常与退出路径无句柄泄漏。
- **紧凑极简界面：** 采用方案 D 紧凑竖版布局与 S2 中性极简风，提供「策略编辑」「已保存规则」「核心可视化矩阵」三套视图。
- **零运行库依赖：** 使用 `x86_64-pc-windows-msvc` 静态链接 CRT，单文件绿色运行，无需安装额外运行库。

### v1 与 v2 性能对比

实测基线来源：AMD Ryzen 9 8940HX（16C/32T）平台，载入同一份真实 `ProcessConfig.ini`（25 条规则，UTF-16 LE BOM）；v2 在隐藏后台静默态下通过 `WMI-Activity/Trace` 抓包与 60 秒连续压测实测。

| 指标 | v1 (AutoHotkey v2) | v2 (Rust + 原生 Win32) |
| :--- | :--- | :--- |
| 后台轮询方式 | 每 3 秒 N+1 次 `Win32_Process` WMI 查询 | 单次 `Toolhelp32Snapshot` 快照（**0 次** WMI 查询） |
| 44 条规则 CPU 占用（单核） | 约 103.1%（`WmiPrvSE.exe` 90.1% + `Winmgmt` 9.4% + `Off-CCD.exe` 3.6%） | — |
| 25 条规则 CPU 占用（默认 3s 间隔） | 约 57.8%（单核） | **0%**（9s 采样，单核与 32T 均显示 0%） |
| 25 条规则 CPU 占用（1s 高频压测） | — | 单核 **1.04%**（整机 32T **0.03%**，与 0 规则空扫一致） |
| 暂停监控 CPU 占用 | — | **0%**（`Condvar` 阻塞，0 次系统调用） |
| 内存占用（后台静默） | — | 私有提交 **2.03 MB** / 工作集 **11.58 MB**（含共享 Direct2D/DirectWrite DLL） |
| 60 秒压测稳定性（1s × 60 轮） | — | `Priv` 2.30 → 2.20 MB、`Handles` 恒 129、`GDI` 恒 16、`USER` 恒 7 |
| 单文件 Release 体积 | 约 1.3 MB | **591.0 KB**（`605,184` 字节，零动态 CRT 依赖） |

### 核心功能

- **动态硬件拓扑识别：** 启动时调用 `GetLogicalProcessorInformationEx`，按共享 L3 缓存自动识别 CCD 分组、物理核心、SMT 线程对与多 Processor Group，不再硬编码核心数量或奇偶线程位置；单 CCD / Intel / 虚拟机自动回退为单组 `CCD0`。
- **可视化核心矩阵与自定义掩码：** 支持按 CCD 卡片直观勾选单核（带描边标识系统核心 0，每组支持「全选 / 清空」且至少保留 1 个线程），并与可编辑十六进制掩码双向实时联动（支持 `group:0xMASK` 多组格式）。
- **六档优先级调节：** 支持「保持默认 / Idle / 低于正常 / 正常 / 高于正常 / 高」六档优先级，兼顾旧版 `High` / `Low` 布尔键无损迁移。
- **3 个 Afterburner 风格预设槽：** 左键快速载入预设，右键弹出菜单保存当前配置或重命名槽位。
- **规则管理列表：** 内置搜索筛选、在线 PID 状态灯与规则摘要胶囊；单击选中，双击跳转编辑，支持「新建 / 导入 / 删除 / 全部还原」（导入支持合并覆盖或替换全部规则，内置 4 MiB 上限校验）。
- **单实例无重启唤醒：** 通过命名互斥量 `Local\Off-CCD_SingleInstance` 与自定义消息唤醒已有窗口；即使同时开启「静默启动」与「隐藏托盘图标」，再次双击 `Off-CCD.exe` 也会直接唤出主界面，不会强杀重启后台进程。
- **托盘菜单与低打扰监控：** 右下角托盘左键显隐主界面，右键支持暂停/恢复监控、打开配置目录、全部还原与退出。扫描间隔可在 `1 / 2 / 3 / 5 / 10s` 间调节，默认开启「仅偏差时写入」并通过 PID 创建时间防复用。
- **中英双语热切换与主题跟随：** 支持 `中文 / English` 原地热切换（无需重启进程），以及「跟随系统 / 深色 / 浅色」三种主题模式（实时响应系统深浅色切换）。
- **系统关键进程保护：** 内置不可变黑名单（`explorer.exe`、`dwm.exe`、`csrss.exe`、`smss.exe`、`winlogon.exe`、`services.exe`、`lsass.exe`），防止因 Windows 亲和性继承机制导致子进程异常受限。

### 图标创意

**I2 · 极简双 CCD 晶片**

- **底座造型：** 采用石墨圆角方形底座（`#23252B`）配合极细浅色内描边，兼顾深色与浅色任务栏下的轮廓辨识度与对比度。
- **左侧晶片（Off）：** 灰暗晶片叠加斜线，象征隔离并关闭跨 CCD 干扰，呼应项目名中的 **Off**。
- **右侧晶片（Active）：** 翡翠绿晶片（`#34C759`）点缀核心格点，代表经过精准调度、持续活跃工作的目标 CCD。
- **多尺寸适配：** `logo.ico` 内置 `16 / 24 / 32 / 48 / 64 / 256` 六帧 PNG 图标；在 `16 / 24 px` 小尺寸帧自动简化内部纹理并略微加粗描边，在任务栏与系统托盘下依然锐利清晰。

### 下载使用与 v1 升级兼容性

1. 从 Releases 下载 `Off-CCD.exe` 并放在独立目录运行（静态链接 CRT，零运行库依赖）。
2. 双击启动时，应用通过 Manifest（`requireAdministrator`）自动请求管理员权限；通过计划任务自启时以 `/RL HIGHEST` 静默运行，无 UAC 弹窗。
3. **v1 无缝升级：**
   - 可直接复用原有同目录 `ProcessConfig.ini`（严格保留 **UTF-16 LE BOM** 读写，兼容历史 UTF-8 文件并完整保留中文进程名与未知节），写入采用原子替换防损坏。
   - 若旧版未设置 `Priority` 键，启动时自动按 `High=1 → High`、`Low=1 → BelowNormal`、其余 `→ Inherit` 迁移，写回时同时保留旧键兼容。
   - 直接复用原有开机自启计划任务名 `Off-CCD_AutoStart`（`/AutoStart` 参数忽略大小写）。
   - 旧版 AutoHotkey v2 最终代码已归档至 Git 标签 `v1-ahk-final`，可随时回溯。

### 卸载与还原

Off-CCD 对 CPU 亲和性与优先级的修改仅在内存中即时生效，不会改动系统内核或注册表策略。如需彻底卸载：

1. 打开右上角设置菜单，取消勾选「开机自启动」（自动清理计划任务 `Off-CCD_AutoStart`）。
2. 在托盘右键菜单、右上角设置菜单或「已保存规则」视图中点击「全部还原」（将所有运行中进程恢复为全核心与 Normal 优先级，跳过受保护与关键系统进程）。
   - 如需离线应急还原，也可在资源管理器中右键以 PowerShell 运行仓库附带的 [Reset-Affinity.ps1](./Reset-Affinity.ps1)。
3. 在托盘菜单点击「退出」，随后删除 `Off-CCD.exe` 与同目录 `ProcessConfig.ini` 即可。

### 本地构建与测试

环境要求：Windows、Rust 工具链（`x86_64-pc-windows-msvc`）与 Visual Studio C++ Build Tools。

```powershell
# 运行单元测试（调试二进制不含 requireAdministrator，可直接以普通权限运行）
cargo test --locked --target x86_64-pc-windows-msvc

# 构建 Release 单文件（内嵌 6 帧 logo.ico 与 UAC Manifest，静态链接 CRT）
cargo build --release --locked --target x86_64-pc-windows-msvc

# 如需重新生成 I2 图标（logo.ico）
powershell -ExecutionPolicy Bypass -File scripts/gen-icon.ps1
```

### 致谢与许可证

本项目 v1 原型由 Google Gemini 协作编写，v2 由 Rust + 原生 Win32 彻底重构并持续迭代。

项目采用 [MIT License](./LICENSE) 开源。

---

## English Description

Off-CCD (OCCD) v2 is a lightweight Windows CPU affinity and priority manager built for performance enthusiasts and workstation users. Rewritten in **Rust + native Win32**, it binds target processes to specific CCDs, toggles SMT, and tunes process priorities to reduce cross-CCD latency and scheduling jitter.

### What's New in v2

- **Native Architecture:** Built with Rust, native Win32, Direct2D, and DirectWrite. Applies Windows 11 DWM rounded corners, immersive dark title bar, and the `DWMSBT_MAINWINDOW` hint, using solid S2 neutral client colors to avoid black-frame flicker across GPUs and RDP (consistent look on Windows 10).
- **Zero WMI Polling:** Replaces v1's per-rule `Win32_Process` WMI queries with a single `CreateToolhelp32Snapshot` pass per interval and O(1) in-memory rule lookup.
- **Leak-Free RAII Guards:** Wraps OS handles, GDI objects, menus, icons, mutexes, and COM initialization in RAII guards (`OwnedHandle`, `OwnedIcon`, `OwnedMenu`, `OwnedBrush`, `OwnedFont`, `OwnedMutex`, `ComGuard`).
- **Compact Minimal UI:** Implements the compact vertical Plan D layout with the S2 neutral minimal aesthetic across three views: Editor, Saved Rules, and Core Matrix.
- **Zero Runtime Dependencies:** Statically links the MSVC CRT (`+crt-static`) into a single portable executable.

### v1 vs. v2 Performance Comparison

Measured on AMD Ryzen 9 8940HX (16C/32T) using the same live `ProcessConfig.ini` (25 rules, UTF-16 LE BOM). v2 metrics were collected silently via `WMI-Activity/Trace` and a 60-second soak run.

| Metric | v1 (AutoHotkey v2) | v2 (Rust + Native Win32) |
| :--- | :--- | :--- |
| Polling Mechanism | N+1 `Win32_Process` WMI queries every 3s | Single `Toolhelp32Snapshot` pass (**0** WMI queries) |
| CPU Usage (44 rules, 1 core) | ~103.1% (`WmiPrvSE.exe` 90.1% + `Winmgmt` 9.4% + `Off-CCD.exe` 3.6%) | — |
| CPU Usage (25 rules, default 3s) | ~57.8% (1 core) | **0%** (9s sample, 0% on both 1 core and 32T) |
| CPU Usage (25 rules, 1s stress) | — | **1.04%** of 1 core (**0.03%** total 32T; identical to 0-rule scan) |
| CPU Usage (paused) | — | **0%** (blocked on `Condvar`, 0 syscalls) |
| Memory (silent background) | — | **2.03 MB** Private / **11.58 MB** Working Set (incl. shared D2D/DWrite DLLs) |
| 60s Soak Stability (1s × 60 scans) | — | `Priv` 2.30 → 2.20 MB, `Handles` 129 → 129, `GDI` 16 → 16, `USER` 7 → 7 |
| Release Executable Size | ~1.3 MB | **591.0 KB** (`605,184` bytes, zero dynamic CRT DLLs) |

### Key Features

- **Dynamic Topology Detection:** Uses `GetLogicalProcessorInformationEx` to discover L3/CCD groups, physical cores, SMT sibling pairs, and multiple processor groups without hardcoded thread counts or even/odd assumptions. Single-CCD, Intel, and VM environments fall back cleanly to `CCD0`.
- **Interactive Core Matrix & Hex Masks:** Toggle individual threads per CCD card (Core 0 is outlined; each group offers All/Clear while keeping at least 1 thread active), synced bidirectionally with an editable hex mask (`group:0xMASK` supported).
- **Six Priority Levels:** Supports `Inherit / Idle / Below Normal / Normal / Above Normal / High` with seamless migration from legacy `High`/`Low` flags.
- **3 Afterburner-Style Presets:** Left-click to load a preset; right-click to save current flags or rename the slot.
- **Saved Rules Manager:** Real-time search, live PID status indicator, compact rule summary badges, double-click to edit, plus New, Import, Delete, and Reset All actions (import merges/replaces rules safely with a 4 MiB size cap).
- **Single-Instance Wake-Up:** Uses `Local\Off-CCD_SingleInstance` and a custom registered window message to restore the running window. Double-clicking `Off-CCD.exe` restores the UI even when both Silent Start and Hide Tray Icon are enabled, without killing or restarting the background monitor.
- **Tray Controls & Configurable Scanning:** Left-click the tray icon to toggle window visibility; right-click to pause/resume, open the config folder, reset all processes, or exit. Supports `1 / 2 / 3 / 5 / 10s` intervals and `Write on Diff Only` (with process creation-time verification to avoid PID reuse bugs).
- **Live Bilingual UI & System Theme:** Switch between Chinese and English in place without restarting, and follow Windows Light/Dark mode dynamically.
- **System Process Protection:** Immutable blocklist (`explorer.exe`, `dwm.exe`, `csrss.exe`, `smss.exe`, `winlogon.exe`, `services.exe`, `lsass.exe`) prevents accidental affinity inheritance across child processes.

### Icon Concept

**I2 · Minimal Dual-CCD Die**

- **Base Silhouette:** A graphite rounded square (`#23252B`) with a fine light inner stroke maintains crisp contrast on both dark and light taskbars.
- **Left Die (Off):** A dimmed die with a diagonal slash represents isolating and disabling cross-CCD interference — echoing the **Off** in Off-CCD.
- **Right Die (Active):** An emerald green die (`#34C759`) with subtle core tiles represents the active, precisely scheduled target CCD.
- **Multi-Size Precision:** `logo.ico` embeds 6 PNG frames (`16 / 24 / 32 / 48 / 64 / 256 px`), simplifying internal details and slightly thickening the border at `16 / 24 px` so the tray icon stays sharp.

### Usage & v1 Upgrade Compatibility

1. Download `Off-CCD.exe` from Releases and place it in a dedicated folder (statically linked CRT, no runtime installers required).
2. Double-click to run; the embedded `requireAdministrator` manifest handles UAC elevation, while scheduled autostart launches silently with `/RL HIGHEST`.
3. **Seamless v1 Upgrade:**
   - Directly reads and writes `ProcessConfig.ini` alongside the executable in **UTF-16 LE BOM** (also accepts legacy UTF-8 files), preserving non-ASCII process names and unknown sections via atomic replacement.
   - Migrates legacy rules without a `Priority` key (`High=1 → High`, `Low=1 → BelowNormal`, otherwise `Inherit`) while keeping `High`/`Low` keys synchronized on save.
   - Reuses the existing `Off-CCD_AutoStart` Task Scheduler entry (case-insensitive `/AutoStart` argument).
   - The final AutoHotkey v2 version is preserved under the `v1-ahk-final` Git tag.

### Uninstallation & Reset

All affinity and priority changes live only in memory. To remove Off-CCD cleanly:

1. Open the Settings menu and uncheck **Start on Boot** (removes the `Off-CCD_AutoStart` scheduled task).
2. Click **Reset All** from the tray menu, the Settings menu, or the Saved Rules view to restore running processes to full affinity and Normal priority (skipping protected/critical system processes).
   - As an offline fallback, run [Reset-Affinity.ps1](./Reset-Affinity.ps1) with PowerShell from File Explorer.
3. Click **Exit** in the tray menu, then delete `Off-CCD.exe` and `ProcessConfig.ini`.

### Build & Test Locally

Requirements: Windows, Rust (`x86_64-pc-windows-msvc`), and Visual Studio C++ Build Tools.

```powershell
# Run unit tests (debug test binaries omit requireAdministrator and run unelevated)
cargo test --locked --target x86_64-pc-windows-msvc

# Build release executable (embeds 6-frame logo.ico, UAC manifest, static CRT)
cargo build --release --locked --target x86_64-pc-windows-msvc

# Regenerate the I2 icon (logo.ico)
powershell -ExecutionPolicy Bypass -File scripts/gen-icon.ps1
```

### Credits & License

The original v1 prototype was developed with the assistance of Google Gemini; v2 is a full Rust + native Win32 rewrite.

Licensed under the [MIT License](./LICENSE).
