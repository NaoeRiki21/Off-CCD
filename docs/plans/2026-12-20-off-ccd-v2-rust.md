# Off-CCD v2（Rust + 原生 Win32）实现计划

> **面向 AI 代理的工作者：** 必需子技能：使用 `subagent-driven-development`（推荐）或 `executing-plans` 逐任务实现此计划。步骤使用复选框（`- [ ]`）语法来跟踪进度。

**目标：** 将 Off-CCD 从 AutoHotkey v2（N+1 WMI 轮询风暴，实测占 57.8%–103.1% 单核）重构为基于 Rust + 原生 Win32 + Direct2D/DirectWrite + Win11 DWM 的超轻量单文件应用（S2 中性极简风、I2 双 CCD 图标、零 WMI、CPU < 0.1%、内存 2–6 MB、内存/句柄/GDI 零泄漏），并 100% 兼容现有 `ProcessConfig.ini` 与 `Off-CCD_AutoStart` 计划任务。

**架构：** 单一静态链接 CRT 的 Windows GUI 可执行文件，使用最小 feature 集的 `windows = "0.101.0"` crate（COM 智能指针自动 `Drop`）。后台单线程通过 `CreateToolhelp32Snapshot` 单次快照 + `applied_cache`（PID + `creation_time` + `rule_revision`）实现零 WMI 差分写入；前台通过 Direct2D/DirectWrite 渲染方案 D + S2 界面，原生 `EDIT` 子控件保障 IME 体验，全部 `HANDLE`、`HICON`、`HMENU`、`HBRUSH`、`HFONT` 由 RAII 守卫管理，高频画刷按主题缓存复用以杜绝泄漏。

**技术栈：** Rust stable (`x86_64-pc-windows-msvc`, `+crt-static`)、`windows = "0.101.0"`、`winresource = "0.1.34"`、VS Community MSVC 链接器、GitHub Actions (`windows-latest`)。

**参考规格：** `docs/specs/2026-12-20-off-ccd-v2-rust-design.md`（提交 `3746333`）

---

## 文件结构与职责

| 路径 | 职责 |
| --- | --- |
| `.cargo/config.toml` | 配置 `target-feature=+crt-static` 实现零运行库依赖 |
| `.gitignore` | 忽略 `/target`、`/.superpowers`、`/*.exe`、`/*.log`、`/test_*.ahk`、`/*.tmp` |
| `.github/workflows/build.yml` | PR/push 跑 `cargo test` + release 构建；`v*` tag 发布 `Off-CCD.exe` |
| `Cargo.toml` / `Cargo.lock` | 极简依赖与 release 体积优化配置 |
| `app.manifest` | `requireAdministrator` + Per-Monitor v2 DPI + Common Controls v6 |
| `build.rs` | 使用 `winresource` 嵌入 `logo.ico` 与 `app.manifest` |
| `scripts/gen-icon.ps1` | 生成 I2 双 CCD 晶片 6 帧 PNG-in-ICO（`16/24/32/48/64/256`） |
| `logo.ico` | 新版 I2 6 帧高清图标 |
| `src/handles.rs` | RAII 守卫：`OwnedHandle`、`OwnedIcon`、`OwnedMenu`、`OwnedBrush`、`OwnedFont`、`OwnedMutex` |
| `src/topology.rs` | `GetLogicalProcessorInformationEx` 动态 L3/CCD/SMT/Group 拓扑与纯函数掩码运算 |
| `src/config.rs` | UTF-16 LE BOM `ProcessConfig.ini` 无损读写、旧键迁移、原子写入、系统进程黑名单 |
| `src/i18n.rs` | `zh` / `en` 全量文案表 |
| `src/autostart.rs` | `Off-CCD_AutoStart` 计划任务查询/创建/删除（`CREATE_NO_WINDOW`） |
| `src/monitor.rs` | `Toolhelp32Snapshot` 后台线程、PID 缓存、差异跳过、六档优先级、全部还原 |
| `src/tray.rs` | 托盘图标（`Drop` 移除 + `WM_TASKBARCREATED` 重建）与右键菜单 |
| `src/ui/theme.rs` | S2 深/浅/跟随系统色板与 DWM 圆角/Mica 设置 |
| `src/ui/render.rs` | Direct2D/DirectWrite 绘制与主题画刷缓存（`WM_PAINT` 零对象分配） |
| `src/ui/widgets.rs` | 透明原生 `EDIT`、命中测试、弹出菜单、重命名/确认对话框 |
| `src/ui/mod.rs` | 主窗口消息循环、视图切换（编辑 / 规则列表 / 核矩阵）、单实例唤醒 |
| `src/main.rs` | 入口、单实例互斥量、初始化顺序与优雅退出 |
| `README.md` | 更新 v2 Rust 说明、性能对比、升级兼容性与 I2 图标创意（中英双语） |

> **Git 说明：** 本仓库在当前 Windows SID 下触发 `dubious ownership`，所有 `git` 命令暂带 `-c safe.directory=F:/Project/Off-CCD`（不修改用户全局 git 配置）。严禁暂存未跟踪的 `Off-CCD.exe`、`test.log`、`test_*.ahk`、`.superpowers/`。

