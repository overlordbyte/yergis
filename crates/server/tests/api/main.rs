//! Haqiqiy PostGIS bilan ishlaydigan testlar. `DATABASE_URL` superuser'ni ko'rsatishi kerak:
//! har bir test o'zining vaqtinchalik bazasida ishlaydi.
#![allow(clippy::unwrap_used)]

use axum::{
    Router,
    body::Body,
    http::{Method, Request, StatusCode, header},
};
use base64::{Engine, prelude::BASE64_STANDARD};
use clap::Parser;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use yergis_server::{AppState, config::Config, db, router};

const ADMIN_PASSWORD: &str = "admin-parol-123";
const RASTERS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data");
const METRICS_TOKEN: &str = "metrika";
const USER_PASSWORD: &str = "oddiy-parol-123";

#[derive(Parser)]
struct Arguments {
    #[command(flatten)]
    config: Config,
}

struct Server {
    router: Router,
    pool: PgPool,
}

struct Reply {
    status: StatusCode,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

impl Server {
    async fn start(pool: PgPool) -> Self {
        let pool = db::connect((*pool.connect_options()).clone(), 5).await.unwrap();
        db::prepare(&pool, Some(ADMIN_PASSWORD)).await.unwrap();
        let config = Arguments::parse_from([
            "test",
            "--database-url",
            "unused",
            "--metrics-token",
            METRICS_TOKEN,
            "--raster-dir",
            RASTERS,
        ])
        .config;
        Self { router: router(AppState::new(pool.clone(), config).unwrap()), pool }
    }

