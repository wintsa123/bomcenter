//! 核心 API 集成测试：分类 / 属性 / 物料 / 工程 / BOM 行 / Facets / CSV 导出。
//!
//! 每个测试用独立的临时 PostgreSQL 库，通过 `bomcenter::build_app` + `tower::ServiceExt::oneshot`
//! 直接请求路由，不占用端口。

use axum::body::Body;
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use bomcenter::config::Config;
mod common;
use bomcenter::state::AppState;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;
use tempfile::TempDir;
use tower::ServiceExt;

// ---------------------------------------------------------------------------
// 测试脚手架
// ---------------------------------------------------------------------------

struct Resp {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Resp {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|e| {
            panic!(
                "响应不是合法 JSON（{e}）：{}",
                String::from_utf8_lossy(&self.body)
            )
        })
    }

    fn error_code(&self) -> String {
        self.json()
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(|c| c.as_str())
            .unwrap_or_else(|| {
                panic!(
                    "错误响应缺少 error.code：{}",
                    String::from_utf8_lossy(&self.body)
                )
            })
            .to_string()
    }

    fn error_message(&self) -> String {
        self.json()
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
            .unwrap_or("")
            .to_string()
    }
}

struct TestApp {
    _tmp: TempDir,
    app: axum::Router,
}

async fn setup() -> TestApp {
    let tmp = tempfile::tempdir().unwrap();
    let data_dir: PathBuf = tmp.path().join("data");
    let web_dir: PathBuf = tmp.path().join("web");
    let cfg = Config::for_tests(data_dir.clone(), web_dir);
    let pool = common::test_pool().await;
    let state = AppState::new(cfg, pool);
    TestApp {
        _tmp: tmp,
        app: common::authenticated(state).await,
    }
}

impl TestApp {
    async fn send(&self, method: Method, uri: &str, body: Option<Value>) -> Resp {
        let mut builder = Request::builder().method(method).uri(uri);
        let body = match body {
            Some(v) => {
                builder = builder.header(header::CONTENT_TYPE, "application/json");
                Body::from(serde_json::to_vec(&v).unwrap())
            }
            None => Body::empty(),
        };
        let req = builder.body(body).unwrap();
        let resp = self.app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let headers = resp.headers().clone();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes().to_vec();
        Resp {
            status,
            headers,
            body: bytes,
        }
    }

    async fn get(&self, uri: &str) -> Resp {
        self.send(Method::GET, uri, None).await
    }

    async fn post(&self, uri: &str, body: Value) -> Resp {
        self.send(Method::POST, uri, Some(body)).await
    }

    async fn patch(&self, uri: &str, body: Value) -> Resp {
        self.send(Method::PATCH, uri, Some(body)).await
    }

    async fn delete(&self, uri: &str) -> Resp {
        self.send(Method::DELETE, uri, None).await
    }

    /// GET 并断言 200，返回 JSON。
    async fn get_json(&self, uri: &str) -> Value {
        let r = self.get(uri).await;
        assert_status(&r, StatusCode::OK, &format!("GET {uri}"));
        r.json()
    }

    /// POST 并断言 201，返回 JSON。
    async fn post_created(&self, uri: &str, body: Value) -> Value {
        let r = self.post(uri, body).await;
        assert_status(&r, StatusCode::CREATED, &format!("POST {uri}"));
        r.json()
    }
}

fn assert_status(resp: &Resp, expected: StatusCode, ctx: &str) {
    assert_eq!(
        resp.status,
        expected,
        "{ctx}：期望 HTTP {}，实际 {}，响应体：{}",
        expected.as_u16(),
        resp.status.as_u16(),
        String::from_utf8_lossy(&resp.body)
    );
}

/// 百分号编码查询参数值。
fn enc(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}

/// 浮点断言（JSON 数字）。
fn approx(v: &Value, expected: f64) {
    let got = v
        .as_f64()
        .unwrap_or_else(|| panic!("不是数字：{v}（期望 {expected}）"));
    assert!(
        (got - expected).abs() < 1e-9,
        "数值不符：期望 {expected}，实际 {got}"
    );
}

/// 按名称取内置分类 id。
async fn category_id(app: &TestApp, name: &str) -> i64 {
    let cats = app.get_json("/api/categories").await;
    cats.as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("缺少分类：{name}"))["id"]
        .as_i64()
        .unwrap()
}

/// POST /api/parts 并返回 part id。
async fn create_part(app: &TestApp, body: Value) -> i64 {
    let resp = app.post_created("/api/parts", body).await;
    resp["part"]["id"].as_i64().unwrap()
}

/// 从 PartListResponse 取 id 列表。
fn item_ids(resp: &Value) -> Vec<i64> {
    resp["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_i64().unwrap())
        .collect()
}

/// 创建工程并返回 id。
async fn create_project(app: &TestApp, name: &str) -> i64 {
    let resp = app
        .post_created("/api/projects", json!({ "name": name }))
        .await;
    resp["id"].as_i64().unwrap()
}

// ---------------------------------------------------------------------------
// 分类
// ---------------------------------------------------------------------------

#[tokio::test]
async fn categories_crud() {
    let app = setup().await;

    // 内置分类：13 个，按 sort_order,id 排序
    let cats = app.get_json("/api/categories").await;
    let arr = cats.as_array().unwrap();
    assert_eq!(arr.len(), 13);
    assert_eq!(arr[0]["name"], "电阻");
    assert_eq!(arr[0]["sort_order"], 10);
    assert_eq!(arr[0]["part_count"], 0);
    assert_eq!(arr[12]["name"], "机电/其他");
    let orders: Vec<i64> = arr.iter().map(|c| c["sort_order"].as_i64().unwrap()).collect();
    assert!(orders.windows(2).all(|w| w[0] <= w[1]), "分类应按 sort_order 升序");

    // 新建：name trim、sort_order 缺省 max+10
    let r = app.post("/api/categories", json!({"name": "  测试分类  "})).await;
    assert_status(&r, StatusCode::CREATED, "创建分类");
    let created = r.json();
    let new_id = created["id"].as_i64().unwrap();
    assert_eq!(created["name"], "测试分类");
    assert_eq!(created["sort_order"], 140);
    assert_eq!(created["part_count"], 0);

    // 显式 sort_order
    let r = app
        .post("/api/categories", json!({"name": "排序分类", "sort_order": 5}))
        .await;
    assert_status(&r, StatusCode::CREATED, "创建带排序的分类");
    assert_eq!(r.json()["sort_order"], 5);

    // 列表排序：sort_order=5 排最前
    let cats = app.get_json("/api/categories").await;
    assert_eq!(cats.as_array().unwrap()[0]["name"], "排序分类");

    // 重名 409
    let r = app.post("/api/categories", json!({"name": "测试分类"})).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.error_code(), "CATEGORY_NAME_EXISTS");
    assert!(!r.error_message().is_empty());

    // 空名 400
    let r = app.post("/api/categories", json!({"name": "   "})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "CATEGORY_NAME_REQUIRED");

    // PATCH：改名 + 排序
    let r = app
        .patch(
            &format!("/api/categories/{new_id}"),
            json!({"name": " 测试分类2 ", "sort_order": 15}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "修改分类");
    let updated = r.json();
    assert_eq!(updated["name"], "测试分类2");
    assert_eq!(updated["sort_order"], 15);

    // PATCH 只改排序不动名称
    let r = app
        .patch(&format!("/api/categories/{new_id}"), json!({"sort_order": 16}))
        .await;
    assert_status(&r, StatusCode::OK, "只改分类排序");
    assert_eq!(r.json()["name"], "测试分类2");
    assert_eq!(r.json()["sort_order"], 16);

    // 改名冲突 409
    let r = app
        .patch(&format!("/api/categories/{new_id}"), json!({"name": "电阻"}))
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.error_code(), "CATEGORY_NAME_EXISTS");

    // 不存在 404
    let r = app
        .patch("/api/categories/999999", json!({"name": "x"}))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "CATEGORY_NOT_FOUND");
    let r = app.delete("/api/categories/999999").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "CATEGORY_NOT_FOUND");

    // 空分类可删：204，无响应体
    let r = app.delete(&format!("/api/categories/{new_id}")).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert!(r.body.is_empty());
    let cats = app.get_json("/api/categories").await;
    assert!(cats
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["id"].as_i64().unwrap() != new_id));

    // 有物料引用的分类不可删：409 CATEGORY_IN_USE，details.part_count
    let resistor_id = category_id(&app, "电阻").await;
    let _part = create_part(
        &app,
        json!({"stock_qty": 1, "category_id": resistor_id, "value": "10kΩ", "package": "0603", "mpn": "RC0603"}),
    )
    .await;
    let cats = app.get_json("/api/categories").await;
    let resistor = cats
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"].as_i64().unwrap() == resistor_id)
        .unwrap()
        .clone();
    assert_eq!(resistor["part_count"], 1);

    let r = app.delete(&format!("/api/categories/{resistor_id}")).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.error_code(), "CATEGORY_IN_USE");
    assert_eq!(r.json()["error"]["details"]["part_count"], 1);
}

// ---------------------------------------------------------------------------
// 属性定义
// ---------------------------------------------------------------------------

