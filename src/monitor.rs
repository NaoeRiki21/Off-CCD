use std::collections::{BTreeMap, HashMap, HashSet};
use std::mem::size_of;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_BAD_LENGTH, FILETIME, HANDLE, HWND, LPARAM, WIN32_ERROR, WPARAM,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, Thread32First, Thread32Next,
    CREATE_TOOLHELP_SNAPSHOT_FLAGS, PROCESSENTRY32W, TH32CS_SNAPPROCESS, TH32CS_SNAPTHREAD,
    THREADENTRY32,
};
use windows::Win32::System::SystemInformation::GROUP_AFFINITY;
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, OpenThread, SetPriorityClass, SetProcessAffinityMask,
    SetThreadGroupAffinity, NORMAL_PRIORITY_CLASS, PROCESS_CREATION_FLAGS,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION, THREAD_SET_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::config::{is_blocked_process, Config};
use crate::handles::OwnedHandle;
use crate::topology::{GroupMask, Priority, Topology};

pub const WM_APP_MONITOR_UPDATE: u32 = 0x8000 + 101;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppliedState {
    pub creation_time: u64,
    pub rule_revision: u64,
    pub applied_mask: GroupMask,
    pub applied_priority: Priority,
}

#[derive(Debug, Default)]
pub struct MonitorCache {
    entries: HashMap<u32, AppliedState>,
}

impl MonitorCache {
    pub fn should_apply(
        &self,
        pid: u32,
        creation_time: u64,
        rule_revision: u64,
        force_apply: bool,
    ) -> bool {
        if force_apply {
            return true;
        }
        match self.entries.get(&pid) {
            None => true,
            Some(prev) => prev.creation_time != creation_time || prev.rule_revision != rule_revision,
        }
    }

    pub fn record_applied(&mut self, pid: u32, state: AppliedState) {
        self.entries.insert(pid, state);
    }

