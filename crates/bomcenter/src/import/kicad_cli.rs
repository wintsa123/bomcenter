//! 可选的外部 KiCad 11+ 命令行转换器（`kicad-cli`）。
//!
//! KiCad 的导入器支持 Altium / OrCAD / PADS / DipTrace / CADSTAR / LTspice /
//! Fabmaster / PCAD / EasyEDA 等原理图与 PCB 格式。本模块只负责把任意支持的
//! 文件转成 `.kicad_sch` / `.kicad_pcb`，再交给 [`crate::import::kicad`] 解析。
//!
//! 是否启用由环境变量 `BOM_KICAD_CLI` 或默认路径决定：
//! - `BOM_KICAD_CLI=/path/to/kicad-cli` 显式指定；
//! - `BOM_KICAD_CLI=off` 禁用；
//! - 否则依次尝试 `/opt/kicad/bin/kicad-cli`、`/usr/bin/kicad-cli`、`/usr/local/bin/kicad-cli`
//!   （以及 PATH 中的 `kicad-cli`）。
//!
//! 说明：`kicad-cli` 非 KiCad 11 时可能没有 `pcb import` / `sch import` 子命令，
//! 转换会失败并返回带 stderr 的 `CONVERT_FAILED`。

use crate::error::AppError;
use crate::import::eda::EdaParsed;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const CONVERT_TIMEOUT_SECS: u64 = 120;