    async fn call(&self, token: &str, method: Method, uri: &str, body: Option<Value>) -> Reply {
        let mut request = Request::builder().method(method).uri(uri).header(header::HOST, "gis.test");
        if !token.is_empty() {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let body = match body {
            Some(body) => {
                request = request.header(header::CONTENT_TYPE, "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        self.send(request.body(body).unwrap()).await
    }

    async fn send(&self, request: Request<Body>) -> Reply {
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        Reply { status, body: response.into_body().collect().await.unwrap().to_bytes().to_vec() }
    }

    async fn get(&self, token: &str, uri: &str) -> Reply {
        self.call(token, Method::GET, uri, None).await
    }

    async fn post(&self, token: &str, uri: &str, body: Value) -> Reply {
        self.call(token, Method::POST, uri, Some(body)).await
    }

    async fn login(&self, username: &str, password: &str) -> String {
        let reply =
            self.post("", "/api/auth/login", json!({ "username": username, "password": password })).await;
        assert_eq!(reply.status, StatusCode::OK);
        reply.json()["token"].as_str().unwrap().to_owned()
    }

    async fn admin(&self) -> String {
        self.login("admin", ADMIN_PASSWORD).await
    }

    /// Berilgan tizim rolida foydalanuvchi yaratib, uning tokenini qaytaradi.
    async fn user(&self, admin: &str, username: &str, role_id: i64) -> String {
        let body =
            json!({ "username": username, "full_name": "", "password": USER_PASSWORD, "role_id": role_id });
        assert_eq!(self.post(admin, "/api/users", body).await.status, StatusCode::CREATED);
        self.login(username, USER_PASSWORD).await
    }

    /// Ikki shaharli nuqta qatlam.
    async fn cities(&self, admin: &str) -> Value {
        let data = json!({ "type": "FeatureCollection", "features": [
            point(69.24, 41.31, json!({ "nomi": "Toshkent", "aholi": 3_000_000 })),
            point(66.96, 39.65, json!({ "nomi": "Samarqand", "aholi": 550_000 })),
        ]});
        let reply = self.post(admin, "/api/layers/import?title=Shaharlar", data).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.json());
        reply.json()[0].clone()
    }

    async fn upload(&self, token: &str, query: &str, file: &[u8]) -> Reply {
        let request = Request::post(format!("/api/layers/import?{query}"))
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::from(file.to_vec()));
        self.send(request.unwrap()).await
    }

    /// ArcGIS mijozi kabi: forma va uning ichidagi token.
    async fn form(&self, uri: &str, fields: &[(&str, &str)]) -> Value {
        let request = Request::post(uri)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(serde_urlencoded::to_string(fields).unwrap()));
        self.send(request.unwrap()).await.json()
    }

    async fn set_visibility(&self, admin: &str, layer: &Value, visibility: &str) {
        let mut settings = layer.clone();
        settings["visibility"] = visibility.into();
        let uri = format!("/api/layers/{}", layer["id"]);
        assert_eq!(self.call(admin, Method::PATCH, &uri, Some(settings)).await.status, StatusCode::OK);
    }
}

fn point(x: f64, y: f64, properties: Value) -> Value {
    json!({ "type": "Feature", "geometry": { "type": "Point", "coordinates": [x, y] }, "properties": properties })
}

const EDITOR_ROLE: i64 = 3;
const VIEWER_ROLE: i64 = 4;

/// Rol nomi xizmat sxemasi bilan bir xil bo'lsa ham qayta ishga tushish buzilmasligi kerak.
#[sqlx::test(migrations = false)]
async fn restart_keeps_the_database_intact(pool: PgPool) {
    let server = Server::start(pool.clone()).await;
    server.admin().await;
    let restarted = Server::start(pool).await;
    restarted.admin().await;
    let schemas: Vec<String> =
        sqlx::query_scalar("SELECT schemaname::text FROM pg_tables WHERE tablename = '_sqlx_migrations'")
            .fetch_all(&restarted.pool)
            .await
            .unwrap();
    assert_eq!(schemas, ["public"]);
}

#[sqlx::test(migrations = false)]
async fn login_is_checked_and_throttled(pool: PgPool) {
    let server = Server::start(pool).await;
    assert_eq!(server.get("", "/api/auth/me").await.json(), Value::Null);
    let admin = server.admin().await;
    assert_eq!(server.get(&admin, "/api/auth/me").await.json()["username"], "admin");

    let wrong = json!({ "username": "admin", "password": "xato" });
    for _ in 0..10 {
        assert_eq!(server.post("", "/api/auth/login", wrong.clone()).await.status, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(server.post("", "/api/auth/login", wrong).await.status, StatusCode::TOO_MANY_REQUESTS);

    assert_eq!(server.post(&admin, "/api/auth/logout", json!({})).await.status, StatusCode::OK);
    assert_eq!(server.get(&admin, "/api/auth/me").await.json(), Value::Null);
}

#[sqlx::test(migrations = false)]
async fn restricted_layers_are_hidden_everywhere(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let layer = server.cities(&admin).await;
    let (id, name) = (&layer["id"], layer["name"].as_str().unwrap());
    let viewer = server.user(&admin, "kuzatuvchi", VIEWER_ROLE).await;

    let paths = [
        format!("/api/layers/{id}/features"),
        format!("/api/layers/{id}/schema"),
        format!("/tiles/{name}/0/0/0"),
        format!("/ogc/collections/{name}/items"),
        format!(
            "/wms?request=GetMap&version=1.1.1&layers={name}&srs=EPSG:3857&bbox=0,0,9,9&width=9&height=9"
        ),
    ];
    for token in ["", &viewer] {
        assert_eq!(server.get(token, "/api/layers").await.json(), json!([]));
        for path in &paths {
            assert_eq!(server.get(token, path).await.status, StatusCode::NOT_FOUND, "{path}");
        }
        let esri =
            server.get(token, &format!("/arcgis/rest/services/{name}/FeatureServer/0/query?where=1=1")).await;
        assert_eq!(esri.json()["error"]["code"], if token.is_empty() { 499 } else { 404 });
    }

    let grants = json!([{ "role_id": VIEWER_ROLE, "can_edit": false }]);
    let uri = format!("/api/layers/{id}/grants");
    assert_eq!(server.call(&admin, Method::PUT, &uri, Some(grants)).await.status, StatusCode::NO_CONTENT);
    for path in &paths {
        assert_eq!(server.get(&viewer, path).await.status, StatusCode::OK, "{path}");
        assert_eq!(server.get("", path).await.status, StatusCode::NOT_FOUND, "{path}");
    }
}

#[sqlx::test(migrations = false)]
async fn features_can_be_edited_only_by_editors(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let layer = server.cities(&admin).await;
    server.set_visibility(&admin, &layer, "public").await;
    let viewer = server.user(&admin, "kuzatuvchi", VIEWER_ROLE).await;
    let editor = server.user(&admin, "muharrir", EDITOR_ROLE).await;
    let uri = format!("/api/layers/{}/features", layer["id"]);
    let input = point(71.78, 40.38, json!({ "nomi": "Farg'ona", "aholi": 300_000 }));

    assert_eq!(server.post("", &uri, input.clone()).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(server.post(&viewer, &uri, input.clone()).await.status, StatusCode::FORBIDDEN);
    let created = server.post(&editor, &uri, input).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.json());
    let created = created.json();
    assert_eq!(created["properties"]["nomi"], "Farg'ona");
    assert_eq!(created["geometry"]["coordinates"], json!([71.78, 40.38]));

    let item = format!("{uri}/{}", created["id"]);
    let patch = json!({ "properties": { "aholi": 310_000 } });
    let updated = server.call(&editor, Method::PUT, &item, Some(patch)).await.json();
    assert_eq!(updated["properties"], json!({ "nomi": "Farg'ona", "aholi": 310_000 }));
    assert_eq!(updated["geometry"], created["geometry"]);
    let moved = json!({ "geometry": { "type": "Point", "coordinates": [71.5, 40.5] } });
    let moved = server.call(&editor, Method::PUT, &item, Some(moved)).await.json();
    assert_eq!(moved["geometry"]["coordinates"], json!([71.5, 40.5]));
    assert_eq!(moved["properties"], updated["properties"]);

    assert_eq!(server.call(&editor, Method::DELETE, &item, None).await.status, StatusCode::NO_CONTENT);
    assert_eq!(server.get("", &item).await.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = false)]
async fn bad_input_is_rejected_with_400(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let new_layer = json!({ "source": "empty", "title": "Yerlar", "parent_id": null, "geometry": "polygon",
        "fields": [{ "name": "maydon", "type": "real" }] });
    let layer = server.post(&admin, "/api/layers", new_layer).await.json();
    let uri = format!("/api/layers/{}/features", layer["id"]);

    let polygon = |ring: Value| json!({ "type": "Polygon", "coordinates": [ring] });
    let bow_tie = polygon(json!([[0, 0], [1, 1], [1, 0], [0, 1], [0, 0]]));
    let square = polygon(json!([[0, 0], [1, 0], [1, 1], [0, 1], [0, 0]]));
    let cases = [
        json!({ "geometry": bow_tie, "properties": {} }),
        json!({ "geometry": { "type": "Point", "coordinates": [0, 0] }, "properties": {} }),
        json!({ "geometry": { "type": "Polygon", "coordinates": "x" }, "properties": {} }),
        json!({ "geometry": square, "properties": { "yoq_ustun": 1 } }),
        json!({ "geometry": square, "properties": { "maydon": "matn" } }),
        json!({ "properties": {} }),
    ];
    for case in cases {
        let reply = server.post(&admin, &uri, case.clone()).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{case} → {}", reply.json());
    }
    let valid = json!({ "geometry": square, "properties": { "maydon": 1.5 } });
    assert_eq!(server.post(&admin, &uri, valid).await.status, StatusCode::CREATED);
}

#[sqlx::test(migrations = false)]
async fn filters_and_bbox_narrow_results(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let layer = server.cities(&admin).await;
    let uri = format!("/api/layers/{}/features", layer["id"]);
    let names = async |query: &str| -> Vec<String> {
        let body = server.get(&admin, &format!("{uri}?{query}")).await.json();
        let features = body["features"].as_array().unwrap_or_else(|| panic!("{body}")).clone();
        features.iter().map(|feature| feature["properties"]["nomi"].as_str().unwrap().to_owned()).collect()
    };
    assert_eq!(names("filter=aholi%20%3E%201000000").await, ["Toshkent"]);
    assert_eq!(names("filter=nomi%20LIKE%20'sam%25'").await, ["Samarqand"]);
    assert_eq!(names("bbox=66,39,67,40").await, ["Samarqand"]);
    assert_eq!(names("limit=1&offset=1").await, ["Samarqand"]);
    let injection = server.get(&admin, &format!("{uri}?filter=1%3D1;DROP%20TABLE%20yergis.users")).await;
    assert_eq!(injection.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = false)]
async fn tiles_refresh_after_an_edit(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let layer = server.cities(&admin).await;
    let world = json!({ "type": "FeatureCollection", "features": [{ "type": "Feature", "properties": {},
        "geometry": { "type": "Polygon",
            "coordinates": [[[-180, -90], [180, -90], [180, 90], [-180, 90], [-180, -90]]] } }] });
    server.post(&admin, "/api/layers/import?title=Dunyo", world).await;
    assert_eq!(server.get(&admin, "/tiles/dunyo/0/0/0").await.status, StatusCode::OK);

    let tile = format!("/tiles/{}/0/0/0.pbf", layer["name"].as_str().unwrap());
    let before = server.get(&admin, &tile).await;
    assert_eq!(before.status, StatusCode::OK);
    assert!(before.body.windows(8).any(|window| window == b"Toshkent"));

    let uri = format!("/api/layers/{}/features", layer["id"]);
    server.post(&admin, &uri, point(60.6, 41.55, json!({ "nomi": "Urganch", "aholi": 1 }))).await;
    let after = server.get(&admin, &tile).await;
    assert!(after.body.windows(7).any(|window| window == b"Urganch"));

    let empty = format!("/tiles/{}/3/0/7", layer["name"].as_str().unwrap());
    assert_eq!(server.get(&admin, &empty).await.status, StatusCode::NO_CONTENT);
    assert_eq!(server.get(&admin, "/tiles/shaharlar/1/9/0").await.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = false)]
async fn existing_tables_are_published(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    for sql in [
        r#"CREATE TABLE "Yo'llar" (id serial PRIMARY KEY, "Nomi ""A""" text, geom geometry(LineString, 32642))"#,
        r#"INSERT INTO "Yo'llar" VALUES (1, 'M39', ST_Transform('SRID=4326;LINESTRING(69 41, 73 42)', 32642))"#,
        "CREATE TABLE kalitsiz (geom geometry(Point, 4326))",
    ] {
        sqlx::query(sql).execute(&server.pool).await.unwrap();
    }
    let tables = server.get(&admin, "/api/tables").await.json();
    assert_eq!(tables.as_array().unwrap().len(), 2, "{tables}");

    let publish = |table: &str| {
        json!({ "source": "table", "title": "Yo'llar", "parent_id": null, "schema": "public",
            "table": table, "geom_column": "geom" })
    };
    assert_eq!(server.post(&admin, "/api/layers", publish("kalitsiz")).await.status, StatusCode::BAD_REQUEST);
    let layer = server.post(&admin, "/api/layers", publish("Yo'llar")).await;
    assert_eq!(layer.status, StatusCode::CREATED, "{}", layer.json());
    let layer = layer.json();
    let body = server.get(&admin, &format!("/api/layers/{}/features", layer["id"])).await.json();
    assert_eq!(body["features"][0]["properties"], json!({ "Nomi \"A\"": "M39" }));
    let x = body["features"][0]["geometry"]["coordinates"][0][0].as_f64().unwrap();
    assert!((x - 69.0).abs() < 1e-6);
    // UTM qatlam: butun dunyo, o'z hududi va juda uzoq tile ham xatosiz ishlashi kerak.
    let name = layer["name"].as_str().unwrap();
    for (tile, status) in
        [("0/0/0", StatusCode::OK), ("6/44/23", StatusCode::OK), ("6/10/40", StatusCode::NO_CONTENT)]
    {
        assert_eq!(server.get(&admin, &format!("/tiles/{name}/{tile}")).await.status, status, "{tile}");
    }
    for (bbox, count) in [("-180,-90,180,90", 1), ("70,41,71,42", 1), ("-100,-50,-90,-40", 0)] {
        let uri = format!("/api/layers/{}/features?bbox={bbox}", layer["id"]);
        assert_eq!(server.get(&admin, &uri).await.json()["numberMatched"], count, "{bbox}");
    }
}

#[sqlx::test(migrations = false)]
async fn groups_cannot_form_a_cycle(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let group = async |title: &str, parent: Value| {
        let body = json!({ "source": "group", "title": title, "parent_id": parent });
        server.post(&admin, "/api/layers", body).await.json()
    };
    let mut outer = group("Tashqi", Value::Null).await;
    let inner = group("Ichki", outer["id"].clone()).await;
    outer["parent_id"] = inner["id"].clone();
    let uri = format!("/api/layers/{}", outer["id"]);
    let reply = server.call(&admin, Method::PATCH, &uri, Some(outer.clone())).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);

    let cyclic = json!([{ "id": outer["id"], "parent_id": inner["id"], "sort_order": 1 }]);
    let order =
        async |body: Value| server.call(&admin, Method::PUT, "/api/layers/order", Some(body)).await.status;
    assert_eq!(order(cyclic).await, StatusCode::BAD_REQUEST);
    let flat = json!([
        { "id": inner["id"], "parent_id": null, "sort_order": 1 }, { "id": outer["id"], "parent_id": null, "sort_order": 2 }
    ]);
    assert_eq!(order(flat).await, StatusCode::NO_CONTENT);
    assert_eq!(server.get(&admin, "/api/layers").await.json()[0]["title"], "Ichki");
}

#[sqlx::test(migrations = false)]
async fn last_administrator_is_protected(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    for patch in [json!({ "active": false }), json!({ "role_id": VIEWER_ROLE })] {
        let reply = server.call(&admin, Method::PATCH, "/api/users/1", Some(patch)).await;
        assert_eq!(reply.status, StatusCode::CONFLICT);
    }
    let editor = server.user(&admin, "muharrir", EDITOR_ROLE).await;
    assert_eq!(server.get(&editor, "/api/users").await.status, StatusCode::FORBIDDEN);
    let promote = json!({ "role_id": 1 });
    assert_eq!(
        server.call(&editor, Method::PATCH, "/api/users/2", Some(promote)).await.status,
        StatusCode::FORBIDDEN
    );

    let disable = json!({ "active": false });
    assert_eq!(
        server.call(&admin, Method::PATCH, "/api/users/2", Some(disable)).await.status,
        StatusCode::OK
    );
    assert_eq!(server.get(&editor, "/api/auth/me").await.json(), Value::Null);
}

#[sqlx::test(migrations = false)]
async fn analysis_creates_new_layers(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let cities = server.cities(&admin).await;
    let analyse = async |title: &str, layer: &Value, operation: Value| {
        let body = json!({ "layer_id": layer["id"], "title": title, "operation": operation });
        let reply = server.post(&admin, "/api/analysis", body).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{title}: {}", reply.json());
        reply.json()
    };
    let buffer = analyse("Bufer", &cities, json!({ "type": "buffer", "meters": 1000 })).await;
    let table = buffer["table"].as_str().unwrap();
    let area: f64 = sqlx::query_scalar(&format!("SELECT ST_Area(geom::geography) FROM {table} LIMIT 1"))
        .fetch_one(&server.pool)
        .await
        .unwrap();
    // Doira 32 qirrali ko'pburchak bilan yaqinlashtiriladi, shuning uchun yuzasi biroz kichik.
    assert!((3.08e6..3.15e6).contains(&area), "{area}");

    analyse("Markazlar", &buffer, json!({ "type": "centroid" })).await;
    analyse("Birlashma", &buffer, json!({ "type": "dissolve" })).await;
    analyse("Qobiq", &buffer, json!({ "type": "convex_hull" })).await;
    let clipped = analyse("Kesishma", &cities, json!({ "type": "intersection", "with": buffer["id"] })).await;
    let count = server.get(&admin, &format!("/api/layers/{}/schema", clipped["id"])).await.json();
    assert_eq!(count["feature_count"], 2);
}

#[sqlx::test(migrations = false)]
async fn ogc_clients_can_page_through_items(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let layer = server.cities(&admin).await;
    server.set_visibility(&admin, &layer, "public").await;
    for path in ["/ogc", "/ogc/", "/ogc/conformance", "/ogc/collections/shaharlar"] {
        assert_eq!(server.get("", path).await.status, StatusCode::OK, "{path}");
    }
    let api = server.get("", "/ogc/api").await.json();
    assert_eq!(api["paths"]["/collections/{collectionId}/items"]["get"]["parameters"][2]["name"], "limit");
    let first = server.get("", "/ogc/collections/shaharlar/items?limit=1").await.json();
    let next = first["links"][1]["href"].as_str().unwrap().strip_prefix("http://gis.test").unwrap();
    let second = server.get("", next).await.json();
    assert_eq!(second["features"][0]["properties"]["nomi"], "Samarqand");
    assert_eq!(second["links"].as_array().unwrap().len(), 1);
}

#[sqlx::test(migrations = false)]
async fn arcgis_clients_can_query(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let layer = server.cities(&admin).await;
    server.set_visibility(&admin, &layer, "public").await;
    let base = "/arcgis/rest/services/shaharlar/FeatureServer/0";
    let info = server.get("", &format!("{base}?f=json")).await.json();
    assert_eq!(info["geometryType"], "esriGeometryPoint");
    assert_eq!(info["objectIdField"], "fid");

    let query = format!("{base}/query?where=aholi%3E1000000&outFields=*&outSR=102100&f=json");
    let body = server.get("", &query).await.json();
    assert_eq!(body["features"][0]["attributes"]["nomi"], "Toshkent");
    let x = body["features"][0]["geometry"]["x"].as_f64().unwrap();
    assert!((x - 7_707_761.0).abs() < 5.0, "{x}");

    let page = server.get("", &format!("{base}/query?where=1%3D1&resultRecordCount=1")).await.json();
    assert_eq!(page["exceededTransferLimit"], true);
    assert_eq!(page["features"].as_array().unwrap().len(), 1);
    let count = server.get("", &format!("{base}/query?where=1%3D1&returnCountOnly=true")).await.json();
    assert_eq!(count["count"], 2);

    let ask = async |parameters: &str| {
        let body = server.get("", &format!("{base}/query?f=json&where=1%3D1&{parameters}")).await.json();
        let rows = body["features"].as_array().cloned().unwrap_or_default();
        (rows.into_iter().map(|row| row["attributes"].clone()).collect::<Vec<_>>(), body)
    };
    let (rows, _) = ask("outFields=nomi&orderByFields=AHOLI%20ASC").await;
    assert_eq!(rows[0]["nomi"], "Samarqand");
    let statistics = r#"[{"statisticType":"sum","onStatisticField":"aholi","outStatisticFieldName":"jami"},
        {"statisticType":"count","onStatisticField":"fid"}]"#;
    let encoded = serde_urlencoded::to_string([("outStatistics", statistics)]).unwrap();
    assert_eq!(ask(&encoded).await.0, [json!({ "jami": 3_550_000, "count_fid": 2 })]);
    let (rows, body) =
        ask(&format!("{encoded}&groupByFieldsForStatistics=nomi&orderByFields=jami%20desc")).await;
    assert_eq!(rows[0], json!({ "nomi": "Toshkent", "jami": 3_000_000, "count_fid": 1 }));
    assert_eq!(body["fields"][1]["name"], "jami");
    let (rows, _) = ask("returnDistinctValues=true&outFields=nomi").await;
    assert_eq!(rows, [json!({ "nomi": "Samarqand" }), json!({ "nomi": "Toshkent" })]);
    let (_, body) = ask("returnExtentOnly=true&objectIds=1").await;
    assert_eq!((&body["count"], &body["extent"]["xmin"]), (&json!(1), &json!(69.24)));
    let near =
        "geometry=69.24,41.32&geometryType=esriGeometryPoint&units=esriSRUnit_Kilometer&outFields=nomi";
    assert_eq!(ask(&format!("{near}&distance=1")).await.0.len(), 0);
    assert_eq!(ask(&format!("{near}&distance=2")).await.0.len(), 1);
    for wrong in
        ["orderByFields=yoq", "having=1%3D1", "spatialRel=esriSpatialRelRelation", "outStatistics=%5B1"]
    {
        assert_eq!(ask(wrong).await.1["error"]["code"], 400, "{wrong}");
    }
}

const SHAPEFILE: &[u8] = include_bytes!("../data/uchastkalar.zip");
const GEOPACKAGE: &[u8] = include_bytes!("../data/tuman.gpkg");

#[sqlx::test(migrations = false)]
async fn shapefiles_are_imported(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let reply = server.upload(&admin, "title=Uchastkalar", SHAPEFILE).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.json());
    let layers = reply.json();
    let uri = format!("/api/layers/{}/features", layers[0]["id"]);
    let features = server.get(&admin, &uri).await.json()["features"].clone();
    // CP1251 matn, 20 xonali raqam va sana buzilmasligi kerak.
    let expected = json!({ "NOMI": "Чилонзор", "KADASTR": "10010203040506070809", "MAYDON": 12.5, "SANA": "2026-12-29" });
    assert_eq!(features[0]["properties"], expected);
    assert_eq!(features.as_array().unwrap().len(), 2);
    // SK-42, 12-zona: teshikli poligon va ikki qismli shakl.
    let rings = &features[0]["geometry"]["coordinates"][0];
    assert_eq!(rings.as_array().unwrap().len(), 2);
    let x = rings[0][0][0].as_f64().unwrap();
    assert!((x - 69.2).abs() < 0.01, "{x}");
    assert_eq!(features[1]["geometry"]["coordinates"].as_array().unwrap().len(), 2);
}

#[sqlx::test(migrations = false)]
async fn geopackages_become_a_group(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let reply = server.upload(&admin, "title=Tuman", GEOPACKAGE).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.json());
    let layers = reply.json();
    let titles: Vec<_> = layers.as_array().unwrap().iter().map(|layer| &layer["title"]).collect();
    assert_eq!(titles, ["nuqtalar", "yollar"]);
    let tree = server.get(&admin, "/api/layers").await.json();
    let group = tree.as_array().unwrap().iter().find(|layer| layer["title"] == "Tuman").unwrap();
    assert!(layers.as_array().unwrap().iter().all(|layer| layer["parent_id"] == group["id"]));

