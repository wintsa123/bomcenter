//! 导入解析器的纯函数测试（不依赖数据库）：
//! CSV（UTF-8 BOM / 引号 / GBK）、表头别名与映射、属性抽取、XLSX 夹具、
//! 嘉立创记录流与 ZIP 容器、错误码等。

use bomcenter::api_types::ColumnMapping;
use bomcenter::config::Config;
use bomcenter::import::jlc;
use bomcenter::import::staging::{SheetData, TableData};
use bomcenter::import::table::{self, analyze_table};
use bomcenter::import::parse_upload;
use serde_json::json;
use std::path::PathBuf;

fn test_cfg() -> Config {
    Config::for_tests(PathBuf::from("unused-data-dir"), PathBuf::from("unused-web-dir"))
}

fn code_of(err: bomcenter::error::AppError) -> String {
    err.code
}

// ---------------------------------------------------------------------------
// 通用夹具辅助
// ---------------------------------------------------------------------------

fn build_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, data) in files {
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        writer.start_file(*name, options).unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn col_letter(index: usize) -> String {
    let mut n = index + 1;
    let mut out = String::new();
    while n > 0 {
        let rem = (n - 1) % 26;
        out.insert(0, (b'A' + rem as u8) as char);
        n = (n - 1) / 26;
    }
    out
}

/// 构造最小可解析的 XLSX（inlineStr 单元格），用于测试 calamine 读取路径。
fn build_xlsx(sheet_name: &str, rows: &[Vec<&str>]) -> Vec<u8> {
    let mut sheet = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
    );
    for (row_index, row) in rows.iter().enumerate() {
        let row_number = row_index + 1;
        sheet.push_str(&format!("<row r=\"{row_number}\">"));
        for (col_index, value) in row.iter().enumerate() {
            if value.is_empty() {
                continue;
            }
            let reference = format!("{}{}", col_letter(col_index), row_number);
            sheet.push_str(&format!(
                "<c r=\"{reference}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
                xml_escape(value)
            ));
        }
        sheet.push_str("</row>");
    }
    sheet.push_str("</sheetData></worksheet>");

    let workbook = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="{}" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        xml_escape(sheet_name)
    );
    let workbook_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#;
    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#;

    build_zip(&[
        ("[Content_Types].xml", content_types.as_bytes()),
        ("_rels/.rels", root_rels.as_bytes()),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", workbook_rels.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
    ])
}

// ---------------------------------------------------------------------------
// CSV 解析
// ---------------------------------------------------------------------------

const SAMPLE_CSV_BODY: &str = concat!(
    "序号,数量,位号,数值或型号,封装,厂家型号,厂家,立创料号,装配,确认状态,备注\n",
    "1,3,\"C1,C2,C3\",10uF,C0805,HGC0805R5106K500NSLJ,Chinocera(华瓷),C22367830,装配,已选型,\n",
    "2,1,C4,1uF,C0805,CL21B105KBFNNNE,SAMSUNG(三星),C28323,装配,已选型,\n",
);

#[test]
fn csv_utf8_bom_header_mapping_and_fields() {
    let mut bytes = Vec::from(&[0xEFu8, 0xBB, 0xBF][..]);
    bytes.extend_from_slice(SAMPLE_CSV_BODY.as_bytes());
    let table = table::parse_csv(&bytes).unwrap();
    assert_eq!(table.sheets.len(), 1);
    assert_eq!(table.sheets[0].name, "Sheet1");

    let analyzed = analyze_table(&table, None, None, None, None).unwrap();
    assert_eq!(analyzed.sheet, "Sheet1");
    assert_eq!(analyzed.header_row, 0);
    assert_eq!(analyzed.headers.len(), 11);
    assert_eq!(analyzed.headers[0], "序号");
    assert_eq!(analyzed.headers[2], "位号");

    let mapping = &analyzed.mapping;
    assert_eq!(mapping.qty, Some(1));
    assert_eq!(mapping.designator, Some(2));
    assert_eq!(mapping.value, Some(3));
    assert_eq!(mapping.package, Some(4));
    assert_eq!(mapping.mpn, Some(5));
    assert_eq!(mapping.manufacturer, Some(6));
    assert_eq!(mapping.supplier_part, Some(7));
    assert_eq!(mapping.assembly, Some(8));
    assert_eq!(mapping.confirm_status, Some(9));
    assert_eq!(mapping.note, Some(10));
    assert_eq!(mapping.supplier, None);
    assert_eq!(mapping.description, None);
    assert_eq!(mapping.datasheet_url, None);
    assert_eq!(mapping.category, None);
    // 所有非忽略列都被映射，没有剩余属性列。
    assert!(analyzed.attribute_columns.is_empty());

    assert_eq!(analyzed.rows.len(), 2);
    let first = &analyzed.rows[0];
    assert_eq!(first.row, 1);
    assert_eq!(first.designators, "C1,C2,C3");
    assert_eq!(first.qty, 3);
    assert_eq!(first.value, "10uF");
    assert_eq!(first.package, "C0805");
    assert_eq!(first.mpn, "HGC0805R5106K500NSLJ");
    assert_eq!(first.manufacturer, "Chinocera(华瓷)");
    assert_eq!(first.supplier_part, "C22367830");
    assert_eq!(first.assembly, "装配");
    assert_eq!(first.confirm_status, "已选型");
    assert_eq!(first.category, "电容");
    assert!(first.attributes.is_empty());

    let second = &analyzed.rows[1];
    assert_eq!(second.designators, "C4");
    assert_eq!(second.qty, 1);

    assert_eq!(analyzed.stats.row_count, 2);
    assert_eq!(analyzed.stats.groups, 2);
    assert_eq!(analyzed.stats.designator_count, 4);
    assert_eq!(analyzed.stats.total_qty, 4);
    assert!(analyzed.warnings.is_empty());
}

#[test]
fn csv_warnings_qty_fallback_and_skips() {
    let csv = concat!(
        "位号,数量,数值或型号\n",
        "C1,5,10uF\n",          // qty 5 与位号 1 不一致
        "C2,abc,1uF\n",         // 数量非法 → 回退位号个数 1
        ",2,3.3uF\n",           // 缺位号，数量 2 保留
        ",,3.9uF\n",            // 缺位号 + 缺数量 → qty 1
        ",,\n",                 // 全空行跳过
        "合计,4,\n",            // 汇总行（设计符列有“合计”，value 空）跳过
        "C3-C5,3.0,100nF\n",    // 区间位号 3 个，数量 "3.0" → 3，无警告
        "C6,1个,1uF\n",         // 数量后缀“个”
    );
    let table = table::parse_csv(csv.as_bytes()).unwrap();
    let analyzed = analyze_table(&table, None, None, None, None).unwrap();

    let rows: Vec<_> = analyzed.rows.iter().map(|r| (r.row, r.designators.clone(), r.qty)).collect();
    assert_eq!(
        rows,
        vec![
            (1, "C1".to_string(), 5),
            (2, "C2".to_string(), 1),
            (3, "".to_string(), 2),
            (4, "".to_string(), 1),
            (7, "C3,C4,C5".to_string(), 3),
            (8, "C6".to_string(), 1),
        ]
    );

    let by_code = |code: &str| -> Vec<&bomcenter::api_types::ImportWarning> {
        analyzed.warnings.iter().filter(|w| w.code == code).collect()
    };
    let mismatch = by_code("QTY_MISMATCH");
    assert_eq!(mismatch.len(), 1);
    assert_eq!(mismatch[0].row, Some(1));
    let invalid = by_code("QTY_INVALID");
    assert_eq!(invalid.len(), 1);
    assert_eq!(invalid[0].row, Some(2));
    let missing_des = by_code("MISSING_DESIGNATOR");
    assert_eq!(missing_des.len(), 2);
    assert_eq!(missing_des[0].row, Some(3));
    assert_eq!(missing_des[1].row, Some(4));
    let missing_qty = by_code("QTY_MISSING");
    assert_eq!(missing_qty.len(), 1);
    assert_eq!(missing_qty[0].row, Some(4));

    // 所有警告行号都与 rows 的 row 字段同一套逻辑行号。
    assert!(analyzed
        .warnings
        .iter()
        .all(|w| w.row.is_none() || w.row.unwrap() <= 8));
}

