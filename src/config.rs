use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::topology::{format_group_mask, parse_group_mask, GroupMask, Lang, Priority, RuleFlags};

pub const BLOCKLIST: &[&str] = &[
    "explorer.exe",
    "dwm.exe",
    "csrss.exe",
    "smss.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
];

pub const ALLOWED_INTERVALS: &[u32] = &[1, 2, 3, 5, 10];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

impl ThemeMode {
    pub fn as_ini_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn from_ini_str(s: &str) -> Option<Self> {
        let trimmed = s.trim();
        if trimmed.eq_ignore_ascii_case("system") {
            Some(Self::System)
        } else if trimmed.eq_ignore_ascii_case("dark") {
            Some(Self::Dark)
        } else if trimmed.eq_ignore_ascii_case("light") {
            Some(Self::Light)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalSettings {
    pub silent: bool,
    pub hide_tray: bool,
    pub language: Lang,
    pub interval_sec: u32,
    pub skip_unchanged: bool,
    pub theme: ThemeMode,
    pub paused: bool,
}

impl Default for GlobalSettings {
    fn default() -> Self {
        Self {
            silent: false,
            hide_tray: false,
            language: Lang::Zh,
            interval_sec: 3,
            skip_unchanged: true,
            theme: ThemeMode::System,
            paused: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetSlot {
    pub name: String,
    pub flags: RuleFlags,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessRule {
    pub name: String,
    pub flags: RuleFlags,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct UnknownSection {
    header: String,
    lines: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportStats {
    pub added: usize,
    pub updated: usize,
    pub total: usize,
    pub skipped_blocked: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub global: GlobalSettings,
    pub presets: [PresetSlot; 3],
    pub rules: Vec<ProcessRule>,
    pub sanitized_removed: Vec<String>,
    leading_lines: Vec<String>,
    global_extras: Vec<String>,
    presets_extras: Vec<String>,
    rule_extras: BTreeMap<String, Vec<String>>,
    unknown_sections: Vec<UnknownSection>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            global: GlobalSettings::default(),
            presets: [
                PresetSlot {
                    name: "Preset 1".to_string(),
                    flags: RuleFlags::default(),
                },
                PresetSlot {
                    name: "Preset 2".to_string(),
                    flags: RuleFlags::default(),
                },
                PresetSlot {
                    name: "Preset 3".to_string(),
                    flags: RuleFlags::default(),
                },
            ],
            rules: Vec::new(),
            sanitized_removed: Vec::new(),
            leading_lines: Vec::new(),
            global_extras: Vec::new(),
            presets_extras: Vec::new(),
            rule_extras: BTreeMap::new(),
            unknown_sections: Vec::new(),
        }
    }
}

pub fn is_blocked_process(name: &str) -> bool {
    let trimmed = name.trim();
    BLOCKLIST
        .iter()
        .any(|blocked| trimmed.eq_ignore_ascii_case(blocked))
}

pub fn config_path_beside_exe() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("ProcessConfig.ini")))
        .unwrap_or_else(|| PathBuf::from("ProcessConfig.ini"))
}

/// Decodes INI bytes into a `String`.
///
/// - `0xFF 0xFE` BOM: UTF-16 LE (truncating a trailing odd byte safely with lossy decoding).
/// - `0xEF 0xBB 0xBF` BOM: UTF-8.
/// - No BOM: prefers strict UTF-8, falling back to `String::from_utf8_lossy` without extra
///   encoding dependencies; saving normalizes the file back to UTF-16 LE with BOM.
pub fn decode_ini_bytes(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(rest).into_owned()
    } else {
        match std::str::from_utf8(bytes) {
            Ok(s) => s.to_owned(),
            Err(_) => String::from_utf8_lossy(bytes).into_owned(),
        }
    }
}

pub fn encode_ini_utf16le_bom(text: &str) -> Vec<u8> {
    let normalized = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\r\n");
    let mut out = Vec::with_capacity(2 + normalized.len() * 2);
    out.extend_from_slice(&[0xFF, 0xFE]);
    for unit in normalized.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

#[derive(Default)]
struct PendingPriority {
    legacy_high: bool,
    legacy_low: bool,
    explicit: Option<Priority>,
}

impl PendingPriority {
    fn resolve(&self) -> Priority {
        self.explicit
            .unwrap_or_else(|| Priority::from_legacy_flags(self.legacy_high, self.legacy_low))
    }
}

enum CurrentSection {
    Leading,
    Global,
    Presets,
    Rule(usize),
    Unknown(usize),
    Ignored,
}

fn is_reserved_section(name: &str) -> bool {
    name.eq_ignore_ascii_case("Global") || name.eq_ignore_ascii_case("Presets")
}

fn is_comment_line(trimmed: &str) -> bool {
    trimmed.starts_with(';') || trimmed.starts_with('#')
}

fn parse_bool(val: &str) -> Option<bool> {
    let trimmed = val.trim();
    if trimmed == "1" || trimmed.eq_ignore_ascii_case("true") {
        Some(true)
    } else if trimmed == "0" || trimmed.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

fn parse_lang(val: &str) -> Option<Lang> {
    let trimmed = val.trim();
    if trimmed.eq_ignore_ascii_case("zh") {
        Some(Lang::Zh)
    } else if trimmed.eq_ignore_ascii_case("en") {
        Some(Lang::En)
    } else {
        None
    }
}

fn parse_interval(val: &str) -> Option<u32> {
    val.trim()
        .parse::<u32>()
        .ok()
        .filter(|v| ALLOWED_INTERVALS.contains(v))
}

fn bool_digit(v: bool) -> &'static str {
    if v {
        "1"
    } else {
        "0"
    }
}

fn format_mask_for_ini(gm: GroupMask) -> String {
    let width = if gm.mask > 0xFFFF_FFFF { 64 } else { 32 };
    format_group_mask(gm, width)
}

fn strip_ascii_prefix<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let pb = prefix.as_bytes();
    let sb = s.as_bytes();
    if sb.len() >= pb.len() && sb[..pb.len()].eq_ignore_ascii_case(pb) {
        Some(&s[pb.len()..])
    } else {
        None
    }
}

fn parse_preset_key(key: &str) -> Option<(usize, &str)> {
    if let Some(rest) = strip_ascii_prefix(key, "Name") {
        return match rest {
            "1" => Some((0, "Name")),
            "2" => Some((1, "Name")),
            "3" => Some((2, "Name")),
            _ => None,
        };
    }

    let bytes = key.as_bytes();
    if bytes.len() > 3 && bytes[0].eq_ignore_ascii_case(&b'P') && bytes[2] == b'_' {
        let slot = match bytes[1] {
            b'1' => 0,
            b'2' => 1,
            b'3' => 2,
            _ => return None,
        };
        let suffix = &key[3..];
        let is_known = suffix.eq_ignore_ascii_case("Core0")
            || suffix.eq_ignore_ascii_case("CCD0")
            || suffix.eq_ignore_ascii_case("CCD1")
            || suffix.eq_ignore_ascii_case("SMT")
            || suffix.eq_ignore_ascii_case("OnlyCore0")
            || suffix.eq_ignore_ascii_case("High")
            || suffix.eq_ignore_ascii_case("Low")
            || suffix.eq_ignore_ascii_case("Priority")
            || suffix.eq_ignore_ascii_case("CustomMask");
        if is_known {
            return Some((slot, suffix));
        }
    }

    None
}

fn apply_rule_kv(flags: &mut RuleFlags, pending: &mut PendingPriority, key: &str, val: &str) -> bool {
    if key.eq_ignore_ascii_case("Core0") {
        if let Some(b) = parse_bool(val) {
            flags.core0 = b;
        }
        true
    } else if key.eq_ignore_ascii_case("CCD0") {
        if let Some(b) = parse_bool(val) {
            flags.ccd0 = b;
        }
        true
    } else if key.eq_ignore_ascii_case("CCD1") {
        if let Some(b) = parse_bool(val) {
            flags.ccd1 = b;
        }
        true
    } else if key.eq_ignore_ascii_case("SMT") {
        if let Some(b) = parse_bool(val) {
            flags.smt = b;
        }
        true
    } else if key.eq_ignore_ascii_case("OnlyCore0") {
        if let Some(b) = parse_bool(val) {
            flags.only_core0 = b;
        }
        true
    } else if key.eq_ignore_ascii_case("High") {
        if let Some(b) = parse_bool(val) {
            pending.legacy_high = b;
        }
        true
    } else if key.eq_ignore_ascii_case("Low") {
        if let Some(b) = parse_bool(val) {
            pending.legacy_low = b;
        }
        true
    } else if key.eq_ignore_ascii_case("Priority") {
        if let Some(p) = Priority::from_ini_str(val) {
            pending.explicit = Some(p);
        }
        true
    } else if key.eq_ignore_ascii_case("CustomMask") {
        if val.is_empty() {
            flags.custom_mask = None;
        } else if let Ok(gm) = parse_group_mask(val) {
            flags.custom_mask = Some(gm);
        }
        true
    } else {
        false
    }
}

fn push_rule_lines(out: &mut String, name: &str, flags: &RuleFlags, extras: &[String]) {
    let (high, low) = flags.priority.to_legacy_flags();
    out.push('[');
    out.push_str(name);
    out.push_str("]\r\n");
    out.push_str(&format!("Core0={}\r\n", bool_digit(flags.core0)));
    out.push_str(&format!("CCD0={}\r\n", bool_digit(flags.ccd0)));
    out.push_str(&format!("CCD1={}\r\n", bool_digit(flags.ccd1)));
    out.push_str(&format!("SMT={}\r\n", bool_digit(flags.smt)));
    out.push_str(&format!("OnlyCore0={}\r\n", bool_digit(flags.only_core0)));
    out.push_str(&format!("High={}\r\n", bool_digit(high)));
    out.push_str(&format!("Low={}\r\n", bool_digit(low)));
    out.push_str(&format!("Priority={}\r\n", flags.priority.as_ini_str()));
    if let Some(gm) = flags.custom_mask {
        out.push_str(&format!("CustomMask={}\r\n", format_mask_for_ini(gm)));
    }
    for line in extras {
        out.push_str(line);
        out.push_str("\r\n");
    }
}

fn is_exe_section(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() >= 4 && b[b.len() - 4..].eq_ignore_ascii_case(b".exe")
}

fn has_invalid_rule_chars(s: &str) -> bool {
    s.chars().any(|c| c.is_control() || c == '[' || c == ']')
}

fn validate_rule_name(name: &str) -> Result<&str, &'static str> {
    if has_invalid_rule_chars(name) {
        return Err("process name contains invalid characters");
    }
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("process name cannot be empty");
    }
    if is_reserved_section(trimmed) {
        return Err("reserved INI section name");
    }
    if !is_exe_section(trimmed) {
        return Err("process name must end with .exe");
    }
    if is_blocked_process(trimmed) {
        return Err("process is in system safety blocklist");
    }
    Ok(trimmed)
}

pub fn parse_ini(text: &str) -> Config {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let mut cfg = Config::default();
    let mut preset_priorities: [PendingPriority; 3] = Default::default();
    let mut rule_priorities: Vec<PendingPriority> = Vec::new();
    let mut section = CurrentSection::Leading;

    for raw_line in text.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let name = inner.trim();
            if name.is_empty() {
                section = CurrentSection::Ignored;
            } else if name.eq_ignore_ascii_case("Global") {
                section = CurrentSection::Global;
            } else if name.eq_ignore_ascii_case("Presets") {
                section = CurrentSection::Presets;
            } else if is_blocked_process(name) {
                if !cfg
                    .sanitized_removed
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(name))
                {
                    cfg.sanitized_removed.push(name.to_string());
                }
                section = CurrentSection::Ignored;
            } else if !is_exe_section(name) || has_invalid_rule_chars(name) {
                let idx = cfg.unknown_sections.len();
                cfg.unknown_sections.push(UnknownSection {
                    header: name.to_string(),
                    lines: Vec::new(),
                });
                section = CurrentSection::Unknown(idx);
            } else if let Some(idx) = cfg
                .rules
                .iter()
                .position(|r| r.name.eq_ignore_ascii_case(name))
            {
                section = CurrentSection::Rule(idx);
            } else {
                let idx = cfg.rules.len();
                cfg.rules.push(ProcessRule {
                    name: name.to_string(),
                    flags: RuleFlags::default(),
                });
                rule_priorities.push(PendingPriority::default());
                section = CurrentSection::Rule(idx);
            }
            continue;
        }

        if matches!(section, CurrentSection::Ignored) {
            continue;
        }

        if let CurrentSection::Unknown(idx) = section {
            cfg.unknown_sections[idx].lines.push(line.to_string());
            continue;
        }

        if is_comment_line(trimmed) {
            match section {
                CurrentSection::Leading => cfg.leading_lines.push(line.to_string()),
                CurrentSection::Global => cfg.global_extras.push(line.to_string()),
                CurrentSection::Presets => cfg.presets_extras.push(line.to_string()),
                CurrentSection::Rule(idx) => {
                    let key = cfg.rules[idx].name.to_ascii_lowercase();
                    cfg.rule_extras.entry(key).or_default().push(line.to_string());
                }
                CurrentSection::Unknown(_) | CurrentSection::Ignored => {}
            }
            continue;
        }

        let Some((raw_key, raw_val)) = line.split_once('=') else {
            continue;
        };
        let key = raw_key.trim();
        let val = raw_val.trim();
        if key.is_empty() {
            continue;
        }

        match section {
            CurrentSection::Leading => {}
            CurrentSection::Global => {
                if key.eq_ignore_ascii_case("Silent") {
                    if let Some(b) = parse_bool(val) {
                        cfg.global.silent = b;
                    }
                } else if key.eq_ignore_ascii_case("HideTray") {
                    if let Some(b) = parse_bool(val) {
                        cfg.global.hide_tray = b;
                    }
                } else if key.eq_ignore_ascii_case("Language") {
                    if let Some(lang) = parse_lang(val) {
                        cfg.global.language = lang;
                    }
                } else if key.eq_ignore_ascii_case("IntervalSec") {
                    if let Some(sec) = parse_interval(val) {
                        cfg.global.interval_sec = sec;
                    }
                } else if key.eq_ignore_ascii_case("SkipUnchanged") {
                    if let Some(b) = parse_bool(val) {
                        cfg.global.skip_unchanged = b;
                    }
                } else if key.eq_ignore_ascii_case("Theme") {
                    if let Some(theme) = ThemeMode::from_ini_str(val) {
                        cfg.global.theme = theme;
                    }
                } else if key.eq_ignore_ascii_case("Paused") {
                    if let Some(b) = parse_bool(val) {
                        cfg.global.paused = b;
                    }
                } else {
                    cfg.global_extras.push(line.to_string());
                }
            }
            CurrentSection::Presets => {
                if let Some((slot, field)) = parse_preset_key(key) {
                    if field == "Name" {
                        if !val.is_empty() {
                            cfg.presets[slot].name = val.to_string();
                        }
                    } else {
                        apply_rule_kv(
                            &mut cfg.presets[slot].flags,
                            &mut preset_priorities[slot],
                            field,
                            val,
                        );
                    }
                } else {
                    cfg.presets_extras.push(line.to_string());
                }
            }
            CurrentSection::Rule(idx) => {
                if !apply_rule_kv(
                    &mut cfg.rules[idx].flags,
                    &mut rule_priorities[idx],
                    key,
                    val,
                ) {
                    let rule_key = cfg.rules[idx].name.to_ascii_lowercase();
                    cfg.rule_extras
                        .entry(rule_key)
                        .or_default()
                        .push(line.to_string());
                }
            }
            CurrentSection::Unknown(_) | CurrentSection::Ignored => {}
        }
    }

    for (slot, pending) in cfg.presets.iter_mut().zip(preset_priorities.iter()) {
        slot.flags.priority = pending.resolve();
    }
    for (rule, pending) in cfg.rules.iter_mut().zip(rule_priorities.iter()) {
        rule.flags.priority = pending.resolve();
    }

    cfg
}