    let uri = format!("/api/layers/{}/features", layers[0]["id"]);
    let feature = server.get(&admin, &uri).await.json()["features"][0].clone();
    assert_eq!(feature["properties"], json!({ "nomi": "Bekat", "soni": 7, "faol": true, "narx": 1.5 }));
    let x = feature["geometry"]["coordinates"][0].as_f64().unwrap();
    assert!((x - 69.0).abs() < 1e-6, "{x}");
}

#[sqlx::test(migrations = false)]
async fn broken_uploads_leave_nothing_behind(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let cases: [(&str, &[u8]); 6] = [
        ("title=A", b"salom"),
        ("title=B", b"PK\x03\x04buzuq"),
        ("title=C", &SHAPEFILE[..SHAPEFILE.len() / 2]),
        ("title=D", &GEOPACKAGE[..5000]),
        ("title=E&srid=999999", SHAPEFILE),
        ("title=F", br#"{"type":"FeatureCollection","features":[]}"#),
    ];
    for (query, file) in cases {
        let reply = server.upload(&admin, query, file).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{query}: {}", reply.json());
    }
    let tables: i64 = sqlx::query_scalar("SELECT count(*) FROM pg_tables WHERE schemaname = 'gis'")
        .fetch_one(&server.pool)
        .await
        .unwrap();
    assert_eq!(tables, 0);
}

#[sqlx::test(migrations = false)]
async fn arcgis_clients_can_edit(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    server.cities(&admin).await;
    let base = "/arcgis/rest/services/shaharlar/FeatureServer/0";
    let login = [("username", "admin"), ("password", ADMIN_PASSWORD), ("f", "json")];
    let token =
        server.form("/arcgis/tokens/generateToken", &login).await["token"].as_str().unwrap().to_owned();
    let info = server.get("", &format!("{base}?f=json&token={token}")).await.json();
    assert_eq!(info["capabilities"], "Query,Create,Update,Delete,Editing");

    let adds = json!([{
        "geometry": { "x": 7_707_761.0, "y": 5_054_000.0, "spatialReference": { "wkid": 102_100 } },
        "attributes": { "fid": null, "nomi": "Yangi", "aholi": 5.0, "Shape__Area": 1 }
    }]);
    let updates = json!([{ "attributes": { "fid": 1, "aholi": 3_100_000.0 } }]);
    let fields = [
        ("token", token.as_str()),
        ("adds", &adds.to_string()),
        ("updates", &updates.to_string()),
        ("deletes", "2"),
    ];
    let body = server.form(&format!("{base}/applyEdits"), &fields).await;
    let success = |key: &str| body[key][0]["success"] == true;
    assert!(success("addResults") && success("updateResults") && success("deleteResults"), "{body}");

    let query = format!("{base}/query?where=1%3D1&outFields=*&token={token}");
    let features = server.get("", &query).await.json()["features"].clone();
    assert_eq!(features[0]["attributes"], json!({ "nomi": "Toshkent", "aholi": 3_100_000, "fid": 1 }));
    assert_eq!(features[1]["attributes"]["nomi"], "Yangi");
    assert!((features[1]["geometry"]["x"].as_f64().unwrap() - 69.24).abs() < 0.001);
    assert_eq!(features.as_array().unwrap().len(), 2);

    // Esri'ning Python kutubxonasi shu ko'rinishda yuboradi.
    let part = |name: &str, value: &str| {
        format!("--x\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
    };
    let body = part("token", &token) + &part("deletes", "1") + "--x--\r\n";
    let request = Request::post(format!("{base}/applyEdits"))
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=x")
        .body(Body::from(body));
    let reply = server.send(request.unwrap()).await.json();
    assert_eq!(reply["deleteResults"][0]["success"], true, "{reply}");
}

#[sqlx::test(migrations = false)]
async fn failed_arcgis_edits_roll_back(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let layer = server.cities(&admin).await;
    server.set_visibility(&admin, &layer, "public").await;
    let uri = "/arcgis/rest/services/shaharlar/FeatureServer/0/deleteFeatures";

    assert_eq!(server.form(uri, &[("objectIds", "1")]).await["error"]["code"], 499);
    assert_eq!(server.form(uri, &[("objectIds", "1"), ("token", "eskirgan")]).await["error"]["code"], 498);
    let viewer = server.user(&admin, "kuzatuvchi", VIEWER_ROLE).await;
    assert_eq!(server.form(uri, &[("objectIds", "1"), ("token", &viewer)]).await["error"]["code"], 403);

    let body = server.form(uri, &[("objectIds", "1,999"), ("token", &admin)]).await;
    assert_eq!(body["deleteResults"][0]["error"]["code"], 1003);
    let count = format!("/api/layers/{}/features", layer["id"]);
    assert_eq!(server.get("", &count).await.json()["numberMatched"], 2);

    let partial = [("objectIds", "1,999"), ("token", &admin), ("rollbackOnFailure", "false")];
    let body = server.form(uri, &partial).await;
    assert_eq!(body["deleteResults"][0]["success"], true);
    assert_eq!(body["deleteResults"][1]["success"], false);
    assert_eq!(server.get("", &count).await.json()["numberMatched"], 1);
}

/// Cookie bilan kelgan begona forma tahrir qila olmasligi kerak.
#[sqlx::test(migrations = false)]
async fn arcgis_edits_ignore_cookies(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let layer = server.cities(&admin).await;
    server.set_visibility(&admin, &layer, "public").await;
    let request = Request::post("/arcgis/rest/services/shaharlar/FeatureServer/0/deleteFeatures")
        .header(header::COOKIE, format!("yergis_session={admin}"))
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from("objectIds=1"));
    assert_eq!(server.send(request.unwrap()).await.json()["error"]["code"], 499);
}

#[sqlx::test(migrations = false)]
async fn wms_draws_and_identifies_features(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let layer = server.cities(&admin).await;
    server.set_visibility(&admin, &layer, "public").await;
    let view = "layers=shaharlar&crs=EPSG:4326&bbox=41.26,69.19,41.36,69.29&width=100&height=100";

    let png = server
        .get("", &format!("/wms?service=WMS&version=1.3.0&REQUEST=GetMap&{view}&transparent=TRUE"))
        .await;
    assert_eq!(png.status, StatusCode::OK);
    let image = tiny_skia::Pixmap::decode_png(&png.body).unwrap();
    let alpha = |x, y| image.pixel(x, y).unwrap().alpha();
    assert!(alpha(50, 50) > 0, "Toshkent rasm markazida chizilishi kerak");
    assert_eq!(alpha(5, 5), 0);

    let info = format!(
        "/wms?version=1.3.0&request=GetFeatureInfo&{view}&query_layers=shaharlar&info_format=application/json"
    );
    let hit = server.get("", &format!("{info}&i=51&j=49")).await.json();
    assert_eq!(hit["features"][0]["properties"]["nomi"], "Toshkent");
    let miss = server.get("", &format!("{info}&i=5&j=5")).await.json();
    assert_eq!(miss["features"], json!([]));

    let huge = view.replace("width=100", "width=90000");
    assert_eq!(
        server.get("", &format!("/wms?version=1.3.0&request=GetMap&{huge}")).await.status,
        StatusCode::BAD_REQUEST
    );
}

#[sqlx::test(migrations = false)]
async fn stale_edits_are_refused_and_history_restores(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let layer = server.cities(&admin).await;
    let base = format!("/api/layers/{}", layer["id"]);
    let item = format!("{base}/features/1");
    let original = server.get(&admin, &item).await.json();
    let edit =
        |aholi: i64, revision: &Value| json!({ "properties": { "aholi": aholi }, "revision": revision });

    let first = server.call(&admin, Method::PUT, &item, Some(edit(1, &original["revision"]))).await;
    assert_eq!(first.status, StatusCode::OK);
    // Ikkinchi foydalanuvchi hali eski holatni ko'rib turibdi.
    let stale = server.call(&admin, Method::PUT, &item, Some(edit(2, &original["revision"]))).await;
    assert_eq!(stale.status, StatusCode::CONFLICT);
    let stale_delete = format!("{item}?revision={}", original["revision"].as_str().unwrap());
    assert_eq!(server.call(&admin, Method::DELETE, &stale_delete, None).await.status, StatusCode::CONFLICT);
    assert_eq!(server.call(&admin, Method::DELETE, &item, None).await.status, StatusCode::NO_CONTENT);

    let deleted = server.get(&admin, &format!("{base}/history")).await.json();
    assert_eq!(deleted[0]["properties"], json!({ "nomi": "Toshkent", "aholi": 1 }));
    let undelete = format!("{base}/history/{}/restore", deleted[0]["id"]);
    let restored = server.post(&admin, &undelete, Value::Null).await.json();
    assert_eq!((&restored["id"], &restored["geometry"]), (&original["id"], &original["geometry"]));

    let entries = server.get(&admin, &format!("{base}/history?feature_id=1")).await.json();
    let actions: Vec<_> =
        entries.as_array().unwrap().iter().map(|entry| entry["action"].as_str().unwrap()).collect();
    assert_eq!(actions, ["create", "delete", "update"]);
    let undo = format!("{base}/history/{}/restore", entries[2]["id"]);
    let undone = server.post(&admin, &undo, Value::Null).await.json();
    assert_eq!(undone["properties"], original["properties"]);
    assert_eq!(undone["revision"], original["revision"]);

    let viewer = server.user(&admin, "kuzatuvchi", VIEWER_ROLE).await;
    server.set_visibility(&admin, &layer, "public").await;
    assert_eq!(server.get(&viewer, &format!("{base}/history")).await.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = false)]
async fn users_change_their_own_password(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let session = server.user(&admin, "muharrir", EDITOR_ROLE).await;
    let other = server.login("muharrir", USER_PASSWORD).await;
    let change = |current: &str| json!({ "current": current, "new": "yangi-parol-456" });
    assert_eq!(
        server.post(&session, "/api/auth/password", change("xato")).await.status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        server.post(&session, "/api/auth/password", change(USER_PASSWORD)).await.status,
        StatusCode::OK
    );
    assert_eq!(server.get(&session, "/api/auth/me").await.json()["username"], "muharrir");
    assert_eq!(server.get(&other, "/api/auth/me").await.json(), Value::Null);
    server.login("muharrir", "yangi-parol-456").await;
}

/// Eksport qilingan fayl qayta import qilinganda ma'lumot o'zgarmasligi kerak.
#[sqlx::test(migrations = false)]
async fn exports_can_be_imported_back(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let layers = server.upload(&admin, "title=Uchastkalar", SHAPEFILE).await.json();
    let uri = |layer: &Value| format!("/api/layers/{}", layer["id"]);
    let read = async |layer: &Value| {
        let mut features =
            server.get(&admin, &format!("{}/features", uri(layer))).await.json()["features"].clone();
        // GeoJSON matnida 9 xona, WKB'da to'liq aniqlik: solishtirish uchun yaxlitlaymiz.
        round(&mut features);
        features
    };
    let original = read(&layers[0]).await;
    for format in ["geojson", "gpkg", "shp"] {
        let file = server.get(&admin, &format!("{}/export?format={format}", uri(&layers[0]))).await;
        assert_eq!(file.status, StatusCode::OK, "{format}");
        let reply = server.upload(&admin, &format!("title={format}"), &file.body).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{format}: {}", reply.json());
        assert_eq!(read(&reply.json()[0]).await, original, "{format}");
    }
    let excel =
        server.get(&admin, &format!("{}/export?format=xlsx&filter=MAYDON%3E10", uri(&layers[0]))).await;
    assert!(excel.body.starts_with(b"PK"));
    assert_eq!(
        server.get("", &format!("{}/export?format=xlsx", uri(&layers[0]))).await.status,
        StatusCode::NOT_FOUND
    );
}

fn round(value: &mut Value) {
    match value {
        Value::Number(number) if number.is_f64() => {
            *value = json!((number.as_f64().unwrap() * 1e7).round() / 1e7);
        }
        Value::Array(items) => items.iter_mut().for_each(round),
        Value::Object(fields) => fields.values_mut().for_each(round),
        _ => {}
    }
}

#[sqlx::test(migrations = false)]
async fn parcels_are_split_and_merged(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let parcel = json!({ "type": "FeatureCollection", "features": [{
        "type": "Feature", "properties": { "egasi": "Ali" },
        "geometry": { "type": "Polygon", "coordinates": [[[69.0, 41.0], [69.3, 41.0], [69.3, 41.1], [69.0, 41.1], [69.0, 41.0]]] }
    }]});
    let layer = server.post(&admin, "/api/layers/import?title=Yer", parcel).await.json()[0].clone();
    let base = format!("/api/layers/{}/features", layer["id"]);
    let before = server.get(&admin, &format!("{base}/1")).await.json();

    let line = |x: f64| json!({ "type": "LineString", "coordinates": [[x, 40.9], [x, 41.2]] });
    let split = async |x: f64| {
        let body = json!({ "line": line(x), "revision": before["revision"] });
        server.post(&admin, &format!("{base}/1/split"), body).await
    };
    assert_eq!(split(75.0).await.status, StatusCode::BAD_REQUEST);
    let ids = split(69.1).await.json();
    assert_eq!(ids, json!([1, 2]));
    let (big, small) = (
        server.get(&admin, &format!("{base}/1")).await.json(),
        server.get(&admin, &format!("{base}/2")).await.json(),
    );
    assert_eq!(small["properties"], before["properties"]);
    let area = |feature: &Value| feature["area"].as_f64().unwrap_or_else(|| panic!("{feature}"));
    assert!((area(&big) / area(&small) - 2.0).abs() < 0.001);
    // Uzun qirraga yangi nuqta qo'shilgani uchun ellipsoiddagi yuza juda oz farq qiladi.
    let is_same = |a: f64, b: f64| (a / b - 1.0).abs() < 1e-4;
    assert!(is_same(area(&big) + area(&small), area(&before)));

    // Qo'shni chegaralar 0,1 nanometrga farq qilsa ham, orada tirqish qolmasligi kerak.
    sqlx::query("UPDATE gis.yer SET geom = ST_Translate(geom, -1e-14, 0) WHERE fid = 2")
        .execute(&server.pool)
        .await
        .unwrap();
    let merged = server.post(&admin, &format!("{base}/1/merge"), json!({ "with": [2] })).await.json();
    assert!(is_same(area(&merged), area(&before)));
    assert!(is_same(merged["length"].as_f64().unwrap(), before["length"].as_f64().unwrap()));
    assert_eq!(server.get(&admin, &format!("{base}/2")).await.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = false)]
async fn search_respects_settings_and_access(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let mut layer = server.cities(&admin).await;
    // «nomi» ustuni importdayoq qidiruvga olinadi.
    assert_eq!(server.get(&admin, "/api/search?q=tosh").await.json()[0]["text"], "Toshkent");
    layer["search_field"] = "nomi".into();
    layer["style"]["category"] =
        json!({ "field": "nomi", "colors": [{ "value": "Toshkent", "color": "#ff0000" }] });
    server.set_visibility(&admin, &layer, "restricted").await;
    let hits = server.get(&admin, "/api/search?q=tosh").await.json();
    assert_eq!(hits[0]["text"], "Toshkent");
    assert_eq!(hits.as_array().unwrap().len(), 1);
    assert_eq!(server.get(&admin, "/api/search?q=%25%25").await.json(), json!([]));
    assert_eq!(server.get("", "/api/search?q=tosh").await.json(), json!([]));

    let values = server.get(&admin, &format!("/api/layers/{}/values?field=nomi", layer["id"])).await.json();
    assert_eq!(values, json!(["Samarqand", "Toshkent"]));
    let png = "/wms?version=1.1.1&request=GetMap&layers=shaharlar&srs=EPSG:4326&bbox=69.19,41.26,69.29,41.36&width=100&height=100";
    let image = tiny_skia::Pixmap::decode_png(&server.get(&admin, png).await.body).unwrap();
    let color = image.pixel(50, 50).unwrap();
    assert!(color.red() > 200 && color.green() < 150, "{color:?}");
}

#[sqlx::test(migrations = false)]
async fn attachments_follow_layer_access(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let layer = server.cities(&admin).await;
    let base = format!("/api/layers/{}", layer["id"]);
    let attach = async |token: &str, name: &str| {
        let request = Request::post(format!("{base}/features/1/attachments?name={name}"))
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::from("salom"));
        server.send(request.unwrap()).await
    };
    let file = attach(&admin, "akt%20%E2%84%961.html").await;
    assert_eq!(file.status, StatusCode::CREATED, "{}", file.json());
    let uri = format!("{base}/attachments/{}", file.json()["id"]);
    let request =
        Request::get(&uri).header(header::AUTHORIZATION, format!("Bearer {admin}")).body(Body::empty());
    let response = server.router.clone().oneshot(request.unwrap()).await.unwrap();
    // HTML brauzerda ochilmasligi, faqat yuklanishi kerak.
    let disposition = response.headers()[header::CONTENT_DISPOSITION].to_str().unwrap();
    assert_eq!(disposition, "attachment; filename*=UTF-8''akt%20%E2%84%961.html");

    assert_eq!(server.get("", &uri).await.status, StatusCode::NOT_FOUND);
    server.set_visibility(&admin, &layer, "public").await;
    assert_eq!(server.get("", &uri).await.body, b"salom");
    let viewer = server.user(&admin, "kuzatuvchi", VIEWER_ROLE).await;
    assert_eq!(attach(&viewer, "a.txt").await.status, StatusCode::FORBIDDEN);
    assert_eq!(attach(&admin, "a%2Fb.txt").await.status, StatusCode::BAD_REQUEST);
    assert_eq!(server.call(&admin, Method::DELETE, &uri, None).await.status, StatusCode::NO_CONTENT);
    assert_eq!(server.get(&admin, &format!("{base}/features/1/attachments")).await.json(), json!([]));
}