    pub fn prune_dead(&mut self, alive_pids: &HashSet<u32>) -> usize {
        let before = self.entries.len();
        self.entries.retain(|pid, _| alive_pids.contains(pid));
        before - self.entries.len()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct ProcessEntry {
    pub pid: u32,
    pub name: String,
    pub name_lower: String,
}

#[derive(Debug, Clone, Default)]
pub struct MonitorSnapshot {
    pub active_pid_counts: HashMap<String, usize>,
    pub running_names: Vec<String>,
    pub last_scan_us: u64,
    pub total_active_pids: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CompiledRule {
    mask: GroupMask,
    priority: Priority,
}

struct SharedState {
    rules: Arc<HashMap<String, CompiledRule>>,
    rule_revision: u64,
    interval_sec: u32,
    skip_unchanged: bool,
    paused: bool,
    stop: bool,
    force_next_scan: bool,
    topology: Arc<Topology>,
    snapshot: MonitorSnapshot,
    wake_seq: u64,
}

fn compile_rules(cfg: &Config, topo: &Topology) -> HashMap<String, CompiledRule> {
    let mut compiled = HashMap::with_capacity(cfg.rules.len());
    for rule in &cfg.rules {
        if is_blocked_process(&rule.name) {
            continue;
        }
        let name_lower = rule.name.trim().to_lowercase();
        if name_lower.is_empty() {
            continue;
        }
        compiled.insert(
            name_lower,
            CompiledRule {
                mask: topo.calculate_mask(&rule.flags),
                priority: rule.flags.priority,
            },
        );
    }
    compiled
}

fn decode_exe_name(raw: &[u16]) -> String {
    let len = raw.iter().position(|&ch| ch == 0).unwrap_or(raw.len());
    String::from_utf16_lossy(&raw[..len])
}

fn collect_running_names(entries: &[ProcessEntry]) -> Vec<String> {
    let mut unique: BTreeMap<String, String> = BTreeMap::new();
    for entry in entries {
        unique
            .entry(entry.name_lower.clone())
            .or_insert_with(|| entry.name.clone());
    }
    unique.into_values().collect()
}

fn create_toolhelp_snapshot(flags: CREATE_TOOLHELP_SNAPSHOT_FLAGS) -> Option<OwnedHandle> {
    for _ in 0..=3 {
        match unsafe { CreateToolhelp32Snapshot(flags, 0) } {
            Ok(raw) => return OwnedHandle::new(raw),
            Err(err) if WIN32_ERROR::from_error(&err) == Some(ERROR_BAD_LENGTH) => continue,
            Err(_) => return None,
        }
    }
    None
}

fn try_enumerate_processes() -> Option<Vec<ProcessEntry>> {
    let snap = create_toolhelp_snapshot(TH32CS_SNAPPROCESS)?;

    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    if unsafe { Process32FirstW(snap.raw(), &mut entry) }.is_err() {
        return None;
    }

    let mut out = Vec::new();
    loop {
        let pid = entry.th32ProcessID;
        if pid != 0 && pid != 4 {
            let name = decode_exe_name(&entry.szExeFile);
            if !name.is_empty() {
                let name_lower = name.to_lowercase();
                out.push(ProcessEntry {
                    pid,
                    name,
                    name_lower,
                });
            }
        }

        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        if unsafe { Process32NextW(snap.raw(), &mut entry) }.is_err() {
            break;
        }
    }

    Some(out)
}

pub fn enumerate_processes() -> Vec<ProcessEntry> {
    try_enumerate_processes().unwrap_or_default()
}

pub fn list_running_names() -> Vec<String> {
    collect_running_names(&enumerate_processes())
}

fn get_creation_time(handle: HANDLE) -> Option<u64> {
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) }.ok()?;
    Some(((creation.dwHighDateTime as u64) << 32) | (creation.dwLowDateTime as u64))
}

fn snapshot_threads_by_pid() -> HashMap<u32, Vec<u32>> {
    let Some(snap) = create_toolhelp_snapshot(TH32CS_SNAPTHREAD) else {
        return HashMap::new();
    };

    let mut entry = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    if unsafe { Thread32First(snap.raw(), &mut entry) }.is_err() {
        return HashMap::new();
    }

    let mut by_pid: HashMap<u32, Vec<u32>> = HashMap::new();
    loop {
        by_pid
            .entry(entry.th32OwnerProcessID)
            .or_default()
            .push(entry.th32ThreadID);

        entry.dwSize = size_of::<THREADENTRY32>() as u32;
        if unsafe { Thread32Next(snap.raw(), &mut entry) }.is_err() {
            break;
        }
    }

    by_pid
}

fn apply_thread_group_affinity(
    pid: u32,
    group: u16,
    mask: u64,
    thread_cache: &mut Option<HashMap<u32, Vec<u32>>>,
) -> bool {
    let by_pid = thread_cache.get_or_insert_with(snapshot_threads_by_pid);
    let Some(tids) = by_pid.get(&pid) else {
        return false;
    };

    let ga = GROUP_AFFINITY {
        Mask: mask as usize,
        Group: group,
        Reserved: [0; 3],
    };

    let mut any_ok = false;
    for &tid in tids {
        if let Ok(raw_thread) = unsafe { OpenThread(THREAD_SET_LIMITED_INFORMATION, false, tid) } {
            if let Some(thread) = OwnedHandle::new(raw_thread) {
                if unsafe { SetThreadGroupAffinity(thread.raw(), &ga, None) }.as_bool() {
                    any_ok = true;
                }
            }
        }
    }

    any_ok
}

fn apply_affinity(
    handle: HANDLE,
    pid: u32,
    mask: GroupMask,
    single_group: bool,
    thread_cache: &mut Option<HashMap<u32, Vec<u32>>>,
) -> bool {
    if mask.mask == 0 {
        return false;
    }
    if mask.group == 0 {
        match unsafe { SetProcessAffinityMask(handle, mask.mask as usize) } {
            Ok(()) => return true,
            Err(err) => {
                if single_group || WIN32_ERROR::from_error(&err) == Some(ERROR_ACCESS_DENIED) {
                    return false;
                }
            }
        }
    }
    // Windows has no SetProcessGroupAffinity; fall back to per-thread SetThreadGroupAffinity.
    apply_thread_group_affinity(pid, mask.group, mask.mask, thread_cache)
}

fn apply_mask_and_priority(
    handle: HANDLE,
    pid: u32,
    mask: GroupMask,
    priority: Priority,
    single_group: bool,
    thread_cache: &mut Option<HashMap<u32, Vec<u32>>>,
) -> bool {
    let affinity_ok = apply_affinity(handle, pid, mask, single_group, thread_cache);
    let priority_ok = match priority.to_win32_class() {
        Some(cls) => unsafe { SetPriorityClass(handle, PROCESS_CREATION_FLAGS(cls)) }.is_ok(),
        None => true,
    };
    affinity_ok && priority_ok
}

fn should_reset_process(pid: u32, name: &str, self_pid: u32) -> bool {
    pid != 0 && pid != 4 && pid != self_pid && !is_blocked_process(name)
}

pub fn reset_all_processes(topo: &Topology) -> usize {
    let self_pid = std::process::id();
    let full = topo.default_group_mask();
    let single_group = topo.is_single_group();
    let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_INFORMATION;
    let mut thread_cache: Option<HashMap<u32, Vec<u32>>> = None;
    let mut restored = 0usize;

    for proc in enumerate_processes() {
        if !should_reset_process(proc.pid, &proc.name, self_pid) {
            continue;
        }
        let Ok(raw) = (unsafe { OpenProcess(access, false, proc.pid) }) else {
            continue;
        };
        let Some(handle) = OwnedHandle::new(raw) else {
            continue;
        };

        let affinity_ok =
            apply_affinity(handle.raw(), proc.pid, full, single_group, &mut thread_cache);
        let priority_ok = unsafe { SetPriorityClass(handle.raw(), NORMAL_PRIORITY_CLASS) }.is_ok();
        if affinity_ok || priority_ok {
            restored += 1;
        }
    }

    restored
}

fn scan_once(
    rules: &HashMap<String, CompiledRule>,
    rule_revision: u64,
    skip_unchanged: bool,
    topo: &Topology,
    cache: &mut MonitorCache,
) -> Option<MonitorSnapshot> {
    let start = Instant::now();
    let processes = try_enumerate_processes()?;
    let self_pid = std::process::id();
    let single_group = topo.is_single_group();
    let force_apply = !skip_unchanged;
    let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_INFORMATION;

    let mut alive_pids = HashSet::with_capacity(processes.len());
    let mut running_map: BTreeMap<String, String> = BTreeMap::new();
    let mut active_pid_counts: HashMap<String, usize> = HashMap::new();
    let mut thread_cache: Option<HashMap<u32, Vec<u32>>> = None;

    for proc in processes {
        alive_pids.insert(proc.pid);
        running_map
            .entry(proc.name_lower.clone())
            .or_insert_with(|| proc.name.clone());

        if proc.pid == self_pid {
            continue;
        }

        let Some(&rule) = rules.get(&proc.name_lower) else {
            continue;
        };
        *active_pid_counts.entry(proc.name_lower).or_insert(0) += 1;

        let Ok(raw) = (unsafe { OpenProcess(access, false, proc.pid) }) else {
            continue;
        };
        let Some(handle) = OwnedHandle::new(raw) else {
            continue;
        };

        let creation_time = get_creation_time(handle.raw());
        let should_apply = match creation_time {
            Some(ct) => cache.should_apply(proc.pid, ct, rule_revision, force_apply),
            None => true,
        };
        if !should_apply {
            continue;
        }

        let applied = apply_mask_and_priority(
            handle.raw(),
            proc.pid,
            rule.mask,
            rule.priority,
            single_group,
            &mut thread_cache,
        );
        if applied {
            if let Some(ct) = creation_time {
                cache.record_applied(
                    proc.pid,
                    AppliedState {
                        creation_time: ct,
                        rule_revision,
                        applied_mask: rule.mask,
                        applied_priority: rule.priority,
                    },
                );
            }
        }
    }

    cache.prune_dead(&alive_pids);

    let total_active_pids = active_pid_counts.values().sum();
    let running_names = running_map.into_values().collect();
    let last_scan_us = start.elapsed().as_micros() as u64;

    Some(MonitorSnapshot {
        active_pid_counts,
        running_names,
        last_scan_us,
        total_active_pids,
    })
}

fn lock_shared(shared: &(Mutex<SharedState>, Condvar)) -> std::sync::MutexGuard<'_, SharedState> {
    match shared.0.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn worker_loop(shared: Arc<(Mutex<SharedState>, Condvar)>, notify_hwnd: isize) {
    let mut cache = MonitorCache::default();
    let cvar = &shared.1;

    loop {
        let (rules, revision, interval_sec, skip_unchanged, force_once, topo, seen_wake) = {
            let mut state = lock_shared(&shared);
            loop {
                if state.stop {
                    return;
                }
                if !state.paused {
                    break;
                }
                state = match cvar.wait(state) {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                };
            }

            let force_once = state.force_next_scan;
            state.force_next_scan = false;
            (
                Arc::clone(&state.rules),
                state.rule_revision,
                state.interval_sec.max(1),
                state.skip_unchanged,
                force_once,
                Arc::clone(&state.topology),
                state.wake_seq,
            )
        };

        let snapshot = scan_once(
            &rules,
            revision,
            skip_unchanged && !force_once,
            &topo,
            &mut cache,
        );

        let updated = snapshot.is_some();
        let should_exit = {
            let mut state = lock_shared(&shared);
            if let Some(snap) = snapshot {
                state.snapshot = snap;
            }
            state.stop
        };
        if should_exit {
            return;
        }

        if updated && notify_hwnd != 0 {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(notify_hwnd as *mut core::ffi::c_void)),
                    WM_APP_MONITOR_UPDATE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }

        let state = lock_shared(&shared);
        if !state.stop && state.wake_seq == seen_wake && !state.paused {
            let wait_dur = Duration::from_secs(interval_sec as u64);
            let _ = cvar.wait_timeout_while(state, wait_dur, |s| {
                !s.stop && s.wake_seq == seen_wake && !s.paused
            });
        }
    }
}

