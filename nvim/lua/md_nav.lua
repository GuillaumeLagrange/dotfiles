-- Navigation in long markdown documents: a picker over the sections, fuzzy on the whole heading
-- path, previewed in place.

local M = {}

local HEADING_QUERY = vim.treesitter.query.parse('markdown', '(atx_heading) @heading')
local HEADING_PREFIX = '^%s*(#+)%s*'

---@return { row: integer, level: integer, title: string, path: string }[]
local function headings(buf)
  local parser = vim.treesitter.get_parser(buf, 'markdown', { error = false })
  if not parser then
    return {}
  end
  local root = parser:parse()[1]:root()
  local items, parents = {}, {}
  for _, node in HEADING_QUERY:iter_captures(root, buf) do
    local row = node:start()
    local line = vim.api.nvim_buf_get_lines(buf, row, row + 1, false)[1] or ''
    local marks = line:match(HEADING_PREFIX) or '#'
    local level = #marks
    local title = vim.trim(line:gsub(HEADING_PREFIX, ''))
    parents[level] = title
    for deeper = level + 1, 6 do
      parents[deeper] = nil
    end
    -- A heading may skip levels (`#` then `###`), which leaves holes in `parents`.
    local path = {}
    for parent_level = 1, level do
      path[#path + 1] = parents[parent_level]
    end
    items[#items + 1] = { row = row + 1, level = level, title = title, path = table.concat(path, ' › ') }
  end
  return items
end

function M.pick_section()
  local buf = vim.api.nvim_get_current_buf()
  local cursor_row = vim.api.nvim_win_get_cursor(0)[1]
  local items, current = {}, 1
  for index, heading in ipairs(headings(buf)) do
    items[index] = {
      buf = buf,
      text = heading.path,
      title = heading.title,
      level = heading.level,
      pos = { heading.row, 0 },
    }
    if heading.row <= cursor_row then
      current = index
    end
  end
  if #items == 0 then
    return vim.notify('No headings in this buffer', vim.log.levels.WARN)
  end
  Snacks.picker({
    title = 'Sections',
    items = items,
    layout = { preview = 'main', preset = 'ivy' },
    main = { current = true },
    matcher = { sort_empty = false },
    format = function(item)
      return {
        { string.rep('  ', item.level - 1) },
        { item.title, 'RenderMarkdownH' .. math.min(item.level, 6) },
      }
    end,
    on_show = function(picker)
      picker.list:view(current)
    end,
  })
end

function M.setup()
  vim.keymap.set('n', '<leader>so', M.pick_section, { desc = 'Sections' })
end

return M