/// 在文件系统 / PATH 中查找 kicad-cli；`BOM_KICAD_CLI=off` 或显式路径不存在时返回 None。
pub fn resolve_binary() -> Option<PathBuf> {
    if let Ok(value) = std::env::var("BOM_KICAD_CLI") {
        let trimmed = value.trim();
        if trimmed.eq_ignore_ascii_case("off") || trimmed.eq_ignore_ascii_case("false") {
            return None;
        }
        if !trimmed.is_empty() {
            let path = PathBuf::from(trimmed);
            if path.is_file() {
                return Some(path);
            }
            // 显式指定但不存在：尝试当作 PATH 中的命令名
            if let Some(found) = find_in_path(trimmed) {
                return Some(found);
            }
            return None;
        }
    }
    for candidate in [
        "/opt/kicad/bin/kicad-cli",
        "/usr/bin/kicad-cli",
        "/usr/local/bin/kicad-cli",
    ] {
        let path = PathBuf::from(candidate);
        if path.is_file() {
            return Some(path);
        }
    }
    find_in_path("kicad-cli")
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// 是否已配置可用的 kicad-cli 转换器。
pub fn is_available() -> bool {
    resolve_binary().is_some()
}

/// `kind`：`"pcb"` 或 `"sch"`。
pub fn convert(kind: &str, filename: &str, bytes: &[u8]) -> Result<EdaParsed, AppError> {
    let Some(binary) = resolve_binary() else {
        return Err(AppError::unsupported_media_type(
            "KICAD_CLI_NOT_CONFIGURED",
            "该 EDA 原生格式需要服务器配置 KiCad 命令行转换器（kicad-cli 11+）。请设置环境变量 BOM_KICAD_CLI 指向 kicad-cli（如 /opt/kicad/bin/kicad-cli），或先在原软件中导出 BOM（CSV/Excel）/另存为 KiCad、Eagle 文件后导入",
        ));
    };
    let is_pcb = kind == "pcb";
    let ext = extension_of(filename);
    let input_name = if ext.is_empty() {
        "input.bin".to_string()
    } else {
        format!("input.{ext}")
    };
    let output_name = if is_pcb {
        "output.kicad_pcb"
    } else {
        "output.kicad_sch"
    };
    let dir = std::env::temp_dir().join(format!("bomcenter-kicad-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir)
        .map_err(|e| AppError::internal("create kicad temp dir", e))?;
    let input_path = dir.join(&input_name);
    let output_path = dir.join(output_name);
    let format_hint = format_hint_for(is_pcb, &ext, filename);
    let result = (|| -> Result<EdaParsed, AppError> {
        std::fs::write(&input_path, bytes)
            .map_err(|e| AppError::internal("write kicad input", e))?;
        let args: Vec<String> = if is_pcb {
            vec![
                "pcb".into(),
                "import".into(),
                "--format".into(),
                format_hint.to_string(),
                "--output".into(),
                output_path.to_string_lossy().to_string(),
                input_path.to_string_lossy().to_string(),
            ]
        } else {
            vec![
                "sch".into(),
                "import".into(),
                "--format".into(),
                format_hint.to_string(),
                "--output".into(),
                output_path.to_string_lossy().to_string(),
                input_path.to_string_lossy().to_string(),
            ]
        };
        let output = run_with_timeout(&binary, &args, &dir)?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            let detail = format!(
                "{} {}",
                stdout.trim(),
                stderr.trim()
            );
            let detail: String = detail.trim().chars().take(600).collect();
            return Err(AppError::bad_request(
                "CONVERT_FAILED",
                format!(
                    "KiCad 转换失败（{filename}）：{}",
                    if detail.is_empty() {
                        "kicad-cli 返回非零退出码".to_string()
                    } else {
                        detail
                    }
                ),
            ));
        }
        if !output_path.is_file() {
            return Err(AppError::bad_request(
                "CONVERT_FAILED",
                format!("KiCad 转换未生成输出文件：{filename}"),
            ));
        }
        let output_bytes = std::fs::read(&output_path)
            .map_err(|e| AppError::internal("read kicad output", e))?;
        let text = crate::import::table::decode_text(&output_bytes);
        if is_pcb {
            crate::import::kicad::parse_kicad_pcb(&text)
        } else {
            crate::import::kicad::parse_kicad_sch(&text)
        }
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn extension_of(filename: &str) -> String {
    match filename.rsplit_once('.') {
        Some((_, ext)) if !ext.is_empty() && ext.len() <= 16 => ext
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_lowercase(),
        _ => String::new(),
    }
}

fn run_with_timeout(
    binary: &Path,
    args: &[String],
    cwd: &Path,
) -> Result<std::process::Output, AppError> {
    let mut child = Command::new(binary)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| AppError::internal("spawn kicad-cli", e))?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if started.elapsed() > Duration::from_secs(CONVERT_TIMEOUT_SECS) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(AppError::bad_request(
                        "CONVERT_TIMEOUT",
                        format!("KiCad 转换超时（>{CONVERT_TIMEOUT_SECS}s）"),
                    ));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => {
                let _ = child.kill();
                return Err(AppError::internal("wait kicad-cli", e));
            }
        }
    }
    child
        .wait_with_output()
        .map_err(|e| AppError::internal("collect kicad-cli output", e))
}

/// 按输入文件名/扩展名给出 kicad-cli 的 `--format` 提示值（`auto` 时 kicad-cli 只按
/// 扩展名识别，因此这里把能确定的格式显式传给它）。
fn format_hint_for(is_pcb: bool, ext: &str, _filename: &str) -> &'static str {
    if is_pcb {
        match ext {
            "pcb" | "asc" => "pads",
            // Eagle .brd 已在 import/mod.rs 原生解析；到这里只剩 Allegro .brd，kicad-cli 无对应 importer
            "brd" => "auto",
            "cpa" => "cadstar",
            "fab" => "fabmaster",
            "pcad" => "pcad",
            "sol" => "solidworks",
            "prj" => "easypc",
            "pcb2" => "target3001",
            _ => "auto",
        }
    } else {
        match ext {
            "dsn" => "orcad",
            "sch" => "pads",
            "dch" | "dip" => "diptrace",
            "csa" => "cadstar",
            "ltspice" | "asc_sch" | "asc" => "ltspice",
            "pcad" => "pcad",
            "prj" => "easypc",
            "pcb2" => "target3001",
            _ => "auto",
        }
    }
}

/// 这些扩展名对应的文件可能需要外部转换器；返回 (格式标识, 首选 kind)。
pub fn format_for_extension(ext: &str) -> Option<(&'static str, &'static str)> {
    match ext {
        "dsn" => Some(("orcad_sch", "sch")),
        "brd" => Some(("allegro_brd", "pcb")),
        "pcb" => Some(("pads_pcb", "pcb")),
        "sch" => Some(("pads_sch", "sch")),
        "asc" => Some(("pads_ascii", "pcb")),
        "dch" => Some(("diptrace_sch", "sch")),
        "dip" => Some(("diptrace_pcb", "pcb")),
        "csa" => Some(("cadstar_sch", "sch")),
        "cpa" => Some(("cadstar_pcb", "pcb")),
        "ltspice" => Some(("ltspice_sch", "sch")),
        "asc_sch" => Some(("ltspice_sch", "sch")),
        "pcad" => Some(("pcad_pcb", "pcb")),
        "sol" => Some(("solidworks_pcb", "pcb")),
        "fab" => Some(("fabmaster_pcb", "pcb")),
        "prj" => Some(("easypc_pcb", "pcb")),
        "pcb2" => Some(("target3001_pcb", "pcb")),
        _ => None,
    }
}
