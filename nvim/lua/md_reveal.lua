-- Reveals markdown markup the way Typora does: only the inline element under the cursor shows its
-- markers (`**`, backticks, a link's URL), so moving through a line shifts only the text after that
-- element. A line's marker (bullet, checkbox, `##`, `>`) shows only while typing inside it. A fenced
-- code block shows its fences while the cursor is anywhere in it. In normal mode a table stays
-- rendered, wrapped rows included; insert mode shows the row being edited raw.
--
-- Built on render-markdown's internals: its per-buffer config (the object `:RenderMarkdown expand`
-- changes) and its updater's `hide`, wrapped below. An update of the plugin can break both.

local M = {}

local inline = {
  emphasis = true,
  strong_emphasis = true,
  strikethrough = true,
  code_span = true,
  inline_link = true,
  full_reference_link = true,
  collapsed_reference_link = true,
  shortcut_link = true,
  image = true,
  uri_autolink = true,
  email_autolink = true,
  backslash_escape = true,
}

-- Per buffer, the ranges { start_row, start_col, end_row, end_col } shown raw.
local spans = {} ---@type table<integer, integer[][]>
-- Buffers whose cursor row is revealed whole: a table row in insert mode, a code block.
local whole = {} ---@type table<integer, boolean>

-- A zero-width range (an inline mark's position) overlaps a span it touches, so the padding at
-- both ends of an inline code span goes with its backticks.
local function overlaps(sr, sc, er, ec, s)
  if sr == er and sc == ec then
    return (sr > s[1] or (sr == s[1] and sc >= s[2])) and (sr < s[3] or (sr == s[3] and sc <= s[4]))
  end
  if er < s[1] or (er == s[1] and ec <= s[2]) then
    return false
  end
  return not (s[3] < sr or (s[3] == sr and s[4] <= sc))
end

local function revealed(buf, sr, sc, er, ec)
  for _, s in ipairs(spans[buf] or {}) do
    if overlaps(sr, sc, er, ec, s) then
      return true
    end
  end
  return false
end

local function insert_mode()
  return vim.api.nvim_get_mode().mode:sub(1, 1) == 'i'
end

local markers = {
  '^%s*[-*+]%s+%[.%]%s',
  '^%s*[-*+]%s',
  '^%s*%d+[.)]%s',
  '^%s*#+%s',
  '^%s*>%s?',
}

-- The inline elements containing the cursor; in insert mode also the one just before it, so the
-- closing `**` stays visible while typing right after it, and the line's marker when the cursor is
-- inside it.
local function active_spans(buf, row, col)
  local result = {}
  local insert = insert_mode()
  if insert then
    local line = vim.api.nvim_buf_get_lines(buf, row, row + 1, false)[1]
    for _, pattern in ipairs(markers) do
      local marker = line:match(pattern)
      if marker then
        if col < #marker then
          result[#result + 1] = { row, 0, row, #marker }
        end
        break
      end
    end
  end
  local cols = insert and { col, col - 1 } or { col }
  for _, c in ipairs(cols) do
    local ok, node = pcall(vim.treesitter.get_node, { bufnr = buf, pos = { row, math.max(c, 0) }, ignore_injections = false })
    while ok and node do
      if inline[node:type()] then
        result[#result + 1] = { node:range() }
      end
      node = node:parent()
    end
  end
  return result
end

-- markdown_inline's highlights query conceals markers with `(#set! conceal "")`; route those
-- through a directive that skips the nodes of the revealed elements.
local function override_query()
  vim.treesitter.query.add_directive('reveal-conceal!', function(match, _, source, pred, metadata)
    if type(source) == 'number' then
      for _, nodes in pairs(match) do
        for _, node in ipairs(type(nodes) == 'table' and nodes or { nodes }) do
          if revealed(source, node:range()) then
            return
          end
        end
      end
    end
    metadata.conceal = pred[2]
  end, { force = true })

  local text = {}
  for _, file in ipairs(vim.treesitter.query.get_files('markdown_inline', 'highlights')) do
    text[#text + 1] = table.concat(vim.fn.readfile(file), '\n')
  end
  local query = table.concat(text, '\n'):gsub('%(#set! conceal ""%)', '(#reveal-conceal! "")')
  vim.treesitter.query.set('markdown_inline', 'highlights', query)
end

local function with_hl(chunk, extra)
  local hl = type(chunk[2]) == 'table' and vim.list_extend({}, chunk[2]) or { chunk[2] }
  hl[#hl + 1] = extra
  return { chunk[1], hl }
end

-- The row's lines highlighted, with the character at display column `x` of line `k` drawn as the cursor.
local function cursor_line(lines, k, x)
  local result = {}
  for n, line in ipairs(lines) do
    local copy = {}
    local col = 0
    for _, chunk in ipairs(line) do
      local text = chunk[1]
      local w = vim.fn.strdisplaywidth(text)
      if n == k and x >= col and x < col + w then
        local before, at, after, pos = '', nil, '', col
        for _, char in ipairs(vim.fn.split(text, '\\zs')) do
          if at then
            after = after .. char
          elseif pos + vim.fn.strdisplaywidth(char) > x then
            at = char
          else
            before = before .. char
          end
          pos = pos + vim.fn.strdisplaywidth(char)
        end
        if before ~= '' then
          copy[#copy + 1] = with_hl({ before, chunk[2] }, 'CursorLine')
        end
        copy[#copy + 1] = with_hl({ at, chunk[2] }, 'Cursor')
        if after ~= '' then
          copy[#copy + 1] = with_hl({ after, chunk[2] }, 'CursorLine')
        end
      else
        copy[#copy + 1] = with_hl(chunk, 'CursorLine')
      end
      col = col + w
    end
    result[#result + 1] = copy
  end
  return result
end

-- Per buffer and row, the layout of a wrapped table row, recorded when render-markdown draws it.
local layouts = {} ---@type table<integer, table<integer, table>>

-- The fragments render-markdown's Parser.wrap cuts `units` into, as unit index ranges.
local function wrap_ranges(units, width)
  local str = require('render-markdown.lib.str')
  local result = {}
  local first = 1
  while first <= #units do
    local last, used, space = first - 1, 0, nil
    while last < #units and used + units[last + 1].width <= width do
      last = last + 1
      used = used + units[last].width
      if str.whitespace(units[last].text) then
        space = last
      end
    end
    local next_unit = last + 1
    if last < #units and not str.whitespace(units[last + 1].text) and space and space > first then
      last = space - 1
      next_unit = space + 1
    end
    result[#result + 1] = { first, last }
    first = next_unit
    while first <= #units and str.whitespace(units[first].text) do
      first = first + 1
    end
  end
  return #result > 0 and result or { { 1, 0 } }
end

local function record_layouts()
  local Render = require('render-markdown.render.markdown.table')
  local Parser = require('render-markdown.parser.table')
  local str = require('render-markdown.lib.str')
  local wrapped_row = Render.wrapped_row
  function Render:wrapped_row(row)
    local lines = wrapped_row(self, row)
    local padding = self.config.padding
    local icon = str.width(self.config.border[10])
    local x = str.line_width(self.data.prefixes[row.node.start_row]) + icon
    local cells = {}
    for i, cell in ipairs(row.cells) do
      local col = self.data.cols[i]
      local node = cell.node
      local left = str.spaces('start', node.text)
      local right = str.spaces('end', node.text)
      local ranges = wrap_ranges(cell.units, col.width - 2 * padding)
      local starts = {}
      for k, r in ipairs(ranges) do
        local width = 0
        for u = r[1], r[2] do
          width = width + cell.units[u].width
        end
        local extra = col.width - 2 * padding - width
        local align = col.alignment == Parser.Alignment.right and extra or col.alignment == Parser.Alignment.center and math.floor(extra / 2) or 0
        starts[k] = x + padding + align
      end
      cells[i] = {
        start_col = node.start_col + left,
        end_col = node.end_col - right,
        units = cell.units,
        ranges = ranges,
        starts = starts,
        border = x - icon,
      }
      x = x + col.width + icon
    end
    local buf = self.context.buf
    layouts[buf] = layouts[buf] or {}
    -- `lines` gets the table's top or bottom border inserted after this returns.
    layouts[buf][row.node.start_row] = { cells = cells, border = x - icon, lines = lines, first = lines[1], tick = vim.b[buf].changedtick }
    return lines
  end
end

-- For each character of `raw`, the index of the unit showing it, through their longest common
-- subsequence; a concealed character maps to nil.
local function align(raw, units)
  local n, m = #raw, #units
  local dp = {}
  for i = 0, n do
    dp[i] = { [m + 1] = 0 }
  end
  for j = 0, m + 1 do
    dp[n + 1] = dp[n + 1] or {}
    dp[n + 1][j] = 0
  end
  for i = n, 1, -1 do
    for j = m, 1, -1 do
      if raw[i] == units[j].text then
        dp[i][j] = dp[i + 1][j + 1] + 1
      else
        dp[i][j] = math.max(dp[i + 1][j], dp[i][j + 1])
      end
    end
  end
  local map, i, j = {}, 1, 1
  while i <= n and j <= m do
    if raw[i] == units[j].text then
      map[i], i, j = j, i + 1, j + 1
    elseif dp[i + 1][j] >= dp[i][j + 1] then
      i = i + 1
    else
      j = j + 1
    end
  end
  return map
end

-- Index in the row's lines of its first fragment, after a border inserted above it.
local function first_fragment(layout)
  for i, line in ipairs(layout.lines) do
    if line == layout.first then
      return i
    end
  end
  return 1
end

-- The fragment and display column of the rendered row where the cursor at byte `col` of `line` is.
local function fake_cursor(layout, line, col)
  for _, cell in ipairs(layout.cells) do
    if col < cell.start_col then
      return 1, cell.border
    end
    if col < cell.end_col then
      local raw, at = {}, nil
      local pos = cell.start_col
      for _, char in ipairs(vim.fn.split(line:sub(cell.start_col + 1, cell.end_col), '\\zs')) do
        raw[#raw + 1] = char
        if not at and pos + #char > col then
          at = #raw
        end
        pos = pos + #char
      end
      local map = align(raw, cell.units)
      local unit
      for i = at, #raw do
        if map[i] then
          unit = map[i]
          break
        end
      end
      unit = unit or #cell.units + 1
      for k, r in ipairs(cell.ranges) do
        if unit <= r[2] + 1 or k == #cell.ranges then
          local x = cell.starts[k]
          for u = r[1], math.min(unit, r[2] + 1) - 1 do
            x = x + cell.units[u].width
          end
          return k, x
        end
      end
    end
  end
  return 1, layout.border
end

-- The byte column of `line` shown at display column `x` of fragment `k` of the rendered row.
local function source_col(layout, line, k, x)
  for i, cell in ipairs(layout.cells) do
    local next_border = layout.cells[i + 1] and layout.cells[i + 1].border or layout.border
    if x <= cell.border then
      return math.max(cell.start_col - 1, 0)
    end
    if x < next_border then
      local r = cell.ranges[k]
      if not r or r[2] < r[1] then
        return cell.start_col
      end
      local unit, pos = r[2] + 1, cell.starts[k]
      for u = r[1], r[2] do
        if x < pos + cell.units[u].width then
          unit = u
          break
        end
        pos = pos + cell.units[u].width
      end
      local raw = vim.fn.split(line:sub(cell.start_col + 1, cell.end_col), '\\zs')
      local map = align(raw, cell.units)
      local byte, best = cell.start_col, nil
      for n, char in ipairs(raw) do
        if map[n] and map[n] >= unit then
          best = byte
          break
        end
        byte = byte + #char
      end
      return best or math.max(cell.end_col - 1, cell.start_col)
    end
  end
  return #line - 1
end

-- The rendered text of a virtual line, as the screen shows it.
local function line_text(chunks)
  local parts = {}
  for _, chunk in ipairs(chunks) do
    parts[#parts + 1] = chunk[1]
  end
  return (table.concat(parts):gsub('%s+$', ''))
end

-- nvim moves a click on a virtual line to the buffer line it hangs above: the line after the table.
-- Find which wrapped row's line the click hit, by matching the screen against the rows' lines, and
-- put the cursor on the character under it.
local function click_wrapped(pos)
  local win = pos.winid
  if win == 0 or pos.winrow == 0 then
    return false
  end
  local buf = vim.api.nvim_win_get_buf(win)
  local rows = layouts[buf]
  if vim.bo[buf].filetype ~= 'markdown' or not rows then
    return false
  end
  local info = vim.fn.getwininfo(win)[1]
  local screen_row = info.winrow + pos.winrow - 1
  local function screen_text(row)
    local chars = {}
    for c = info.wincol + info.textoff, info.wincol + info.width - 1 do
      chars[#chars + 1] = vim.fn.screenstring(row, c)
    end
    return (table.concat(chars):gsub('%s+$', ''))
  end
  local clicked = screen_text(screen_row)
  if clicked == '' then
    return false
  end

  -- Consecutive wrapped rows are drawn as one block.
  local tick = vim.b[buf].changedtick
  local starts = {}
  for row, layout in pairs(rows) do
    if layout.tick == tick and not (rows[row - 1] and rows[row - 1].tick == tick) then
      starts[#starts + 1] = row
    end
  end
  for _, start in ipairs(starts) do
    local block = {} ---@type { row: integer, k: integer, text: string }[]
    local row = start
    while rows[row] and rows[row].tick == tick do
      local first = first_fragment(rows[row])
      for i, line in ipairs(rows[row].lines) do
        block[#block + 1] = { row = row, k = i - first + 1, text = line_text(line) }
      end
      row = row + 1
    end
    for i, entry in ipairs(block) do
      if entry.text == clicked then
        local match = true
        for j, other in ipairs(block) do
          local r = screen_row - i + j
          if j ~= i and r >= info.winrow and r < info.winrow + info.height and screen_text(r) ~= other.text then
            match = false
            break
          end
        end
        if match then
          local layout = rows[entry.row]
          local line = vim.api.nvim_buf_get_lines(buf, entry.row, entry.row + 1, false)[1]
          local x = pos.wincol - 1 - info.textoff + vim.api.nvim_win_call(win, vim.fn.winsaveview).leftcol
          local height = 0
          for _, cell in ipairs(layout.cells) do
            height = math.max(height, #cell.ranges)
          end
          -- A border line goes to the row's start.
          local col = (entry.k < 1 or entry.k > height) and 0 or source_col(layout, line, entry.k, x)
          vim.api.nvim_set_current_win(win)
          vim.api.nvim_win_set_cursor(win, { entry.row + 1, col })
          return true
        end
      end
    end
  end
  return false
end

-- A wrapped table row is a mark concealing the buffer line and drawing the row as virtual lines.
-- nvim draws the cursor of a concealed line on the last line shown above it, so while the cursor is
-- on one, the terminal cursor is hidden and the row drawn highlighted, with a cursor of its own.
local guicursor
vim.api.nvim_set_hl(0, 'MdRevealHiddenCursor', { blend = 100, nocombine = true })

local function hide_cursor(hidden)
  if hidden and not guicursor then
    guicursor = vim.o.guicursor
    vim.o.guicursor = 'a:MdRevealHiddenCursor'
  elseif not hidden and guicursor then
    vim.o.guicursor, guicursor = guicursor, nil
  end
end

-- render-markdown hides every mark of the cursor's row. Keep a wrapped table row outside insert mode,
-- and on a single revealed row keep the marks outside the revealed elements.
local function wrap_hide()
  local Updater = require('render-markdown.core.ui').updater
  local hide = Updater.hide
  function Updater:hide(extmark, range)
    local mark = extmark:get()
    local row = vim.api.nvim_win_get_cursor(self.win)[1] - 1
    if mark.replace then
      mark.rows = mark.rows or mark.replace
      local keep = mark.start_row == row and not insert_mode()
      mark.replace = mark.rows
      if keep then
        local layout = (layouts[self.buf] or {})[row]
        local k, x = 0, -1
        if layout then
          local col = vim.api.nvim_win_get_cursor(self.win)[2]
          k, x = fake_cursor(layout, vim.api.nvim_buf_get_lines(self.buf, row, row + 1, false)[1], col)
          k = k + first_fragment(layout) - 1
        end
        mark.replace = cursor_line(mark.rows, k, x)
        self.wrapped_row = row .. ':' .. k .. ':' .. x
        return false
      end
    end
    if not whole[self.buf] and range and range[1] == row and range[2] == row and mark.start_row == row then
      local end_row = mark.opts.end_row or mark.start_row
      local end_col = mark.opts.end_col or mark.start_col
      if not revealed(self.buf, mark.start_row, mark.start_col, end_row, end_col) then
        return hide(self, extmark, nil)
      end
    end
    return hide(self, extmark, range)
  end
  local display = Updater.display
  -- The row's virtual lines hang above the next line shown after the table, which may be below the
  -- window: nvim then skips redrawing them, so redraw the window when the highlighted row changes.
  local highlighted = {} ---@type table<integer, string|false>
  function Updater:display()
    self.wrapped_row = false
    display(self)
    if self.win == vim.api.nvim_get_current_win() then
      hide_cursor(self.wrapped_row ~= false)
    end
    if (highlighted[self.win] or false) ~= self.wrapped_row then
      highlighted[self.win] = self.wrapped_row
      vim.api.nvim__redraw({ win = self.win, valid = false })
    end
  end
end

local function update(buf)
  local config = require('render-markdown.state').get_config(buf)
  if not config then
    return
  end
  local row, col = unpack(vim.api.nvim_win_get_cursor(0))
  row = row - 1
  local indent = #vim.api.nvim_buf_get_lines(buf, row, row + 1, false)[1]:match('^%s*')
  local above, below, concealcursor = 0, 0, 'nvic'
  local block = false
  local ok, node = pcall(vim.treesitter.get_node, { bufnr = buf, pos = { row, indent }, ignore_injections = true })
  while ok and node do
    if node:type() == 'pipe_table' then
      block = true
      if insert_mode() then
        concealcursor = ''
      else
        above, below = -1, -1
      end
      break
    elseif node:type() == 'fenced_code_block' then
      block = true
      local start_row, _, end_row, end_col = node:range()
      if end_col == 0 then
        end_row = end_row - 1
      end
      above, below, concealcursor = row - start_row, end_row - row, ''
      break
    end
    node = node:parent()
  end

  local old = spans[buf] or {}
  local new = block and {} or active_spans(buf, row, col)
  spans[buf] = new
  whole[buf] = block
  config.anti_conceal.above, config.anti_conceal.below = above, below
  config.win_options.concealcursor.rendered = concealcursor

  if not vim.deep_equal(old, new) then
    local rows = { row }
    for _, s in ipairs(vim.list_extend(vim.list_extend({}, old), new)) do
      rows[#rows + 1] = s[1]
      rows[#rows + 1] = s[3]
    end
    vim.api.nvim__redraw({ buf = buf, range = { math.min(unpack(rows)), math.max(unpack(rows)) + 1 }, valid = false })
  end
end

function M.setup()
  override_query()
  record_layouts()
  wrap_hide()
  -- Defined before render-markdown attaches to a buffer, so it runs before its redraw.
  vim.api.nvim_create_autocmd({ 'CursorMoved', 'CursorMovedI', 'ModeChanged', 'BufWinEnter' }, {
    group = vim.api.nvim_create_augroup('md-reveal', {}),
    callback = function(args)
      if vim.bo[args.buf].filetype == 'markdown' then
        update(args.buf)
      end
    end,
  })
  local left_mouse = vim.keycode('<LeftMouse>')
  vim.keymap.set({ 'n', 'i' }, '<LeftMouse>', function()
    if not click_wrapped(vim.fn.getmousepos()) then
      vim.api.nvim_feedkeys(left_mouse, 'n', false)
    end
  end, { desc = 'Click, placed in wrapped markdown table rows' })
  vim.api.nvim_create_autocmd({ 'BufLeave', 'WinLeave' }, {
    group = 'md-reveal',
    callback = function()
      hide_cursor(false)
    end,
  })
end

return M
