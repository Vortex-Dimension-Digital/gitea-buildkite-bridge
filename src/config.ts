export interface Config {
	readonly port: number;
	readonly gitea: GiteaConfig;
	readonly buildkite: BuildkiteConfig;
}

export interface GiteaConfig {
	/** Base URL of the Gitea or Forgejo instance, without a trailing slash. */
	readonly url: string;
	readonly token: string;
	readonly webhookSecret: string;
}

export interface BuildkiteConfig {
	readonly apiUrl: string;
	readonly organization: string;
	readonly apiToken: string;
	readonly webhookToken: string;
}

/** Reads the configuration from the environment, naming every missing variable at once. */
export function readConfig(env: Record<string, string | undefined>): Config {
	const missing: string[] = [];
	const required = (name: string): string => {
		const value = env[name]?.trim();
		if (!value) missing.push(name);
		return value ?? "";
	};

	const config: Config = {
		port: Number(env.PORT?.trim() || 8080),
		gitea: {
			url: required("GITEA_URL").replace(/\/+$/, ""),
			token: required("GITEA_TOKEN"),
			webhookSecret: required("GITEA_WEBHOOK_SECRET"),
		},
		buildkite: {
			apiUrl: "https://api.buildkite.com",
			organization: required("BUILDKITE_ORGANIZATION"),
			apiToken: required("BUILDKITE_API_TOKEN"),
			webhookToken: required("BUILDKITE_WEBHOOK_TOKEN"),
		},
	};

	if (missing.length > 0) {
		throw new Error(`Missing environment variables: ${missing.join(", ")}`);
	}
	if (!Number.isInteger(config.port) || config.port < 1 || config.port > 65_535) {
		throw new Error(`PORT must be a TCP port, not ${env.PORT}`);
	}
	return config;
}
