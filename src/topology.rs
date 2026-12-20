use std::collections::{BTreeMap, BTreeSet};
use std::mem::{align_of, offset_of, size_of};
use std::ptr;

use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, WIN32_ERROR};
use windows::Win32::System::SystemInformation::{
    GetLogicalProcessorInformationEx, RelationCache, RelationProcessorCore, CACHE_RELATIONSHIP,
    GROUP_AFFINITY, LOGICAL_PROCESSOR_RELATIONSHIP, PROCESSOR_RELATIONSHIP,
    SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};
use windows::Win32::System::Threading::{
    GetActiveProcessorCount, GetActiveProcessorGroupCount, ABOVE_NORMAL_PRIORITY_CLASS,
    ALL_PROCESSOR_GROUPS, BELOW_NORMAL_PRIORITY_CLASS, HIGH_PRIORITY_CLASS, IDLE_PRIORITY_CLASS,
    NORMAL_PRIORITY_CLASS,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lang {
    Zh,
    En,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GroupMask {
    pub group: u16,
    pub mask: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Priority {
    #[default]
    Inherit,
    Idle,
    BelowNormal,
    Normal,
    AboveNormal,
    High,
}

impl Priority {
    pub fn as_ini_str(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::Idle => "idle",
            Self::BelowNormal => "below_normal",
            Self::Normal => "normal",
            Self::AboveNormal => "above_normal",
            Self::High => "high",
        }
    }

    pub fn from_ini_str(s: &str) -> Option<Self> {
        let trimmed = s.trim();
        if trimmed.eq_ignore_ascii_case("inherit") {
            Some(Self::Inherit)
        } else if trimmed.eq_ignore_ascii_case("idle") {
            Some(Self::Idle)
        } else if trimmed.eq_ignore_ascii_case("below_normal") {
            Some(Self::BelowNormal)
        } else if trimmed.eq_ignore_ascii_case("normal") {
            Some(Self::Normal)
        } else if trimmed.eq_ignore_ascii_case("above_normal") {
            Some(Self::AboveNormal)
        } else if trimmed.eq_ignore_ascii_case("high") {
            Some(Self::High)
        } else {
            None
        }
    }

    pub fn from_legacy_flags(high: bool, low: bool) -> Self {
        if high {
            Self::High
        } else if low {
            Self::BelowNormal
        } else {
            Self::Inherit
        }
    }

    pub fn to_legacy_flags(self) -> (bool, bool) {
        match self {
            Self::High => (true, false),
            Self::BelowNormal | Self::Idle => (false, true),
            Self::Inherit | Self::Normal | Self::AboveNormal => (false, false),
        }
    }

    pub fn to_win32_class(self) -> Option<u32> {
        match self {
            Self::Inherit => None,
            Self::Idle => Some(IDLE_PRIORITY_CLASS.0),
            Self::BelowNormal => Some(BELOW_NORMAL_PRIORITY_CLASS.0),
            Self::Normal => Some(NORMAL_PRIORITY_CLASS.0),
            Self::AboveNormal => Some(ABOVE_NORMAL_PRIORITY_CLASS.0),
            Self::High => Some(HIGH_PRIORITY_CLASS.0),
        }
    }

    pub fn short_label(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (Self::Inherit, Lang::Zh) => "默认",
            (Self::Idle, Lang::Zh) => "低",
            (Self::BelowNormal, Lang::Zh) => "偏低",
            (Self::Normal, Lang::Zh) => "正常",
            (Self::AboveNormal, Lang::Zh) => "偏高",
            (Self::High, Lang::Zh) => "高",
            (Self::Inherit, Lang::En) => "Auto",
            (Self::Idle, Lang::En) => "Idle",
            (Self::BelowNormal, Lang::En) => "Below",
            (Self::Normal, Lang::En) => "Norm",
            (Self::AboveNormal, Lang::En) => "Above",
            (Self::High, Lang::En) => "High",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuleFlags {
    pub core0: bool,
    pub ccd0: bool,
    pub ccd1: bool,
    pub smt: bool,
    pub only_core0: bool,
    pub priority: Priority,
    pub custom_mask: Option<GroupMask>,
}

impl Default for RuleFlags {
    fn default() -> Self {
        Self {
            core0: true,
            ccd0: false,
            ccd1: false,
            smt: false,
            only_core0: false,
            priority: Priority::Inherit,
            custom_mask: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuSlot {
    pub group: u16,
    pub index: u8,
    pub core_id: u32,
    pub ccd_id: usize,
    pub is_smt_sibling: bool,
    pub global_id: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CcdGroup {
    pub id: usize,
    pub group: u16,
    pub slots: Vec<usize>,
    pub mask: u64,
}

#[derive(Debug, Clone)]
pub struct Topology {
    pub slots: Vec<CpuSlot>,
    pub ccds: Vec<CcdGroup>,
    pub group_full_masks: Vec<(u16, u64)>,
    pub physical_cores: usize,
}

impl Topology {
    pub fn from_slots(mut slots: Vec<CpuSlot>) -> Self {
        slots.sort_by_key(|s| (s.group, s.index));
        for (i, slot) in slots.iter_mut().enumerate() {
            slot.global_id = i;
        }

        let mut group_map: BTreeMap<u16, u64> = BTreeMap::new();
        let mut core_set: BTreeSet<(u16, u32)> = BTreeSet::new();
        let mut ccd_map: BTreeMap<(usize, u16), (Vec<usize>, u64)> = BTreeMap::new();

        for (idx, slot) in slots.iter().enumerate() {
            core_set.insert((slot.group, slot.core_id));
            let bit = if slot.index < 64 {
                1u64 << slot.index
            } else {
                0
            };
            *group_map.entry(slot.group).or_insert(0) |= bit;
            let entry = ccd_map
                .entry((slot.ccd_id, slot.group))
                .or_insert_with(|| (Vec::new(), 0));
            entry.0.push(idx);
            entry.1 |= bit;
        }

        let ccds: Vec<CcdGroup> = ccd_map
            .into_iter()
            .enumerate()
            .map(|(id, ((_orig_ccd_id, group), (slot_indices, mask)))| {
                for &slot_idx in &slot_indices {
                    slots[slot_idx].ccd_id = id;
                }
                CcdGroup {
                    id,
                    group,
                    slots: slot_indices,
                    mask,
                }
            })
            .collect();

        let group_full_masks: Vec<(u16, u64)> = group_map.into_iter().collect();
        let physical_cores = core_set.len();

        Self {
            slots,
            ccds,
            group_full_masks,
            physical_cores,
        }
    }

    pub fn from_system() -> Self {
        let slots = query_system_slots();
        if slots.is_empty() {
            fallback_from_active_counts()
        } else {
            Self::from_slots(slots)
        }
    }

    pub fn full_mask_for_group(&self, group: u16) -> u64 {
        self.group_full_masks
            .iter()
            .find(|&&(g, _)| g == group)
            .map(|&(_, mask)| mask)
            .unwrap_or(0)
    }

    pub fn default_group_mask(&self) -> GroupMask {
        if let Some(&(_, mask)) = self.group_full_masks.iter().find(|&&(g, m)| g == 0 && m != 0) {
            return GroupMask { group: 0, mask };
        }
        if let Some(&(group, mask)) = self.group_full_masks.iter().find(|&&(_, m)| m != 0) {
            return GroupMask { group, mask };
        }
        GroupMask { group: 0, mask: 1 }
    }

    pub fn is_single_group(&self) -> bool {
        self.group_full_masks.len() <= 1
    }

    pub fn max_threads_in_group(&self, group: u16) -> usize {
        self.full_mask_for_group(group).count_ones() as usize
    }

    fn first_valid_mask(&self, preferred_group: u16) -> GroupMask {
        let preferred = self.full_mask_for_group(preferred_group);
        if preferred != 0 {
            return GroupMask {
                group: preferred_group,
                mask: 1u64 << preferred.trailing_zeros(),
            };
        }
        if let Some(&(group, mask)) = self.group_full_masks.iter().find(|&&(_, m)| m != 0) {
            return GroupMask {
                group,
                mask: 1u64 << mask.trailing_zeros(),
            };
        }
        GroupMask { group: 0, mask: 1 }
    }

    pub fn calculate_mask(&self, flags: &RuleFlags) -> GroupMask {
        if let Some(gm) = flags.custom_mask {
            return self
                .intersect_custom_mask(gm)
                .unwrap_or_else(|_| self.first_valid_mask(gm.group));
        }

        if flags.only_core0 {
            return if (self.full_mask_for_group(0) & 1) != 0 {
                GroupMask { group: 0, mask: 1 }
            } else {
                self.first_valid_mask(0)
            };
        }

        let target_ccd = match (flags.ccd0, flags.ccd1) {
            (true, false) => self.ccds.first(),
            (false, true) => self.ccds.get(1),
            _ => None,
        };
        let (group, mut mask) = target_ccd
            .map(|c| (c.group, c.mask))
            .unwrap_or_else(|| {
                let gm = self.default_group_mask();
                (gm.group, gm.mask)
            });

        if group == 0 {
            if flags.core0 {
                mask |= self.full_mask_for_group(0) & 1;
            } else {
                mask &= !1u64;
            }
        }

        if flags.smt {
            for slot in &self.slots {
                if slot.group == group && slot.is_smt_sibling && slot.index < 64 {
                    mask &= !(1u64 << slot.index);
                }
            }
        }

        if mask == 0 {
            self.first_valid_mask(group)
        } else {
            GroupMask { group, mask }
        }
    }

    pub fn intersect_custom_mask(&self, gm: GroupMask) -> Result<GroupMask, &'static str> {
        if gm.mask == 0 {
            return Err("mask cannot be zero");
        }
        let valid = gm.mask & self.full_mask_for_group(gm.group);
        if valid == 0 {
            Err("mask does not match any active logical processor")
        } else {
            Ok(GroupMask {
                group: gm.group,
                mask: valid,
            })
        }
    }
}

pub fn parse_group_mask(input: &str) -> Result<GroupMask, &'static str> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("mask cannot be empty");
    }

    let (group, mask_str) = match trimmed.split_once(':') {
        Some((group_part, rest)) => {
            if rest.contains(':') {
                return Err("invalid group:mask format");
            }
            let g_str = group_part.trim();
            if g_str.is_empty() || !g_str.bytes().all(|b| b.is_ascii_digit()) {
                return Err("invalid processor group");
            }
            let group = g_str.parse::<u16>().map_err(|_| "processor group overflow")?;
            (group, rest.trim())
        }
        None => (0, trimmed),
    };

    let hex_str = mask_str
        .strip_prefix("0x")
        .or_else(|| mask_str.strip_prefix("0X"))
        .unwrap_or(mask_str);

    if hex_str.is_empty() || !hex_str.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("mask must be a hexadecimal integer");
    }

    let mask = u64::from_str_radix(hex_str, 16).map_err(|_| "mask overflows 64-bit integer")?;
    if mask == 0 {
        return Err("mask cannot be zero");
    }

    Ok(GroupMask { group, mask })
}

pub fn format_group_mask(gm: GroupMask, group_thread_count: usize) -> String {
    if gm.group == 0 && group_thread_count <= 32 && gm.mask <= 0xFFFF_FFFF {
        format!("0x{:08X}", gm.mask)
    } else if gm.group == 0 {
        format!("0x{:016X}", gm.mask)
    } else {
        format!("{}:0x{:016X}", gm.group, gm.mask)
    }
}

pub fn summarize_rule(flags: &RuleFlags, topo: &Topology, lang: Lang) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(3);
    let mut allow_smt_suffix = false;

    if flags.custom_mask.is_some() {
        let threads = topo.calculate_mask(flags).mask.count_ones();
        parts.push(match lang {
            Lang::Zh => format!("自定义({threads}T)"),
            Lang::En => format!("Custom({threads}T)"),
        });
    } else if flags.only_core0 {
        parts.push(match lang {
            Lang::Zh => "仅C0".to_string(),
            Lang::En => "C0".to_string(),
        });
    } else {
        allow_smt_suffix = true;
        let base = if flags.ccd0 && !flags.ccd1 && !topo.ccds.is_empty() {
            "CCD0"
        } else if flags.ccd1 && !flags.ccd0 && topo.ccds.len() > 1 {
            "CCD1"
        } else {
            match lang {
                Lang::Zh => "全核",
                Lang::En => "All",
            }
        };
        parts.push(base.to_string());
    }

    if allow_smt_suffix && flags.smt {
        parts.push(match lang {
            Lang::Zh => "无SMT".to_string(),
            Lang::En => "NoSMT".to_string(),
        });
    }

    if flags.priority != Priority::Inherit {
        parts.push(flags.priority.short_label(lang).to_string());
    }

    parts.join(" · ")
}

fn query_processor_info_buffer(
    relationship: LOGICAL_PROCESSOR_RELATIONSHIP,
) -> Option<(Vec<u64>, usize)> {
    const {
        assert!(align_of::<u64>() >= align_of::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>());
    }

    let mut len: u32 = 0;
    let _ = unsafe { GetLogicalProcessorInformationEx(relationship, None, &mut len) };
    if len == 0 {
        return None;
    }

    let mut buf: Vec<u64> = Vec::new();
    for _ in 0..4 {
        let words = (len as usize).div_ceil(size_of::<u64>());
        buf.resize(words, 0);
        let ptr = buf.as_mut_ptr() as *mut SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX;
        match unsafe { GetLogicalProcessorInformationEx(relationship, Some(ptr), &mut len) } {
            Ok(()) => {
                let byte_len = (len as usize).min(buf.len() * size_of::<u64>());
                return Some((buf, byte_len));
            }
            Err(e) if WIN32_ERROR::from_error(&e) == Some(ERROR_INSUFFICIENT_BUFFER) && len > 0 => {
                continue;
            }
            Err(_) => return None,
        }
    }

    None
}

fn for_each_processor_record(
    buf: &[u64],
    byte_len: usize,
    mut f: impl FnMut(LOGICAL_PROCESSOR_RELATIONSHIP, &[u8]),
) {
    let byte_len = byte_len.min(std::mem::size_of_val(buf));
    let bytes =
        unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, byte_len) };
    let header_size = offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous);
    let mut offset = 0usize;

    while bytes.len() - offset >= header_size {
        let record_ptr = bytes.as_ptr();
        let rel = unsafe {
            ptr::read_unaligned(
                record_ptr.add(offset + offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Relationship))
                    as *const LOGICAL_PROCESSOR_RELATIONSHIP,
            )
        };
        let size = unsafe {
            ptr::read_unaligned(
                record_ptr.add(offset + offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Size))
                    as *const u32,
            )
        } as usize;

        if size < header_size || size > bytes.len() - offset {
            break;
        }

        f(rel, &bytes[offset..offset + size]);
        offset += size;
    }
}

