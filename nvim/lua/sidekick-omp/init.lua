-- Sidekick session backend for omp TUIs running in Tern or zellij panes.
--
-- The `nvim-bridge` omp extension (dotfiles/ai/omp/extensions) makes every
-- interactive omp session listen on a unix socket and drop a `<pid>.json`
-- descriptor in ~/.omp/run/nvim-bridge. This backend lists those sessions so
-- `<leader>aa` can attach to an omp already running in another pane, and
-- `<leader>at` pushes text into its composer. `M.toggle` shows or hides the
-- attached omp's pane: hiding makes nvim's pane fullscreen. Sidekick's picker
-- lists this session's omps first, then the others grouped by
-- session, each with its title in its prompt's colour.
--
-- It is also sidekick's backend for new sessions: starting one opens a
-- pane running omp and attaches to it once its descriptor shows up.

-- Overridable so tests stay out of the real session registry.
local RUN_DIR = vim.env.OMP_NVIM_BRIDGE_DIR or vim.fs.normalize('~/.omp/run/nvim-bridge')

---@class sidekick.omp.Descriptor
---@field pid integer
---@field cwd string
---@field socket string
---@field zellij? string zellij session the omp runs in
---@field tern? string Tern session the omp runs in
---@field pane? string pane id the omp runs in
---@field title? string omp's session title
---@field accent? string hex colour omp tints its prompt with

---@class sidekick.cli.omp: sidekick.cli.Session
---@field omp_pid? integer
---@field omp_socket? string
---@field omp_pane? string
---@field omp_mux? 'tern'|'zellij'
---@field omp_title? string
---@field omp_accent? string
---@field spawning? boolean pane requested, omp not registered yet
---@field queue? table[] ops issued while spawning
local M = {}
M.__index = M

-- The multiplexer nvim runs in, its pane there and its session's name.
local TERN = vim.env.TERN_PANE ~= nil and vim.env.ZELLIJ == nil
local MUX = TERN and 'tern' or 'zellij'
local PANE = TERN and vim.env.TERN_PANE or vim.env.ZELLIJ_PANE_ID
local SESSION = vim.env.ZELLIJ_SESSION_NAME
if TERN then
  SESSION = vim.uv.fs_stat((vim.env.TERN_CONFIG_DIR or '') .. '/root') and vim.fs.basename(vim.env.TERN_CONFIG_DIR) or nil
end
M.priority = 50

