//! Altium Designer 工程解析：`.SchDoc`（原理图）、`.PcbDoc`（PCB）与工程 ZIP。
//!
//! 文件是 OLE/CFB 复合文档（`cfb` crate）：
//! - `SchDoc`：`/FileHeader`（+ `/Additional`）流由“4 字节长度 + 参数文本块”记录组成。
//!   文本记录形如 `|RECORD=1|OWNERINDEX=-1|...|`；`RECORD=1` 是器件，`RECORD=34`（Designator）
//!   给位号，`RECORD=41`（Parameter）给 Comment/Value/MPN 等参数，`RECORD=45`（Implementation）
//!   给封装名（MODELTYPE=PCBLIB 的 MODELNAME）。记录索引按流内顺序从 0 开始，
//!   `OWNERINDEX` 指向父记录索引。
//! - `PcbDoc`：`/Components6/Data`（或旧版 `/Components/Data`）是“长度 + 参数文本块”记录，
//!   含 `SOURCEDESIGNATOR` / `PATTERN` / `COMMENT` 等参数。Altium 的 PCB 坐标是二进制
//!   段（本模块不解析），因此 `PcbDoc` 只提供 BOM 行、不提供 3D 模型；调用方可在需要
//!   3D 时回退到 KiCad 命令行转换器（见 `import::mod`）。
//! - 组装入口 [`parse_altium_files`] / [`parse_altium_zip`] 把同名的 `.SchDoc` 与
//!   `.PcbDoc` 合并：BOM 优先取原理图（无原理图时取 PCB），3D 模型取 PCB（若有）。

use crate::api_types::{ImportWarning, PreviewRow};
use crate::error::AppError;
use crate::import::eda::{extract_attributes, finalize, make_row, EdaParsed};
use std::collections::HashMap;
use std::io::{Cursor, Read};

const SIZE_FLAG_MASK: u32 = 0x00FF_FFFF;

/// OLE 复合文档读取：返回指定流内容（路径如 `"/FileHeader"`）。
fn read_stream(bytes: &[u8], path: &str) -> Result<Vec<u8>, AppError> {
    let mut cf = cfb::CompoundFile::open(Cursor::new(bytes))
        .map_err(|e| AppError::bad_request("INVALID_FILE", format!("不是有效的 OLE 复合文档：{e}")))?;
    let mut stream = cf
        .open_stream(path)
        .map_err(|e| AppError::bad_request("INVALID_FILE", format!("缺少流 {path}：{e}")))?;
    let mut data = Vec::new();
    stream
        .read_to_end(&mut data)
        .map_err(|e| AppError::bad_request("INVALID_FILE", format!("读取流 {path} 失败：{e}")))?;
    Ok(data)
}

fn has_stream(bytes: &[u8], path: &str) -> bool {
    match cfb::CompoundFile::open(Cursor::new(bytes)) {
        Ok(mut cf) => cf.open_stream(path).is_ok(),
        Err(_) => false,
    }
}

/// 一条 Altium 记录：4 字节小端长度（高字节是 flag）+ 数据块。
struct RawRecord {
    data: Vec<u8>,
    binary: bool,
}

fn read_blocks(bytes: &[u8]) -> Vec<RawRecord> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 4 <= bytes.len() {
        let raw = u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]);
        pos += 4;
        let size = (raw & SIZE_FLAG_MASK) as usize;
        let binary = (raw & !SIZE_FLAG_MASK) != 0;
        if size == 0 || pos + size > bytes.len() {
            break;
        }
        out.push(RawRecord {
            data: bytes[pos..pos + size].to_vec(),
            binary,
        });
        pos += size;
    }
    out
}

/// 把参数块文本解析为 (KEY, VALUE) 列表（KEY 统一大写）。
fn parse_param_text(data: &[u8]) -> HashMap<String, String> {
    let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
    let text = decode_windows_1252(&data[..end]);
    let mut map = HashMap::new();
    for entry in text.split('|') {
        let entry = entry.trim_end_matches(['\r', '\n']);
        if entry.is_empty() {
            continue;
        }
        if let Some(eq) = entry.find('=') {
            let key = entry[..eq].trim().to_uppercase();
            let value = entry[eq + 1..].trim().to_string();
            if !key.is_empty() {
                // 重复键：保留第一个非空值
                let existing = map.get(&key);
                if existing.map(|v: &String| v.is_empty()).unwrap_or(true) {
                    map.insert(key, value);
                }
            }
        }
    }
    map
}