#[test]
fn csv_quotes_commas_and_newlines_are_preserved() {
    let csv = concat!(
        "位号,数值或型号,备注\n",
        "\"Q1\",\"2N7002,215\",\"含逗号, 以及\n换行\"\n",
        "\"C1, C2\",10uF,\n",
    );
    let table = table::parse_csv(csv.as_bytes()).unwrap();
    let analyzed = analyze_table(&table, None, None, None, None).unwrap();
    assert_eq!(analyzed.rows.len(), 2);

    let first = &analyzed.rows[0];
    assert_eq!(first.designators, "Q1");
    assert_eq!(first.value, "2N7002,215");
    assert_eq!(first.note, "含逗号, 以及\n换行");
    assert_eq!(first.qty, 1);

    let second = &analyzed.rows[1];
    assert_eq!(second.designators, "C1,C2");
    assert_eq!(second.qty, 2);
    assert_eq!(analyzed.stats.designator_count, 3);
    assert_eq!(analyzed.stats.total_qty, 3);
}

#[test]
fn csv_semicolon_delimiter_is_detected() {
    let csv = "位号;数值或型号;立创料号\nC1;10uF;C1\nC2;1uF;\n";
    let table = table::parse_csv(csv.as_bytes()).unwrap();
    let analyzed = analyze_table(&table, None, None, None, None).unwrap();
    assert_eq!(analyzed.headers.len(), 3);
    assert_eq!(analyzed.mapping.designator, Some(0));
    assert_eq!(analyzed.mapping.value, Some(1));
    assert_eq!(analyzed.mapping.supplier_part, Some(2));
    assert_eq!(analyzed.rows.len(), 2);
    assert_eq!(analyzed.rows[0].value, "10uF");
}

#[test]
fn csv_gbk_fallback_decoding() {
    let text = "位号,数量,数值或型号,立创料号\nC1,1,10uF,C123456\nR1,2,10kΩ,C654321\n";
    let (encoded, _, had_errors) = encoding_rs::GBK.encode(text);
    assert!(!had_errors);
    // 确认编码后的字节不是合法 UTF-8，从而走 chardetng/GB18030 回退。
    assert!(std::str::from_utf8(&encoded).is_err());

    let table = table::parse_csv(&encoded).unwrap();
    let analyzed = analyze_table(&table, None, None, None, None).unwrap();
    assert_eq!(analyzed.header_row, 0);
    assert_eq!(analyzed.mapping.designator, Some(0));
    assert_eq!(analyzed.mapping.qty, Some(1));
    assert_eq!(analyzed.mapping.value, Some(2));
    assert_eq!(analyzed.mapping.supplier_part, Some(3));
    assert_eq!(analyzed.rows.len(), 2);
    assert_eq!(analyzed.rows[0].value, "10uF");
    assert_eq!(analyzed.rows[1].supplier_part, "C654321");
    assert_eq!(analyzed.rows[1].value, "10kΩ");
    // R1 是 1 个位号但数量列写 2 → 给出不一致提示
    assert!(analyzed.warnings.iter().any(|w| w.code == "QTY_MISMATCH" && w.row == Some(2)));
}

// ---------------------------------------------------------------------------
// 表头别名、映射与属性列
// ---------------------------------------------------------------------------