---@return sidekick.omp.Descriptor[]
local function descriptors()
  local ret = {} ---@type sidekick.omp.Descriptor[]
  for name, kind in vim.fs.dir(RUN_DIR) do
    if kind == 'file' and name:match('%.json$') then
      local path = RUN_DIR .. '/' .. name
      local ok, info = pcall(function()
        -- `zellij` is null outside zellij; vim.NIL would crash sidekick's picker
        return vim.json.decode(table.concat(vim.fn.readfile(path), '\n'), { luanil = { object = true } })
      end)
      if ok and info.pid and vim.api.nvim_get_proc(info.pid) then
        ret[#ret + 1] = info
      else
        -- session died without cleaning up after itself
        vim.fn.delete(path)
      end
    end
  end
  return ret
end

---@param socket string
---@param msg table
---@param cb? fun()
local function request(socket, msg, cb)
  local pipe = vim.uv.new_pipe(false)
  if not pipe then
    return
  end
  pipe:connect(socket, function(err)
    if err then
      pipe:close()
      return
    end
    pipe:write(vim.json.encode(msg) .. '\n', function()
      pipe:close()
      if cb then
        vim.schedule(cb)
      end
    end)
  end)
end

--- Send `msgs` one after the other, each once the previous one is written.
---@param socket string
---@param msgs table[]
local function request_all(socket, msgs)
  if #msgs == 0 then
    return
  end
  request(socket, msgs[1], function()
    request_all(socket, vim.list_slice(msgs, 2))
  end)
end

function M:init()
  -- Never opened in an nvim terminal: the TUI lives in its own pane.
  self.external = true
end

function M:is_running()
  return self.spawning or (self.omp_pid ~= nil and vim.api.nvim_get_proc(self.omp_pid) ~= nil)
end

---@param msg table
function M:request(msg)
  if self.spawning then
    table.insert(self.queue, msg)
  elseif self.omp_socket then
    request(self.omp_socket, msg)
  end
end

function M:send(text)
  self:request({ op = 'send', text = text })
end

function M:submit()
  self:request({ op = 'submit' })
end

---@param info sidekick.omp.Descriptor
---@return sidekick.cli.session.State
local function state_of(info)
  return {
    id = 'omp: ' .. info.pid,
    cwd = info.cwd,
    tool = 'omp',
    pids = { info.pid },
    omp_pid = info.pid,
    omp_socket = info.socket,
    omp_pane = info.pane,
    omp_title = info.title,
    omp_accent = info.accent,
    omp_mux = info.tern and 'tern' or info.zellij and 'zellij' or nil,
    mux_session = info.tern or info.zellij,
  }
end

function M.sessions()
  return vim.tbl_map(state_of, descriptors())
end

--- Picker order: the omps of `here` (a session name) first, then the
--- entry that starts a new one, then every other session's omps
--- together, sessions by name, then those outside any. Stable otherwise.
---@param states sidekick.cli.State[]
---@param here? string
---@return sidekick.cli.State[]
function M.order(states, here)
  local function key(state, i)
    local s = state.session
    local zellij = s and s.mux_session
    local rank = not s and 1 or (here and zellij == here) and 0 or zellij and 2 or 3
    return { rank, zellij or '', i }
  end
  local keyed = {}
  for i, state in ipairs(states) do
    keyed[i] = { state = state, key = key(state, i) }
  end
  table.sort(keyed, function(a, b)
    for k = 1, 3 do
      if a.key[k] ~= b.key[k] then
        return a.key[k] < b.key[k]
      end
    end
    return false
  end)
  return vim.tbl_map(function(k)
    return k.state
  end, keyed)
end

--- Sidekick's picker row, with an omp's title in its prompt's colour and the
--- session it runs in.
---@param state sidekick.cli.State
---@param picker? snacks.Picker
---@param fallback fun(state: sidekick.cli.State, picker?: snacks.Picker): snacks.picker.Highlight[]
local function format(state, picker, fallback)
  local s = state.session
  if not (s and s.backend == 'omp' and s.omp_pid) then
    return fallback(state, picker)
  end
  local icons = require('sidekick.config').ui.icons
  local status = state.attached and 'attached' or 'started'
  local status_hl = 'SidekickCli' .. status:gsub('^%l', string.upper)
  local ret = {} ---@type snacks.picker.Highlight[]
  if picker then
    local idx = tostring(state.idx)
    ret[#ret + 1] = { (' '):rep(#tostring(picker:count()) - #idx) .. idx .. '.', 'SnacksPickerIdx' }
    ret[#ret + 1] = { ' ' }
  end
  ret[#ret + 1] = { icons[status], status_hl }
  ret[#ret + 1] = { ' ' }

  local title_hl = nil ---@type string?
  if s.omp_accent then
    title_hl = 'SidekickOmpAccent' .. s.omp_accent:gsub('#', '')
    vim.api.nvim_set_hl(0, title_hl, { fg = s.omp_accent })
  end
  ret[#ret + 1] = { '▌', title_hl or 'NonText' }
  ret[#ret + 1] = { ' ' }
  local width = 40
  local title = s.omp_title or 'omp'
  if vim.api.nvim_strwidth(title) > width then
    title = vim.fn.strcharpart(title, 0, width - 1) .. '…'
  end
  ret[#ret + 1] = { title, title_hl }
  ret[#ret + 1] = { (' '):rep(width + 2 - vim.api.nvim_strwidth(title)) }

  local session = ('[%s]'):format(s.mux_session or 'no session')
  ret[#ret + 1] = { session, s.mux_session == SESSION and 'Special' or 'Comment' }
  ret[#ret + 1] = { ' ' }
  if picker then
    local item = setmetatable({}, state) --[[@as snacks.picker.Item]]
    item.file = s.cwd
    item.dir = true
    vim.list_extend(ret, require('snacks').picker.format.filename(item, picker))
  else
    ret[#ret + 1] = { vim.fn.fnamemodify(s.cwd, ':p:~'), 'Directory' }
  end
  return ret
end

---@param args string[]
---@return string? stdout
local function mux(args)
  local cmd = TERN and { 'tern' } or { 'zellij', 'action' }
  local out = vim.system(vim.list_extend(cmd, args), { text = true }):wait()
  if out.code ~= 0 then
    vim.notify(('%s %s: %s'):format(MUX, args[1], vim.trim(out.stderr or '')), vim.log.levels.WARN)
    return nil
  end
  return out.stdout
end

--- Every pane of nvim's session by id: its tab, and whether one fills that tab.
---@return table<string, {tab: integer, fullscreen: boolean}>?
local function panes()
  local out = mux(TERN and { 'ls', '--json' } or { 'list-panes', '--json', '--state', '--tab' })
  if not out then
    return nil
  end
  local ret = {}
  if not TERN then
    for _, pane in ipairs(vim.json.decode(out)) do
      if not pane.is_plugin then
        ret[tostring(pane.id)] = { tab = pane.tab_id, fullscreen = pane.is_fullscreen }
      end
    end
    return ret
  end
  for _, session in ipairs(vim.json.decode(out).sessions) do
    for _, tab in ipairs(session.tabs) do
      for _, block in ipairs(tab.blocks) do
        ret[('%d'):format(block.id)] = { tab = tab.id, fullscreen = tab.zoomed }
      end
    end
  end
  return ret
end

--- Toggles fullscreen on the focused pane. Tern has no command for it: its zoom bind does
--- it (modules/desktop/tern/settings.json).
local function toggle_fullscreen()
  mux(TERN and { 'ctl', 'key', 'Alt+f' } or { 'toggle-fullscreen' })
end

--- Show this omp's pane next to nvim's, or hide it behind a fullscreen nvim.
---@param show? boolean nil toggles
function M:toggle_pane(show)
  if self.spawning then
    return
  end
  if not (PANE and self.omp_pane and self.omp_mux == MUX and self.mux_session == SESSION) then
    vim.notify(('omp %d has no pane in this session'):format(self.omp_pid), vim.log.levels.WARN)
    return
  end
  local all = panes()
  if not all then
    return
  end
  local nvim, omp = all[PANE], all[self.omp_pane]
  if not (nvim and omp) then
    vim.notify(('omp %d: pane %s is gone'):format(self.omp_pid, self.omp_pane), vim.log.levels.WARN)
    return
  end
  local shown = omp.tab == nvim.tab and not nvim.fullscreen
  if show == nil then
    show = not shown
  end
  if show then
    -- Focusing another pane would carry the fullscreen over to it.
    if nvim.fullscreen then
      toggle_fullscreen()
    end
    mux(TERN and { 'focus', self.omp_pane } or { 'focus-pane-id', 'terminal_' .. self.omp_pane })
  elseif shown then
    -- The keymap ran in nvim, so its pane has the focus this acts on.
    toggle_fullscreen()
  end
end

--- Attach to an omp (or start one), then show its pane, or toggle it once attached.
function M.toggle()
  require('sidekick.cli.state').with(function(state, attached)
    local session = state.session
    if session and session.backend == 'omp' then
      session:toggle_pane(attached or nil)
    end
  end, { attach = true })
end

--- The new omp needs a few seconds of startup before it registers. Poll for it,
--- then swap it in for the placeholder session, replay what was sent meanwhile,
--- and let the keys it held since startup through after that.
---@param placeholder sidekick.cli.omp
---@param known table<integer, boolean> pids registered before the pane opened
local function attach_when_up(placeholder, known)
  local Session = require('sidekick.cli.session')
  local waited = 0
  local timer = assert(vim.uv.new_timer())
  timer:start(
    500,
    500,
    vim.schedule_wrap(function()
      waited = waited + 500
      for _, info in ipairs(descriptors()) do
        if not known[info.pid] and Session.cwd({ cwd = info.cwd }) == placeholder.cwd then
          timer:stop()
          timer:close()
          placeholder.spawning = false
          Session.detach(placeholder)
          Session.attach(Session.new(vim.tbl_extend('force', state_of(info), { backend = 'omp', started = true })))
          request_all(info.socket, vim.list_extend(placeholder.queue, { { op = 'release' } }))
          return
        end
      end
      if waited >= 30000 then
        timer:stop()
        timer:close()
        placeholder.spawning = false
        Session.detach(placeholder)
        vim.notify('omp did not come up in ' .. placeholder.cwd, vim.log.levels.WARN)
      end
    end)
  )
end

--- Start omp in a new pane. Returns no terminal command: sidekick keeps
--- this session attached as a placeholder until the real omp registers.
function M:start()
  local known = {} ---@type table<integer, boolean>
  for _, info in ipairs(descriptors()) do
    known[info.pid] = true
  end
  self.spawning = true
  self.queue = {}
  -- Named after the omp command: zellij titles a command pane after its
  -- command, here the zsh wrapper below, and ignores the titles omp sets.
  local cmd = { 'zellij', 'action', 'new-pane', '--close-on-exit', '--cwd', self.cwd }
  vim.list_extend(cmd, { '--name', table.concat(self.tool.cmd, ' '), '--' })
  if TERN then
    cmd = { 'tern', 'split', PANE, 'right', '--cwd', self.cwd, '--' }
  end
  -- OMP_NVIM_BRIDGE_HOLD: the omp holds what is typed in its pane until the
  -- release sent after the queue, so it lands after the text sent meanwhile.
  -- An interactive zsh that runs its chpwd hooks as if it had just cd-ed here:
  -- direnv loads the flake devshell and fnm switches node.
  vim.list_extend(cmd, {
    'env',
    'OMP_NVIM_BRIDGE_HOLD=1',
    'zsh',
    '-i',
    '-c',
    'for f in $chpwd_functions; do "$f"; done; exec "$@"',
    'zsh',
  })
  vim.list_extend(cmd, self.tool.cmd)
  vim.system(cmd, { text = true }, function(out)
    vim.schedule(function()
      if out.code ~= 0 then
        self.spawning = false
        require('sidekick.cli.session').detach(self)
        vim.notify('could not open an omp pane: ' .. (out.stderr or ''), vim.log.levels.ERROR)
        return
      end
      attach_when_up(self, known)
    end)
  end)
end

function M.setup()
  local Config = require('sidekick.config')
  -- New sessions go through this backend instead of an nvim terminal. Assigned
  -- on the next tick: sidekick's setup schedules a validation that only knows
  -- tmux and zellij, and scheduled callbacks run in order.
  vim.schedule(function()
    Config.cli.mux.enabled = true
    Config.cli.mux.backend = 'omp'
  end)
  local Session = require('sidekick.cli.session')
  Session.setup()
  Session.register('omp', M)

  local State = require('sidekick.cli.state')
  local get = State.get
  State.get = function(filter)
    return M.order(get(filter), SESSION)
  end
  local Select = require('sidekick.cli.ui.select')
  local fallback = Select.format
  Select.format = function(state, picker)
    return format(state, picker, fallback)
  end
end

return M