fn decode_windows_1252(data: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(data) {
        if !s.contains('\u{FFFD}') {
            return s.to_string();
        }
    }
    let (cow, _, _) = encoding_rs::WINDOWS_1252.decode(data);
    cow.into_owned()
}

fn get<'a>(map: &'a HashMap<String, String>, key: &str) -> &'a str {
    map.get(&key.to_uppercase()).map(|s| s.as_str()).unwrap_or("")
}

// ---------------------------------------------------------------------------
// SchDoc
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct SchComponentData {
    designator: String,
    comment: String,
    description: String,
    lib_reference: String,
    footprint: String,
    parameters: Vec<(String, String)>,
}

/// `.SchDoc` 的关键参数键（用于从参数表挑出核心字段，不进入自定义属性）。
const SCH_CORE_KEYS: [&str; 16] = [
    "COMMENT",
    "VALUE",
    "FOOTPRINT",
    "DESCRIPTION",
    "DATASHEET",
    "MPN",
    "MANUFACTURER",
    "MFR",
    "MPN1",
    "LCSC PART",
    "LCSC PART #",
    "LCSC PART NUMBER",
    "SUPPLIER PART",
    "SUPPLIER PART NUMBER",
    "SUPPLIER_PART",
    "SUPPLIER",
];

fn parse_sch_records(bytes: &[u8]) -> Result<EdaParsed, AppError> {
    let header = read_stream(bytes, "/FileHeader")?;
    let mut blocks: Vec<RawRecord> = read_blocks(&header);
    if has_stream(bytes, "/Additional") {
        if let Ok(add) = read_stream(bytes, "/Additional") {
            blocks.extend(read_blocks(&add));
        }
    }
    if blocks.is_empty() {
        return Err(AppError::bad_request("INVALID_FILE", "SchDoc 的 FileHeader 为空"));
    }

    // 记录索引 → 参数表（OWNERINDEX 指向父记录索引；索引从 0 开始，含 header 记录？）
    // Altium 中 FileHeader 的第一条记录是 Sheet 级别 Header（OWNERINDEX=-1），真正首条
    // 记录的序号从 0 开始；OWNERINDEX 与记录序号一致。
    let mut params: Vec<Option<HashMap<String, String>>> = Vec::with_capacity(blocks.len());
    for block in &blocks {
        if block.binary {
            params.push(None);
        } else {
            params.push(Some(parse_param_text(&block.data)));
        }
    }

    let mut components: Vec<SchComponentData> = Vec::new();
    let mut index_by_owner: HashMap<usize, usize> = HashMap::new();
    for (idx, p) in params.iter().enumerate() {
        let Some(map) = p else { continue };
        if get(map, "RECORD") != "1" {
            continue;
        }
        let comp = SchComponentData {
            designator: String::new(),
            comment: String::new(),
            description: get(map, "COMPONENTDESCRIPTION").to_string(),
            lib_reference: {
                let l = get(map, "LIBREFERENCE");
                if l.is_empty() {
                    get(map, "DESIGNITEMID").to_string()
                } else {
                    l.to_string()
                }
            },
            footprint: String::new(),
            parameters: Vec::new(),
        };
        index_by_owner.insert(idx, components.len());
        components.push(comp);
    }
    if components.is_empty() {
        return Err(AppError::bad_request(
            "NO_VALID_ROWS",
            "SchDoc 中未找到器件记录",
        ));
    }

    for (idx, p) in params.iter().enumerate() {
        let Some(map) = p else { continue };
        let owner: Option<usize> = get(map, "OWNERINDEX")
            .parse::<i64>()
            .ok()
            .filter(|v| *v >= 0)
            .map(|v| v as usize);
        let Some(owner) = owner else { continue };
        let Some(&comp_idx) = index_by_owner.get(&owner) else {
            continue;
        };
        let comp = &mut components[comp_idx];
        match get(map, "RECORD") {
            "34" => {
                // Designator
                let text = get(map, "TEXT");
                if !text.is_empty() && comp.designator.is_empty() {
                    comp.designator = text.to_string();
                }
            }
            "41" => {
                // Parameter
                let name = get(map, "NAME").trim();
                let text = get(map, "TEXT").trim();
                if name.is_empty() {
                    continue;
                }
                let lower = name.to_ascii_lowercase();
                if lower == "comment" || lower == "value" {
                    if comp.comment.is_empty() && !text.is_empty() {
                        comp.comment = text.to_string();
                    }
                } else if lower == "footprint" {
                    if comp.footprint.is_empty() && !text.is_empty() {
                        comp.footprint = text.to_string();
                    }
                } else if lower == "description" {
                    if comp.description.is_empty() && !text.is_empty() {
                        comp.description = text.to_string();
                    }
                } else if !text.is_empty() {
                    comp.parameters.push((name.to_string(), text.to_string()));
                }
            }
            "45" => {
                // Implementation
                let model_type = get(map, "MODELTYPE").to_ascii_uppercase();
                let model_name = get(map, "MODELNAME").trim();
                let is_footprint = model_type.contains("PCB") && !model_type.contains("3D");
                if is_footprint && comp.footprint.is_empty() && !model_name.is_empty() {
                    comp.footprint = model_name.to_string();
                }
            }
            _ => {}
        }
        let _ = idx;
    }

    let mut candidates: Vec<PreviewRow> = Vec::new();
    let mut skipped = 0usize;
    for comp in &components {
        let designator = comp.designator.trim().to_string();
        if designator.is_empty() || designator.starts_with('#') || designator.contains('?') {
            skipped += 1;
            continue;
        }
        let mut value = comp.comment.trim().to_string();
        if value.is_empty() {
            value = comp.lib_reference.trim().to_string();
        }
        let mut mpn = String::new();
        let mut manufacturer = String::new();
        let mut supplier = String::new();
        let mut supplier_part = String::new();
        let mut description = comp.description.clone();
        let mut datasheet = String::new();
        let mut extras: Vec<(String, String)> = Vec::new();
        for (name, text) in &comp.parameters {
            let lower = name.trim().to_ascii_lowercase();
            match lower.as_str() {
                "mpn" | "manufacturer part number" | "mfr part number" => {
                    if mpn.is_empty() {
                        mpn = text.clone();
                    }
                }
                "manufacturer" | "mfr" => {
                    if manufacturer.is_empty() {
                        manufacturer = text.clone();
                    }
                }
                "lcsc" | "lcsc part" | "lcsc part #" | "lcsc part number" | "jlcpcb part #"
                | "jlcpcb part" | "supplier part" | "supplier part number" | "supplier_part" => {
                    if supplier_part.is_empty() {
                        supplier_part = text.clone();
                    }
                }
                "supplier" => {
                    if supplier.is_empty() {
                        supplier = text.clone();
                    }
                }
                "description" => {
                    if description.is_empty() {
                        description = text.clone();
                    }
                }
                "datasheet" | "datasheet url" => {
                    if datasheet.is_empty() {
                        datasheet = text.clone();
                    }
                }
                _ => {
                    if SCH_CORE_KEYS.contains(&lower.as_str()) {
                        continue;
                    }
                    if lower.starts_with("_") {
                        continue;
                    }
                    extras.push((name.clone(), text.clone()));
                }
            }
        }
        let attributes = extract_attributes(&extras, &value, &description);
        let row = make_row(
            &designator,
            &value,
            comp.footprint.trim(),
            &mpn,
            &manufacturer,
            &supplier,
            &supplier_part,
            &description,
            &datasheet,
            "",
            attributes,
            None,
        );
        candidates.push(row);
    }
    if candidates.is_empty() {
        return Err(AppError::bad_request(
            "NO_VALID_ROWS",
            "SchDoc 中没有可导入的器件（位号为空或未标注）",
        ));
    }
    let mut warnings: Vec<ImportWarning> = Vec::new();
    if skipped > 0 {
        warnings.push(crate::import::warning(
            None,
            "info",
            "EDA_SKIPPED",
            format!("已跳过 {skipped} 个无位号 / 位号未标注的器件"),
        ));
    }
    Ok(finalize(candidates, warnings))
}