#[sqlx::test(migrations = false)]
async fn wfs_serves_gml_and_json(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let layer = server.cities(&admin).await;
    assert_eq!(
        server.get("", "/wfs?request=GetFeature&typenames=shaharlar").await.status,
        StatusCode::NOT_FOUND
    );
    server.set_visibility(&admin, &layer, "public").await;
    let text = async |query: &str| {
        String::from_utf8(server.get("", &format!("/wfs?service=WFS&version=2.0.0&{query}")).await.body)
            .unwrap()
    };
    assert!(text("request=GetCapabilities").await.contains("<Name>yergis:shaharlar</Name>"));
    let gml = text("request=GetFeature&typenames=yergis:shaharlar&count=1").await;
    assert!(
        gml.contains("numberMatched=\"2\" numberReturned=\"1\"") && gml.contains("startindex=1"),
        "{gml}"
    );
    assert!(gml.contains("<gml:pos srsDimension=\"2\">41.31 69.24</gml:pos>"), "{gml}");
    let filter = "<Filter><And><BBOX><Envelope><lowerCorner>38 60</lowerCorner><upperCorner>42 70</upperCorner></Envelope></BBOX>\
        <Or><PropertyIsLike wildCard='*' singleChar='?' escapeChar='!'><ValueReference>nomi</ValueReference><Literal>Tosh*</Literal></PropertyIsLike>\
        <PropertyIsLessThan><ValueReference>aholi</ValueReference><Literal>10</Literal></PropertyIsLessThan></Or></And></Filter>";
    let query = serde_urlencoded::to_string([("filter", filter)]).unwrap();
    let body = text(&format!("request=GetFeature&typenames=shaharlar&{query}")).await;
    assert!(body.contains("numberMatched=\"1\"") && body.contains("Toshkent"), "{body}");
    let json = "request=GetFeature&typenames=shaharlar&outputformat=application/json&bbox=39,66,40,67";
    let body: Value = serde_json::from_str(&text(json).await).unwrap();
    assert_eq!(body["features"][0]["properties"]["nomi"], "Samarqand");
    assert_eq!(body["numberMatched"], 1);
}

