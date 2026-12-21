import { afterAll, beforeEach, describe, expect, test } from "bun:test";

import { serve } from "./app.ts";

// The bridge against fake Buildkite and Gitea APIs that record what they're asked.

interface Recorded {
	readonly method: string;
	readonly path: string;
	readonly authorization: string | null;
	readonly body: unknown;
}
let recorded: Recorded[] = [];
beforeEach(() => {
	recorded = [];
});
const record = async (request: Request) => {
	const text = await request.text();
	recorded.push({
		method: request.method,
		path: new URL(request.url).pathname,
		authorization: request.headers.get("authorization"),
		body: text ? JSON.parse(text) : undefined,
	});
};

const repository = {
	full_name: "acme/app",
	clone_url: "https://gitea.example.com/acme/app.git",
	ssh_url: "git@gitea.example.com:acme/app.git",
};
const sha = "1111111111111111111111111111111111111111";

const buildkiteApi = Bun.serve({
	port: 0,
	routes: {
		"/v2/organizations/acme/pipelines": (request) => {
			const url = new URL(request.url);
			if (url.searchParams.get("repository") === "acme/broken") {
				return new Response("boom", { status: 500 });
			}
			// Buildkite matches part of the URL: the second page holds a pipeline of another repository.
			if (url.searchParams.get("page") === "2") {
				return Response.json([
					{ slug: "app-docs", repository: "https://gitea.example.com/acme/app-docs.git" },
				]);
			}
			url.searchParams.set("page", "2");
			return Response.json(
				[
					{ slug: "app", repository: "git@gitea.example.com:acme/app.git" },
					{ slug: "app-release", repository: "https://gitea.example.com/acme/app" },
				],
				{ headers: { link: `<${url.href}>; rel="next"` } },
			);
		},
		"/v2/organizations/acme/pipelines/:slug/builds": {
			POST: async (request) => {
				await record(request);
				if (request.params.slug === "app-release") {
					return Response.json(
						{ message: "Branches have been disabled for this pipeline", code: "branch_mismatch" },
						{ status: 422 },
					);
				}
				return Response.json(
					{ number: 7, web_url: `https://buildkite.com/acme/${request.params.slug}/builds/7` },
					{ status: 201 },
				);
			},
		},
	},
});

const giteaApi = Bun.serve({
	port: 0,
	routes: {
		"/api/v1/repos/:owner/:name": (request) =>
			`${request.params.owner}/${request.params.name}` === "acme/app"
				? Response.json(repository)
				: Response.json({ message: "not found" }, { status: 404 }),
		"/api/v1/repos/:owner/:name/statuses/:sha": {
			POST: async (request) => {
				await record(request);
				return Response.json({}, { status: 201 });
			},
		},
	},
});

const bridge = serve({
	port: 0,
	gitea: { url: giteaApi.url.origin, token: "gitea-token", webhookSecret: "gitea-secret" },
	buildkite: {
		apiUrl: buildkiteApi.url.origin,
		organization: "acme",
		apiToken: "buildkite-token",
		webhookToken: "buildkite-webhook-token",
	},
});

afterAll(async () => {
	await Promise.all([bridge.stop(), buildkiteApi.stop(), giteaApi.stop()]);
});

const hmac = (key: string, message: string) =>
	new Bun.CryptoHasher("sha256", key).update(message).digest("hex");

const fromGitea = (event: string, payload: object, secret = "gitea-secret") => {
	const body = JSON.stringify(payload);
	return fetch(new URL("/gitea", bridge.url), {
		method: "POST",
		headers: { "X-Gitea-Event": event, "X-Gitea-Signature": hmac(secret, body) },
		body,
	});
};

const fromBuildkite = (event: string, payload: object, token = "buildkite-webhook-token") => {
	const body = JSON.stringify(payload);
	const timestamp = String(Math.floor(Date.now() / 1000));
	return fetch(new URL("/buildkite", bridge.url), {
		method: "POST",
		headers: {
			"X-Buildkite-Event": event,
			"X-Buildkite-Signature": `timestamp=${timestamp},signature=${hmac(token, `${timestamp}.${body}`)}`,
		},
		body,
	});
};