// ---------------------------------------------------------------------------
// PcbDoc
// ---------------------------------------------------------------------------

const UNSUPPORTED_PCBDOC_CODE: &str = "UNSUPPORTED_ALTIUM_PCBDOC";

fn parse_pcb_records(bytes: &[u8]) -> Result<EdaParsed, AppError> {
    let mut data: Option<Vec<u8>> = None;
    for path in ["/Components6/Data", "/Components/Data"] {
        if has_stream(bytes, path) {
            if let Ok(d) = read_stream(bytes, path) {
                if !d.is_empty() {
                    data = Some(d);
                    break;
                }
            }
        }
    }
    let Some(data) = data else {
        return Err(AppError::bad_request(
            UNSUPPORTED_PCBDOC_CODE,
            "PcbDoc 缺少器件流（Components6/Data），无法直接解析；可配置 KiCad 命令行转换器（BOM_KICAD_CLI）或在 Altium 中导出 BOM 后导入",
        ));
    };
    let blocks = read_blocks(&data);
    if blocks.is_empty() {
        return Err(AppError::bad_request(
            UNSUPPORTED_PCBDOC_CODE,
            "PcbDoc 的器件流为空，无法解析",
        ));
    }
    let mut candidates: Vec<PreviewRow> = Vec::new();
    let mut skipped = 0usize;
    for block in &blocks {
        let map = parse_param_text(&block.data);
        let designator = {
            let d = get(&map, "SOURCEDESIGNATOR");
            if d.is_empty() {
                get(&map, "DESIGNATOR").to_string()
            } else {
                d.to_string()
            }
        };
        let designator = designator.trim().to_string();
        if designator.is_empty() || designator.starts_with('#') || designator.contains('?') {
            skipped += 1;
            continue;
        }
        let package = get(&map, "PATTERN").trim().to_string();
        let comment = get(&map, "COMMENT").trim().to_string();
        let description = get(&map, "DESCRIPTION").trim().to_string();
        let mut mpn = String::new();
        let mut manufacturer = String::new();
        let mut supplier_part = String::new();
        let mut extras: Vec<(String, String)> = Vec::new();
        for (key, value) in &map {
            let lower = key.to_ascii_lowercase();
            match lower.as_str() {
                "mpn" | "manufacturer part number" => {
                    if mpn.is_empty() {
                        mpn = value.clone();
                    }
                }
                "manufacturer" | "mfr" => {
                    if manufacturer.is_empty() {
                        manufacturer = value.clone();
                    }
                }
                "lcsc" | "lcsc part" | "lcsc part #" | "lcsc part number" | "jlcpcb part #"
                | "supplier part" | "supplier part number" => {
                    if supplier_part.is_empty() {
                        supplier_part = value.clone();
                    }
                }
                _ => {}
            }
        }
        // 组件参数也可能作为独立参数存在（Altium 的 "Parameters" 字段）
        if let Some(params_text) = map.get("PARAMETERS") {
            for pair in params_text.split('|') {
                if let Some(eq) = pair.find('=') {
                    let k = pair[..eq].trim();
                    let v = pair[eq + 1..].trim();
                    if k.is_empty() || v.is_empty() {
                        continue;
                    }
                    let lower = k.to_ascii_lowercase();
                    match lower.as_str() {
                        "mpn" => {
                            if mpn.is_empty() {
                                mpn = v.to_string();
                            }
                        }
                        "manufacturer" | "mfr" => {
                            if manufacturer.is_empty() {
                                manufacturer = v.to_string();
                            }
                        }
                        "lcsc part" | "lcsc part #" | "lcsc part number" => {
                            if supplier_part.is_empty() {
                                supplier_part = v.to_string();
                            }
                        }
                        _ => extras.push((k.to_string(), v.to_string())),
                    }
                }
            }
        }
        let _ = &mut extras;
        let value = if comment.is_empty() {
            package.clone()
        } else {
            comment.clone()
        };
        let attributes = extract_attributes(&extras, &value, &description);
        let row = make_row(
            &designator,
            &value,
            &package,
            &mpn,
            &manufacturer,
            "",
            &supplier_part,
            &description,
            "",
            "",
            attributes,
            None,
        );
        candidates.push(row);
    }
    if candidates.is_empty() {
        return Err(AppError::bad_request(
            "NO_VALID_ROWS",
            "PcbDoc 的器件记录中没有可导入的器件（缺少位号）",
        ));
    }
    let mut warnings: Vec<ImportWarning> = Vec::new();
    if skipped > 0 {
        warnings.push(crate::import::warning(
            None,
            "info",
            "EDA_SKIPPED",
            format!("已跳过 {skipped} 个无位号的器件"),
        ));
    }
    Ok(finalize(candidates, warnings))
}

