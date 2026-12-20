-- Lists in markdown buffers: Enter and `o` continue the item's list (a task list with an open
-- `[ ]`, a numbered one with the next number), Enter on an empty item ends the list, and
-- `<leader>x` checks or unchecks the item's task box, adding one to a plain item.

local M = {}

---@return { indent: string, marker: string, box?: string, content: string, prefix: integer }?
local function parse(line)
  local indent, bullet, rest = line:match('^(%s*)([-*+])%s(.*)$')
  local marker
  if bullet then
    marker = bullet .. ' '
  else
    local number, delim
    indent, number, delim, rest = line:match('^(%s*)(%d+)([.)])%s(.*)$')
    if not number then
      return nil
    end
    marker = number .. delim .. ' '
  end
  local box, content = rest:match('^%[(.)%]%s?(.*)$')
  local prefix = #line - #(content or rest)
  return { indent = indent, marker = marker, box = box, content = content or rest, prefix = prefix }
end

local function next_marker(item)
  local number, delim = item.marker:match('^(%d+)([.)])')
  local marker = number and (tonumber(number) + 1) .. delim .. ' ' or item.marker
  return item.indent .. marker .. (item.box and '[ ] ' or '')
end

-- Splits the line at `col`, the second part starting a new item.
local function continue(col)
  local row = vim.api.nvim_win_get_cursor(0)[1]
  local line = vim.api.nvim_get_current_line()
  local item = assert(parse(line))
  if item.content == '' and col >= #line then
    vim.api.nvim_set_current_line('')
    return
  end
  local prefix = next_marker(item)
  vim.api.nvim_buf_set_lines(0, row - 1, row, false, { line:sub(1, col), prefix .. line:sub(col + 1) })
  vim.api.nvim_win_set_cursor(0, { row + 1, #prefix })
end

local function toggle()
  local line = vim.api.nvim_get_current_line()
  local item = parse(line)
  if not item then
    return
  end
  local at = #item.indent + #item.marker
  if item.box then
    local box = item.box == ' ' and '[x]' or '[ ]'
    vim.api.nvim_set_current_line(line:sub(1, at) .. box .. line:sub(at + 4))
  else
    vim.api.nvim_set_current_line(line:sub(1, at) .. '[ ] ' .. line:sub(at + 1))
  end
end

function M.enter()
  continue(vim.api.nvim_win_get_cursor(0)[2])
end

function M.open()
  continue(#vim.api.nvim_get_current_line())
  vim.cmd('startinsert!')
end

function M.attach(buf)
  local function on_item(keys, action)
    return function()
      return parse(vim.api.nvim_get_current_line()) and ('<Cmd>lua require("md_lists").%s()<CR>'):format(action) or keys
    end
  end
  vim.keymap.set('i', '<CR>', on_item('<CR>', 'enter'), { buffer = buf, expr = true, desc = 'Continue the list' })
  vim.keymap.set('n', 'o', on_item('o', 'open'), { buffer = buf, expr = true, desc = 'Open a line, continuing the list' })
  vim.keymap.set('n', '<leader>x', toggle, { buffer = buf, desc = 'Toggle the task box' })
end

return M