#[test]
fn alias_priority_prefers_value_over_comment() {
    let headers: Vec<String> = [
        "No.",
        "Quantity",
        "Comment",
        "Designator",
        "Footprint",
        "Value",
        "Manufacturer Part",
        "Manufacturer",
        "Supplier Part",
        "Supplier",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let mapping = table::suggest_mapping(&headers);
    assert_eq!(mapping.value, Some(5), "Value 优先级高于 Comment");
    assert_eq!(mapping.qty, Some(1));
    assert_eq!(mapping.designator, Some(3));
    assert_eq!(mapping.package, Some(4));
    assert_eq!(mapping.mpn, Some(6));
    assert_eq!(mapping.manufacturer, Some(7));
    assert_eq!(mapping.supplier_part, Some(8));
    assert_eq!(mapping.supplier, Some(9));
    assert_eq!(mapping.note, None);

    // Comment 未被映射、也不是忽略列 → 缺省进入属性列。
    let attrs = table::default_attribute_columns(&headers, &mapping);
    assert_eq!(attrs, vec![2]);
}

#[test]
fn all_chinese_aliases_map_to_fields() {
    let headers: Vec<String> = [
        "序号",
        "单片用量",
        "位号",
        "数值",
        "封装规格",
        "MPN",
        "品牌",
        "供应商",
        "供应商料号",
        "贴片状态",
        "状态",
        "备注",
        "描述",
        "数据手册链接",
        "类别",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let mapping = table::suggest_mapping(&headers);
    assert_eq!(mapping.qty, Some(1));
    assert_eq!(mapping.designator, Some(2));
    assert_eq!(mapping.value, Some(3));
    assert_eq!(mapping.package, Some(4));
    assert_eq!(mapping.mpn, Some(5));
    assert_eq!(mapping.manufacturer, Some(6));
    assert_eq!(mapping.supplier, Some(7));
    assert_eq!(mapping.supplier_part, Some(8));
    assert_eq!(mapping.assembly, Some(9));
    assert_eq!(mapping.confirm_status, Some(10));
    assert_eq!(mapping.note, Some(11));
    assert_eq!(mapping.description, Some(12));
    assert_eq!(mapping.datasheet_url, Some(13));
    assert_eq!(mapping.category, Some(14));

    let table = TableData {
        sheets: vec![SheetData {
            name: "Sheet1".to_string(),
            rows: vec![
                headers.clone(),
                vec![
                    "1".into(),
                    "2".into(),
                    "R1".into(),
                    "10kΩ".into(),
                    "R0805".into(),
                    "MPN1".into(),
                    "YAGEO".into(),
                    "LCSC".into(),
                    "C123".into(),
                    "装配".into(),
                    "已选型".into(),
                    "备注".into(),
                    "描述".into(),
                    "https://example.com/ds.pdf".into(),
                    "电阻".into(),
                ],
            ],
        }],
    };
    let analyzed = analyze_table(&table, None, None, None, None).unwrap();
    assert!(analyzed.attribute_columns.is_empty());
    let row = &analyzed.rows[0];
    assert_eq!(row.category, "电阻");
    assert_eq!(row.designators, "R1");
    assert_eq!(row.qty, 2);
    assert_eq!(row.datasheet_url, "https://example.com/ds.pdf");
    assert_eq!(row.description, "描述");
    // 显式分类列“电阻”优先于位号前缀（这里一致，换一个分类验证显式优先在下面）。
    assert_eq!(analyzed.warnings.iter().filter(|w| w.code == "QTY_MISMATCH").count(), 1);
}

#[test]
fn explicit_category_column_wins_over_designator() {
    let csv = "位号,数值或型号,分类\nR1,10kΩ,电容\n";
    let table = table::parse_csv(csv.as_bytes()).unwrap();
    let analyzed = analyze_table(&table, None, None, None, None).unwrap();
    assert_eq!(analyzed.mapping.category, Some(2));
    assert_eq!(analyzed.rows[0].category, "电容");
}

#[test]
fn header_row_detection_skips_title_rows() {
    let rows = vec![
        vec!["BOM 导出".to_string(), String::new(), String::new()],
        vec![String::new(), String::new(), String::new()],
        vec!["位号".into(), "数量".into(), "数值或型号".into()],
        vec!["C1".into(), "2".into(), "10uF".into()],
        vec!["C2".into(), "1".into(), "1uF".into()],
    ];
    let table = TableData {
        sheets: vec![SheetData {
            name: "Sheet1".to_string(),
            rows,
        }],
    };
    let analyzed = analyze_table(&table, None, None, None, None).unwrap();
    assert_eq!(analyzed.header_row, 2);
    assert_eq!(analyzed.headers[0], "位号");
    assert_eq!(analyzed.rows.len(), 2);
    assert_eq!(analyzed.rows[0].value, "10uF");
    assert_eq!(analyzed.rows[1].row, 2);

    // 用户显式指定 header_row 优先。
    let analyzed = analyze_table(&table, None, Some(2), None, None).unwrap();
    assert_eq!(analyzed.header_row, 2);
    assert_eq!(analyzed.rows.len(), 2);

    // 越界 header_row → INVALID_HEADER_ROW
    let err = analyze_table(&table, None, Some(99), None, None).unwrap_err();
    assert_eq!(code_of(err), "INVALID_HEADER_ROW");
}

#[test]
fn mapping_and_sheet_validation_errors() {
    let table = table::parse_csv(SAMPLE_CSV_BODY.as_bytes()).unwrap();

    let mut bad_mapping = ColumnMapping::default();
    bad_mapping.designator = Some(99);
    let err = analyze_table(&table, None, None, Some(&bad_mapping), None).unwrap_err();
    assert_eq!(code_of(err), "INVALID_MAPPING");

    let err = analyze_table(&table, None, None, None, Some(&[2, 99])).unwrap_err();
    assert_eq!(code_of(err), "INVALID_MAPPING");

    let err = analyze_table(&table, Some("NotThere"), None, None, None).unwrap_err();
    assert_eq!(code_of(err), "INVALID_SHEET");
}

#[test]
fn explicit_mapping_can_unmap_columns_and_make_them_attributes() {
    let table = table::parse_csv(SAMPLE_CSV_BODY.as_bytes()).unwrap();
    let mut custom = ColumnMapping::default();
    custom.designator = Some(2);
    custom.value = Some(3);
    // 未映射的“封装/厂家型号/...” 默认都成了属性列，但“序号”是忽略列不会进入。
    let analyzed = analyze_table(&table, None, None, Some(&custom), None).unwrap();
    assert!(!analyzed.attribute_columns.contains(&0));
    assert!(analyzed.attribute_columns.contains(&4));
    assert!(analyzed.attribute_columns.contains(&5));
    let row = &analyzed.rows[0];
    assert_eq!(row.qty, 3, "qty 未映射 → 取位号个数");
    assert_eq!(row.attributes.get("封装").map(String::as_str), Some("C0805"));
    assert_eq!(
        row.attributes.get("厂家型号").map(String::as_str),
        Some("HGC0805R5106K500NSLJ")
    );
    // 同一列既映射又当属性不阻断：把 value 列也显式加入属性列。
    let analyzed = analyze_table(&table, None, None, Some(&custom), Some(&[3])).unwrap();
    assert_eq!(analyzed.attribute_columns, vec![3]);
    let row = &analyzed.rows[0];
    assert!(row.attributes.contains_key("数值或型号"));
}

#[test]
fn attributes_from_columns_and_text_extraction_do_not_override() {
    let csv = concat!(
        "位号,数值或型号,耐压,工作温度,自定义参数\n",
        "C1,10uF 50V X7R ±10%,25V,-40℃~+85℃,abc\n",
    );
    let table = table::parse_csv(csv.as_bytes()).unwrap();
    let analyzed = analyze_table(&table, None, None, None, None).unwrap();
    assert_eq!(analyzed.mapping.designator, Some(0));
    assert_eq!(analyzed.mapping.value, Some(1));
    assert_eq!(analyzed.attribute_columns, vec![2, 3, 4]);

    let attrs = &analyzed.rows[0].attributes;
    assert_eq!(attrs.get("耐压").map(String::as_str), Some("25V"), "属性列显式值不被抽取覆盖");
    assert_eq!(attrs.get("工作温度").map(String::as_str), Some("-40℃~+85℃"));
    assert_eq!(attrs.get("自定义参数").map(String::as_str), Some("abc"));
    assert_eq!(attrs.get("容差").map(String::as_str), Some("±10%"));
    assert_eq!(attrs.get("温度系数").map(String::as_str), Some("X7R"));
    // 50V 没有被当成耐压（已由属性列给出 25V）
    assert!(attrs.keys().all(|k| k != "Voltage Rating"));
}

#[test]
fn description_pairs_extraction_supplements_missing_attributes() {
    let csv = concat!(
        "位号,数值或型号,描述\n",
        "C9,10uF,容值:10uF;精度:±1%;额定电压:50V;温度系数:X5R;\n",
    );
    let table = table::parse_csv(csv.as_bytes()).unwrap();
    let analyzed = analyze_table(&table, None, None, None, None).unwrap();
    assert_eq!(analyzed.mapping.description, Some(2));
    let attrs = &analyzed.rows[0].attributes;
    assert_eq!(attrs.get("容差").map(String::as_str), Some("±1%"));
    assert_eq!(attrs.get("耐压").map(String::as_str), Some("50V"));
    assert_eq!(attrs.get("温度系数").map(String::as_str), Some("X5R"));
}

#[test]
fn duplicate_attribute_key_keeps_first_non_empty() {
    // “耐压”与“Voltage Rating”都归 voltage_rating，BTreeMap 显示标签同为“耐压”，只留一个。
    let csv = concat!(
        "位号,数值或型号,耐压,Voltage Rating\n",
        "C1,10uF,25V,50V\n",
    );
    let table = table::parse_csv(csv.as_bytes()).unwrap();
    let analyzed = analyze_table(&table, None, None, None, None).unwrap();
    let attrs = &analyzed.rows[0].attributes;
    assert_eq!(attrs.get("耐压").map(String::as_str), Some("25V"));
}

#[test]
fn empty_sheet_yields_empty_preview() {
    let table = TableData {
        sheets: vec![SheetData {
            name: "Sheet1".to_string(),
            rows: Vec::new(),
        }],
    };
    let analyzed = analyze_table(&table, None, None, None, None).unwrap();
    assert_eq!(analyzed.header_row, 0);
    assert!(analyzed.headers.is_empty());
    assert!(analyzed.rows.is_empty());
    assert_eq!(analyzed.stats.row_count, 0);
}

#[test]
fn too_many_columns_is_rejected() {
    let mut row = vec!["x".to_string(); 101];
    row[0] = "位号".to_string();
    let table = TableData {
        sheets: vec![SheetData {
            name: "Sheet1".to_string(),
            rows: vec![row],
        }],
    };
    let err = analyze_table(&table, None, None, None, None).unwrap_err();
    assert_eq!(code_of(err), "TOO_MANY_COLUMNS");
}

// ---------------------------------------------------------------------------
// XLSX 夹具
// ---------------------------------------------------------------------------

#[test]
fn xlsx_fixture_parses_headers_and_rows() {
    let rows: Vec<Vec<&str>> = vec![
        vec!["No.", "Quantity", "Comment", "Designator", "Footprint", "Value", "Manufacturer Part", "Manufacturer", "Supplier Part", "Supplier"],
        vec!["1", "3", "10uF", "C1,C2,C3", "C0805", "10uF", "HGC0805R5106K500NSLJ", "Chinocera(华瓷)", "C22367830", "LCSC"],
        vec!["2", "1", "1uF", "C4", "C0805", "1uF", "CL21B105KBFNNNE", "SAMSUNG(三星)", "C28323", "LCSC"],
    ];
    let bytes = build_xlsx("BOM_Sheet", &rows);
    let table = table::parse_workbook_bytes(&bytes).unwrap();
    assert_eq!(table.sheets.len(), 1);
    assert_eq!(table.sheets[0].name, "BOM_Sheet");
    assert_eq!(table.sheets[0].rows.len(), 3);
    assert_eq!(table.sheets[0].rows[0][0], "No.");
    assert_eq!(table.sheets[0].rows[1][3], "C1,C2,C3");

    let analyzed = analyze_table(&table, None, None, None, None).unwrap();
    assert_eq!(analyzed.header_row, 0);
    assert_eq!(analyzed.mapping.designator, Some(3));
    assert_eq!(analyzed.mapping.qty, Some(1));
    assert_eq!(analyzed.mapping.value, Some(5));
    assert_eq!(analyzed.mapping.package, Some(4));
    assert_eq!(analyzed.mapping.mpn, Some(6));
    assert_eq!(analyzed.mapping.manufacturer, Some(7));
    assert_eq!(analyzed.mapping.supplier_part, Some(8));
    assert_eq!(analyzed.mapping.supplier, Some(9));
    assert_eq!(analyzed.rows.len(), 2);
    assert_eq!(analyzed.rows[0].designators, "C1,C2,C3");
    assert_eq!(analyzed.rows[0].qty, 3);
    assert_eq!(analyzed.rows[0].category, "电容");
    assert_eq!(analyzed.stats.designator_count, 4);

    // 同一夹具通过 parse_upload 走扩展名路径。
    let staged = parse_upload(&test_cfg(), "board.xlsx", &bytes).unwrap();
    assert_eq!(staged.kind, "table");
    assert_eq!(staged.detected_format, "xlsx");
    assert_eq!(staged.original_name, "board.xlsx");
    assert_eq!(staged.suggested_project_name, "board");
    assert_eq!(staged.table.unwrap().sheets[0].name, "BOM_Sheet");
}

// ---------------------------------------------------------------------------
// 嘉立创工程
// ---------------------------------------------------------------------------

fn rec(rtype: &str, id: Option<&str>, body: serde_json::Value) -> String {
    let mut head = serde_json::Map::new();
    head.insert("type".to_string(), json!(rtype));
    if let Some(id) = id {
        head.insert("id".to_string(), json!(id));
    }
    format!(
        "{}||{}|",
        serde_json::Value::Object(head),
        serde_json::to_string(&body).unwrap()
    )
}

fn device_doc(uuid: &str, tags: &[&str], attrs: serde_json::Value) -> Vec<String> {
    vec![
        rec("DOCHEAD", None, json!({"docType": "DEVICE", "uuid": uuid})),
        rec(
            "META",
            None,
            json!({"title": uuid, "tags": tags, "attributes": attrs}),
        ),
    ]
}

fn component_line(id: &str, part_id: &str, device_uuid: &str, device_name: &str) -> String {
    let device_name_raw = serde_json::to_string(&json!({
        "name": device_name,
        "source": "",
        "uuid": device_uuid,
    }))
    .unwrap();
    rec(
        "COMPONENT",
        Some(id),
        json!({"partId": part_id, "attrs": {"DeviceName": device_name_raw}}),
    )
}

fn attr_line(parent: &str, key: &str, value: serde_json::Value) -> String {
    rec(
        "ATTR",
        Some("attr"),
        json!({"parentId": parent, "key": key, "value": value}),
    )
}

fn page_header(uuid: &str) -> String {
    rec("DOCHEAD", None, json!({"docType": "SCH_PAGE", "uuid": uuid}))
}

#[test]
fn jlc_stream_device_meta_and_instance_attrs_grouping() {
    let mut lines: Vec<String> = Vec::new();

    // 电容 DEVICE（tags → 电容）
    lines.extend(device_doc(
        "dev-c",
        &["电容", "贴片电容(MLCC)"],
        json!({
            "LCSC Part Name": "10uF ±10% 50V",
            "Supplier Part": "C22367830",
            "Manufacturer": "Chinocera(华瓷)",
            "Manufacturer Part": "HGC0805R5106K500NSLJ",
            "Supplier Footprint": "0805",
            "Supplier": "LCSC",
            "Description": "容值:10uF;精度:±10%;额定电压:50V;温度系数:X5R;",
            "Datasheet": "https://example.com/ds.pdf",
            "Add into BOM": "yes",
            "Convert to PCB": "yes",
            "Symbol": "sym1",
            "Designator": "C?",
            "Footprint": "855ff88d92c42c1b1a2b3c4d5e6f7a8b",
            "3D Model": "modelhash|source",
            "3D Model Title": "C0805",
            "3D Model Transform": "1,2,3",
            "Name": "={Value}",
            "JLCPCB Part Class": "Extended Part",
            "Value": "10uF",
            "Tolerance": "±10%",
            "Voltage Rating": "50V",
            "Temperature Coefficient": "X5R",
            "Operating Temperature Range": "-40℃~+85℃",
            "Rated Voltage (Max)": "-",
            "Interface Length/Height": "-",
            "Interface": null
        }),
    ));

    // DNP 电阻 DEVICE
    lines.extend(device_doc(
        "dev-r",
        &["电阻"],
        json!({
            "Value": "NC",
            "Supplier Part": "C999",
            "Manufacturer Part": "DNP-0805",
            "Supplier Footprint": "0805",
            "Add into BOM": "no",
            "Designator": "R?"
        }),
    ));

    // 自描述值 DEVICE：Value 缺失时回退 DeviceName.name / partId
    lines.extend(device_doc(
        "dev-d",
        &["连接器"],
        json!({
            "Supplier Part": "C777",
            "Manufacturer Part": "CONN-1",
            "Add into BOM": "yes"
        }),
    ));

    // 实例覆盖 DEVICE 属性的 DEVICE
    lines.extend(device_doc(
        "dev-o",
        &["电容"],
        json!({
            "Supplier Part": "C555",
            "Manufacturer Part": "OV-1",
            "Value": "1uF",
            "Tolerance": "±20%",
            "Add into BOM": "yes"
        }),
    ));

    // 仅实例属性（无 DEVICE 元数据）
    lines.push(rec(
        "DOCHEAD",
        None,
        json!({"docType": "SCH_PAGE", "uuid": "page-1"}),
    ));

    // C1 / C2 同一个 LCSC 料号 → 合并为一组
    lines.push(component_line("c1", "HGC0805R5106K500NSLJ.1", "dev-c", "HGC0805R5106K500NSLJ"));
    lines.push(attr_line("c1", "Designator", json!("C1")));
    lines.push(attr_line("c1", "Device", json!("dev-c")));
    lines.push(attr_line("c1", "Name", json!(null)));
    lines.push(attr_line("c1", "Footprint", json!(null)));

    lines.push(component_line("c2", "HGC0805R5106K500NSLJ.1", "dev-c", "HGC0805R5106K500NSLJ"));
    lines.push(attr_line("c2", "Designator", json!("C2")));
    lines.push(attr_line("c2", "Device", json!("dev-c")));

    // R9 DNP → 跳过并提示
    lines.push(component_line("r9", "DNP-0805.1", "dev-r", "DNP-0805"));
    lines.push(attr_line("r9", "Designator", json!("R9")));
    lines.push(attr_line("r9", "Device", json!("dev-r")));

    // 没有实例 Designator 的图框/电源符号 → 按 DEVICE 占位 “C?” 判定无位号并跳过
    lines.push(component_line("sym1", "SYM.1", "dev-c", "SYM"));

    // D1：Value 缺失 → DeviceName.name
    lines.push(component_line("d1", "PART.9", "dev-d", "CONN-NAME"));
    lines.push(attr_line("d1", "Designator", json!("J1")));
    lines.push(attr_line("d1", "Device", json!("dev-d")));

    // D2：Value 与 DeviceName.name 都缺失 → partId 去后缀
    lines.push(component_line("d2", "CONN-RAW.7", "dev-d", ""));
    lines.push(attr_line("d2", "Designator", json!("J2")));
    lines.push(attr_line("d2", "Device", json!("dev-d")));

    // O1：实例 ATTR 覆盖 DEVICE 的 Tolerance（±20% → ±5%）
    lines.push(component_line("o1", "OV-1.1", "dev-o", "OV-1"));
    lines.push(attr_line("o1", "Designator", json!("C10")));
    lines.push(attr_line("o1", "Device", json!("dev-o")));
    lines.push(attr_line("o1", "Tolerance", json!("±5%")));

    // I1：无 DEVICE 元数据，仅实例属性；缺少供应商 → 提示
    lines.push(component_line("i1", "inst-only.1", "", "inst-only"));
    lines.push(attr_line("i1", "Designator", json!("U1")));
    lines.push(attr_line("i1", "Value", json!("TLV62569DBVR")));
    lines.push(attr_line("i1", "Manufacturer Part", json!("TLV62569DBVR")));
    lines.push(attr_line("i1", "Supplier Footprint", json!("SOT-23-5")));

    // 无法解析的记录行
    lines.push("garbage line".to_string());
    lines.push("{\"type\":\"ATTR\"}||not-json|".to_string());

    let stream = lines.join("\n");
    let parsed = jlc::parse_jlc_streams(&[stream.as_str()]).unwrap();

    // 候选行：C1、C2、J1、J2、C10、U1 = 6（R9 DNP 跳过，无位号跳过）
    assert_eq!(parsed.stats.row_count, 6);
    // 分组：C1+C2、J1+J2（同 LCSC? J1/J2 device dev-d 都是 C777 → 同组）、C10、U1 → 4 组
    assert_eq!(parsed.stats.groups, 4);
    assert_eq!(parsed.stats.designator_count, 6);
    assert_eq!(parsed.stats.total_qty, 6);
    assert_eq!(parsed.items.len(), 4);

    let group_c = &parsed.items[0];
    assert_eq!(group_c.row, 1);
    assert_eq!(group_c.designators, "C1,C2");
    assert_eq!(group_c.qty, 2);
    assert_eq!(group_c.value, "10uF");
    assert_eq!(group_c.package, "0805");
    assert_eq!(group_c.mpn, "HGC0805R5106K500NSLJ");
    assert_eq!(group_c.manufacturer, "Chinocera(华瓷)");
    assert_eq!(group_c.supplier, "LCSC");
    assert_eq!(group_c.supplier_part, "C22367830");
    assert_eq!(group_c.description, "容值:10uF;精度:±10%;额定电压:50V;温度系数:X5R;");
    assert_eq!(group_c.datasheet_url, "https://example.com/ds.pdf");
    assert_eq!(group_c.category, "电容");
    assert_eq!(group_c.attributes.get("耐压").map(String::as_str), Some("50V"));
    assert_eq!(group_c.attributes.get("容差").map(String::as_str), Some("±10%"));
    assert_eq!(group_c.attributes.get("温度系数").map(String::as_str), Some("X5R"));
    assert_eq!(
        group_c.attributes.get("工作温度").map(String::as_str),
        Some("-40℃~+85℃")
    );
    // 内部键/占位值不进入规格属性
    for forbidden in [
        "Designator",
        "Value",
        "Footprint",
        "Name",
        "Symbol",
        "Device",
        "Add into BOM",
        "Convert to PCB",
        "3D Model",
        "3D Model Title",
        "3D Model Transform",
        "Supplier",
        "Supplier Part",
        "Supplier Footprint",
        "Manufacturer",
        "Manufacturer Part",
        "LCSC Part Name",
        "JLCPCB Part Class",
        "Datasheet",
        "Description",
    ] {
        assert!(!group_c.attributes.contains_key(forbidden), "不应包含键 {forbidden}");
    }
    assert!(group_c.attributes.values().all(|v| v != "-"), "占位值 - 应被过滤");

    // J1+J2 合并：value 分别回退到 DeviceName.name 与 partId
    let group_j = &parsed.items[1];
    assert_eq!(group_j.designators, "J1,J2");
    assert_eq!(group_j.qty, 2);
    assert_eq!(group_j.value, "CONN-NAME");
    assert_eq!(group_j.category, "连接器");
    assert_eq!(group_j.supplier_part, "C777");

    // C10：实例 ATTR 覆盖 Device 属性
    let group_o = &parsed.items[2];
    assert_eq!(group_o.designators, "C10");
    assert_eq!(group_o.value, "1uF");
    assert_eq!(group_o.attributes.get("容差").map(String::as_str), Some("±5%"));
    assert_eq!(group_o.supplier_part, "C555");

    // U1：无 DEVICE 元数据，只出实例属性
    let group_u = &parsed.items[3];
    assert_eq!(group_u.designators, "U1");
    assert_eq!(group_u.value, "TLV62569DBVR");
    assert_eq!(group_u.mpn, "TLV62569DBVR");
    assert_eq!(group_u.package, "SOT-23-5");
    assert_eq!(group_u.supplier_part, "");
    assert_eq!(group_u.category, "集成电路/模块");

    let has = |code: &str, needle: &str| -> bool {
        parsed
            .warnings
            .iter()
            .any(|w| w.code == code && w.message.contains(needle))
    };
    assert!(has("DNP_SKIPPED", "R9"), "应提示 DNP 跳过");
    assert!(has("MISSING_DESIGNATOR", "没有位号"), "应汇总提示缺少位号");
    assert!(has("MISSING_SUPPLIER_PART", "U1"), "应提示无供应商料号");
    assert!(
        parsed.warnings.iter().any(|w| w.code == "PARSE_SKIPPED"),
        "应提示忽略无法解析的记录行"
    );
}

#[test]
fn jlc_text_extraction_supplements_attributes_without_override() {
    let mut lines = device_doc(
        "dev-t",
        &["电阻"],
        json!({
            "Supplier Part": "C17414",
            "Manufacturer Part": "0805W8F1002T5E",
            "Supplier Footprint": "0805",
            "Value": "100nF 50V X7R ±10%",
            "Description": "电阻类型:厚膜电阻;阻值:453kΩ;精度:±1%;功率:125mW;工作电压:150V;温度系数:±100ppm/℃;",
            "Add into BOM": "yes"
        }),
    );
    lines.push(page_header("page-t"));
    lines.push(component_line("t1", "T.1", "dev-t", "T"));
    lines.push(attr_line("t1", "Designator", json!("T1")));
    lines.push(attr_line("t1", "Device", json!("dev-t")));

    let stream = lines.join("\n");
    let parsed = jlc::parse_jlc_streams(&[stream.as_str()]).unwrap();
    assert_eq!(parsed.items.len(), 1);
    let row = &parsed.items[0];
    assert_eq!(row.category, "电阻");
    let attrs = &row.attributes;
    // 从 Value 文本抽取
    assert_eq!(attrs.get("容差").map(String::as_str), Some("±10%"));
    assert_eq!(attrs.get("耐压").map(String::as_str), Some("50V"));
    assert_eq!(attrs.get("温度系数").map(String::as_str), Some("X7R"));
    // 从 Description 补充：功率缺失 → 补充；电压/容差/温度系数已存在 → 不覆盖
    assert_eq!(attrs.get("功率").map(String::as_str), Some("125mW"));
    assert_eq!(attrs.get("耐压").map(String::as_str), Some("50V"));
    assert_eq!(attrs.get("温度系数").map(String::as_str), Some("X7R"));
}

#[test]
fn jlc_groups_merge_attributes_first_non_empty() {
    // 两个位号同 LCSC：C1 实例覆盖 容差=±5%、C2 无覆盖（设备 ±10%）；合并取先出现的 ±5%。
    let mut lines = device_doc(
        "dev-m",
        &["电容"],
        json!({
            "Supplier Part": "C100",
            "Manufacturer Part": "M1",
            "Supplier Footprint": "0603",
            "Value": "100nF",
            "Tolerance": "±10%",
            "Add into BOM": "yes"
        }),
    );
    lines.push(page_header("page-m"));
    lines.push(component_line("m1", "M1.1", "dev-m", "M1"));
    lines.push(attr_line("m1", "Designator", json!("C1")));
    lines.push(attr_line("m1", "Device", json!("dev-m")));
    lines.push(attr_line("m1", "Tolerance", json!("±5%")));
    lines.push(component_line("m2", "M1.1", "dev-m", "M1"));
    lines.push(attr_line("m2", "Designator", json!("C2")));
    lines.push(attr_line("m2", "Device", json!("dev-m")));

    let stream = lines.join("\n");
    let parsed = jlc::parse_jlc_streams(&[stream.as_str()]).unwrap();
    assert_eq!(parsed.items.len(), 1);
    let row = &parsed.items[0];
    assert_eq!(row.designators, "C1,C2");
    assert_eq!(row.qty, 2);
    assert_eq!(row.attributes.get("容差").map(String::as_str), Some("±5%"));
    assert_eq!(parsed.stats.total_qty, 2);
    assert_eq!(parsed.stats.designator_count, 2);
}

#[test]
fn jlc_dnp_warning_is_capped() {
    let mut lines = device_doc(
        "dev-n",
        &["电阻"],
        json!({"Value": "NC", "Supplier Part": "C1", "Manufacturer Part": "DNP", "Add into BOM": "no"}),
    );
    lines.push(page_header("page-n"));
    for i in 0..30 {
        let id = format!("d{i}");
        lines.push(component_line(&id, "DNP.1", "dev-n", "DNP"));
        lines.push(attr_line(&id, "Designator", json!(format!("R{i}"))));
        lines.push(attr_line(&id, "Device", json!("dev-n")));
    }
    let stream = lines.join("\n");
    let parsed = jlc::parse_jlc_streams(&[stream.as_str()]).unwrap();
    assert!(parsed.items.is_empty());
    assert_eq!(parsed.stats.row_count, 0);
    let dnp_count = parsed.warnings.iter().filter(|w| w.code == "DNP_SKIPPED").count();
    assert_eq!(dnp_count, jlc::WARNING_PER_CODE_LIMIT);
}

#[test]
fn jlc_single_text_requires_record_format() {
    let err = jlc::parse_jlc_single_text("hello\nworld\n").unwrap_err();
    assert_eq!(code_of(err), "INVALID_FILE");

    let empty_page = format!(
        "{}\n{}\n",
        rec("DOCHEAD", None, json!({"docType": "SCH_PAGE", "uuid": "p"})),
        rec("CANVAS", None, json!({"originX": 0}))
    );
    let parsed = jlc::parse_jlc_single_text(&empty_page).unwrap();
    assert!(parsed.items.is_empty());
    assert_eq!(parsed.stats.row_count, 0);
}

// ---------------------------------------------------------------------------
// 容器与格式识别
// ---------------------------------------------------------------------------

fn tiny_epro2_zip() -> Vec<u8> {
    let mut lines = device_doc(
        "dev-z",
        &["电容"],
        json!({
            "Supplier Part": "C22367830",
            "Manufacturer": "Chinocera(华瓷)",
            "Manufacturer Part": "HGC0805R5106K500NSLJ",
            "Supplier Footprint": "0805",
            "Value": "10uF",
            "Add into BOM": "yes"
        }),
    );
    lines.push(page_header("page-z"));
    lines.push(component_line("z1", "HGC.1", "dev-z", "HGC"));
    lines.push(attr_line("z1", "Designator", json!("C1")));
    lines.push(attr_line("z1", "Device", json!("dev-z")));
    lines.push(component_line("z2", "HGC.1", "dev-z", "HGC"));
    lines.push(attr_line("z2", "Designator", json!("C2")));
    lines.push(attr_line("z2", "Device", json!("dev-z")));
    let stream = lines.join("\n");
    let project2 = r#"{"title":"Demo Board.epro2","editorVersion":"4.1.78"}"#;
    build_zip(&[
        ("project2.json", project2.as_bytes()),
        ("board.epru", stream.as_bytes()),
    ])
}

#[test]
fn epro2_zip_container_parses_title_and_stream() {
    let bytes = tiny_epro2_zip();
    let staged = parse_upload(&test_cfg(), "whatever-name.epro2", &bytes).unwrap();
    assert_eq!(staged.kind, "jlc_project");
    assert_eq!(staged.detected_format, "jlc_epro2");
    assert_eq!(staged.original_name, "whatever-name.epro2");
    assert_eq!(staged.suggested_project_name, "Demo Board");
    let items = staged.jlc_items.unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].designators, "C1,C2");
    assert_eq!(items[0].qty, 2);
    assert_eq!(items[0].value, "10uF");
    assert_eq!(items[0].category, "电容");
    assert!(items[0].attributes.get("耐压").is_none());
    assert_eq!(staged.jlc_stats.unwrap().designator_count, 2);

    // .epro 扩展名上传同一个 ZIP：detected_format 记为 jlc_epro，内容照常解析。
    let staged = parse_upload(&test_cfg(), "board.epro", &bytes).unwrap();
    assert_eq!(staged.kind, "jlc_project");
    assert_eq!(staged.detected_format, "jlc_epro");
    assert_eq!(staged.suggested_project_name, "Demo Board");
}

