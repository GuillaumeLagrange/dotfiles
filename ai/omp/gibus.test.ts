// Run with: cd ai/omp && npm test

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { afterEach, assert, beforeEach, describe, it, vi } from "vitest";
import gibus from "./extensions/gibus.ts";

describe("gibus", () => {
	let dir: string;
	const said = () => {
		const log = path.join(dir, "log");
		return fs.existsSync(log) ? fs.readFileSync(log, "utf8").trim().split("\n") : [];
	};

	beforeEach(() => {
		dir = fs.mkdtempSync(path.join(os.tmpdir(), "omp-gibus-"));
		fs.writeFileSync(path.join(dir, "gibus"), `#!/bin/sh\necho "$@" >> ${dir}/log\n`, { mode: 0o755 });
		vi.stubEnv("PATH", `${dir}:${process.env.PATH}`);
		vi.stubEnv("GIBUS_PANE", "3");
		vi.stubEnv("OMPCODE", "");
	});
	afterEach(() => {
		vi.unstubAllEnvs();
		fs.rmSync(dir, { recursive: true });
	});

	/** An omp on a session whose file is `file`, as its events tell. */
	function omp() {
		const handlers = new Map<string, (event: unknown, ctx: object) => void>();
		gibus({ on: (event, handler) => void handlers.set(event, handler) });
		return (event: string, file: string, hasUI = true) =>
			handlers.get(event)?.({}, { hasUI, sessionManager: { getSessionFile: () => file } });
	}

	it("names the session once it has a file, and again when it changes", async () => {
		const [one, two] = ["one", "two"].map((name) => path.join(dir, `${name}.jsonl`));
		const tell = omp();
		tell("session_start", one);
		fs.writeFileSync(one, "");
		tell("message_end", one);
		await vi.waitFor(() => assert.deepEqual(said(), [`resume omp --resume=${one}`]));
		tell("agent_end", one);
		fs.writeFileSync(two, "");
		tell("session_switch", two);
		await vi.waitFor(() => assert.equal(said().at(-1), `resume omp --resume=${two}`));
		assert.lengthOf(said(), 2);
	});

	it("says nothing of an omp that is not the pane's own", async () => {
		const file = path.join(dir, "one.jsonl");
		fs.writeFileSync(file, "");
		omp()("session_start", file, false);
		vi.stubEnv("OMPCODE", "1");
		omp()("session_start", file);
		await new Promise((done) => setTimeout(done, 200));
		assert.isEmpty(said());
	});
});