---

### 任务 1：归档 v1 与安装本机 Rust 工具链

**文件：**
- 无源码修改（Git tag + 用户态 `rustup`）

- [ ] **步骤 1：创建归档标签 `v1-ahk-final`**

运行：
```powershell
git -c safe.directory=F:/Project/Off-CCD -C 'F:\Project\Off-CCD' tag -a v1-ahk-final cf87caf -m 'Archive Off-CCD v1 AutoHotkey implementation'
git -c safe.directory=F:/Project/Off-CCD -C 'F:\Project\Off-CCD' tag -l
```
预期：输出包含 `v1-ahk-final`（指向 `cf87caf`）。

- [ ] **步骤 2：下载并静默安装 `rustup`（`stable-x86_64-pc-windows-msvc`）**

运行：
```powershell
$rustupInit = Join-Path $env:TEMP 'rustup-init.exe'
Invoke-WebRequest -Uri 'https://win.rustup.rs/x86_64' -OutFile $rustupInit -UseBasicParsing
& $rustupInit -y --default-toolchain stable-x86_64-pc-windows-msvc --profile minimal --no-modify-path:$false
Remove-Item $rustupInit -Force
& "$env:USERPROFILE\.cargo\bin\rustc.exe" --version
& "$env:USERPROFILE\.cargo\bin\cargo.exe" --version
```
预期：安装成功并输出 `rustc 1.85+` 与对应 `cargo` 版本（满足 `windows 0.101.0` 的 MSRV `1.85`）。若代理未自动生效，使用 `-x http://127.0.0.1:7897`（或继承 `HTTPS_PROXY`）。

- [ ] **步骤 3：确认 `cargo` 可调用现有 VS Community MSVC 链接器**

运行：
```powershell
$cargo = "$env:USERPROFILE\.cargo\bin\cargo.exe"
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
rustup target list --installed
```
预期：包含 `x86_64-pc-windows-msvc`。

---

### 任务 2：生成 I2 双 CCD 晶片 6 帧高清 `logo.ico`

**文件：**
- 创建：`scripts/gen-icon.ps1`
- 修改（覆盖）：`logo.ico`

- [ ] **步骤 1：编写 `scripts/gen-icon.ps1` 绘制矢量超采样图标并写入标准 6 帧 PNG-in-ICO**

使用 PowerShell + `System.Drawing` 绘制圆角石墨底座（`#23252b` + 极细浅描边 `rgba(255,255,255,0.18)`）、左侧灰暗晶片（`>=32px` 含斜线寓意 Off，`16/24px` 简化纹理防糊）、右侧翡翠绿晶片（`#34c759`，`>=48px` 含两枚微圆角核心格点），将 `16 / 24 / 32 / 48 / 64 / 256` 六张 RGBA PNG 字节按 ICO 规范写入 `logo.ico`。

```powershell
# 核心几何（viewBox 64x64 缩放至目标尺寸）：
# - 底座圆角矩形: (2,2,60,60), rx=14, fill=#23252b, stroke=#4A4E57 (16/24px 描边加粗至 2.2)
# - 左晶片 (CCD0/Off): (12,14,17,36), rx=4.5, fill=#5A5E66; >=32px 绘制斜线 (16,20)->(25,44), #23252b
# - 右晶片 (CCD1/Active): (35,14,17,36), rx=4.5, fill=#34C759; >=48px 绘制双核格点 (39,20,9,9) & (39,35,9,9), rgba(9,32,16,0.28)
```

- [ ] **步骤 2：运行脚本生成 `logo.ico` 并校验帧头与尺寸**

运行：
```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File 'F:\Project\Off-CCD\scripts\gen-icon.ps1' -OutPath 'F:\Project\Off-CCD\logo.ico'
# 读取 ICO 目录项验证 6 帧: 16, 24, 32, 48, 64, 256 均为 PNG 魔数 89 50 4E 47
```
预期：`ICO frames: 6`，帧尺寸依次为 `16x16`、`24x24`、`32x32`、`48x48`、`64x64`、`256x256`。同时导出临时 `256px` / `32px` PNG 用 `read_file` 目视检查后删除临时预览 PNG。

- [ ] **步骤 3：Commit**

```powershell
git -c safe.directory=F:/Project/Off-CCD -C 'F:\Project\Off-CCD' add -- scripts/gen-icon.ps1 logo.ico
git -c safe.directory=F:/Project/Off-CCD -C 'F:\Project\Off-CCD' commit -m 'feat: Replace logo.ico with 6-frame I2 dual-CCD icon'
```

---

### 任务 3：初始化 Rust 工程骨架、Manifest 与 CI

**文件：**
- 创建：`.cargo/config.toml`
- 创建：`.gitignore`
- 创建：`Cargo.toml`
- 创建：`app.manifest`
- 创建：`build.rs`
- 创建：`src/main.rs`（最小可编译占位，任务 10 补全）
- 修改：`.github/workflows/build.yml`
- 删除：`Off-CCD.ahk`

