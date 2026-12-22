//! The bridge against fake Buildkite and Gitea APIs that record what they're asked.

use std::{
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, State},
    http::{
        HeaderMap, Method, StatusCode, Uri,
        header::{LINK, LOCATION},
    },
    response::{IntoResponse, Response},
    routing::{get, post},
};
use gitea_buildkite_bridge::{Config, router};
use hmac::{Hmac, KeyInit, Mac};
use reqwest::Url;
use serde_json::{Value, json};
use sha2::Sha256;
use tokio::net::TcpListener;

const SHA: &str = "1111111111111111111111111111111111111111";

#[derive(Debug, PartialEq)]
struct Recorded {
    method: Method,
    path: String,
    authorization: Option<String>,
    body: Value,
}

type Log = Arc<Mutex<Vec<Recorded>>>;

fn record(log: &Log, method: Method, uri: &Uri, headers: &HeaderMap, body: &Bytes) {
    log.lock().unwrap().push(Recorded {
        method,
        path: uri.path().to_owned(),
        authorization: headers
            .get("authorization")
            .map(|value| value.to_str().unwrap().to_owned()),
        body: serde_json::from_slice(body).unwrap_or(Value::Null),
    });
}

fn repository() -> Value {
    json!({
        "full_name": "acme/app",
        "clone_url": "https://gitea.example.com/acme/app.git",
        "ssh_url": "git@gitea.example.com:acme/app.git",
    })
}

async fn list_pipelines(uri: Uri, headers: HeaderMap) -> Response {
    let asked = |pair: &str| {
        uri.query()
            .unwrap_or_default()
            .split('&')
            .any(|sent| sent == pair)
    };
    if asked("repository=acme%2Fbroken") {
        return (StatusCode::INTERNAL_SERVER_ERROR, "boom").into_response();
    }
    // Buildkite matches part of the URL: the second page holds a pipeline of another repository.
    if asked("page=2") {
        return Json(json!([
            { "slug": "app-docs", "repository": "https://gitea.example.com/acme/app-docs.git" },
        ]))
        .into_response();
    }
    let host = headers.get("host").unwrap().to_str().unwrap();
    let next = format!(
        "<http://{host}/v2/organizations/acme/pipelines?repository=acme%2Fapp&page=2>; rel=\"next\""
    );
    (
        [(LINK, next)],
        Json(json!([
            { "slug": "app", "repository": "git@gitea.example.com:acme/app.git" },
            { "slug": "app-release", "repository": "https://gitea.example.com/acme/app" },
        ])),
    )
        .into_response()
}

async fn create_build(
    State(log): State<Log>,
    Path(slug): Path<String>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    record(&log, method, &uri, &headers, &body);
    if slug == "app-release" {
        let refusal = json!({ "message": "Branches have been disabled for this pipeline", "code": "branch_mismatch" });
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(refusal)).into_response();
    }
    let created =
        json!({ "number": 7, "web_url": format!("https://buildkite.com/acme/{slug}/builds/7") });
    (StatusCode::CREATED, Json(created)).into_response()
}

async fn gitea_repository(Path((owner, name)): Path<(String, String)>) -> Response {
    if (owner.as_str(), name.as_str()) == ("acme", "app") {
        Json(repository()).into_response()
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "message": "not found" })),
        )
            .into_response()
    }
}

