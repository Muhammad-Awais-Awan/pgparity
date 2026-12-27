use anyhow::Result;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use clap::Parser;
use pgparity_core::report::{to_html, to_junit};
use pgparity_core::types::RunReport;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tower_http::cors::{Any, CorsLayer};
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

#[derive(Parser, Debug)]
#[command(name = "pgparity-server", about = "pgparity Team Server")]
struct Args {
    #[arg(long, default_value = "127.0.0.1:8787")]
    bind: String,
    #[arg(long, default_value = "pgparity-server.db")]
    db: PathBuf,
    #[arg(long, env = "PGPARITY_API_TOKEN", default_value = "pgparity-dev-token")]
    token: String,
    #[arg(long, default_value = "web/dist")]
    web_dir: PathBuf,
    #[arg(long, default_value = "crates/pgparity-server/seed/demo-run.json")]
    seed: PathBuf,
}

#[derive(Clone)]
struct AppState {
    db: Arc<Mutex<Connection>>,
    token_hash: String,
    web_dir: PathBuf,
    index_html: String,
}

#[derive(Debug, Deserialize)]
struct RunFilter {
    environment: Option<String>,
    flavour: Option<String>,
    project: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DecisionBody {
    reviewer: String,
    notes: Option<String>,
}

#[derive(Debug, Serialize)]
struct RunListItem {
    id: String,
    project: String,
    environment: String,
    flavour: String,
    created_at: String,
    total: i64,
    passed: i64,
    failed: i64,
    unsafe_blocked: i64,
    approval_status: String,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    let args = Args::parse();
    let conn = Connection::open(&args.db)?;
    init_db(&conn)?;
    seed_if_empty(&conn, &args.seed)?;
    let index_html = std::fs::read_to_string(args.web_dir.join("index.html")).unwrap_or_default();
    let state = AppState {
        db: Arc::new(Mutex::new(conn)),
        token_hash: hash_token(&args.token),
        web_dir: args.web_dir.clone(),
        index_html,
    };

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    let app = Router::new()
        .route("/api/health", get(health))
        .route("/api/runs", get(list_runs).post(upload_run))
        .route("/api/runs/{id}", get(get_run))
        .route("/api/runs/{id}/approve", post(approve_run))
        .route("/api/runs/{id}/reject", post(reject_run))
        .route("/api/runs/{id}/evidence", get(evidence_pack))
        .route("/api/trends", get(trends))
        .route("/api/projects", get(projects))
        .fallback(spa_fallback)
        .with_state(state)
        .layer(cors);

    let addr: SocketAddr = args.bind.parse()?;
    tracing::info!("pgparity-server listening on http://{addr}");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

async fn spa_fallback(State(state): State<AppState>, uri: Uri) -> Response {
    let rel = uri.path().trim_start_matches('/');
    if !rel.is_empty() && !rel.contains("..") {
        let file = state.web_dir.join(rel);
        if file.is_file() {
            if let Ok(bytes) = std::fs::read(&file) {
                return ([(header::CONTENT_TYPE, content_type(&file))], bytes).into_response();
            }
        }
    }
    let index =
        std::fs::read_to_string(state.web_dir.join("index.html")).unwrap_or(state.index_html);
    if index.is_empty() {
        StatusCode::NOT_FOUND.into_response()
    } else {
        Html(index).into_response()
    }
}

fn content_type(path: &std::path::Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("js") => "text/javascript",
        Some("css") => "text/css",
        Some("svg") => "image/svg+xml",
        Some("json") => "application/json",
        Some("html") => "text/html; charset=utf-8",
        Some("ico") => "image/x-icon",
        _ => "application/octet-stream",
    }
}

fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn init_db(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS runs (
            id TEXT PRIMARY KEY,
            project TEXT NOT NULL,
            environment TEXT NOT NULL,
            flavour TEXT NOT NULL,
            created_at TEXT NOT NULL,
            total INTEGER NOT NULL,
            passed INTEGER NOT NULL,
            failed INTEGER NOT NULL,
            unsafe_blocked INTEGER NOT NULL,
            errors INTEGER NOT NULL,
            approval_status TEXT NOT NULL DEFAULT 'pending',
            reviewer TEXT,
            review_notes TEXT,
            reviewed_at TEXT,
            report_json TEXT NOT NULL
        );
        "#,
    )
}

