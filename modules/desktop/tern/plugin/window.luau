--!strict
-- Bound in ../settings.json, as plugin.dotfiles.<id>.

local DIR = tern.getenv("TERN_CONFIG_DIR") or ""
local SESSION = if tern.fs.exists(DIR .. "/root") then string.match(DIR, "[^/]+$") else nil

-- `<session> | <tab>`, which niri's rules, the bar and tern-sessions find the window by.
tern.chrome.window_title(function(win)
	local tab = win.tab or ""
	return if SESSION then SESSION .. " | " .. tab else tab
end)

-- A plain terminal closes with its last tab.
if tern.getenv("TERN_THROWAWAY") then
	tern.on("tab_closed", function(_, cx)
		if #cx.session:tabs() == 0 then
			cx:command("quit")
		end
	end)
end

tern.command({
	id = "sessions",
	title = "Go to session…",
	icon = "folder",
	run = function(cx)
		tern.process.run({ "@launcher@", "sessions" }, function(result, done)
			if result.status ~= 0 and done then
				done:toast("error", "The launcher did not open", result.stderr)
			end
		end)
	end,
})

local function current_tab(cx)
	local pane = cx.session:focused()
	local tab = pane and cx.session:tab_of(pane)
	return pane, tab
end

tern.command({
	id = "name_tab",
	title = "Name tab after its directory",
	icon = "folder",
	run = function(cx)
		local pane, tab = current_tab(cx)
		local info = pane and cx.session:pane(pane)
		if not (tab and info and info.cwd ~= "") then
			return
		end
		tern.process.run({ "@muxName@", info.cwd }, function(result, done)
			if result.status == 0 and done then
				done.layout:name_tab(tab, (string.gsub(result.stdout, "%s+$", "")))
			end
		end)
	end,
})

tern.command({
	id = "break_pane",
	title = "Move pane to a new tab",
	icon = "terminal",
	run = function(cx)
		local pane = cx.session:focused()
		if pane then
			cx.layout:move_to_new_tab(pane)
		end
	end,
})

tern.command({
	id = "close_other_panes",
	title = "Close the tab's other panes",
	icon = "terminal",
	run = function(cx)
		local pane, tab = current_tab(cx)
		for _, other in cx.session:panes() do
			if other.pane ~= pane and other.tab == tab then
				cx.layout:close(other.pane)
			end
		end
	end,
})

tern.command({
	id = "close_other_tabs",
	title = "Close the other tabs",
	icon = "terminal",
	run = function(cx)
		local _, tab = current_tab(cx)
		for _, other in cx.session:panes() do
			if tab and other.tab and other.tab ~= tab then
				cx.layout:close(other.pane)
			end
		end
	end,
})

tern.command({
	id = "urls",
	title = "Open a URL of this pane…",
	icon = "globe",
	run = function(cx)
		local pane = cx.session:focused()
		local text = pane and cx.session:read(pane, { as = "text", lines = 2000, max_chars = 64000 })
		local items, seen = {}, {}
		for url in string.gmatch(if type(text) == "string" then text else "", "https?://[%w%-%._~:/%?#%[%]@!%$&'%(%)%*%+,;=%%]+") do
			url = string.gsub(url, "[%.,;:%)%]']+$", "")
			if not seen[url] then
				seen[url] = true
				table.insert(items, 1, { label = url })
			end
		end
		if #items == 0 then
			cx:toast("info", "No URL in this pane")
			return
		end
		cx:pick({ items = items, placeholder = "Open…", icon = "globe", action = "open" }):next(function(item, _, done)
			if item then
				tern.process.run({ "@xdgOpen@", item.label }, function() end)
			end
		end)
	end,
})
