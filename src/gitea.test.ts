import { describe, expect, test } from "bun:test";

import type { PullRequestPayload, PushPayload } from "./gitea.ts";
import { triggerFor } from "./gitea.ts";

const repository = {
	full_name: "acme/app",
	clone_url: "https://gitea.example.com/acme/app.git",
	ssh_url: "git@gitea.example.com:acme/app.git",
};
const commit = {
	id: "1111111111111111111111111111111111111111",
	message: "fix: the thing\n",
	author: { name: "Ada", email: "ada@example.com" },
};

describe("push", () => {
	const push = (ref: string, after = commit.id): PushPayload => ({
		ref,
		after,
		head_commit: commit,
		repository,
	});

	test("to a branch builds its commit", () => {
		expect(triggerFor("push", push("refs/heads/main"))).toEqual({
			repository,
			build: {
				commit: commit.id,
				branch: "main",
				message: "fix: the thing",
				author: { name: "Ada", email: "ada@example.com" },
			},
		});
	});

	test("of an annotated tag builds the tagged commit, not the tag object", () => {
		const tagObject = "2222222222222222222222222222222222222222";
		expect(triggerFor("push", push("refs/tags/v1.2.0", tagObject))).toEqual({
			repository,
			build: {
				commit: commit.id,
				branch: "v1.2.0",
				message: "fix: the thing",
				author: { name: "Ada", email: "ada@example.com" },
				env: { BUILDKITE_TAG: "v1.2.0" },
			},
		});
	});

	test("deleting a ref builds nothing", () => {
		const deleted = { ...push("refs/heads/feature", "0".repeat(40)), head_commit: null };
		expect(triggerFor("push", deleted)).toEqual({ ignored: "refs/heads/feature was deleted" });
	});
});

describe("pull request", () => {
	const pullRequest = (
		action: string,
		head: PullRequestPayload["pull_request"]["head"]["repo"] = repository,
	): PullRequestPayload => ({
		action,
		number: 42,
		pull_request: {
			title: "Make it faster",
			labels: [{ name: "perf" }],
			head: { ref: "faster", sha: commit.id, repo: head },
			base: { ref: "main" },
		},
		repository,
		sender: { login: "ada", full_name: "Ada Lovelace", email: "ada@example.com" },
	});

	test.each(["opened", "reopened", "synchronized"])("%s builds its head", (action) => {
		expect(triggerFor("pull_request", pullRequest(action))).toEqual({
			repository,
			build: {
				commit: commit.id,
				branch: "faster",
				message: "Make it faster",
				author: { name: "Ada Lovelace", email: "ada@example.com" },
				pull_request_id: 42,
				pull_request_base_branch: "main",
				pull_request_labels: ["perf"],
				env: { BUILDKITE_REFSPEC: "refs/pull/42/head" },
			},
		});
	});

	test("from a fork names the fork", () => {
		const fork = {
			full_name: "ada/app",
			clone_url: "https://gitea.example.com/ada/app.git",
			ssh_url: "git@gitea.example.com:ada/app.git",
		};
		const trigger = triggerFor("pull_request", pullRequest("opened", fork));
		expect(trigger).toMatchObject({
			build: { pull_request_repository: "https://gitea.example.com/ada/app.git" },
		});
	});

	test("without the sender's email leaves the author to Buildkite", () => {
		const event = { ...pullRequest("opened"), sender: { login: "ada" } };
		const trigger = triggerFor("pull_request", event);
		expect("build" in trigger && trigger.build.author).toBeUndefined();
	});

	test.each(["closed", "edited", "label_updated"])("%s builds nothing", (action) => {
		expect(triggerFor("pull_request", pullRequest(action))).toEqual({
			ignored: `pull request ${action}`,
		});
	});
});

test("other events build nothing", () => {
	expect(triggerFor("issues", {})).toEqual({ ignored: "issues events don't start builds" });
});
