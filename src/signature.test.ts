import { describe, expect, test } from "bun:test";

import { verifyBuildkiteDelivery, verifyGiteaSignature } from "./signature.ts";

const hmac = (key: string, message: string) =>
	new Bun.CryptoHasher("sha256", key).update(message).digest("hex");

const body = JSON.stringify({ ref: "refs/heads/main" });

describe("verifyGiteaSignature", () => {
	test("accepts Gitea's signature of the body", () => {
		const headers = new Headers({ "X-Gitea-Signature": hmac("secret", body) });
		expect(verifyGiteaSignature(headers, body, "secret")).toBe(true);
	});

	test("accepts Forgejo's header", () => {
		const headers = new Headers({ "X-Forgejo-Signature": hmac("secret", body) });
		expect(verifyGiteaSignature(headers, body, "secret")).toBe(true);
	});

	test("refuses another secret, another body or no signature", () => {
		const headers = new Headers({ "X-Gitea-Signature": hmac("secret", body) });
		expect(verifyGiteaSignature(headers, body, "other")).toBe(false);
		expect(verifyGiteaSignature(headers, `${body} `, "secret")).toBe(false);
		expect(verifyGiteaSignature(new Headers(), body, "secret")).toBe(false);
	});
});

describe("verifyBuildkiteDelivery", () => {
	const now = 1_766_300_000_000;
	const timestamp = String(now / 1000);
	const signed = (token: string, at = timestamp) =>
		new Headers({
			"X-Buildkite-Signature": `timestamp=${at},signature=${hmac(token, `${at}.${body}`)}`,
		});

	test("accepts a fresh signature", () => {
		expect(verifyBuildkiteDelivery(signed("token"), body, "token", now)).toBe(true);
	});

	test("refuses a signature with another token or of another body", () => {
		expect(verifyBuildkiteDelivery(signed("other"), body, "token", now)).toBe(false);
		expect(verifyBuildkiteDelivery(signed("token"), `${body} `, "token", now)).toBe(false);
	});

	test("refuses a signature older than five minutes", () => {
		const stale = String(now / 1000 - 301);
		expect(verifyBuildkiteDelivery(signed("token", stale), body, "token", now)).toBe(false);
	});

	test("accepts the plain token, and only that one", () => {
		const headers = (token: string) => new Headers({ "X-Buildkite-Token": token });
		expect(verifyBuildkiteDelivery(headers("token"), body, "token", now)).toBe(true);
		expect(verifyBuildkiteDelivery(headers("other"), body, "token", now)).toBe(false);
		expect(verifyBuildkiteDelivery(new Headers(), body, "token", now)).toBe(false);
	});
});
