-- A Tern Surface Protocol document drawn over an ordinary nvim window. A float of kitty's
-- placeholder cells covers the window, which keeps its buffer, its cursor and the keys; tspane, a
-- child process, draws the document and sends the pixels to put on the cells.

local M = {}

-- Image ids a surface may take.
local IDS = 0x1000
local CELL_CHECK_MS = 100
local PLACEHOLDER = '\u{10EEEE}'
local HIDDEN_CURSOR = 'a:SurfaceHiddenCursor'
local ns = vim.api.nvim_create_namespace('surface')
local open = {} -- the window covered → surface

-- kitty's marks for rows and columns 0, 1, 2…
local marks

---@class Surface
---@field win integer the window covered
---@field float? integer the window of cells over it
---@field full boolean whether it covers the whole editor
local Surface = {}
Surface.__index = Surface

-- The terminal's cell in pixels; nothing where it does not tell, or has yet to.
function M.cell_size()
  local ffi = require('ffi')
  pcall(
    ffi.cdef,
    [[
    struct surface_winsize { unsigned short row, col, xpixel, ypixel; };
    int ioctl(int, unsigned long, ...);
  ]]
  )
  local ws = ffi.new('struct surface_winsize')
  if ffi.C.ioctl(1, ffi.cast('unsigned long', 0x5413), ws) == 0 and ws.xpixel > 0 and ws.col > 0 then
    return math.floor(ws.xpixel / ws.col), math.floor(ws.ypixel / ws.row)
  end
end

-- Where the float goes, as nvim_open_win takes it.
function Surface:place()
  if self.full then
    return {
      relative = 'editor',
      row = 0,
      col = 0,
      width = vim.o.columns,
      height = vim.o.lines - vim.o.cmdheight,
      focusable = true,
      mouse = true,
      zindex = 60,
    }
  end
  return {
    relative = 'win',
    win = self.win,
    row = 0,
    col = 0,
    width = vim.api.nvim_win_get_width(self.win),
    height = vim.api.nvim_win_get_height(self.win),
    focusable = false,
    mouse = false,
    -- Over the headings treesitter-context pins (20), under menus and pickers.
    zindex = 30,
  }
end

-- Asks for the picture of the size the float should have; `show` puts it up when it comes.
function Surface:layout()
  local place = self:place()
  local cell_w, cell_h = M.cell_size()
  if vim.deep_equal(place, self.asked) and cell_w == self.cell_w and cell_h == self.cell_h then
    return
  end
  self.asked, self.cell_w, self.cell_h = place, cell_w, cell_h
  self:write(('\27[6;%d;%dt\27[8;%d;%dt'):format(cell_h, cell_w, place.height, place.width))
end

