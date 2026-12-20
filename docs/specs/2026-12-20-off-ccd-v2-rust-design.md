# Off-CCD v2（Rust + 原生 Win32）设计规格说明

- **日期**：2026-12-20
- **状态**：待用户审查确认
- **目标版本**：`v2.0.0`

## 1. 背景与目标

Off-CCD v1（`Off-CCD.ahk`）使用 AutoHotkey v2 编写，在 [历史会话](conversation://0d0177e4-cc95-4374-813f-c2ea4e4aa988) 中排查发现严重的 CPU 占用问题：

- `ProcessMonitor` 每 3 秒执行一次 `ComObjGet("winmgmts:")`，并为 `ProcessConfig.ini` 中的每个 `.exe` 条目单独发起一次 `Win32_Process` WMI 全量查询（N+1 轮询风暴）。
- 实测基线（Ryzen 9 8940HX，16C/32T）：
  - 44 条规则：`WmiPrvSE.exe`（90.1%）+ `Winmgmt`（9.4%）+ `Off-CCD.exe`（3.6%）≈ **103.1% 单核**。
  - 精简至 25 条规则：合计仍约 **57.8% 单核**。
- 此外 v1 还存在：`GetCombinedProcessList()` 遗漏过滤 `Presets` 节、硬编码 `TotalThreads // 2` 与偶数位 SMT、`HandleProgChange()` 仅比对列表长度导致筛选结果陈旧、隐藏托盘后双击 exe 通过 `#SingleInstance Force` 强杀重启后台进程等问题。

**v2 成功标准**：

1. **极致低占用**：常驻后台（及默认打开窗口）CPU 稳定在 **< 0.1%**（任务管理器通常显示 `0%`），零 WMI 调用；常驻工作集内存控制在 **2–6 MB**；Release 单文件 `Off-CCD.exe` 体积目标 **< 1.5 MB**，零运行环境依赖。
2. **功能与体验升级**：完整落实方案 D 紧凑竖版 + S2（Win11 Mica 中性极简风）设计语言，并包含全部已确认的增强功能。
3. **无痛升级兼容**：可直接读取并无损更新现有 `ProcessConfig.ini`（UTF-16 LE BOM）与 `Off-CCD_AutoStart` 计划任务。
4. **工程可验证**：核心逻辑具备 `cargo test` 单元测试，GitHub Actions 自动跑测试后构建发布单文件 `Off-CCD.exe`。

## 2. 技术栈与仓库结构

- **语言与构建**：Rust（stable，`x86_64-pc-windows-msvc`，通过 `.cargo/config.toml` 开启 `+crt-static` 静态链接 CRT，确保下载即用）。
- **核心依赖（保持极简）**：
  - `windows`（仅启用必需 feature，不重复引入 `windows-sys`）：统一覆盖 Win32 窗口与消息循环、原生 `EDIT` 控件、`CreateToolhelp32Snapshot`、`GetLogicalProcessorInformationEx`、`OpenProcess` / `SetProcessAffinityMask` / `SetProcessGroupAffinity` / `SetPriorityClass`、`Shell_NotifyIconW`、DWM 圆角与 Mica、`Direct2D` + `DirectWrite` 渲染；借助 COM 智能指针自动释放，避免手写 `Release()` 泄漏。
  - `winresource`（build-dependency）：嵌入 6 帧高清 `logo.ico` 与应用 Manifest（`requireAdministrator` + Per-Monitor v2 DPI + Common Controls v6）。
- **仓库目录规划**：

```text
Off-CCD/
├── .cargo/config.toml            # +crt-static 静态 CRT 配置
├── .github/workflows/build.yml   # Rust 测试 + Release 构建与发版
├── .gitignore                    # 忽略 target/、.superpowers/、本地 *.exe、*.log、test_*.ahk
├── Cargo.toml / Cargo.lock
├── build.rs                      # 嵌入 logo.ico 与 Manifest
├── logo.ico                      # I2 新版 6 帧高清图标 (16/24/32/48/64/256)
├── README.md                     # 更新 v2 说明，并写入 I2 图标设计创意（中英双语）
├── Reset-Affinity.ps1            # 保留作为独立应急脚本
├── docs/specs/                   # 设计规格文档
└── src/
    ├── main.rs                   # 入口、单实例互斥量与唤醒、消息循环
    ├── topology.rs               # CPU 硬件拓扑（L3/CCD、物理核、SMT、Processor Group）与掩码计算
    ├── config.rs                 # UTF-16 LE BOM INI 无损读写、旧键迁移、原子保存、黑名单
    ├── monitor.rs                # Toolhelp32Snapshot 监控线程、PID 缓存、差异写入、一键还原
    ├── autostart.rs              # Off-CCD_AutoStart 计划任务查询/创建/删除
    ├── i18n.rs                   # 中文 / English 文案表
    ├── tray.rs                   # 系统托盘图标与右键菜单
    └── ui/
        ├── mod.rs                # 主窗口、状态管理、视图切换（编辑 / 规则列表 / 核矩阵）
        ├── theme.rs              # S2 深色 / 浅色 / 跟随系统色板与 DWM Mica/圆角配置
        ├── render.rs             # Direct2D / DirectWrite 控件绘制（分段栏、胶囊、开关、列表、核矩阵）
        └── widgets.rs            # 透明原生 EDIT（IME 友好）及命中测试、右键/弹出菜单
```

- **旧版本处理**：删除主分支中的 `Off-CCD.ahk`，并在执行重构前创建归档标签 `v1-ahk-final` 指向当前 `cf87caf` 提交，历史记录完整保留。

## 3. 核心模块与接口设计

### 3.1 `topology.rs` — 动态 CPU 拓扑与掩码运算

- 启动时调用一次 `GetLogicalProcessorInformationEx`（`RelationCache` 筛选 Level 3 获取共享 L3 的 CCD 分组，`RelationProcessorCore` 获取物理核与 SMT 线程对）。
- **分组规则**：
  - 将逻辑处理器表示为 `CpuSlot { group: u16, index: u8, core_id: u32, ccd_id: usize, is_smt_sibling: bool, global_id: usize }`。
  - 若处理器无多个 L3 缓存（单 CCD / Intel / 虚拟机），回退为单个逻辑组 `CCD0`，UI 自动隐藏不适用的双 CCD 切换或禁用 `CCD1`。
  - 若系统存在 2 个及以上 L3 共享组（例如 Ryzen 9 8940HX 两个 32 MB L3 CCD），按第一个处理器全局编号升序映射为 `CCD0`、`CCD1`（若 ≥3 个 CCD，矩阵视图按实际 CCD 卡片动态渲染，快捷开关保留前两个主 CCD）。
  - 线程编号不假设连续或偶数位：每个物理核下首个逻辑线程标记为 `is_smt_sibling = false`，其余同核线程标记为 `true`。
- **掩码表示**：
  - `AffinityMask` 使用 `GroupMask { group: u16, mask: u64 }`（覆盖单组 ≤64 线程及多 Processor Group 系统）；INI 中 `CustomMask` 对组 0 写作 `0xXXXXXXXX`（33–64 线程为 16 位大写），非 0 组写作 `{group}:0xXXXXXXXXXXXXXXXX`。
- **预设旗标到掩码计算（纯函数 `calculate_mask`）**：
  1. 若存在 `custom_mask` 且非 0，直接与系统有效掩码求交集；若为空则拒绝/回退。
  2. 若 `only_core0 = true`，返回仅含系统全局核心 0（Group 0，Bit 0）的掩码。
  3. 否则计算基础选区：`ccd0` 选 `CCD0` 全部线程、`ccd1` 选 `CCD1` 全部线程；两者均未选或均选时选全部可用线程。
  4. `core0` 控制：`true` 时强制置位 Core 0；`false` 时强制清零 Core 0（在 Core 0 所属组生效）。
  5. `smt = true`（禁用 SMT）时清除所有 `is_smt_sibling = true` 的位。
  6. 若结果掩码为 0，安全回退为该组首个有效线程（或 Core 0）。
- **只读摘要**：`summarize_rule(&Rule, &Topology, Lang)` 生成规则列表短标签（如 `CCD1 · 高`、`CCD0 · 无SMT`、`自定义(16T)`、`仅C0`）。

### 3.2 `config.rs` — 配置模型与 v1 兼容

- **文件路径**：固定为可执行文件同目录 `<exe_dir>\ProcessConfig.ini`（避免工作目录变化导致读写错位）。
- **编码与无损读写**：
  - 严格保留 **UTF-16 LE + BOM (`0xFF 0xFE`)** 读写（同时兼容读取 UTF-8 历史误存文件并在下次保存时规范化回 UTF-16 LE BOM），确保中文进程名（如 `直播伴侣.exe`）零乱码。
  - 保留未识别的自定义节或注释行；写入采用**原子替换**（写入同目录临时文件 `ProcessConfig.ini.tmp` → `flush` → `MoveFileExW` 替换），防止断电/崩溃写坏配置。
  - 解析失败时不覆盖内存中的有效配置，也不静默清空文件。
- **INI 键映射与旧版升级**：
  - `[Global]`：
    - 保留旧键：`Silent`（0/1）、`HideTray`（0/1）、`Language`（`zh` / `en`）
    - 新增可选键：`IntervalSec`（默认 `3`，合法值 `1/2/3/5/10`）、`SkipUnchanged`（默认 `1`）、`Theme`（`system` / `dark` / `light`，默认 `system`）、`Paused`（0/1，默认 `0`）
  - `[Presets]`（3 个槽位 `slot = 1..=3`）：
    - 保留旧键：`Name{s}`、`P{s}_Core0`、`P{s}_CCD0`、`P{s}_CCD1`、`P{s}_SMT`、`P{s}_OnlyCore0`、`P{s}_High`、`P{s}_Low`
    - 新增可选键：`P{s}_Priority`（`inherit` / `idle` / `below_normal` / `normal` / `above_normal` / `high`）、`P{s}_CustomMask`（十六进制字符串，为空表示按旗标计算）
  - `[<process.exe>]`：
    - 保留旧键：`Core0`、`CCD0`、`CCD1`、`SMT`、`OnlyCore0`、`High`、`Low`
    - 新增可选键：`Priority`、`CustomMask`
    - **旧键迁移规则**：当条目无 `Priority` 键时，`High == 1` → `High`，`Low == 1` → `BelowNormal`，两者皆 `0` → `Inherit`（不强行覆盖程序自带优先级；用户可在界面显式选择 `Normal`）。写回时同时写新键 `Priority` 与兼容旧键 `High`/`Low`（`High`→`1/0`，`BelowNormal`或`Idle`→`0/1`，其余→`0/0`），以及 `CustomMask`（存在时）。
- **关键系统进程黑名单**：
  - 内置不可变列表（大小写不敏感）：`explorer.exe`、`dwm.exe`、`csrss.exe`、`smss.exe`、`winlogon.exe`、`services.exe`、`lsass.exe`。
  - 启动加载时自动剔除黑名单条目并记入状态提示；保存时拦截并弹窗提示 Windows 亲和性继承风险。

### 3.3 `monitor.rs` — 零 WMI 后台监控引擎

- **线程模型**：独立工作线程，使用 `Condvar` / `WaitForSingleObject` 事件等待 `IntervalSec`（支持配置变更、暂停/恢复、保存规则后立即触发一次唤醒扫描，退出时 < 100 ms 优雅停止）。
- **单次快照扫描**：
  - 每个周期仅调用一次 `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)` + `Process32FirstW`/`Process32NextW`。
  - 进程名统一转 ASCII/Unicode 小写后在内存 `HashMap<String, Rule>` 中 O(1) 查找（**彻底消除 WMI 与磁盘 INI 轮询**）。
  - 同时汇总每个规则当前匹配的存活 PID 列表与总数，通过 `PostMessageW` 向主窗口发送轻量更新消息（仅在 UI 可见或计数变化时触发重绘）。
- **PID 状态缓存（防 PID 复用）**：
  - `applied_cache: HashMap<u32, AppliedState>` 记录 `{ creation_time: u64, rule_revision: u64, applied_mask: GroupMask, applied_priority: Priority }`。
  - 仅在 `SkipUnchanged == true` 时：
    - 若目标进程在当前周期命中规则，先查询最小权限 `PROCESS_QUERY_LIMITED_INFORMATION (0x1000)` 并调 `GetProcessTimes` 取 `creation_time`（或仅在 `applied_cache` 已命中该 PID 时校验 `creation_time`——新 PID 直接写入并记录 `creation_time`）。
    - 当 `creation_time` 与 `rule_revision` 均一致时**跳过 `SetProcessAffinityMask` / `SetPriorityClass`**，零多余写操作。
    - 若 `SkipUnchanged == false`（关闭“仅偏差写入”），则每周期重新核对/应用当前规则（用于对抗游戏/反作弊启动后重置亲和性的场景），仍只使用最小必需权限 `PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_INFORMATION`（去掉 v1 多余的 `PROCESS_DUP_HANDLE 0x0040`）。
  - 每周期清理已不存在 PID 的缓存项，避免内存增长。
- **六档优先级映射**：
  - `Inherit`：不调用 `SetPriorityClass`
  - `Idle` → `IDLE_PRIORITY_CLASS`
  - `BelowNormal` → `BELOW_NORMAL_PRIORITY_CLASS`
  - `Normal` → `NORMAL_PRIORITY_CLASS`
  - `AboveNormal` → `ABOVE_NORMAL_PRIORITY_CLASS`
  - `High` → `HIGH_PRIORITY_CLASS`
- **一键全部还原**：遍历当前进程快照（跳过 PID 0、PID 4、自身 PID），尽量为每个进程恢复其所属组的完整系统掩码与 `NORMAL_PRIORITY_CLASS`，忽略受保护/拒绝访问进程，返回成功数量供 UI Toast 展示。

### 3.4 `autostart.rs` 与单实例启动

- **管理员权限**：通过应用 Manifest 声明 `requireAdministrator`（双击运行触发一次 UAC，计划任务 `/RL HIGHEST` 启动则零弹窗），无需在 `main.rs` 内自启提权副本进程。`cargo test` 生成的独立测试二进制不受该 Manifest 影响，可直接以普通权限运行。
- **单实例与无重启唤醒**：
  - 创建命名互斥量 `Local\Off-CCD_SingleInstance`（避免跨会话冲突）与自定义消息 `RegisterWindowMessageW("Off-CCD.ShowWindow")`。
  - 若互斥量已存在，不强杀旧实例，而是定位旧主窗口（`FindWindowW` 按专属窗口类名）并 `PostMessageW` 唤醒显示主界面，随后退出新进程。
- **计划任务自启**：
  - 复用任务名 `Off-CCD_AutoStart`。
  - 查询：`schtasks /Query /TN "Off-CCD_AutoStart"`（隐藏控制台窗口 `CREATE_NO_WINDOW`）。
  - 创建：`schtasks /Create /TN "Off-CCD_AutoStart" /TR "\"<exe_path>\" /AutoStart" /SC ONLOGON /RL HIGHEST /F`。
  - 删除：`schtasks /Delete /TN "Off-CCD_AutoStart" /F`。

## 4. 界面与交互规格（方案 D + S2）

以本次头脑风暴确认的 S2 交互原型（本地临时预览 `.superpowers/brainstorm/offccd-v2-ui/s2-interactive.html`，不纳入 Git）为视觉与交互基准：

- **窗口形态**：宽约 `390 px`（按 DPI 等比缩放）、高约 `520 px` 紧凑竖版无边框感或现代 Win11 标题栏窗口（启用 `DWMWCP_ROUND` 圆角与 `DWMSBT_MAINWINDOW` Mica / 系统背景色回退；不支持 Mica 的 Win10 自动平滑回退为纯色 S2 石墨灰 `#1f2024` / `#f4f5f7`）。
- **主题策略**：`system`（监听 `WM_SETTINGCHANGE` `ImmersiveColorSet` 实时切换）/ `dark` / `light`。
- **双语切换**：`zh`（默认）/ `en`，切换后**原地热刷新所有文案**（无需像 v1 一样 `Reload()` 重启进程）。
- **三套核心视图**：
  1. **策略编辑**：
     - 目标程序组合框（原生 `EDIT` 输入 + 弹出下拉列表）：前缀/子串实时筛选已保存规则与当前运行进程（排除 `Global`/`Presets` 节，修正 v1 的遗漏 Bug）；按实际筛选内容而非长度差刷新。
     - 3 个胶囊预设按钮：左键加载，右键原生弹出菜单（`保存到该预设` / `重命名预设`）。
     - 5 个平滑开关：`仅 CCD0`、`仅 CCD1`、`含核心 0`、`禁用 SMT`、`仅核心 0`（开启 `仅核心 0` 或处于 `custom_mask` 时正确禁用/退出互斥状态）。
     - 六档优先级下拉选择 + 可直接编辑的十六进制亲和性掩码输入（回车/失焦校验并双向同步核矩阵）。
     - 「展开 N 核可视化矩阵」入口链接 + 底部主按钮「保存并应用」。
  2. **已保存规则列表**：
     - 实时搜索框 + 自绘虚拟滚动/裁剪列表（每行显示：进程名、策略摘要胶囊、运行绿灯与 PID 数）。
     - 单击选中、**双击跳转编辑该规则**；底部操作按钮：`新建` / `删除`（无选中时禁用）/ `全部还原`（带二次确认）。
  3. **核心可视化矩阵子视图**：
     - 按 `topology.rs` 探测出的实际 L3/CCD 分组卡片动态排布（每行 8 个圆角格子，带描边标识系统核心 0，悬浮提示物理核与逻辑线程号），每组支持 `全选` / `清空`（至少保留 1 个有效线程）。
     - 底部可编辑十六进制掩码与「应用此掩码」/ 顶部「完成」返回编辑视图。
- **齿轮设置菜单（右上角）与系统托盘菜单（右下角）**：
  - 齿轮菜单：`开机自启动`、`静默启动`、`隐藏托盘图标`、`仅偏差时写入`、`扫描间隔 (1/2/3/5/10s)`、`主题 (跟随系统/深色/浅色)`、`语言 (中文/English)`、`暂停/恢复监控`、`打开配置目录`、`全部还原`。
  - 托盘图标：左键切换显示/隐藏主界面；右键弹出 `显示主界面` / `暂停·恢复监控` / `打开配置目录` / `全部还原` / `退出`。
  - 点击右上角 `×` 隐藏到托盘而非退出；隐藏托盘且静默启动时，再次双击 `Off-CCD.exe` 通过单实例消息唤醒主界面。
- **底部状态栏**：实时显示扫描间隔与写入模式、上次扫描耗时（如 `0.14 ms`；暂停时显示 `—`）。
- **IME 兼容约束**：所有文本输入（目标进程框、规则搜索框、掩码框、重命名输入框）必须使用原生 Win32 `EDIT` 子控件，配色与 S2 主题同步，确保中文输入法候选框位置和上屏行为正常。

## 5. 图标设计与 README 创意说明

- **选定方案**：**I2 · S2 极简双 CCD 晶片**。
- **视觉规格**：
  - 石墨圆角方形底座（`#23252b`，极细浅描边提高在深/浅任务栏上的对比度）。
  - 内部对称放置两块 CCD 晶片轮廓：
    - 左侧晶片（灰暗 + 斜线）：代表被隔离/关闭干扰的 CCD（对应 **Off**）。
    - 右侧晶片（翡翠绿 `#34c759` + 核心格点）：代表被精准调度、活跃工作的目标 CCD（对应游戏/高优先级任务绑核）。
- **文件要求**：重构时生成标准多帧 `logo.ico`，包含 `16×16`、`24×24`、`32×32`、`48×48`、`64×64`、`256×256` 六档（`16/24` 帧去掉过细纹理确保托盘锐利），并在 `build.rs` 与托盘初始化中复用。
- **`README.md` 必含内容**：在中文说明与 English Description 中各新增一小节「图标创意 / Icon Concept」，简要阐释上述双 CCD 对称晶片（左暗 = Off / 隔离干扰，右绿 = 活跃绑核）的视觉寓意，并同步更新 v2 架构说明（Rust + 原生 Win32 + 零 WMI、构建/测试方式与升级兼容性）。

## 6. 错误处理与边界条件

| 场景 | 期望行为 |
| --- | --- |
| 目标进程为系统受保护进程（拒绝访问） | 静默跳过，不报错弹窗、不中断其他进程巡检，也不在状态栏刷错 |
| 用户输入非法或 `0x0` 十六进制掩码 | Toast 提示并恢复为上一次合法掩码，绝不写入 `0` 掩码 |
| 用户在核矩阵清空某 CCD 后只剩 0 线程 | 拦截并 Toast 提示「至少保留 1 个线程」 |
| 保存关键系统进程（如 `explorer.exe`） | 弹窗阻止并说明 Windows 亲和性继承风险 |
| `ProcessConfig.ini` 缺失 / 只读 / 损坏 | 缺失时按默认设置启动（保存时创建）；只读/写入失败时 Toast 报错且不破坏原文件；解析异常时跳过坏键并保留其余有效规则 |
| 规则匹配进程已退出 | 自动清理 `applied_cache` 对应条目，UI 运行灯熄灭 |
| 单 CCD / 核数非 2 的幂 / 虚拟机 CPU | 动态按 L3 与 `RelationProcessorCore` 渲染，不假定 `TotalThreads // 2` |
| 隐藏托盘 + 静默启动后再次双击运行 | 单实例唤醒已有实例主窗口，不杀死后台监控进程 |

## 7. 测试、构建与 CI/CD

- **本机工具链**：安装 `rustup`（`stable-x86_64-pc-windows-msvc`），复用已安装的 Visual Studio Community（`C:\Program Files\Microsoft Visual Studio\18\Community`）在本机执行 `cargo test` 与 `cargo build --release`。
- **单元测试（`cargo test`，脱离 GUI 运行）**：
  - `topology`：双 CCD 16C/32T（连续/交错 SMT 编号）、单 CCD、禁用 SMT、仅 Core 0、Core 0 开关、custom_mask、64 线程边界与摘要文案。
  - `config`：UTF-16 LE BOM 往返、中文进程名 `直播伴侣.exe`、旧版 `High`/`Low` 到 `Priority` 迁移、保留未知节/注释、黑名单过滤、原子写入失败保护、`Global`/`Presets` 不混入规则列表。
  - `monitor`：PID 复用（同 PID 不同 `creation_time` 必须重新应用）、`SkipUnchanged` 跳过逻辑、规则版本号递增触发重算、已退出 PID 缓存回收。
- **性能与零泄漏验收**：在本机实测新编译的 `Off-CCD.exe` 载入 `ProcessConfig.ini` 后，连续运行压测（高频切换视图/开关/打开关闭菜单 + 后台多轮 1s 扫描）：
  - `WmiPrvSE.exe` 由 Off-CCD 触发的查询数为 **`0`**，`Off-CCD.exe` 自身平均 CPU **< 0.1%**，工作集内存 **< 10 MB**（目标 2–6 MB）。
  - **内存 / 句柄 / GDI 零泄漏**：所有 `HANDLE`（`CreateToolhelp32Snapshot`、`OpenProcess`、互斥量、事件）与 GDI 资源（`HICON`、`HBRUSH`、`HFONT`、`HMENU`）必须通过 RAII `Drop` 守卫自动释放；Direct2D/DirectWrite `ID2D1SolidColorBrush` 等高频绘图对象按主题缓存复用（严禁在 `WM_PAINT` 循环内反复创建对象或泄漏 `HMENU`/`HICON`）；`applied_cache` 与 UI 快照表每轮扫描自动回收已退出 PID；通过连续多轮压测对比 **Private Bytes / Handle Count / GDI Objects / USER Objects** 必须保持平稳不持续上涨。
- **GitHub Actions（`.github/workflows/build.yml`）**：
  - 触发：`push` 到 `main` / `pull_request` 时跑 `cargo test` + `cargo build --release` 校验；推送 `v*` 标签时额外通过 `softprops/action-gh-release@v2` 发布单文件 `Off-CCD.exe`。
  - 使用 `dtolnay/rust-toolchain@stable` 与 `Swatinem/rust-cache@v2`。
- **`.gitignore`**：忽略 `/target`、`/.superpowers`、`/*.exe`、`/*.log`、`/test_*.ahk`、`/*.tmp`。

## 8. 范围之外（YAGNI）

以下内容明确不在 `v2.0.0` 范围内：

- 内核 ETW 实时进程事件监听（当前快照方案已达 ~0% CPU，避免全局会话残留与杀软风险）。
- 第三方重型 UI 框架（egui / Slint / WebView2 / Tauri）。
- 进程命令行参数正则匹配、CPU 占用百分比阈值触发规则、温度/功耗联动。
- 注册表自启方式（继续沿用免 UAC 的 `Off-CCD_AutoStart` 计划任务）。