#[test]
fn epro2_without_project_json_uses_filename() {
    let bytes = {
        let stream = [
            rec("DOCHEAD", None, json!({"docType": "DEVICE", "uuid": "dev-x"})),
            rec("META", None, json!({"tags": ["电阻"], "attributes": {"Value": "10k", "Supplier Part": "C1", "Designator": "R?"}})),
            page_header("page-x"),
            component_line("x1", "X.1", "dev-x", "X"),
            attr_line("x1", "Designator", json!("R1")),
            attr_line("x1", "Device", json!("dev-x")),
        ]
        .join("\n");
        build_zip(&[("x.epru", stream.as_bytes())])
    };
    let staged = parse_upload(&test_cfg(), "我的工程.epro2", &bytes).unwrap();
    assert_eq!(staged.kind, "jlc_project");
    assert_eq!(staged.suggested_project_name, "我的工程");
    assert_eq!(staged.jlc_items.unwrap()[0].category, "电阻");
}

#[test]
fn esch_single_file_and_multi_doc_stream() {
    // 单页 .esch：无 DEVICE 文档，实例 ATTR 自带全部字段。
    let page = [
        rec("DOCHEAD", None, json!({"docType": "SCH_PAGE", "uuid": "p1"})),
        component_line("c1", "P1.1", "", ""),
        attr_line("c1", "Designator", json!("C1")),
        attr_line("c1", "Value", json!("10uF")),
        attr_line("c1", "Supplier Part", json!("C22367830")),
        attr_line("c1", "Manufacturer Part", json!("HGC")),
        attr_line("c1", "Supplier Footprint", json!("0805")),
        attr_line("c1", "Add into BOM", json!("yes")),
        component_line("c2", "P2.1", "", ""),
        attr_line("c2", "Designator", json!("R1")),
        attr_line("c2", "Value", json!("10k")),
        attr_line("c2", "Supplier Part", json!("C17414")),
        attr_line("c2", "Add into BOM", json!("yes")),
    ]
    .join("\n");

    let staged = parse_upload(&test_cfg(), "P1-final.esch", page.as_bytes()).unwrap();
    assert_eq!(staged.kind, "jlc_project");
    assert_eq!(staged.detected_format, "jlc_esch");
    assert_eq!(staged.suggested_project_name, "P1-final");
    let items = staged.jlc_items.unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].designators, "C1");
    assert_eq!(items[0].value, "10uF");
    assert_eq!(items[0].category, "电容");
    assert_eq!(items[1].category, "电阻");

    // 多文档流：DEVICE + SCH_PAGE 混在同一个 .esch2 里也能合并。
    let multi = [
        rec("DOCHEAD", None, json!({"docType": "DEVICE", "uuid": "dev-m"})),
        rec(
            "META",
            None,
            json!({"tags": ["电容"], "attributes": {"Value": "100nF", "Supplier Part": "C14663", "Manufacturer Part": "CC0603", "Designator": "C?"}}),
        ),
        rec("DOCHEAD", None, json!({"docType": "SCH_PAGE", "uuid": "p2"})),
        component_line("m1", "CC0603.1", "dev-m", "CC0603"),
        attr_line("m1", "Designator", json!("C6")),
        attr_line("m1", "Device", json!("dev-m")),
    ]
    .join("\n");
    let staged = parse_upload(&test_cfg(), "multi.esch2", multi.as_bytes()).unwrap();
    assert_eq!(staged.kind, "jlc_project");
    assert_eq!(staged.detected_format, "jlc_esch");
    let items = staged.jlc_items.unwrap();
    assert_eq!(items[0].value, "100nF");
    assert_eq!(items[0].category, "电容");
    assert_eq!(items[0].supplier_part, "C14663");

    // 首行不是记录格式 → 400 INVALID_FILE
    let err = parse_upload(&test_cfg(), "bad.esch", b"not a record stream").unwrap_err();
    assert_eq!(code_of(err), "INVALID_FILE");
}

