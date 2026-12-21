import { describe, expect, test } from "bun:test";

import { repositoryFullName, repositoryKey } from "./repository.ts";

describe("repositoryKey", () => {
	test.each([
		["https://gitea.example.com/acme/app.git", "gitea.example.com/acme/app"],
		["https://gitea.example.com/acme/app", "gitea.example.com/acme/app"],
		["https://ci:token@gitea.example.com/Acme/App.git", "gitea.example.com/acme/app"],
		["git@gitea.example.com:acme/app.git", "gitea.example.com/acme/app"],
		["gitea.example.com:acme/app", "gitea.example.com/acme/app"],
		["ssh://git@gitea.example.com:2222/acme/app.git", "gitea.example.com/acme/app"],
		["https://example.com/gitea/acme/app.git/", "example.com/gitea/acme/app"],
	])("%s", (url, key) => {
		expect(repositoryKey(url)).toBe(key);
	});

	test.each(["", "not a url", "https://gitea.example.com/", "git@gitea.example.com:app"])(
		"%p has no key",
		(url) => {
			expect(repositoryKey(url)).toBeUndefined();
		},
	);
});

describe("repositoryFullName", () => {
	test("is the last two segments of the path", () => {
		expect(repositoryFullName("https://example.com/gitea/acme/app.git")).toBe("acme/app");
		expect(repositoryFullName("git@gitea.example.com:acme/app.git")).toBe("acme/app");
	});
});