pub struct MonitorController {
    shared: Arc<(Mutex<SharedState>, Condvar)>,
    worker: Option<JoinHandle<()>>,
}

impl MonitorController {
    pub fn start(topo: Topology, cfg: &Config, notify_hwnd: Option<isize>) -> Self {
        let rules = Arc::new(compile_rules(cfg, &topo));
        let shared = Arc::new((
            Mutex::new(SharedState {
                rules,
                rule_revision: 1,
                interval_sec: cfg.global.interval_sec.max(1),
                skip_unchanged: cfg.global.skip_unchanged,
                paused: cfg.global.paused,
                stop: false,
                force_next_scan: false,
                topology: Arc::new(topo),
                snapshot: MonitorSnapshot::default(),
                wake_seq: 0,
            }),
            Condvar::new(),
        ));

        let hwnd = notify_hwnd.unwrap_or(0);
        let worker_shared = Arc::clone(&shared);
        let worker = std::thread::spawn(move || worker_loop(worker_shared, hwnd));

        Self {
            shared,
            worker: Some(worker),
        }
    }

    pub fn update_config(&self, cfg: &Config) {
        let mut state = lock_shared(&self.shared);
        let new_rules = compile_rules(cfg, &state.topology);
        let mut changed = false;
        if new_rules != *state.rules {
            state.rules = Arc::new(new_rules);
            state.rule_revision = state.rule_revision.wrapping_add(1);
            changed = true;
        }
        let new_interval = cfg.global.interval_sec.max(1);
        if new_interval != state.interval_sec {
            state.interval_sec = new_interval;
            changed = true;
        }
        if cfg.global.skip_unchanged != state.skip_unchanged {
            state.skip_unchanged = cfg.global.skip_unchanged;
            changed = true;
        }
        if cfg.global.paused != state.paused {
            state.paused = cfg.global.paused;
            changed = true;
        }
        if changed {
            state.wake_seq = state.wake_seq.wrapping_add(1);
            drop(state);
            self.shared.1.notify_all();
        }
    }