#[sqlx::test(migrations = false)]
async fn metrics_need_a_token(pool: PgPool) {
    let server = Server::start(pool).await;
    assert_eq!(server.get("", "/metrics").await.status, StatusCode::UNAUTHORIZED);
    server.get("", "/api/auth/me").await;
    let text = String::from_utf8(server.get(METRICS_TOKEN, "/metrics").await.body).unwrap();
    assert!(text.contains("yergis_http_requests_total{area=\"api\",status=\"2xx\"} 1"), "{text}");
}

#[sqlx::test(migrations = false)]
async fn rasters_are_reprojected(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    assert_eq!(
        server.get(&admin, "/api/rasters").await.json(),
        json!([{ "name": "orto.tif", "problem": null }])
    );
    let publish =
        |file: &str| json!({ "source": "raster", "title": "Orto", "parent_id": null, "file": file });
    assert_eq!(
        server.post(&admin, "/api/layers", publish("../data/orto.tif")).await.status,
        StatusCode::NOT_FOUND
    );
    let layer = server.post(&admin, "/api/layers", publish("orto.tif")).await;
    assert_eq!(layer.status, StatusCode::CREATED, "{}", layer.json());

    // UTM dagi fayl WGS 84 rasmda: chap yuqori burchagi qizil kvadrat.
    let png = server.get(&admin, "/wms?version=1.1.1&request=GetMap&layers=orto&srs=EPSG:4326&bbox=69.2165,41.3325,69.2185,41.3345&width=20&height=20").await;
    let image = tiny_skia::Pixmap::decode_png(&png.body).unwrap();
    let color = image.pixel(10, 10).unwrap();
    assert!(color.red() > 240 && color.green() < 15 && color.blue() < 15, "{color:?}");
    let tile = server.get(&admin, "/tiles/orto/13/5671/3062").await;
    assert!(tile.body.starts_with(&[0xFF, 0xD8]) || tile.body.starts_with(b"\x89PNG"));
    assert_eq!(server.get(&admin, "/tiles/orto/13/0/0").await.status, StatusCode::NO_CONTENT);
    assert_eq!(server.get("", "/tiles/orto/13/5671/3062").await.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = false)]
