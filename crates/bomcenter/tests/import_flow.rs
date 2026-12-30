//! 导入端到端集成测试：multipart 上传 → 预览 → JSON 预览切换 → HTTP 提交 →
//! 数据库校验 → 工程 GET 校验；以及覆盖/合并、错误码、回滚、暂存 TTL 等。

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use bomcenter::api_types::{ImportCommitResponse, PreviewResponse};
use bomcenter::build_app;
use bomcenter::config::Config;
use bomcenter::db;
use bomcenter::import::staging::{self, StagedData};
use bomcenter::state::AppState;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::time::{Duration, SystemTime};
use tempfile::TempDir;
use tower::ServiceExt;

// ---------------------------------------------------------------------------
// 测试环境与请求辅助
// ---------------------------------------------------------------------------

struct TestEnv {
    _dir: TempDir,
    cfg: Config,
    pool: SqlitePool,
    app: Router,
}

impl TestEnv {
    async fn new() -> Self {
        Self::with_max_upload(32 * 1024 * 1024).await
    }

    async fn with_max_upload(max_upload_bytes: usize) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = Config::for_tests(dir.path().to_path_buf(), dir.path().join("web"));
        cfg.max_upload_bytes = max_upload_bytes;
        std::fs::create_dir_all(cfg.data_dir.join("staging")).unwrap();
        let db_path = cfg.data_dir.join("bomcenter.db");
        let pool = db::init_pool(&db_path).await.unwrap();
        let state = AppState::new(cfg.clone(), pool.clone());
        let app = build_app(state);
        Self {
            _dir: dir,
            cfg,
            pool,
            app,
        }
    }
}

const BOUNDARY: &str = "----bomcenterTestBoundary7MA4YWxk";

fn field_part(name: &str, filename: Option<&str>, value: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    match filename {
        Some(file) => out.extend_from_slice(
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"{file}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
            )
            .as_bytes(),
        ),
        None => out.extend_from_slice(
            format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n")
                .as_bytes(),
        ),
    }
    out.extend_from_slice(value);
    out.extend_from_slice(b"\r\n");
    out
}

fn multipart_body(
    filename: &str,
    content: &[u8],
    sheet: Option<&str>,
    header_row: Option<&str>,
) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&field_part("file", Some(filename), content));
    if let Some(sheet) = sheet {
        body.extend_from_slice(&field_part("sheet", None, sheet.as_bytes()));
    }
    if let Some(header_row) = header_row {
        body.extend_from_slice(&field_part("header_row", None, header_row.as_bytes()));
    }
    body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
    body
}

fn multipart_request_with_content_length(
    body: Vec<u8>,
    content_length: Option<u64>,
) -> Request<Body> {
    let mut builder = Request::builder()
        .method("POST")
        .uri("/api/import/preview")
        .header(
            "content-type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        );
    if let Some(length) = content_length {
        builder = builder.header("content-length", length);
    }
    builder.body(Body::from(body)).unwrap()
}

fn multipart_request(
    filename: &str,
    content: &[u8],
    sheet: Option<&str>,
    header_row: Option<&str>,
) -> Request<Body> {
    let body = multipart_body(filename, content, sheet, header_row);
    let length = body.len() as u64;
    multipart_request_with_content_length(body, Some(length))
}

fn post_json(uri: &str, body: &Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(body).unwrap()))
        .unwrap()
}

async fn send(app: &Router, req: Request<Body>) -> (StatusCode, Vec<u8>) {
    let response = app.clone().oneshot(req).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, bytes)
}

async fn send_json(app: &Router, req: Request<Body>) -> (StatusCode, Value) {
    let (status, bytes) = send(app, req).await;
    let value: Value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|e| panic!("响应不是合法 JSON: {e}; body={}", String::from_utf8_lossy(&bytes)));
    (status, value)
}

async fn upload_ok(app: &Router, filename: &str, content: &[u8]) -> PreviewResponse {
    let (status, value) = send_json(app, multipart_request(filename, content, None, None)).await;
    assert_eq!(status, StatusCode::OK, "上传预览失败: {value}");
    serde_json::from_value(value).unwrap()
}

async fn json_preview(app: &Router, payload: &Value) -> (StatusCode, Value) {
    send_json(app, post_json("/api/import/preview", payload)).await
}

async fn commit(
    app: &Router,
    token: &str,
    project: &str,
    description: &str,
    mode: &str,
    target_project_id: Option<i64>,
    mapping: Option<&Value>,
    attribute_columns: Option<&[usize]>,
    sheet: Option<&str>,
    header_row: Option<usize>,
) -> (StatusCode, Value) {
    let mut body = serde_json::Map::new();
    body.insert("token".into(), json!(token));
    body.insert("project".into(), json!({"name": project, "description": description}));
    body.insert("mode".into(), json!(mode));
    body.insert("target_project_id".into(), json!(target_project_id));
    if let Some(sheet) = sheet {
        body.insert("sheet".into(), json!(sheet));
    }
    if let Some(header_row) = header_row {
        body.insert("header_row".into(), json!(header_row));
    }
    if let Some(mapping) = mapping {
        body.insert("mapping".into(), mapping.clone());
    }
    if let Some(cols) = attribute_columns {
        body.insert("attribute_columns".into(), json!(cols));
    }
    send_json(app, post_json("/api/import/commit", &Value::Object(body))).await
}

// ---------------------------------------------------------------------------
// 测试夹具
// ---------------------------------------------------------------------------