#[test]
fn zip_with_esch_files_scans_all_entries() {
    let page_a = [
        rec("DOCHEAD", None, json!({"docType": "SCH_PAGE", "uuid": "pa"})),
        component_line("c1", "A.1", "", ""),
        attr_line("c1", "Designator", json!("C1")),
        attr_line("c1", "Supplier Part", json!("C111")),
        attr_line("c1", "Add into BOM", json!("yes")),
    ]
    .join("\n");
    let page_b = [
        rec("DOCHEAD", None, json!({"docType": "SCH_PAGE", "uuid": "pb"})),
        component_line("c2", "B.1", "", ""),
        attr_line("c2", "Designator", json!("R1")),
        attr_line("c2", "Supplier Part", json!("C111")),
        attr_line("c2", "Add into BOM", json!("yes")),
    ]
    .join("\n");
    let bytes = build_zip(&[
        ("board.eprj3/pages/a.esch2", page_a.as_bytes()),
        ("board.eprj3/pages/b.esch2", page_b.as_bytes()),
    ]);
    let staged = parse_upload(&test_cfg(), "board.eprj3", &bytes).unwrap();
    assert_eq!(staged.kind, "jlc_project");
    assert_eq!(staged.detected_format, "jlc_eprj3");
    // 同 LCSC 料号跨文件合并为一个 BOM 行
    let items = staged.jlc_items.unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].designators, "C1,R1");
    assert_eq!(items[0].qty, 2);
    assert_eq!(items[0].category, "电容");
}