async fn desktop_clients_sign_in_with_basic(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    server.cities(&admin).await;
    let get = async |uri: &str, credentials: &str| {
        let request = Request::get(uri).header(header::HOST, "gis.test");
        let encoded = format!("Basic {}", BASE64_STANDARD.encode(credentials));
        server.send(request.header(header::AUTHORIZATION, encoded).body(Body::empty()).unwrap()).await.status
    };
    let good = format!("admin:{ADMIN_PASSWORD}");
    let paths = [
        "/ogc/collections/shaharlar",
        "/tiles/shaharlar/0/0/0",
        "/arcgis/rest/services/shaharlar/FeatureServer",
    ];
    for path in paths {
        assert_eq!(server.get("", path).await.json()["features"], Value::Null);
        assert_eq!(get(path, &good).await, StatusCode::OK, "{path}");
        assert_eq!(get(path, "admin:xato").await, StatusCode::UNAUTHORIZED, "{path}");
    }
    let logins = "SELECT count(*) FROM yergis.audit_log WHERE action = 'login'";
    let count: i64 = sqlx::query_scalar(logins).fetch_one(&server.pool).await.unwrap();
    assert_eq!(count, 2, "har so'rovda emas, bir marta kiriladi");

    sqlx::query("DELETE FROM yergis.sessions").execute(&server.pool).await.unwrap();
    assert_eq!(get(paths[0], &good).await, StatusCode::OK);
    sqlx::query("UPDATE yergis.users SET active = false").execute(&server.pool).await.unwrap();
    assert_eq!(get(paths[0], &good).await, StatusCode::UNAUTHORIZED);
    // Boshqaruv API'si faqat sessiya bilan ishlaydi.
    assert_eq!(get("/api/users", &good).await, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = false)]