/// 主 CSV：带属性列“耐压”，R1/R2 共享 LCSC 料号（提交时合并为一行）。
const MAIN_CSV: &str = concat!(
    "序号,数量,位号,数值或型号,封装,厂家型号,厂家,立创料号,装配,确认状态,备注,耐压\n",
    "1,3,\"C1,C2,C3\",10uF,C0805,HGC0805R5106K500NSLJ,Chinocera(华瓷),C22367830,装配,已选型,,50V\n",
    "2,1,R1,10kΩ 50V X7R ±10%,R0805,0805W8F1002T5E,UNI-ROYAL(厚声),C17414,装配,已选型,备注A,\n",
    "3,1,R2,10kΩ,R0805,0805W8F1002T5E,UNI-ROYAL(厚声),C17414,装配,已选型,备注B,\n",
);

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

fn rec(rtype: &str, id: Option<&str>, body: Value) -> String {
    let mut head = serde_json::Map::new();
    head.insert("type".to_string(), json!(rtype));
    if let Some(id) = id {
        head.insert("id".to_string(), json!(id));
    }
    format!(
        "{}||{}|",
        Value::Object(head),
        serde_json::to_string(&body).unwrap()
    )
}

fn tiny_epro2() -> Vec<u8> {
    let device_name = serde_json::to_string(&json!({
        "name": "HGC0805R5106K500NSLJ", "source": "", "uuid": "dev-c"
    }))
    .unwrap();
    let lines = vec![
        rec("DOCHEAD", None, json!({"docType": "DEVICE", "uuid": "dev-c"})),
        rec(
            "META",
            None,
            json!({
                "title": "HGC",
                "tags": ["电容", "贴片电容(MLCC)"],
                "attributes": {
                    "Value": "10uF",
                    "Supplier Part": "C22367830",
                    "Manufacturer": "Chinocera(华瓷)",
                    "Manufacturer Part": "HGC0805R5106K500NSLJ",
                    "Supplier Footprint": "0805",
                    "Supplier": "LCSC",
                    "Description": "容值:10uF;精度:±10%;额定电压:50V;温度系数:X5R;",
                    "Voltage Rating": "50V",
                    "Tolerance": "±10%",
                    "Temperature Coefficient": "X5R",
                    "Add into BOM": "yes",
                    "Designator": "C?"
                }
            }),
        ),
        rec("DOCHEAD", None, json!({"docType": "SCH_PAGE", "uuid": "page-1"})),
        rec(
            "COMPONENT",
            Some("c1"),
            json!({"partId": "HGC0805R5106K500NSLJ.1", "attrs": {"DeviceName": device_name}}),
        ),
        rec(
            "ATTR",
            Some("a1"),
            json!({"parentId": "c1", "key": "Designator", "value": "C1"}),
        ),
        rec(
            "ATTR",
            Some("a2"),
            json!({"parentId": "c1", "key": "Device", "value": "dev-c"}),
        ),
        rec(
            "COMPONENT",
            Some("c2"),
            json!({"partId": "HGC0805R5106K500NSLJ.1", "attrs": {"DeviceName": device_name}}),
        ),
        rec(
            "ATTR",
            Some("a3"),
            json!({"parentId": "c2", "key": "Designator", "value": "C2"}),
        ),
        rec(
            "ATTR",
            Some("a4"),
            json!({"parentId": "c2", "key": "Device", "value": "dev-c"}),
        ),
    ];
    let stream = lines.join("\n");
    let project2 = r#"{"title":"JLC Demo Board.epro2","editorVersion":"4.1.78"}"#;
    build_zip(&[
        ("project2.json", project2.as_bytes()),
        ("board.epru", stream.as_bytes()),
    ])
}

async fn count(pool: &SqlitePool, sql: &str) -> i64 {
    sqlx::query_scalar::<_, i64>(sql).fetch_one(pool).await.unwrap()
}

// ---------------------------------------------------------------------------
// 测试：预览 → 提交创建 → 数据库 / GET 工程校验
// ---------------------------------------------------------------------------