#[test]
fn zip_containing_workbook_is_parsed_as_table() {
    let xlsx = build_xlsx(
        "Sheet1",
        &[
            vec!["位号", "数量", "数值或型号"],
            vec!["C1", "1", "10uF"],
        ],
    );
    // 无扩展名、按魔数识别 zip → 内含 xl/workbook.xml → 走表格解析。
    let staged = parse_upload(&test_cfg(), "noext", &xlsx).unwrap();
    assert_eq!(staged.kind, "table");
    assert_eq!(staged.detected_format, "xlsx");
    assert_eq!(staged.table.unwrap().sheets[0].name, "Sheet1");

    // 直接在 zip 内放 .esch 的 .epro 也按嘉立创工程解析。
    let inner = tiny_epro2_zip();
    let staged = parse_upload(&test_cfg(), "renamed.bin", &inner).unwrap();
    assert_eq!(staged.kind, "jlc_project");
    assert_eq!(staged.detected_format, "jlc_epro2");
}

#[test]
fn unsupported_formats_and_magic_errors() {
    let cfg = test_cfg();

    // SQLite 头 → 415 UNSUPPORTED_EPRJ2（无论扩展名）
    let mut sqlite = Vec::from(&b"SQLite format 3\0"[..]);
    sqlite.extend_from_slice(&[0u8; 64]);
    let err = parse_upload(&cfg, "old.epro2", &sqlite).unwrap_err();
    assert_eq!(err.status.as_u16(), 415);
    assert_eq!(err.code, "UNSUPPORTED_EPRJ2");
    assert!(err.message.contains(".epro2"));

    // 旧版扩展名 → 415 UNSUPPORTED_EPRJ2
    let err = parse_upload(&cfg, "old.eprj2", b"anything").unwrap_err();
    assert_eq!(err.status.as_u16(), 415);
    assert_eq!(err.code, "UNSUPPORTED_EPRJ2");
    let err = parse_upload(&cfg, "old.eprj", b"anything").unwrap_err();
    assert_eq!(err.code, "UNSUPPORTED_EPRJ2");

    // .epro2 内容不是 zip 也不是记录流 → 400 INVALID_FILE
    let err = parse_upload(&cfg, "bad.epro2", b"not a zip").unwrap_err();
    assert_eq!(err.status.as_u16(), 400);
    assert_eq!(err.code, "INVALID_FILE");

    // 空 zip → 400 INVALID_FILE（没有可用条目）
    let empty_zip = build_zip(&[("readme.txt", b"hi")]);
    let err = parse_upload(&cfg, "empty.epro2", &empty_zip).unwrap_err();
    assert_eq!(err.code, "INVALID_FILE");

    // 二进制内容（含 NUL）且未知扩展名 → 400 INVALID_FILE
    let err = parse_upload(&cfg, "blob.bin", &[0u8, 1, 2, 3, 0, 255]).unwrap_err();
    assert_eq!(err.code, "INVALID_FILE");

    // 上传超过 max_upload_bytes → 413
    let big = vec![b'a'; cfg.max_upload_bytes + 1];
    let err = parse_upload(&cfg, "big.csv", &big).unwrap_err();
    assert_eq!(err.status.as_u16(), 413);
}

