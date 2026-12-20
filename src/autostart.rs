use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use windows::Win32::System::SystemInformation::GetSystemDirectoryW;

pub const TASK_NAME: &str = "Off-CCD_AutoStart";

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn build_query_args() -> Vec<String> {
    vec![
        "/Query".to_string(),
        "/TN".to_string(),
        TASK_NAME.to_string(),
    ]
}

pub fn build_delete_args() -> Vec<String> {
    vec![
        "/Delete".to_string(),
        "/TN".to_string(),
        TASK_NAME.to_string(),
        "/F".to_string(),
    ]
}

pub fn build_create_tr(exe_path: &Path) -> Result<String, String> {
    let s = exe_path
        .to_str()
        .ok_or_else(|| "executable path is not valid UTF-8".to_string())?;
    if s.trim().is_empty() {
        return Err("executable path cannot be empty".to_string());
    }
    if s.chars().any(|c| c.is_control() || c == '"') || s.ends_with('\\') {
        return Err("executable path contains invalid characters".to_string());
    }
    Ok(format!("\"{s}\" /AutoStart"))
}

pub fn build_create_args(exe_path: &Path) -> Result<Vec<String>, String> {
    let tr = build_create_tr(exe_path)?;
    Ok(vec![
        "/Create".to_string(),
        "/TN".to_string(),
        TASK_NAME.to_string(),
        "/TR".to_string(),
        tr,
        "/SC".to_string(),
        "ONLOGON".to_string(),
        "/RL".to_string(),
        "HIGHEST".to_string(),
        "/F".to_string(),
    ])
}

fn schtasks_path() -> Result<PathBuf, String> {
    let mut buf = vec![0u16; 260];
    let len = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    if len == 0 {
        return Err("GetSystemDirectoryW failed".to_string());
    }
    let final_len = if len >= buf.len() {
        buf.resize(len, 0);
        let len2 = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
        if len2 == 0 || len2 >= buf.len() {
            return Err("GetSystemDirectoryW failed after buffer resize".to_string());
        }
        len2
    } else {
        len
    };
    let sys_dir = OsString::from_wide(&buf[..final_len]);
    let path = PathBuf::from(sys_dir).join("schtasks.exe");
    if !path.is_file() {
        return Err(format!("schtasks.exe not found at {}", path.display()));
    }
    Ok(path)
}

fn schtasks_command(args: &[String]) -> Result<Command, String> {
    let exe = schtasks_path()?;
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    Ok(cmd)
}

fn query_task_exists() -> Result<bool, String> {
    let args = build_query_args();
    let status = schtasks_command(&args)?
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("failed to launch schtasks: {e}"))?;
    Ok(status.success())
}

pub fn is_enabled() -> bool {
    query_task_exists().unwrap_or(false)
}

fn run_schtasks(args: &[String]) -> Result<(), String> {
    let output = schtasks_command(args)?
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("failed to launch schtasks: {e}"))?;

    if output.status.success() {
        return Ok(());
    }

    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let detail = if !stderr.is_empty() {
        stderr
    } else {
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    };

    match output.status.code() {
        Some(code) if !detail.is_empty() => Err(format!("schtasks exited with {code}: {detail}")),
        Some(code) => Err(format!("schtasks exited with {code}")),
        None if !detail.is_empty() => Err(format!("schtasks terminated: {detail}")),
        None => Err("schtasks terminated unexpectedly".to_string()),
    }
}

pub fn set_enabled(enable: bool, exe_path: &Path) -> Result<(), String> {
    if enable {
        let args = build_create_args(exe_path)?;
        run_schtasks(&args)
    } else {
        let args = build_delete_args();
        match run_schtasks(&args) {
            Ok(()) => Ok(()),
            Err(delete_err) => match query_task_exists() {
                Ok(false) => Ok(()),
                Ok(true) | Err(_) => Err(delete_err),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_query_and_delete_args_match_schtasks_contract() {
        assert_eq!(
            build_query_args(),
            vec!["/Query", "/TN", "Off-CCD_AutoStart"]
        );
        assert_eq!(
            build_delete_args(),
            vec!["/Delete", "/TN", "Off-CCD_AutoStart", "/F"]
        );
    }

    #[test]
    fn build_create_args_handles_spaces_in_exe_path() {
        let path = Path::new(r"C:\Program Files\Off-CCD\Off-CCD.exe");
        let tr = build_create_tr(path).expect("valid path should succeed");
        assert_eq!(tr, r#""C:\Program Files\Off-CCD\Off-CCD.exe" /AutoStart"#);

        let args = build_create_args(path).expect("valid args should succeed");
        assert_eq!(
            args,
            vec![
                "/Create",
                "/TN",
                "Off-CCD_AutoStart",
                "/TR",
                r#""C:\Program Files\Off-CCD\Off-CCD.exe" /AutoStart"#,
                "/SC",
                "ONLOGON",
                "/RL",
                "HIGHEST",
                "/F",
            ]
        );
    }

    #[test]
    fn build_create_tr_rejects_empty_quotes_controls_and_trailing_backslash() {
        assert!(build_create_tr(Path::new("")).is_err());
        assert!(build_create_tr(Path::new("   ")).is_err());
        assert!(build_create_tr(Path::new(r#"C:\Off"CCD\Off-CCD.exe"#)).is_err());
        assert!(build_create_tr(Path::new("C:\\Off-CCD\\Off-CCD.exe\n")).is_err());
        assert!(build_create_tr(Path::new("C:\\Off-CCD\\Off-CCD.exe\r")).is_err());
        assert!(build_create_tr(Path::new("C:\\Off-CCD\\Off-CCD.exe\t")).is_err());
        assert!(build_create_tr(Path::new("C:\\Off-CCD\\Off-CCD.exe\0")).is_err());
        assert!(build_create_tr(Path::new(r"C:\Off-CCD\")).is_err());
    }

    #[test]
    fn schtasks_path_resolves_to_absolute_system32_executable() {
        let path = schtasks_path().expect("System32\\schtasks.exe should resolve");
        assert!(path.is_absolute());
        assert!(
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("schtasks.exe"))
        );
        assert!(path.is_file());
    }
}