#[tokio::test]
async fn attributes_crud() {
    let app = setup().await;
    let resistor_id = category_id(&app, "电阻").await;

    // 内置 8 个属性，按 sort_order,id 排序
    let attrs = app.get_json("/api/attributes").await;
    let arr = attrs.as_array().unwrap();
    assert_eq!(arr.len(), 8);
    assert_eq!(arr[0]["key"], "voltage_rating");
    assert_eq!(arr[0]["label"], "耐压");
    assert_eq!(arr[0]["data_type"], "number");
    assert_eq!(arr[0]["unit"], "V");
    assert_eq!(arr[0]["sort_order"], 10);
    assert_eq!(arr[0]["filterable"], true);
    assert_eq!(arr[0]["part_count"], 0);
    let vr_id = arr[0]["id"].as_i64().unwrap();
    let orders: Vec<i64> = arr.iter().map(|a| a["sort_order"].as_i64().unwrap()).collect();
    assert!(orders.windows(2).all(|w| w[0] <= w[1]));

    // 内置标签（默认 key 冲突）→ 409 ATTRIBUTE_KEY_EXISTS
    let r = app.post("/api/attributes", json!({"label": "耐压"})).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.error_code(), "ATTRIBUTE_KEY_EXISTS");
    assert_eq!(r.json()["error"]["details"]["key"], "voltage_rating");

    // 未知标签：slug key、text、unit 空、sort_order 500、filterable 缺省 true
    let r = app
        .post("/api/attributes", json!({"label": "Connector Type"}))
        .await;
    assert_status(&r, StatusCode::CREATED, "创建未知属性");
    let a = r.json();
    assert_eq!(a["key"], "connector_type");
    assert_eq!(a["label"], "Connector Type");
    assert_eq!(a["data_type"], "text");
    assert_eq!(a["unit"], "");
    assert_eq!(a["sort_order"], 500);
    assert_eq!(a["filterable"], true);
    assert_eq!(a["part_count"], 0);
    let connector_type_id = a["id"].as_i64().unwrap();

    // 自定义数值属性：显式 key / data_type / unit / sort_order / filterable
    let r = app
        .post(
            "/api/attributes",
            json!({"label": "自定义数值", "key": "custom_num", "data_type": "number", "unit": "V", "sort_order": 90, "filterable": false}),
        )
        .await;
    assert_status(&r, StatusCode::CREATED, "创建自定义数值属性");
    let a = r.json();
    assert_eq!(a["key"], "custom_num");
    assert_eq!(a["data_type"], "number");
    assert_eq!(a["unit"], "V");
    assert_eq!(a["sort_order"], 90);
    assert_eq!(a["filterable"], false);
    let custom_id = a["id"].as_i64().unwrap();

    // 非法输入
    let r = app
        .post("/api/attributes", json!({"label": "坏键", "key": "bad-key"}))
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "INVALID_ATTRIBUTE_KEY");
    let r = app
        .post("/api/attributes", json!({"label": "坏键2", "key": "含中文"}))
        .await;
    assert_eq!(r.error_code(), "INVALID_ATTRIBUTE_KEY");
    let r = app.post("/api/attributes", json!({"label": "  "})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "ATTRIBUTE_LABEL_REQUIRED");
    let r = app
        .post(
            "/api/attributes",
            json!({"label": "布尔属性", "key": "flag_attr", "data_type": "bool"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "INVALID_DATA_TYPE");

    // 重 key 409
    let r = app
        .post("/api/attributes", json!({"label": "另一个", "key": "voltage_rating"}))
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.error_code(), "ATTRIBUTE_KEY_EXISTS");

    // 创建带属性的物料：value_num 由 domain 规则计算，属性按 sort_order, attribute_id 排序
    let part_id = create_part(
        &app,
        json!({
            "category_id": resistor_id,
            "value": "10kΩ",
            "package": "0603",
            "mpn": "RC0603",
            "attributes": {
                "voltage_rating": "50V",
                "custom_num": "5",
                "connector_type": "2.54mm 排针"
            }
        }),
    )
    .await;
    let part = app.get_json(&format!("/api/parts/{part_id}")).await;
    let part_attrs = part["attributes"].as_array().unwrap();
    let keys: Vec<&str> = part_attrs
        .iter()
        .map(|a| a["key"].as_str().unwrap())
        .collect();
    // sort_order: voltage_rating=10, custom_num=90, connector_type=500
    assert_eq!(keys, vec!["voltage_rating", "custom_num", "connector_type"]);
    approx(&part_attrs[0]["value_num"], 50.0);
    approx(&part_attrs[1]["value_num"], 5.0);
    assert!(part_attrs[2]["value_num"].is_null());
    assert_eq!(part_attrs[2]["label"], "Connector Type");
    assert_eq!(part_attrs[0]["unit"], "V");

    // part_count 统计
    let attrs = app.get_json("/api/attributes").await;
    let arr = attrs.as_array().unwrap();
    let find_attr = |id: i64| {
        arr.iter()
            .find(|a| a["id"].as_i64().unwrap() == id)
            .unwrap()
            .clone()
    };
    assert_eq!(find_attr(vr_id)["part_count"], 1);
    assert_eq!(find_attr(custom_id)["part_count"], 1);
    assert_eq!(find_attr(connector_type_id)["part_count"], 1);

    // PATCH：单位变化 → 重算 value_num（50V 与单位 A 不匹配 → null）
    let r = app
        .patch(&format!("/api/attributes/{vr_id}"), json!({"unit": "A"}))
        .await;
    assert_status(&r, StatusCode::OK, "修改属性单位");
    let def = r.json();
    assert_eq!(def["unit"], "A");
    assert_eq!(def["part_count"], 1);
    let part = app.get_json(&format!("/api/parts/{part_id}")).await;
    let vr = part["attributes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["key"] == "voltage_rating")
        .unwrap()
        .clone();
    assert!(vr["value_num"].is_null(), "单位改为 A 后 50V 无法数值化");

    // 单位改回 V → value_num 重新算回 50
    let r = app
        .patch(&format!("/api/attributes/{vr_id}"), json!({"unit": "V"}))
        .await;
    assert_status(&r, StatusCode::OK, "改回属性单位");
    assert_eq!(r.json()["unit"], "V");
    let part = app.get_json(&format!("/api/parts/{part_id}")).await;
    let vr = part["attributes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["key"] == "voltage_rating")
        .unwrap()
        .clone();
    approx(&vr["value_num"], 50.0);

    // data_type 改为 text → value_num 置空；改回 number → 重算
    let r = app
        .patch(&format!("/api/attributes/{vr_id}"), json!({"data_type": "text"}))
        .await;
    assert_status(&r, StatusCode::OK, "修改属性数据类型为 text");
    assert_eq!(r.json()["data_type"], "text");
    let part = app.get_json(&format!("/api/parts/{part_id}")).await;
    let vr = part["attributes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["key"] == "voltage_rating")
        .unwrap()
        .clone();
    assert_eq!(vr["data_type"], "text");
    assert!(vr["value_num"].is_null());

    let r = app
        .patch(
            &format!("/api/attributes/{vr_id}"),
            json!({"data_type": "number"}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "修改属性数据类型为 number");
    let part = app.get_json(&format!("/api/parts/{part_id}")).await;
    let vr = part["attributes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["key"] == "voltage_rating")
        .unwrap()
        .clone();
    approx(&vr["value_num"], 50.0);

    // PATCH label / sort_order / filterable，不触发重算（custom_num 的 value_num 保持）
    let r = app
        .patch(
            &format!("/api/attributes/{custom_id}"),
            json!({"label": " 自定义数值2 ", "sort_order": 95, "filterable": true}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "修改属性标签等");
    let def = r.json();
    assert_eq!(def["label"], "自定义数值2");
    assert_eq!(def["sort_order"], 95);
    assert_eq!(def["filterable"], true);
    assert_eq!(def["data_type"], "number");
    assert_eq!(def["part_count"], 1);
    let part = app.get_json(&format!("/api/parts/{part_id}")).await;
    let custom = part["attributes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["key"] == "custom_num")
        .unwrap()
        .clone();
    assert_eq!(custom["label"], "自定义数值2");
    approx(&custom["value_num"], 5.0);

    // PATCH 错误分支
    let r = app
        .patch("/api/attributes/999999", json!({"label": "x"}))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "ATTRIBUTE_NOT_FOUND");
    let r = app
        .patch(&format!("/api/attributes/{custom_id}"), json!({"label": "  "}))
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "ATTRIBUTE_LABEL_REQUIRED");
    let r = app
        .patch(
            &format!("/api/attributes/{custom_id}"),
            json!({"data_type": "float"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "INVALID_DATA_TYPE");

    // DELETE 属性：级联删除该属性的物料属性值，part 仍存在
    let r = app.delete(&format!("/api/attributes/{custom_id}")).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert!(r.body.is_empty());
    let part = app.get_json(&format!("/api/parts/{part_id}")).await;
    let keys: Vec<&str> = part["attributes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, vec!["voltage_rating", "connector_type"]);
    let attrs = app.get_json("/api/attributes").await;
    assert!(attrs
        .as_array()
        .unwrap()
        .iter()
        .all(|a| a["key"] != "custom_num"));
    assert_eq!(attrs.as_array().unwrap().len(), 9);
    // 再删一次 → 404
    let r = app.delete(&format!("/api/attributes/{custom_id}")).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "ATTRIBUTE_NOT_FOUND");
}

// ---------------------------------------------------------------------------
// 物料：PATCH
// ---------------------------------------------------------------------------

#[tokio::test]
async fn parts_patch() {
    let app = setup().await;
    let resistor_id = category_id(&app, "电阻").await;
    let cap_id = category_id(&app, "电容").await;

    let p1 = create_part(
        &app,
        json!({
            "category_id": resistor_id,
            "value": "1kΩ",
            "package": "0603",
            "mpn": "RC1",
            "supplier_part": "C100",
            "description": "原描述",
            "attributes": {"voltage_rating": "50V", "tempco": "X7R"}
        }),
    )
    .await;
    let p1_before = app.get_json(&format!("/api/parts/{p1}")).await;
    let p1_updated_before = p1_before["updated_at"].as_str().unwrap().to_string();

    tokio::time::sleep(Duration::from_millis(10)).await;

    // 改字段：trim、空串清空、supplier_part 规范化
    let r = app
        .patch(
            &format!("/api/parts/{p1}"),
            json!({"value": " 2kΩ ", "description": "", "supplier_part": " c200 "}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "PATCH 物料");
    let saved = r.json();
    assert_eq!(saved["reused"], false);
    assert_eq!(saved["part"]["id"], p1);
    assert_eq!(saved["part"]["value"], "2kΩ");
    assert_eq!(saved["part"]["description"], "");
    assert_eq!(saved["part"]["supplier_part"], "C200");
    assert_eq!(saved["part"]["mpn"], "RC1", "None=不变");
    assert_eq!(saved["part"]["package"], "0603", "None=不变");
    assert_ne!(
        saved["part"]["updated_at"].as_str().unwrap(),
        p1_updated_before,
        "PATCH 应更新 updated_at"
    );

    // 属性：更新 / 新增 / 删除（null 与空串均删除）
    let r = app
        .patch(
            &format!("/api/parts/{p1}"),
            json!({"attributes": {"voltage_rating": "100V", "tolerance": "±5%", "tempco": null, "power": ""}}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "PATCH 物料属性");
    let attrs = r.json()["part"]["attributes"].as_array().unwrap().clone();
    let keys: Vec<&str> = attrs.iter().map(|a| a["key"].as_str().unwrap()).collect();
    // voltage_rating(10), tolerance(20)；tempco 已删除；power 本就不存在
    assert_eq!(keys, vec!["voltage_rating", "tolerance"]);
    approx(&attrs[0]["value_num"], 100.0);
    approx(&attrs[1]["value_num"], 5.0);

    // 未知属性 key → 400 UNKNOWN_ATTRIBUTE，物料不变
    let r = app
        .patch(
            &format!("/api/parts/{p1}"),
            json!({"value": "不该生效", "attributes": {"nope": "1"}}),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "UNKNOWN_ATTRIBUTE");
    let check = app.get_json(&format!("/api/parts/{p1}")).await;
    assert_eq!(check["value"], "2kΩ", "失败的 PATCH 不应部分写入");

    // 分类不存在 → 404 CATEGORY_NOT_FOUND；分类存在 → 切换成功
    let r = app
        .patch(&format!("/api/parts/{p1}"), json!({"category_id": 999999}))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "CATEGORY_NOT_FOUND");
    let r = app
        .patch(&format!("/api/parts/{p1}"), json!({"category_id": cap_id}))
        .await;
    assert_status(&r, StatusCode::OK, "PATCH 物料分类");
    assert_eq!(r.json()["part"]["category_id"], cap_id);
    assert_eq!(r.json()["part"]["category_name"], "电容");

    // 清空三个身份字段 → 400 EMPTY_PART，原值保留
    let p2 = create_part(
        &app,
        json!({"value": "3kΩ", "package": "0603", "mpn": "RC3", "supplier_part": "C300"}),
    )
    .await;
    let r = app
        .patch(
            &format!("/api/parts/{p2}"),
            json!({"value": "", "mpn": "", "supplier_part": ""}),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "EMPTY_PART");
    let check = app.get_json(&format!("/api/parts/{p2}")).await;
    assert_eq!(check["value"], "3kΩ");
    assert_eq!(check["mpn"], "RC3");
    assert_eq!(check["supplier_part"], "C300");

    // 只清空部分字段允许
    let r = app
        .patch(&format!("/api/parts/{p2}"), json!({"value": ""}))
        .await;
    assert_status(&r, StatusCode::OK, "清空 value");
    assert_eq!(r.json()["part"]["value"], "");
    // 再清空 mpn + supplier_part → 400
    let r = app
        .patch(&format!("/api/parts/{p2}"), json!({"mpn": "", "supplier_part": ""}))
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "EMPTY_PART");

    // 去重键冲突 → 409 PART_DUPLICATE（details.existing_id）
    let r = app
        .patch(&format!("/api/parts/{p2}"), json!({"supplier_part": "C200"}))
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.error_code(), "PART_DUPLICATE");
    assert_eq!(r.json()["error"]["details"]["existing_id"], p1);
    let check = app.get_json(&format!("/api/parts/{p2}")).await;
    assert_eq!(check["supplier_part"], "C300", "冲突失败后原值保留");

    // 重算去重键：p2 清空 supplier_part → 键变为 mpn:rc3|0603；新 POST 命中复用
    let r = app
        .patch(&format!("/api/parts/{p2}"), json!({"supplier_part": ""}))
        .await;
    assert_status(&r, StatusCode::OK, "清空 supplier_part 重算去重键");
    assert_eq!(r.json()["part"]["supplier_part"], "");
    let r = app
        .post(
            "/api/parts",
            json!({"mpn": "RC3", "package": "0603", "supplier": "立创"}),
        )
        .await;
    assert_status(&r, StatusCode::CREATED, "重算去重键后复用");
    assert_eq!(r.json()["reused"], true);
    assert_eq!(r.json()["part"]["id"], p2);
    assert_eq!(r.json()["part"]["supplier"], "立创");
    assert_eq!(r.json()["part"]["value"], "", "空字段不被输入的空值覆盖");

    // p1 清空 supplier_part → 键变为 mpn:rc1|0603；POST 命中 p1 并补齐 supplier
    let r = app
        .patch(&format!("/api/parts/{p1}"), json!({"supplier_part": ""}))
        .await;
    assert_status(&r, StatusCode::OK, "p1 清空 supplier_part");
    let r = app
        .post(
            "/api/parts",
            json!({"mpn": "RC1", "package": "0603", "supplier": "立创"}),
        )
        .await;
    assert_status(&r, StatusCode::CREATED, "p1 重算去重键后复用");
    assert_eq!(r.json()["reused"], true);
    assert_eq!(r.json()["part"]["id"], p1);
    assert_eq!(r.json()["part"]["supplier"], "立创");

    // PATCH 不存在 → 404 PART_NOT_FOUND
    let r = app
        .patch("/api/parts/999999", json!({"value": "x"}))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "PART_NOT_FOUND");
}

// ---------------------------------------------------------------------------
// 物料：创建、去重复用
// ---------------------------------------------------------------------------

#[tokio::test]
async fn parts_create_and_reuse() {
    let app = setup().await;
    let resistor_id = category_id(&app, "电阻").await;

    // 空物料 400 EMPTY_PART
    let r = app.post("/api/parts", json!({"value": "  ", "mpn": ""})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "EMPTY_PART");

    // 显式分类不存在 404 CATEGORY_NOT_FOUND
    let r = app
        .post("/api/parts", json!({"category_id": 999999, "value": "x"}))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "CATEGORY_NOT_FOUND");

    // 未知属性 key 400 UNKNOWN_ATTRIBUTE（details.key）
    let r = app
        .post(
            "/api/parts",
            json!({"value": "1kΩ", "attributes": {"no_such_attr": "1"}}),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "UNKNOWN_ATTRIBUTE");
    assert_eq!(r.json()["error"]["details"]["key"], "no_such_attr");

    // 创建：supplier_part 去空白转大写；分类按 value+description 推断为电容
    let r = app
        .post(
            "/api/parts",
            json!({
                "value": " 10uF ",
                "package": "0805",
                "mpn": "CL21",
                "manufacturer": "三星",
                "supplier": "立创",
                "supplier_part": " c19702 ",
                "description": "贴片电容"
            }),
        )
        .await;
    assert_status(&r, StatusCode::CREATED, "创建电容物料");
    let saved = r.json();
    assert_eq!(saved["reused"], false);
    let part = &saved["part"];
    let cap_id = part["id"].as_i64().unwrap();
    assert_eq!(part["supplier_part"], "C19702");
    assert_eq!(part["value"], "10uF");
    assert_eq!(part["category_name"], "电容");
    assert_eq!(part["attributes"].as_array().unwrap().len(), 0);
    assert_eq!(part["usage"].as_array().unwrap().len(), 0);
    let cap_cat_id = part["category_id"].as_i64().unwrap();

    // 同立创料号（大小写/空白不同）再 POST → 复用、不覆盖已有字段
    let r = app
        .post(
            "/api/parts",
            json!({
                "value": "99uF",
                "package": "1206",
                "mpn": "OTHER",
                "manufacturer": "别人",
                "supplier_part": "c19702",
                "description": "覆盖描述"
            }),
        )
        .await;
    assert_status(&r, StatusCode::CREATED, "重复创建电容物料");
    let saved = r.json();
    assert_eq!(saved["reused"], true);
    assert_eq!(saved["part"]["id"], cap_id);
    assert_eq!(saved["part"]["value"], "10uF", "已有非空字段不得被覆盖");
    assert_eq!(saved["part"]["mpn"], "CL21");
    assert_eq!(saved["part"]["package"], "0805");
    assert_eq!(saved["part"]["description"], "贴片电容");
    assert_eq!(saved["part"]["supplier_part"], "C19702");

    // 复用只补齐空字段：首次用 mpn 去重（无 description/datasheet），第二次补齐
    let r = app
        .post(
            "/api/parts",
            json!({"value": "100nF", "package": "0603", "mpn": "X1"}),
        )
        .await;
    assert_status(&r, StatusCode::CREATED, "创建 mpn 物料");
    let first = r.json();
    assert_eq!(first["reused"], false);
    let x_id = first["part"]["id"].as_i64().unwrap();
    assert_eq!(first["part"]["category_name"], "机电/其他");
    assert_eq!(first["part"]["description"], "");

    // 复用：补齐 description / datasheet_url / supplier / manufacturer；category 不变
    let r = app
        .post(
            "/api/parts",
            json!({
                "category_id": resistor_id,
                "value": "100nF",
                "package": "0603",
                "mpn": "X1",
                "manufacturer": "Yageo",
                "supplier": "LCSC",
                "description": "新描述",
                "datasheet_url": "https://example.com/x.pdf"
            }),
        )
        .await;
    assert_status(&r, StatusCode::CREATED, "复用并补齐物料");
    let saved = r.json();
    assert_eq!(saved["reused"], true);
    assert_eq!(saved["part"]["id"], x_id);
    assert_eq!(saved["part"]["description"], "新描述");
    assert_eq!(saved["part"]["datasheet_url"], "https://example.com/x.pdf");
    assert_eq!(saved["part"]["supplier"], "LCSC");
    assert_eq!(saved["part"]["manufacturer"], "Yageo");
    assert_eq!(saved["part"]["category_name"], "机电/其他", "复用不改分类");
    assert_eq!(saved["part"]["category_id"], first["part"]["category_id"]);

    // 没有任何字段变化时也 reused=true
    let r = app
        .post("/api/parts", json!({"mpn": "X1", "package": "0603"}))
        .await;
    assert_status(&r, StatusCode::CREATED, "无变化复用");
    assert_eq!(r.json()["reused"], true);
    assert_eq!(r.json()["part"]["id"], x_id);

    // 显式分类 + 多属性：value_num 计算、属性排序
    let r = app
        .post(
            "/api/parts",
            json!({
                "category_id": resistor_id,
                "value": "10kΩ",
                "package": "0603",
                "mpn": "RC0603",
                "attributes": {"tempco": "X7R", "voltage_rating": "50V", "tolerance": "±1%"}
            }),
        )
        .await;
    assert_status(&r, StatusCode::CREATED, "创建带属性物料");
    let saved = r.json();
    assert_eq!(saved["reused"], false);
    let r_id = saved["part"]["id"].as_i64().unwrap();
    let attrs = saved["part"]["attributes"].as_array().unwrap();
    let keys: Vec<&str> = attrs.iter().map(|a| a["key"].as_str().unwrap()).collect();
    assert_eq!(keys, vec!["voltage_rating", "tolerance", "tempco"]);
    approx(&attrs[0]["value_num"], 50.0);
    approx(&attrs[1]["value_num"], 1.0);
    assert!(attrs[2]["value_num"].is_null());
    assert_eq!(attrs[2]["data_type"], "text");
    assert_eq!(saved["part"]["category_name"], "电阻");

    // 型号相同但耐压不同时独立登记，避免给低耐压物料贴上高耐压工程标签。
    let other = app.post("/api/parts", json!({
        "value": "10kΩ", "package": "0603", "mpn": "RC0603",
        "attributes": {"voltage_rating": "100V"}
    })).await.json();
    assert_eq!(other["reused"], false);
    assert_ne!(other["part"]["id"], r_id);

    // 等效耐压复用已有记录，缺失属性补上；未知 key → 400
    let r = app
        .post(
            "/api/parts",
            json!({
                "value": "10kΩ",
                "package": "0603",
                "mpn": "RC0603",
                "attributes": {"voltage_rating": "0.05kV", "power": "0.1W"}
            }),
        )
        .await;
    assert_status(&r, StatusCode::CREATED, "复用带属性物料");
    let saved = r.json();
    assert_eq!(saved["reused"], true);
    assert_eq!(saved["part"]["id"], r_id);
    let attrs = saved["part"]["attributes"].as_array().unwrap();
    let get_attr = |key: &str| {
        attrs
            .iter()
            .find(|a| a["key"] == key)
            .unwrap_or_else(|| panic!("缺少属性 {key}"))
            .clone()
    };
    // sort_order: voltage_rating 10, tolerance 20, tempco 30, power 40
    let keys: Vec<&str> = attrs.iter().map(|a| a["key"].as_str().unwrap()).collect();
    assert_eq!(
        keys,
        vec!["voltage_rating", "tolerance", "tempco", "power"]
    );
    assert_eq!(get_attr("voltage_rating")["value_text"], "50V", "已有属性值不覆盖");
    approx(&get_attr("voltage_rating")["value_num"], 50.0);
    approx(&get_attr("power")["value_num"], 0.1);
    assert_eq!(get_attr("power")["value_text"], "0.1W");

    let r = app
        .post(
            "/api/parts",
            json!({"mpn": "RC0603", "package": "0603", "attributes": {"nope": "1"}}),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "UNKNOWN_ATTRIBUTE");
    assert_eq!(r.json()["error"]["details"]["key"], "nope");

    // val 路径去重键：value + package + manufacturer + category
    let r = app
        .post(
            "/api/parts",
            json!({"value": "22pF", "package": "0402", "manufacturer": "Murata"}),
        )
        .await;
    assert_status(&r, StatusCode::CREATED, "val 去重创建");
    let val_part = r.json();
    assert_eq!(val_part["reused"], false);
    assert_eq!(val_part["part"]["category_name"], "机电/其他");
    let r = app
        .post(
            "/api/parts",
            json!({"value": "22pF", "package": "0402", "manufacturer": "murata"}),
        )
        .await;
    assert_eq!(r.json()["reused"], true);
    assert_eq!(r.json()["part"]["id"], val_part["part"]["id"]);
    // 不同厂家 → 新物料
    let r = app
        .post(
            "/api/parts",
            json!({"value": "22pF", "package": "0402", "manufacturer": "TDK"}),
        )
        .await;
    assert_eq!(r.json()["reused"], false);
    assert_ne!(r.json()["part"]["id"], val_part["part"]["id"]);

    // GET 不存在 → 404 PART_NOT_FOUND
    let r = app.get("/api/parts/999999").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "PART_NOT_FOUND");

    // GET 单物料：字段完整
    let part = app.get_json(&format!("/api/parts/{cap_id}")).await;
    assert_eq!(part["id"], cap_id);
    assert_eq!(part["category_id"], cap_cat_id);
    assert_eq!(part["category_name"], "电容");
    assert_eq!(part["supplier_part"], "C19702");
    assert!(part["created_at"].as_str().unwrap().contains('T'));
    assert!(part["updated_at"].as_str().unwrap().contains('T'));
}

// ---------------------------------------------------------------------------
// 物料：列表筛选 / 排序 / 分页
// ---------------------------------------------------------------------------

struct Seed {
    resistor: i64,
    cap: i64,
    inductor: i64,
    a: i64, // 电容 10uF 0805 三星 C100：16V X5R ±10%，描述「贴片电容 10uF 16V」
    b: i64, // 电容 22uF 1206 村田 C200：50V X7R ±10%，描述「贴片电容 22uF 50V」
    c: i64, // 电阻 10kΩ 0603 国巨 C300：75V ±1% 0.1W
    d: i64, // 电阻 100% 0402 Yageo：±5%，无供应商料号
    e: i64, // 电感 10uH 0805 TDK C500：阻抗 600Ω
    f: i64, // 电感 4.7uH 0603 Samsung C600
}

async fn seed_parts(app: &TestApp) -> Seed {
    let resistor = category_id(app, "电阻").await;
    let cap = category_id(app, "电容").await;
    let inductor = category_id(app, "电感/变压器").await;
    // 0.3.0：默认物料库列表隐藏可用量 <= 0 的物料，这里给足库存以便被列表查到
    let a = create_part(
        app,
        json!({
            "category_id": cap, "value": "10uF", "package": "0805", "mpn": "CL21",
            "manufacturer": "三星", "supplier_part": "C100", "description": "贴片电容 10uF 16V",
            "stock_qty": 100,
            "attributes": {"voltage_rating": "16V", "tempco": "X5R", "tolerance": "±10%"}
        }),
    )
    .await;
    let b = create_part(
        app,
        json!({
            "category_id": cap, "value": "22uF", "package": "1206", "mpn": "CL32",
            "manufacturer": "村田", "supplier_part": "C200", "description": "贴片电容 22uF 50V", "stock_qty": 100,
            "attributes": {"voltage_rating": "50V", "tempco": "X7R", "tolerance": "±10%"}
        }),
    )
    .await;
    let c = create_part(
        app,
        json!({
            "category_id": resistor, "value": "10kΩ", "package": "0603", "mpn": "RC0603",
            "manufacturer": "国巨", "supplier_part": "C300", "stock_qty": 100,
            "attributes": {"voltage_rating": "75V", "tolerance": "±1%", "power": "0.1W"}
        }),
    )
    .await;
    let d = create_part(
        app,
        json!({
            "category_id": resistor, "value": "100%", "package": "0402", "mpn": "RC0402",
            "manufacturer": "Yageo", "stock_qty": 100, "attributes": {"tolerance": "±5%"}
        }),
    )
    .await;
    let e = create_part(
        app,
        json!({
            "category_id": inductor, "value": "10uH", "package": "0805", "mpn": "L0805",
            "manufacturer": "TDK", "supplier_part": "C500", "stock_qty": 100,
            "attributes": {"impedance": "600Ω"}
        }),
    )
    .await;
    let f = create_part(
        app,
        json!({
            "category_id": inductor, "value": "4.7uH", "package": "0603", "mpn": "L0603",
            "manufacturer": "Samsung", "supplier_part": "C600", "stock_qty": 100
        }),
    )
    .await;
    Seed {
        resistor,
        cap,
        inductor,
        a,
        b,
        c,
        d,
        e,
        f,
    }
}

fn sorted(mut v: Vec<i64>) -> Vec<i64> {
    v.sort();
    v
}

#[tokio::test]
async fn parts_list_filters() {
    let app = setup().await;
    let s = seed_parts(&app).await;
    let q = |raw: &str| format!("/api/parts?{raw}");
    let attr_q = |f: &str| format!("/api/parts?attr={}", enc(f));

    // 默认列表：全部 6 个，total/page/page_size，updated_at desc + id desc
    let all = app.get_json("/api/parts").await;
    assert_eq!(all["total"], 6);
    assert_eq!(all["page"], 1);
    assert_eq!(all["page_size"], 50);
    let items = all["items"].as_array().unwrap();
    assert_eq!(items.len(), 6);
    for w in items.windows(2) {
        let ta = w[0]["updated_at"].as_str().unwrap();
        let tb = w[1]["updated_at"].as_str().unwrap();
        let ia = w[0]["id"].as_i64().unwrap();
        let ib = w[1]["id"].as_i64().unwrap();
        assert!(
            ta > tb || (ta == tb && ia > ib),
            "默认排序应为 updated_at desc, id desc"
        );
    }
    // 列表项为完整 Part（含属性 + 使用情况），避免 N+1 也能正确装配
    let a_item = items.iter().find(|p| p["id"] == s.a).unwrap();
    assert_eq!(a_item["category_name"], "电容");
    assert_eq!(a_item["attributes"].as_array().unwrap().len(), 3);
    assert!(a_item["usage"].as_array().unwrap().is_empty());

    for text in ["10μF 0805", "0805 10µf 0805", "三星 CL21", "16V 贴片电容"] {
        assert_eq!(item_ids(&app.get_json(&q(&format!("q={}", enc(text)))).await), vec![s.a]);
    }
    assert!(item_ids(&app.get_json(&q("q=1206%2010uf")).await).is_empty());
    // q：按字面匹配型号和描述中的特殊字符
    assert_eq!(item_ids(&app.get_json(&q("q=10UF")).await), vec![s.a]);
    assert_eq!(item_ids(&app.get_json(&q("q=cl21")).await), vec![s.a]);
    assert_eq!(item_ids(&app.get_json(&q("q=c300")).await), vec![s.c]);
    assert_eq!(
        item_ids(&app.get_json(&q(&format!("q={}", enc("三星")))).await),
        vec![s.a]
    );
    assert_eq!(
        sorted(item_ids(
            &app.get_json(&q(&format!("q={}", enc("贴片电容")))).await
        )),
        sorted(vec![s.a, s.b])
    );
    // % 与 _ 按字面匹配（不是 LIKE 通配）
    assert_eq!(item_ids(&app.get_json(&q("q=100%25")).await), vec![s.d]);
    assert_eq!(item_ids(&app.get_json(&q("q=%25")).await), vec![s.d]);
    assert!(item_ids(&app.get_json(&q("q=_")).await).is_empty());

    // manufacturer / package：重复参数或逗号分隔多值；同键 OR，跨键 AND
    assert_eq!(
        sorted(item_ids(
            &app.get_json(&q(&format!("manufacturer={}", enc("三星,村田"))))
                .await
        )),
        sorted(vec![s.a, s.b])
    );
    assert_eq!(
        sorted(item_ids(
            &app.get_json(&q(&format!(
                "manufacturer={}&manufacturer={}",
                enc("三星"),
                enc("村田")
            )))
            .await
        )),
        sorted(vec![s.a, s.b])
    );
    // 跨键 AND：三星/村田 且 电阻分类 → 空
    let r = app
        .get_json(&q(&format!(
            "manufacturer={}&category_id={}",
            enc("三星,村田"),
            s.resistor
        )))
        .await;
    assert_eq!(r["total"], 0);
    assert_eq!(
        sorted(item_ids(
            &app.get_json(&q(&format!(
                "manufacturer={}&category_id={}",
                enc("国巨,Yageo"),
                s.resistor
            )))
            .await
        )),
        sorted(vec![s.c, s.d])
    );
    assert_eq!(
        sorted(item_ids(&app.get_json(&q("package=0805,0402")).await)),
        sorted(vec![s.a, s.e, s.d])
    );
    assert_eq!(
        sorted(item_ids(
            &app.get_json(&q(&format!(
                "category_id={}&category_id={}",
                s.cap, s.inductor
            )))
            .await
        )),
        sorted(vec![s.a, s.b, s.e, s.f])
    );
    // category_id / project_id 非整数 → 400
    let r = app.get("/api/parts?category_id=abc").await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "INVALID_QUERY");
    let r = app.get("/api/parts?project_id=xyz").await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "INVALID_QUERY");

    // 属性筛选：数值属性优先比较 value_num（parse_for_unit 解析过滤值）
    assert_eq!(
        sorted(item_ids(
            &app.get_json(&attr_q("voltage_rating:gte:16")).await
        )),
        sorted(vec![s.a, s.b, s.c])
    );
    assert_eq!(
        sorted(item_ids(
            &app.get_json(&attr_q("voltage_rating:gte:16V")).await
        )),
        sorted(vec![s.a, s.b, s.c])
    );
    assert_eq!(
        sorted(item_ids(
            &app.get_json(&attr_q("voltage_rating:lte:50")).await
        )),
        sorted(vec![s.a, s.b])
    );
    assert_eq!(
        item_ids(&app.get_json(&attr_q("voltage_rating:eq:16V")).await),
        vec![s.a]
    );
    assert_eq!(
        item_ids(&app.get_json(&attr_q("voltage_rating:eq:16")).await),
        vec![s.a]
    );
    assert_eq!(
        item_ids(&app.get_json(&attr_q("voltage_rating:eq:50")).await),
        vec![s.b]
    );
    assert_eq!(
        sorted(item_ids(
            &app.get_json(&attr_q("voltage_rating:in:16V,50V")).await
        )),
        sorted(vec![s.a, s.b])
    );
    // ne：不满足等值（含未拥有该属性的物料）
    assert_eq!(
        sorted(item_ids(
            &app.get_json(&attr_q("voltage_rating:ne:16V")).await
        )),
        sorted(vec![s.b, s.c, s.d, s.e, s.f])
    );
    assert_eq!(
        sorted(item_ids(&app.get_json(&attr_q("tolerance:lte:5")).await)),
        sorted(vec![s.c, s.d])
    );
    assert_eq!(
        sorted(item_ids(
            &app.get_json(&attr_q("tolerance:in:1%,5%")).await
        )),
        sorted(vec![s.c, s.d])
    );
    assert_eq!(
        sorted(item_ids(&app.get_json(&attr_q("tolerance:gte:5")).await)),
        sorted(vec![s.a, s.b, s.d])
    );
    assert_eq!(
        sorted(item_ids(&app.get_json(&attr_q("tolerance:eq:±10%")).await)),
        sorted(vec![s.a, s.b])
    );
    // 文本属性：eq/ne 不区分 ASCII 大小写，contains 文本包含，in 多值 OR
    assert_eq!(
        item_ids(&app.get_json(&attr_q("tempco:eq:x7r")).await),
        vec![s.b]
    );
    assert_eq!(
        item_ids(&app.get_json(&attr_q("tempco:contains:x7")).await),
        vec![s.b]
    );
    assert_eq!(
        sorted(item_ids(&app.get_json(&attr_q("tempco:in:X5R,X7R")).await)),
        sorted(vec![s.a, s.b])
    );
    assert_eq!(
        sorted(item_ids(&app.get_json(&attr_q("tempco:ne:X7R")).await)),
        sorted(vec![s.a, s.c, s.d, s.e, s.f])
    );
    // exists：true/false 表示是否拥有该属性
    assert_eq!(
        sorted(item_ids(&app.get_json(&attr_q("tempco:exists:true")).await)),
        sorted(vec![s.a, s.b])
    );
    assert_eq!(
        sorted(item_ids(&app.get_json(&attr_q("tempco:exists:false")).await)),
        sorted(vec![s.c, s.d, s.e, s.f])
    );
    // 带 Ω 单位的数值
    assert_eq!(
        item_ids(&app.get_json(&attr_q("impedance:eq:600Ω")).await),
        vec![s.e]
    );
    assert_eq!(
        item_ids(&app.get_json(&attr_q("impedance:gte:0.5kΩ")).await),
        vec![s.e]
    );
    // 条件间 AND / 与其它筛选组合
    assert_eq!(
        sorted(item_ids(
            &app.get_json(&format!(
                "{}&attr={}",
                attr_q("voltage_rating:gte:16"),
                enc("tempco:in:X5R,X7R")
            ))
            .await
        )),
        sorted(vec![s.a, s.b])
    );
    assert_eq!(
        item_ids(
            &app.get_json(&q(&format!(
                "manufacturer={}&attr={}",
                enc("村田"),
                enc("voltage_rating:gte:16")
            )))
            .await
        ),
        vec![s.b]
    );
    // 未知 key → 400 UNKNOWN_ATTRIBUTE（details.key）
    let r = app.get(&attr_q("no_such:eq:1")).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "UNKNOWN_ATTRIBUTE");
    assert_eq!(r.json()["error"]["details"]["key"], "no_such");
    // 非法格式 / 操作符 / exists 取值 → 400 INVALID_ATTR_FILTER
    let r = app.get(&attr_q("voltage_rating")).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "INVALID_ATTR_FILTER");
    let r = app.get(&attr_q("voltage_rating:xx:1")).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "INVALID_ATTR_FILTER");
    let r = app.get(&attr_q("tempco:exists:maybe")).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "INVALID_ATTR_FILTER");
    // contains 值里可含冒号（splitn(3)）
    let r = app.get(&attr_q("tempco:contains:X7R:extra")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["total"], 0);

    // unused / used / project_id
    assert_eq!(app.get_json("/api/parts?unused=true").await["total"], 6);
    assert_eq!(app.get_json("/api/parts?used=true").await["total"], 0);
    let proj1 = create_project(&app, "筛选工程1").await;
    let proj2 = create_project(&app, "筛选工程2").await;
    let r = app
        .post(
            &format!("/api/projects/{proj1}/items"),
            json!({"part_id": s.a, "designators": "C1", "qty": 2}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "a 加入工程1");
    let r = app
        .post(
            &format!("/api/projects/{proj1}/items"),
            json!({"part_id": s.c, "designators": "R1", "qty": 1}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "c 加入工程1");
    let r = app
        .post(
            &format!("/api/projects/{proj2}/items"),
            json!({"part_id": s.a, "designators": "C9", "qty": 3}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "a 加入工程2");
    assert_eq!(
        sorted(item_ids(&app.get_json("/api/parts?used=true").await)),
        sorted(vec![s.a, s.c])
    );
    assert_eq!(
        sorted(item_ids(&app.get_json("/api/parts?unused=true").await)),
        sorted(vec![s.b, s.d, s.e, s.f])
    );
    // unused 与 used 互斥，优先 unused
    assert_eq!(
        sorted(item_ids(
            &app.get_json("/api/parts?unused=true&used=true").await
        )),
        sorted(vec![s.b, s.d, s.e, s.f])
    );
    assert_eq!(
        sorted(item_ids(
            &app.get_json(&format!("/api/parts?project_id={proj1}")).await
        )),
        sorted(vec![s.a, s.c])
    );
    assert_eq!(
        item_ids(&app.get_json(&format!("/api/parts?project_id={proj2}")).await),
        vec![s.a]
    );
    assert_eq!(app.get_json("/api/parts?project_id=999999").await["total"], 0);
    // 与属性筛选组合：使用中 且 耐压 >= 50 → 只有 c（75V）
    assert_eq!(
        sorted(item_ids(
            &app.get_json(&format!(
                "/api/parts?used=true&attr={}",
                enc("voltage_rating:gte:50")
            ))
            .await
        )),
        vec![s.c]
    );

    // 排序：value asc / desc
    assert_eq!(
        item_ids(&app.get_json("/api/parts?sort=value&order=asc").await),
        vec![s.d, s.c, s.a, s.e, s.b, s.f]
    );
    assert_eq!(
        item_ids(&app.get_json("/api/parts?sort=value&order=desc").await),
        vec![s.f, s.b, s.e, s.a, s.c, s.d]
    );
    // manufacturer asc：Samsung(f)、TDK(e)、Yageo(d)、三星(a)、国巨(c)、村田(b)
    assert_eq!(
        item_ids(&app.get_json("/api/parts?sort=manufacturer&order=asc").await),
        vec![s.f, s.e, s.d, s.a, s.c, s.b]
    );
    // category asc/desc：电阻(10)[c,d]、电容(20)[a,b]、电感(30)[e,f]
    assert_eq!(
        item_ids(&app.get_json("/api/parts?sort=category&order=asc").await),
        vec![s.c, s.d, s.a, s.b, s.e, s.f]
    );
    assert_eq!(
        item_ids(&app.get_json("/api/parts?sort=category&order=desc").await),
        vec![s.f, s.e, s.b, s.a, s.d, s.c]
    );
    // supplier_part asc：空串最先
    assert_eq!(
        item_ids(&app.get_json("/api/parts?sort=supplier_part&order=asc").await),
        vec![s.d, s.a, s.b, s.c, s.e, s.f]
    );
    // usage_count desc（distinct project_id）：a 被 2 个工程使用，c 被 1 个，其余 0（0 组按 id desc）
    assert_eq!(
        item_ids(&app.get_json("/api/parts?sort=usage_count&order=desc").await),
        vec![s.a, s.c, s.f, s.e, s.d, s.b]
    );
    // 非法排序字段 / 方向 → 400
    let r = app.get("/api/parts?sort=name").await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "INVALID_QUERY");
    let r = app.get("/api/parts?order=up").await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "INVALID_QUERY");

    // 分页：sort=value asc 序列为 [d, c, a, e, b, f]
    let r = app
        .get_json("/api/parts?sort=value&order=asc&page_size=2&page=2")
        .await;
    assert_eq!(r["total"], 6);
    assert_eq!(r["page"], 2);
    assert_eq!(r["page_size"], 2);
    assert_eq!(item_ids(&r), vec![s.a, s.e]);
    let r = app
        .get_json("/api/parts?sort=value&order=asc&page_size=2&page=1")
        .await;
    assert_eq!(item_ids(&r), vec![s.d, s.c]);
    let r = app
        .get_json("/api/parts?sort=value&order=asc&page_size=2&page=4")
        .await;
    assert_eq!(r["total"], 6);
    assert_eq!(r["page"], 4);
    assert!(item_ids(&r).is_empty());
    // page_size 上限 200；page<1 归一到 1
    let r = app.get_json("/api/parts?page_size=999&page=0").await;
    assert_eq!(r["page_size"], 200);
    assert_eq!(r["page"], 1);
    assert_eq!(item_ids(&r).len(), 6);
    // 非整数分页参数 → 400
    let r = app.get("/api/parts?page=abc").await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = app.get("/api/parts?page_size=xyz").await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
}

