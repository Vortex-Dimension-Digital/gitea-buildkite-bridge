//! Buildkite's side: the builds the bridge creates, and the states it reports.

use std::collections::BTreeMap;

use anyhow::{Context, bail};
use reqwest::{Client, StatusCode, Url, header::LINK};
use serde::{Deserialize, Serialize};

use crate::gitea::CommitState;

/// The body of Buildkite's "Create a build" request.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub(crate) struct BuildRequest {
    pub commit: String,
    pub branch: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<Author>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pull_request_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pull_request_base_branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pull_request_repository: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pull_request_labels: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(crate) struct Author {
    pub name: String,
    pub email: String,
}

#[derive(Deserialize, Debug)]
pub(crate) struct Pipeline {
    pub slug: String,
    pub repository: String,
}

/// The parts of a build in Buildkite's webhooks and API that the bridge reads.
#[derive(Deserialize, Debug)]
pub(crate) struct Build {
    pub number: u64,
    pub state: String,
    #[serde(default)]
    pub blocked: bool,
    pub commit: String,
    pub web_url: String,
}

/// What creating a build came to: a build, or the reason Buildkite gave for not creating it.
#[derive(Serialize, Debug, PartialEq)]
#[serde(untagged)]
pub(crate) enum BuildOutcome {
    Created {
        pipeline: String,
        number: u64,
        url: String,
    },
    Skipped {
        pipeline: String,
        skipped: String,
        message: String,
    },
}

/// Buildkite's REST API, for one organization.
pub(crate) struct Buildkite {
    http: Client,
    api: Url,
    organization: Url,
    token: String,
}

impl Buildkite {
    pub fn new(http: Client, api: Url, organization: &str, token: &str) -> Self {
        let mut url = api.clone();
        url.path_segments_mut()
            .expect("an http(s) URL has a path")
            .pop_if_empty()
            .extend(["v2", "organizations", organization]);
        Self {
            http,
            api,
            organization: url,
            token: token.to_owned(),
        }
    }

    fn url(&self, segments: &[&str]) -> Url {
        let mut url = self.organization.clone();
        url.path_segments_mut()
            .expect("an http(s) URL has a path")
            .extend(segments);
        url
    }

    /// The organization's pipelines whose repository URL contains `search` (Buildkite matches
    /// part of it, ignoring case), following every page.
    pub async fn pipelines(&self, search: &str) -> anyhow::Result<Vec<Pipeline>> {
        let mut url = self.url(&["pipelines"]);
        url.query_pairs_mut()
            .append_pair("per_page", "100")
            .append_pair("repository", search);
        let mut pipelines = Vec::new();
        loop {
            let response = self
                .http
                .get(url)
                .bearer_auth(&self.token)
                .send()
                .await
                .context("reaching Buildkite")?;
            let status = response.status();
            if !status.is_success() {
                bail!(
                    "Buildkite answered {status} listing pipelines: {}",
                    response.text().await?
                );
            }
            let next = next_page(response.headers());
            pipelines.extend(response.json::<Vec<Pipeline>>().await?);
            // The token only goes back to Buildkite's API, whatever the link says.
            match next.filter(|next| next.origin() == self.api.origin()) {
                Some(next) => url = next,
                None => return Ok(pipelines),
            }
        }
    }

    pub async fn create_build(
        &self,
        pipeline: &str,
        build: &BuildRequest,
    ) -> anyhow::Result<BuildOutcome> {
        let response = self
            .http
            .post(self.url(&["pipelines", pipeline, "builds"]))
            .bearer_auth(&self.token)
            .json(build)
            .send()
            .await
            .context("reaching Buildkite")?;
        let status = response.status();
        if status == StatusCode::CREATED {
            #[derive(Deserialize)]
            struct Created {
                number: u64,
                web_url: String,
            }
            let created: Created = response.json().await?;
            return Ok(BuildOutcome::Created {
                pipeline: pipeline.to_owned(),
                number: created.number,
                url: created.web_url,
            });
        }
        let body = response.text().await?;
        // A 422 with a code is a build the pipeline doesn't want: a branch filter, [skip ci]…
        if status == StatusCode::UNPROCESSABLE_ENTITY {
            #[derive(Deserialize)]
            struct Refusal {
                code: Option<String>,
                #[serde(default)]
                message: String,
            }
            if let Ok(Refusal {
                code: Some(code),
                message,
            }) = serde_json::from_str(&body)
            {
                return Ok(BuildOutcome::Skipped {
                    pipeline: pipeline.to_owned(),
                    skipped: code,
                    message,
                });
            }
        }
        bail!("Buildkite answered {status} creating a build of {pipeline}: {body}")
    }
}