#[test]
fn unknown_extension_text_detects_record_stream_or_csv() {
    let cfg = test_cfg();
    // 记录流文本 + 未知扩展名 → jlc_esch
    let stream = [
        rec("DOCHEAD", None, json!({"docType": "SCH_PAGE", "uuid": "p"})),
        component_line("c1", "A.1", "", ""),
        attr_line("c1", "Designator", json!("C1")),
        attr_line("c1", "Supplier Part", json!("C1")),
        attr_line("c1", "Add into BOM", json!("yes")),
    ]
    .join("\n");
    let staged = parse_upload(&cfg, "page.dat", stream.as_bytes()).unwrap();
    assert_eq!(staged.kind, "jlc_project");
    assert_eq!(staged.detected_format, "jlc_esch");

    // 普通文本 + 未知扩展名 → 按 CSV 处理
    let staged = parse_upload(&cfg, "data.dat", "位号,数值或型号\nC1,10uF\n".as_bytes()).unwrap();
    assert_eq!(staged.kind, "table");
    assert_eq!(staged.detected_format, "csv");
}

#[test]
fn epro2_three_boards_with_two_images_preserves_originals_and_renders_missing_board() {
    let stream = ["aa", "bb", "cc"].map(|id| format!(r#"{{"type":"DOCHEAD"}}||{{"docType":"PCB","uuid":"{id}"}}|
{{"type":"META"}}||{{"title":"PCB-{id}"}}|
{{"type":"POLY"}}||{{"layerId":11,"path":["R",0,0,1000,1000]}}|"#)).join("\n");
    let zip = build_zip(&[("main.epru", stream.as_bytes()), ("IMAGE/cc.webp", b"original-c"), ("IMAGE/AA.webp", b"original-a")]);
    let staged = parse_upload(&test_cfg(), "multi.epro2", &zip).unwrap();
    assert_eq!(staged.assets.len(), 3);
    assert_eq!(staged.blobs[0].data, b"original-c");
    assert_eq!(staged.blobs[1].data, b"original-a");
    assert_eq!(staged.assets[2].doc_uuid, "bb");
    assert_eq!(staged.assets[2].name, "PCB-bb");
    assert!(staged.blobs[2].data.starts_with(b"<svg"));
}

#[test]
fn native_schematic_bom_formats() {
    let fixtures = [
        ("legacy.sch", "kicad_legacy", "EESchema Schematic File Version 4\n$Comp\nF 0 \"R1\" H\nF 1 \"10k\" H\nF 2 \"Lib:0603\" H\n$EndComp"),
        ("sim.asc", "ltspice_sch", "Version 4\nSHEET 1 880 680\nSYMBOL res 80 64 R0\nSYMATTR InstName R1\nSYMATTR Value 10k"),
        ("gschem.sch", "geda_sch", "v 20130925 2\nC 10 20 1 0 0 resistor-1.sym\n{\nrefdes=R1\nvalue=10k\n}"),
        ("board.json","easyeda_pcb",r#"{"head":{"docType":"3"},"shape":["LIB~12~33~package`0603`#@$TEXT~P~0~0~0~0~0~0~0~0~R1#@$TEXT~N~0~0~0~0~0~0~0~0~10k"]}"#),
        ("sheet.json","easyeda_sch",r#"{"head":{"docType":1},"shape":["LIB~12~33~package`0603`#@$T~P~123~45~0~blue~Arial~7pt~normal~normal~~comment~R1~1~start~gge123~0#@$T~N~123~60~0~blue~Arial~7pt~normal~normal~~comment~10k~1~start~gge234~0"]}"#),
    ];
    for (name,format,text) in fixtures {
        let staged=parse_upload(&test_cfg(), name,text.as_bytes()).unwrap();
        assert_eq!(staged.detected_format,format);
        let rows=staged.jlc_items.unwrap();
        assert_eq!(rows.len(),1);
        assert_eq!(rows[0].designators,"R1");
        assert_eq!(rows[0].value,"10k");
    }
    assert!(parse_upload(&test_cfg(),"invalid.json",b"{}").is_err());
}

#[test]
fn pcb_panel_and_connectivity() {
    let stream = r#"{"type":"DOCHEAD"}||{"docType":"PCB","uuid":"abc"}|
{"type":"PANELIZE"}||{"on":true,"row":2,"column":1,"rowSpacing":10}|
{"type":"POLY"}||{"layerId":11,"path":["R",0,0,1000,500]}|
{"type":"LINE"}||{"layerId":1,"netName":"TX","startX":10,"startY":20,"endX":30,"endY":40}|
{"type":"VIA"}||{"netName":"TX","centerX":10,"centerY":20,"viaDiameter":8}|
{"type":"POUR","id":"zone"}||{"layerId":15,"netName":"TX"}|
{"type":"POURED","id":"[\"POURED\",\"zone\"]"}||{"pourFill":[{"path":[[10,20,"L",15,30,25,30]]}]}|"#;
    let parsed=jlc::parse_jlc_streams(&[stream]).unwrap();
    let model=parsed.board_model.unwrap();
    assert_eq!(model["offsets"].as_array().unwrap().len(),2);
    assert!((model["offsets"][1][1].as_f64().unwrap()-12.954).abs()<0.001);
    assert_eq!(model["pins"][0][2],"TX");
    assert_eq!(model["trace_nets"][0],"TX");
    assert!(model["zones"][0][2].as_str().unwrap().starts_with("M2.5400 5.0800"));
    assert!(std::str::from_utf8(&parsed.assets[0].data).unwrap().contains("<use href="));
    let disabled = stream.replace("\"on\":true","\"on\":false");
    assert!(jlc::parse_jlc_streams(&[&disabled]).unwrap().board_model.unwrap()["offsets"].is_null());
}

#[test]
fn extra_eda_formats() {
    let fz = r#"<module><instances><instance moduleIdRef="Resistor"><title>R1</title><property name="resistance" value="10k"/></instance></instances></module>"#;
    for (file,body) in [
        ("a.fz",fz),
        ("a.xml",r#"<export><components><comp ref="R1"><value>10k</value></comp></components></export>"#),
        ("a.ipc2581",r#"<IPC-2581><ECAD><CadData><Step><Component refDes="R1" packageRef="0603" part="10k"/></Step></CadData></ECAD></IPC-2581>"#),
        ("a.net","(export (components (comp (ref R1) (value 10k) (footprint Lib:0603))))"),
        ("pads.net","*PADS-PCB*\n*PART*\nR1 10k@0603\n*NET*\n*END*"),
        ("protel.tel","[\nR1\n0603\n10k\n]\n"),
    ] {
        let staged = parse_upload(&test_cfg(),file,body.as_bytes()).unwrap();
        let rows=staged.jlc_items.unwrap();
        assert_eq!(rows[0].value,"10k","{file}");
        assert_eq!(rows[0].designators,"R1");
    }
    let packed=build_zip(&[("parts/a.fzp",b"ignored"),("design.fz",fz.as_bytes())]);
    assert_eq!(parse_upload(&test_cfg(),"test.fzz",&packed).unwrap().detected_format,"fritzing");
}

#[test]
fn kicad_routes_and_rotated_pad_share_net() {
    let board = br#"(kicad_pcb (net 1 "TX")
      (gr_rect (start 10 20) (end 30 40) (layer "Edge.Cuts"))
      (footprint "R0603" (at 20 30 90) (property "Reference" "R1") (property "Value" "1k")
        (pad "1" smd rect (at 1 0 90) (size 1 1) (pinfunction "IO0") (net 1 "TX")))
      (segment (start 20 29) (end 25 29) (width 0.2) (layer "F.Cu") (net 1)))"#;
    let parsed=parse_upload(&test_cfg(),"board.kicad_pcb",board).unwrap();
    let model=parsed.board_model.unwrap();
    assert_eq!(parsed.assets[0].doc_uuid,"board-0");
    assert_eq!(model["pins"][0][2],"TX");
    assert_eq!(model["trace_nets"][0],"TX");
    assert_eq!(model["pin_names"][0],"IO0");
    assert_eq!(model["pads"][0][1],model["traces"][0][1]);
}
