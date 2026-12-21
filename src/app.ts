import {
	type Build,
	type BuildkiteClient,
	buildkiteClient,
	commitStateOf,
	type Pipeline,
} from "./buildkite.ts";
import type { Config } from "./config.ts";
import { type GiteaClient, giteaClient, triggerFor } from "./gitea.ts";
import { repositoryFullName, repositoryKey } from "./repository.ts";
import { verifyBuildkiteDelivery, verifyGiteaSignature } from "./signature.ts";

/**
 * Starts the bridge's HTTP server. Every answer says what the bridge did, so Gitea's and
 * Buildkite's delivery logs show it; a failure of either API answers 502, which both list
 * as a failed delivery.
 */
export function serve(config: Config) {
	const gitea = giteaClient(config.gitea);
	const buildkite = buildkiteClient(config.buildkite);
	return Bun.serve({
		port: config.port,
		routes: {
			"/health": new Response("ok"),
			"/gitea": { POST: (request) => onGiteaEvent(request, config, buildkite) },
			"/buildkite": { POST: (request) => onBuildkiteEvent(request, config, gitea) },
		},
		fetch: () => Response.json({ error: "not found" }, { status: 404 }),
		error: (error) => {
			console.error(error);
			return Response.json({ error: error.message }, { status: 502 });
		},
	});
}

/** A push or pull request in Gitea: a build in every pipeline that builds the repository. */
async function onGiteaEvent(request: Request, config: Config, buildkite: BuildkiteClient) {
	const body = await request.text();
	if (!verifyGiteaSignature(request.headers, body, config.gitea.webhookSecret)) {
		return Response.json({ error: "invalid signature" }, { status: 401 });
	}
	const event =
		request.headers.get("x-gitea-event") ?? request.headers.get("x-forgejo-event") ?? "";
	const trigger = triggerFor(event, JSON.parse(body));
	if ("ignored" in trigger) return answer(200, { ignored: trigger.ignored });

	const { repository, build } = trigger;
	const remotes = [repository.clone_url, repository.ssh_url]
		.map(repositoryKey)
		.filter((key) => key !== undefined);
	const builds = (await buildkite.pipelines(repository.full_name)).filter((pipeline) => {
		const key = repositoryKey(pipeline.repository);
		return key !== undefined && remotes.includes(key);
	});
	if (builds.length === 0) {
		return answer(200, { ignored: `no Buildkite pipeline builds ${repository.full_name}` });
	}

	const outcomes = await Promise.allSettled(
		builds.map((pipeline) => buildkite.createBuild(pipeline.slug, build)),
	);
	const failed = outcomes.some((outcome) => outcome.status === "rejected");
	return answer(failed ? 502 : 200, {
		event,
		repository: repository.full_name,
		commit: build.commit,
		builds: outcomes.map((outcome) =>
			outcome.status === "fulfilled" ? outcome.value : { error: String(outcome.reason) },
		),
	});
}

/** A build changed state in Buildkite: a commit status on the Gitea repository it built. */
async function onBuildkiteEvent(request: Request, config: Config, gitea: GiteaClient) {
	const body = await request.text();
	if (!verifyBuildkiteDelivery(request.headers, body, config.buildkite.webhookToken)) {
		return Response.json({ error: "invalid token or signature" }, { status: 401 });
	}
	const event = request.headers.get("x-buildkite-event") ?? "";
	if (!event.startsWith("build.")) return answer(200, { ignored: `${event} events` });

	const { build, pipeline } = JSON.parse(body) as { build: Build; pipeline: Pipeline };
	// A build started from Buildkite on HEAD names its commit only once an agent checked it out.
	if (!/^(?:[0-9a-f]{40}|[0-9a-f]{64})$/.test(build.commit)) {
		return answer(200, { ignored: `commit ${build.commit} is not resolved yet` });
	}
	const fullName = repositoryFullName(pipeline.repository);
	const repository = fullName ? await gitea.repository(fullName) : undefined;
	const remote = repositoryKey(pipeline.repository);
	if (
		!repository ||
		(remote !== repositoryKey(repository.clone_url) && remote !== repositoryKey(repository.ssh_url))
	) {
		return answer(200, { ignored: `${pipeline.repository} is not a repository of this Gitea` });
	}

	const status = {
		...commitStateOf(build),
		context: `buildkite/${pipeline.slug}`,
		target_url: build.web_url,
	};
	await gitea.setCommitStatus(repository.full_name, build.commit, status);
	return answer(200, { repository: repository.full_name, commit: build.commit, ...status });
}

function answer(status: number, body: object): Response {
	console.log(JSON.stringify({ status, ...body }));
	return Response.json(body, { status });
}
