import { serve } from "./app.ts";
import { type Config, readConfig } from "./config.ts";

let config: Config;
try {
	config = readConfig(process.env);
} catch (error) {
	console.error((error as Error).message);
	process.exit(1);
}

const server = serve(config);
console.log(`gitea-buildkite-bridge listening on ${server.url.href}`);

// Finish the deliveries in flight before exiting, so a restart drops none.
process.on("SIGTERM", () => {
	void server.stop().then(() => process.exit(0));
});
