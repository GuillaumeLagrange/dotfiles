// Spliced into the test copy's popups/Launcher.qml, whose `launcher` IpcHandler
// gains `state()`: `qs ipc call launcher state` prints the panel as JSON.
import QtQuick

QtObject {
    id: probe

    required property var panel

    // What a row's icon draws: "image", or "tile" for the glyph tile shown in
    // place of an icon the theme lacks or a file that fails to load.
    function icon(item: Item): string {
        for (const child of item.children) {
            if (child.missing !== undefined && child.resolved !== undefined && child.visible)
                return child.missing ? "tile" : "image";
            const found = probe.icon(child);
            if (found !== "")
                return found;
        }
        return "";
    }

    function json(): string {
        const panel = probe.panel;
        const svc = panel.svc;
        // None while the panel is closed.
        const list = panel.probeList;
        const rows = [];
        for (let i = 0; list && i < list.count; i++) {
            const row = list.itemAtIndex(i);
            if (row)
                rows.push({
                    id: row.modelData.id,
                    title: row.modelData.title,
                    icon: probe.icon(row)
                });
        }
        // Delegates drawn that the list no longer holds: rows left over from replaced results.
        let strays = 0;
        for (const child of list ? list.contentItem.children : [])
            if (child.visible && child.modelData !== undefined && list.itemAtIndex(child.index) !== child)
                strays++;
        // What the list shows: the index of its top row, and whether the cursor's row is
        // wholly inside the viewport.
        const top = list ? list.indexAt(1, list.contentY + 1) : -1;
        const at = list ? list.itemAtIndex(svc.cursorIndex) : null;
        const cursorVisible = at !== null && at.y >= list.contentY - 0.5 && at.y + at.height <= list.contentY + list.height + 0.5;
        return JSON.stringify({
            open: panel.visible,
            screen: panel.screen ? panel.screen.name : null,
            // Keys reach the panel: niri gives a layer surface focus a moment after it maps.
            focused: panel.focused,
            connected: svc.connected,
            mode: svc.mode,
            modes: svc.modes.map(m => m.mode),
            query: svc.query,
            // A locked mode's ask, whether the field masks what is typed, and what it holds.
            prompt: svc.prompt,
            masked: panel.probeMasked,
            field: panel.probeField,
            cursor: svc.cursor,
            rows: rows,
            top: top,
            cursorVisible: cursorVisible,
            strays: strays,
            status: svc.status,
            error: svc.error,
            // What the footer says: the error, the work an activation waits for, or the status.
            statusLine: panel.probeStatusLine,
            // The loading bar under the search row, shown once an answer is late.
            loading: panel.probeLoading,
            preview: svc.preview ? svc.preview.kind : null,
            menu: panel.menuOpen,
            menuActions: panel.menuActions.map(a => a.id)
        });
    }
}
