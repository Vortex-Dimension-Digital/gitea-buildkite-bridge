import type { BuildRequest } from "./buildkite.ts";
import type { GiteaConfig } from "./config.ts";

/** The parts of Gitea's webhook payloads the bridge reads. Forgejo sends the same. */
export interface GiteaRepository {
	readonly full_name: string;
	readonly clone_url: string;
	readonly ssh_url: string;
}

interface GiteaUser {
	readonly login: string;
	readonly full_name?: string;
	readonly email?: string;
}

interface GiteaCommit {
	readonly id: string;
	readonly message: string;
	readonly author?: { readonly name: string; readonly email: string };
}

export interface PushPayload {
	readonly ref: string;
	/** The ref's new object: for an annotated tag, the tag object rather than the commit. */
	readonly after: string;
	/** The commit the ref points to; Gitea peels annotated tags. */
	readonly head_commit?: GiteaCommit | null;
	readonly repository: GiteaRepository;
}

export interface PullRequestPayload {
	readonly action: string;
	readonly number: number;
	readonly pull_request: {
		readonly title: string;
		readonly labels?: readonly { readonly name: string }[] | null;
		readonly head: {
			readonly ref: string;
			readonly sha: string;
			readonly repo?: GiteaRepository | null;
		};
		readonly base: { readonly ref: string };
	};
	readonly repository: GiteaRepository;
	readonly sender?: GiteaUser;
}

/** A build to create for an event, or why the event creates none. */
export type Trigger =
	| { readonly repository: GiteaRepository; readonly build: BuildRequest }
	| { readonly ignored: string };

/** Pull request actions that put new code in front of the pipeline. */
const BUILT_PULL_REQUEST_ACTIONS = new Set(["opened", "reopened", "synchronized"]);

/** What to build for a Gitea webhook event (`X-Gitea-Event`). */
export function triggerFor(event: string, payload: unknown): Trigger {
	switch (event) {
		case "push":
			return triggerForPush(payload as PushPayload);
		case "pull_request":
			return triggerForPullRequest(payload as PullRequestPayload);
		default:
			return { ignored: `${event} events don't start builds` };
	}
}

function triggerForPush(push: PushPayload): Trigger {
	if (/^0+$/.test(push.after)) return { ignored: `${push.ref} was deleted` };

	const commit = push.head_commit;
	const build = {
		commit: commit?.id ?? push.after,
		message: commit?.message.trim() ?? "",
		...(commit?.author && { author: { name: commit.author.name, email: commit.author.email } }),
	};
	const branch = push.ref.match(/^refs\/heads\/(.+)$/)?.[1];
	if (branch) return { repository: push.repository, build: { ...build, branch } };

	const tag = push.ref.match(/^refs\/tags\/(.+)$/)?.[1];
	if (tag) {
		return {
			repository: push.repository,
			build: { ...build, branch: tag, env: { BUILDKITE_TAG: tag } },
		};
	}
	return { ignored: `${push.ref} is neither a branch nor a tag` };
}

function triggerForPullRequest(event: PullRequestPayload): Trigger {
	if (!BUILT_PULL_REQUEST_ACTIONS.has(event.action)) {
		return { ignored: `pull request ${event.action}` };
	}
	const { pull_request: pr, repository, sender } = event;
	const fromFork = pr.head.repo != null && pr.head.repo.full_name !== repository.full_name;
	return {
		repository,
		build: {
			commit: pr.head.sha,
			branch: pr.head.ref,
			message: pr.title,
			...(sender?.email && {
				author: { name: sender.full_name || sender.login, email: sender.email },
			}),
			pull_request_id: event.number,
			pull_request_base_branch: pr.base.ref,
			pull_request_labels: (pr.labels ?? []).map((label) => label.name),
			...(fromFork && pr.head.repo && { pull_request_repository: pr.head.repo.clone_url }),
			// The base repository serves every pull request's head under this ref, forks'
			// included, so the agent can fetch the commit without access to the fork.
			env: { BUILDKITE_REFSPEC: `refs/pull/${event.number}/head` },
		},
	};
}

/** Gitea's commit status states. */
export type CommitState = "pending" | "success" | "error" | "failure" | "warning" | "skipped";

export interface CommitStatus {
	readonly state: CommitState;
	readonly description: string;
	readonly context: string;
	readonly target_url: string;
}

export function giteaClient({ url, token }: GiteaConfig) {
	const request = (path: string, init?: RequestInit) =>
		fetch(`${url}/api/v1${path}`, {
			...init,
			headers: { authorization: `token ${token}`, "content-type": "application/json" },
		});

	return {
		/** The repository, or undefined when it doesn't exist or the token can't see it. */
		async repository(fullName: string): Promise<GiteaRepository | undefined> {
			const response = await request(`/repos/${fullName}`);
			if (response.status === 404) return undefined;
			if (!response.ok) {
				throw new Error(
					`Gitea answered ${response.status} reading ${fullName}: ${await response.text()}`,
				);
			}
			return (await response.json()) as GiteaRepository;
		},

		async setCommitStatus(fullName: string, sha: string, status: CommitStatus): Promise<void> {
			const response = await request(`/repos/${fullName}/statuses/${sha}`, {
				method: "POST",
				body: JSON.stringify(status),
			});
			if (!response.ok) {
				throw new Error(
					`Gitea answered ${response.status} setting a status on ${fullName}@${sha}: ${await response.text()}`,
				);
			}
		},
	};
}

export type GiteaClient = ReturnType<typeof giteaClient>;
