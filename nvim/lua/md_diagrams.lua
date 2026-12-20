-- Diagrams in markdown:
-- - a mermaid block stays drawn while the cursor is in it; `<leader>ug` swaps the buffer's diagrams
--   for their source and back;
-- - projections drawn from hand-written extractions: saving `diagrams/<name>.after.json` redraws
--   `diagrams/<name>.png`, a diff against `<name>.before.json` when it exists, and refreshes the
--   images of the markdown buffers. The renderer is the schema's name (`architecture/v0`).

local M = {}

-- snacks hides a concealing image while the cursor is on its lines; a chart is shown again.
local function keep_charts_drawn()
  local Inline = require('snacks.image.inline')
  local conceal = Inline.conceal
  function Inline:conceal()
    conceal(self)
    for _, placement in pairs(self.imgs) do
      if placement.opts.type == 'chart' then
        placement:show()
      end
    end
  end
end

-- With `vim.b.md_diagram_source` set, snacks finds no chart in the buffer, so it drops their images
-- and the source they concealed shows.
local function filter_charts()
  local find_visible = Snacks.image.doc.find_visible
  Snacks.image.doc.find_visible = function(buf, cb, ...)
    if not vim.b[buf].md_diagram_source then
      return find_visible(buf, cb, ...)
    end
    return find_visible(buf, function(imgs)
      cb(vim.tbl_filter(function(img)
        return img.type ~= 'chart'
      end, imgs))
    end, ...)
  end
end

function M.toggle_source()
  local buf = vim.api.nvim_get_current_buf()
  vim.b[buf].md_diagram_source = not vim.b[buf].md_diagram_source
  vim.api.nvim_exec_autocmds('WinScrolled', { buffer = buf })
end

local RENDER_SCRIPT = vim.fn.expand('~/codspeed/platform/.agents/skills/write-spec/scripts/render-projection.sh')

-- snacks keys images by file path, so a redrawn PNG needs its cache and placements dropped.
local function refresh_images()
  require('snacks.image.image').clear()
  for _, buf in ipairs(vim.api.nvim_list_bufs()) do
    if vim.b[buf].snacks_image_attached then
      Snacks.image.placement.clean(buf)
      vim.api.nvim_exec_autocmds('BufWritePost', { buffer = buf })
    end
  end
end

local function render(after_path)
  local ok, extraction = pcall(vim.json.decode, table.concat(vim.fn.readfile(after_path), '\n'))
  local renderer = ok and type(extraction.schema) == 'string' and extraction.schema:match('^([%w-]+)/')
  if not renderer then
    return vim.notify('projection: no `schema` in ' .. after_path, vim.log.levels.ERROR)
  end
  local base = after_path:gsub('%.after%.json$', '')
  local cmd = { RENDER_SCRIPT, renderer, base .. '.png', after_path }
  if vim.uv.fs_stat(base .. '.before.json') then
    cmd[#cmd + 1] = base .. '.before.json'
  end
  vim.system(cmd, { text = true }, function(res)
    vim.schedule(function()
      if res.code ~= 0 then
        return vim.notify('projection: ' .. vim.trim(res.stderr), vim.log.levels.ERROR)
      end
      refresh_images()
    end)
  end)
end

function M.setup()
  -- plugin/snacks.lua loads after this module's caller.
  vim.schedule(function()
    keep_charts_drawn()
    filter_charts()
  end)
  vim.keymap.set('n', '<leader>ug', M.toggle_source, { desc = 'Toggle diagram source' })
  vim.api.nvim_create_autocmd('BufWritePost', {
    group = vim.api.nvim_create_augroup('md_diagrams', { clear = true }),
    pattern = '*/diagrams/*.after.json',
    callback = function(args)
      render(vim.api.nvim_buf_get_name(args.buf))
    end,
  })
end

return M
