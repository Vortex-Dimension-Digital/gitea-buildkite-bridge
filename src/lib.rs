//! Runs Buildkite builds for Gitea and Forgejo repositories, and reports their status back as
//! commit statuses. See the README for what it builds and how to set it up.

mod buildkite;
mod config;
mod gitea;
mod repository;
mod signature;

use std::{
    io::IsTerminal,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json, Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use futures_util::future::join_all;
use reqwest::redirect::Policy;
use serde::Deserialize;
use serde_json::{Value, json};

pub use crate::config::Config;
use crate::{
    buildkite::{Build, Buildkite, Pipeline, commit_state_of},
    gitea::{CommitStatus, Gitea, Trigger, trigger_for},
    repository::{repository_full_name, repository_key},
    signature::{header, verify_buildkite, verify_gitea},
};

struct Bridge {
    config: Config,
    gitea: Gitea,
    buildkite: Buildkite,
}

/// The bridge's HTTP routes. Every answer says what the bridge did, so Gitea's and Buildkite's
/// delivery logs show it; a failure of either API answers 502, which both list as a failed
/// delivery.
pub fn router(config: Config) -> Router {
    let http = http_client();
    let bridge = Bridge {
        gitea: Gitea::new(http.clone(), &config.gitea_url, &config.gitea_token),
        buildkite: Buildkite::new(
            http,
            config.buildkite_api_url.clone(),
            &config.buildkite_organization,
            &config.buildkite_api_token,
        ),
        config,
    };
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/gitea", post(on_gitea_event))
        .route("/buildkite", post(on_buildkite_event))
        .with_state(Arc::new(bridge))
}

/// Logs to standard output, with colours on a terminal only. `RUST_LOG` filters; `info` by
/// default.
pub fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(std::io::stdout().is_terminal())
        .init();
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(concat!(
            "gitea-buildkite-bridge (",
            env!("CARGO_PKG_REPOSITORY"),
            ")"
        ))
        .timeout(Duration::from_secs(10))
        // Following one turns a POST into a GET, which succeeds without doing anything.
        .redirect(Policy::none())
        .build()
        .expect("the HTTP client's settings are valid")
}

