//! Gitea's side: what its webhooks ask to build, and the commit statuses that answer them.
//! Forgejo sends and takes the same.

use std::collections::BTreeMap;

use anyhow::{Context, bail};
use reqwest::{Client, StatusCode, Url};
use serde::{Deserialize, Serialize};

use crate::buildkite::{Author, BuildRequest};

/// The parts of a repository in Gitea's payloads and API that the bridge reads.
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub(crate) struct Repository {
    pub full_name: String,
    pub clone_url: String,
    pub ssh_url: String,
}

#[derive(Deserialize)]
struct Push {
    r#ref: String,
    /// The ref's new object: for an annotated tag, the tag object rather than the commit.
    after: String,
    /// The commit the ref points to: Gitea peels annotated tags.
    head_commit: Option<Commit>,
    repository: Repository,
}

#[derive(Deserialize)]
struct Commit {
    id: String,
    message: String,
    author: Option<Author>,
}

#[derive(Deserialize)]
struct PullRequestEvent {
    action: String,
    number: u64,
    pull_request: PullRequest,
    repository: Repository,
    sender: Option<User>,
}

#[derive(Deserialize)]
struct PullRequest {
    title: String,
    labels: Option<Vec<Label>>,
    head: Head,
    base: Base,
}

#[derive(Deserialize)]
struct Head {
    r#ref: String,
    sha: String,
    repo: Option<Repository>,
}

#[derive(Deserialize)]
struct Base {
    r#ref: String,
}

#[derive(Deserialize)]
struct Label {
    name: String,
}

#[derive(Deserialize)]
struct User {
    login: String,
    #[serde(default)]
    full_name: String,
    #[serde(default)]
    email: String,
}

/// A build to create for a webhook event, or why the event creates none.
#[derive(Debug, PartialEq)]
#[expect(clippy::large_enum_variant, reason = "one per delivery, never stored")]
pub(crate) enum Trigger {
    Build {
        repository: Repository,
        build: BuildRequest,
    },
    Ignored(String),
}

/// Pull request actions that put new code in front of the pipeline.
const BUILT_PULL_REQUEST_ACTIONS: [&str; 3] = ["opened", "reopened", "synchronized"];

/// What to build for a webhook event, named as in `X-Gitea-Event`.
pub(crate) fn trigger_for(event: &str, body: &[u8]) -> serde_json::Result<Trigger> {
    Ok(match event {
        "push" => trigger_for_push(serde_json::from_slice(body)?),
        "pull_request" => trigger_for_pull_request(serde_json::from_slice(body)?),
        other => Trigger::Ignored(format!("{other} events don't start builds")),
    })
}