fn read_group_affinities(record: &[u8], first_affinity_offset: usize, count: usize) -> Vec<(u16, u64)> {
    let ga_size = size_of::<GROUP_AFFINITY>();
    let Some(total) = count
        .checked_mul(ga_size)
        .and_then(|n| first_affinity_offset.checked_add(n))
    else {
        return Vec::new();
    };
    if total > record.len() {
        return Vec::new();
    }

    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let off = first_affinity_offset + i * ga_size;
        let ga = unsafe { ptr::read_unaligned(record.as_ptr().add(off) as *const GROUP_AFFINITY) };
        let mask = ga.Mask as u64;
        if mask != 0 {
            out.push((ga.Group, mask));
        }
    }
    out
}

fn query_l3_caches() -> Vec<Vec<(u16, u64)>> {
    let Some((buf, byte_len)) = query_processor_info_buffer(RelationCache) else {
        return Vec::new();
    };
    parse_l3_caches_from_buffer(&buf, byte_len)
}

fn parse_l3_caches_from_buffer(buf: &[u64], byte_len: usize) -> Vec<Vec<(u16, u64)>> {
    let anon_off = offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous);
    let level_off = anon_off + offset_of!(CACHE_RELATIONSHIP, Level);
    let group_count_off = anon_off + offset_of!(CACHE_RELATIONSHIP, GroupCount);
    let masks_off = anon_off + offset_of!(CACHE_RELATIONSHIP, Anonymous);

    let mut caches: Vec<Vec<(u16, u64)>> = Vec::new();
    for_each_processor_record(buf, byte_len, |rel, record| {
        if rel != RelationCache || record.len() < anon_off + size_of::<CACHE_RELATIONSHIP>() {
            return;
        }
        let level = record[level_off];
        if level != 3 {
            return;
        }
        let group_count = unsafe {
            ptr::read_unaligned(record.as_ptr().add(group_count_off) as *const u16)
        } as usize;
        // Per Windows docs, GroupCount == 0 indicates the single legacy GroupMask entry is valid.
        let count = group_count.max(1);
        let mut entries = read_group_affinities(record, masks_off, count);
        if entries.is_empty() {
            return;
        }
        entries.sort_by_key(|&(group, mask)| (group, mask.trailing_zeros()));
        caches.push(entries);
    });

    caches.sort_by(|a, b| {
        let ka = a
            .first()
            .map(|&(group, mask)| (group, mask.trailing_zeros()))
            .unwrap_or((u16::MAX, u32::MAX));
        let kb = b
            .first()
            .map(|&(group, mask)| (group, mask.trailing_zeros()))
            .unwrap_or((u16::MAX, u32::MAX));
        ka.cmp(&kb).then_with(|| a.cmp(b))
    });
    caches.dedup();
    caches
}