- [ ] **步骤 1：写入 `.gitignore` 与 `.cargo/config.toml`**

`.gitignore`:
```gitignore
/target
/.superpowers
/*.exe
/*.log
/*.tmp
/test_*.ahk
```

`.cargo/config.toml`:
```toml
[target.x86_64-pc-windows-msvc]
rustflags = ["-C", "target-feature=+crt-static"]
```

- [ ] **步骤 2：写入 `Cargo.toml`（仅启用必需 `windows` features）**

```toml
[package]
name = "off-ccd"
version = "2.0.0"
edition = "2021"
description = "Lightweight Windows CPU affinity and priority manager for multi-CCD CPUs"
license = "MIT"

[[bin]]
name = "Off-CCD"
path = "src/main.rs"

[dependencies.windows]
version = "0.101.0"
features = [
    "Win32_Foundation",
    "Win32_Graphics_Direct2D",
    "Win32_Graphics_Direct2D_Common",
    "Win32_Graphics_DirectWrite",
    "Win32_Graphics_Dwm",
    "Win32_Graphics_Dxgi_Common",
    "Win32_Graphics_Gdi",
    "Win32_Security",
    "Win32_System_Com",
    "Win32_System_Diagnostics_ToolHelp",
    "Win32_System_LibraryLoader",
    "Win32_System_Registry",
    "Win32_System_SystemInformation",
    "Win32_System_Threading",
    "Win32_UI_Controls",
    "Win32_UI_HiDpi",
    "Win32_UI_Input_KeyboardAndMouse",
    "Win32_UI_Shell",
    "Win32_UI_WindowsAndMessaging",
]

[build-dependencies]
winresource = "0.1.34"

[profile.release]
opt-level = "z"
lto = true
codegen-units = 1
panic = "abort"
strip = true
```

- [ ] **步骤 3：写入 `app.manifest` 与 `build.rs`**

`app.manifest` 声明：`requestedExecutionLevel level="requireAdministrator" uiAccess="false"`、`dpiAwareness="PerMonitorV2, PerMonitor"`、`Microsoft.Windows.Common-Controls` `6.0.0.0` 及 Win10/Win11 `compatibility` GUID。

`build.rs`:
```rust
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("logo.ico");
        res.set_manifest_file("app.manifest");
        res.set("ProductName", "Off-CCD");
        res.set("FileDescription", "Off-CCD CPU Affinity Manager");
        res.set("FileVersion", "2.0.0.0");
        res.set("ProductVersion", "2.0.0.0");
        res.compile().expect("failed to compile Windows resources");
    }
    println!("cargo:rerun-if-changed=logo.ico");
    println!("cargo:rerun-if-changed=app.manifest");
}
```

- [ ] **步骤 4：写入最小 `src/main.rs` 并更新 `.github/workflows/build.yml`**

`src/main.rs`:
```rust
#![cfg_attr(not(test), windows_subsystem = "windows")]

fn main() {}
```

`.github/workflows/build.yml`：
- `on`: `push` (`branches: [main]`, `tags: ["v*"]`)、`pull_request`、`workflow_dispatch`
- 步骤：`actions/checkout@v4` → `dtolnay/rust-toolchain@stable` (`targets: x86_64-pc-windows-msvc`) → `Swatinem/rust-cache@v2` → `cargo test --locked` → `cargo build --release --locked --target x86_64-pc-windows-msvc` → `softprops/action-gh-release@v2`（仅 `refs/tags/v*` 时发布 `target/x86_64-pc-windows-msvc/release/Off-CCD.exe`）。

- [ ] **步骤 5：删除 `Off-CCD.ahk` 并运行首次编译验证**

运行：
```powershell
git -c safe.directory=F:/Project/Off-CCD -C 'F:\Project\Off-CCD' rm -- Off-CCD.ahk
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
cargo build --manifest-path 'F:\Project\Off-CCD\Cargo.toml' --release
```
预期：成功生成 `target\release\Off-CCD.exe`（若 `windows 0.101.0` 有 feature 调整则即时修正并锁入 `Cargo.lock`）。

- [ ] **步骤 6：Commit**

```powershell
git -c safe.directory=F:/Project/Off-CCD -C 'F:\Project\Off-CCD' add -- .cargo/config.toml .gitignore Cargo.toml Cargo.lock app.manifest build.rs src/main.rs .github/workflows/build.yml
git -c safe.directory=F:/Project/Off-CCD -C 'F:\Project\Off-CCD' commit -m 'chore: Scaffold Rust v2 project and GitHub Actions workflow'
```

---

### 任务 4：TDD 实现 `src/topology.rs`

**文件：**
- 创建：`src/topology.rs`
- 修改：`src/main.rs`（声明 `mod topology;`）

- [ ] **步骤 1：编写 `topology.rs` 数据结构与失败单元测试**