    pub fn trigger_scan_now(&self) {
        let mut state = lock_shared(&self.shared);
        if state.paused {
            return;
        }
        state.force_next_scan = true;
        state.wake_seq = state.wake_seq.wrapping_add(1);
        drop(state);
        self.shared.1.notify_all();
    }

    #[cfg(test)]
    pub fn set_paused(&self, paused: bool) {
        let mut state = lock_shared(&self.shared);
        state.paused = paused;
        state.wake_seq = state.wake_seq.wrapping_add(1);
        drop(state);
        self.shared.1.notify_all();
    }

    pub fn snapshot(&self) -> MonitorSnapshot {
        lock_shared(&self.shared).snapshot.clone()
    }
}

impl Drop for MonitorController {
    fn drop(&mut self) {
        {
            let mut state = lock_shared(&self.shared);
            state.stop = true;
            state.wake_seq = state.wake_seq.wrapping_add(1);
        }
        self.shared.1.notify_all();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ProcessRule;
    use crate::topology::{CpuSlot, RuleFlags};

    fn sample_state(creation_time: u64, rule_revision: u64) -> AppliedState {
        AppliedState {
            creation_time,
            rule_revision,
            applied_mask: GroupMask {
                group: 0,
                mask: 0x00FF,
            },
            applied_priority: Priority::High,
        }
    }

    fn sample_topology() -> Topology {
        let mut slots = Vec::with_capacity(8);
        for core in 0..4u32 {
            slots.push(CpuSlot {
                group: 0,
                index: (core * 2) as u8,
                core_id: core,
                ccd_id: if core < 2 { 0 } else { 1 },
                is_smt_sibling: false,
                global_id: (core * 2) as usize,
            });
            slots.push(CpuSlot {
                group: 0,
                index: (core * 2 + 1) as u8,
                core_id: core,
                ccd_id: if core < 2 { 0 } else { 1 },
                is_smt_sibling: true,
                global_id: (core * 2 + 1) as usize,
            });
        }
        Topology::from_slots(slots)
    }

    #[test]
    fn skip_unchanged_skips_when_pid_time_and_revision_match() {
        let mut cache = MonitorCache::default();
        assert!(cache.is_empty());
        assert!(cache.should_apply(1234, 100, 1, false));

        cache.record_applied(1234, sample_state(100, 1));
        assert_eq!(cache.len(), 1);
        assert!(!cache.is_empty());
        assert!(!cache.should_apply(1234, 100, 1, false));
    }

    #[test]
    fn pid_reuse_with_new_creation_time_triggers_reapply() {
        let mut cache = MonitorCache::default();
        cache.record_applied(1234, sample_state(100, 1));
        assert!(!cache.should_apply(1234, 100, 1, false));
        assert!(cache.should_apply(1234, 200, 1, false));
    }

    #[test]
    fn rule_revision_bump_triggers_reapply() {
        let mut cache = MonitorCache::default();
        cache.record_applied(1234, sample_state(100, 1));
        assert!(!cache.should_apply(1234, 100, 1, false));
        assert!(cache.should_apply(1234, 100, 2, false));
    }

    #[test]
    fn force_mode_skip_unchanged_false_always_reapplies() {
        let mut cache = MonitorCache::default();
        cache.record_applied(1234, sample_state(100, 1));
        assert!(cache.should_apply(1234, 100, 1, true));
    }

    #[test]
    fn dead_pids_are_pruned_every_cycle() {
        let mut cache = MonitorCache::default();
        cache.record_applied(100, sample_state(1, 1));
        cache.record_applied(200, sample_state(2, 1));
        cache.record_applied(300, sample_state(3, 1));

        let alive: HashSet<u32> = [200, 999].into_iter().collect();
        let removed = cache.prune_dead(&alive);
        assert_eq!(removed, 2);
        assert_eq!(cache.len(), 1);
        assert!(!cache.should_apply(200, 2, 1, false));
        assert!(cache.should_apply(100, 1, 1, false));
        assert!(cache.should_apply(300, 3, 1, false));
    }

    #[test]
    fn enumerate_processes_finds_current_pid() {
        let self_pid = std::process::id();
        let procs = enumerate_processes();
        assert!(!procs.is_empty());
        assert!(procs.iter().all(|p| p.pid != 0 && p.pid != 4));
        let self_entry = procs
            .iter()
            .find(|p| p.pid == self_pid)
            .expect("current test process should appear in Toolhelp32 snapshot");
        assert!(!self_entry.name.is_empty());
        assert_eq!(self_entry.name_lower, self_entry.name.to_lowercase());
    }

    #[test]
    fn compiled_rules_skip_blocklist_and_update_revision() {
        let topo = sample_topology();
        let mut cfg = Config::default();
        cfg.rules.push(ProcessRule {
            name: "explorer.exe".to_string(),
            flags: RuleFlags {
                only_core0: true,
                ..Default::default()
            },
        });
        cfg.rules.push(ProcessRule {
            name: "DWM.EXE".to_string(),
            flags: RuleFlags {
                only_core0: true,
                ..Default::default()
            },
        });
        cfg.rules.push(ProcessRule {
            name: "GameDemo.exe".to_string(),
            flags: RuleFlags {
                ccd1: true,
                core0: false,
                priority: Priority::High,
                ..Default::default()
            },
        });

        let compiled = compile_rules(&cfg, &topo);
        assert_eq!(compiled.len(), 1);
        assert!(!compiled.contains_key("explorer.exe"));
        assert!(!compiled.contains_key("dwm.exe"));
        let game = compiled
            .get("gamedemo.exe")
            .expect("non-blocked rule should compile");
        assert_eq!(game.priority, Priority::High);
        assert_eq!(game.mask, topo.calculate_mask(&cfg.rules[2].flags));

        let mut paused_cfg = cfg.clone();
        paused_cfg.global.paused = true;
        let controller = MonitorController::start(topo, &paused_cfg, None);
        let (initial_rev, initial_wake) = {
            let s = controller.shared.0.lock().unwrap();
            (s.rule_revision, s.wake_seq)
        };

        // Identical rules must not bump rule_revision or wake_seq.
        controller.update_config(&paused_cfg);
        {
            let s = controller.shared.0.lock().unwrap();
            assert_eq!(s.rule_revision, initial_rev);
            assert_eq!(s.wake_seq, initial_wake);
        }

        // Changing only theme/language must not bump rule_revision or wake_seq.
        let mut cosmetic = paused_cfg.clone();
        cosmetic.global.theme = crate::config::ThemeMode::Dark;
        cosmetic.global.language = crate::topology::Lang::En;
        controller.update_config(&cosmetic);
        {
            let s = controller.shared.0.lock().unwrap();
            assert_eq!(s.rule_revision, initial_rev);
            assert_eq!(s.wake_seq, initial_wake);
        }

        // Adding only a blocklisted process must not bump rule_revision or wake_seq.
        let mut only_blocked_added = paused_cfg.clone();
        only_blocked_added.rules.push(ProcessRule {
            name: "csrss.exe".to_string(),
            flags: RuleFlags::default(),
        });
        controller.update_config(&only_blocked_added);
        {
            let s = controller.shared.0.lock().unwrap();
            assert_eq!(s.rule_revision, initial_rev);
            assert_eq!(s.wake_seq, initial_wake);
        }

        // Changing an active rule must bump rule_revision and wake_seq.
        let mut changed = paused_cfg.clone();
        changed.rules[2].flags.priority = Priority::AboveNormal;
        controller.update_config(&changed);
        {
            let s = controller.shared.0.lock().unwrap();
            assert_eq!(s.rule_revision, initial_rev + 1);
            assert_eq!(s.wake_seq, initial_wake + 1);
        }
    }

    #[test]
    fn should_reset_process_skips_system_self_and_blocklist() {
        let self_pid = std::process::id();
        assert!(!should_reset_process(0, "System Idle Process", self_pid));
        assert!(!should_reset_process(4, "System", self_pid));
        assert!(!should_reset_process(self_pid, "Off_CCD.exe", self_pid));
        assert!(!should_reset_process(1234, "explorer.exe", self_pid));
        assert!(!should_reset_process(1235, "DWM.EXE", self_pid));
        assert!(!should_reset_process(1236, "csrss.exe", self_pid));
        assert!(should_reset_process(1237, "GameDemo.exe", self_pid));
    }

    #[test]
    fn paused_controller_ignores_trigger_and_drops_cleanly() {
        let topo = sample_topology();
        let mut cfg = Config::default();
        cfg.global.paused = true;
        let controller = MonitorController::start(topo, &cfg, None);

        let wake_before = controller.shared.0.lock().unwrap().wake_seq;
        controller.trigger_scan_now();
        {
            let s = controller.shared.0.lock().unwrap();
            assert!(!s.force_next_scan);
            assert_eq!(s.wake_seq, wake_before);
        }

        drop(controller);
    }

    #[test]
    fn monitor_controller_starts_scans_and_drops_cleanly() {
        let topo = sample_topology();
        let cfg = Config::default();
        let controller = MonitorController::start(topo, &cfg, None);

        let deadline = Instant::now() + Duration::from_secs(3);
        let snap = loop {
            let s = controller.snapshot();
            if !s.running_names.is_empty() {
                break s;
            }
            assert!(
                Instant::now() < deadline,
                "monitor did not produce initial snapshot in time"
            );
            std::thread::sleep(Duration::from_millis(10));
        };

        assert_eq!(snap.total_active_pids, 0);
        assert!(snap.active_pid_counts.is_empty());

        // Verify case-insensitive sorted deduplication.
        let mut sorted = snap.running_names.clone();
        sorted.sort_by_key(|n| n.to_lowercase());
        assert_eq!(snap.running_names, sorted);
        let lower_set: HashSet<String> =
            snap.running_names.iter().map(|n| n.to_lowercase()).collect();
        assert_eq!(lower_set.len(), snap.running_names.len());

        controller.set_paused(true);
        drop(controller);
    }
}
