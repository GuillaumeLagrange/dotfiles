-- A markdown buffer drawn as a page over a window on it: the window beside the source, or the one
-- being edited. Each top-level block (and list item) is a node of its own, so an edit sends that
-- block. The window keeps the keys: while it is the current one, the block under its cursor shows
-- its source and a caret; from another window, the cursor's block is marked.

local M = {}

local SURFACE = 'md'
local views = {} -- window covered → view

-- How much larger than Tern's text the page is.
local PAGE_ZOOM = 1.12
local LINE = 17 -- Tern's line height, a cell's
local CSS = [[
[data-role^='page.']{width:calc(100% - 48px);max-width:860px;margin-inline:auto;zoom:1.12}
.sf-md[data-role$='block'],.sf-md[data-role$='item']{padding-block:5px;margin-block:-5px}
[data-role='page.header']{gap:8px;padding:20px 0 12px;margin-bottom:8px;border-bottom:1px solid var(--l2)}
[data-role='page.end']{height:40vh}
[data-role='title']{font-size:23px;line-height:29px;font-weight:650}
[data-role='page.item'] + [data-role='page.item'],[data-role='item'] + [data-role='item']{margin-top:-9px}
[data-role='page.fold']{border:1px solid var(--l2);border-radius:8px;padding:6px 12px}
.sf-md[data-mark='pick']{background:var(--fill-1);border-radius:4px}
.raw{white-space:pre-wrap;line-height:20px;padding:4px 8px;margin-block:-4px;background:var(--fill-1);border-radius:4px;color:var(--t1);cursor:text}
.raw.mono{font-family:var(--mono);font-size:12px;line-height:18px}
.raw.h1{font-size:22px;line-height:28px;font-weight:650}
.raw.h2{font-size:19px;line-height:25px;font-weight:650}
.raw.h3{font-size:16px;line-height:22px;font-weight:650}
.raw.gap{padding-block:0;margin-block:-5px;background:none}
.raw .caret{background:var(--t1);color:var(--bg);border-radius:1px}
.raw .bar{border-left:2px solid var(--accent);margin-inline:-1px}
.raw .picked{background:var(--l3)}
]]

-- The blocks of lines [first, last) of `lines`, as { text, line, last, item? }. `parsed` holds
-- those of the last call by source, so an edit parses the stretch it is in.
local function blocks_of(lines, first, last, parsed)
  local source = table.concat(lines, '\n', first + 1, last) .. '\n'
  local out = {}
  local known = parsed.old[source]
  if known then
    parsed.new[source] = known
    for i, block in ipairs(known.blocks) do
      local shift = first - known.first
      out[i] = { text = block.text, line = block.line + shift, last = block.last + shift, item = block.item }
    end
    return out
  end
  local function walk(node)
    for child in node:iter_children() do
      local kind = child:type()
      if kind == 'section' or kind == 'list' then
        walk(child)
      elseif child:named() then
        local from, _, to, col = child:range()
        to = col > 0 and to + 1 or to
        while to > from + 1 and not lines[first + to]:find('%S') do
          to = to - 1
        end
        table.insert(out, {
          text = table.concat(lines, '\n', first + from + 1, first + to),
          line = first + from,
          last = first + to,
          item = kind == 'list_item' or nil,
        })
      end
    end
  end
  walk(vim.treesitter.get_string_parser(source, 'markdown'):parse()[1]:root())
  local copy = {}
  for i, block in ipairs(out) do
    copy[i] = { text = block.text, line = block.line, last = block.last, item = block.item }
  end
  parsed.new[source] = { first = first, blocks = copy }
  return out
end