核心类型：
- `GroupMask { pub group: u16, pub mask: u64 }`
- `Priority { Inherit, Idle, BelowNormal, Normal, AboveNormal, High }`（含 `as_ini_str`、`from_ini_str`、`from_legacy_flags(high, low)`、`to_legacy_flags`、`to_win32_class`）
- `RuleFlags { pub core0: bool, pub ccd0: bool, pub ccd1: bool, pub smt: bool, pub only_core0: bool, pub priority: Priority, pub custom_mask: Option<GroupMask> }`
- `CpuSlot { pub group: u16, pub index: u8, pub core_id: u32, pub ccd_id: usize, pub is_smt_sibling: bool, pub global_id: usize }`
- `CcdGroup { pub id: usize, pub group: u16, pub slots: Vec<usize>, pub mask: u64 }`
- `Topology { pub slots: Vec<CpuSlot>, pub ccds: Vec<CcdGroup>, pub group_full_masks: Vec<(u16, u64)>, pub physical_cores: usize }`

测试用例：
1. `dual_ccd_32t_contiguous_ccd_masks`：模拟 8940HX（CCD0: 0..16, CCD1: 16..32, 每对相邻为 SMT）→ `ccd0=true` 得 `0x0000FFFF`（关 Core0 得 `0x0000FFFE`），`ccd1=true` 得 `0xFFFF0000`，`ccd0+smt` 得 `0x00005555`。
2. `dual_ccd_interleaved_smt_does_not_assume_even_bits`：故意构造非偶数位为副线程的布局，验证 `disable_smt` 按 `is_smt_sibling` 精确屏蔽。
3. `only_core0_overrides_all_flags`：返回 `GroupMask { group: 0, mask: 1 }`。
4. `single_ccd_fallback_works`：单 L3 组时 `ccd1=true` 安全回退全核心，不产生 0 掩码。
5. `custom_mask_intersects_valid_bits_and_rejects_zero`：`0x0` 返回 `Err`，超范围位自动按系统有效掩码裁剪。
6. `hex_format_and_parse_multi_group`：组 0 ≤32 线程输出 8 位（`0xFFFF0000`），64 线程输出 16 位，组 1 输出 `1:0x000000000000FFFF` 并可无损往返解析。
7. `summarize_rule_zh_and_en`：验证 `CCD1 · 高`、`CCD0 · 无SMT`、`自定义(16T)`、`仅C0`。

- [ ] **步骤 2：运行测试确认编译/断言失败**

运行：`cargo test topology`
预期：FAIL（函数未实现）。

- [ ] **步骤 3：实现 `Topology::from_slots`、`Topology::from_system`（`GetLogicalProcessorInformationEx`）、`calculate_mask`、`parse_group_mask`、`format_group_mask`、`summarize_rule`**

注意 `GetLogicalProcessorInformationEx` 缓冲区管理：使用 `Vec<u8>` 自动 `Drop`，按返回大小 `ERROR_INSUFFICIENT_BUFFER` 二次分配，**零裸 `malloc`/泄漏**。若 `RelationCache` 未提供多个 L3 组，回退为单 CCD（按 `group` 分组）。

- [ ] **步骤 4：运行测试确认通过**

运行：`cargo test topology`
预期：PASS（7/7 通过）。

- [ ] **步骤 5：Commit**

```powershell
git -c safe.directory=F:/Project/Off-CCD -C 'F:\Project\Off-CCD' add -- src/topology.rs src/main.rs
git -c safe.directory=F:/Project/Off-CCD -C 'F:\Project\Off-CCD' commit -m 'feat: Add dynamic CPU topology detection and mask calculation'
```

---

### 任务 5：TDD 实现 `src/config.rs`

**文件：**
- 创建：`src/config.rs`
- 修改：`src/main.rs`（声明 `mod config;`）

- [ ] **步骤 1：编写 `config.rs` 类型定义与失败单元测试**

关键类型：
- `ThemeMode { System, Dark, Light }`
- `Lang { Zh, En }`
- `GlobalSettings { pub silent: bool, pub hide_tray: bool, pub language: Lang, pub interval_sec: u32, pub skip_unchanged: bool, pub theme: ThemeMode, pub paused: bool }`
- `PresetSlot { pub name: String, pub flags: RuleFlags }`
- `ProcessRule { pub name: String, pub flags: RuleFlags }`
- `Config { pub global: GlobalSettings, pub presets: [PresetSlot; 3], pub rules: Vec<ProcessRule>, preserved_sections: Vec<RawSection>, ... }`
- `pub const BLOCKLIST: &[&str] = &["explorer.exe", "dwm.exe", "csrss.exe", "smss.exe", "winlogon.exe", "services.exe", "lsass.exe"];`