/// A push or pull request in Gitea: a build in every pipeline that builds the repository.
async fn on_gitea_event(
    State(bridge): State<Arc<Bridge>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Failure> {
    if !verify_gitea(&headers, &body, &bridge.config.gitea_webhook_secret) {
        return Ok(refuse("invalid signature"));
    }
    let event = header(&headers, "x-gitea-event").unwrap_or_default();
    let (repository, build) = match trigger_for(event, &body) {
        Ok(Trigger::Build { repository, build }) => (repository, build),
        Ok(Trigger::Ignored(reason)) => {
            return Ok(answer(StatusCode::OK, json!({ "ignored": reason })));
        }
        Err(error) => {
            let error = format!("unreadable {event} payload: {error}");
            return Ok(answer(StatusCode::BAD_REQUEST, json!({ "error": error })));
        }
    };

    let remotes: Vec<String> = [&repository.clone_url, &repository.ssh_url]
        .into_iter()
        .filter_map(|url| repository_key(url))
        .collect();
    let pipelines: Vec<Pipeline> = bridge
        .buildkite
        .pipelines(&repository.full_name)
        .await?
        .into_iter()
        .filter(|pipeline| {
            repository_key(&pipeline.repository).is_some_and(|key| remotes.contains(&key))
        })
        .collect();
    if pipelines.is_empty() {
        let reason = format!("no Buildkite pipeline builds {}", repository.full_name);
        return Ok(answer(StatusCode::OK, json!({ "ignored": reason })));
    }

    // All at once: Gitea waits five seconds for the answer, however many pipelines there are.
    let outcomes = join_all(
        pipelines
            .iter()
            .map(|pipeline| bridge.buildkite.create_build(&pipeline.slug, &build)),
    )
    .await;
    let failed = outcomes.iter().any(Result::is_err);
    let builds: Vec<Value> = pipelines
        .iter()
        .zip(outcomes)
        .map(|(pipeline, outcome)| match outcome {
            Ok(outcome) => json!(outcome),
            Err(error) => json!({ "pipeline": pipeline.slug, "error": format!("{error:#}") }),
        })
        .collect();
    let status = if failed {
        StatusCode::BAD_GATEWAY
    } else {
        StatusCode::OK
    };
    Ok(answer(
        status,
        json!({
            "event": event,
            "repository": repository.full_name,
            "commit": build.commit,
            "builds": builds,
        }),
    ))
}

#[derive(Deserialize)]
struct BuildEvent {
    build: Build,
    pipeline: Pipeline,
}

/// A build changed state in Buildkite: a commit status on the Gitea repository it built.
async fn on_buildkite_event(
    State(bridge): State<Arc<Bridge>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Failure> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    if !verify_buildkite(&headers, &body, &bridge.config.buildkite_webhook_token, now) {
        return Ok(refuse(
            "invalid signature: the webhook has to send its token as an HMAC signature",
        ));
    }
    let event = header(&headers, "x-buildkite-event").unwrap_or_default();
    if !event.starts_with("build.") {
        return Ok(answer(
            StatusCode::OK,
            json!({ "ignored": format!("{event} events") }),
        ));
    }
    let BuildEvent { build, pipeline } = match serde_json::from_slice(&body) {
        Ok(event) => event,
        Err(error) => {
            let error = format!("unreadable {event} payload: {error}");
            return Ok(answer(StatusCode::BAD_REQUEST, json!({ "error": error })));
        }
    };
    // A build started from Buildkite on HEAD names its commit only once an agent checked it out.
    if !is_commit_sha(&build.commit) {
        let reason = format!("commit {} is not resolved yet", build.commit);
        return Ok(answer(StatusCode::OK, json!({ "ignored": reason })));
    }

    let remote = repository_key(&pipeline.repository);
    let repository = match repository_full_name(&pipeline.repository) {
        Some(full_name) => bridge.gitea.repository(&full_name).await?,
        None => None,
    };
    let Some(repository) = repository.filter(|repository| {
        [&repository.clone_url, &repository.ssh_url]
            .into_iter()
            .any(|url| remote.is_some() && repository_key(url) == remote)
    }) else {
        let reason = format!("{} is not a repository of this Gitea", pipeline.repository);
        return Ok(answer(StatusCode::OK, json!({ "ignored": reason })));
    };

    let (state, description) = commit_state_of(&build);
    let status = CommitStatus {
        state,
        description,
        context: format!("buildkite/{}", pipeline.slug),
        target_url: build.web_url,
    };
    bridge
        .gitea
        .set_commit_status(&repository.full_name, &build.commit, &status)
        .await?;
    let mut done = json!(status);
    done["repository"] = json!(repository.full_name);
    done["commit"] = json!(build.commit);
    Ok(answer(StatusCode::OK, done))
}

/// A full SHA-1 or SHA-256 commit id, lowercase as Buildkite and Gitea write it.
fn is_commit_sha(commit: &str) -> bool {
    matches!(commit.len(), 40 | 64)
        && commit
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn answer(status: StatusCode, body: Value) -> Response {
    if status.is_server_error() {
        tracing::error!(status = status.as_u16(), answer = %body);
    } else {
        tracing::info!(status = status.as_u16(), answer = %body);
    }
    (status, Json(body)).into_response()
}

fn refuse(reason: &str) -> Response {
    tracing::warn!(reason, "refused a delivery");
    (StatusCode::UNAUTHORIZED, Json(json!({ "error": reason }))).into_response()
}

/// Buildkite or Gitea failed: 502, with the error, so the sender lists a failed delivery.
struct Failure(anyhow::Error);

impl From<anyhow::Error> for Failure {
    fn from(error: anyhow::Error) -> Self {
        Self(error)
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        answer(
            StatusCode::BAD_GATEWAY,
            json!({ "error": format!("{:#}", self.0) }),
        )
    }
}
