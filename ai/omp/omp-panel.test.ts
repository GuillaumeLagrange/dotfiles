// Run with: cd ai/omp && npm test

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { afterEach, assert, beforeEach, describe, it, vi } from "vitest";
import ompPanel, { type PaneFile } from "./extensions/omp-panel.ts";

type Handler = (event: unknown, ctx: unknown) => void;

let dir: string;
const ctx = { hasUI: true, cwd: "/tmp/project", sessionManager: { getSessionFile: () => "/tmp/project/sess-1.jsonl" } };

function load(env: Record<string, string> = {}) {
	Object.assign(process.env, { ZELLIJ_SESSION_NAME: "work", ZELLIJ_PANE_ID: "3", ...env });
	const handlers = new Map<string, Handler>();
	ompPanel({ on: (event, handler) => handlers.set(event, handler as Handler) });
	return (event: string, payload: unknown = {}, context: unknown = ctx) => handlers.get(event)?.(payload, context);
}

function read(): PaneFile | undefined {
	const file = path.join(dir, "work", "3.json");
	return fs.existsSync(file) ? JSON.parse(fs.readFileSync(file, "utf8")) : undefined;
}

const assistant = (text: string, extra: Record<string, unknown> = {}) => ({
	role: "assistant",
	content: [
		{ type: "thinking", thinking: "hidden" },
		{ type: "text", text },
	],
	...extra,
});

beforeEach(() => {
	vi.useFakeTimers();
	delete process.env.GIBUS_PANE;
	dir = fs.mkdtempSync(path.join(os.tmpdir(), "omp-panel-test-"));
	process.env.OMP_PANEL_DIR = dir;
	delete process.env.OMPCODE;
});

afterEach(() => {
	vi.useRealTimers();
	fs.rmSync(dir, { recursive: true, force: true });
});