测试用例：
1. `roundtrip_utf16_le_bom_with_chinese_process_name`：解析含 `FF FE` BOM 的 `[直播伴侣.exe]` 配置并写回，断言输出以 `0xFF 0xFE` 开头且中文名无乱码。
2. `legacy_utf8_input_is_readable_and_normalized_on_save`：读取无 BOM UTF-8 历史文件后保存为 UTF-16 LE BOM。
3. `legacy_priority_migration`：`High=1, Low=0 → High`；`High=0, Low=1 → BelowNormal`；`High=0, Low=0 → Inherit`；显式 `Priority=normal` 优先于旧键。
4. `global_and_presets_excluded_from_rules`：断言 `rules` 绝不包含 `Global` 或 `Presets`。
5. `blocklist_sanitized_on_load_and_rejected_on_save`：大小写不敏感匹配 `EXPLORER.EXE` 等 7 个关键进程。
6. `unknown_sections_and_comments_preserved`：未识别节与 `;` 注释行在保存后保持完整。
7. `invalid_interval_clamped_to_allowed_set`：仅允许 `1 / 2 / 3 / 5 / 10`，其余回退 `3`。
8. `atomic_save_replaces_without_leaving_tmp`：保存后目录无 `.tmp` 残留，且目标文件完整。

- [ ] **步骤 2：运行 `cargo test config` 验证失败**

预期：FAIL。

- [ ] **步骤 3：实现 `config.rs`（`parse_ini`、`serialize_ini`、`load_from_path`、`save_atomic`、`is_blocked_process`、`upsert_rule`、`delete_rule`、`config_path_beside_exe`）**

`save_atomic` 使用 `std::fs::OpenOptions` 写 `<path>.tmp` → `file.sync_all()` → `drop(file)` → `std::fs::rename(&tmp, path)`；若写入失败则主动 `remove_file(&tmp)`，**绝不破坏原文件**。

- [ ] **步骤 4：运行 `cargo test config` 验证通过**

预期：PASS（8/8 通过）。

- [ ] **步骤 5：Commit**

```powershell
git -c safe.directory=F:/Project/Off-CCD -C 'F:\Project\Off-CCD' add -- src/config.rs src/main.rs
git -c safe.directory=F:/Project/Off-CCD -C 'F:\Project\Off-CCD' commit -m 'feat: Add UTF-16 LE compatible INI config with atomic save'
```

---

### 任务 6：实现 `src/i18n.rs` 与 `src/autostart.rs`

**文件：**
- 创建：`src/i18n.rs`
- 创建：`src/autostart.rs`
- 修改：`src/main.rs`

- [ ] **步骤 1：编写 `autostart.rs` 纯命令行构建单测**

验证：
- 含空格路径 `C:\Program Files\Off-CCD\Off-CCD.exe` 生成 `/TR "\"C:\Program Files\Off-CCD\Off-CCD.exe\" /AutoStart"`。
- 任务名固定为 `Off-CCD_AutoStart`。

- [ ] **步骤 2：实现 `src/i18n.rs` 与 `src/autostart.rs`**

`autostart.rs` 使用 `std::process::Command::new("schtasks")` 配合 `.creation_flags(CREATE_NO_WINDOW)`（`0x0800_0000`），避免弹出黑框；提供 `is_enabled() -> bool`、`set_enabled(bool, &Path) -> Result<(), String>`。

- [ ] **步骤 3：运行 `cargo test autostart`**

预期：PASS。

- [ ] **步骤 4：Commit**

```powershell
git -c safe.directory=F:/Project/Off-CCD -C 'F:\Project\Off-CCD' add -- src/i18n.rs src/autostart.rs src/main.rs
git -c safe.directory=F:/Project/Off-CCD -C 'F:\Project\Off-CCD' commit -m 'feat: Add bilingual i18n strings and Task Scheduler autostart'
```

---

### 任务 7：TDD 实现 `src/handles.rs` 与 `src/monitor.rs`

**文件：**
- 创建：`src/handles.rs`
- 创建：`src/monitor.rs`
- 修改：`src/main.rs`

- [ ] **步骤 1：实现 `src/handles.rs`（RAII 零泄漏守卫）**

封装以下类型并实现 `Drop`（禁止 `Copy`/`Clone`）：
- `OwnedHandle(HANDLE)` → `!is_invalid() && !0` 时调 `CloseHandle`
- `OwnedIcon(HICON)` → 非空时调 `DestroyIcon`
- `OwnedMenu(HMENU)` → 非空时调 `DestroyMenu`
- `OwnedBrush(HBRUSH)` → 非空时调 `DeleteObject`
- `OwnedFont(HFONT)` → 非空时调 `DeleteObject`

- [ ] **步骤 2：编写 `monitor.rs` 状态缓存与 PID 复用失败测试**

测试用例：
1. `skip_unchanged_skips_when_pid_time_and_revision_match`
2. `pid_reuse_with_new_creation_time_triggers_reapply`
3. `rule_revision_bump_triggers_reapply`
4. `force_mode_skip_unchanged_false_always_reapplies`
5. `dead_pids_are_pruned_every_cycle`（防止 `applied_cache` 随系统运行无限膨胀）

- [ ] **步骤 3：实现 `src/monitor.rs`**