-- The document: blocks, and Linear's folds (`>>> Title` … `>>>`) as { fold = title, blocks }.
local function parse(lines, parsed)
  parsed.old, parsed.new = parsed.new or {}, {}
  local out, meta, start = {}, nil, 0
  if lines[1] == '---' then
    for i = 2, #lines do
      if lines[i] == '---' then
        meta, start = { last = i }, i
        for j = 2, i - 1 do
          local key, value = lines[j]:match('^(%w+):%s*(.-)%s*$')
          if key then
            meta[key] = value
          end
        end
        break
      end
    end
  end
  local from, fold, fence = start, nil, nil
  local function flush(to)
    if to > from then
      vim.list_extend(fold and fold.blocks or out, blocks_of(lines, from, to, parsed))
    end
  end
  for i = start, #lines - 1 do
    local l = lines[i + 1]
    local ticks = l:match('^%s*(```+)') or l:match('^%s*(~~~+)')
    if fence then
      if ticks and vim.startswith(ticks, fence) and l:match('^%s*[`~]+%s*$') then
        fence = nil
      end
    elseif ticks then
      fence = ticks
    elseif fold and l:match('^>>>%s*$') then
      flush(i)
      fold.last, fold, from = i + 1, nil, i + 1
    elseif not fold and l:match('^>>>%s+%S') then
      flush(i)
      fold = { fold = l:match('^>>>%s+(.-)%s*$'), line = i, last = #lines, blocks = {} }
      table.insert(out, fold)
      from = i + 1
    end
  end
  flush(#lines)
  return out, meta
end

-- Drawing -------------------------------------------------------------------------------------

---@class MdView
local View = {}
View.__index = View

function View:op(...)
  table.insert(self.waiting, { ... })
end

-- Sends what waits as one frame. Two may be in flight; what comes meanwhile joins the next one.
function View:flush()
  if #self.waiting == 0 or self.seq - self.acked >= 2 then
    return
  end
  local ops = self.waiting
  self.waiting = {}
  self.seq = self.seq + 1
  self.surface:send('f', { sf = SURFACE, s = self.seq, ops = ops })
end

function View:markdown(id, text, props)
  return { id = id, k = 'md', p = vim.tbl_extend('error', { text = text, cwd = self.dir, run = false }, props or {}) }
end

-- The node of a block of the page, or of one inside a fold.
function View:node(block, folded)
  self.last_id = self.last_id + 1
  block.id = 'b' .. self.last_id
  if not block.fold then
    return self:markdown(block.id, block.text, {
      role = (folded and '' or 'page.') .. (block.item and 'item' or 'block'),
      actions = { click = 'goto' },
    })
  end
  local head = block.id .. '.head'
  local children = { self:markdown(head, block.fold) }
  for _, child in ipairs(block.blocks) do
    table.insert(children, self:node(child, true))
  end
  return {
    id = block.id,
    k = 'section',
    p = { head = head, collapsible = true, collapsed = true, role = 'page.fold' },
    c = children,
  }
end

local function same(a, b)
  if a.fold or b.fold then
    if a.fold ~= b.fold or #a.blocks ~= #b.blocks then
      return false
    end
    for i, child in ipairs(a.blocks) do
      if not same(child, b.blocks[i]) then
        return false
      end
    end
    return true
  end
  return a.text == b.text and a.item == b.item
end

-- `new` draws what `old` did.
local function keep(old, new)
  new.id, new.open = old.id, old.open
  for i, child in ipairs(new.blocks or {}) do
    keep(old.blocks[i], child)
  end
end

-- Turns the blocks `old` under `parent` into `new`, touching only those between the first and
-- the last that differ.
function View:reconcile(parent, old, new)
  local head, tail = 0, 0
  local most = math.min(#old, #new)
  while head < most and same(old[head + 1], new[head + 1]) do
    head = head + 1
    keep(old[head], new[head])
  end
  while tail < most - head and same(old[#old - tail], new[#new - tail]) do
    keep(old[#old - tail], new[#new - tail])
    tail = tail + 1
  end
  local gone, come = #old - tail, #new - tail
  local after = tail > 0 and old[gone + 1].id or parent == 'main' and 'end' or vim.NIL
  for i = head + 1, math.max(gone, come) do
    local a, b = i <= gone and old[i] or nil, i <= come and new[i] or nil
    if a and b and a.fold and a.fold == b.fold then
      b.id, b.open = a.id, a.open
      self:reconcile(b.id, a.blocks, b.blocks)
    elseif a and b and not a.fold and not b.fold and a.item == b.item then
      b.id = a.id
      self:op('text', b.id, 'replace', b.text)
    else
      if b then
        local node = self:node(b, parent ~= 'main')
        self:op('add', b.id, parent, a and a.id or after, node)
      end
      if a then
        self:op('del', a.id)
      end
    end
  end
end

-- What `line` is in: its block if any, the fold holding it, and the block that follows it there.
function View:locate(line)
  local function among(blocks)
    for _, block in ipairs(blocks) do
      if line < block.line then
        return nil, block
      elseif line < block.last then
        return block
      end
    end
  end
  local block, following = among(self.blocks)
  if block and block.fold then
    if line == block.line then
      return nil, nil, block
    end
    local child, next_child = among(block.blocks)
    return child, block, next_child
  end
  return block, nil, following
end

local INSERT = { i = true, R = true, c = false }
local FENCE = '^%s*[`~][`~][`~]'

-- The parts of `text` around a caret at byte `at`, and `picked`, the bytes selected, as nodes.
-- What stands for a caret with no character under it is told as `filler`.
local function parts(text, at, insert, picked)
  local out, filler = {}, nil
  local function add(from, to, class)
    if from < to then
      table.insert(out, { text = text:sub(from + 1, to), class = class })
    end
  end
  local function plain(from, to)
    local first = picked and math.max(from, math.min(picked[1], to)) or to
    local last = picked and math.max(first, math.min(picked[2], to)) or to
    add(from, first)
    add(first, last, 'picked')
    add(last, to)
  end
  plain(0, at)
  local char = text:sub(at + 1, at + 1) ~= '\n' and vim.fn.strcharpart(text:sub(at + 1, at + 8), 0, 1) or ''
  if insert or char == '' then
    filler = insert and '\u{200b}' or '\u{a0}'
    table.insert(out, { text = filler, class = insert and 'bar' or 'caret' })
    plain(at, #text)
  else
    add(at, at + #char, 'caret')
    plain(at + #char, #text)
  end
  return out, filler and { at = at, len = #filler }
end

-- The bytes of lines [first, last) selected in visual mode, from the first's start.
local function selected(buf, first, last, text)
  local mode = vim.fn.mode()
  if not mode:match('^[vV\22]') then
    return
  end
  local a, b = vim.fn.getpos('v'), vim.fn.getpos('.')
  if a[2] > b[2] or a[2] == b[2] and a[3] > b[3] then
    a, b = b, a
  end
  local function offset(pos, stop)
    local line = pos[2] - 1
    if line < first then
      return 0
    elseif line >= last then
      return #text
    end
    local lines = vim.api.nvim_buf_get_lines(buf, first, line + 1, false)
    local own = table.remove(lines)
    local before = 0
    for _, l in ipairs(lines) do
      before = before + #l + 1
    end
    if mode == 'V' then
      return before + (stop and #own or 0)
    end
    return before + math.min(#own, pos[3] - (stop and 0 or 1))
  end
  return { offset(a), offset(b, true) }
end

-- Shows the source of what the cursor is in, with a caret, in place of its drawing. A picture stays
-- drawn under it.
function View:edit(line, col)
  local block, fold, following = self:locate(line)
  local first, last, id, parent, before = line, line + 1, nil, 'main', nil
  if self.meta and line < self.meta.last then
    first, last, id, before = 0, self.meta.last, 'head', 'head'
  elseif block then
    first, last, id, before = block.line, block.last, block.id, block.id
  end
  if fold then
    parent = fold.id
  end
  before = before or following and following.id or parent == 'main' and 'end' or vim.NIL
  local lines = vim.api.nvim_buf_get_lines(self.buf, first, last, false)
  local at = col
  for i = 1, line - first do
    at = at + #lines[i] + 1
  end
  local text = table.concat(lines, '\n')
  local insert = INSERT[vim.fn.mode():sub(1, 1)] or false
  local picked = selected(self.buf, first, last, text)
  local key = vim.inspect({ text, at, insert, picked, id, parent, before })
  if key == self.editing.key then
    return
  end

  local class = 'raw'
  local level = text:match('^(#+)%s')
  local fenced = text:match(FENCE)
  if level then
    class = class .. ' h' .. math.min(#level, 4)
  elseif fenced or id == 'head' or text:match('^%s*|') then
    class = class .. ' mono'
  elseif not id and text == '' then
    class = class .. ' gap'
  end
  local nodes, filler = parts(text, at, insert, picked)
  local children = {}
  for i, part in ipairs(nodes) do
    local is_caret = part.class == 'caret' or part.class == 'bar'
    children[i] = {
      id = is_caret and 'raw.caret' or 'raw.' .. i,
      k = 'el',
      p = { tag = 'span', class = part.class, text = part.text },
    }
  end
  local picture = text:match('^%s*```mermaid') or text:match('^%s*```svg') or text:match('^%s*!%[.*%)%s*$')
  local hides = not picture and id or nil
  if self.editing.hides ~= hides then
    self:unhide()
    if hides then
      self:op('set', hides, { hidden = true })
    end
  end
  self:lift()
  self:op('add', 'raw', parent, before, {
    id = 'raw',
    k = 'el',
    p = { tag = 'div', class = class, role = fold and 'raw' or 'page.raw', actions = { click = 'goto' } },
    c = children,
  })
  self:op('reveal', 'raw.caret', 'nearest')
  self.editing = { key = key, hides = hides, first = first, filler = filler }
end

function View:unhide()
  local id = self.editing.hides
  if id and (id == 'head' and self.meta or self:line_of(id)) then
    self:op('set', id, { hidden = vim.NIL })
  end
end

-- Takes the source and its caret out of the page, whose blocks may then change around it.
function View:lift()
  if self.editing.key then
    self:op('del', 'raw')
    self.editing.key = nil
  end
end

function View:leave_edit()
  self:lift()
  self:unhide()
  self.editing = {}
end

function View:mark(id, is_block)
  if id == self.marked then
    return
  end
  if self.marked and self:line_of(self.marked) then
    self:op('set', self.marked, { mark = vim.NIL })
  end
  if id and is_block then
    self:op('set', id, { mark = 'pick' })
  end
  if id then
    self:op('reveal', id, 'nearest')
  end
  self.marked = id
end

-- The block of `line`, or the last one before it.
function View:nearest(line)
  local function last(blocks)
    local found
    for _, block in ipairs(blocks) do
      if block.line > line then
        break
      end
      found = block
    end
    return found
  end
  local block = last(self.blocks)
  if block and block.fold then
    return last(block.blocks) or block
  end
  return block
end

-- Follows the cursor of the window one is in, and keeps the other's with it.
function View:cursor()
  local current = vim.api.nvim_get_current_win()
  if self.zoomed or vim.api.nvim_win_get_buf(current) ~= self.buf then
    return
  end
  local at = vim.api.nvim_win_get_cursor(current)
  local line = at[1] - 1
  for _, win in ipairs({ self.win, self.source }) do
    if win ~= current and vim.api.nvim_win_is_valid(win) and vim.api.nvim_win_get_buf(win) == self.buf then
      vim.api.nvim_win_set_cursor(win, at)
    end
  end
  for _, block in ipairs(self.blocks) do
    if block.fold and not block.open and line > block.line and line < block.last then
      block.open = true
      self:op('set', block.id, { collapsed = false })
    end
  end
  if current == self.win then
    self:mark(nil)
    self:edit(line, at[2])
  else
    self:leave_edit()
    local block = self:nearest(line)
    self:mark(block and block.id or self.meta and 'head' or nil, block ~= nil)
  end
  self:flush()
end

function View:header()
  local children = {
    { id = 'head.title', k = 'text', p = { text = self.meta.title or '', role = 'title' } },
  }
  if self.meta.issue then
    table.insert(children, { id = 'head.issue', k = 'badge', p = { text = self.meta.issue, tone = 'accent' } })
  end
  return { id = 'head', k = 'col', p = { role = 'page.header', actions = { click = 'goto' } }, c = children }
end

function View:text()
  local blocks, meta = parse(vim.api.nvim_buf_get_lines(self.buf, 0, -1, false), self.parsed)
  if not vim.deep_equal(meta, self.meta) then
    self:leave_edit()
    if self.meta then
      self:op('del', 'head')
    end
    self.meta = meta
    if meta then
      self:op('add', 'head', 'main', self.blocks[1] and self.blocks[1].id or 'end', self:header())
    end
  end
  self:lift()
  self:reconcile('main', self.blocks, blocks)
  self.blocks = blocks
  self:cursor()
end

function View:line_of(id, blocks)
  for _, block in ipairs(blocks or self.blocks) do
    if block.id == id then
      return block.line
    end
    local line = block.blocks and self:line_of(id, block.blocks)
    if line then
      return line
    end
  end
end

-- Where in `source` the text drawn from it, up to `before`'s end, is: its bytes are found in order,
-- skipping the markup between them.
local LOOKAHEAD = 200
local function align(before, source)
  local at = 0
  for i = 1, #before do
    local want = before:sub(i, i)
    local pattern = want:match('%s') and '%s' or vim.pesc(want)
    local found = source:sub(at + 1, at + LOOKAHEAD):find(pattern)
    at = found and at + found or at
  end
  return at
end

function View:block(id, blocks)
  for _, block in ipairs(blocks or self.blocks) do
    local found = block.id == id and block or block.blocks and self:block(id, block.blocks)
    if found then
      return found
    end
  end
end

-- Puts the cursor where a click was, in this window.
function View:click(event)
  local first, text, offset
  local before = event.before or ''
  if event.id == 'raw' then
    if not self.editing.key then
      return
    end
    first, offset = self.editing.first, #before
    local filler = self.editing.filler
    if filler and offset > filler.at then
      offset = math.max(filler.at, offset - filler.len)
    end
  elseif event.id == 'end' then
    first, offset = vim.api.nvim_buf_line_count(self.buf) - 1, 0
  elseif event.id == 'head' then
    first, offset = 0, 0
    for i, line in ipairs(vim.api.nvim_buf_get_lines(self.buf, 0, self.meta.last, false)) do
      if line:match('^title:') then
        first, offset = i - 1, line:find('%S', 7) - 1 + #before
      end
    end
  else
    local block = self:block(event.id)
    if not block then
      return
    end
    first, text = block.line, block.text
    offset = text and align(before, text) or 0
  end
  local line = first
  while true do
    local length = #vim.api.nvim_buf_get_lines(self.buf, line, line + 1, false)[1]
    if offset <= length or line + 1 >= vim.api.nvim_buf_line_count(self.buf) then
      offset = math.min(offset, length)
      break
    end
    offset, line = offset - length - 1, line + 1
  end
  vim.api.nvim_set_current_win(self.win)
  vim.cmd("normal! m'")
  vim.api.nvim_win_set_cursor(self.win, { line + 1, offset })
  self:cursor()
end

-- A picture over the whole editor ----------------------------------------------------------------

local ZOOM_STEP = 1.25
local MAX_ZOOM = 12
local PAN_STEP = 0.15
local ZOOM_MS = 180
local ZOOM_PAD = 24

-- What a picture shown large is on. The editor's own background may be see-through.
local function backdrop()
  return vim.api.nvim_get_hl(0, { name = 'Normal', link = false }).bg or 0x282828
end

-- The editor and the float's corner in document px.
function View:screen()
  local s = self.surface
  local unit = s.cell_h / LINE
  local corner = vim.api.nvim_win_get_position(s.float)
  return {
    w = vim.o.columns * s.cell_w / unit,
    h = (vim.o.lines - vim.o.cmdheight) * s.cell_h / unit,
    x = corner[2] * s.cell_w / unit,
    y = corner[1] * s.cell_h / unit,
    cell_w = s.cell_w / unit,
    cell_h = s.cell_h / unit,
  }
end

-- The stylesheet that puts the picture where the zoom and pan say, moving from or to where it is on
-- the page.
function View:zoom_css(motion)
  local z, screen = self.zoomed, self.zoomed.screen
  local fit = math.min((screen.w - 2 * ZOOM_PAD) / z.w, (screen.h - 2 * ZOOM_PAD) / z.h)
  local scale = fit * z.scale
  local w, h = z.w * scale, z.h * scale
  -- What does not fit can be moved until its edge shows, and what fits stays centred.
  local slack_x, slack_y = math.max(0, w - screen.w) / 2, math.max(0, h - screen.h) / 2
  z.pan_x = math.max(-slack_x, math.min(slack_x, z.pan_x))
  z.pan_y = math.max(-slack_y, math.min(slack_y, z.pan_y))
  local x, y = (screen.w - w) / 2 + z.pan_x, (screen.h - h) / 2 + z.pan_y
  local home = ('transform:translate(%.1fpx,%.1fpx) scale(%.4f)'):format(z.x - x, z.y - y, 1 / scale)
  local css = ([[
.mdz{position:absolute;inset:0;background:#%06x;overflow:hidden}
.mdz-in{position:absolute;left:%.1fpx;top:%.1fpx;width:%.1fpx;height:%.1fpx;transform-origin:0 0}
.mdz-in>.sf-md{width:%.1fpx;zoom:%.4f}
.mdz-in .md>*{margin:0}
.mdz-in .md :is(img,span){box-shadow:none}
.mdz-in .mfig-head{display:none}
.mdz-in .mfig,.mdz-in .mfig-body{margin:0;border:0;background:none}
]]):format(backdrop(), x, y, w, h, z.w / PAGE_ZOOM, PAGE_ZOOM * scale)
  if motion == 'wait' then
    return css .. ('.mdz-in{%s}'):format(home)
  elseif motion then
    return css
      .. ('@keyframes mdz{from{%s}to{transform:none}}'):format(home)
      .. ('.mdz-in{animation:mdz %dms cubic-bezier(.2,.8,.2,1) both %s}'):format(ZOOM_MS, motion == 'out' and 'reverse' or '')
  end
  return css
end

function View:zoom(event)
  local rect = event.rect
  if self.zoomed or type(rect) ~= 'table' then
    return
  end
  local screen = self:screen()
  self.zoomed = {
    screen = screen,
    x = screen.x + rect[1],
    y = screen.y + rect[2],
    w = rect[3],
    h = rect[4],
    scale = 1,
    pan_x = 0,
    pan_y = 0,
  }
  -- Drawn where it is on the page until the editor is covered, then it grows.
  self.surface:style('zoom', self:zoom_css('wait'))
  self:op('add', 'layer', SURFACE, vim.NIL, {
    id = 'layer',
    k = 'col',
    c = {
      {
        id = 'zoom',
        k = 'el',
        p = { tag = 'div', class = 'mdz' },
        c = {
          {
            id = 'zoom.in',
            k = 'el',
            p = { tag = 'div', class = 'mdz-in' },
            c = { self:markdown('zoom.md', event.text) },
          },
        },
      },
    },
  })
  self:flush()
  self.surface:expand(true)
end

function View:zoom_by(factor, pan_x, pan_y)
  local z = self.zoomed
  if z.closing then
    return
  end
  local scale = math.max(1, math.min(MAX_ZOOM, z.scale * factor))
  z.pan_x = z.pan_x * scale / z.scale + (pan_x or 0)
  z.pan_y = z.pan_y * scale / z.scale + (pan_y or 0)
  z.scale = scale
  self.surface:style('zoom', self:zoom_css())
end

function View:zoom_out()
  local z = self.zoomed
  if not z or z.closing then
    return
  end
  z.closing = true
  self.surface:style('zoom', self:zoom_css('out'))
  vim.defer_fn(function()
    if not self.surface.closed then
      self.surface:expand(false)
      self:op('del', 'layer')
      self:flush()
    end
  end, ZOOM_MS)
end

function View:shown()
  if self.zoomed and self.zoomed.closing then
    self.zoomed = nil
    self:cursor()
  elseif self.zoomed then
    self.surface:style('zoom', self:zoom_css('in'))
  end
end

-- The mouse over a picture shown large: the wheel zooms, a drag pans, a click closes.
function View:mouse(act, at)
  local z = self.zoomed
  if not z then
    return false
  end
  if act == 'ScrollWheelUp' or act == 'ScrollWheelDown' then
    self:zoom_by(act == 'ScrollWheelUp' and ZOOM_STEP or 1 / ZOOM_STEP)
  elseif act == 'Mouse' then
    z.held, z.dragged = at, false
  elseif act == 'Drag' and z.held then
    z.dragged = true
    self:zoom_by(1, (at.screencol - z.held.screencol) * z.screen.cell_w, (at.screenrow - z.held.screenrow) * z.screen.cell_h)
    z.held = at
  elseif act == 'Release' and z.held and not z.dragged then
    self:zoom_out()
  end
  return true
end

function View:zoom_keys()
  local function map(keys, run)
    for _, key in ipairs(keys) do
      vim.keymap.set('n', key, function()
        if self.zoomed then
          run()
        end
      end, { buffer = self.surface.buf, nowait = true })
    end
  end
  local function pan(x, y)
    return function()
      local screen = self.zoomed.screen
      self:zoom_by(1, x * screen.w * PAN_STEP, y * screen.h * PAN_STEP)
    end
  end
  map({ 'q', '<Esc>', '<CR>', 'K' }, function()
    self:zoom_out()
  end)
  map({ '+', '=' }, function()
    self:zoom_by(ZOOM_STEP)
  end)
  map({ '-' }, function()
    self:zoom_by(1 / ZOOM_STEP)
  end)
  map({ '0' }, function()
    self:zoom_by(0)
  end)
  map({ 'h', '<Left>' }, pan(1, 0))
  map({ 'l', '<Right>' }, pan(-1, 0))
  map({ 'k', '<Up>' }, pan(0, 1))
  map({ 'j', '<Down>' }, pan(0, -1))
end

-- The source beside a page is plain: its pictures and tables are drawn there -----------------------

local function set_plain(buf, plain)
  if vim.g.mdview_keep_source or not vim.api.nvim_buf_is_valid(buf) then
    return
  end
  -- lua/md_diagrams.lua hides the images of such a buffer.
  vim.b[buf].mdview_plain = plain or nil
  local ok, render = pcall(require, 'render-markdown')
  if ok then
    vim.api.nvim_buf_call(buf, plain and render.buf_disable or render.buf_enable)
  end
  vim.api.nvim_exec_autocmds('WinScrolled', { buffer = buf })
end

local function viewed(buf)
  for _, view in pairs(views) do
    if view.buf == buf then
      return true
    end
  end
  return false
end

-- Views --------------------------------------------------------------------------------------------

function View:on_event(event)
  if event.ev == 'ack' then
    self.acked = event.s
    self:flush()
  elseif event.ev == 'action' and event.act == 'goto' then
    -- A click on a picture is also one on its block; the picture's says so right after.
    vim.schedule(function()
      if not self.zoomed and not self.surface.closed then
        self:click(event)
      end
    end)
  elseif event.ev == 'zoom' then
    self:zoom(event)
  elseif event.ev == 'selection' then
    vim.fn.setreg('+', event.text)
  elseif event.ev == 'toggle' then
    for _, block in ipairs(self.blocks) do
      if block.id == event.id then
        block.open = not event.collapsed
      end
    end
  elseif event.ev == 'error' then
    vim.notify('mdview: ' .. event.msg, vim.log.levels.WARN)
  end
end

-- Draws the buffer over `win`; `source` is the window it was opened from. Whether it could.
local function open(buf, win, source)
  local self = setmetatable({
    buf = buf,
    win = win,
    source = source,
    dir = vim.fs.dirname(vim.api.nvim_buf_get_name(buf)),
    blocks = {},
    parsed = {},
    waiting = {},
    editing = {},
    seq = 0,
    acked = 0,
    last_id = 0,
  }, View)
  local group = vim.api.nvim_create_augroup('mdview' .. win, { clear = true })
  self.surface = require('surface').open({
    win = win,
    surface = { id = SURFACE, mode = 'screen', font = 'sans', role = 'mdview' },
    css = CSS,
    on_event = function(event)
      self:on_event(event)
    end,
    on_show = function()
      self:shown()
    end,
    on_mouse = function(act, at)
      return self:mouse(act, at)
    end,
    on_close = function()
      views[win] = nil
      vim.api.nvim_del_augroup_by_id(group)
      if not viewed(buf) then
        set_plain(buf, false)
      end
    end,
  })
  if not self.surface then
    return
  end
  views[win] = self
  self:zoom_keys()
  set_plain(buf, true)
  -- The last block can scroll up to where one reads.
  local last = { id = 'end', k = 'col', p = { role = 'page.end', actions = { click = 'goto' } } }
  self:op('add', 'main', SURFACE, vim.NIL, { id = 'main', k = 'col', c = { last } })
  self:text()

  local queued = false
  vim.api.nvim_buf_attach(buf, false, {
    on_lines = function()
      if views[win] ~= self then
        return true
      end
      if not queued then
        queued = true
        vim.schedule(function()
          queued = false
          if views[win] == self then
            self:text()
          end
        end)
      end
    end,
  })
  vim.api.nvim_create_autocmd({ 'CursorMoved', 'CursorMovedI', 'ModeChanged', 'WinEnter' }, {
    group = group,
    callback = function()
      -- With a change on its way, the blocks are not those of the text under the cursor yet.
      if not queued then
        self:cursor()
      end
    end,
  })
  vim.api.nvim_create_autocmd({ 'BufWinEnter', 'BufWipeout', 'BufWinLeave' }, {
    group = group,
    callback = vim.schedule_wrap(function()
      if not vim.api.nvim_win_is_valid(win) or vim.api.nvim_win_get_buf(win) ~= buf then
        self.surface:close()
      end
    end),
  })
  return true
end

---Opens the page beside the source, or closes it.
function M.toggle()
  local buf = vim.api.nvim_get_current_buf()
  for win, view in pairs(views) do
    if view.buf == buf and view.source ~= win then
      view.surface:close()
      vim.api.nvim_win_close(win, false)
      return
    end
  end
  local source = vim.api.nvim_get_current_win()
  local win = vim.api.nvim_open_win(buf, false, { split = 'right', win = source })
  if not open(buf, win, source) then
    vim.api.nvim_win_close(win, false)
  end
end

---Draws the page over the current window, or shows the source again.
function M.toggle_here()
  local win = vim.api.nvim_get_current_win()
  if views[win] then
    views[win].surface:close()
  else
    open(vim.api.nvim_win_get_buf(win), win, win)
  end
end

return M