fn trigger_for_push(push: Push) -> Trigger {
    if push.after.bytes().all(|byte| byte == b'0') {
        return Trigger::Ignored(format!("{} was deleted", push.r#ref));
    }
    let (commit, message, author) = match push.head_commit {
        Some(commit) => (commit.id, commit.message.trim().to_owned(), commit.author),
        None => (push.after, String::new(), None),
    };
    let build = |branch: &str, env: BTreeMap<String, String>| BuildRequest {
        commit,
        branch: branch.to_owned(),
        message,
        author,
        env,
        ..BuildRequest::default()
    };
    if let Some(branch) = push.r#ref.strip_prefix("refs/heads/") {
        let build = build(branch, BTreeMap::new());
        return Trigger::Build {
            repository: push.repository,
            build,
        };
    }
    if let Some(tag) = push.r#ref.strip_prefix("refs/tags/") {
        let build = build(
            tag,
            BTreeMap::from([("BUILDKITE_TAG".to_owned(), tag.to_owned())]),
        );
        return Trigger::Build {
            repository: push.repository,
            build,
        };
    }
    Trigger::Ignored(format!("{} is neither a branch nor a tag", push.r#ref))
}

fn trigger_for_pull_request(event: PullRequestEvent) -> Trigger {
    if !BUILT_PULL_REQUEST_ACTIONS.contains(&event.action.as_str()) {
        return Trigger::Ignored(format!("pull request {}", event.action));
    }
    let PullRequestEvent {
        number,
        pull_request: pr,
        repository,
        sender,
        ..
    } = event;
    let author = sender
        .filter(|sender| !sender.email.is_empty())
        .map(|sender| Author {
            name: if sender.full_name.is_empty() {
                sender.login
            } else {
                sender.full_name
            },
            email: sender.email,
        });
    let fork = pr
        .head
        .repo
        .filter(|head| head.full_name != repository.full_name);
    let build = BuildRequest {
        commit: pr.head.sha,
        branch: pr.head.r#ref,
        message: pr.title,
        author,
        // The base repository serves every pull request's head under this ref, forks'
        // included, so the agent fetches the commit without access to the fork.
        env: BTreeMap::from([(
            "BUILDKITE_REFSPEC".to_owned(),
            format!("refs/pull/{number}/head"),
        )]),
        pull_request_id: Some(number),
        pull_request_base_branch: Some(pr.base.r#ref),
        pull_request_repository: fork.map(|fork| fork.clone_url),
        pull_request_labels: Some(
            pr.labels
                .unwrap_or_default()
                .into_iter()
                .map(|label| label.name)
                .collect(),
        ),
    };
    Trigger::Build { repository, build }
}

/// Gitea's commit status states.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum CommitState {
    Pending,
    Success,
    Error,
    Failure,
    Skipped,
}

#[derive(Serialize, Debug)]
pub(crate) struct CommitStatus {
    pub state: CommitState,
    pub description: String,
    pub context: String,
    pub target_url: String,
}

/// Gitea's API, as the token's user.
pub(crate) struct Gitea {
    http: Client,
    api: String,
    authorization: String,
}

impl Gitea {
    pub fn new(http: Client, url: &Url, token: &str) -> Self {
        let api = format!("{}/api/v1", url.as_str().trim_end_matches('/'));
        Self {
            http,
            api,
            authorization: format!("token {token}"),
        }
    }

    /// The repository, or `None` when it doesn't exist or the token can't see it.
    pub async fn repository(&self, full_name: &str) -> anyhow::Result<Option<Repository>> {
        let response = self
            .http
            .get(format!("{}/repos/{full_name}", self.api))
            .header("authorization", &self.authorization)
            .send()
            .await
            .context("reaching Gitea")?;
        match response.status() {
            StatusCode::NOT_FOUND => Ok(None),
            status if status.is_success() => Ok(Some(response.json().await?)),
            status => bail!(
                "Gitea answered {status} reading {full_name}: {}",
                response.text().await?
            ),
        }
    }

    pub async fn set_commit_status(
        &self,
        full_name: &str,
        sha: &str,
        status: &CommitStatus,
    ) -> anyhow::Result<()> {
        let response = self
            .http
            .post(format!("{}/repos/{full_name}/statuses/{sha}", self.api))
            .header("authorization", &self.authorization)
            .json(status)
            .send()
            .await
            .context("reaching Gitea")?;
        let status = response.status();
        if !status.is_success() {
            bail!(
                "Gitea answered {status} setting a status on {full_name}@{sha}: {}",
                response.text().await?
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    const SHA: &str = "1111111111111111111111111111111111111111";

    fn repository() -> Value {
        json!({
            "full_name": "acme/app",
            "clone_url": "https://gitea.example.com/acme/app.git",
            "ssh_url": "git@gitea.example.com:acme/app.git",
        })
    }

    fn trigger(event: &str, payload: &Value) -> Trigger {
        trigger_for(event, payload.to_string().as_bytes()).unwrap()
    }

    fn build(trigger: Trigger) -> BuildRequest {
        match trigger {
            Trigger::Build { build, .. } => build,
            Trigger::Ignored(reason) => panic!("ignored: {reason}"),
        }
    }

    fn push(r#ref: &str, after: &str) -> Value {
        json!({
            "ref": r#ref,
            "after": after,
            "head_commit": {
                "id": SHA,
                "message": "fix: the thing\n",
                "author": { "name": "Ada", "email": "ada@example.com" },
            },
            "repository": repository(),
        })
    }

    fn ada() -> Author {
        Author {
            name: "Ada".into(),
            email: "ada@example.com".into(),
        }
    }

    #[test]
    fn push_to_a_branch_builds_its_commit() {
        let trigger = trigger("push", &push("refs/heads/main", SHA));
        assert_eq!(
            trigger,
            Trigger::Build {
                repository: serde_json::from_value(repository()).unwrap(),
                build: BuildRequest {
                    commit: SHA.into(),
                    branch: "main".into(),
                    message: "fix: the thing".into(),
                    author: Some(ada()),
                    ..BuildRequest::default()
                },
            }
        );
    }

    #[test]
    fn push_of_an_annotated_tag_builds_the_tagged_commit_not_the_tag_object() {
        let tag_object = "2222222222222222222222222222222222222222";
        let build = build(trigger("push", &push("refs/tags/v1.2.0", tag_object)));
        assert_eq!(
            build,
            BuildRequest {
                commit: SHA.into(),
                branch: "v1.2.0".into(),
                message: "fix: the thing".into(),
                author: Some(ada()),
                env: BTreeMap::from([("BUILDKITE_TAG".into(), "v1.2.0".into())]),
                ..BuildRequest::default()
            }
        );
    }

    #[test]
    fn deleting_a_ref_builds_nothing() {
        let mut deleted = push("refs/heads/feature", &"0".repeat(40));
        deleted["head_commit"] = Value::Null;
        assert_eq!(
            trigger("push", &deleted),
            Trigger::Ignored("refs/heads/feature was deleted".into())
        );
    }

    fn pull_request(action: &str, head: &Value) -> Value {
        json!({
            "action": action,
            "number": 42,
            "pull_request": {
                "title": "Make it faster",
                "labels": [{ "name": "perf" }],
                "head": { "ref": "faster", "sha": SHA, "repo": head },
                "base": { "ref": "main" },
            },
            "repository": repository(),
            "sender": { "login": "ada", "full_name": "Ada Lovelace", "email": "ada@example.com" },
        })
    }

    #[test]
    fn opened_reopened_or_synchronized_pull_request_builds_its_head() {
        for action in ["opened", "reopened", "synchronized"] {
            let build = build(trigger(
                "pull_request",
                &pull_request(action, &repository()),
            ));
            assert_eq!(
                build,
                BuildRequest {
                    commit: SHA.into(),
                    branch: "faster".into(),
                    message: "Make it faster".into(),
                    author: Some(Author {
                        name: "Ada Lovelace".into(),
                        email: "ada@example.com".into()
                    }),
                    env: BTreeMap::from([("BUILDKITE_REFSPEC".into(), "refs/pull/42/head".into())]),
                    pull_request_id: Some(42),
                    pull_request_base_branch: Some("main".into()),
                    pull_request_repository: None,
                    pull_request_labels: Some(vec!["perf".into()]),
                },
                "{action}"
            );
        }
    }

    #[test]
    fn pull_request_from_a_fork_names_the_fork() {
        let fork = json!({
            "full_name": "ada/app",
            "clone_url": "https://gitea.example.com/ada/app.git",
            "ssh_url": "git@gitea.example.com:ada/app.git",
        });
        let build = build(trigger("pull_request", &pull_request("opened", &fork)));
        assert_eq!(
            build.pull_request_repository.as_deref(),
            Some("https://gitea.example.com/ada/app.git")
        );
    }

    #[test]
    fn pull_request_without_the_senders_email_leaves_the_author_to_buildkite() {
        let mut event = pull_request("opened", &repository());
        event["sender"] = json!({ "login": "ada", "email": "" });
        assert_eq!(build(trigger("pull_request", &event)).author, None);
    }

    #[test]
    fn other_pull_request_actions_build_nothing() {
        for action in ["closed", "edited", "label_updated"] {
            assert_eq!(
                trigger("pull_request", &pull_request(action, &repository())),
                Trigger::Ignored(format!("pull request {action}"))
            );
        }
    }

    #[test]
    fn other_events_build_nothing() {
        assert_eq!(
            trigger("issues", &json!({})),
            Trigger::Ignored("issues events don't start builds".into())
        );
    }
}