/// The `next` URL of a `Link` header: `<https://…>; rel="next", <https://…>; rel="last"`.
fn next_page(headers: &reqwest::header::HeaderMap) -> Option<Url> {
    let links = headers.get(LINK)?.to_str().ok()?;
    links.split(',').find_map(|link| {
        let (url, params) = link.split_once(';')?;
        if !params
            .split(';')
            .any(|param| param.trim() == r#"rel="next""#)
        {
            return None;
        }
        Url::parse(url.trim().strip_prefix('<')?.strip_suffix('>')?).ok()
    })
}

/// The commit status that shows a build's state in Gitea.
pub(crate) fn commit_state_of(build: &Build) -> (CommitState, String) {
    let name = format!("Build #{}", build.number);
    match build.state.as_str() {
        "passed" if build.blocked => (CommitState::Pending, format!("{name} is blocked")),
        "blocked" => (CommitState::Pending, format!("{name} is blocked")),
        "passed" => (CommitState::Success, format!("{name} passed")),
        "failing" => (CommitState::Failure, format!("{name} is failing")),
        "failed" => (CommitState::Failure, format!("{name} failed")),
        "canceling" | "canceled" => (CommitState::Error, format!("{name} was canceled")),
        "skipped" | "not_run" => (CommitState::Skipped, format!("{name} was skipped")),
        state => (CommitState::Pending, format!("{name} is {state}")),
    }
}

#[cfg(test)]
mod tests {
    use reqwest::header::{HeaderMap, HeaderValue};

    use super::*;

    #[test]
    fn every_build_state_has_a_commit_state() {
        for (state, blocked, commit_state, description) in [
            (
                "scheduled",
                false,
                CommitState::Pending,
                "Build #7 is scheduled",
            ),
            (
                "running",
                false,
                CommitState::Pending,
                "Build #7 is running",
            ),
            ("passed", false, CommitState::Success, "Build #7 passed"),
            ("passed", true, CommitState::Pending, "Build #7 is blocked"),
            (
                "blocked",
                false,
                CommitState::Pending,
                "Build #7 is blocked",
            ),
            (
                "failing",
                false,
                CommitState::Failure,
                "Build #7 is failing",
            ),
            ("failed", false, CommitState::Failure, "Build #7 failed"),
            (
                "canceling",
                false,
                CommitState::Error,
                "Build #7 was canceled",
            ),
            (
                "canceled",
                false,
                CommitState::Error,
                "Build #7 was canceled",
            ),
            (
                "skipped",
                false,
                CommitState::Skipped,
                "Build #7 was skipped",
            ),
            (
                "not_run",
                false,
                CommitState::Skipped,
                "Build #7 was skipped",
            ),
        ] {
            let build = Build {
                number: 7,
                state: state.into(),
                blocked,
                commit: "1111111111111111111111111111111111111111".into(),
                web_url: "https://buildkite.com/acme/app/builds/7".into(),
            };
            assert_eq!(
                commit_state_of(&build),
                (commit_state, description.into()),
                "{state} {blocked}"
            );
        }
    }

    #[test]
    fn next_page_is_the_link_with_rel_next() {
        let mut headers = HeaderMap::new();
        headers.insert(
            LINK,
            HeaderValue::from_static(
                r#"<https://api.buildkite.com/v2/x?page=3>; rel="last", <https://api.buildkite.com/v2/x?page=2>; rel="next""#,
            ),
        );
        assert_eq!(
            next_page(&headers).unwrap().as_str(),
            "https://api.buildkite.com/v2/x?page=2"
        );
        assert_eq!(next_page(&HeaderMap::new()), None);
    }

    #[test]
    fn build_request_leaves_out_what_it_lacks() {
        let build = BuildRequest {
            commit: "abc".into(),
            branch: "main".into(),
            ..BuildRequest::default()
        };
        assert_eq!(
            serde_json::to_value(&build).unwrap(),
            serde_json::json!({ "commit": "abc", "branch": "main", "message": "" })
        );
    }
}