async fn routes_follow_the_road_layer(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let road = |line: Value, speed: Value, oneway: &str| {
        json!({ "type": "Feature", "properties": { "maxspeed": speed, "oneway": oneway },
                "geometry": { "type": "LineString", "coordinates": line } })
    };
    let data = json!({ "type": "FeatureCollection", "features": [
        road(json!([[69.0, 41.0], [69.01, 41.0], [69.02, 41.0]]), json!(60), "no"),
        road(json!([[69.01, 41.0], [69.01, 41.01]]), json!(null), "yes"),
    ]});
    let reply = server.post(&admin, "/api/layers/import?title=yollar", data).await;
    let id = reply.json()[0]["id"].clone();
    let route = async |token: &str, stops: Value, speed: Value| {
        let body =
            json!({ "layer_id": id, "stops": stops, "speed_field": speed, "direction_field": "oneway" });
        server.post(token, "/api/route", body).await
    };
    let there = json!([[69.0, 41.0001], [69.01, 41.01]]);
    let reply = route(&admin, there.clone(), json!("maxspeed")).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    let found = reply.json();
    assert_eq!(found["geometry"]["coordinates"], json!([[69.0, 41.0], [69.01, 41.0], [69.01, 41.01]]));
    let sql = "SELECT ST_Length('LINESTRING(69 41, 69.01 41)'::geography), ST_Length('LINESTRING(69.01 41, 69.01 41.01)'::geography)";
    let (east, north): (f64, f64) = sqlx::query_as(sql).fetch_one(&server.pool).await.unwrap();
    assert!((found["meters"].as_f64().unwrap() - east - north).abs() < 1.0);
    let seconds = east / (60.0 / 3.6) + north / (50.0 / 3.6);
    assert!((found["seconds"].as_f64().unwrap() - seconds).abs() < 0.2);

    let back = route(&admin, json!([[69.01, 41.01], [69.0, 41.0]]), Value::Null).await;
    assert_eq!(back.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        route(&admin, json!([[60.0, 41.0], [69.0, 41.0]]), Value::Null).await.status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(route(&admin, there.clone(), json!("yo'q")).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(route("", there.clone(), Value::Null).await.status, StatusCode::UNAUTHORIZED);
    let viewer = server.user(&admin, "kuzatuvchi", 3).await;
    assert_eq!(route(&viewer, there, Value::Null).await.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = false)]
async fn places_are_found_in_any_script(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let square = json!({ "type": "Feature", "properties": { "nomi": "Toshkent shahri" }, "geometry": {
        "type": "Polygon", "coordinates": [[[69.1, 41.2], [69.4, 41.2], [69.4, 41.4], [69.1, 41.4], [69.1, 41.2]]]
    }});
    let data = json!({ "type": "FeatureCollection", "features": [
        point(70.94, 40.53, json!({ "nomi": "Qo\u{02bb}qon" })), point(69.24, 41.31, json!({ "nomi": "Юнусобод тумани" })),
        point(66.96, 39.65, json!({ "nomi": "Samarqand" })), point(69.25, 41.31, json!({ "nomi": "100% Chorsu" })), square,
    ]});
    let mut layer = server.post(&admin, "/api/layers/import?title=Joylar", data).await.json()[0].clone();
    layer["search_field"] = "nomi".into();
    server.set_visibility(&admin, &layer, "public").await;
    let indexes = "SELECT count(*) FROM pg_indexes WHERE indexname = 'joylar_qidiruv'";
    let count: i64 = sqlx::query_scalar(indexes).fetch_one(&server.pool).await.unwrap();
    assert_eq!(count, 1);

    let first = async |text: &str| {
        let uri = format!("/api/search?{}", serde_urlencoded::to_string([("q", text)]).unwrap());
        server.get("", &uri).await.json()[0]["text"].as_str().unwrap_or_default().to_owned()
    };
    for text in ["Қўқон", "qo'qon", "QÕQON", "qoqon"] {
        assert_eq!(first(text).await, "Qo\u{02bb}qon", "{text}");
    }
    for (text, expected) in [
        ("yunusobod", "Юнусобод тумани"),
        ("tumani yunus", "Юнусобод тумани"),
        ("Самарқанд", "Samarqand"),
        ("samarkand", "Samarqand"),
        ("tashkent", "Toshkent shahri"),
        ("100%", "100% Chorsu"),
        ("mavjud emas joy", ""),
    ] {
        assert_eq!(first(text).await, expected, "{text}");
    }

    let near = server.get("", "/api/reverse?lon=69.2401&lat=41.31").await.json();
    let names: Vec<_> = near.as_array().unwrap().iter().map(|hit| hit["text"].as_str().unwrap()).collect();
    assert_eq!(names, ["Toshkent shahri", "Юнусобод тумани"]);
    assert_eq!(server.get("", "/api/reverse?lon=60&lat=41").await.json(), json!([]));

    let place = server.get("", "/nominatim/search?q=toshkent&format=jsonv2&limit=1").await.json()[0].clone();
    assert_eq!(place["boundingbox"], json!(["41.2", "41.4", "69.1", "69.4"]));
    let service = "/arcgis/rest/services/Qidiruv/GeocodeServer";
    let key =
        server.get("", &format!("{service}/suggest?text=qoq")).await.json()["suggestions"][0]["magicKey"]
            .clone();
    let uri = format!("{service}/findAddressCandidates?magicKey={}&outSR=102100", key.as_str().unwrap());
    let found = server.get("", &uri).await.json()["candidates"][0]["location"].clone();
    assert!((found["x"].as_f64().unwrap() - 7_897_004.8).abs() < 1.0, "{found}");
    let point = "%7B%22x%22:7897004.8,%22y%22:4943262,%22spatialReference%22:%7B%22wkid%22:102100%7D%7D";
    let address =
        server.get("", &format!("{service}/reverseGeocode?location={point}&distance=2000")).await.json();
    assert_eq!(address["address"]["Address"], "Qo\u{02bb}qon", "{address}");
    let records = r#"{"records":[{"attributes":{"OBJECTID":7,"SingleLine":"Самарканд"}},{"attributes":{"OBJECTID":8,"SingleLine":"zzz"}}]}"#;
    let batch = server.form(&format!("{service}/geocodeAddresses"), &[("addresses", records)]).await;
    assert_eq!(batch["locations"][0]["attributes"]["ResultID"], 7);
    assert_eq!(batch["locations"][1]["score"], 0);

    server.set_visibility(&admin, &layer, "restricted").await;
    assert_eq!(first("samarqand").await, "");
    assert_eq!(
        server.get("", "/nominatim/reverse?lat=41.31&lon=69.24").await.json()["error"],
        "Unable to geocode"
    );
}

#[sqlx::test(migrations = false)]
async fn republished_layers_keep_their_name(pool: PgPool) {
    let server = Server::start(pool).await;
    let admin = server.admin().await;
    let data = json!({ "type": "FeatureCollection", "features": [point(69.24, 41.31, json!({ "NAME_LANG1": "Ташкент" }))] });
    let layer =
        server.post(&admin, "/api/layers/import?title=%C5%9Eapefile%20'1'", data).await.json()[0].clone();
    assert_eq!(layer["name"], "shapefile_1");
    server.call(&admin, Method::DELETE, &format!("/api/layers/{}", layer["id"]), None).await;
    let table = server.get(&admin, "/api/tables").await.json()[0].clone();
    assert_eq!(table["title"], "Şapefile '1'");
    let body = json!({ "source": "table", "title": table["title"], "parent_id": null, "schema": table["schema"],
        "table": table["table"], "geom_column": table["geom_column"] });
    let again = server.post(&admin, "/api/layers", body).await.json();
    assert_eq!((&again["title"], &again["can_edit"]), (&json!("Şapefile '1'"), &json!(true)), "{again}");
    assert_eq!(server.get(&admin, "/api/search?q=toshkent").await.json()[0]["text"], "Ташкент");
}
