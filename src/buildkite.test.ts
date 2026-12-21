import { expect, test } from "bun:test";

import { commitStateOf } from "./buildkite.ts";

const build = (state: string, blocked = false) => ({
	number: 7,
	state,
	blocked,
	commit: "1111111111111111111111111111111111111111",
	web_url: "https://buildkite.com/acme/app/builds/7",
});

test.each([
	["scheduled", false, "pending", "Build #7 is scheduled"],
	["running", false, "pending", "Build #7 is running"],
	["passed", false, "success", "Build #7 passed"],
	["passed", true, "pending", "Build #7 is blocked"],
	["blocked", false, "pending", "Build #7 is blocked"],
	["failing", false, "failure", "Build #7 is failing"],
	["failed", false, "failure", "Build #7 failed"],
	["canceling", false, "error", "Build #7 was canceled"],
	["canceled", false, "error", "Build #7 was canceled"],
	["skipped", false, "skipped", "Build #7 was skipped"],
	["not_run", false, "skipped", "Build #7 was skipped"],
] as const)("%s (blocked: %p) is %s", (state, blocked, commitState, description) => {
	expect(commitStateOf(build(state, blocked))).toEqual({ state: commitState, description });
});