impl Config {
    pub fn serialize_ini(&self) -> String {
        let mut out = String::new();
        for line in &self.leading_lines {
            out.push_str(line);
            out.push_str("\r\n");
        }

        out.push_str("[Global]\r\n");
        out.push_str(&format!("Silent={}\r\n", bool_digit(self.global.silent)));
        out.push_str(&format!("HideTray={}\r\n", bool_digit(self.global.hide_tray)));
        out.push_str(&format!(
            "Language={}\r\n",
            match self.global.language {
                Lang::Zh => "zh",
                Lang::En => "en",
            }
        ));
        let interval = if ALLOWED_INTERVALS.contains(&self.global.interval_sec) {
            self.global.interval_sec
        } else {
            3
        };
        out.push_str(&format!("IntervalSec={interval}\r\n"));
        out.push_str(&format!(
            "SkipUnchanged={}\r\n",
            bool_digit(self.global.skip_unchanged)
        ));
        out.push_str(&format!("Theme={}\r\n", self.global.theme.as_ini_str()));
        out.push_str(&format!("Paused={}\r\n", bool_digit(self.global.paused)));
        for line in &self.global_extras {
            out.push_str(line);
            out.push_str("\r\n");
        }

        out.push_str("[Presets]\r\n");
        for (i, slot) in self.presets.iter().enumerate() {
            let s = i + 1;
            let (high, low) = slot.flags.priority.to_legacy_flags();
            out.push_str(&format!("Name{s}={}\r\n", slot.name));
            out.push_str(&format!("P{s}_Core0={}\r\n", bool_digit(slot.flags.core0)));
            out.push_str(&format!("P{s}_CCD0={}\r\n", bool_digit(slot.flags.ccd0)));
            out.push_str(&format!("P{s}_CCD1={}\r\n", bool_digit(slot.flags.ccd1)));
            out.push_str(&format!("P{s}_SMT={}\r\n", bool_digit(slot.flags.smt)));
            out.push_str(&format!(
                "P{s}_OnlyCore0={}\r\n",
                bool_digit(slot.flags.only_core0)
            ));
            out.push_str(&format!("P{s}_High={}\r\n", bool_digit(high)));
            out.push_str(&format!("P{s}_Low={}\r\n", bool_digit(low)));
            out.push_str(&format!(
                "P{s}_Priority={}\r\n",
                slot.flags.priority.as_ini_str()
            ));
            if let Some(gm) = slot.flags.custom_mask {
                out.push_str(&format!("P{s}_CustomMask={}\r\n", format_mask_for_ini(gm)));
            }
        }
        for line in &self.presets_extras {
            out.push_str(line);
            out.push_str("\r\n");
        }

        let mut deduped: Vec<&ProcessRule> = Vec::with_capacity(self.rules.len());
        let mut positions: BTreeMap<String, usize> = BTreeMap::new();
        for rule in &self.rules {
            let Ok(trimmed) = validate_rule_name(&rule.name) else {
                continue;
            };
            let key = trimmed.to_ascii_lowercase();
            if let Some(&pos) = positions.get(&key) {
                deduped[pos] = rule;
            } else {
                positions.insert(key, deduped.len());
                deduped.push(rule);
            }
        }

        for rule in deduped {
            let trimmed = rule.name.trim();
            let extras = self
                .rule_extras
                .get(&trimmed.to_ascii_lowercase())
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            push_rule_lines(&mut out, trimmed, &rule.flags, extras);
        }

        for sec in &self.unknown_sections {
            out.push('[');
            out.push_str(&sec.header);
            out.push_str("]\r\n");
            for line in &sec.lines {
                out.push_str(line);
                out.push_str("\r\n");
            }
        }

        out
    }