fn seed_if_empty(conn: &Connection, seed: &PathBuf) -> Result<()> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM runs", [], |r| r.get(0))?;
    if count > 0 || !seed.exists() {
        return Ok(());
    }
    let text = std::fs::read_to_string(seed)?;
    let report: RunReport = serde_json::from_str(&text)?;
    insert_report(conn, &report, "pending")?;
    Ok(())
}

fn insert_report(conn: &Connection, report: &RunReport, status: &str) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO runs
         (id, project, environment, flavour, created_at, total, passed, failed, unsafe_blocked, errors, approval_status, report_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            report.run_id,
            report.project,
            report.environment,
            report.governance.postgres_flavour,
            report.governance.generated_at,
            report.summary.total as i64,
            report.summary.passed as i64,
            report.summary.failed as i64,
            report.summary.unsafe_blocked as i64,
            report.summary.errors as i64,
            status,
            serde_json::to_string(report)?,
        ],
    )?;
    Ok(())
}

fn authorize(headers: &HeaderMap, state: &AppState) -> Result<(), StatusCode> {
    let Some(value) = headers.get(header::AUTHORIZATION) else {
        return Err(StatusCode::UNAUTHORIZED);
    };
    let Ok(raw) = value.to_str() else {
        return Err(StatusCode::UNAUTHORIZED);
    };
    let token = raw.strip_prefix("Bearer ").unwrap_or(raw);
    if hash_token(token) == state.token_hash {
        Ok(())
    } else {
        Err(StatusCode::UNAUTHORIZED)
    }
}

async fn health() -> Json<Value> {
    Json(json!({"ok": true, "service": "pgparity-server"}))
}

async fn list_runs(
    State(state): State<AppState>,
    Query(filter): Query<RunFilter>,
) -> Result<Json<Vec<RunListItem>>, StatusCode> {
    let db = state
        .db
        .lock()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut stmt = db
        .prepare(
            "SELECT id, project, environment, flavour, created_at, total, passed, failed, unsafe_blocked, approval_status
             FROM runs ORDER BY created_at DESC",
        )
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let rows = stmt
        .query_map([], |r| {
            Ok(RunListItem {
                id: r.get(0)?,
                project: r.get(1)?,
                environment: r.get(2)?,
                flavour: r.get(3)?,
                created_at: r.get(4)?,
                total: r.get(5)?,
                passed: r.get(6)?,
                failed: r.get(7)?,
                unsafe_blocked: r.get(8)?,
                approval_status: r.get(9)?,
            })
        })
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut out = Vec::new();
    for row in rows {
        let item = row.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        if filter
            .environment
            .as_ref()
            .map(|e| e != &item.environment)
            .unwrap_or(false)
        {
            continue;
        }
        if filter
            .flavour
            .as_ref()
            .map(|e| e != &item.flavour)
            .unwrap_or(false)
        {
            continue;
        }
        if filter
            .project
            .as_ref()
            .map(|e| e != &item.project)
            .unwrap_or(false)
        {
            continue;
        }
        out.push(item);
    }
    Ok(Json(out))
}

async fn get_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, StatusCode> {
    let db = state
        .db
        .lock()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let row = db.query_row(
        "SELECT report_json, approval_status, reviewer, review_notes, reviewed_at FROM runs WHERE id = ?1",
        params![id],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        },
    );
    match row {
        Ok((report, status, reviewer, notes, reviewed_at)) => {
            let mut v: Value = serde_json::from_str(&report).unwrap_or(json!({}));
            v["approval"] = json!({
                "status": status,
                "reviewer": reviewer,
                "notes": notes,
                "reviewed_at": reviewed_at
            });
            Ok(Json(v))
        }
        Err(_) => Err(StatusCode::NOT_FOUND),
    }
}

async fn upload_run(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(report): Json<RunReport>,
) -> Result<Json<Value>, StatusCode> {
    authorize(&headers, &state)?;
    let db = state
        .db
        .lock()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    insert_report(&db, &report, "pending").map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(json!({"ok": true, "id": report.run_id})))
}

async fn approve_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<DecisionBody>,
) -> Result<Json<Value>, StatusCode> {
    decide(&state, &id, "approved", body)
}

async fn reject_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<DecisionBody>,
) -> Result<Json<Value>, StatusCode> {
    decide(&state, &id, "rejected", body)
}