fn query_system_slots() -> Vec<CpuSlot> {
    let l3_caches = query_l3_caches();
    let Some((buf, byte_len)) = query_processor_info_buffer(RelationProcessorCore) else {
        return Vec::new();
    };

    let anon_off = offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous);
    let group_count_off = anon_off + offset_of!(PROCESSOR_RELATIONSHIP, GroupCount);
    let masks_off = anon_off + offset_of!(PROCESSOR_RELATIONSHIP, GroupMask);

    let mut cores: Vec<Vec<(u16, u8)>> = Vec::new();
    for_each_processor_record(&buf, byte_len, |rel, record| {
        if rel != RelationProcessorCore
            || record.len() < anon_off + size_of::<PROCESSOR_RELATIONSHIP>()
        {
            return;
        }
        let group_count = unsafe {
            ptr::read_unaligned(record.as_ptr().add(group_count_off) as *const u16)
        } as usize;
        if group_count == 0 {
            return;
        }
        let affinities = read_group_affinities(record, masks_off, group_count);
        let mut threads: Vec<(u16, u8)> = Vec::new();
        for (group, mask) in affinities {
            let mut rem = mask;
            while rem != 0 {
                let bit = rem.trailing_zeros() as u8;
                threads.push((group, bit));
                rem &= rem - 1;
            }
        }
        if !threads.is_empty() {
            threads.sort();
            cores.push(threads);
        }
    });

    cores.sort_by_key(|threads| threads[0]);

    let mut slots = Vec::new();
    for (core_idx, threads) in cores.into_iter().enumerate() {
        let core_id = core_idx as u32;
        for (thread_rank, (group, index)) in threads.into_iter().enumerate() {
            let bit = 1u64 << index;
            let ccd_id = if l3_caches.is_empty() {
                group as usize
            } else {
                l3_caches
                    .iter()
                    .position(|entries| {
                        entries
                            .iter()
                            .any(|&(g, mask)| g == group && (mask & bit) != 0)
                    })
                    .unwrap_or(l3_caches.len() + group as usize)
            };
            slots.push(CpuSlot {
                group,
                index,
                core_id,
                ccd_id,
                is_smt_sibling: thread_rank > 0,
                global_id: slots.len(),
            });
        }
    }

    slots
}

