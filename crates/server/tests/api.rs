//! Haqiqiy PostGIS bilan ishlaydigan testlar. `DATABASE_URL` superuser'ni ko'rsatishi kerak:
//! har bir test o'zining vaqtinchalik bazasida ishlaydi.
#![allow(clippy::unwrap_used)]

use axum::{
    Router,
    body::Body,
    http::{Method, Request, StatusCode, header},
};
use clap::Parser;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use yergis_server::{AppState, config::Config, db, router};

const ADMIN_PASSWORD: &str = "admin-parol-123";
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
        let config = Arguments::parse_from(["test", "--database-url", "unused"]).config;
        Self { router: router(AppState::new(pool.clone(), config)), pool }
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
        let response = self.router.clone().oneshot(request.body(body).unwrap()).await.unwrap();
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
        reply.json()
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
    ];
    for token in ["", &viewer] {
        assert_eq!(server.get(token, "/api/layers").await.json(), json!([]));
        for path in &paths {
            assert_eq!(server.get(token, path).await.status, StatusCode::NOT_FOUND, "{path}");
        }
        let esri =
            server.get(token, &format!("/arcgis/rest/services/{name}/FeatureServer/0/query?where=1=1")).await;
        assert_eq!(esri.json()["error"]["code"], 404);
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
    let reply = server.call(&admin, Method::PATCH, &uri, Some(outer)).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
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
}