fn decide(
    state: &AppState,
    id: &str,
    status: &str,
    body: DecisionBody,
) -> Result<Json<Value>, StatusCode> {
    let db = state
        .db
        .lock()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let now = Utc::now().to_rfc3339();
    let n = db
        .execute(
            "UPDATE runs SET approval_status = ?1, reviewer = ?2, review_notes = ?3, reviewed_at = ?4 WHERE id = ?5",
            params![status, body.reviewer, body.notes, now, id],
        )
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if n == 0 {
        return Err(StatusCode::NOT_FOUND);
    }
    Ok(Json(
        json!({"ok": true, "status": status, "reviewed_at": now}),
    ))
}

async fn trends(State(state): State<AppState>) -> Result<Json<Value>, StatusCode> {
    let db = state
        .db
        .lock()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut stmt = db
        .prepare("SELECT created_at, passed, failed, total FROM runs ORDER BY created_at ASC")
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let rows = stmt
        .query_map([], |r| {
            Ok(json!({
                "created_at": r.get::<_, String>(0)?,
                "passed": r.get::<_, i64>(1)?,
                "failed": r.get::<_, i64>(2)?,
                "total": r.get::<_, i64>(3)?,
            }))
        })
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut points = Vec::new();
    for row in rows {
        points.push(row.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?);
    }
    Ok(Json(json!({ "points": points })))
}

async fn projects(State(state): State<AppState>) -> Result<Json<Value>, StatusCode> {
    let db = state
        .db
        .lock()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut stmt = db
        .prepare("SELECT DISTINCT project, environment, flavour FROM runs")
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let rows = stmt
        .query_map([], |r| {
            Ok(json!({
                "project": r.get::<_, String>(0)?,
                "environment": r.get::<_, String>(1)?,
                "flavour": r.get::<_, String>(2)?,
            }))
        })
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut items = Vec::new();
    for row in rows {
        items.push(row.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?);
    }
    Ok(Json(json!({ "projects": items })))
}

async fn evidence_pack(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, StatusCode> {
    let db = state
        .db
        .lock()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let (report_json, status, reviewer, notes, reviewed_at): (
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
    ) = db
        .query_row(
            "SELECT report_json, approval_status, reviewer, review_notes, reviewed_at FROM runs WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .map_err(|_| StatusCode::NOT_FOUND)?;
    let report: RunReport =
        serde_json::from_str(&report_json).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default();
        zip.start_file("run.json", opts)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        zip.write_all(report_json.as_bytes())
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        zip.start_file("junit.xml", opts)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        zip.write_all(to_junit(&report).as_bytes())
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        zip.start_file("report.html", opts)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        zip.write_all(to_html(&report).as_bytes())
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let evidence = json!({
            "run_id": report.run_id,
            "approval_status": status,
            "reviewer": reviewer,
            "notes": notes,
            "reviewed_at": reviewed_at,
            "exported_at": Utc::now().to_rfc3339(),
            "export_id": Uuid::new_v4().to_string(),
        });
        zip.start_file("governance.json", opts)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        zip.write_all(evidence.to_string().as_bytes())
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        zip.finish()
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }
    let bytes = buf.into_inner();
    Ok((
        [
            (header::CONTENT_TYPE, "application/zip"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"pgparity-evidence.zip\"",
            ),
        ],
        bytes,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    fn test_state() -> AppState {
        let conn = Connection::open_in_memory().unwrap();
        init_db(&conn).unwrap();
        let seed = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("seed/demo-run.json");
        seed_if_empty(&conn, &seed).unwrap();
        AppState {
            db: Arc::new(Mutex::new(conn)),
            token_hash: hash_token("pgparity-dev-token"),
            web_dir: PathBuf::from("web/dist"),
            index_html: String::new(),
        }
    }

    fn app(state: AppState) -> Router {
        Router::new()
            .route("/api/health", get(health))
            .route("/api/runs", get(list_runs).post(upload_run))
            .route("/api/runs/{id}", get(get_run))
            .route("/api/runs/{id}/approve", post(approve_run))
            .route("/api/runs/{id}/reject", post(reject_run))
            .route("/api/trends", get(trends))
            .with_state(state)
    }

    #[tokio::test]
    async fn lists_seeded_runs_and_approves() {
        let state = test_state();
        let app = app(state);
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/runs")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let seed = std::fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("seed/demo-run.json"),
        )
        .unwrap();
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/runs")
                    .header("content-type", "application/json")
                    .body(Body::from(seed))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }
}