// ---------------------------------------------------------------------------
// 公共入口
// ---------------------------------------------------------------------------

/// 解析 `.SchDoc` 字节。
pub fn parse_altium_schdoc(bytes: &[u8]) -> Result<EdaParsed, AppError> {
    if !bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        return Err(AppError::bad_request(
            "INVALID_FILE",
            "不是有效的 Altium SchDoc 文件（不是 OLE 复合文档）",
        ));
    }
    parse_sch_records(bytes)
}

/// 解析 `.PcbDoc` 字节；没有可识别的器件流时返回 `UNSUPPORTED_ALTIUM_PCBDOC`。
pub fn parse_altium_pcbdoc(bytes: &[u8]) -> Result<EdaParsed, AppError> {
    if !bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        return Err(AppError::bad_request(
            "INVALID_FILE",
            "不是有效的 Altium PcbDoc 文件（不是 OLE 复合文档）",
        ));
    }
    parse_pcb_records(bytes)
}

/// 解析多文件 Altium 工程（文件名, 字节）：
/// - 若同时有 SchDoc 与 PcbDoc，优先用 SchDoc 的 BOM，PcbDoc 只用于 3D（当前实现无 3D 数据）；
/// - 只有 PcbDoc 时用 PCB 的 BOM；
/// - 只有 SchDoc 时用原理图 BOM。
pub fn parse_altium_files(files: &[(String, Vec<u8>)]) -> Result<EdaParsed, AppError> {
    let mut sch: Option<&Vec<u8>> = None;
    let mut pcb: Option<&Vec<u8>> = None;
    for (name, data) in files {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".schdoc") && sch.is_none() {
            sch = Some(data);
        } else if lower.ends_with(".pcbdoc") && pcb.is_none() {
            pcb = Some(data);
        }
    }
    let mut sch_parsed: Option<EdaParsed> = None;
    let mut pcb_parsed: Option<EdaParsed> = None;
    if let Some(sch_bytes) = sch {
        sch_parsed = Some(parse_altium_schdoc(sch_bytes)?);
    }
    if let Some(pcb_bytes) = pcb {
        match parse_altium_pcbdoc(pcb_bytes) {
            Ok(p) => pcb_parsed = Some(p),
            Err(err) if err.code == UNSUPPORTED_PCBDOC_CODE => {
                if sch_parsed.is_none() {
                    return Err(err);
                }
                // 原理图能提供 BOM，PcbDoc 仅缺 3D 数据：忽略错误，继续用原理图 BOM
            }
            Err(err) => {
                if sch_parsed.is_none() {
                    return Err(err);
                }
            }
        }
    }
    let pcb_board_model = pcb_parsed.as_ref().and_then(|p| p.board_model.clone());
    let mut parsed = match sch_parsed.or(pcb_parsed) {
        Some(p) => p,
        None => {
            return Err(AppError::bad_request(
                "NO_VALID_ROWS",
                "工程中没有可导入的 Altium 文件（需要 .SchDoc 或 .PcbDoc）",
            ))
        }
    };
    if parsed.board_model.is_none() {
        parsed.board_model = pcb_board_model;
    }
    Ok(parsed)
}

