// Shows the session's name on the prompt, in the colour omp gives it, where omp draws itself
// natively in gibus: its composer there leaves out the status line that has them in a terminal.
//
// gibus lays it (by its role) on the composer's bottom border, and hides it while the composer is
// folded: the fold has the name.

const ROLE = "omp.widget.session-name";
// omp has no rename event, and names a session some time after its first message.
const POLL_MS = 2_000;

type Ctx = {
	hasUI?: boolean;
	setInterval: (run: () => void, ms: number) => unknown;
	ui: {
		setWidget: (key: string, content: (() => unknown) | undefined, options: { placement: "belowEditor" }) => void;
	};
};
type Pi = {
	on: (event: string, handler: (event: unknown, ctx: Ctx) => unknown) => void;
	getSessionName: () => string | undefined;
};

export default function sessionName(pi: Pi) {
	// omp marks the shells it spawns with OMPCODE=1: an omp started from one is not the pane's own.
	if (!process.env.GIBUS_PANE || process.env.OMPCODE === "1" || process.env.TERN_TSP === "0") return;
	let show: ((ctx: Ctx) => void) | undefined;
	let shown = "";

	pi.on("session_start", async (_event, ctx) => {
		if (!ctx.hasUI || show) return;
		const [{ jsx }, { renderBlock }, { currentTheme }] = await Promise.all([
			import("@oh-my-pi/pi-tui/jsx-runtime"),
			import("@oh-my-pi/pi-tui/term/render"),
			import("@oh-my-pi/pi-tui/theme/runtime"),
		]);
		// Extensions cannot ask for the colour: it is read off what omp's painter of the status line draws.
		const colorOf = (name: string): string | undefined => {
			const look = { title: name, pieces: [{ t: name, s: "sessionAccent" }] };
			const segment = jsx("seg", { role: "omp.status.session_name", term: look });
			const [row = ""] = renderBlock(segment, 200, { theme: currentTheme() }).rows;
			const rgb = /\x1b\[38;2;(\d+);(\d+);(\d+)m/.exec(row)?.slice(1);
			return rgb && `#${rgb.map((part) => Number(part).toString(16).padStart(2, "0")).join("")}`;
		};
		show = ({ ui }) => {
			const text = pi.getSessionName()?.replace(/\s+/g, " ").trim() ?? "";
			const color = text ? colorOf(text) : undefined;
			if (`${color} ${text}` === shown) return;
			shown = `${color} ${text}`;
			// `color` is gibus's own: a row has none.
			const label = () =>
				jsx("row", { role: ROLE, color, children: jsx("text", { text, wrap: "none", truncate: "end" }) });
			ui.setWidget("session-name", text ? label : undefined, { placement: "belowEditor" });
		};
		show(ctx);
		ctx.setInterval(() => show?.(ctx), POLL_MS);
	});
	// Another conversation starts without the widgets of the last.
	pi.on("session_switch", (_event, ctx) => {
		shown = "";
		show?.(ctx);
	});
}