describe("omp-panel extension", () => {
	it("goes working, then idle only once the debounce settles, and records the reply", () => {
		const emit = load();
		emit("session_start");
		assert.equal(read()?.state, "idle");
		assert.equal(read()?.finished_at, null, "a fresh session has nothing to review");

		emit("agent_start");
		assert.equal(read()?.state, "working");
		emit("message_end", { message: { role: "user", content: "hi" } });
		emit("message_end", { message: assistant("partial answer") });
		assert.equal(read()?.last_message, "partial answer");

		emit("agent_end", { messages: [assistant("final answer")] });
		assert.equal(read()?.state, "working", "idle is debounced");
		vi.advanceTimersByTime(250);
		const file = read();
		assert.equal(file?.state, "idle");
		assert.equal(file?.last_message, "final answer");
		assert.isNumber(file?.finished_at);
		assert.equal(file?.cwd, "/tmp/project");
		assert.equal(file?.session_file, "/tmp/project/sess-1.jsonl");
	});

	it("a new turn inside the debounce cancels the pending idle", () => {
		const emit = load();
		emit("agent_start");
		emit("agent_end", { messages: [] });
		emit("agent_start");
		vi.advanceTimersByTime(1000);
		assert.equal(read()?.state, "working");
		assert.equal(read()?.finished_at, null);
	});

	it("blocks on a tool approval and on ask, with the reason, until resolved", () => {
		const emit = load();
		emit("agent_start");
		emit("tool_approval_requested", { toolName: "bash", reason: "rm -rf build" });
		assert.equal(read()?.state, "blocked");
		assert.equal(read()?.blocked_reason, "rm -rf build");
		emit("tool_approval_resolved");
		assert.equal(read()?.state, "working");
		assert.equal(read()?.blocked_reason, null);

		emit("tool_execution_start", { toolName: "ask", args: { questions: [{ question: "Ship it?" }] } });
		assert.equal(read()?.state, "blocked");
		assert.equal(read()?.blocked_reason, "Ship it?");
		emit("tool_execution_start", { toolName: "bash", args: {} });
		emit("tool_execution_end", { toolName: "ask" });
		assert.equal(read()?.state, "working");
	});

	it("shows the running tool while working, the last started of parallel calls first", () => {
		const emit = load();
		emit("agent_start");
		emit("tool_execution_start", { toolCallId: "a", toolName: "bash", args: { command: "cargo test\n--all" } });
		assert.equal(read()?.activity, "bash cargo test");
		emit("tool_execution_start", { toolCallId: "b", toolName: "read", args: { path: "x", i: "Reading config" } });
		assert.equal(read()?.activity, "Reading config", "the model's intent over the arguments");
		emit("tool_execution_end", { toolCallId: "b", toolName: "read" });
		assert.equal(read()?.activity, "bash cargo test", "back to the call still running");
		emit("agent_end", { messages: [] });
		vi.advanceTimersByTime(250);
		assert.equal(read()?.activity, null);
	});

	it("records when the state last changed, and the model and context in use", () => {
		const emit = load();
		const live = { ...ctx, models: { current: () => ({ id: "opus" }) }, getContextUsage: () => ({ percent: 42 }) };
		emit("session_start", {}, live);
		const idleSince = read()?.state_since;
		vi.advanceTimersByTime(1000);
		emit("agent_start", {}, live);
		const workingSince = read()?.state_since;
		assert.isAbove(workingSince ?? 0, idleSince ?? 0);
		emit("message_end", { message: assistant("partial") }, live);
		assert.equal(read()?.state_since, workingSince, "staying in a state keeps its start");
		assert.equal(read()?.model, "opus");
		assert.equal(read()?.context_percent, 42);
	});

	it("holds a retryable provider error as working, then blocks once the grace runs out", () => {
		const emit = load();
		emit("agent_start");
		emit("agent_end", { messages: [assistant("", { stopReason: "error", errorMessage: "429 rate limit" })] });
		assert.equal(read()?.state, "working");
		vi.advanceTimersByTime(2500);
		assert.equal(read()?.state, "blocked");
		assert.equal(read()?.blocked_reason, "429 rate limit");

		emit("agent_start");
		assert.equal(read()?.state, "working", "the retry starting clears the failure");
	});

	it("a non-retryable error settles to idle", () => {
		const emit = load();
		emit("agent_start");
		emit("agent_end", { messages: [assistant("", { stopReason: "error", errorMessage: "invalid api key" })] });
		vi.advanceTimersByTime(250);
		assert.equal(read()?.state, "idle");
	});

	it("an end that will continue, or a duplicate end, does not settle", () => {
		const emit = load();
		emit("agent_start");
		emit("agent_end", { willContinue: true, messages: [] });
		vi.advanceTimersByTime(1000);
		assert.equal(read()?.state, "working");

		emit("agent_end", { messages: [assistant("", { stopReason: "error", errorMessage: "overloaded" })] });
		emit("agent_end", { messages: [] });
		assert.equal(read()?.state, "working", "the duplicate must not cancel the retry hold");
	});

	it("removes its file on shutdown", () => {
		const emit = load();
		emit("session_start");
		assert.isDefined(read());
		emit("session_shutdown");
		assert.isUndefined(read());
	});

	it("stays silent without a UI, outside zellij, and in a nested omp", () => {
		load()("session_start", {}, { hasUI: false });
		assert.isUndefined(read());

		load({ OMPCODE: "1" })("session_start");
		assert.isUndefined(read());

		delete process.env.OMPCODE;
		load({ ZELLIJ_PANE_ID: "" })("session_start");
		assert.isUndefined(read());
	});

	it("tells gibus instead in one of its panes, the last state last", async () => {
		vi.useRealTimers();
		// Slow for the first: what comes meanwhile waits for it.
		const log = path.join(dir, "log");
		const script = `#!/bin/sh\n[ -e ${log} ] || sleep 0.2\necho "$*" >> ${log}\n`;
		fs.writeFileSync(path.join(dir, "gibus"), script, { mode: 0o755 });
		vi.stubEnv("PATH", `${dir}:${process.env.PATH}`);
		const emit = load({ GIBUS_PANE: "7" });
		emit("agent_start");
		emit("tool_execution_start", { toolCallId: "a", toolName: "bash", args: { i: "Running tests" } });
		emit("tool_execution_start", { toolName: "ask", args: { questions: [{ question: "Ship\n it?" }] } });
		const said = () => (fs.existsSync(log) ? fs.readFileSync(log, "utf8").trim().split("\n") : []);
		await vi.waitFor(() => assert.deepEqual(said(), ["agent working", "agent blocked Ship it?"]));
		emit("session_shutdown");
		await vi.waitFor(() => assert.equal(said().at(-1), "agent off"));
		assert.isUndefined(read());
		vi.unstubAllEnvs();
	});
});