    pub fn upsert_rule(&mut self, name: &str, flags: RuleFlags) -> Result<(), &'static str> {
        let trimmed = validate_rule_name(name)?;
        if let Some(existing) = self
            .rules
            .iter_mut()
            .find(|r| r.name.eq_ignore_ascii_case(trimmed))
        {
            existing.flags = flags;
        } else {
            self.rules.push(ProcessRule {
                name: trimmed.to_string(),
                flags,
            });
        }
        Ok(())
    }

    pub fn delete_rule(&mut self, name: &str) -> bool {
        let trimmed = name.trim();
        let before = self.rules.len();
        self.rules.retain(|r| !r.name.eq_ignore_ascii_case(trimmed));
        let removed = self.rules.len() != before;
        if removed {
            self.rule_extras.remove(&trimmed.to_ascii_lowercase());
        }
        removed
    }

    pub fn find_rule(&self, name: &str) -> Option<&ProcessRule> {
        let trimmed = name.trim();
        self.rules
            .iter()
            .find(|r| r.name.eq_ignore_ascii_case(trimmed))
    }

    pub fn merge_rules(
        &mut self,
        incoming: &[ProcessRule],
        skipped_blocked: usize,
        replace_all: bool,
    ) -> ImportStats {
        let mut skipped = skipped_blocked;
        let mut added = 0usize;
        let mut updated = 0usize;

        if replace_all {
            self.rules.clear();
            self.rule_extras.clear();
        }

        for rule in incoming {
            let Ok(trimmed) = validate_rule_name(&rule.name) else {
                skipped += 1;
                continue;
            };
            if let Some(existing) = self
                .rules
                .iter_mut()
                .find(|r| r.name.eq_ignore_ascii_case(trimmed))
            {
                existing.flags = rule.flags;
                updated += 1;
            } else {
                self.rules.push(ProcessRule {
                    name: trimmed.to_string(),
                    flags: rule.flags,
                });
                added += 1;
            }
        }

        ImportStats {
            added,
            updated,
            total: self.rules.len(),
            skipped_blocked: skipped,
        }
    }
}

