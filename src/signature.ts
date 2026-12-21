import { timingSafeEqual } from "node:crypto";

/** How old a signed Buildkite delivery may be before it counts as a replay. */
const MAX_SIGNATURE_AGE_SECONDS = 5 * 60;

function hmacSha256Hex(key: string, message: string): string {
	return new Bun.CryptoHasher("sha256", key).update(message).digest("hex");
}

function safeEqual(a: string, b: string): boolean {
	const left = Buffer.from(a);
	const right = Buffer.from(b);
	return left.length === right.length && timingSafeEqual(left, right);
}

/**
 * Gitea signs the raw body with the webhook's secret: HMAC-SHA256, hex encoded.
 * Forgejo sends the same signature under its own header name too.
 */
export function verifyGiteaSignature(headers: Headers, body: string, secret: string): boolean {
	const signature = headers.get("x-gitea-signature") ?? headers.get("x-forgejo-signature");
	return signature !== null && safeEqual(hmacSha256Hex(secret, body), signature.toLowerCase());
}

/**
 * Buildkite sends the webhook's token either as is (`X-Buildkite-Token`) or as the key of
 * an HMAC-SHA256 of `<timestamp>.<body>` (`X-Buildkite-Signature: timestamp=…,signature=…`).
 * A signature older than five minutes is refused, so a captured delivery can't be replayed.
 */
export function verifyBuildkiteDelivery(
	headers: Headers,
	body: string,
	token: string,
	now = Date.now(),
): boolean {
	const signature = headers.get("x-buildkite-signature");
	if (signature !== null) {
		const fields = new Map(
			signature.split(",").map((field) => {
				const [name = "", ...value] = field.trim().split("=");
				return [name, value.join("=")] as const;
			}),
		);
		const timestamp = fields.get("timestamp") ?? "";
		const expected = fields.get("signature") ?? "";
		if (!/^\d+$/.test(timestamp)) return false;
		if (Math.abs(now / 1000 - Number(timestamp)) > MAX_SIGNATURE_AGE_SECONDS) return false;
		return safeEqual(hmacSha256Hex(token, `${timestamp}.${body}`), expected);
	}
	const plain = headers.get("x-buildkite-token");
	return plain !== null && safeEqual(plain, token);
}