核心逻辑：
- `ProcessSnapshotEntry { pid: u32, name_lower: String, name_orig: String }`
- `enumerate_processes()`：单次 `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)`（用 `OwnedHandle` 守卫），零 WMI。
- `apply_to_pid(pid, mask, priority, force_apply)`：
  - 打开最小权限 `PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_INFORMATION`（`OwnedHandle` 守卫；不再申请 `0x0040`）。
  - 读 `GetProcessTimes` 取 `creation_time`。
  - 根据 `MonitorCache` 判定跳过或写入。
  - 若 `mask.group == 0` 且系统仅单组，调用 `SetProcessAffinityMask(h, mask.mask as usize)`；否则调用 `SetProcessGroupAffinity`。
  - 若 `priority != Priority::Inherit`，调用 `SetPriorityClass`。
- `reset_all_processes(&Topology) -> usize`：遍历当前快照（跳过 PID 0、PID 4、自身 PID），恢复所属组完整掩码与 `NORMAL_PRIORITY_CLASS`，静默忽略受保护进程。
- `MonitorController`：持有 `Arc<(Mutex<SharedState>, Condvar)>` + `Option<JoinHandle<()>>`；`Drop` 中置位 `stop = true` → `notify_all()` → `join()`，确保退出干净无后台孤儿线程。
- 每次扫描结果只保留汇总快照（`HashMap<String, usize>` 活跃 PID 计数、有序运行中进程名列表、上次耗时 `last_scan_us`），并经 `PostMessageW` 通知主窗口按需刷新。

- [ ] **步骤 4：运行 `cargo test monitor`**

预期：PASS（5/5 通过）。

- [ ] **步骤 5：Commit**

```powershell
git -c safe.directory=F:/Project/Off-CCD -C 'F:\Project\Off-CCD' add -- src/handles.rs src/monitor.rs src/main.rs
git -c safe.directory=F:/Project/Off-CCD -C 'F:\Project\Off-CCD' commit -m 'feat: Add RAII handle guards and zero-WMI Toolhelp32 monitor'
```

---

### 任务 8：实现 `src/tray.rs`

**文件：**
- 创建：`src/tray.rs`
- 修改：`src/main.rs`

- [ ] **步骤 1：实现 `TrayIcon`（RAII `Drop` 移除图标并释放 `HICON`）**

- 从内嵌资源 ID `1` 用 `LoadImageW(hinstance, ..., IMAGE_ICON, ...)` 加载小尺寸图标，包裹在 `OwnedIcon` 中（避免 `ExtractIcon` 泄漏）。
- 支持 `set_visible(bool)`、`update_tooltip(&str)`、`recreate()`（响应 `RegisterWindowMessageW("TaskbarCreated")`）。
- `show_context_menu(hwnd, paused, lang)`：创建临时 `OwnedMenu` → `TrackPopupMenuEx(..., TPM_RETURNCMD | TPM_RIGHTBUTTON, ...)` → 返回命令 ID 后**自动 `Drop` 销毁 `HMENU`**。
- `Drop` 调用 `Shell_NotifyIconW(NIM_DELETE, &nid)`，杜绝残留幽灵托盘图标。

- [ ] **步骤 2：编译校验 `cargo check`**

预期：零错误、零未处理警告。

- [ ] **步骤 3：Commit**

```powershell
git -c safe.directory=F:/Project/Off-CCD -C 'F:\Project\Off-CCD' add -- src/tray.rs src/main.rs
git -c safe.directory=F:/Project/Off-CCD -C 'F:\Project\Off-CCD' commit -m 'feat: Add RAII system tray icon and context menu'
```

---

### 任务 9：实现 `src/ui/`（方案 D + S2 Win11 Mica 中性极简风）

**文件：**
- 创建：`src/ui/theme.rs`
- 创建：`src/ui/render.rs`
- 创建：`src/ui/widgets.rs`
- 创建：`src/ui/mod.rs`
- 修改：`src/main.rs`

- [ ] **步骤 1：实现 `src/ui/theme.rs`**

- `Palette`（Dark / Light 完整对齐已确认的 S2 原型 `s2-interactive.html` 色值：石墨灰底、无亮蓝、主次黑白对比按钮、翡翠绿 `#34c759` 开关与运行灯）。
- `detect_system_dark()`：读取 `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\AppsUseLightTheme`（默认深色）。
- `apply_dwm(hwnd, is_dark)`：设置 `DWMWA_USE_IMMERSIVE_DARK_MODE (20)`、`DWMWA_WINDOW_CORNER_PREFERENCE (33) = DWMWCP_ROUND (2)`、`DWMWA_SYSTEMBACKDROP_TYPE (38) = DWMSBT_MAINWINDOW (2)`（Win10 失败时静默忽略并回退纯色画刷）。

- [ ] **步骤 2：实现 `src/ui/render.rs`（画刷与字体按主题/DPI 缓存，杜绝 `WM_PAINT` 泄漏）**

- `Renderer` 结构体持有：
  - `ID2D1Factory`、`IDWriteFactory`
  - `Option<ID2D1HwndRenderTarget>`（仅窗口创建/尺寸变化/`D2DERR_RECREATE_TARGET` 时重建）
  - `CachedBrushes`（背景、表面、悬停、分割线、主文字、次文字、CTA、开关绿、危险红、核心格点等）——**仅在主题变化或 RenderTarget 重建时创建一次，严禁在 `render()` 内循环 `CreateSolidColorBrush`**
  - `CachedTextFormats`（标题、正文、小号标签、等宽掩码、核心数字）——**仅在 DPI 变化时创建一次**
