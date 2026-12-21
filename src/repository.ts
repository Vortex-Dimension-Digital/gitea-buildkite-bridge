/**
 * `host/owner/name`, lowercase, for any way of writing a Git remote: HTTPS, `ssh://`,
 * scp-like (`git@host:owner/name.git`), with or without `.git`. The HTTPS and SSH
 * remotes of one repository give the same key, so they compare equal.
 */
export function repositoryKey(url: string): string | undefined {
	let host: string;
	let path: string;
	if (url.includes("://")) {
		if (!URL.canParse(url)) return undefined;
		const parsed = new URL(url);
		host = parsed.hostname;
		path = parsed.pathname;
	} else {
		const scp = /^(?:[^@/]+@)?([^:/]+):(.+)$/.exec(url);
		if (!scp?.[1] || !scp[2]) return undefined;
		host = scp[1];
		path = scp[2];
	}
	path = path.replace(/^\/+|\/+$/g, "").replace(/\.git$/, "");
	if (!host || !path.includes("/")) return undefined;
	return `${host}/${path}`.toLowerCase();
}

/** The repository's `owner/name`: the last two segments of its path. */
export function repositoryFullName(url: string): string | undefined {
	const key = repositoryKey(url);
	return key?.split("/").slice(-2).join("/");
}
