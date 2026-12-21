import type { BuildkiteConfig } from "./config.ts";
import type { CommitState } from "./gitea.ts";

/** The body of Buildkite's "Create a build" request. */
export interface BuildRequest {
	readonly commit: string;
	readonly branch: string;
	readonly message: string;
	readonly author?: { readonly name: string; readonly email: string };
	readonly env?: Readonly<Record<string, string>>;
	readonly pull_request_id?: number;
	readonly pull_request_base_branch?: string;
	readonly pull_request_repository?: string;
	readonly pull_request_labels?: readonly string[];
}

export interface Pipeline {
	readonly slug: string;
	readonly repository: string;
}

/** The parts of a build in Buildkite's webhooks and API that the bridge reads. */
export interface Build {
	readonly number: number;
	readonly state: string;
	readonly blocked?: boolean;
	readonly commit: string;
	readonly web_url: string;
}

/** What creating a build came to: a build, or the reason Buildkite gave for not creating it. */
export type BuildOutcome =
	| { readonly pipeline: string; readonly number: number; readonly url: string }
	| { readonly pipeline: string; readonly skipped: string; readonly message: string };

export function buildkiteClient({ apiUrl, organization, apiToken }: BuildkiteConfig) {
	const request = (url: string, init?: RequestInit) =>
		fetch(url, {
			...init,
			headers: { authorization: `Bearer ${apiToken}`, "content-type": "application/json" },
		});
	const organizationUrl = `${apiUrl}/v2/organizations/${encodeURIComponent(organization)}`;

	return {
		/**
		 * The organization's pipelines whose repository URL contains `search` (Buildkite
		 * matches part of it, ignoring case), following every page.
		 */
		async pipelines(search: string): Promise<Pipeline[]> {
			const pipelines: Pipeline[] = [];
			let url: string | undefined =
				`${organizationUrl}/pipelines?per_page=100&repository=${encodeURIComponent(search)}`;
			while (url) {
				const response = await request(url);
				if (!response.ok) {
					throw new Error(
						`Buildkite answered ${response.status} listing pipelines: ${await response.text()}`,
					);
				}
				pipelines.push(...((await response.json()) as Pipeline[]));
				url = response.headers.get("link")?.match(/<([^>]+)>;\s*rel="next"/)?.[1];
			}
			return pipelines;
		},

		async createBuild(pipeline: string, build: BuildRequest): Promise<BuildOutcome> {
			const response = await request(`${organizationUrl}/pipelines/${pipeline}/builds`, {
				method: "POST",
				body: JSON.stringify(build),
			});
			if (response.status === 201) {
				const created = (await response.json()) as Build;
				return { pipeline, number: created.number, url: created.web_url };
			}
			const body = await response.text();
			// A 422 with a code is a build the pipeline doesn't want: a branch filter, [skip ci]…
			if (response.status === 422) {
				const refusal = JSON.parse(body) as { code?: unknown; message?: unknown };
				if (typeof refusal.code === "string") {
					const message = typeof refusal.message === "string" ? refusal.message : "";
					return { pipeline, skipped: refusal.code, message };
				}
			}
			throw new Error(
				`Buildkite answered ${response.status} creating a build of ${pipeline}: ${body}`,
			);
		},
	};
}

export type BuildkiteClient = ReturnType<typeof buildkiteClient>;

/** The commit status that shows a build's state in Gitea. */
export function commitStateOf(build: Build): { state: CommitState; description: string } {
	const name = `Build #${build.number}`;
	switch (build.state) {
		case "passed":
			return build.blocked
				? { state: "pending", description: `${name} is blocked` }
				: { state: "success", description: `${name} passed` };
		case "blocked":
			return { state: "pending", description: `${name} is blocked` };
		case "failing":
			return { state: "failure", description: `${name} is failing` };
		case "failed":
			return { state: "failure", description: `${name} failed` };
		case "canceling":
		case "canceled":
			return { state: "error", description: `${name} was canceled` };
		case "skipped":
		case "not_run":
			return { state: "skipped", description: `${name} was skipped` };
		default:
			return { state: "pending", description: `${name} is ${build.state}` };
	}
}