#[tokio::test]
async fn preview_upload_commit_create_and_verify_db_and_get_project() {
    let env = TestEnv::new().await;

    // 1) multipart 上传 CSV
    let preview = upload_ok(&env.app, "bom-test.csv", MAIN_CSV.as_bytes()).await;
    assert_eq!(preview.kind, "table");
    assert_eq!(preview.detected_format, "csv");
    assert_eq!(preview.original_name, "bom-test.csv");
    assert_eq!(preview.suggested_project_name, "bom-test");
    assert_eq!(preview.sheets, vec!["Sheet1".to_string()]);
    assert_eq!(preview.sheet.as_deref(), Some("Sheet1"));
    assert_eq!(preview.header_row, Some(0));
    assert_eq!(preview.headers.len(), 12);
    assert_eq!(preview.attribute_columns, vec![11]);
    let mapping = preview.mapping.clone().expect("表格类必须返回映射");
    assert_eq!(mapping.designator, Some(2));
    assert_eq!(mapping.qty, Some(1));
    assert_eq!(mapping.value, Some(3));
    assert_eq!(mapping.supplier_part, Some(7));
    assert_eq!(mapping.note, Some(10));
    assert_eq!(mapping.supplier, None);

    assert_eq!(preview.preview_rows.len(), 3);
    assert_eq!(preview.preview_rows[0].designators, "C1,C2,C3");
    assert_eq!(preview.preview_rows[0].qty, 3);
    assert_eq!(preview.preview_rows[0].category, "电容");
    assert_eq!(
        preview.preview_rows[0].attributes.get("耐压").map(String::as_str),
        Some("50V")
    );
    assert_eq!(
        preview.preview_rows[1].attributes.get("容差").map(String::as_str),
        Some("±10%")
    );
    assert_eq!(
        preview.preview_rows[1].attributes.get("温度系数").map(String::as_str),
        Some("X7R")
    );
    assert!(preview.items.is_none());
    assert!(preview.warnings.is_empty());
    assert_eq!(preview.stats.row_count, 3);
    assert_eq!(preview.stats.groups, 2, "R1/R2 共享 LCSC 料号");
    assert_eq!(preview.stats.designator_count, 5);
    assert_eq!(preview.stats.total_qty, 5);
    assert!(staging::is_valid_token(&preview.token));
    assert!(staging::staging_path(&env.cfg, &preview.token).exists());

    // 2) HTTP JSON 提交（create），显式传 sheet/header_row/mapping/attribute_columns
    let mapping_value = serde_json::to_value(&mapping).unwrap();
    let (status, value) = commit(
        &env.app,
        &preview.token,
        "测试工程",
        "首次导入",
        "create",
        None,
        Some(&mapping_value),
        Some(&[11]),
        Some("Sheet1"),
        Some(0),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "提交失败: {value}");
    let result: ImportCommitResponse = serde_json::from_value(value).unwrap();
    assert_eq!(result.project_name, "测试工程");
    assert_eq!(result.mode, bomcenter::api_types::ImportMode::Create);
    assert_eq!(result.parts_created, 2);
    assert_eq!(result.parts_reused, 1, "R2 复用 R1 的物料");
    assert_eq!(result.parts_updated, 0);
    assert_eq!(result.lines_created, 2, "3 行输入按物料合并成 2 个 BOM 行");
    assert_eq!(result.lines_merged, 1);
    assert_eq!(result.lines_removed, 0);
    assert_eq!(result.designator_count, 5);
    assert_eq!(result.total_qty, 5);
    assert!(result.warnings.is_empty(), "warnings={:?}", result.warnings);
    assert!(!staging::staging_path(&env.cfg, &preview.token).exists(), "提交成功后应删除暂存");

    // 3) 数据库校验
    let project_id = result.project_id;
    let (name, desc, source_type, source_file): (String, String, String, String) = sqlx::query_as(
        "SELECT name, description, source_type, source_file FROM projects WHERE id = ?",
    )
    .bind(project_id)
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(name, "测试工程");
    assert_eq!(desc, "首次导入");
    assert_eq!(source_type, "csv");
    assert_eq!(source_file, "bom-test.csv");

    assert_eq!(count(&env.pool, "SELECT COUNT(*) FROM bom_items").await, 2);
    assert_eq!(count(&env.pool, "SELECT COUNT(*) FROM parts").await, 2);

    // 电容行
    let (des, qty, asm, confirm, note, part_value, supplier_part, category_name): (
        String,
        i64,
        String,
        String,
        String,
        String,
        String,
        String,
    ) = sqlx::query_as(
        "SELECT bi.designators, bi.qty, bi.assembly, bi.confirm_status, bi.note, p.value, p.supplier_part, c.name \
         FROM bom_items bi JOIN parts p ON p.id = bi.part_id JOIN categories c ON c.id = p.category_id \
         WHERE bi.designators = 'C1,C2,C3'",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(des, "C1,C2,C3");
    assert_eq!(qty, 3);
    assert_eq!(asm, "装配");
    assert_eq!(confirm, "已选型");
    assert_eq!(note, "");
    assert_eq!(part_value, "10uF");
    assert_eq!(supplier_part, "C22367830");
    assert_eq!(category_name, "电容");

    // 电阻行（R1、R2 合并）
    let (des, qty, note): (String, i64, String) = sqlx::query_as(
        "SELECT designators, qty, note FROM bom_items WHERE designators = 'R1,R2'",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(des, "R1,R2");
    assert_eq!(qty, 2);
    assert_eq!(note, "备注A；备注B");

    // 属性定义与值：耐压/容差/温度系数均已由迁移内置（共 8 个内置属性），不应重复创建
    assert_eq!(
        count(&env.pool, "SELECT COUNT(*) FROM attribute_defs WHERE key = 'voltage_rating'").await,
        1
    );
    assert_eq!(count(&env.pool, "SELECT COUNT(*) FROM attribute_defs").await, 8);
    let voltage_defs: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT label, data_type, unit FROM attribute_defs WHERE key = 'voltage_rating'",
    )
    .fetch_all(&env.pool)
    .await
    .unwrap();
    assert_eq!(
        voltage_defs,
        vec![("耐压".to_string(), "number".to_string(), "V".to_string())]
    );

    // 电阻物料的三个属性 + 数值化
    let mut attr_rows: Vec<(String, String, String, Option<f64>)> = sqlx::query_as(
        "SELECT d.key, pa.value_text, d.data_type, pa.value_num FROM part_attributes pa \
         JOIN attribute_defs d ON d.id = pa.attribute_id JOIN parts p ON p.id = pa.part_id \
         WHERE p.dedupe_key = 'lcsc:C17414'",
    )
    .fetch_all(&env.pool)
    .await
    .unwrap();
    attr_rows.sort_by(|a, b| a.0.cmp(&b.0));
    let keys: Vec<&str> = attr_rows.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(keys, vec!["tempco", "tolerance", "voltage_rating"]);
    let find = |key: &str| attr_rows.iter().find(|r| r.0 == key).unwrap();
    assert_eq!(find("voltage_rating").1, "50V");
    assert_eq!(find("voltage_rating").3, Some(50.0));
    assert_eq!(find("tolerance").1, "±10%");
    assert_eq!(find("tolerance").3, Some(10.0));
    assert_eq!(find("tempco").1, "X7R");
    assert_eq!(find("tempco").3, None);
    assert_eq!(find("tempco").2, "text");

    // 电容物料只有“耐压”一个属性
    let cap_attrs: Vec<(String, String, Option<f64>)> = sqlx::query_as(
        "SELECT d.key, pa.value_text, pa.value_num FROM part_attributes pa \
         JOIN attribute_defs d ON d.id = pa.attribute_id JOIN parts p ON p.id = pa.part_id \
         WHERE p.dedupe_key = 'lcsc:C22367830'",
    )
    .fetch_all(&env.pool)
    .await
    .unwrap();
    assert_eq!(cap_attrs, vec![("voltage_rating".to_string(), "50V".to_string(), Some(50.0))]);

    // 4) GET /api/projects/{id} 端到端校验（后端业务 API 完成后应返回 200）
    let (status, bytes) = send(
        &env.app,
        Request::builder()
            .uri(format!("/api/projects/{project_id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "GET 工程详情失败: {}", String::from_utf8_lossy(&bytes));
    let detail: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(detail["project"]["id"], json!(project_id));
    assert_eq!(detail["project"]["name"], json!("测试工程"));
    assert_eq!(detail["project"]["line_count"], json!(2));
    let items = detail["items"].as_array().expect("items 应为数组");
    assert_eq!(items.len(), 2);
    let cap_item = items
        .iter()
        .find(|item| item["designators"] == json!("C1,C2,C3"))
        .expect("应包含电容 BOM 行");
    assert_eq!(cap_item["qty"], json!(3));
    assert_eq!(cap_item["part"]["supplier_part"], json!("C22367830"));
    assert_eq!(cap_item["part"]["category_name"], json!("电容"));
}

// ---------------------------------------------------------------------------
// 测试：JSON 预览切换映射 / 属性列与错误码
// ---------------------------------------------------------------------------

#[tokio::test]
async fn json_preview_switches_mapping_and_reports_errors() {
    let env = TestEnv::new().await;
    let preview = upload_ok(&env.app, "bom-test.csv", MAIN_CSV.as_bytes()).await;
    let token = preview.token.clone();

    // 切换映射：不映射数量（qty 回退位号个数），把“数量”列当属性；属性列只保留“数量”
    let custom_mapping = json!({
        "designator": 2,
        "value": 3,
        "package": 4,
        "mpn": 5,
        "manufacturer": 6,
        "supplier_part": 7,
        "assembly": 8,
        "confirm_status": 9,
        "note": 10
    });
    let (status, value) = json_preview(
        &env.app,
        &json!({
            "token": token,
            "sheet": "Sheet1",
            "header_row": 0,
            "mapping": custom_mapping,
            "attribute_columns": [1, 11]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "JSON 预览失败: {value}");
    let second: PreviewResponse = serde_json::from_value(value).unwrap();
    assert_eq!(second.token, token, "JSON 预览沿用同一 token");
    assert_eq!(second.kind, "table");
    let mapping = second.mapping.unwrap();
    assert_eq!(mapping.qty, None);
    assert_eq!(mapping.designator, Some(2));
    assert_eq!(second.attribute_columns, vec![1, 11]);
    assert_eq!(second.preview_rows[0].qty, 3, "未映射数量时取位号个数");
    assert_eq!(
        second.preview_rows[0].attributes.get("数量").map(String::as_str),
        Some("3")
    );
    assert_eq!(
        second.preview_rows[0].attributes.get("耐压").map(String::as_str),
        Some("50V")
    );
    // 映射切换后统计同步变化：R1/R2 无 LCSC? 仍映射 supplier_part → groups 仍 2
    assert_eq!(second.stats.designator_count, 5);

    // 未映射供应商料号时，groups 按 value+package+manufacturer 合并
    let (status, value) = json_preview(
        &env.app,
        &json!({
            "token": token,
            "mapping": {"designator": 2, "qty": 1, "value": 3, "package": 4, "manufacturer": 6},
            "attribute_columns": []
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "JSON 预览失败: {value}");
    let third: PreviewResponse = serde_json::from_value(value).unwrap();
    assert_eq!(third.attribute_columns, Vec::<usize>::new());
    assert_eq!(
        third.stats.groups, 3,
        "R1 的 value 与 R2 不同（10kΩ 50V X7R ±10% vs 10kΩ），不映射立创料号时按 value+package+manufacturer 分为 3 组"
    );
    assert!(third.preview_rows[0].attributes.is_empty());

    // 非法 token 格式 → 400 INVALID_TOKEN
    let (status, value) = json_preview(&env.app, &json!({"token": "../../etc/passwd"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"]["code"], "INVALID_TOKEN");
    let (status, value) = json_preview(
        &env.app,
        &json!({"token": "00000000-0000-4000-8000-000000000000"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"]["code"], "TOKEN_EXPIRED");

    // 越界映射 / 属性列 / sheet / header_row
    let (status, value) = json_preview(
        &env.app,
        &json!({"token": token, "mapping": {"designator": 99}}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"]["code"], "INVALID_MAPPING");

    let (status, value) = json_preview(
        &env.app,
        &json!({"token": token, "attribute_columns": [0, 999]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"]["code"], "INVALID_MAPPING");

    let (status, value) = json_preview(
        &env.app,
        &json!({"token": token, "sheet": "NotThere"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"]["code"], "INVALID_SHEET");

    let (status, value) = json_preview(
        &env.app,
        &json!({"token": token, "header_row": 999}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"]["code"], "INVALID_HEADER_ROW");
}

// ---------------------------------------------------------------------------
// 测试：create 重名冲突 / replace / merge
// ---------------------------------------------------------------------------

#[tokio::test]
async fn create_conflict_replace_and_merge_modes() {
    let env = TestEnv::new().await;

    // 首次 create
    let preview = upload_ok(&env.app, "bom1.csv", MAIN_CSV.as_bytes()).await;
    let mapping_value = serde_json::to_value(preview.mapping.clone().unwrap()).unwrap();
    let (status, value) = commit(
        &env.app,
        &preview.token,
        "工程A",
        "首次导入",
        "create",
        None,
        Some(&mapping_value),
        Some(&[11]),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "首次创建失败: {value}");
    let created: ImportCommitResponse = serde_json::from_value(value).unwrap();
    let project_id = created.project_id;
    assert_eq!(created.lines_created, 2);
    assert_eq!(created.lines_merged, 1);

    // 同名（不区分大小写）create → 409 PROJECT_NAME_EXISTS + details.existing_project_id
    let preview2 = upload_ok(&env.app, "bom2.csv", MAIN_CSV.as_bytes()).await;
    let mapping_value2 = serde_json::to_value(preview2.mapping.clone().unwrap()).unwrap();
    let (status, value) = commit(
        &env.app,
        &preview2.token,
        "工程a",
        "",
        "create",
        None,
        Some(&mapping_value2),
        Some(&[11]),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(value["error"]["code"], "PROJECT_NAME_EXISTS");
    assert_eq!(value["error"]["details"]["existing_project_id"], json!(project_id));
    // 失败后暂存保留，可换模式重试同一 token
    assert!(staging::staging_path(&env.cfg, &preview2.token).exists());

    // 用同一 token 以 replace 模式覆盖（description 为空 → 保留原值；工程名保持“工程A”）
    let (status, value) = commit(
        &env.app,
        &preview2.token,
        "新名字会被忽略",
        "",
        "replace",
        Some(project_id),
        Some(&mapping_value2),
        Some(&[11]),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "覆盖失败: {value}");
    let replaced: ImportCommitResponse = serde_json::from_value(value).unwrap();
    assert_eq!(replaced.project_id, project_id);
    assert_eq!(replaced.project_name, "工程A", "覆盖不改工程名");
    assert_eq!(replaced.lines_removed, 2, "清空旧的 2 个 BOM 行");
    assert_eq!(replaced.lines_created, 2);
    assert_eq!(replaced.lines_merged, 1);
    assert_eq!(replaced.parts_created, 0, "物料已存在，全部复用");
    assert_eq!(replaced.parts_reused, 3);
    assert!(!staging::staging_path(&env.cfg, &preview2.token).exists());

    let (name, desc, source_file): (String, String, String) = sqlx::query_as(
        "SELECT name, description, source_file FROM projects WHERE id = ?",
    )
    .bind(project_id)
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(name, "工程A");
    assert_eq!(desc, "首次导入", "description 为空时保留原值");
    assert_eq!(source_file, "bom2.csv");
    assert_eq!(count(&env.pool, "SELECT COUNT(*) FROM bom_items").await, 2);
    assert_eq!(count(&env.pool, "SELECT COUNT(*) FROM parts").await, 2);

    // merge：新增 C4 + 合并已有 R 物料（R2 命中原有 R1,R2）
    let merge_csv = concat!(
        "位号,数量,数值或型号,封装,厂家型号,厂家,立创料号\n",
        "C4,1,1uF,C0805,CL21B105KBFNNNE,SAMSUNG(三星),C28323\n",
        "R2,2,10kΩ,R0805,0805W8F1002T5E,UNI-ROYAL(厚声),C17414\n",
    );
    let preview3 = upload_ok(&env.app, "bom3.csv", merge_csv.as_bytes()).await;
    assert_eq!(preview3.stats.groups, 2);
    let mapping3 = serde_json::to_value(preview3.mapping.clone().unwrap()).unwrap();
    let (status, value) = commit(
        &env.app,
        &preview3.token,
        "忽略",
        "合并更新",
        "merge",
        Some(project_id),
        Some(&mapping3),
        Some(&[]),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "合并失败: {value}");
    let merged: ImportCommitResponse = serde_json::from_value(value).unwrap();
    assert_eq!(merged.project_id, project_id);
    assert_eq!(merged.project_name, "工程A");
    assert_eq!(merged.lines_created, 1, "C4 新增一行");
    assert_eq!(merged.lines_merged, 1, "R 命中已有 BOM 行");
    assert_eq!(merged.lines_removed, 0);
    assert_eq!(merged.parts_created, 1);
    assert_eq!(merged.parts_reused, 1);
    assert_eq!(merged.designator_count, 2, "本次导入行位号 C4,R2");
    assert_eq!(merged.total_qty, 3);

    let (desc,): (String,) = sqlx::query_as("SELECT description FROM projects WHERE id = ?")
        .bind(project_id)
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(desc, "合并更新");

    // R 行合并后：位号 R1,R2 去重，数量 2 + 2 = 4，备注保留原有拼接
    let (des, qty, note): (String, i64, String) = sqlx::query_as(
        "SELECT designators, qty, note FROM bom_items WHERE part_id = (SELECT id FROM parts WHERE dedupe_key = 'lcsc:C17414')",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(des, "R1,R2");
    assert_eq!(qty, 4);
    assert_eq!(note, "备注A；备注B");
    assert_eq!(count(&env.pool, "SELECT COUNT(*) FROM bom_items").await, 3);
    assert_eq!(count(&env.pool, "SELECT COUNT(*) FROM parts").await, 3);

    // 缺 target_project_id → 400；目标不存在 → 404
    let preview4 = upload_ok(&env.app, "bom4.csv", merge_csv.as_bytes()).await;
    let mapping4 = serde_json::to_value(preview4.mapping.clone().unwrap()).unwrap();
    let (status, value) = commit(
        &env.app,
        &preview4.token,
        "x",
        "",
        "merge",
        None,
        Some(&mapping4),
        Some(&[]),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"]["code"], "TARGET_PROJECT_REQUIRED");

    let (status, value) = commit(
        &env.app,
        &preview4.token,
        "x",
        "",
        "replace",
        Some(999_999),
        Some(&mapping4),
        Some(&[]),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(value["error"]["code"], "PROJECT_NOT_FOUND");
    assert!(staging::staging_path(&env.cfg, &preview4.token).exists());

    // create 空工程名 → 400 INVALID_PROJECT_NAME
    let (status, value) = commit(
        &env.app,
        &preview4.token,
        "   ",
        "",
        "create",
        None,
        Some(&mapping4),
        Some(&[]),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"]["code"], "INVALID_PROJECT_NAME");
}

// ---------------------------------------------------------------------------
// 测试：嘉立创 .epro2 端到端
// ---------------------------------------------------------------------------

#[tokio::test]
async fn jlc_epro2_preview_json_and_commit() {
    let env = TestEnv::new().await;
    let zip_bytes = tiny_epro2();

    let preview = upload_ok(&env.app, "board.epro2", &zip_bytes).await;
    assert_eq!(preview.kind, "jlc_project");
    assert_eq!(preview.detected_format, "jlc_epro2");
    assert_eq!(preview.original_name, "board.epro2");
    assert_eq!(preview.suggested_project_name, "JLC Demo Board");
    assert!(preview.sheets.is_empty());
    assert_eq!(preview.sheet, None);
    assert_eq!(preview.header_row, None);
    assert!(preview.headers.is_empty());
    assert_eq!(preview.mapping, None);
    assert!(preview.attribute_columns.is_empty());
    assert!(preview.preview_rows.is_empty());
    let items = preview.items.clone().expect("jlc 应返回 items");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].designators, "C1,C2");
    assert_eq!(items[0].qty, 2);
    assert_eq!(items[0].value, "10uF");
    assert_eq!(items[0].package, "0805");
    assert_eq!(items[0].supplier_part, "C22367830");
    assert_eq!(items[0].category, "电容");
    assert_eq!(items[0].attributes.get("耐压").map(String::as_str), Some("50V"));
    assert_eq!(items[0].attributes.get("容差").map(String::as_str), Some("±10%"));
    assert_eq!(
        items[0].attributes.get("温度系数").map(String::as_str),
        Some("X5R")
    );
    assert_eq!(preview.stats.row_count, 2);
    assert_eq!(preview.stats.groups, 1);
    assert_eq!(preview.stats.designator_count, 2);
    assert_eq!(preview.stats.total_qty, 2);
    // DOCTYPE 是 [Content_Types] 之外的多余条目？不会：zip 内仅 project2.json + board.epru
    // JSON 预览同一 token（嘉立创类忽略表格选项）
    let (status, value) = json_preview(
        &env.app,
        &json!({"token": preview.token, "sheet": "ignored", "mapping": {"designator": 0}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "jlc JSON 预览失败: {value}");
    let again: PreviewResponse = serde_json::from_value(value).unwrap();
    assert_eq!(again.token, preview.token);
    assert_eq!(again.kind, "jlc_project");
    assert_eq!(again.items.unwrap().len(), 1);
    assert_eq!(again.stats.groups, 1);

    // 提交 create
    let (status, value) = commit(
        &env.app,
        &preview.token,
        "JLC工程",
        "来自 epro2",
        "create",
        None,
        None,
        None,
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "jlc 提交失败: {value}");
    let result: ImportCommitResponse = serde_json::from_value(value).unwrap();
    assert_eq!(result.project_name, "JLC工程");
    assert_eq!(result.parts_created, 1);
    assert_eq!(result.parts_reused, 0);
    assert_eq!(result.lines_created, 1);
    assert_eq!(result.lines_merged, 0);
    assert_eq!(result.lines_removed, 0);
    assert_eq!(result.designator_count, 2);
    assert_eq!(result.total_qty, 2);
    assert!(!staging::staging_path(&env.cfg, &preview.token).exists());

    let (source_type, source_file, desc): (String, String, String) = sqlx::query_as(
        "SELECT source_type, source_file, description FROM projects WHERE id = ?",
    )
    .bind(result.project_id)
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(source_type, "jlc_epro2");
    assert_eq!(source_file, "board.epro2");
    assert_eq!(desc, "来自 epro2");

    let (des, qty): (String, i64) =
        sqlx::query_as("SELECT designators, qty FROM bom_items WHERE project_id = ?")
            .bind(result.project_id)
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(des, "C1,C2");
    assert_eq!(qty, 2);

    let (part_value, supplier_part, category_name): (String, String, String) = sqlx::query_as(
        "SELECT p.value, p.supplier_part, c.name FROM parts p \
         JOIN categories c ON c.id = p.category_id WHERE p.dedupe_key = 'lcsc:C22367830'",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(part_value, "10uF");
    assert_eq!(supplier_part, "C22367830");
    assert_eq!(category_name, "电容");

    let attrs: Vec<(String, String, Option<f64>)> = sqlx::query_as(
        "SELECT d.key, pa.value_text, pa.value_num FROM part_attributes pa \
         JOIN attribute_defs d ON d.id = pa.attribute_id JOIN parts p ON p.id = pa.part_id \
         WHERE p.dedupe_key = 'lcsc:C22367830' ORDER BY d.key",
    )
    .fetch_all(&env.pool)
    .await
    .unwrap();
    assert_eq!(
        attrs,
        vec![
            ("tempco".to_string(), "X5R".to_string(), None),
            ("tolerance".to_string(), "±10%".to_string(), Some(10.0)),
            ("voltage_rating".to_string(), "50V".to_string(), Some(50.0)),
        ]
    );
}

// ---------------------------------------------------------------------------
// 测试：事务回滚与 NO_VALID_ROWS
// ---------------------------------------------------------------------------

#[tokio::test]
async fn commit_rolls_back_on_business_error_and_preserves_staging() {
    let env = TestEnv::new().await;
    let token = staging::new_token();

    let mut good = bomcenter::api_types::PreviewRow::empty(1);
    good.designators = "C1".to_string();
    good.qty = 1;
    good.value = "10uF".to_string();
    good.category = "电容".to_string();

    let mut bad = bomcenter::api_types::PreviewRow::empty(2);
    bad.designators = "C99".to_string();
    bad.qty = -5; // 非法数量
    bad.value = "1uF".to_string();
    bad.category = "电容".to_string();

    let staged = StagedData::jlc(
        "jlc_epro2",
        "rollback.epro2".to_string(),
        "回滚工程".to_string(),
        vec![good, bad],
        Vec::new(),
        bomcenter::api_types::PreviewStats {
            row_count: 2,
            groups: 2,
            designator_count: 2,
            total_qty: 1,
        },
    );
    staging::save_staged(&env.cfg, &token, &staged).unwrap();

    let (status, value) = commit(
        &env.app,
        &token,
        "回滚工程",
        "",
        "create",
        None,
        None,
        None,
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"]["code"], "INVALID_QTY");

    // 事务回滚：工程/物料/BOM 行/新分类都没有写入
    assert_eq!(count(&env.pool, "SELECT COUNT(*) FROM projects").await, 0);
    assert_eq!(count(&env.pool, "SELECT COUNT(*) FROM parts").await, 0);
    assert_eq!(count(&env.pool, "SELECT COUNT(*) FROM bom_items").await, 0);
    assert_eq!(count(&env.pool, "SELECT COUNT(*) FROM categories").await, 13);
    assert_eq!(count(&env.pool, "SELECT COUNT(*) FROM part_attributes").await, 0);
    // 暂存文件保留，可重试
    assert!(staging::staging_path(&env.cfg, &token).exists());

    // NO_VALID_ROWS：只有表头的 CSV 可预览但提交 400
    let header_only = "位号,数量,数值或型号\n";
    let preview = upload_ok(&env.app, "empty.csv", header_only.as_bytes()).await;
    assert_eq!(preview.stats.row_count, 0);
    assert!(preview.preview_rows.is_empty());
    let mapping_value = serde_json::to_value(preview.mapping.clone().unwrap()).unwrap();
    let (status, value) = commit(
        &env.app,
        &preview.token,
        "空工程",
        "",
        "create",
        None,
        Some(&mapping_value),
        Some(&[]),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"]["code"], "NO_VALID_ROWS");
    assert!(staging::staging_path(&env.cfg, &preview.token).exists());
    assert_eq!(count(&env.pool, "SELECT COUNT(*) FROM projects").await, 0);
}

// ---------------------------------------------------------------------------
// 测试：暂存 TTL、清理与 TOKEN 校验
// ---------------------------------------------------------------------------

#[tokio::test]
async fn staging_ttl_cleanup_and_token_validation() {
    let env = TestEnv::new().await;
    let preview = upload_ok(&env.app, "bom.csv", MAIN_CSV.as_bytes()).await;
    let token = preview.token.clone();

    // 把暂存文件 mtime 改到 TTL（3600 秒）之前 → 预览时报 TOKEN_EXPIRED 并删除文件
    let path = staging::staging_path(&env.cfg, &token);
    let old = SystemTime::now() - Duration::from_secs(7200);
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_times(std::fs::FileTimes::new().set_modified(old)).unwrap();
    let (status, value) = json_preview(&env.app, &json!({"token": token})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"]["code"], "TOKEN_EXPIRED");
    assert!(!path.exists(), "过期文件应被清理");

    let (status, value) = json_preview(&env.app, &json!({"token": token})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"]["code"], "TOKEN_EXPIRED");

    // 预览时顺带清理 staging 目录里的过期文件（含非本次 token 的文件）
    let stale_token = staging::new_token();
    let stale_path = staging::staging_path(&env.cfg, &stale_token);
    std::fs::write(&stale_path, b"{}").unwrap();
    let stale_file = std::fs::File::options().write(true).open(&stale_path).unwrap();
    stale_file
        .set_times(std::fs::FileTimes::new().set_modified(old))
        .unwrap();
    let _fresh = upload_ok(&env.app, "bom.csv", MAIN_CSV.as_bytes()).await;
    assert!(!stale_path.exists(), "过期暂存文件应在下次预览时被清理");

    // 非法 token 格式：路径穿越 / 大写 / 非 UUID
    for bad_token in ["../bomcenter.db", "ABC", "00000000000000000000000000000000", "ZZZZZZZZ-ZZZZ-4ZZZ-8ZZZ-ZZZZZZZZZZZZ"] {
        let (status, value) = json_preview(&env.app, &json!({"token": bad_token})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "token={bad_token}");
        assert_eq!(value["error"]["code"], "INVALID_TOKEN", "token={bad_token}");
    }
}

// ---------------------------------------------------------------------------
// 测试：multipart 细节（sheet/header_row 字段、大小限制与请求校验）
// ---------------------------------------------------------------------------

#[tokio::test]
async fn multipart_options_and_request_validation() {
    let env = TestEnv::new().await;
    let csv = concat!(
        "BOM 导出,,,\n",
        ",,,\n",
        "位号,数量,数值或型号,立创料号\n",
        "C1,1,10uF,C1\n",
    );

    // 不指定 header_row：自动探测第 2 行
    let (status, value) = send_json(&env.app, multipart_request("titled.csv", csv.as_bytes(), None, None)).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let auto: PreviewResponse = serde_json::from_value(value).unwrap();
    assert_eq!(auto.header_row, Some(2));
    assert_eq!(auto.headers[0], "位号");
    assert_eq!(auto.preview_rows.len(), 1);

    // 显式 header_row 与 sheet 字段
    let (status, value) = send_json(
        &env.app,
        multipart_request("titled.csv", csv.as_bytes(), Some("Sheet1"), Some("2")),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let explicit: PreviewResponse = serde_json::from_value(value).unwrap();
    assert_eq!(explicit.header_row, Some(2));
    assert_eq!(explicit.sheet.as_deref(), Some("Sheet1"));
    assert!(staging::staging_path(&env.cfg, &explicit.token).exists());

    // header_row 非数字 → 400 INVALID_HEADER_ROW
    let (status, value) = send_json(
        &env.app,
        multipart_request("titled.csv", csv.as_bytes(), None, Some("abc")),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"]["code"], "INVALID_HEADER_ROW");

    // 不存在的 sheet → 400 INVALID_SHEET
    let (status, value) = send_json(
        &env.app,
        multipart_request("titled.csv", csv.as_bytes(), Some("Nope"), None),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"]["code"], "INVALID_SHEET");

    // 缺少 file 字段 → 400 INVALID_FILE
    let no_file = {
        let mut body = field_part("sheet", None, b"Sheet1");
        body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
        let length = body.len() as u64;
        multipart_request_with_content_length(body, Some(length))
    };
    let (status, value) = send_json(&env.app, no_file).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"]["code"], "INVALID_FILE");

    // 不支持的 Content-Type → 415
    let req = Request::builder()
        .method("POST")
        .uri("/api/import/preview")
        .header("content-type", "text/plain")
        .body(Body::from("hello"))
        .unwrap();
    let (status, value) = send_json(&env.app, req).await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(value["error"]["code"], "UNSUPPORTED_MEDIA_TYPE");

    // 旧版 eprj2 → 415 UNSUPPORTED_EPRJ2（multipart 路径）
    let mut sqlite = Vec::from(&b"SQLite format 3\0"[..]);
    sqlite.extend_from_slice(&[0u8; 32]);
    let (status, value) = send_json(
        &env.app,
        multipart_request("old.eprj2", &sqlite, None, None),
    )
    .await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(value["error"]["code"], "UNSUPPORTED_EPRJ2");

    // Content-Length 超限预检 → 413
    let body = multipart_body("big.csv", MAIN_CSV.as_bytes(), None, None);
    let req = multipart_request_with_content_length(
        body.clone(),
        Some(env.cfg.max_upload_bytes as u64 + 1),
    );
    let (status, value) = send_json(&env.app, req).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(value["error"]["code"], "FILE_TOO_LARGE");

    // 小上限环境：实际字节超限（不提供 Content-Length，走流式累计检查）→ 413
    let small = TestEnv::with_max_upload(256).await;
    let req = multipart_request_with_content_length(
        multipart_body("big.csv", MAIN_CSV.as_bytes(), None, None),
        None,
    );
    let (status, value) = send_json(&small.app, req).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(value["error"]["code"], "FILE_TOO_LARGE");

    // 提交请求体不是合法 JSON → 400 INVALID_REQUEST
    let bad_commit = Request::builder()
        .method("POST")
        .uri("/api/import/commit")
        .header("content-type", "application/json")
        .body(Body::from("{not-json"))
        .unwrap();
    let (status, value) = send_json(&env.app, bad_commit).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"]["code"], "INVALID_REQUEST");

    // 提交未知 token → 400 TOKEN_EXPIRED
    let (status, value) = commit(
        &env.app,
        "00000000-0000-4000-8000-000000000000",
        "工程",
        "",
        "create",
        None,
        None,
        None,
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"]["code"], "TOKEN_EXPIRED");
}
