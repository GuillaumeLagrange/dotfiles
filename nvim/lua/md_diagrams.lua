-- Diagrams in markdown:
-- - a mermaid block stays drawn while the cursor is in it; `<leader>ug` swaps the buffer's diagrams
--   for their source and back;
-- - projections drawn from hand-written extractions: saving `diagrams/<name>.after.json` redraws
--   `diagrams/<name>.png` from the `<name>.cmp.json` it saves, a diff against `<name>.before.json`
--   when it exists. The renderer is the schema's name (`architecture/v0`);
-- - a PNG that changes on disk, whoever redraws it, is redrawn in the markdown buffers.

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

-- A chart wider than a wrapped window is drawn as virtual lines under its first line, its source
-- concealed to blank lines; those lines are hidden too, so the diagram replaces the block.
local function hide_chart_source()
  local Placement = require('snacks.image.placement')
  local render = Placement._render
  function Placement:_render(extmarks)
    local range = self.opts.range
    local is_chart_below = self.opts.type == 'chart'
      and self.opts.conceal
      and not self.hidden
      and range
      and range[3] > range[1]
      and #extmarks == 1
      and extmarks[1].virt_lines
      and extmarks[1].row == range[1] - 1
    if is_chart_below then
      extmarks[#extmarks + 1] = { row = range[1], end_row = range[3] - 1, col = 0, conceal_lines = '' }
    end
    return render(self, extmarks)
  end
end

-- With `vim.b.md_diagram_source` set, snacks finds no chart in the buffer, so it drops their images
-- and the source they concealed shows. With `vim.b.mdview_plain`, it finds no image at all: the
-- page of lua/mdview.lua draws them.
local function filter_images()
  local find_visible = Snacks.image.doc.find_visible
  Snacks.image.doc.find_visible = function(buf, cb, ...)
    if vim.b[buf].mdview_plain then
      return cb({})
    end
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

local SAVE_SCRIPT = vim.fn.expand('~/codspeed/platform/.agents/skills/write-spec/scripts/save-projection.sh')

-- Arguments: the save script, <name>'s path, then the renderer and extractions. `projections` never
-- overwrites an image, so it draws into a fresh folder.
local RENDER_COMMAND = [[
set -euo pipefail
save_script=$1 base=$2 renderer=$3
shift 3
"$save_script" "$renderer" "$base.cmp.json" "$@" >/dev/null
work_dir=$(mktemp -d)
trap 'rm -rf "$work_dir"' EXIT
projections show --from "$base.cmp.json" --png "$work_dir/image.png" >/dev/null
mv -f "$work_dir/image.png" "$base.png"
]]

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

local PNG_POLL_MS = 1000
local png_watchers = {} ---@type table<string, uv.uv_fs_poll_t>

local function watch_png(path)
  if png_watchers[path] then
    return
  end
  local watcher = assert(vim.uv.new_fs_poll())
  png_watchers[path] = watcher
  watcher:start(path, PNG_POLL_MS, function(err)
    -- An error is a missing file: the poll reports it again once it is back.
    if not err then
      vim.schedule(refresh_images)
    end
  end)
end

-- snacks caches a PNG's size on disk by path: a size older than the PNG is dropped, or a redrawn
-- image would be stretched to its former size, even after a restart.
local function reload_changed_pngs()
  local Convert = require('snacks.image.convert')
  local convert = Convert.convert
  function Convert.convert(opts)
    local conversion = convert(opts)
    local png = conversion.file == conversion.src and vim.uv.fs_stat(conversion.src)
    if png then
      watch_png(conversion.src)
      for _, step in ipairs(conversion.steps) do
        local size = step.name == 'identify' and vim.uv.fs_stat(step.file)
        if size and size.mtime.sec <= png.mtime.sec then
          vim.uv.fs_unlink(step.file)
          step.done = false
        end
      end
    end
    return conversion
  end
end

local function render(after_path)
  local ok, extraction = pcall(vim.json.decode, table.concat(vim.fn.readfile(after_path), '\n'))
  local renderer = ok and type(extraction.schema) == 'string' and extraction.schema:match('^([%w-]+)/')
  if not renderer then
    return vim.notify('projection: no `schema` in ' .. after_path, vim.log.levels.ERROR)
  end
  local base = after_path:gsub('%.after%.json$', '')
  local cmd = { 'bash', '-c', RENDER_COMMAND, 'render', SAVE_SCRIPT, base, renderer, after_path }
  if vim.uv.fs_stat(base .. '.before.json') then
    cmd[#cmd + 1] = base .. '.before.json'
  end
  vim.system(cmd, { text = true }, function(res)
    vim.schedule(function()
      if res.code ~= 0 then
        vim.notify('projection: ' .. vim.trim(res.stderr), vim.log.levels.ERROR)
      end
    end)
  end)
end

function M.setup()
  -- plugin/snacks.lua loads after this module's caller.
  vim.schedule(function()
    keep_charts_drawn()
    hide_chart_source()
    filter_images()
    reload_changed_pngs()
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
