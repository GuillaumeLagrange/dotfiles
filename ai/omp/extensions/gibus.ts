// Tells gibus which session this omp is on, for its pane to come back on it after a reboot
// (`gibus resume`: what runs in the pane once its session is opened again).

import { execFile } from "node:child_process";
import fs from "node:fs";

type Ctx = {
	hasUI?: boolean;
	sessionManager?: { getSessionFile?: () => string | undefined };
};
type Pi = { on: (event: string, handler: (event: unknown, ctx: Ctx) => void) => void };

export default function gibus(pi: Pi) {
	// omp marks the shells it spawns with OMPCODE=1: an omp started from one is not the pane's own.
	if (!process.env.GIBUS_PANE || process.env.OMPCODE === "1") return;
	let told: string | undefined;
	const tell = (_event: unknown, ctx: Ctx) => {
		const file = ctx.hasUI ? ctx.sessionManager?.getSessionFile?.() : undefined;
		// A session has no file until its first message.
		if (!file || file === told || !fs.existsSync(file)) return;
		told = file;
		execFile("gibus", ["resume", "omp", `--resume=${file}`], () => {});
	};
	for (const event of ["session_start", "session_switch", "message_end", "agent_end"]) pi.on(event, tell);
}