async fn set_status(
    State(log): State<Log>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> StatusCode {
    record(&log, method, &uri, &headers, &body);
    StatusCode::CREATED
}

async fn serve(router: Router) -> Url {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    Url::parse(&format!("http://{address}/")).unwrap()
}

struct Harness {
    bridge: Url,
    log: Log,
    http: reqwest::Client,
}

async fn start() -> Harness {
    let log = Log::default();
    let gitea = Router::new()
        .route("/api/v1/repos/{owner}/{name}", get(gitea_repository))
        .route(
            "/api/v1/repos/{owner}/{name}/statuses/{sha}",
            post(set_status),
        )
        .with_state(log.clone());
    start_with(serve(gitea).await, log).await
}

async fn start_with(gitea: Url, log: Log) -> Harness {
    let buildkite = serve(
        Router::new()
            .route("/v2/organizations/acme/pipelines", get(list_pipelines))
            .route(
                "/v2/organizations/acme/pipelines/{slug}/builds",
                post(create_build),
            )
            .with_state(log.clone()),
    )
    .await;
    let bridge = serve(router(Config {
        port: 0,
        gitea_url: gitea,
        gitea_token: "gitea-token".into(),
        gitea_webhook_secret: "gitea-secret".into(),
        buildkite_organization: "acme".into(),
        buildkite_api_token: "buildkite-token".into(),
        buildkite_webhook_token: "buildkite-webhook-token".into(),
        buildkite_api_url: buildkite,
    }))
    .await;
    Harness {
        bridge,
        log,
        http: reqwest::Client::new(),
    }
}

fn sign(key: &str, message: &str) -> String {
    let mut mac: Hmac<Sha256> = Hmac::new_from_slice(key.as_bytes()).unwrap();
    mac.update(message.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

impl Harness {
    fn recorded(&self) -> Vec<Recorded> {
        std::mem::take(&mut *self.log.lock().unwrap())
    }

    async fn gitea_sends(&self, event: &str, payload: &Value, secret: &str) -> (StatusCode, Value) {
        let body = payload.to_string();
        let response = self
            .http
            .post(self.bridge.join("gitea").unwrap())
            .header("x-gitea-event", event)
            .header("x-gitea-signature", sign(secret, &body))
            .body(body)
            .send()
            .await
            .unwrap();
        (response.status(), response.json().await.unwrap())
    }

    async fn buildkite_sends(
        &self,
        event: &str,
        payload: &Value,
        token: &str,
    ) -> (StatusCode, Value) {
        let body = payload.to_string();
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let signature = sign(token, &format!("{timestamp}.{body}"));
        let response = self
            .http
            .post(self.bridge.join("buildkite").unwrap())
            .header("x-buildkite-event", event)
            .header(
                "x-buildkite-signature",
                format!("timestamp={timestamp},signature={signature}"),
            )
            .body(body)
            .send()
            .await
            .unwrap();
        (response.status(), response.json().await.unwrap())
    }
}

fn push() -> Value {
    json!({
        "ref": "refs/heads/main",
        "after": SHA,
        "head_commit": {
            "id": SHA,
            "message": "fix: the thing",
            "author": { "name": "Ada", "email": "ada@example.com" },
        },
        "repository": repository(),
    })
}

#[tokio::test]
async fn a_push_is_built_in_every_pipeline_of_the_repository() {
    let harness = start().await;

    let (status, answer) = harness.gitea_sends("push", &push(), "gitea-secret").await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        answer,
        json!({
            "event": "push",
            "repository": "acme/app",
            "commit": SHA,
            "builds": [
                { "pipeline": "app", "number": 7, "url": "https://buildkite.com/acme/app/builds/7" },
                {
                    "pipeline": "app-release",
                    "skipped": "branch_mismatch",
                    "message": "Branches have been disabled for this pipeline",
                },
            ],
        })
    );
    let build = json!({
        "commit": SHA,
        "branch": "main",
        "message": "fix: the thing",
        "author": { "name": "Ada", "email": "ada@example.com" },
    });
    // They're created at the same time, so either may arrive first.
    let mut recorded = harness.recorded();
    recorded.sort_by(|a, b| a.path.cmp(&b.path));
    assert_eq!(
        recorded,
        ["app-release", "app"].map(|slug| Recorded {
            method: Method::POST,
            path: format!("/v2/organizations/acme/pipelines/{slug}/builds"),
            authorization: Some("Bearer buildkite-token".into()),
            body: build.clone(),
        })
    );
}

#[tokio::test]
async fn a_gitea_delivery_signed_with_another_secret_is_refused() {
    let harness = start().await;

    let (status, _) = harness.gitea_sends("push", &push(), "another-secret").await;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(harness.recorded(), []);
}

#[tokio::test]
async fn the_answer_says_what_was_ignored() {
    let harness = start().await;

    let (status, answer) = harness
        .gitea_sends("issues", &json!({}), "gitea-secret")
        .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        answer,
        json!({ "ignored": "issues events don't start builds" })
    );
}

#[tokio::test]
async fn the_answer_says_when_no_pipeline_builds_the_repository() {
    let harness = start().await;
    let mut push = push();
    push["repository"] = json!({
        "full_name": "acme/other",
        "clone_url": "https://gitea.example.com/acme/other.git",
        "ssh_url": "git@gitea.example.com:acme/other.git",
    });

    let (_, answer) = harness.gitea_sends("push", &push, "gitea-secret").await;

    assert_eq!(
        answer,
        json!({ "ignored": "no Buildkite pipeline builds acme/other" })
    );
}

#[tokio::test]
async fn a_buildkite_failure_answers_502_so_gitea_lists_a_failed_delivery() {
    let harness = start().await;
    let mut push = push();
    push["repository"]["full_name"] = json!("acme/broken");

    let (status, answer) = harness.gitea_sends("push", &push, "gitea-secret").await;

    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(
        answer,
        json!({ "error": "Buildkite answered 500 Internal Server Error listing pipelines: boom" })
    );
}

fn finished(repository: &str) -> Value {
    json!({
        "event": "build.finished",
        "build": {
            "number": 7,
            "state": "passed",
            "blocked": false,
            "commit": SHA,
            "web_url": "https://buildkite.com/acme/app/builds/7",
        },
        "pipeline": { "slug": "app", "repository": repository },
    })
}

#[tokio::test]
async fn a_build_state_becomes_a_commit_status() {
    let harness = start().await;

    let (status, _) = harness
        .buildkite_sends(
            "build.finished",
            &finished("git@gitea.example.com:acme/app.git"),
            "buildkite-webhook-token",
        )
        .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        harness.recorded(),
        [Recorded {
            method: Method::POST,
            path: format!("/api/v1/repos/acme/app/statuses/{SHA}"),
            authorization: Some("token gitea-token".into()),
            body: json!({
                "state": "success",
                "description": "Build #7 passed",
                "context": "buildkite/app",
                "target_url": "https://buildkite.com/acme/app/builds/7",
            }),
        }]
    );
}