- 绘制三个视图（布局与间距忠实复刻 `s2-interactive.html`）：
  1. `策略编辑`（390×520 逻辑像素）：标题 + 运行状态点 + 齿轮/关闭按钮、下划线分段标签、目标框边框、3 个胶囊预设、5 个平滑开关（含禁用态透明度）、分隔线、优先级行、十六进制掩码行、「展开 N 核可视化矩阵」链接、主按钮「保存并应用」、底部状态栏。
  2. `已保存规则`：搜索框边框、可滚动裁剪列表（进程名 + 策略胶囊 + 绿/灰运行灯与 PID 数）、底部分隔线、`新建` / `删除` / `全部还原` 三按钮。
  3. `核可视化矩阵`：按 `topology.ccds` 动态渲染 CCD 卡片（每行 8 格，带描边标示 Core 0，悬停高亮 + 工具提示，`全选` / `清空`）、可编辑十六进制掩码、底部「应用此掩码」。
- 顶部浮层 Toast（定时 1.8 秒自动淡出）。

- [ ] **步骤 3：实现 `src/ui/widgets.rs`**

- 透明/同色底原生 Win32 `EDIT` 子控件（目标进程框、规则搜索框、掩码框），响应 `WM_CTLCOLOREDIT` 返回缓存的 `OwnedBrush`（**仅在主题变更时重建一次，严禁每次 `WM_CTLCOLOREDIT` `CreateSolidBrush`！**），确保中文 IME 完全正常。
- 命中测试 `HitZone` 列表由每次布局计算生成（零堆泄漏，复用 `Vec`）。
- 弹出菜单封装（齿轮设置、预设右键、优先级选择、进程筛选下拉），全部使用 `OwnedMenu` 即用即毁。
- 重命名预设对话框 / 关键进程保护提示框 / 全部还原确认框（使用原生 Win32 对话框或极简自绘模态框，无句柄泄漏）。

- [ ] **步骤 4：实现 `src/ui/mod.rs`（窗口过程、消息桥接、单实例唤醒）**

- 窗口类名：`OffCCD_MainWindow_v2`。
- `WM_CLOSE` → 隐藏窗口到托盘（`SW_HIDE`）而非退出。
- `WM_DPICHANGED` → 重设窗口矩形与 `Renderer` DPI 缩放。
- `WM_SETTINGCHANGE` → 检测 `ImmersiveColorSet` 时热更新 S2 深/浅色主题。
- `WM_APP_MONITOR_UPDATE` → 更新活跃 PID 计数与上次扫描耗时，仅窗口可见时 `InvalidateRect`。
- `WM_OFFCCD_SHOW`（`RegisterWindowMessageW`）→ 恢复并置前窗口。
- `WM_DESTROY` → `PostQuitMessage(0)`，Rust 栈退出时按顺序 `Drop` `MonitorController`、`TrayIcon`、`Renderer`、`OwnedBrush`/`OwnedFont`。

- [ ] **步骤 5：编译校验 `cargo build --release`**

预期：成功生成单文件 `target\release\Off-CCD.exe`，零错误。

- [ ] **步骤 6：Commit**

```powershell
git -c safe.directory=F:/Project/Off-CCD -C 'F:\Project\Off-CCD' add -- src/ui/ src/main.rs
git -c safe.directory=F:/Project/Off-CCD -C 'F:\Project\Off-CCD' commit -m 'feat: Implement S2 compact Win11 Mica UI with Direct2D and DirectWrite'
```

---

### 任务 10：集成 `src/main.rs`、更新 `README.md` 与构建体检

**文件：**
- 修改：`src/main.rs`
- 修改：`README.md`

- [ ] **步骤 1：完成 `src/main.rs` 入口接线**

启动顺序：
1. `SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)`（失败回退无操作）。
2. 创建 `Local\Off-CCD_SingleInstance` 命名互斥量；若 `ERROR_ALREADY_EXISTS`，向 `FindWindowW("OffCCD_MainWindow_v2", ...)` 发送 `WM_OFFCCD_SHOW` 并直接退出。
3. 初始化 `CoInitializeEx(COINIT_APARTMENTTHREADED)`（由 RAII `ComGuard` 在退出时调用 `CoUninitialize`）。
4. 探测 `Topology::from_system()`，加载 `<exe_dir>\ProcessConfig.ini`（自动剔除黑名单）。
5. 解析 `/AutoStart` 参数；创建 `MonitorController`、`TrayIcon` 与主窗口（若 `silent && is_auto_start` 则启动后保持隐藏，否则显示）。
6. 运行 `GetMessageW` / `TranslateMessage` / `DispatchMessageW` 消息循环，退出后自动逆序 `Drop`。

- [ ] **步骤 2：更新 `README.md`（中英双语）**