// ---------------------------------------------------------------------------
// 工程 + BOM 行
// ---------------------------------------------------------------------------

#[tokio::test]
async fn projects_and_bom_items_flow() {
    let app = setup().await;
    let resistor = category_id(&app, "电阻").await;
    let cap = category_id(&app, "电容").await;

    // --- 工程 CRUD ---
    let r = app
        .post(
            "/api/projects",
            json!({"name": "  主控板  ", "description": "  测试工程  "}),
        )
        .await;
    assert_status(&r, StatusCode::CREATED, "创建工程");
    let p_main = r.json();
    let main_id = p_main["id"].as_i64().unwrap();
    assert_eq!(p_main["name"], "主控板");
    assert_eq!(p_main["description"], "测试工程");
    assert_eq!(p_main["source_type"], "manual");
    assert_eq!(p_main["source_file"], "");
    assert_eq!(p_main["line_count"], 0);
    assert_eq!(p_main["part_count"], 0);
    assert_eq!(p_main["total_qty"], 0);
    assert_eq!(p_main["category_count"], 0);

    // 工程名唯一（NOCASE）
    let r = app.post("/api/projects", json!({"name": "TestBoard"})).await;
    assert_status(&r, StatusCode::CREATED, "创建 TestBoard");
    let ascii_id = r.json()["id"].as_i64().unwrap();
    let r = app.post("/api/projects", json!({"name": "testboard"})).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.error_code(), "PROJECT_NAME_EXISTS");
    assert_eq!(
        r.json()["error"]["details"]["existing_project_id"],
        ascii_id
    );

    // 名称校验
    let r = app.post("/api/projects", json!({"name": "   "})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "PROJECT_NAME_REQUIRED");
    let long_name = "长".repeat(101);
    let r = app.post("/api/projects", json!({"name": long_name})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "PROJECT_NAME_TOO_LONG");

    // 列表：JSON 数组，按 updated_at desc, id desc
    let list = app.get_json("/api/projects").await;
    assert!(list.is_array());
    let arr = list.as_array().unwrap();
    assert_eq!(arr.len(), 2);
    assert_eq!(arr[0]["id"], ascii_id);
    assert_eq!(arr[1]["id"], main_id);

    // GET 详情：空工程
    let detail = app.get_json(&format!("/api/projects/{main_id}")).await;
    assert_eq!(detail["project"]["id"], main_id);
    assert!(detail["items"].as_array().unwrap().is_empty());
    let r = app.get("/api/projects/999999").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "PROJECT_NOT_FOUND");

    // --- 准备物料 ---
    let part_a = create_part(
        &app,
        json!({
            "category_id": cap, "value": "10uF", "package": "0805", "mpn": "CL21",
            "manufacturer": "三星", "supplier_part": "C100",
            "attributes": {"voltage_rating": "50V", "tolerance": "±10%"}
        }),
    )
    .await;
    let part_b = create_part(
        &app,
        json!({"category_id": resistor, "value": "10kΩ", "package": "0603", "mpn": "RC0603"}),
    )
    .await;

    // --- 添加 BOM 行：位号规范化，qty 缺省 = 位号数 ---
    let r = app
        .post(
            &format!("/api/projects/{main_id}/items"),
            json!({"part_id": part_a, "designators": "c2, c1", "note": " 备注1 ", "assembly": " SMT ", "confirm_status": " 待确认 "}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "新增 BOM 行");
    let item_a = r.json();
    let item_a_id = item_a["id"].as_i64().unwrap();
    assert_eq!(item_a["project_id"], main_id);
    assert_eq!(item_a["part_id"], part_a);
    assert_eq!(item_a["designators"], "C1,C2");
    assert_eq!(item_a["qty"], 2);
    assert_eq!(item_a["note"], "备注1");
    assert_eq!(item_a["assembly"], "SMT");
    assert_eq!(item_a["confirm_status"], "待确认");
    // 返回带完整 Part（attrs + usage）
    assert_eq!(item_a["part"]["id"], part_a);
    assert_eq!(item_a["part"]["attributes"].as_array().unwrap().len(), 2);
    assert_eq!(item_a["part"]["usage"][0]["project_id"], main_id);
    assert_eq!(item_a["part"]["usage"][0]["project_name"], "主控板");
    assert_eq!(item_a["part"]["usage"][0]["qty"], 2);
    assert_eq!(item_a["part"]["usage"][0]["designators"], "C1,C2");

    // 同工程同物料再新增 → 合并（位号合并去重、qty 相加、note 去重拼接、assembly/confirm 保留已有）
    let r = app
        .post(
            &format!("/api/projects/{main_id}/items"),
            json!({"part_id": part_a, "designators": "C3, C1", "qty": 5, "note": "备注2；备注1", "assembly": "DIP", "confirm_status": "已确认"}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "合并 BOM 行");
    let merged = r.json();
    assert_eq!(merged["id"], item_a_id);
    assert_eq!(merged["designators"], "C1,C2,C3");
    // 0.3.0：数量由位号数决定（合并后 C1,C2,C3 共 3 个）；手填 qty 被忽略
    assert_eq!(merged["qty"], 3);
    assert_eq!(merged["note"], "备注1；备注2");
    assert_eq!(merged["assembly"], "SMT");
    assert_eq!(merged["confirm_status"], "待确认");

    // new_part 新增（PartInput 与 POST /api/parts 相同逻辑）
    let r = app
        .post(
            &format!("/api/projects/{main_id}/items"),
            json!({"new_part": {"category_id": resistor, "value": "1kΩ", "package": "0603", "mpn": "RC1k", "attributes": {"power": "0.1W"}}, "designators": "R1-R3"}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "new_part 新增 BOM 行");
    let item_b = r.json();
    let item_b_id = item_b["id"].as_i64().unwrap();
    let part_new = item_b["part_id"].as_i64().unwrap();
    assert_eq!(item_b["designators"], "R1,R2,R3");
    assert_eq!(item_b["qty"], 3);
    assert_eq!(item_b["part"]["mpn"], "RC1k");
    assert_eq!(item_b["part"]["attributes"][0]["key"], "power");
    approx(&item_b["part"]["attributes"][0]["value_num"], 0.1);
    assert_eq!(item_b["part"]["usage"][0]["qty"], 3);
    assert_eq!(item_b["part"]["usage"][0]["designators"], "R1,R2,R3");

    // 另一物料行
    let r = app
        .post(
            &format!("/api/projects/{main_id}/items"),
            json!({"part_id": part_b, "designators": "R10, R2", "qty": 4}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "新增电阻 BOM 行");
    let item_c = r.json();
    let item_c_id = item_c["id"].as_i64().unwrap();
    assert_eq!(item_c["designators"], "R2,R10");
    // 0.3.0：数量由位号数决定（R2,R10 = 2）
    assert_eq!(item_c["qty"], 2);

    // 错误分支
    let r = app
        .post(&format!("/api/projects/{main_id}/items"), json!({"designators": "X1"}))
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "PART_REQUIRED");
    let r = app
        .post(
            &format!("/api/projects/{main_id}/items"),
            json!({"part_id": part_a, "new_part": {"value": "x"}}),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "PART_CONFLICT");
    let r = app
        .post(&format!("/api/projects/{main_id}/items"), json!({"part_id": 999999}))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "PART_NOT_FOUND");
    // 0.3.0：qty 不再手填（由位号数决定），旧的 qty 参数被忽略而不是报 INVALID_QTY
    let r = app
        .post(
            &format!("/api/projects/{main_id}/items"),
            json!({"part_id": part_a, "qty": 1_000_001}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "手填 qty 被忽略（由位号数决定）");
    let ignored = r.json();
    // 合并到已有行 C1,C2,C3 → 数量仍为位号数 3
    assert_eq!(ignored["qty"], 3);
    let r = app
        .post("/api/projects/999999/items", json!({"part_id": part_a}))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "PROJECT_NOT_FOUND");
    // 手填 qty=0 同样被忽略；合并到已有行后数量 = 位号数（C1,C2,C3 + C9 = 4）
    let r = app
        .post(
            &format!("/api/projects/{main_id}/items"),
            json!({"part_id": part_a, "qty": 0, "designators": "C9"}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "qty=0 忽略");
    let zero = r.json();
    assert_eq!(zero["id"], item_a_id);
    assert_eq!(zero["qty"], 4);
    assert_eq!(zero["designators"], "C1,C2,C3,C9");

    // 详情：排序 category.sort_order, category.name, 位号自然序；每行带完整 Part
    let detail = app.get_json(&format!("/api/projects/{main_id}")).await;
    let items = detail["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0]["part"]["category_name"], "电阻");
    assert_eq!(items[1]["part"]["category_name"], "电阻");
    assert_eq!(items[2]["part"]["category_name"], "电容");
    // 两个电阻行按首个位号自然排序：R1… (item_b) < R2… (item_c)
    assert_eq!(items[0]["id"], item_b_id);
    assert_eq!(items[1]["id"], item_c_id);
    assert_eq!(items[2]["id"], item_a_id);
    let cap_item = &items[2];
    // 0.3.0：qty 由位号数决定，C1,C2,C3,C9 = 4
    assert_eq!(cap_item["part"]["usage"][0]["qty"], 4);
    assert_eq!(cap_item["part"]["usage"][0]["designators"], "C1,C2,C3,C9");
    assert_eq!(cap_item["part"]["attributes"].as_array().unwrap().len(), 2);
    // 工程汇总
    assert_eq!(detail["project"]["line_count"], 3);
    assert_eq!(detail["project"]["part_count"], 3);
    // R1,R2,R3=3；R2,R10=2；C1,C2,C3,C9=4 → 9
    assert_eq!(detail["project"]["total_qty"], 3 + 2 + 4);
    assert_eq!(detail["project"]["category_count"], 2);

    // --- PATCH BOM 行：编辑数量/位号/文本字段 ---
    tokio::time::sleep(Duration::from_millis(10)).await;
    let updated_before = detail["project"]["updated_at"]
        .as_str()
        .unwrap()
        .to_string();
    let r = app
        .patch(
            &format!("/api/projects/{main_id}/items/{item_c_id}"),
            json!({"designators": "R1-R2", "qty": 9, "note": "新备注", "assembly": "DIP", "confirm_status": "已确认"}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "PATCH BOM 行");
    let patched = r.json();
    assert_eq!(patched["id"], item_c_id);
    assert_eq!(patched["designators"], "R1,R2");
    // 0.3.0：PATCH 改了位号，qty 由位号数重算（R1,R2 = 2）；手填 qty=9 被忽略
    assert_eq!(patched["qty"], 2);
    assert_eq!(patched["note"], "新备注");
    assert_eq!(patched["assembly"], "DIP");
    assert_eq!(patched["confirm_status"], "已确认");
    let after = app.get_json(&format!("/api/projects/{main_id}")).await;
    assert_ne!(
        after["project"]["updated_at"].as_str().unwrap(),
        updated_before,
        "PATCH item 应更新 project.updated_at"
    );

    // 空串清空文本字段；None=不变
    let r = app
        .patch(
            &format!("/api/projects/{main_id}/items/{item_c_id}"),
            json!({"note": "", "assembly": ""}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "清空文本字段");
    let cleared = r.json();
    assert_eq!(cleared["note"], "");
    assert_eq!(cleared["assembly"], "");
    assert_eq!(cleared["confirm_status"], "已确认");
    assert_eq!(cleared["designators"], "R1,R2");
    assert_eq!(cleared["qty"], 2);
    // 只改其他字段时数量保持不变；不再有手填 qty 校验（qty 被忽略）
    let r = app
        .patch(
            &format!("/api/projects/{main_id}/items/{item_c_id}"),
            json!({"qty": -1}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "qty 由位号数决定，手填值被忽略");
    assert_eq!(r.json()["qty"], 2);
    // 没有位号的行上，手填 qty 才生效 → 负值仍被校验拒绝
    // 为构造“无位号行”临时创建一个新物料（位号为空的行 qty 才能手填）
    let no_desig_part = create_part(
        &app,
        json!({"category_id": resistor, "value": "9kΩ", "package": "0603", "mpn": "RC9k"}),
    )
    .await;
    let r = app
        .post(
            &format!("/api/projects/{main_id}/items"),
            json!({"part_id": no_desig_part, "designators": ""}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "无位号行");
    let no_desig_id = r.json()["id"].as_i64().unwrap();
    let r = app
        .patch(
            &format!("/api/projects/{main_id}/items/{no_desig_id}"),
            json!({"qty": -1}),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "INVALID_QTY");
    assert_status(&app.delete(&format!("/api/projects/{main_id}/items/{no_desig_id}")).await, StatusCode::NO_CONTENT, "删除无位号行");
    let r = app
        .patch(
            &format!("/api/projects/{main_id}/items/{item_c_id}"),
            json!({"part_id": part_a, "new_part": {"value": "x"}}),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "PART_CONFLICT");
    let r = app
        .patch(
            &format!("/api/projects/{main_id}/items/999999"),
            json!({"qty": 1}),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "ITEM_NOT_FOUND");
    // item 不属于该工程 → 404 ITEM_NOT_FOUND
    let r = app
        .patch(
            &format!("/api/projects/{ascii_id}/items/{item_c_id}"),
            json!({"qty": 1}),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "ITEM_NOT_FOUND");
    let r = app
        .patch("/api/projects/999999/items/1", json!({"qty": 1}))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "PROJECT_NOT_FOUND");

    // --- usage 聚合：把 part_a 加到第二个工程 ---
    let r = app
        .post(
            &format!("/api/projects/{ascii_id}/items"),
            json!({"part_id": part_a, "designators": "C5, C1", "qty": 4}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "part_a 加入第二工程");
    assert_eq!(r.json()["part"]["usage"].as_array().unwrap().len(), 2);
    let part = app.get_json(&format!("/api/parts/{part_a}")).await;
    let usage = part["usage"].as_array().unwrap();
    assert_eq!(usage.len(), 2);
    assert_eq!(usage[0]["project_id"], main_id);
    assert_eq!(usage[0]["project_name"], "主控板");
    assert_eq!(usage[0]["qty"], 4);
    assert_eq!(usage[0]["designators"], "C1,C2,C3,C9");
    assert_eq!(usage[1]["project_id"], ascii_id);
    assert_eq!(usage[1]["project_name"], "TestBoard");
    assert_eq!(usage[1]["qty"], 2);
    assert_eq!(usage[1]["designators"], "C1,C5");
    let d2 = app.get_json(&format!("/api/projects/{ascii_id}")).await;
    assert_eq!(d2["project"]["line_count"], 1);
    assert_eq!(d2["project"]["part_count"], 1);
    assert_eq!(d2["project"]["total_qty"], 2);
    assert_eq!(d2["project"]["category_count"], 1);

    // --- 替换物料 + merge 缺省 true：合并进同工程已有同 part_id 的行 ---
    let part_c = create_part(
        &app,
        json!({"category_id": resistor, "value": "2kΩ", "package": "0603", "mpn": "RC2k"}),
    )
    .await;
    let r = app
        .post(
            &format!("/api/projects/{main_id}/items"),
            json!({"part_id": part_c, "designators": "R20"}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "新增 item_d");
    let item_d_id = r.json()["id"].as_i64().unwrap();
    assert_eq!(r.json()["qty"], 1);

    let r = app
        .patch(
            &format!("/api/projects/{main_id}/items/{item_c_id}"),
            json!({"part_id": part_new, "designators": "R4", "qty": 2, "note": "合并备注"}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "替换物料并合并");
    let merged = r.json();
    assert_eq!(merged["id"], item_b_id, "返回合并后的另一行（id 可能变化）");
    assert_eq!(merged["part_id"], part_new);
    assert_eq!(merged["designators"], "R1,R2,R3,R4");
    // 0.3.0：合并后数量 = 位号数 4
    assert_eq!(merged["qty"], 4);
    assert_eq!(merged["note"], "合并备注");
    // other.assembly 为空 → 取当前行（空）；other.confirm_status 为空 → 取当前行「已确认」
    assert_eq!(merged["assembly"], "");
    assert_eq!(merged["confirm_status"], "已确认");
    let detail = app.get_json(&format!("/api/projects/{main_id}")).await;
    let ids: Vec<i64> = detail["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids.len(), 3);
    assert!(!ids.contains(&item_c_id), "当前行应已删除");
    assert!(ids.contains(&item_b_id) && ids.contains(&item_d_id) && ids.contains(&item_a_id));

    // --- 替换物料 + merge=false：允许重复行，只改当前行 part_id ---
    let r = app
        .patch(
            &format!("/api/projects/{main_id}/items/{item_d_id}"),
            json!({"part_id": part_new, "merge": false}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "merge=false 替换物料");
    let replaced = r.json();
    assert_eq!(replaced["id"], item_d_id);
    assert_eq!(replaced["part_id"], part_new);
    assert_eq!(replaced["designators"], "R20");
    let detail = app.get_json(&format!("/api/projects/{main_id}")).await;
    let items = detail["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    let same_part_rows = items
        .iter()
        .filter(|i| i["part_id"].as_i64().unwrap() == part_new)
        .count();
    assert_eq!(same_part_rows, 2, "merge=false 应允许两行同 part_id");

    // --- 替换物料 + merge=true 但无重复行：仅当前行改 part_id ---
    let r = app
        .patch(
            &format!("/api/projects/{main_id}/items/{item_b_id}"),
            json!({"part_id": part_c}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "无重复行时替换物料");
    let replaced = r.json();
    assert_eq!(replaced["id"], item_b_id);
    assert_eq!(replaced["part_id"], part_c);
    assert_eq!(replaced["designators"], "R1,R2,R3,R4", "未传 designators 不变");
    // 0.3.0：数量 = 位号数 4
    assert_eq!(replaced["qty"], 4);

    // --- new_part 替换：找不到重复行 → 当前行 part_id 指向新物料 ---
    let r = app
        .patch(
            &format!("/api/projects/{main_id}/items/{item_b_id}"),
            json!({"new_part": {"category_id": resistor, "value": "3kΩ", "package": "0603", "mpn": "RC3k"}, "designators": "R30"}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "new_part 替换物料");
    let replaced = r.json();
    assert_eq!(replaced["id"], item_b_id);
    assert_eq!(replaced["designators"], "R30");
    assert_eq!(replaced["part"]["mpn"], "RC3k");
    assert_eq!(replaced["part"]["category_name"], "电阻");
    assert_ne!(replaced["part_id"], part_c);

    // 替换物料 part_id 不存在 → 404 PART_NOT_FOUND
    let r = app
        .patch(
            &format!("/api/projects/{main_id}/items/{item_b_id}"),
            json!({"part_id": 999999}),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "PART_NOT_FOUND");

    // --- DELETE item ---
    let r = app
        .delete(&format!("/api/projects/{main_id}/items/{item_d_id}"))
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert!(r.body.is_empty());
    let r = app
        .delete(&format!("/api/projects/{main_id}/items/{item_d_id}"))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "ITEM_NOT_FOUND");
    // item 不属于该工程
    let r = app
        .delete(&format!("/api/projects/{ascii_id}/items/{item_a_id}"))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "ITEM_NOT_FOUND");
    let r = app
        .delete(&format!("/api/projects/999999/items/{item_a_id}"))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "PROJECT_NOT_FOUND");

    let detail = app.get_json(&format!("/api/projects/{main_id}")).await;
    let items = detail["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["id"], item_b_id);
    assert_eq!(items[1]["id"], item_a_id);
    assert_eq!(detail["project"]["line_count"], 2);
    assert_eq!(detail["project"]["part_count"], 2);
    // item_b(R30)=1 + item_a(C1,C2,C3,C9)=4 → 5
    assert_eq!(detail["project"]["total_qty"], 1 + 4);
    assert_eq!(detail["project"]["category_count"], 2);

    // --- PATCH 工程 ---
    tokio::time::sleep(Duration::from_millis(10)).await;
    let before = app
        .get_json(&format!("/api/projects/{main_id}")).await["project"]["updated_at"]
        .as_str()
        .unwrap()
        .to_string();
    let r = app
        .patch(
            &format!("/api/projects/{main_id}"),
            json!({"name": "  主控板V2 ", "description": " 更新描述 "}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "PATCH 工程");
    let summary = r.json();
    assert_eq!(summary["name"], "主控板V2");
    assert_eq!(summary["description"], "更新描述");
    assert_ne!(summary["updated_at"].as_str().unwrap(), before);
    assert_eq!(summary["line_count"], 2);

    // 改名冲突
    let r = app
        .patch(&format!("/api/projects/{main_id}"), json!({"name": "TestBoard"}))
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.error_code(), "PROJECT_NAME_EXISTS");
    assert_eq!(
        r.json()["error"]["details"]["existing_project_id"],
        ascii_id
    );
    // 只改自己的大小写不算冲突
    let r = app
        .patch(&format!("/api/projects/{ascii_id}"), json!({"name": "TESTBOARD"}))
        .await;
    assert_status(&r, StatusCode::OK, "仅改自身大小写");
    assert_eq!(r.json()["name"], "TESTBOARD");
    // 校验与 404
    let r = app
        .patch(&format!("/api/projects/{main_id}"), json!({"name": "  "}))
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "PROJECT_NAME_REQUIRED");
    let r = app
        .patch("/api/projects/999999", json!({"name": "x"}))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "PROJECT_NOT_FOUND");

    // 列表按 updated_at desc, id desc：ascii 工程最后被 PATCH → 排第一，main 第二
    let list = app.get_json("/api/projects").await;
    let arr = list.as_array().unwrap();
    assert_eq!(arr.len(), 2);
    assert_eq!(arr[0]["id"], ascii_id);
    assert_eq!(arr[0]["name"], "TESTBOARD");
    assert_eq!(arr[1]["id"], main_id);
    assert_eq!(arr[1]["name"], "主控板V2");
    for w in arr.windows(2) {
        let ta = w[0]["updated_at"].as_str().unwrap();
        let tb = w[1]["updated_at"].as_str().unwrap();
        let ia = w[0]["id"].as_i64().unwrap();
        let ib = w[1]["id"].as_i64().unwrap();
        assert!(
            ta > tb || (ta == tb && ia > ib),
            "工程列表应为 updated_at desc, id desc"
        );
    }

    // --- DELETE 工程：级联删 bom_items，不删物料 ---
    let r = app.delete(&format!("/api/projects/{ascii_id}")).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = app.get(&format!("/api/projects/{ascii_id}")).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "PROJECT_NOT_FOUND");
    let r = app.delete(&format!("/api/projects/{ascii_id}")).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    // 物料保留，usage 仅剩 main
    let part = app.get_json(&format!("/api/parts/{part_a}")).await;
    let usage = part["usage"].as_array().unwrap();
    assert_eq!(usage.len(), 1);
    assert_eq!(usage[0]["project_id"], main_id);
    assert_eq!(usage[0]["qty"], 4);
    assert_eq!(usage[0]["designators"], "C1,C2,C3,C9");
    let part_b_now = app.get_json(&format!("/api/parts/{part_b}")).await;
    assert!(part_b_now["usage"].as_array().unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// DELETE 物料：被引用 409 / force 级联
// ---------------------------------------------------------------------------

#[tokio::test]
async fn delete_part_in_use_and_force() {
    let app = setup().await;
    let resistor = category_id(&app, "电阻").await;
    let p = create_part(
        &app,
        json!({"category_id": resistor, "value": "1kΩ", "package": "0603", "mpn": "RC1", "supplier_part": "C1", "attributes": {"tolerance": "±1%"}}),
    )
    .await;
    let q = create_part(
        &app,
        json!({"category_id": resistor, "value": "2kΩ", "package": "0603", "mpn": "RC2"}),
    )
    .await;
    let u = create_part(
        &app,
        json!({"value": "3kΩ", "package": "0603", "mpn": "RC3"}),
    )
    .await;
    let proj1 = create_project(&app, "工程一").await;
    let proj2 = create_project(&app, "工程二").await;

    // proj1：同一物料 P 制造两行（先加 P，再加 Q 后用 merge=false 改成 P）
    let r = app
        .post(
            &format!("/api/projects/{proj1}/items"),
            json!({"part_id": p, "designators": "C1,C2"}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "P 加入工程一（第 1 行 qty=2）");
    assert_eq!(r.json()["qty"], 2);
    let r = app
        .post(
            &format!("/api/projects/{proj1}/items"),
            json!({"part_id": q, "designators": "R1", "qty": 3}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "Q 加入工程一");
    let q_item_id = r.json()["id"].as_i64().unwrap();
    let r = app
        .patch(
            &format!("/api/projects/{proj1}/items/{q_item_id}"),
            json!({"part_id": p, "merge": false}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "merge=false 造出同物料第二行");
    assert_eq!(r.json()["part_id"], p);
    // proj2：P qty=5
    let r = app
        .post(
            &format!("/api/projects/{proj2}/items"),
            json!({"part_id": p, "designators": "C1-C5"}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "P 加入工程二");
    assert_eq!(r.json()["qty"], 5);

    // 不 force：409 PART_IN_USE，details.projects 按工程聚合 qty
    let r = app.delete(&format!("/api/parts/{p}")).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.error_code(), "PART_IN_USE");
    let details = r.json()["error"]["details"].clone();
    let projects = details["projects"].as_array().unwrap();
    assert_eq!(projects.len(), 2);
    assert_eq!(projects[0]["project_id"], proj1);
    assert_eq!(projects[0]["project_name"], "工程一");
    // 0.3.0：两行位号 C1,C2 与 R1 合并后数量 = 位号数 3（不再手填相加）
    assert_eq!(projects[0]["qty"], 3, "同工程两行位号合并：C1,C2 + R1 = 3");
    assert_eq!(projects[1]["project_id"], proj2);
    assert_eq!(projects[1]["project_name"], "工程二");
    assert_eq!(projects[1]["qty"], 5);
    // 物料仍在
    let still = app.get_json(&format!("/api/parts/{p}")).await;
    assert_eq!(still["id"], p);

    // force=true：删除物料与其全部 bom_items，更新受影响工程 updated_at，其他物料保留
    let d1_before = app
        .get_json(&format!("/api/projects/{proj1}")).await["project"]["updated_at"]
        .as_str()
        .unwrap()
        .to_string();
    let d2_before = app
        .get_json(&format!("/api/projects/{proj2}")).await["project"]["updated_at"]
        .as_str()
        .unwrap()
        .to_string();
    tokio::time::sleep(Duration::from_millis(10)).await;
    let r = app.delete(&format!("/api/parts/{p}?force=true")).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert!(r.body.is_empty());
    let r = app.get(&format!("/api/parts/{p}")).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "PART_NOT_FOUND");
    let d1 = app.get_json(&format!("/api/projects/{proj1}")).await;
    let d2 = app.get_json(&format!("/api/projects/{proj2}")).await;
    assert!(d1["items"].as_array().unwrap().is_empty());
    assert!(d2["items"].as_array().unwrap().is_empty());
    assert_eq!(d1["project"]["line_count"], 0);
    assert_eq!(d2["project"]["line_count"], 0);
    assert_eq!(d1["project"]["total_qty"], 0);
    assert_ne!(
        d1["project"]["updated_at"].as_str().unwrap(),
        d1_before,
        "force 删除应更新受影响工程 updated_at"
    );
    assert_ne!(
        d2["project"]["updated_at"].as_str().unwrap(),
        d2_before,
        "force 删除应更新受影响工程 updated_at"
    );
    // 其他物料保留
    let _q = app.get_json(&format!("/api/parts/{q}")).await;
    let _u = app.get_json(&format!("/api/parts/{u}")).await;

    // 未使用物料直接删除（无需 force）
    let r = app.delete(&format!("/api/parts/{u}")).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = app.get(&format!("/api/parts/{u}")).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // 不存在 → 404
    let r = app.delete("/api/parts/999999").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "PART_NOT_FOUND");
    let r = app.delete("/api/parts/999999?force=true").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "PART_NOT_FOUND");
}

// ---------------------------------------------------------------------------
// Facets
// ---------------------------------------------------------------------------

#[tokio::test]
async fn facets_endpoint() {
    let app = setup().await;
    let resistor = category_id(&app, "电阻").await;
    let cap = category_id(&app, "电容").await;
    let inductor = category_id(&app, "电感/变压器").await;

    // 非 filterable 自定义属性
    let r = app
        .post(
            "/api/attributes",
            json!({"label": "内部备注", "key": "internal_note", "data_type": "text", "sort_order": 200, "filterable": false}),
        )
        .await;
    assert_status(&r, StatusCode::CREATED, "创建内部备注属性");

    let a = create_part(
        &app,
        json!({
            "stock_qty": 1, "category_id": cap, "value": "10uF", "package": "0805", "mpn": "CL21",
            "manufacturer": "三星", "supplier_part": "C100",
            "attributes": {"voltage_rating": "50V", "tempco": "X7R", "tolerance": "±10%", "internal_note": "hello"}
        }),
    )
    .await;
    let b = create_part(
        &app,
        json!({
            "stock_qty": 1, "category_id": cap, "value": "22uF", "package": "0805", "mpn": "CL32",
            "manufacturer": "三星", "supplier_part": "C200",
            "attributes": {"voltage_rating": "16V", "tempco": "X5R", "tolerance": "±10%"}
        }),
    )
    .await;
    let c = create_part(
        &app,
        json!({
            "stock_qty": 1, "category_id": resistor, "value": "10kΩ", "package": "0603", "mpn": "RC0603",
            "manufacturer": "国巨",
            "attributes": {"voltage_rating": "50V", "tolerance": "±1%"}
        }),
    )
    .await;
    let _d = create_part(
        &app,
        json!({"stock_qty": 1, "category_id": resistor, "value": "1kΩ", "package": "0603", "mpn": "RC1", "manufacturer": "国巨"}),
    )
    .await;
    let _e = create_part(
        &app,
        json!({"stock_qty": 1, "category_id": inductor, "value": "10uH", "package": "0805", "mpn": "L0805", "manufacturer": "TDK", "supplier_part": "C500"}),
    )
    .await;

    let proj_a = create_project(&app, "工程A").await;
    let proj_b = create_project(&app, "工程B").await;
    let r = app
        .post(
            &format!("/api/projects/{proj_a}/items"),
            json!({"part_id": a, "designators": "C1,C2"}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "a 加入工程A");
    let r = app
        .post(
            &format!("/api/projects/{proj_a}/items"),
            json!({"part_id": c, "designators": "R1"}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "c 加入工程A");
    let r = app
        .post(
            &format!("/api/projects/{proj_b}/items"),
            json!({"part_id": b, "designators": "C1-C4"}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "b 加入工程B");

    let f = app.get_json("/api/facets").await;

    // stats
    assert_eq!(f["stats"]["parts"], 5);
    assert_eq!(f["stats"]["projects"], 2);
    assert_eq!(f["stats"]["bom_items"], 3);
    assert_eq!(f["stats"]["used_parts"], 3);
    assert_eq!(f["stats"]["unused_parts"], 2);

    // categories：与 GET /api/categories 一致（含计数）
    let cats = f["categories"].as_array().unwrap();
    assert_eq!(cats.len(), 13);
    let cat_by = |name: &str| cats.iter().find(|c| c["name"] == name).unwrap().clone();
    assert_eq!(cat_by("电阻")["part_count"], 2);
    assert_eq!(cat_by("电容")["part_count"], 2);
    assert_eq!(cat_by("电感/变压器")["part_count"], 1);

    // manufacturers：count desc, value asc（三星 2、国巨 2、TDK 1）
    let ms = f["manufacturers"].as_array().unwrap();
    assert_eq!(ms.len(), 3);
    assert_eq!(ms[0]["value"], "三星");
    assert_eq!(ms[0]["count"], 2);
    assert_eq!(ms[1]["value"], "国巨");
    assert_eq!(ms[1]["count"], 2);
    assert_eq!(ms[2]["value"], "TDK");
    assert_eq!(ms[2]["count"], 1);

    // packages：0805 3 个、0603 2 个
    let ps = f["packages"].as_array().unwrap();
    assert_eq!(ps.len(), 2);
    assert_eq!(ps[0]["value"], "0805");
    assert_eq!(ps[0]["count"], 3);
    assert_eq!(ps[1]["value"], "0603");
    assert_eq!(ps[1]["count"], 2);

    // projects：所有 {id, name}，按名称排序
    let prs = f["projects"].as_array().unwrap();
    assert_eq!(prs.len(), 2);
    assert_eq!(prs[0]["id"], proj_a);
    assert_eq!(prs[0]["name"], "工程A");
    assert_eq!(prs[1]["id"], proj_b);
    assert_eq!(prs[1]["name"], "工程B");

    // attributes：8 内置 + 1 自定义，按 sort_order, id；不含 part_count
    let attrs = f["attributes"].as_array().unwrap();
    assert_eq!(attrs.len(), 9);
    let orders: Vec<i64> = attrs.iter().map(|a| a["sort_order"].as_i64().unwrap()).collect();
    assert!(orders.windows(2).all(|w| w[0] <= w[1]));
    assert_eq!(attrs[0]["key"], "voltage_rating");
    assert_eq!(attrs[8]["key"], "internal_note");
    assert!(attrs[0].get("part_count").is_none());
    let attr_by = |key: &str| attrs.iter().find(|a| a["key"] == key).unwrap().clone();

    // 数值属性：values 按 (value_text, value_num) 分组，count desc, value asc；min/max
    let vr = attr_by("voltage_rating");
    assert_eq!(vr["data_type"], "number");
    assert_eq!(vr["filterable"], true);
    let vals = vr["values"].as_array().unwrap();
    assert_eq!(vals.len(), 2);
    assert_eq!(vals[0]["value"], "50V");
    approx(&vals[0]["value_num"], 50.0);
    assert_eq!(vals[0]["count"], 2);
    assert_eq!(vals[1]["value"], "16V");
    approx(&vals[1]["value_num"], 16.0);
    assert_eq!(vals[1]["count"], 1);
    approx(&vr["min"], 16.0);
    approx(&vr["max"], 50.0);

    let tol = attr_by("tolerance");
    let vals = tol["values"].as_array().unwrap();
    assert_eq!(vals.len(), 2);
    assert_eq!(vals[0]["value"], "±10%");
    approx(&vals[0]["value_num"], 10.0);
    assert_eq!(vals[0]["count"], 2);
    assert_eq!(vals[1]["value"], "±1%");
    approx(&vals[1]["value_num"], 1.0);
    assert_eq!(vals[1]["count"], 1);
    approx(&tol["min"], 1.0);
    approx(&tol["max"], 10.0);

    // 文本属性：values 正常，min/max 为 null
    let tempco = attr_by("tempco");
    assert_eq!(tempco["data_type"], "text");
    let vals = tempco["values"].as_array().unwrap();
    assert_eq!(vals.len(), 2);
    assert_eq!(vals[0]["value"], "X5R", "次数相同按 value 升序");
    assert_eq!(vals[1]["value"], "X7R");
    assert_eq!(vals[0]["count"], 1);
    assert!(vals[0]["value_num"].is_null());
    assert!(tempco["min"].is_null());
    assert!(tempco["max"].is_null());

    // 无取值的数值属性：values 空、min/max null
    let power = attr_by("power");
    assert!(power["values"].as_array().unwrap().is_empty());
    assert!(power["min"].is_null());
    assert!(power["max"].is_null());

    // 非 filterable：values 为空数组（内部备注有值也不返回）
    let note = attr_by("internal_note");
    assert_eq!(note["filterable"], false);
    assert!(note["values"].as_array().unwrap().is_empty());
    assert_eq!(note["sort_order"], 200);

    // 非 filterable 的数值属性：values 空数组，但 min/max 仍按 value_num 给出
    let r = app
        .patch(
            &format!("/api/attributes/{}", vr["id"]),
            json!({"filterable": false}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "关闭耐压 filterable");
    let f = app.get_json("/api/facets").await;
    let vr2 = f["attributes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["key"] == "voltage_rating")
        .unwrap()
        .clone();
    assert_eq!(vr2["filterable"], false);
    assert!(vr2["values"].as_array().unwrap().is_empty());
    approx(&vr2["min"], 16.0);
    approx(&vr2["max"], 50.0);

    // 非 filterable 的文本属性：values 空、min/max null
    let r = app
        .patch(&format!("/api/attributes/{}", tempco["id"]), json!({"filterable": false}))
        .await;
    assert_status(&r, StatusCode::OK, "关闭温度系数 filterable");
    let f = app.get_json("/api/facets").await;
    let tempco2 = f["attributes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["key"] == "tempco")
        .unwrap()
        .clone();
    assert_eq!(tempco2["filterable"], false);
    assert!(tempco2["values"].as_array().unwrap().is_empty());
    assert!(tempco2["min"].is_null());
    assert!(tempco2["max"].is_null());
}

// ---------------------------------------------------------------------------
// CSV 导出
// ---------------------------------------------------------------------------

#[tokio::test]
async fn csv_export() {
    let app = setup().await;
    let resistor = category_id(&app, "电阻").await;
    let cap = category_id(&app, "电容").await;

    // 工程名带空格、斜杠与中文，验证 filename* 百分号编码
    let r = app.post("/api/projects", json!({"name": "主控板 A/B"})).await;
    assert_status(&r, StatusCode::CREATED, "创建导出工程");
    let pid = r.json()["id"].as_i64().unwrap();

    let p_res = create_part(
        &app,
        json!({
            "category_id": resistor, "value": "10kΩ", "package": "0603", "mpn": "RC0603",
            "manufacturer": "国巨", "supplier": "立创", "supplier_part": "C300",
            "description": "描述,\"带引号\"",
            "attributes": {"voltage_rating": "50V", "tolerance": "±1%"}
        }),
    )
    .await;
    let _p_cap = create_part(
        &app,
        json!({
            "category_id": cap, "value": "10uF", "package": "0805", "mpn": "CL21",
            "manufacturer": "三星", "description": "贴片电容"
        }),
    )
    .await;

    let r = app
        .post(
            &format!("/api/projects/{pid}/items"),
            json!({"part_id": _p_cap, "designators": "C2,C1", "qty": 3, "note": "备注,带逗号", "assembly": "SMT", "confirm_status": "已确认"}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "加电容行");
    let cap_item_id = r.json()["id"].as_i64().unwrap();
    let r = app
        .post(
            &format!("/api/projects/{pid}/items"),
            json!({"part_id": p_res, "designators": "R1", "qty": 1}),
        )
        .await;
    assert_status(&r, StatusCode::OK, "加电阻行");
    let res_item_id = r.json()["id"].as_i64().unwrap();

    // 行序与 GET project 一致：电阻(10) 在 电容(20) 前
    let detail = app.get_json(&format!("/api/projects/{pid}")).await;
    let items = detail["items"].as_array().unwrap();
    assert_eq!(items[0]["id"], res_item_id);
    assert_eq!(items[1]["id"], cap_item_id);

    let resp = app.get(&format!("/api/projects/{pid}/export.csv")).await;
    assert_eq!(resp.status, StatusCode::OK);
    assert_eq!(
        resp.headers
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap(),
        "text/csv; charset=utf-8"
    );
    let cd = resp
        .headers
        .get(header::CONTENT_DISPOSITION)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert_eq!(
        cd,
        format!("attachment; filename=\"project-{pid}.csv\"; filename*=UTF-8''%E4%B8%BB%E6%8E%A7%E6%9D%BF%20A%2FB.csv")
    );

    // UTF-8 BOM 开头
    assert_eq!(&resp.body[0..3], &[0xEF, 0xBB, 0xBF]);
    let text = String::from_utf8(resp.body[3..].to_vec()).unwrap();
    // CRLF 行尾
    assert!(text.contains("\r\n"));
    assert!(
        !text.replace("\r\n", "").contains('\n'),
        "行尾应全部为 CRLF：{text:?}"
    );
    // csv crate 正确引号转义
    assert!(text.contains("\"描述,\"\"带引号\"\"\""), "描述字段应被引号转义");
    assert!(text.contains("\"备注,带逗号\""), "备注字段应被引号转义");

    // 用 csv 解析核对内容
    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(true)
        .from_reader(text.as_bytes());
    let headers: Vec<String> = rdr.headers().unwrap().iter().map(|s| s.to_string()).collect();
    assert_eq!(
        headers,
        vec![
            "序号", "分类", "位号", "数量", "数值或型号", "封装", "厂家型号", "厂家", "供应商",
            "立创料号", "装配", "确认状态", "备注", "描述", "特殊属性"
        ]
    );
    let records: Vec<csv::StringRecord> = rdr.records().map(|r| r.unwrap()).collect();
    assert_eq!(records.len(), 2);

    let r0: Vec<&str> = records[0].iter().collect();
    assert_eq!(r0[0], "1");
    assert_eq!(r0[1], "电阻");
    assert_eq!(r0[2], "R1");
    assert_eq!(r0[3], "1");
    assert_eq!(r0[4], "10kΩ");
    assert_eq!(r0[5], "0603");
    assert_eq!(r0[6], "RC0603");
    assert_eq!(r0[7], "国巨");
    assert_eq!(r0[8], "立创");
    assert_eq!(r0[9], "C300");
    assert_eq!(r0[10], "");
    assert_eq!(r0[11], "");
    assert_eq!(r0[12], "");
    assert_eq!(r0[13], "描述,\"带引号\"");
    assert_eq!(r0[14], "耐压=50V; 容差=±1%");

    let r1: Vec<&str> = records[1].iter().collect();
    assert_eq!(r1[0], "2");
    assert_eq!(r1[1], "电容");
    assert_eq!(r1[2], "C1,C2");
    // 0.3.0：数量由位号数决定（C1,C2 = 2；手填 qty=3 被忽略）
    assert_eq!(r1[3], "2");
    assert_eq!(r1[4], "10uF");
    assert_eq!(r1[5], "0805");
    assert_eq!(r1[6], "CL21");
    assert_eq!(r1[7], "三星");
    assert_eq!(r1[8], "");
    assert_eq!(r1[9], "");
    assert_eq!(r1[10], "SMT");
    assert_eq!(r1[11], "已确认");
    assert_eq!(r1[12], "备注,带逗号");
    assert_eq!(r1[13], "贴片电容");
    assert_eq!(r1[14], "");

    // 不存在的工程 → 404
    let r = app.get("/api/projects/999999/export.csv").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "PROJECT_NOT_FOUND");
}

#[tokio::test]
async fn admin_session_and_order_validation() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = Config::for_tests(tmp.path().join("data"), tmp.path().join("web"));
    let app = bomcenter::build_app(AppState::new(cfg, common::test_pool().await));
    let call = |uri: &str, cookie: &str, body: Option<Value>| {
        let request = Request::builder().uri(uri)
            .method(if body.is_some() { Method::POST } else { Method::GET })
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, cookie)
            .body(Body::from(body.map(|v|v.to_string()).unwrap_or_default())).unwrap();
        app.clone().oneshot(request)
    };
    assert_eq!(call("/api/projects","",None).await.unwrap().status(),401);
    let login = json!({"username":"新管理员","password":"first-login"});
    let response = call("/api/auth/login","",Some(login.clone())).await.unwrap();
    assert_eq!(response.status(),204);
    let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap();
    assert_eq!(call("/api/projects",cookie,None).await.unwrap().status(),200);
    assert_eq!(call("/api/projects/order",cookie,Some(json!([1,1]))).await.unwrap().status(),409);
    assert_eq!(call("/api/auth/login","",Some(json!({"username":"other","password":"first-login"}))).await.unwrap().status(),401);
    let change = json!({"password":"first-login","new_password":"temporary-test-password"});
    assert_eq!(call("/api/auth/password",cookie,Some(change)).await.unwrap().status(),204);
    assert_eq!(call("/api/projects",cookie,None).await.unwrap().status(),401);
    assert_eq!(call("/api/auth/login","",Some(login)).await.unwrap().status(),401);
}