pub const MAX_IMPORT_BYTES: u64 = 4 * 1024 * 1024;

pub fn load_from_path(path: &Path) -> std::io::Result<Config> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(parse_ini(&decode_ini_bytes(&bytes))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(e),
    }
}

pub fn load_strict_from_path(path: &Path, max_bytes: u64) -> std::io::Result<Config> {
    use std::io::Read;
    let file = std::fs::File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "import path is not a regular file",
        ));
    }
    if meta.len() > max_bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "import file exceeds maximum allowed size",
        ));
    }
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "import file exceeds maximum allowed size",
        ));
    }
    Ok(parse_ini(&decode_ini_bytes(&bytes)))
}

pub fn save_atomic(path: &Path, cfg: &Config) -> std::io::Result<()> {
    let file_name = path.file_name().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "path has no file name")
    })?;
    let mut tmp_name = file_name.to_os_string();
    tmp_name.push(".tmp");
    let tmp = path.with_file_name(tmp_name);

    let bytes = encode_ini_utf16le_bom(&cfg.serialize_ini());
    let mut created = false;
    let res = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        created = true;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)?;
        Ok(())
    })();
    if res.is_err() && created {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(label: &str) -> Self {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "off_ccd_config_test_{}_{}_{}",
                label,
                std::process::id(),
                stamp
            ));
            std::fs::create_dir_all(&dir).expect("create temp test dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn roundtrip_utf16_le_bom_with_chinese_process_name() {
        let mut cfg = Config::default();
        cfg.global = GlobalSettings {
            silent: true,
            hide_tray: true,
            language: Lang::En,
            interval_sec: 5,
            skip_unchanged: false,
            theme: ThemeMode::Dark,
            paused: true,
        };
        cfg.presets[0] = PresetSlot {
            name: "Games".to_string(),
            flags: RuleFlags {
                core0: false,
                ccd0: false,
                ccd1: true,
                smt: false,
                only_core0: false,
                priority: Priority::AboveNormal,
                custom_mask: Some(GroupMask {
                    group: 0,
                    mask: 0xFFFF_0000,
                }),
            },
        };
        cfg.presets[1].flags.custom_mask = Some(GroupMask {
            group: 0,
            mask: 0x0001_0000_0000_0000,
        });
        cfg.presets[2].flags.custom_mask = Some(GroupMask {
            group: 1,
            mask: 0x000F,
        });
        cfg.upsert_rule(
            "直播伴侣.exe",
            RuleFlags {
                core0: true,
                ccd0: true,
                ccd1: false,
                smt: true,
                only_core0: false,
                priority: Priority::High,
                custom_mask: Some(GroupMask {
                    group: 0,
                    mask: 0x0000_FFFF,
                }),
            },
        )
        .expect("insert Chinese process rule");

        let serialized = cfg.serialize_ini();
        assert!(serialized.contains("P1_CustomMask=0xFFFF0000"));
        assert!(serialized.contains("P2_CustomMask=0x0001000000000000"));
        assert!(serialized.contains("P3_CustomMask=1:0x000000000000000F"));

        let mut bytes = encode_ini_utf16le_bom(&serialized);
        assert_eq!(&bytes[0..2], &[0xFF, 0xFE]);

        let decoded = decode_ini_bytes(&bytes);
        let parsed = parse_ini(&decoded);
        assert_eq!(parsed.global, cfg.global);
        assert_eq!(parsed.presets, cfg.presets);
        assert_eq!(parsed.rules, cfg.rules);
        assert_eq!(parsed.find_rule("直播伴侣.exe").unwrap().flags, cfg.rules[0].flags);

        // Odd trailing byte after UTF-16 LE BOM must be truncated safely without panic.
        bytes.push(0xAA);
        let decoded_odd = decode_ini_bytes(&bytes);
        let parsed_odd = parse_ini(&decoded_odd);
        assert!(parsed_odd.find_rule("直播伴侣.exe").is_some());
    }

    #[test]
    fn legacy_utf8_input_is_readable_and_normalized_on_save() {
        let raw_utf8 = "[Global]\nSilent=1\nLanguage=en\n[直播伴侣.exe]\nCore0=1\nCCD0=1\n";
        let cfg_no_bom = parse_ini(&decode_ini_bytes(raw_utf8.as_bytes()));
        assert!(cfg_no_bom.global.silent);
        assert_eq!(cfg_no_bom.global.language, Lang::En);
        assert!(cfg_no_bom.find_rule("直播伴侣.exe").is_some());

        let mut with_utf8_bom = vec![0xEF, 0xBB, 0xBF];
        with_utf8_bom.extend_from_slice(raw_utf8.as_bytes());
        let cfg_bom = parse_ini(&decode_ini_bytes(&with_utf8_bom));
        assert_eq!(cfg_bom.rules, cfg_no_bom.rules);

        let dir = TempDirGuard::new("utf8_normalize");
        let path = dir.path().join("ProcessConfig.ini");
        save_atomic(&path, &cfg_no_bom).expect("save normalized ini");
        let saved_bytes = std::fs::read(&path).expect("read saved ini");
        assert_eq!(&saved_bytes[0..2], &[0xFF, 0xFE]);
        let reloaded = load_from_path(&path).expect("reload saved ini");
        assert!(reloaded.find_rule("直播伴侣.exe").is_some());
    }

    #[test]
    fn legacy_priority_migration() {
        let ini = "\
[Presets]
Name1=HighPreset
P1_High=1
P1_Low=0
Name2=LowPreset
P2_High=0
P2_Low=1
Name3=OverridePreset
P3_Priority=above_normal
P3_High=1

[high.exe]
High=1
Low=0

[low.exe]
High=0
Low=1

[inherit.exe]
High=0
Low=0

[override_after.exe]
High=1
Priority=normal

[override_before.exe]
Priority=normal
Low=1

[bad_priority_fallback.exe]
High=1
Priority=not_a_level
";
        let cfg = parse_ini(ini);
        assert_eq!(cfg.presets[0].flags.priority, Priority::High);
        assert_eq!(cfg.presets[1].flags.priority, Priority::BelowNormal);
        assert_eq!(cfg.presets[2].flags.priority, Priority::AboveNormal);

        assert_eq!(cfg.find_rule("high.exe").unwrap().flags.priority, Priority::High);
        assert_eq!(
            cfg.find_rule("low.exe").unwrap().flags.priority,
            Priority::BelowNormal
        );
        assert_eq!(
            cfg.find_rule("inherit.exe").unwrap().flags.priority,
            Priority::Inherit
        );
        assert_eq!(
            cfg.find_rule("override_after.exe").unwrap().flags.priority,
            Priority::Normal
        );
        assert_eq!(
            cfg.find_rule("override_before.exe").unwrap().flags.priority,
            Priority::Normal
        );
        assert_eq!(
            cfg.find_rule("bad_priority_fallback.exe")
                .unwrap()
                .flags
                .priority,
            Priority::High
        );

        let serialized = cfg.serialize_ini();
        assert!(serialized.contains("P1_High=1\r\nP1_Low=0\r\nP1_Priority=high"));
        assert!(serialized.contains("P2_High=0\r\nP2_Low=1\r\nP2_Priority=below_normal"));
        assert!(serialized.contains("P3_High=0\r\nP3_Low=0\r\nP3_Priority=above_normal"));
    }

    #[test]
    fn global_and_presets_excluded_from_rules() {
        let ini = "\
[global]
Silent=1
[GLOBAL]
HideTray=1
[PRESETS]
Name1=Work
[cs2.exe]
CCD1=1
";
        let cfg = parse_ini(ini);
        assert!(cfg.global.silent);
        assert!(cfg.global.hide_tray);
        assert_eq!(cfg.presets[0].name, "Work");
        assert_eq!(cfg.rules.len(), 1);
        assert_eq!(cfg.rules[0].name, "cs2.exe");
        assert!(cfg.find_rule("Global").is_none());
        assert!(cfg.find_rule("Presets").is_none());
    }

    #[test]
    fn blocklist_sanitized_on_load_and_rejected_on_save() {
        let ini = "\
[EXPLORER.EXE]
OnlyCore0=1
[dwm.exe]
CCD0=1
[Csrss.Exe]
High=1
[smss.exe]
Low=1
[WINLOGON.EXE]
CCD1=1
[services.exe]
SMT=1
[Lsass.exe]
Core0=0
[valid.exe]
CCD1=1
";
        let mut cfg = parse_ini(ini);
        assert_eq!(cfg.rules.len(), 1);
        assert_eq!(cfg.rules[0].name, "valid.exe");
        assert!(cfg.rules[0].flags.ccd1);
        assert!(!cfg.rules[0].flags.only_core0);
        assert_eq!(cfg.sanitized_removed.len(), BLOCKLIST.len());
        for blocked in BLOCKLIST {
            assert!(is_blocked_process(blocked));
            assert!(cfg.find_rule(blocked).is_none());
            assert!(cfg
                .sanitized_removed
                .iter()
                .any(|s| s.eq_ignore_ascii_case(blocked)));
            assert!(cfg.upsert_rule(blocked, RuleFlags::default()).is_err());
            assert!(cfg
                .upsert_rule(&blocked.to_ascii_uppercase(), RuleFlags::default())
                .is_err());
        }
        assert!(cfg.upsert_rule("   ", RuleFlags::default()).is_err());
        assert!(cfg.upsert_rule("Global", RuleFlags::default()).is_err());
        assert!(cfg.upsert_rule("Presets", RuleFlags::default()).is_err());

        let serialized = cfg.serialize_ini();
        for blocked in BLOCKLIST {
            assert!(!serialized
                .to_ascii_lowercase()
                .contains(&format!("[{}]", blocked)));
        }
    }

    #[test]
    fn unknown_sections_and_comments_preserved() {
        let ini = "\
; top file comment
# second leading comment
[Global]
; global comment
Silent=1
FutureGlobalKey=42
[Presets]
; preset comment
Name1=Games
P1_FutureFlag=abc
[game.exe]
; rule comment
CCD1=1
High=1
CustomRuleNote=keep-me
[GAME.EXE]
SMT=1
[MyCustomSection]
; custom section comment
Alpha=Beta
";
        let cfg = parse_ini(ini);
        assert_eq!(cfg.rules.len(), 1);
        assert_eq!(cfg.rules[0].name, "game.exe");
        assert!(cfg.rules[0].flags.ccd1);
        assert!(cfg.rules[0].flags.smt);
        assert_eq!(cfg.rules[0].flags.priority, Priority::High);

        let out = cfg.serialize_ini();
        for expected in [
            "; top file comment",
            "# second leading comment",
            "; global comment",
            "FutureGlobalKey=42",
            "; preset comment",
            "P1_FutureFlag=abc",
            "; rule comment",
            "CustomRuleNote=keep-me",
            "[MyCustomSection]",
            "; custom section comment",
            "Alpha=Beta",
        ] {
            assert!(out.contains(expected), "missing preserved line: {expected}\n---\n{out}");
        }

        let rule_header_count = out
            .lines()
            .filter(|line| line.trim().eq_ignore_ascii_case("[game.exe]"))
            .count();
        assert_eq!(rule_header_count, 1);

        let reparsed = parse_ini(&out);
        assert_eq!(reparsed.rules, cfg.rules);
        assert_eq!(reparsed.unknown_sections, cfg.unknown_sections);
    }

    #[test]
    fn invalid_interval_clamped_to_allowed_set() {
        for &valid in ALLOWED_INTERVALS {
            let ini = format!("[Global]\nIntervalSec={valid}\n");
            let cfg = parse_ini(&ini);
            assert_eq!(cfg.global.interval_sec, valid);
        }

        for invalid in ["0", "4", "7", "99", "-1", "abc", ""] {
            let ini = format!("[Global]\nIntervalSec={invalid}\n");
            let cfg = parse_ini(&ini);
            assert_eq!(
                cfg.global.interval_sec, 3,
                "expected fallback 3 for IntervalSec={invalid}"
            );
        }

        let keep_previous = parse_ini("[Global]\nIntervalSec=5\nIntervalSec=7\n");
        assert_eq!(keep_previous.global.interval_sec, 5);
    }

    #[test]
    fn atomic_save_replaces_without_leaving_tmp() {
        let dir = TempDirGuard::new("atomic_save");
        let path = dir.path().join("ProcessConfig.ini");
        let tmp_path = dir.path().join("ProcessConfig.ini.tmp");

        assert_eq!(load_from_path(&path).expect("missing file defaults"), Config::default());

        let mut cfg1 = Config::default();
        cfg1.upsert_rule("first.exe", RuleFlags::default()).unwrap();
        save_atomic(&path, &cfg1).expect("save v1");
        assert!(!tmp_path.exists());

        let mut cfg2 = Config::default();
        cfg2.global.theme = ThemeMode::Light;
        cfg2.global.paused = true;
        cfg2.upsert_rule(
            "second.exe",
            RuleFlags {
                ccd1: true,
                ..Default::default()
            },
        )
        .unwrap();
        save_atomic(&path, &cfg2).expect("save v2");
        assert!(!tmp_path.exists());

        let raw = std::fs::read(&path).expect("read v2 bytes");
        assert_eq!(&raw[0..2], &[0xFF, 0xFE]);

        let loaded = load_from_path(&path).expect("load v2");
        assert_eq!(loaded.global.theme, ThemeMode::Light);
        assert!(loaded.global.paused);
        assert!(loaded.find_rule("first.exe").is_none());
        assert!(loaded.find_rule("second.exe").is_some());

        // Delete and upsert update in place case-insensitively.
        let mut cfg3 = loaded;
        assert!(cfg3
            .upsert_rule(
                "SECOND.EXE",
                RuleFlags {
                    ccd0: true,
                    ..Default::default()
                },
            )
            .is_ok());
        assert_eq!(cfg3.rules.len(), 1);
        assert!(cfg3.find_rule("second.exe").unwrap().flags.ccd0);
        assert!(cfg3.delete_rule("SECOND.EXE"));
        assert!(!cfg3.delete_rule("second.exe"));
    }

    #[test]
    fn corrupt_lines_and_invalid_custom_mask_skipped() {
        let ini = "\
garbage_top_line
[broken_header
[Global]
not_a_kv_line
=missing_key
Silent=maybe
SkipUnchanged=notbool
Theme=neon
Language=fr
IntervalSec=5
[Presets]
P1_CustomMask=not_hex
P2_CustomMask=0x0
P3_CustomMask=
[]
OrphanKey=1
[app.exe]
corrupt_line_inside_rule
CCD0=1
CustomMask=0xZZZ
[app2.exe]
CustomMask=0x00FF
CustomMask=invalid_keep_previous
[app3.exe]
CustomMask=0x00FF
CustomMask=
";
        let cfg = parse_ini(ini);
        assert!(!cfg.global.silent);
        assert!(cfg.global.skip_unchanged);
        assert_eq!(cfg.global.theme, ThemeMode::System);
        assert_eq!(cfg.global.language, Lang::Zh);
        assert_eq!(cfg.global.interval_sec, 5);
        assert!(cfg.presets[0].flags.custom_mask.is_none());
        assert!(cfg.presets[1].flags.custom_mask.is_none());
        assert!(cfg.presets[2].flags.custom_mask.is_none());
        assert_eq!(cfg.rules.len(), 3);
        let app = cfg.find_rule("app.exe").unwrap();
        assert!(app.flags.ccd0);
        assert!(app.flags.custom_mask.is_none());
        let app2 = cfg.find_rule("app2.exe").unwrap();
        assert_eq!(
            app2.flags.custom_mask,
            Some(GroupMask {
                group: 0,
                mask: 0x00FF,
            })
        );
        let app3 = cfg.find_rule("app3.exe").unwrap();
        assert!(app3.flags.custom_mask.is_none());
    }

    #[test]
    fn upsert_rule_and_serialize_reject_invalid_names() {
        let mut cfg = Config::default();
        for bad in [
            "explorer",
            "mygame",
            "Global",
            "Presets",
            "bad[1].exe",
            "bad].exe",
            "bad\r.exe",
            "bad\n.exe",
            "game.exe\r",
            "game.exe\n",
            "bad\0.exe",
            "\tgame.exe",
        ] {
            assert!(
                cfg.upsert_rule(bad, RuleFlags::default()).is_err(),
                "expected upsert_rule to reject {bad:?}"
            );
        }

        cfg.upsert_rule("  Valid Game.exe  ", RuleFlags { ccd1: true, ..Default::default() })
            .expect("accept trimmed .exe rule");
        // Directly injected invalid rules must also be skipped on serialize.
        cfg.rules.push(ProcessRule {
            name: "injected_no_ext".to_string(),
            flags: RuleFlags::default(),
        });
        cfg.rules.push(ProcessRule {
            name: "bad].exe".to_string(),
            flags: RuleFlags::default(),
        });

        let out = cfg.serialize_ini();
        assert!(!out.contains("[injected_no_ext]"));
        assert!(!out.contains("[bad].exe]"));

        let reloaded = parse_ini(&out);
        assert_eq!(reloaded.rules.len(), 1);
        assert_eq!(reloaded.rules[0].name, "Valid Game.exe");
        assert!(reloaded.rules[0].flags.ccd1);
        assert!(reloaded.unknown_sections.is_empty());
    }

    #[test]
    fn save_atomic_and_load_error_paths() {
        // Empty path fails with InvalidInput.
        let err = save_atomic(Path::new(""), &Config::default())
            .expect_err("empty path must fail");
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);

        let dir = TempDirGuard::new("io_errors");

        // Loading a directory path is a non-NotFound error and must return Err.
        assert!(load_from_path(dir.path()).is_err());

        // First write to nonexistent file succeeds without leaving .tmp.
        let fresh_path = dir.path().join("fresh.ini");
        let fresh_tmp = dir.path().join("fresh.ini.tmp");
        let mut cfg = Config::default();
        cfg.global.silent = true;
        cfg.upsert_rule("first.exe", RuleFlags { ccd0: true, ..Default::default() })
            .unwrap();
        save_atomic(&fresh_path, &cfg).expect("first write should succeed");
        assert!(!fresh_tmp.exists());
        let reloaded = load_from_path(&fresh_path).expect("reload fresh file");
        assert!(reloaded.global.silent);
        assert!(reloaded.find_rule("first.exe").unwrap().flags.ccd0);

        // Read-only target fails, preserves original bytes, and leaves no .tmp.
        let ro_path = dir.path().join("readonly.ini");
        let ro_tmp = dir.path().join("readonly.ini.tmp");
        let original = b"original-sentinel";
        std::fs::write(&ro_path, original).expect("write sentinel");
        let mut perms = std::fs::metadata(&ro_path).expect("metadata").permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&ro_path, perms).expect("set readonly");

        let ro_res = save_atomic(&ro_path, &cfg);
        assert!(ro_res.is_err(), "save_atomic must fail on read-only target");
        assert_eq!(std::fs::read(&ro_path).expect("read sentinel"), original);
        assert!(!ro_tmp.exists(), ".tmp must be cleaned up after failure");

        let mut perms = std::fs::metadata(&ro_path).expect("metadata").permissions();
        perms.set_readonly(false);
        std::fs::set_permissions(&ro_path, perms).expect("clear readonly for cleanup");

        // Directory target fails, keeps directory intact, and leaves no .tmp.
        let target_dir = dir.path().join("dir_target.ini");
        let target_dir_tmp = dir.path().join("dir_target.ini.tmp");
        std::fs::create_dir(&target_dir).expect("create target dir");
        assert!(save_atomic(&target_dir, &cfg).is_err());
        assert!(target_dir.is_dir());
        assert!(!target_dir_tmp.exists());
    }

    #[test]
    fn merge_rules_appends_and_overwrites_case_insensitively() {
        let mut cfg = Config::default();
        cfg.global.silent = true;
        cfg.presets[0].name = "Gaming".to_string();
        cfg.upsert_rule(
            "existing.exe",
            RuleFlags {
                ccd0: true,
                ..Default::default()
            },
        )
        .unwrap();
        cfg.upsert_rule(
            "keep.exe",
            RuleFlags {
                smt: true,
                ..Default::default()
            },
        )
        .unwrap();

        let incoming = vec![
            ProcessRule {
                name: "EXISTING.EXE".to_string(),
                flags: RuleFlags {
                    ccd1: true,
                    priority: Priority::High,
                    ..Default::default()
                },
            },
            ProcessRule {
                name: "brandnew.exe".to_string(),
                flags: RuleFlags {
                    core0: false,
                    ccd1: true,
                    ..Default::default()
                },
            },
        ];

        let stats = cfg.merge_rules(&incoming, 1, false);
        assert_eq!(
            stats,
            ImportStats {
                added: 1,
                updated: 1,
                total: 3,
                skipped_blocked: 1,
            }
        );
        assert!(cfg.global.silent);
        assert_eq!(cfg.presets[0].name, "Gaming");
        assert!(cfg.find_rule("keep.exe").unwrap().flags.smt);
        assert!(cfg.find_rule("existing.exe").unwrap().flags.ccd1);
        assert_eq!(
            cfg.find_rule("existing.exe").unwrap().flags.priority,
            Priority::High
        );
        assert!(cfg.find_rule("brandnew.exe").is_some());
    }

    #[test]
    fn merge_rules_replace_all_clears_existing_and_preserves_global() {
        let mut cfg = Config::default();
        cfg.global.interval_sec = 5;
        cfg.global.theme = ThemeMode::Light;
        cfg.presets[1].name = "Work".to_string();
        cfg.upsert_rule("old.exe", RuleFlags::default()).unwrap();

        let incoming = vec![
            ProcessRule {
                name: "new1.exe".to_string(),
                flags: RuleFlags {
                    ccd0: true,
                    ..Default::default()
                },
            },
            ProcessRule {
                name: "NEW1.EXE".to_string(),
                flags: RuleFlags {
                    ccd1: true,
                    ..Default::default()
                },
            },
        ];

        let stats = cfg.merge_rules(&incoming, 0, true);
        assert_eq!(
            stats,
            ImportStats {
                added: 1,
                updated: 1,
                total: 1,
                skipped_blocked: 0,
            }
        );
        assert_eq!(cfg.global.interval_sec, 5);
        assert_eq!(cfg.global.theme, ThemeMode::Light);
        assert_eq!(cfg.presets[1].name, "Work");
        assert!(cfg.find_rule("old.exe").is_none());
        assert!(cfg.find_rule("new1.exe").unwrap().flags.ccd1);
    }

    #[test]
    fn merge_rules_skips_blocked_and_invalid_names() {
        let mut cfg = Config::default();
        let incoming = vec![
            ProcessRule {
                name: "explorer.exe".to_string(),
                flags: RuleFlags::default(),
            },
            ProcessRule {
                name: "Global".to_string(),
                flags: RuleFlags::default(),
            },
            ProcessRule {
                name: "noext".to_string(),
                flags: RuleFlags::default(),
            },
            ProcessRule {
                name: "bad].exe".to_string(),
                flags: RuleFlags::default(),
            },
            ProcessRule {
                name: "  ok.exe  ".to_string(),
                flags: RuleFlags {
                    ccd1: true,
                    ..Default::default()
                },
            },
        ];

        let stats = cfg.merge_rules(&incoming, 2, false);
        assert_eq!(
            stats,
            ImportStats {
                added: 1,
                updated: 0,
                total: 1,
                skipped_blocked: 6,
            }
        );
        assert_eq!(cfg.rules[0].name, "ok.exe");
        assert!(cfg.find_rule("explorer.exe").is_none());
    }

    #[test]
    fn load_strict_from_path_rejects_missing_dir_and_oversize() {
        let dir = TempDirGuard::new("strict_load");
        let missing = dir.path().join("missing.ini");
        assert!(load_strict_from_path(&missing, MAX_IMPORT_BYTES).is_err());
        assert!(load_strict_from_path(dir.path(), MAX_IMPORT_BYTES).is_err());

        let small = dir.path().join("small.ini");
        let mut cfg = Config::default();
        cfg.upsert_rule("game.exe", RuleFlags { ccd1: true, ..Default::default() })
            .unwrap();
        save_atomic(&small, &cfg).unwrap();
        let loaded = load_strict_from_path(&small, 4096).expect("valid file loads");
        assert!(loaded.find_rule("game.exe").is_some());

        let over = dir.path().join("over.ini");
        std::fs::write(&over, vec![b'a'; 128]).unwrap();
        let err = load_strict_from_path(&over, 64).expect_err("oversized file must fail");
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    }
}