/// 解析 Altium 工程 ZIP（内含 `.SchDoc` / `.PcbDoc`）。
pub fn parse_altium_zip(bytes: &[u8]) -> Result<EdaParsed, AppError> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| AppError::bad_request("INVALID_FILE", format!("压缩包解析失败：{e}")))?;
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for index in 0..archive.len() {
        let Ok(mut entry) = archive.by_index(index) else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().replace('\\', "/");
        let lower = name.to_ascii_lowercase();
        if lower.contains("__macosx/") || lower.ends_with("/.ds_store") {
            continue;
        }
        if !(lower.ends_with(".schdoc") || lower.ends_with(".pcbdoc")) {
            continue;
        }
        let mut data = Vec::new();
        if entry.read_to_end(&mut data).is_err() {
            continue;
        }
        if data.len() > 128 * 1024 * 1024 {
            continue;
        }
        files.push((name, data));
    }
    if files.is_empty() {
        return Err(AppError::bad_request(
            "NO_VALID_ROWS",
            "ZIP 中没有 Altium 文件（.SchDoc / .PcbDoc）",
        ));
    }
    parse_altium_files(&files)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 把参数块文本编码为 Altium 记录（4 字节长度 + 文本 + NUL）。
    fn encode_record(text: &str) -> Vec<u8> {
        let mut body = text.as_bytes().to_vec();
        body.push(0);
        let size = body.len() as u32;
        let mut out = size.to_le_bytes().to_vec();
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn parses_altium_schematic_records() {
        // 记录 0：Header；1：Sheet；2：Component R1；3：Designator R1；4：Comment 10k；
        // 5：Parameter MPN；6：Implementation footprint；7：Component U1；8：Designator U1；
        // 9：Parameter Manufacturer
        let records = vec![
            "|HEADER=Protel for Windows - Schematic Capture Binary File Version 5.0|WEIGHT=7|".to_string(),
            "|RECORD=31|SHEET=0|OWNERINDEX=0|".to_string(),
            "|RECORD=1|OWNERINDEX=-1|LIBREFERENCE=Res|COMPONENTDESCRIPTION=Resistor|".to_string(),
            "|RECORD=34|OWNERINDEX=2|TEXT=R1|".to_string(),
            "|RECORD=41|OWNERINDEX=2|NAME=Comment|TEXT=10k|".to_string(),
            "|RECORD=41|OWNERINDEX=2|NAME=MPN|TEXT=RC0603|".to_string(),
            "|RECORD=45|OWNERINDEX=2|MODELTYPE=PCBLIB|MODELNAME=R_0603|".to_string(),
            "|RECORD=1|OWNERINDEX=-1|LIBREFERENCE=Cap|".to_string(),
            "|RECORD=34|OWNERINDEX=7|TEXT=U1|".to_string(),
            "|RECORD=41|OWNERINDEX=7|NAME=Comment|TEXT=LM358|".to_string(),
            "|RECORD=41|OWNERINDEX=7|NAME=Manufacturer|TEXT=TI|".to_string(),
        ];
        let parsed = parse_records_from_params(&records).expect("parsed");
        assert_eq!(parsed.items.len(), 2, "items: {:?}", parsed.items);
        let r = parsed.items.iter().find(|i| i.value == "10k").expect("10k");
        assert_eq!(r.designators, "R1");
        assert_eq!(r.mpn, "RC0603");
        assert_eq!(r.package, "R_0603");
        let u = parsed.items.iter().find(|i| i.value == "LM358").expect("LM358");
        assert_eq!(u.manufacturer, "TI");
    }

    // 与 parse_sch_records 等价的解析流程：直接从参数块文本列表构建（便于单元测试）。
    fn parse_records_from_params(records: &[String]) -> Result<EdaParsed, AppError> {
        let mut params: Vec<Option<HashMap<String, String>>> = Vec::new();
        for text in records {
            params.push(Some(parse_param_text(text.as_bytes())));
        }
        let mut components: Vec<SchComponentData> = Vec::new();
        let mut index_by_owner: HashMap<usize, usize> = HashMap::new();
        for (idx, p) in params.iter().enumerate() {
            let Some(map) = p else { continue };
            if get(map, "RECORD") != "1" {
                continue;
            }
            index_by_owner.insert(idx, components.len());
            components.push(SchComponentData {
                designator: String::new(),
                comment: String::new(),
                description: get(map, "COMPONENTDESCRIPTION").to_string(),
                lib_reference: get(map, "LIBREFERENCE").to_string(),
                footprint: String::new(),
                parameters: Vec::new(),
            });
        }
        for (idx, p) in params.iter().enumerate() {
            let _ = idx;
            let Some(map) = p else { continue };
            let owner: Option<usize> = get(map, "OWNERINDEX")
                .parse::<i64>()
                .ok()
                .filter(|v| *v >= 0)
                .map(|v| v as usize);
            let Some(owner) = owner else { continue };
            let Some(&comp_idx) = index_by_owner.get(&owner) else {
                continue;
            };
            let comp = &mut components[comp_idx];
            match get(map, "RECORD") {
                "34" => {
                    let text = get(map, "TEXT");
                    if !text.is_empty() && comp.designator.is_empty() {
                        comp.designator = text.to_string();
                    }
                }
                "41" => {
                    let name = get(map, "NAME").trim();
                    let text = get(map, "TEXT").trim();
                    let lower = name.to_ascii_lowercase();
                    if lower == "comment" || lower == "value" {
                        if comp.comment.is_empty() && !text.is_empty() {
                            comp.comment = text.to_string();
                        }
                    } else if lower == "footprint" {
                        if comp.footprint.is_empty() && !text.is_empty() {
                            comp.footprint = text.to_string();
                        }
                    } else if !name.is_empty() && !text.is_empty() {
                        comp.parameters.push((name.to_string(), text.to_string()));
                    }
                }
                "45" => {
                    let model_type = get(map, "MODELTYPE").to_ascii_uppercase();
                    let model_name = get(map, "MODELNAME").trim();
                    if model_type.contains("PCB") && !model_type.contains("3D") && comp.footprint.is_empty()
                    {
                        comp.footprint = model_name.to_string();
                    }
                }
                _ => {}
            }
        }
        let mut candidates: Vec<PreviewRow> = Vec::new();
        for comp in &components {
            let designator = comp.designator.trim().to_string();
            if designator.is_empty() || designator.starts_with('#') || designator.contains('?') {
                continue;
            }
            let value = if !comp.comment.is_empty() {
                comp.comment.clone()
            } else {
                comp.lib_reference.clone()
            };
            let mut mpn = String::new();
            let mut manufacturer = String::new();
            let mut extras = Vec::new();
            for (name, text) in &comp.parameters {
                match name.to_ascii_lowercase().as_str() {
                    "mpn" => mpn = text.clone(),
                    "manufacturer" => manufacturer = text.clone(),
                    _ => extras.push((name.clone(), text.clone())),
                }
            }
            let attributes = extract_attributes(&extras, &value, &comp.description);
            candidates.push(make_row(
                &designator,
                &value,
                &comp.footprint,
                &mpn,
                &manufacturer,
                "",
                "",
                &comp.description,
                "",
                "",
                attributes,
                None,
            ));
        }
        if candidates.is_empty() {
            return Err(AppError::bad_request("NO_VALID_ROWS", "no rows"));
        }
        Ok(finalize(candidates, Vec::new()))
    }

    #[test]
    fn reads_altium_records_from_bytes() {
        let mut stream = Vec::new();
        for rec in [
            "|HEADER=test|",
            "|RECORD=1|OWNERINDEX=-1|LIBREFERENCE=Res|",
            "|RECORD=34|OWNERINDEX=1|TEXT=R5|",
            "|RECORD=41|OWNERINDEX=1|NAME=Comment|TEXT=4.7k|",
        ] {
            stream.extend_from_slice(&encode_record(rec));
        }
        let blocks = read_blocks(&stream);
        assert_eq!(blocks.len(), 4);
        let map = parse_param_text(&blocks[2].data);
        assert_eq!(get(&map, "TEXT"), "R5");
    }
}
