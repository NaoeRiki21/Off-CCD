use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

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
    if s.chars().any(|c| matches!(c, '\r' | '\n' | '"' | '\0')) {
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

fn schtasks_command(args: &[String]) -> Command {
    let mut cmd = Command::new("schtasks");
    cmd.args(args)
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    cmd
}

pub fn is_enabled() -> bool {
    let args = build_query_args();
    matches!(
        schtasks_command(&args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status(),
        Ok(status) if status.success()
    )
}

fn run_schtasks(args: &[String]) -> Result<(), String> {
    let output = schtasks_command(args)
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
        if !is_enabled() {
            return Ok(());
        }
        let args = build_delete_args();
        run_schtasks(&args)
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
    fn build_create_tr_rejects_empty_quotes_and_newlines() {
        assert!(build_create_tr(Path::new("")).is_err());
        assert!(build_create_tr(Path::new("   ")).is_err());
        assert!(build_create_tr(Path::new(r#"C:\Off"CCD\Off-CCD.exe"#)).is_err());
        assert!(build_create_tr(Path::new("C:\\Off-CCD\\Off-CCD.exe\n")).is_err());
        assert!(build_create_tr(Path::new("C:\\Off-CCD\\Off-CCD.exe\r")).is_err());
    }
}
