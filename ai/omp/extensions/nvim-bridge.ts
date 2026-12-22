// Lets an editor push text into this session's composer over a unix socket.
//
// Every interactive session listens on ~/.omp/run/nvim-bridge/<pid>.sock and
// writes a <pid>.json descriptor next to it, carrying the cwd so a client can
// pick the session for its project, and the session's title and accent (the
// colour omp tints its prompt with) so a picker can show them. Protocol is
// newline-delimited JSON:
//
//   {"op":"send","text":"..."} -> paste into the composer, no submit
//   {"op":"submit"}            -> submit whatever the composer holds
//   {"op":"release"}           -> replay the keys held since startup
//
// An omp nvim spawns to receive text gets OMP_NVIM_BRIDGE_HOLD: keys typed
// before that text lands are held, then replayed after it, so they neither
// split it nor submit without it.

import { spawn } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";

// Overridable so tests stay out of the real session registry.
const RUN_DIR = process.env.OMP_NVIM_BRIDGE_DIR ?? path.join(os.homedir(), ".omp", "run", "nvim-bridge");

type InputResult = { consume?: boolean; data?: string } | undefined;
type Ui = {
	pasteToEditor: (text: string) => unknown;
	getEditorText: () => unknown;
	setEditorText: (text: string) => unknown;
	onTerminalInput: (handler: (data: string) => InputResult) => () => void;
};
type Ctx = {
	hasUI: boolean;
	cwd: string;
	ui: Ui;
};
type Pi = {
	on: (event: string, handler: (event: unknown, ctx: Ctx) => void) => void;
	sendUserMessage: (text: string) => unknown;
	getSessionName: () => string | undefined;
	logger?: { error?: (message: string) => void };
	pi: {
		theme: { sessionAccentInputs: unknown };
		getSessionAccentHex: (name: string, inputs: unknown) => string | undefined;
	};
};

// omp has no rename event: poll the title, which is cheap, and rewrite on change.
const DESCRIPTOR_POLL_MS = 2_000;

// Env comes from the shell that launched omp.
const TERN_PANE = process.env.ZELLIJ ? undefined : process.env.TERN_PANE;

/** The Tern session omp runs in: tern-sessions names its settings directory after it. */
function ternSession(): string | null {
	const dir = process.env.TERN_CONFIG_DIR;
	return TERN_PANE && dir && fs.existsSync(path.join(dir, "root")) ? path.basename(dir) : null;
}

function focusPane(): void {
	const session = process.env.ZELLIJ_SESSION_NAME;
	const pane = process.env.ZELLIJ_PANE_ID;
	let argv: string[];
	if (TERN_PANE) argv = ["tern", "focus", TERN_PANE];
	else if (session && pane) argv = ["zellij", "-s", session, "action", "focus-pane-id", pane];
	else return;
	const proc = spawn(argv[0], argv.slice(1), { stdio: "ignore", detached: true });
	proc.on("error", () => {});
	proc.unref();
}

// Releases on its own if nvim never says so, e.g. it quit while omp started.
const HOLD_MS = 10_000;

// Replies to the terminal queries omp sends at startup: DCS, OSC, APC, and CSI
// private reports. Keys never start like that.
const TERMINAL_REPLY = /^\x1b(P|\]|_|\[\?)/;

/** Hold what is typed from now on, until the returned function stops it. */
function holdInput(ui: Ui): (replay: boolean) => Promise<void> {
	let held = "";
	const stop = ui.onTerminalInput((data) => {
		if (TERMINAL_REPLY.test(data)) return undefined;
		held += data;
		return { consume: true };
	});
	// omp reads the terminal before extensions start: what was typed in the
	// pane until now already sits in the composer.
	const early = (async () => {
		const text = String((await ui.getEditorText()) ?? "");
		if (text) await ui.setEditorText("");
		return text;
	})().catch(() => "");
	let released = false;
	const release = async (replay: boolean) => {
		if (released) return;
		released = true;
		clearTimeout(timer);
		stop();
		const typed = await early;
		if (!replay) return;
		if (typed) await ui.pasteToEditor(typed);
		// Back through omp's own stdin handling, now that nothing holds it.
		if (held) process.stdin.emit("data", held);
	};
	const timer = setTimeout(() => release(true).catch(() => {}), HOLD_MS);
	return release;
}