必须包含：
- v2 架构亮点（Rust + 原生 Win32 + Direct2D/DirectWrite + **零 WMI 轮询** + RAII 零泄漏 + 方案 D & S2 界面）。
- 与 v1 AHK 的实测性能对比表（来自历史排查基线与任务 11 实测结果，可在任务 11 回填最终数字）。
- **图标创意 / Icon Concept** 小节（阐释 **I2 · S2 极简双 CCD 晶片**：石墨圆角底座、左灰暗斜线 = 关闭跨 CCD 干扰的 **Off**、右翡翠绿 = 活跃绑核目标 CCD，含 6 帧高清 ICO）。
- 下载运行、配置兼容（无缝读取 v1 `ProcessConfig.ini` UTF-16 LE 与 `Off-CCD_AutoStart`）、卸载还原（内置「全部还原」+ 保留 `Reset-Affinity.ps1`）及本地构建/测试指令（`cargo test` / `cargo build --release`）。

- [ ] **步骤 3：跑全量测试 + Release 构建 + 体积与静态 CRT 检查**

运行：
```powershell
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
cargo test --manifest-path 'F:\Project\Off-CCD\Cargo.toml' --locked
cargo build --manifest-path 'F:\Project\Off-CCD\Cargo.toml' --release --locked
$exe = 'F:\Project\Off-CCD\target\release\Off-CCD.exe'
Write-Output "EXE size: $([math]::Round((Get-Item $exe).Length / 1KB, 1)) KB"
$dumpbin = Get-ChildItem 'C:\Program Files\Microsoft Visual Studio\18\Community\VC\Tools\MSVC' -Recurse -Filter 'dumpbin.exe' -ErrorAction SilentlyContinue | Where-Object { $_.FullName -like '*\Hostx64\x64\dumpbin.exe' } | Select-Object -First 1 -ExpandProperty FullName
if ($dumpbin) { & $dumpbin /dependents $exe } else { Write-Output 'dumpbin.exe not found' }
```
预期：全部单元测试 PASS；`Off-CCD.exe` 体积 `< 1.5 MB`；导入表仅含 Windows 系统 DLL（无 `VCRUNTIME*.dll` / `MSVCP*.dll`）。

- [ ] **步骤 4：Commit**

```powershell
git -c safe.directory=F:/Project/Off-CCD -C 'F:\Project\Off-CCD' add -- src/main.rs README.md
git -c safe.directory=F:/Project/Off-CCD -C 'F:\Project\Off-CCD' commit -m 'feat: Wire Off-CCD v2 entry point and update README with icon concept'
```

---

### 任务 11：真实性能与零泄漏压测验收

**文件：**
- 更新：`README.md`（回填实测 CPU / 内存 / EXE 体积数据，如有变动再 commit）

- [ ] **步骤 1：使用临时目录复制 `ProcessConfig.ini` 启动新版 `Off-CCD.exe` 并验证 WMI 查询为 0**

运行 3 秒 `Microsoft-Windows-WMI-Activity/Trace`（抓完 `finally` 立即关闭 `wevtutil sl ... /e:false`），筛选新 PID 确认 WMI 查询数 **`== 0`**。

- [ ] **步骤 2：实测 CPU、内存与句柄/GDI 零泄漏压测**

> **注意（Windows Session 0 隔离）：** 若当前代理运行在 Session 0，后台测试实例应以 `/AutoStart` + `Silent=1`（或无交互方式）在临时目录验证 CPU / WMI / Private Bytes / Handle Count；可视化界面、IME 中文输入、Mica/圆角、托盘与高频切换视图压测请交由用户在桌面（Session 1）启动并目视交互，同时同步采样进程指标。

在临时目录下将 `IntervalSec` 设为 `1`，运行 60 秒以上，每 5 秒采样一次：
- `CPU` delta（期望平均 **`< 0.1%`**）
- `WorkingSet64`（期望 **`< 10 MB`**，目标 `2–6 MB`）
- `PrivateMemorySize64`（后半段稳定收敛，无持续单调上涨）
- `HandleCount`、`GetGuiResources(hProc, GR_GDIOBJECTS)`、`GetGuiResources(hProc, GR_USEROBJECTS)`（平稳无阶梯增长）

- [ ] **步骤 3：校验中文进程名（`直播伴侣.exe`）与旧配置兼容性**

确认加载现有 `D:\Program\OCCD\ProcessConfig.ini` 副本后：
- 规则总数仍为 `25` 条，不包含 `Global` / `Presets`。
- `直播伴侣.exe` 无乱码，保存后再读仍为 UTF-16 LE BOM (`FF FE`)。
- 验证单实例唤醒与关闭隐藏到托盘行为正常。

- [ ] **步骤 4：清理临时测试进程/文件，汇报实测数据并询问是否部署替换 `D:\Program\OCCD\Off-CCD.exe`**

不擅自覆盖用户当前正在 `D:\Program\OCCD\` 运行的旧版 `Off-CCD.exe`，等用户确认后再替换部署或打 `v2.0.0` tag 推送 GitHub Actions。
