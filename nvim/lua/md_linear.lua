-- Linear's collapsible section, `>>> Title` … `>>>`, which render-markdown reads as a quote nested
-- three deep: shown as a fold header, its content in a fold that starts closed (`za` on the header
-- toggles it).

local M = {}

local ns = vim.api.nvim_create_namespace('md_linear')
local OPENER = '^>>>%s*(%S.*)$'
local CLOSER = '^>>>%s*$'
-- Above render-markdown's marks (4096), whose quote markers it draws over `>>>`.
local PRIORITY = 5000

---@type table<integer, { tick: integer, depth: integer[], openers: table<integer, boolean> }>
local blocks_cache = {}

-- Per line (1-based), how many sections contain it: from the line after `>>> Title` to its `>>>`.
local function get_blocks(buf)
  local tick = vim.api.nvim_buf_get_changedtick(buf)
  local cached = blocks_cache[buf]
  if cached and cached.tick == tick then
    return cached
  end
  local depth, openers, level = {}, {}, 0
  for lnum, line in ipairs(vim.api.nvim_buf_get_lines(buf, 0, -1, false)) do
    if line:match(OPENER) then
      depth[lnum] = level
      openers[lnum] = true
      level = level + 1
    elseif level > 0 and line:match(CLOSER) then
      depth[lnum] = level
      level = level - 1
    else
      depth[lnum] = level
    end
  end
  blocks_cache[buf] = { tick = tick, depth = depth, openers = openers }
  return blocks_cache[buf]
end

function M.foldexpr()
  local base = require('utils').foldexpr()
  local lnum = vim.v.lnum
  local blocks = get_blocks(vim.api.nvim_get_current_buf())
  local depth = blocks.depth[lnum] or 0
  local prefix, level = base:match('^([<>]?)(%d+)$')
  if depth == 0 or not level then
    return base
  end
  if blocks.openers[lnum - 1] then
    return '>' .. (tonumber(level) + depth)
  end
  return prefix .. (tonumber(level) + depth)
end

function M.foldtext()
  local hidden_lines = vim.v.foldend - vim.v.foldstart + 1
  return { { ('  ⋯ %d lines'):format(hidden_lines), 'Comment' } }
end

local function render(buf)
  vim.api.nvim_buf_clear_namespace(buf, ns, 0, -1)
  local win = vim.fn.bufwinid(buf)
  local cursor = win ~= -1 and vim.api.nvim_win_get_cursor(win) or { 0, 0 }
  local inserting = vim.api.nvim_get_mode().mode:sub(1, 1) == 'i'
  for row, line in ipairs(vim.api.nvim_buf_get_lines(buf, 0, -1, false)) do
    if line:sub(1, 3) == '>>>' and not (row == cursor[1] and inserting) then
      local title_col = line:match(OPENER) and line:find('%S', 4)
      if title_col then
        local is_closed = win ~= -1 and vim.api.nvim_win_call(win, function()
          return vim.fn.foldclosed(row + 1) ~= -1
        end)
        vim.api.nvim_buf_set_extmark(buf, ns, row - 1, 0, {
          virt_text = { { (is_closed and '▸' or '▾') .. (' '):rep(title_col - 2), 'RenderMarkdownH4' } },
          virt_text_pos = 'overlay',
          priority = PRIORITY,
        })
        vim.api.nvim_buf_set_extmark(buf, ns, row - 1, title_col - 1, {
          end_col = #line,
          hl_group = 'RenderMarkdownH4',
          priority = PRIORITY,
        })
      elseif line:match(CLOSER) then
        vim.api.nvim_buf_set_extmark(buf, ns, row - 1, 0, {
          virt_text = { { '╰─', 'NonText' } },
          virt_text_pos = 'overlay',
          priority = PRIORITY,
        })
      end
    end
  end
end

-- Sections start closed, once per window and buffer.
local function close_sections(win, buf)
  local closed = vim.w[win].md_linear_closed or {}
  if closed[tostring(buf)] then
    return
  end
  closed[tostring(buf)] = true
  vim.w[win].md_linear_closed = closed
  vim.api.nvim_win_call(win, function()
    for lnum in pairs(get_blocks(buf).openers) do
      pcall(vim.cmd, (lnum + 1) .. 'foldclose')
    end
  end)
end

local function toggle_section()
  local lnum = vim.fn.line('.')
  if not get_blocks(0).openers[lnum] then
    return vim.cmd('normal! za')
  end
  local is_closed = vim.fn.foldclosed(lnum + 1) ~= -1
  pcall(vim.cmd, (lnum + 1) .. (is_closed and 'foldopen' or 'foldclose'))
  render(vim.api.nvim_get_current_buf())
end

local function attach(buf)
  if vim.b[buf].md_linear then
    return
  end
  vim.b[buf].md_linear = true
  vim.keymap.set('n', 'za', toggle_section, { buffer = buf, desc = 'Toggle fold or Linear section' })
  local group = vim.api.nvim_create_augroup('md_linear_' .. buf, { clear = true })
  -- The cursor row matters only in insert mode, which shows its `>>>` raw.
  vim.api.nvim_create_autocmd({ 'TextChanged', 'TextChangedI', 'CursorMovedI', 'InsertEnter', 'InsertLeave' }, {
    group = group,
    buffer = buf,
    callback = function()
      render(buf)
    end,
  })
  vim.api.nvim_create_autocmd('BufWipeout', {
    group = group,
    buffer = buf,
    callback = function()
      blocks_cache[buf] = nil
    end,
  })
end

local function on_window(buf)
  if vim.bo[buf].filetype ~= 'markdown' then
    return
  end
  attach(buf)
  local win = vim.api.nvim_get_current_win()
  vim.wo[win][0].foldexpr = "v:lua.require('md_linear').foldexpr()"
  vim.wo[win][0].foldtext = "v:lua.require('md_linear').foldtext()"
  close_sections(win, buf)
  render(buf)
end

function M.setup()
  vim.api.nvim_create_autocmd({ 'FileType', 'BufWinEnter' }, {
    group = vim.api.nvim_create_augroup('md_linear', { clear = true }),
    callback = function(args)
      on_window(args.buf)
    end,
  })
end

return M
