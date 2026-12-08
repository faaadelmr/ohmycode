use std::convert::Infallible;
use std::path::Path;
use std::time::Duration;

use axum::extract::Query;
use axum::http::StatusCode;
use axum::response::sse::{Event, Sse};
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use notify::{Event as NotifyEvent, RecursiveMode, Watcher};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

#[derive(Debug, Deserialize)]
pub struct WatchQuery {
    pub path: Option<String>,
}

fn should_ignore_path(path_str: &str) -> bool {
    let normalized = path_str.replace('\\', "/");
    if normalized.contains(".svelte-kit")
        || normalized.contains("node_modules")
        || normalized.contains(".ohmycode")
    {
        return true;
    }
    if normalized.contains("/.git/") || normalized.ends_with("/.git") {
        let is_index = normalized.ends_with("/.git/index");
        let is_head = normalized.ends_with("/.git/HEAD");
        return !is_index && !is_head;
    }
    false
}

pub async fn get_watch_sse(Query(query): Query<WatchQuery>) -> Response {
    let Some(project_path) = query.path.filter(|p| !p.is_empty() && Path::new(p).exists()) else {
        return (StatusCode::BAD_REQUEST, "Path required").into_response();
    };

    let (sse_tx, sse_rx) = mpsc::channel::<Result<Event, Infallible>>(32);
    let (fs_tx, mut fs_rx) = mpsc::unbounded_channel::<(String, String)>();

    tokio::spawn(async move {
        if sse_tx
            .send(Ok(Event::default().event("retry").data("1000")))
            .await
            .is_err()
        {
            return;
        }

        let watch_root = project_path.clone();
        let watcher_result = notify::recommended_watcher(move |res: notify::Result<NotifyEvent>| {
            if let Ok(event) = res {
                let kind = format!("{:?}", event.kind);
                for path in event.paths {
                    let path_str = path.to_string_lossy().into_owned();
                    if !should_ignore_path(&path_str) {
                        let rel = path
                            .strip_prefix(&watch_root)
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or(path_str);
                        let _ = fs_tx.send((kind.clone(), rel));
                    }
                }
            }
        });

        let mut watcher = match watcher_result {
            Ok(w) => w,
            Err(err) => {
                let _ = sse_tx
                    .send(Ok(Event::default().event("error").data(err.to_string())))
                    .await;
                return;
            }
        };

        if let Err(err) = watcher.watch(Path::new(&project_path), RecursiveMode::Recursive) {
            let _ = sse_tx
                .send(Ok(Event::default().event("error").data(err.to_string())))
                .await;
            return;
        }

        let mut ping_interval = tokio::time::interval(Duration::from_secs(15));
        ping_interval.tick().await; // consume immediate first tick

        let mut pending: Option<(String, String)> = None;
        let debounce = tokio::time::sleep(Duration::from_secs(86400));
        tokio::pin!(debounce);
        let mut debounce_active = false;

        loop {
            tokio::select! {
                maybe_ev = fs_rx.recv() => {
                    match maybe_ev {
                        Some(ev) => {
                            pending = Some(ev);
                            debounce.as_mut().reset(tokio::time::Instant::now() + Duration::from_millis(300));
                            debounce_active = true;
                        }
                        None => break,
                    }
                }
                _ = &mut debounce, if debounce_active => {
                    debounce_active = false;
                    if let Some((ev_kind, filename)) = pending.take() {
                        let payload = json!({
                            "event": ev_kind,
                            "filename": filename,
                            "time": Utc::now().timestamp_millis()
                        })
                        .to_string();
                        if sse_tx.send(Ok(Event::default().event("change").data(payload))).await.is_err() {
                            break;
                        }
                    }
                }
                _ = ping_interval.tick() => {
                    if sse_tx.send(Ok(Event::default().event("ping").data("keep-alive"))).await.is_err() {
                        break;
                    }
                }
            }
        }
        drop(watcher);
    });

    Sse::new(ReceiverStream::new(sse_rx)).into_response()
}