-- Points rows of cells at the images they show: a cell's colour names its image.
function Surface:point(ids)
  for row, id in ipairs(ids) do
    if id ~= self.ids[row] then
      local group = 'Surface' .. self.base + id
      if not self.groups[id] then
        self.groups[id] = true
        vim.api.nvim_set_hl(0, group, { fg = self.base + id })
      end
      vim.api.nvim_buf_set_extmark(self.buf, ns, row - 1, self.from, { id = row, end_col = #self.line, hl_group = group })
    end
  end
  self.ids = ids
end

-- Takes what each row shows, once its images are in the terminal.
function Surface:rows(event)
  local place = self.asked
  if event.cols ~= place.width or #event.ids ~= place.height then
    return -- of a size asked for before
  end
  if self.placed == place and self.from == event.from and self.to == event.to then
    self:point(event.ids)
  else
    self.from, self.to = event.from, event.to
    self:show(event.ids)
  end
end

-- Puts up cells of the size asked for.
function Surface:show(ids)
  local place = self.asked
  local moved = self.placed ~= place
  self.placed = place
  local cells, lines = { (' '):rep(self.from) }, {}
  for col = 1, self.to - self.from do
    -- Past the marks' end, a cell follows from the one on its left.
    cells[col + 1] = PLACEHOLDER .. marks[1] .. (marks[col] or '')
  end
  self.line = table.concat(cells)
  for row = 1, place.height do
    lines[row] = self.line
  end
  vim.bo[self.buf].modifiable = true
  vim.api.nvim_buf_set_lines(self.buf, 0, -1, false, lines)
  vim.bo[self.buf].modifiable = false
  vim.api.nvim_buf_clear_namespace(self.buf, ns, 0, -1)
  self.ids = {}
  self:point(ids)
  if not moved then
    return
  end
  if self.float then
    vim.api.nvim_win_set_config(self.float, place)
  else
    self.float = vim.api.nvim_open_win(self.buf, false, vim.tbl_extend('error', place, { style = 'minimal', border = 'none' }))
    vim.wo[self.float].winhighlight = 'NormalFloat:Normal'
    vim.wo[self.float].wrap = false
  end
  if self.full then
    self.back = vim.api.nvim_get_current_win()
    vim.api.nvim_set_current_win(self.float)
  elseif vim.api.nvim_get_current_win() == self.float then
    vim.api.nvim_set_current_win(vim.api.nvim_win_is_valid(self.back) and self.back or self.win)
  end
  M.update_cursor()
  if self.on_show then
    self.on_show()
  end
end

---Covers the whole editor, or only its window again.
function Surface:expand(full)
  if full ~= self.full then
    self.full = full
    self:layout()
  end
end

function Surface:write(bytes)
  if self.job then
    self.job:write(bytes)
  end
end

function Surface:send(verb, body)
  self:write('\27_tsp;' .. verb .. ';' .. vim.json.encode(body) .. '\27\\')
end

function Surface:close()
  if self.closed then
    return
  end
  self.closed = true
  open[self.win] = nil
  if self.job then
    self.job:kill('sigterm')
  end
  local images = {}
  for id in pairs(self.groups) do
    images[#images + 1] = ('\27_Ga=d,d=I,i=%d,q=2\27\\'):format(self.base + id)
  end
  vim.api.nvim_ui_send(table.concat(images))
  if self.float and vim.api.nvim_win_is_valid(self.float) then
    vim.api.nvim_win_close(self.float, true)
  end
  if not next(open) then
    vim.o.mousemoveevent = self.had_moves
  end
  M.update_cursor()
  if self.on_close then
    self.on_close()
  end
end

-- Splits tspane's output into the surface's events and what is for the terminal.
function Surface:read(data)
  self.pending = self.pending .. data
  local terminal, rows = {}, nil
  while true do
    local from, to = self.pending:find('\27[_%]].-\27\\')
    if not from then
      break
    end
    local message = self.pending:sub(from, to)
    self.pending = self.pending:sub(to + 1)
    local verb, body = message:match('^\27_tsp;(%a);(.*)\27\\$')
    if verb then
      local ok, event = pcall(vim.json.decode, body)
      if ok and event.ev == 'rows' then
        rows = event
      elseif ok then
        self.on_event(event)
      end
    else
      terminal[#terminal + 1] = message
    end
  end
  if #terminal > 0 then
    vim.api.nvim_ui_send(table.concat(terminal))
  end
  if rows and not self.closed then
    self:rows(rows)
  end
end

-- The mouse -----------------------------------------------------------------------------------

local SPECIAL_KEY = 0x80
local BUTTONS = { Left = 0, Middle = 1, Right = 2 }
local WHEEL = { ScrollWheelUp = 64, ScrollWheelDown = 65, ScrollWheelLeft = 66, ScrollWheelRight = 67 }
local held -- the surface a button went down on

-- Sends a mouse report for the mouse's place on the cells.
function Surface:mouse(code, last, at)
  local corner = vim.api.nvim_win_get_position(self.float)
  local col = math.max(1, math.min(at.screencol - corner[2], self.asked.width))
  local row = math.max(1, math.min(at.screenrow - corner[1], self.asked.height))
  self:write(('\27[<%d;%d;%d%s'):format(code, col, row, last))
end

local function surface_at(win)
  for _, surface in pairs(open) do
    if surface.float and (surface.full and surface.float == win or not surface.full and surface.win == win) then
      return surface
    end
  end
end

-- What the mouse does over a surface is the surface's: nvim never hears of it.
local function on_key(_, typed)
  if typed:byte() ~= SPECIAL_KEY then
    return
  end
  local mods, name = vim.fn.keytrans(typed):match('^<(.-)(%a+)>$')
  local button, act = (name or ''):match('^(%a-)(Mouse)$')
  if not button then
    button, act = (name or ''):match('^(%a-)(Drag)$')
  end
  if not button then
    button, act = (name or ''):match('^(%a-)(Release)$')
  end
  local code = WHEEL[name] or BUTTONS[button] or name == 'MouseMove' and 35
  if not code then
    return
  end
  local at = vim.fn.getmousepos()
  local surface = surface_at(at.winid)
  if act == 'Mouse' then
    held = surface
  elseif act then
    surface = held
    if act == 'Release' then
      held = nil
    end
  end
  if not surface or surface.closed then
    return
  end
  code = code + (act == 'Drag' and 32 or 0) + (mods:find('S-', 1, true) and 4 or 0) + (mods:find('[MA]%-') and 8 or 0) + (mods:find('C-', 1, true) and 16 or 0)
  if surface.on_mouse and surface.on_mouse(WHEEL[name] and name or act or 'Move', at) then
    return ''
  end
  surface:mouse(code, act == 'Release' and 'm' or 'M', at)
  return ''
end

-- The terminal's cursor is where the text underneath has it: nowhere to be seen on a surface.
local guicursor
function M.update_cursor()
  local win = vim.api.nvim_get_current_win()
  local surface = open[win] or surface_at(win)
  local hidden = surface and surface.float and vim.fn.mode() ~= 'c' or false
  if hidden and not guicursor then
    guicursor = vim.o.guicursor
    vim.o.guicursor = HIDDEN_CURSOR
  elseif not hidden and guicursor then
    if vim.o.guicursor == HIDDEN_CURSOR then
      vim.o.guicursor = guicursor
    end
    guicursor = nil
  end
end

-- A window moved to a screen of another scale gets its new cell size in pixels after the resize,
-- and nvim has no event for it.
local watch
local function watch_cells()
  watch = watch or assert(vim.uv.new_timer())
  watch:start(
    CELL_CHECK_MS,
    CELL_CHECK_MS,
    vim.schedule_wrap(function()
      if not next(open) then
        watch:stop()
        return
      end
      local w, h = M.cell_size()
      for _, surface in pairs(open) do
        if w ~= surface.cell_w or h ~= surface.cell_h then
          surface:layout()
        end
      end
    end)
  )
end

local function setup_once()
  if marks then
    return
  end
  marks = require('surface_marks')
  vim.api.nvim_set_hl(0, 'SurfaceHiddenCursor', { blend = 100, nocombine = true })
  local group = vim.api.nvim_create_augroup('surface', { clear = true })
  vim.api.nvim_create_autocmd({ 'WinResized', 'VimResized' }, {
    group = group,
    callback = function()
      for _, surface in pairs(open) do
        surface:layout()
      end
    end,
  })
  vim.api.nvim_create_autocmd('WinClosed', {
    group = group,
    callback = function(ev)
      local win = tonumber(ev.match)
      local surface = open[win] or surface_at(win)
      if surface then
        vim.schedule(function()
          surface:close()
        end)
      end
    end,
  })
  vim.api.nvim_create_autocmd({ 'WinEnter', 'CmdlineEnter', 'CmdlineLeave' }, {
    group = group,
    callback = vim.schedule_wrap(M.update_cursor),
  })
  vim.on_key(on_key, ns)
end

---Covers a window with a surface.
---@param opts { win: integer, surface: table, css?: string, on_event: fun(event: table), on_show?: fun(), on_mouse?: fun(act: string, at: table): boolean?, on_close?: fun() }
---@return Surface?
function M.open(opts)
  setup_once()
  if not M.cell_size() then
    vim.notify('surface: the terminal does not tell its size in pixels', vim.log.levels.ERROR)
    return
  end
  local buf = vim.api.nvim_create_buf(false, true)
  vim.bo[buf].bufhidden = 'wipe'
  local self = setmetatable({
    win = opts.win,
    buf = buf,
    full = false,
    -- Images of other programs in this terminal use low ids.
    base = 0x100000 + math.random(0, 0xDFF) * IDS,
    ids = {},
    groups = {},
    id_sent = opts.surface.id,
    pending = '',
    on_event = opts.on_event,
    on_show = opts.on_show,
    on_mouse = opts.on_mouse,
    on_close = opts.on_close,
    had_moves = vim.o.mousemoveevent,
  }, Surface)
  if next(open) then
    self.had_moves = select(2, next(open)).had_moves
  end
  vim.o.mousemoveevent = true
  open[self.win] = self
  watch_cells()
  local command = { vim.g.tspane or 'tspane', '--embed', tostring(self.base) }
  self.job = vim.system(
    command,
    {
      stdin = true,
      stdout = vim.schedule_wrap(function(_, data)
        if data and not self.closed then
          self:read(data)
        end
      end),
    },
    vim.schedule_wrap(function(result)
      if not self.closed then
        vim.notify('surface: tspane exited: ' .. (result.stderr or ''), vim.log.levels.ERROR)
        self:close()
      end
    end)
  )
  self:layout()
  self:send('o', opts.surface)
  self:style('nvim', opts.css or '')
  return self
end

---Sets the surface's stylesheet of that name.
function Surface:style(name, css)
  self:send('s', { sf = self.id_sent, name = name, css = css })
end

return M
