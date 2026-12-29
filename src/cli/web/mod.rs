//! Loopback-only, read-only review. No scripts or external assets.
mod page;
use anyhow::{Context, Result, ensure};
use axum::{
    Router,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use flash::{project::Project, workspace::digest};
use serde::Deserialize;
use std::{
    fs::File,
    io::{Read, Write},
    sync::Arc,
};

#[derive(Clone)]
struct Site {
    project: Arc<Project>,
    authority: String,
}

#[derive(Default, Deserialize)]
struct Selection {
    id: Option<String>,
    at: Option<usize>,
    from: Option<usize>,
    tab: Option<String>,
    patch: Option<bool>,
}

async fn serve(
    State(site): State<Site>,
    headers: HeaderMap,
    Query(query): Query<Selection>,
) -> Response {
    if headers.get("host").and_then(|h| h.to_str().ok()) != Some(site.authority.as_str()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let result = tokio::task::spawn_blocking(move || render(&site.project, query)).await;
    let response = match result {
        Ok(Ok(body)) => body,
        _ => (
            StatusCode::BAD_REQUEST,
            "Unable to open this revision. Run flash show for details.",
        )
            .into_response(),
    };
    ([
        ("cache-control","no-store"),
        ("content-security-policy","default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"),
        ("referrer-policy","no-referrer"),
        ("x-content-type-options","nosniff"),
        ("cross-origin-resource-policy","same-origin"),
    ],response).into_response()
}

fn render(project: &Project, query: Selection) -> Result<Response> {
    let ids = project.ids()?;
    let project_name = project
        .root
        .file_name()
        .context("invalid project")?
        .to_string_lossy();
    if ids.is_empty() {
        return Ok(Html(page::empty(&project_name).into_string()).into_response());
    }
    let id = query.id.as_deref().unwrap_or(&ids[0]);
    let review = project.compare(id, query.from, query.at)?;
    if query.patch == Some(true) {
        ensure!(!review.files.is_empty(), "no changes");
        let patch = review
            .files
            .into_iter()
            .map(|f| f.patch)
            .collect::<String>();
        let range = query
            .from
            .map(|n| format!("-{n}-{}", review.run.seq))
            .unwrap_or_default();
        return Ok((
            [(
                "content-disposition",
                format!("attachment; filename=flash-{id}{range}.patch"),
            )],
            patch,
        )
            .into_response());
    }
    let latest = if query.at.is_some() {
        Some(project.review(id, None)?)
    } else {
        None
    };
    let summaries = ids
        .iter()
        .take(60)
        .filter_map(|id| project.summary(id).ok())
        .collect::<Vec<_>>();
    Ok(Html(
        page::view(
            &project_name,
            &review,
            latest.as_ref(),
            &summaries,
            query.tab.as_deref(),
            query.from,
        )
        .into_string(),
    )
    .into_response())
}

pub async fn start(project: Project, port: u16, json: bool) -> Result<()> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    let authority = listener.local_addr()?.to_string();
    let mut nonce = [0u8; 32];
    File::open("/dev/urandom")?.read_exact(&mut nonce)?;
    let path = format!("/{}/", &digest(&nonce)[..32]);
    let url = format!("http://{authority}{path}");
    let app = Router::new().route(&path, get(serve)).with_state(Site {
        project: Arc::new(project),
        authority,
    });
    if json {
        super::print_json(&serde_json::json!({"url":url}))?;
    } else {
        println!("Flash  ·  Local review\n{url}\n\nKeep this URL private. Press Ctrl-C to stop.");
    }
    std::io::stdout().flush()?;
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