describe("POST /gitea", () => {
	const push = {
		ref: "refs/heads/main",
		after: sha,
		head_commit: { id: sha, message: "fix: the thing", author: { name: "Ada", email: "a@x.io" } },
		repository,
	};

	test("builds a push in every pipeline of the repository", async () => {
		const response = await fromGitea("push", push);

		expect(response.status).toBe(200);
		expect(await response.json()).toEqual({
			event: "push",
			repository: "acme/app",
			commit: sha,
			builds: [
				{ pipeline: "app", number: 7, url: "https://buildkite.com/acme/app/builds/7" },
				{
					pipeline: "app-release",
					skipped: "branch_mismatch",
					message: "Branches have been disabled for this pipeline",
				},
			],
		});
		const build = {
			commit: sha,
			branch: "main",
			message: "fix: the thing",
			author: { name: "Ada", email: "a@x.io" },
		};
		expect(recorded).toEqual([
			{
				method: "POST",
				path: "/v2/organizations/acme/pipelines/app/builds",
				authorization: "Bearer buildkite-token",
				body: build,
			},
			{
				method: "POST",
				path: "/v2/organizations/acme/pipelines/app-release/builds",
				authorization: "Bearer buildkite-token",
				body: build,
			},
		]);
	});

	test("refuses a delivery signed with another secret", async () => {
		const response = await fromGitea("push", push, "another-secret");

		expect(response.status).toBe(401);
		expect(recorded).toEqual([]);
	});

	test("answers what it ignored", async () => {
		const response = await fromGitea("issues", { repository });

		expect(response.status).toBe(200);
		expect(await response.json()).toEqual({ ignored: "issues events don't start builds" });
	});

	test("says so when no pipeline builds the repository", async () => {
		const other = { ...repository, full_name: "acme/other" };
		const response = await fromGitea("push", {
			...push,
			repository: {
				...other,
				clone_url: "https://gitea.example.com/acme/other.git",
				ssh_url: "git@gitea.example.com:acme/other.git",
			},
		});

		expect(await response.json()).toEqual({
			ignored: "no Buildkite pipeline builds acme/other",
		});
	});

	test("answers 502 when Buildkite fails, so Gitea lists the delivery as failed", async () => {
		const broken = { ...repository, full_name: "acme/broken" };
		const response = await fromGitea("push", { ...push, repository: broken });

		expect(response.status).toBe(502);
		expect(await response.json()).toEqual({
			error: "Buildkite answered 500 listing pipelines: boom",
		});
	});
});

describe("POST /buildkite", () => {
	const finished = {
		event: "build.finished",
		build: {
			number: 7,
			state: "passed",
			blocked: false,
			commit: sha,
			web_url: "https://buildkite.com/acme/app/builds/7",
		},
		pipeline: { slug: "app", repository: "git@gitea.example.com:acme/app.git" },
	};

	test("sets the build's state as a commit status", async () => {
		const response = await fromBuildkite("build.finished", finished);

		expect(response.status).toBe(200);
		expect(recorded).toEqual([
			{
				method: "POST",
				path: `/api/v1/repos/acme/app/statuses/${sha}`,
				authorization: "token gitea-token",
				body: {
					state: "success",
					description: "Build #7 passed",
					context: "buildkite/app",
					target_url: "https://buildkite.com/acme/app/builds/7",
				},
			},
		]);
	});

	test("refuses a delivery signed with another token", async () => {
		const response = await fromBuildkite("build.finished", finished, "another-token");

		expect(response.status).toBe(401);
		expect(recorded).toEqual([]);
	});

	test("leaves out pipelines of repositories this Gitea doesn't have", async () => {
		const elsewhere = { ...finished.pipeline, repository: "git@github.com:acme/app.git" };
		const response = await fromBuildkite("build.finished", { ...finished, pipeline: elsewhere });

		expect(await response.json()).toEqual({
			ignored: "git@github.com:acme/app.git is not a repository of this Gitea",
		});
		expect(recorded).toEqual([]);
	});

	test("waits for a build started on HEAD to resolve its commit", async () => {
		const onHead = { ...finished, build: { ...finished.build, commit: "HEAD" } };
		const response = await fromBuildkite("build.scheduled", onHead);

		expect(await response.json()).toEqual({ ignored: "commit HEAD is not resolved yet" });
		expect(recorded).toEqual([]);
	});

	test("ignores events other than builds'", async () => {
		const response = await fromBuildkite("ping", { event: "ping" });

		expect(await response.json()).toEqual({ ignored: "ping events" });
	});
});

test("GET /health", async () => {
	const response = await fetch(new URL("/health", bridge.url));

	expect(response.status).toBe(200);
	expect(await response.text()).toBe("ok");
});