fn fallback_from_active_counts() -> Topology {
    let mut slots = Vec::new();
    let group_count = unsafe { GetActiveProcessorGroupCount() };

    if group_count > 0 {
        for group in 0..group_count {
            let count = unsafe { GetActiveProcessorCount(group) }.min(64) as u8;
            for index in 0..count {
                let global_id = slots.len();
                slots.push(CpuSlot {
                    group,
                    index,
                    core_id: global_id as u32,
                    ccd_id: group as usize,
                    is_smt_sibling: false,
                    global_id,
                });
            }
        }
    }

    if slots.is_empty() {
        let count = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }.clamp(1, 64) as u8;
        for index in 0..count {
            slots.push(CpuSlot {
                group: 0,
                index,
                core_id: index as u32,
                ccd_id: 0,
                is_smt_sibling: false,
                global_id: index as usize,
            });
        }
    }

    Topology::from_slots(slots)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_dual_ccd_32t_contiguous() -> Topology {
        let mut slots = Vec::with_capacity(32);
        for core in 0..16u32 {
            let ccd_id = if core < 8 { 0 } else { 1 };
            let t0 = (core * 2) as u8;
            let t1 = t0 + 1;
            slots.push(CpuSlot {
                group: 0,
                index: t0,
                core_id: core,
                ccd_id,
                is_smt_sibling: false,
                global_id: t0 as usize,
            });
            slots.push(CpuSlot {
                group: 0,
                index: t1,
                core_id: core,
                ccd_id,
                is_smt_sibling: true,
                global_id: t1 as usize,
            });
        }
        Topology::from_slots(slots)
    }

    #[test]
    fn dual_ccd_32t_contiguous_ccd_masks() {
        let topo = make_dual_ccd_32t_contiguous();
        assert!(topo.is_single_group());
        assert_eq!(topo.physical_cores, 16);
        assert_eq!(topo.slots.len(), 32);
        assert_eq!(topo.ccds.len(), 2);
        assert_eq!(topo.ccds[0].mask, 0x0000_FFFF);
        assert_eq!(topo.ccds[1].mask, 0xFFFF_0000);
        assert_eq!(topo.full_mask_for_group(0), 0xFFFF_FFFF);
        assert_eq!(topo.max_threads_in_group(0), 32);
        assert_eq!(
            topo.default_group_mask(),
            GroupMask {
                group: 0,
                mask: 0xFFFF_FFFF,
            }
        );

        let ccd0_with_c0 = RuleFlags {
            ccd0: true,
            core0: true,
            ..Default::default()
        };
        assert_eq!(
            topo.calculate_mask(&ccd0_with_c0),
            GroupMask {
                group: 0,
                mask: 0x0000_FFFF,
            }
        );

        let ccd0_no_c0 = RuleFlags {
            ccd0: true,
            core0: false,
            ..Default::default()
        };
        assert_eq!(
            topo.calculate_mask(&ccd0_no_c0),
            GroupMask {
                group: 0,
                mask: 0x0000_FFFE,
            }
        );

        let ccd1_no_c0 = RuleFlags {
            ccd1: true,
            core0: false,
            ..Default::default()
        };
        assert_eq!(
            topo.calculate_mask(&ccd1_no_c0),
            GroupMask {
                group: 0,
                mask: 0xFFFF_0000,
            }
        );

        let ccd1_with_c0 = RuleFlags {
            ccd1: true,
            core0: true,
            ..Default::default()
        };
        assert_eq!(
            topo.calculate_mask(&ccd1_with_c0),
            GroupMask {
                group: 0,
                mask: 0xFFFF_0001,
            }
        );

        let both_ccds_no_c0 = RuleFlags {
            ccd0: true,
            ccd1: true,
            core0: false,
            ..Default::default()
        };
        assert_eq!(
            topo.calculate_mask(&both_ccds_no_c0),
            GroupMask {
                group: 0,
                mask: 0xFFFF_FFFE,
            }
        );

        let ccd0_no_smt = RuleFlags {
            ccd0: true,
            core0: true,
            smt: true,
            ..Default::default()
        };
        assert_eq!(
            topo.calculate_mask(&ccd0_no_smt),
            GroupMask {
                group: 0,
                mask: 0x0000_5555,
            }
        );
    }

    #[test]
    fn dual_ccd_interleaved_smt_does_not_assume_even_bits() {
        // Non-standard SMT layout: primary threads are bits 0..8 (CCD0) and 16..24 (CCD1);
        // SMT siblings are bits 8..16 (CCD0) and 24..32 (CCD1) — NOT even/odd bits.
        let mut slots = Vec::with_capacity(32);
        for ccd in 0..2usize {
            let base = (ccd * 16) as u8;
            for c in 0..8u8 {
                let core_id = (ccd * 8 + c as usize) as u32;
                let primary = base + c;
                let sibling = base + 8 + c;
                slots.push(CpuSlot {
                    group: 0,
                    index: primary,
                    core_id,
                    ccd_id: ccd,
                    is_smt_sibling: false,
                    global_id: primary as usize,
                });
                slots.push(CpuSlot {
                    group: 0,
                    index: sibling,
                    core_id,
                    ccd_id: ccd,
                    is_smt_sibling: true,
                    global_id: sibling as usize,
                });
            }
        }
        let topo = Topology::from_slots(slots);

        let ccd0_no_smt = RuleFlags {
            ccd0: true,
            core0: true,
            smt: true,
            ..Default::default()
        };
        assert_eq!(
            topo.calculate_mask(&ccd0_no_smt),
            GroupMask {
                group: 0,
                mask: 0x0000_00FF,
            }
        );

        let ccd1_no_smt = RuleFlags {
            ccd1: true,
            core0: false,
            smt: true,
            ..Default::default()
        };
        assert_eq!(
            topo.calculate_mask(&ccd1_no_smt),
            GroupMask {
                group: 0,
                mask: 0x00FF_0000,
            }
        );
    }

    #[test]
    fn only_core0_overrides_all_flags() {
        let topo = make_dual_ccd_32t_contiguous();
        let flags = RuleFlags {
            core0: false,
            ccd0: false,
            ccd1: true,
            smt: true,
            only_core0: true,
            priority: Priority::Idle,
            custom_mask: None,
        };
        assert_eq!(
            topo.calculate_mask(&flags),
            GroupMask { group: 0, mask: 1 }
        );
    }

    #[test]
    fn single_ccd_fallback_works() {
        let mut slots = Vec::with_capacity(8);
        for core in 0..4u32 {
            let t0 = (core * 2) as u8;
            let t1 = t0 + 1;
            slots.push(CpuSlot {
                group: 0,
                index: t0,
                core_id: core,
                ccd_id: 0,
                is_smt_sibling: false,
                global_id: t0 as usize,
            });
            slots.push(CpuSlot {
                group: 0,
                index: t1,
                core_id: core,
                ccd_id: 0,
                is_smt_sibling: true,
                global_id: t1 as usize,
            });
        }
        let topo = Topology::from_slots(slots);
        assert_eq!(topo.ccds.len(), 1);
        assert_eq!(topo.physical_cores, 4);

        let ccd1 = RuleFlags {
            ccd1: true,
            core0: true,
            ..Default::default()
        };
        assert_eq!(
            topo.calculate_mask(&ccd1),
            GroupMask {
                group: 0,
                mask: 0xFF,
            }
        );
    }

    #[test]
    fn custom_mask_intersects_valid_bits_and_rejects_zero() {
        let topo = make_dual_ccd_32t_contiguous();
        let valid = topo
            .intersect_custom_mask(GroupMask {
                group: 0,
                mask: 0x00FF_00FF_FFFF_0000,
            })
            .unwrap();
        assert_eq!(
            valid,
            GroupMask {
                group: 0,
                mask: 0xFFFF_0000,
            }
        );

        assert!(topo
            .intersect_custom_mask(GroupMask { group: 0, mask: 0 })
            .is_err());
        assert!(topo
            .intersect_custom_mask(GroupMask {
                group: 1,
                mask: 0x0001,
            })
            .is_err());
        assert!(topo
            .intersect_custom_mask(GroupMask {
                group: 0,
                mask: 0x1_0000_0000,
            })
            .is_err());

        // calculate_mask intersects custom_mask and overrides other flags
        let flags = RuleFlags {
            core0: false,
            ccd0: true,
            smt: true,
            only_core0: true,
            custom_mask: Some(GroupMask {
                group: 0,
                mask: 0x00FF_0000_FFFF_0000,
            }),
            ..Default::default()
        };
        assert_eq!(
            topo.calculate_mask(&flags),
            GroupMask {
                group: 0,
                mask: 0xFFFF_0000,
            }
        );

        // Out-of-range custom_mask safely falls back to first valid thread (never 0)
        let invalid_flags = RuleFlags {
            custom_mask: Some(GroupMask {
                group: 2,
                mask: 0x000F,
            }),
            ..Default::default()
        };
        assert_eq!(
            topo.calculate_mask(&invalid_flags),
            GroupMask { group: 0, mask: 1 }
        );
    }

    #[test]
    fn hex_format_and_parse_multi_group() {
        assert_eq!(
            parse_group_mask("0xFFFF0000").unwrap(),
            GroupMask {
                group: 0,
                mask: 0xFFFF_0000,
            }
        );
        assert_eq!(
            parse_group_mask("  ffff0000  ").unwrap(),
            GroupMask {
                group: 0,
                mask: 0xFFFF_0000,
            }
        );
        assert_eq!(
            parse_group_mask("0:0xFFFF0000").unwrap(),
            GroupMask {
                group: 0,
                mask: 0xFFFF_0000,
            }
        );
        assert_eq!(
            parse_group_mask("1:0x000000000000FFFF").unwrap(),
            GroupMask {
                group: 1,
                mask: 0x0000_0000_0000_FFFF,
            }
        );

        assert!(parse_group_mask("").is_err());
        assert!(parse_group_mask("   ").is_err());
        assert!(parse_group_mask("0x").is_err());
        assert!(parse_group_mask("0x0").is_err());
        assert!(parse_group_mask("0:0x0").is_err());
        assert!(parse_group_mask("0xZZZZ").is_err());
        assert!(parse_group_mask("0x1FFFFFFFFFFFFFFFF").is_err());
        assert!(parse_group_mask("70000:0x1").is_err());
        assert!(parse_group_mask("0:1:0x1").is_err());
        assert!(parse_group_mask("-1:0x1").is_err());
        assert!(parse_group_mask("0x+1").is_err());

        assert_eq!(
            format_group_mask(
                GroupMask {
                    group: 0,
                    mask: 0xFFFF_0000,
                },
                32
            ),
            "0xFFFF0000"
        );
        assert_eq!(
            format_group_mask(
                GroupMask {
                    group: 0,
                    mask: 0x0000_0000_FFFF_0000,
                },
                64
            ),
            "0x00000000FFFF0000"
        );
        assert_eq!(
            format_group_mask(
                GroupMask {
                    group: 0,
                    mask: 0x1_0000_0000,
                },
                32
            ),
            "0x0000000100000000"
        );
        assert_eq!(
            format_group_mask(
                GroupMask {
                    group: 1,
                    mask: 0xFFFF,
                },
                16
            ),
            "1:0x000000000000FFFF"
        );
    }

    #[test]
    fn summarize_rule_zh_and_en() {
        let topo = make_dual_ccd_32t_contiguous();

        let ccd1_high = RuleFlags {
            ccd1: true,
            core0: false,
            priority: Priority::High,
            ..Default::default()
        };
        assert_eq!(summarize_rule(&ccd1_high, &topo, Lang::Zh), "CCD1 · 高");
        assert_eq!(summarize_rule(&ccd1_high, &topo, Lang::En), "CCD1 · High");

        let ccd0_nosmt = RuleFlags {
            ccd0: true,
            smt: true,
            ..Default::default()
        };
        assert_eq!(summarize_rule(&ccd0_nosmt, &topo, Lang::Zh), "CCD0 · 无SMT");
        assert_eq!(summarize_rule(&ccd0_nosmt, &topo, Lang::En), "CCD0 · NoSMT");

        let custom = RuleFlags {
            custom_mask: Some(GroupMask {
                group: 0,
                mask: 0xFFFF_0000,
            }),
            ..Default::default()
        };
        assert_eq!(summarize_rule(&custom, &topo, Lang::Zh), "自定义(16T)");
        assert_eq!(summarize_rule(&custom, &topo, Lang::En), "Custom(16T)");

        let only_c0 = RuleFlags {
            only_core0: true,
            ..Default::default()
        };
        assert_eq!(summarize_rule(&only_c0, &topo, Lang::Zh), "仅C0");
        assert_eq!(summarize_rule(&only_c0, &topo, Lang::En), "C0");

        let all_high = RuleFlags {
            priority: Priority::High,
            ..Default::default()
        };
        assert_eq!(summarize_rule(&all_high, &topo, Lang::Zh), "全核 · 高");
        assert_eq!(summarize_rule(&all_high, &topo, Lang::En), "All · High");

        // Priority conversions round-trip
        for p in [
            Priority::Inherit,
            Priority::Idle,
            Priority::BelowNormal,
            Priority::Normal,
            Priority::AboveNormal,
            Priority::High,
        ] {
            assert_eq!(Priority::from_ini_str(p.as_ini_str()), Some(p));
        }
        assert_eq!(Priority::from_ini_str("  HIGH "), Some(Priority::High));
        assert_eq!(
            Priority::from_ini_str("Below_Normal"),
            Some(Priority::BelowNormal)
        );
        assert_eq!(Priority::from_ini_str("unknown"), None);
        assert_eq!(Priority::from_legacy_flags(true, false), Priority::High);
        assert_eq!(
            Priority::from_legacy_flags(false, true),
            Priority::BelowNormal
        );
        assert_eq!(Priority::from_legacy_flags(false, false), Priority::Inherit);
        assert_eq!(Priority::High.to_legacy_flags(), (true, false));
        assert_eq!(Priority::BelowNormal.to_legacy_flags(), (false, true));
        assert_eq!(Priority::Idle.to_legacy_flags(), (false, true));
        assert_eq!(Priority::Normal.to_legacy_flags(), (false, false));
        assert_eq!(Priority::Inherit.to_win32_class(), None);
        assert!(Priority::High.to_win32_class().is_some());
    }

    #[test]
    fn system_topology_is_non_empty() {
        let topo = Topology::from_system();
        assert!(!topo.slots.is_empty());
        assert!(!topo.ccds.is_empty());
        assert!(!topo.group_full_masks.is_empty());
        assert!(topo.physical_cores >= 1);
        assert!(topo.physical_cores <= topo.slots.len());
        let default_gm = topo.default_group_mask();
        assert_ne!(default_gm.mask, 0);
        println!(
            "System topology: {} physical cores, {} logical threads, {} CCDs, groups={:?}",
            topo.physical_cores,
            topo.slots.len(),
            topo.ccds.len(),
            topo.group_full_masks
                .iter()
                .map(|(g, m)| format!("{g}:0x{m:016X}"))
                .collect::<Vec<_>>()
        );
        for ccd in &topo.ccds {
            println!(
                "  CCD{} (group {}): {} threads, mask=0x{:08X}",
                ccd.id,
                ccd.group,
                ccd.slots.len(),
                ccd.mask
            );
        }
    }

    #[test]
    fn multi_group_over_64_threads_and_single_core_fallback() {
        let mut slots = Vec::with_capacity(68);
        // Group 0: 64 threads (includes bit 63), 32 physical cores, CCD0
        for core in 0..32u32 {
            let t0 = (core * 2) as u8;
            let t1 = t0 + 1;
            slots.push(CpuSlot {
                group: 0,
                index: t0,
                core_id: core,
                ccd_id: 0,
                is_smt_sibling: false,
                global_id: 0,
            });
            slots.push(CpuSlot {
                group: 0,
                index: t1,
                core_id: core,
                ccd_id: 0,
                is_smt_sibling: true,
                global_id: 0,
            });
        }
        // Group 1: 4 threads on bits 1..=4 (bit 0 intentionally absent to catch core0 leaks), CCD1
        for core in 0..2u32 {
            let t0 = (1 + core * 2) as u8;
            let t1 = t0 + 1;
            slots.push(CpuSlot {
                group: 1,
                index: t0,
                core_id: core,
                ccd_id: 1,
                is_smt_sibling: false,
                global_id: 0,
            });
            slots.push(CpuSlot {
                group: 1,
                index: t1,
                core_id: core,
                ccd_id: 1,
                is_smt_sibling: true,
                global_id: 0,
            });
        }

        let topo = Topology::from_slots(slots);
        assert!(!topo.is_single_group());
        assert_eq!(topo.slots.len(), 68);
        assert_eq!(topo.physical_cores, 34);
        assert_eq!(topo.ccds.len(), 2);
        assert_eq!(topo.full_mask_for_group(0), u64::MAX);
        assert_eq!(topo.max_threads_in_group(0), 64);
        assert_eq!(topo.full_mask_for_group(1), 0b1_1110);
        assert_eq!(topo.max_threads_in_group(1), 4);

        // Selecting CCD1 in Group 1 with core0=true must NOT pollute bit 0 of Group 1.
        let ccd1_with_c0 = RuleFlags {
            ccd1: true,
            core0: true,
            ..Default::default()
        };
        assert_eq!(
            topo.calculate_mask(&ccd1_with_c0),
            GroupMask {
                group: 1,
                mask: 0b1_1110,
            }
        );

        // SMT clearing is isolated to the target group.
        let ccd1_no_smt = RuleFlags {
            ccd1: true,
            core0: true,
            smt: true,
            ..Default::default()
        };
        assert_eq!(
            topo.calculate_mask(&ccd1_no_smt),
            GroupMask {
                group: 1,
                mask: 0b0_1010,
            }
        );

        let ccd0_no_smt = RuleFlags {
            ccd0: true,
            core0: true,
            smt: true,
            ..Default::default()
        };
        let ccd0_mask = topo.calculate_mask(&ccd0_no_smt);
        assert_eq!(ccd0_mask.group, 0);
        assert_eq!(ccd0_mask.mask, 0x5555_5555_5555_5555);
        assert_eq!(ccd0_mask.mask & (1u64 << 63), 0);
        assert_ne!(ccd0_mask.mask & (1u64 << 62), 0);

        // custom_mask targeting Group 1 intersects valid bits cleanly.
        let custom_g1 = RuleFlags {
            custom_mask: Some(GroupMask {
                group: 1,
                mask: 0b1_1111,
            }),
            ..Default::default()
        };
        assert_eq!(
            topo.calculate_mask(&custom_g1),
            GroupMask {
                group: 1,
                mask: 0b1_1110,
            }
        );
        assert_eq!(
            format_group_mask(
                GroupMask {
                    group: 0,
                    mask: 1u64 << 63,
                },
                64
            ),
            "0x8000000000000000"
        );
        assert_eq!(
            format_group_mask(
                GroupMask {
                    group: 1,
                    mask: 0b1_1110,
                },
                4
            ),
            "1:0x000000000000001E"
        );

        // 1C/1T with core0=false falls back to first_valid_mask instead of returning 0.
        let single_thread = Topology::from_slots(vec![CpuSlot {
            group: 0,
            index: 0,
            core_id: 0,
            ccd_id: 0,
            is_smt_sibling: false,
            global_id: 0,
        }]);
        assert_eq!(
            single_thread.calculate_mask(&RuleFlags {
                core0: false,
                ..Default::default()
            }),
            GroupMask { group: 0, mask: 1 }
        );
    }

    fn build_cache_record(level: u8, group_count: u16, affinities: &[(u16, u64)]) -> Vec<u8> {
        let anon_off = offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous);
        let level_off = anon_off + offset_of!(CACHE_RELATIONSHIP, Level);
        let group_count_off = anon_off + offset_of!(CACHE_RELATIONSHIP, GroupCount);
        let masks_off = anon_off + offset_of!(CACHE_RELATIONSHIP, Anonymous);
        let min_size = anon_off + size_of::<CACHE_RELATIONSHIP>();
        let var_size = masks_off + affinities.len() * size_of::<GROUP_AFFINITY>();
        let size = min_size.max(var_size);

        let mut rec = vec![0u8; size];
        rec[offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Relationship)
            ..offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Relationship) + 4]
            .copy_from_slice(&RelationCache.0.to_le_bytes());
        rec[offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Size)
            ..offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Size) + 4]
            .copy_from_slice(&(size as u32).to_le_bytes());
        rec[level_off] = level;
        rec[group_count_off..group_count_off + 2].copy_from_slice(&group_count.to_le_bytes());

        for (i, &(group, mask)) in affinities.iter().enumerate() {
            let off = masks_off + i * size_of::<GROUP_AFFINITY>();
            let ga = GROUP_AFFINITY {
                Mask: mask as usize,
                Group: group,
                Reserved: [0; 3],
            };
            let ga_bytes = unsafe {
                std::slice::from_raw_parts(&ga as *const GROUP_AFFINITY as *const u8, size_of::<GROUP_AFFINITY>())
            };
            rec[off..off + size_of::<GROUP_AFFINITY>()].copy_from_slice(ga_bytes);
        }

        rec
    }

    fn pack_u64_buffer(raw: &[u8]) -> Vec<u64> {
        let mut buf = vec![0u64; raw.len().div_ceil(size_of::<u64>())];
        unsafe {
            ptr::copy_nonoverlapping(raw.as_ptr(), buf.as_mut_ptr() as *mut u8, raw.len());
        }
        buf
    }

    #[test]
    fn synthetic_processor_buffer_parsing_guards_bounds_and_legacy_group_count() {
        let header_size = offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous);

        // Over-large byte_len must be clamped to buf size.
        let valid_rec = build_cache_record(3, 0, &[(0, 0x00FF)]);
        let buf = pack_u64_buffer(&valid_rec);
        let mut seen = Vec::new();
        for_each_processor_record(&buf, usize::MAX, |rel, rec| {
            seen.push((rel, rec.len()));
        });
        // Clamped buffer may include trailing zero padding shorter than a valid non-zero record.
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0], (RelationCache, valid_rec.len()));

        // size < header_size (0 and 4) must terminate immediately without looping.
        for bad_size in [0u32, (header_size as u32) - 4] {
            let mut raw = valid_rec.clone();
            let mut bad = vec![0u8; header_size];
            bad[offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Relationship)
                ..offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Relationship) + 4]
                .copy_from_slice(&RelationCache.0.to_le_bytes());
            bad[offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Size)
                ..offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Size) + 4]
                .copy_from_slice(&bad_size.to_le_bytes());
            raw.extend_from_slice(&bad);
            let buf = pack_u64_buffer(&raw);
            let mut count = 0usize;
            for_each_processor_record(&buf, raw.len(), |_, _| count += 1);
            assert_eq!(count, 1);
        }

        // Truncated record extending beyond byte_len must be skipped.
        let mut truncated_raw = valid_rec.clone();
        truncated_raw.extend_from_slice(&valid_rec[..valid_rec.len() - 1]);
        let truncated_buf = pack_u64_buffer(&truncated_raw);
        let mut count = 0usize;
        for_each_processor_record(&truncated_buf, truncated_raw.len(), |_, _| count += 1);
        assert_eq!(count, 1);

        // read_group_affinities guards integer overflow and out-of-bounds reads.
        assert!(read_group_affinities(&valid_rec, 0, usize::MAX).is_empty());
        assert!(read_group_affinities(&valid_rec, valid_rec.len(), 1).is_empty());

        // End-to-end L3 parsing: legacy GroupCount == 0, GroupCount > 1, out-of-bounds GroupCount,
        // and full-slice sort + dedup (distinct multi-group entries sharing first entry must survive).
        let legacy = build_cache_record(3, 0, &[(0, 0x00FF)]);
        let legacy_dup = build_cache_record(3, 1, &[(0, 0x00FF)]);
        let multi_a = build_cache_record(3, 2, &[(0, 0x000F), (1, 0x00F0)]);
        let multi_b = build_cache_record(3, 2, &[(0, 0x000F), (1, 0x0F00)]);
        let multi_a_dup = build_cache_record(3, 2, &[(1, 0x00F0), (0, 0x000F)]);
        let oob_group_count = build_cache_record(3, 4, &[(0, 0xFFFF)]);
        let l2_ignored = build_cache_record(2, 1, &[(0, 0xFFFF)]);

        let mut combined = Vec::new();
        for rec in [
            &multi_b,
            &legacy,
            &oob_group_count,
            &multi_a,
            &l2_ignored,
            &legacy_dup,
            &multi_a_dup,
        ] {
            combined.extend_from_slice(rec);
        }
        let combined_buf = pack_u64_buffer(&combined);
        let parsed = parse_l3_caches_from_buffer(&combined_buf, combined.len());
        assert_eq!(
            parsed,
            vec![
                vec![(0, 0x000F), (1, 0x00F0)],
                vec![(0, 0x000F), (1, 0x0F00)],
                vec![(0, 0x00FF)],
            ]
        );
    }
}