export default function nvimBridge(pi: Pi) {
	let server: net.Server | undefined;
	let poll: NodeJS.Timeout | undefined;
	let release = async (_replay: boolean) => {};
	const sockPath = path.join(RUN_DIR, `${process.pid}.sock`);
	const metaPath = path.join(RUN_DIR, `${process.pid}.json`);

	/** The prompt's colour as omp draws it: none until the session has a title. */
	function accent(title: string | undefined): string | null {
		if (!title) return null;
		try {
			return pi.pi.getSessionAccentHex(title, pi.pi.theme.sessionAccentInputs) ?? null;
		} catch {
			return null;
		}
	}

	let written = "";
	function writeDescriptor(ctx: Ctx): void {
		const title = pi.getSessionName() || undefined;
		const json = JSON.stringify({
			pid: process.pid,
			cwd: ctx.cwd,
			socket: sockPath,
			// Shown in nvim's session picker, which groups by session.
			zellij: process.env.ZELLIJ_SESSION_NAME ?? null,
			tern: ternSession(),
			// Lets nvim show or hide this omp's pane next to its own.
			pane: TERN_PANE ?? process.env.ZELLIJ_PANE_ID ?? null,
			title: title ?? null,
			accent: accent(title),
		});
		if (json === written) return;
		written = json;
		fs.writeFileSync(metaPath, json);
	}

	async function dispatch(ctx: Ctx, line: string): Promise<string> {
		const msg: unknown = JSON.parse(line);
		const op = msg && typeof msg === "object" && "op" in msg ? msg.op : undefined;
		const text = msg && typeof msg === "object" && "text" in msg ? String(msg.text) : "";
		if (op === "send") {
			// Don't glue the payload onto whatever the user was typing: break the
			// line first, unless the composer already sits on a fresh one.
			const composer = String((await ctx.ui.getEditorText()) ?? "");
			const currentLine = composer.slice(composer.lastIndexOf("\n") + 1);
			await ctx.ui.pasteToEditor(currentLine === "" ? text : `\n${text}`);
			focusPane();
		} else if (op === "submit") {
			const pending = String((await ctx.ui.getEditorText()) ?? "").trim();
			if (pending) {
				await ctx.ui.setEditorText("");
				await pi.sendUserMessage(pending);
			}
		} else if (op === "release") {
			await release(true);
		} else {
			return JSON.stringify({ ok: false, error: `unknown op: ${String(op)}` });
		}
		return JSON.stringify({ ok: true });
	}

	pi.on("session_start", (_event, ctx) => {
		// Only a session with a live composer has anywhere to put the text.
		if (!ctx.hasUI || server) return;
		if (process.env.OMP_NVIM_BRIDGE_HOLD) {
			// Not for the tools' subprocesses, nor a later omp they start.
			delete process.env.OMP_NVIM_BRIDGE_HOLD;
			release = holdInput(ctx.ui);
		}
		fs.mkdirSync(RUN_DIR, { recursive: true });
		fs.rmSync(sockPath, { force: true });

		// One queue for the whole server: nvim opens a connection per op, and a
		// `send` must finish pasting before the `submit` behind it reads the
		// composer.
		let queue = Promise.resolve();
		server = net.createServer((sock) => {
			sock.on("error", () => {});
			let buf = "";
			sock.on("data", (chunk: Buffer) => {
				buf += chunk.toString("utf8");
				const lines = buf.split("\n");
				buf = lines.pop() ?? "";
				for (const line of lines) {
					if (!line.trim()) continue;
					// A throw escaping here is a fatal uncaughtException: socket
					// callbacks run outside extension dispatch.
					queue = queue
						.then(() => dispatch(ctx, line))
						.catch((err: unknown) => JSON.stringify({ ok: false, error: String(err) }))
						.then((reply) => {
							sock.write(`${reply}\n`);
						})
						.catch(() => {});
				}
			});
		});
		server.on("error", (err) => pi.logger?.error?.(`nvim-bridge: ${err.message}`));
		server.listen(sockPath, () => {
			writeDescriptor(ctx);
			poll = setInterval(() => {
				try {
					writeDescriptor(ctx);
				} catch (err) {
					pi.logger?.error?.(`nvim-bridge: ${String(err)}`);
				}
			}, DESCRIPTOR_POLL_MS);
			poll.unref();
		});
		server.unref();
	});

	pi.on("session_shutdown", () => {
		release(false).catch(() => {});
		server?.close();
		server = undefined;
		clearInterval(poll);
		poll = undefined;
		written = "";
		fs.rmSync(sockPath, { force: true });
		fs.rmSync(metaPath, { force: true });
	});
}