#[tokio::test]
async fn a_redirect_from_gitea_answers_502_instead_of_losing_the_status() {
    // A GITEA_URL with http:// on a Gitea that redirects to https://: following it would turn
    // the POST into a GET, which succeeds and sets nothing.
    let redirecting = Router::new()
        .route("/api/v1/repos/{owner}/{name}", get(gitea_repository))
        .route(
            "/api/v1/repos/{owner}/{name}/statuses/{sha}",
            post(async || (StatusCode::MOVED_PERMANENTLY, [(LOCATION, "/elsewhere")])),
        )
        .route("/elsewhere", get(async || "[]"));
    let harness = start_with(serve(redirecting).await, Log::default()).await;

    let (status, _) = harness
        .buildkite_sends(
            "build.finished",
            &finished("git@gitea.example.com:acme/app.git"),
            "buildkite-webhook-token",
        )
        .await;

    assert_eq!(status, StatusCode::BAD_GATEWAY);
}

#[tokio::test]
async fn a_buildkite_delivery_signed_with_another_token_is_refused() {
    let harness = start().await;

    let (status, _) = harness
        .buildkite_sends(
            "build.finished",
            &finished("git@gitea.example.com:acme/app.git"),
            "another-token",
        )
        .await;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(harness.recorded(), []);
}

#[tokio::test]
async fn pipelines_of_repositories_this_gitea_lacks_are_left_out() {
    let harness = start().await;

    let (_, answer) = harness
        .buildkite_sends(
            "build.finished",
            &finished("git@github.com:acme/app.git"),
            "buildkite-webhook-token",
        )
        .await;

    assert_eq!(
        answer,
        json!({ "ignored": "git@github.com:acme/app.git is not a repository of this Gitea" })
    );
    assert_eq!(harness.recorded(), []);
}

#[tokio::test]
async fn a_build_started_on_head_waits_for_its_commit() {
    let harness = start().await;
    let mut on_head = finished("git@gitea.example.com:acme/app.git");
    on_head["build"]["commit"] = json!("HEAD");

    let (_, answer) = harness
        .buildkite_sends("build.scheduled", &on_head, "buildkite-webhook-token")
        .await;

    assert_eq!(
        answer,
        json!({ "ignored": "commit HEAD is not resolved yet" })
    );
    assert_eq!(harness.recorded(), []);
}

#[tokio::test]
async fn events_other_than_builds_are_ignored() {
    let harness = start().await;

    let (_, answer) = harness
        .buildkite_sends(
            "ping",
            &json!({ "event": "ping" }),
            "buildkite-webhook-token",
        )
        .await;

    assert_eq!(answer, json!({ "ignored": "ping events" }));
}

#[tokio::test]
async fn health() {
    let harness = start().await;

    let response = harness
        .http
        .get(harness.bridge.join("health").unwrap())
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.text().await.unwrap(), "ok");
}
