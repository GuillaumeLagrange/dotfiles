-- The image or diagram nearest to the cursor in a float over the whole editor. `+`/`-` zoom, `hjkl`
-- pan, `0` fits it again, `o` opens it in the system
-- viewer, `q` closes.
--
-- snacks never draws an image larger than its natural size, so each view is a crop written with a
-- 1 DPI density: its natural size exceeds any window, and snacks fits it to the float.

local M = {}

local CACHE_DIR = vim.fn.stdpath('cache') .. '/md_zoom'
local ZOOM_STEP = 1.5
local MAX_ZOOM = 8
-- Fraction of the visible region one pan key moves.
local PAN_STEP = 0.25
local ATTACH_DELAY_MS = 150

---@class md_zoom.View
---@field file string the full-resolution image
---@field width integer
---@field height integer
---@field zoom number
---@field center_x number 0..1
---@field center_y number 0..1

-- The region shown: the image shrunk by the zoom, then widened or heightened to the editor's shape
-- as far as the image goes, so a zoomed view fills the screen.
local function get_crop_size(view)
  local crop_width, crop_height = view.width / view.zoom, view.height / view.zoom
  if view.zoom > 1 then
    local terminal = Snacks.image.terminal.size()
    local screen_aspect = (vim.o.columns * terminal.cell_width) / (vim.o.lines * terminal.cell_height)
    if crop_width / crop_height < screen_aspect then
      crop_width = math.min(view.width, crop_height * screen_aspect)
    else
      crop_height = math.min(view.height, crop_width / screen_aspect)
    end
  end
  return math.floor(crop_width), math.floor(crop_height)
end

local CRC_TABLE = {}
for index = 0, 255 do
  local crc = index
  for _ = 1, 8 do
    crc = bit.band(crc, 1) == 1 and bit.bxor(bit.rshift(crc, 1), 0xEDB88320) or bit.rshift(crc, 1)
  end
  CRC_TABLE[index] = crc
end

local function png_chunk(kind, data)
  local crc = 0xFFFFFFFF
  for index = 1, #kind + #data do
    local byte = index <= #kind and kind:byte(index) or data:byte(index - #kind)
    crc = bit.bxor(bit.rshift(crc, 8), CRC_TABLE[bit.band(bit.bxor(crc, byte), 0xFF)])
  end
  local function u32(value)
    return string.char(
      bit.band(bit.rshift(value, 24), 0xFF),
      bit.band(bit.rshift(value, 16), 0xFF),
      bit.band(bit.rshift(value, 8), 0xFF),
      bit.band(value, 0xFF)
    )
  end
  return u32(#data) .. kind .. data .. u32(bit.bnot(crc))
end

-- The whole PNG with its density set to 1 DPI by swapping its pHYs chunk: no decoding, unlike magick.
local function write_full_view(source, path)
  local source_file = assert(io.open(source, 'rb'))
  local png = source_file:read('*a')
  source_file:close()
  local chunks, offset = { png:sub(1, 8) }, 9
  while offset <= #png do
    local length = png:byte(offset) * 2 ^ 24 + png:byte(offset + 1) * 2 ^ 16 + png:byte(offset + 2) * 2 ^ 8 + png:byte(offset + 3)
    local kind = png:sub(offset + 4, offset + 7)
    if kind ~= 'pHYs' then
      chunks[#chunks + 1] = png:sub(offset, offset + 11 + length)
    end
    if kind == 'IHDR' then
      -- 39 pixels per metre is 1 DPI.
      chunks[#chunks + 1] = png_chunk('pHYs', '\0\0\0\39\0\0\0\39\1')
    end
    offset = offset + 12 + length
  end
  local file = assert(io.open(path, 'wb'))
  file:write(table.concat(chunks))
  file:close()
end

local function write_view(view)
  local crop_width, crop_height = get_crop_size(view)
  local left = math.floor(view.center_x * view.width - crop_width / 2)
  local top = math.floor(view.center_y * view.height - crop_height / 2)
  local name = ('%s-%dx%d+%d+%d.png'):format(vim.fn.sha256(view.file):sub(1, 12), crop_width, crop_height, left, top)
  local path = CACHE_DIR .. '/' .. name
  local is_whole_png = crop_width == view.width and crop_height == view.height and view.file:match('%.png$')
  if not vim.uv.fs_stat(path) and is_whole_png then
    vim.fn.mkdir(CACHE_DIR, 'p')
    write_full_view(view.file, path)
  elseif not vim.uv.fs_stat(path) then
    vim.fn.mkdir(CACHE_DIR, 'p')
    local geometry = ('%dx%d+%d+%d'):format(crop_width, crop_height, left, top)
    local res = vim.system({ 'magick', view.file, '-crop', geometry, '+repage', '-units', 'PixelsPerInch', '-density', '1', path }):wait()
    if res.code ~= 0 then
      vim.notify('md_zoom: ' .. vim.trim(res.stderr or ''), vim.log.levels.ERROR)
      return nil
    end
  end
  return path
end

-- Keeps the visible region inside the image.
local function clamp(view)
  view.zoom = math.max(1, math.min(MAX_ZOOM, view.zoom))
  local crop_width, crop_height = get_crop_size(view)
  local half_x, half_y = crop_width / view.width / 2, crop_height / view.height / 2
  view.center_x = math.max(half_x, math.min(1 - half_x, view.center_x))
  view.center_y = math.max(half_y, math.min(1 - half_y, view.center_y))
end

-- A PNG's size from its IHDR chunk; other formats through magick.
local function get_image_size(file)
  local handle = io.open(file, 'rb')
  local header = handle and handle:read(24) or ''
  if handle then
    handle:close()
  end
  if header:sub(2, 4) == 'PNG' and header:sub(13, 16) == 'IHDR' then
    local function u32(at)
      return header:byte(at) * 2 ^ 24 + header:byte(at + 1) * 2 ^ 16 + header:byte(at + 2) * 2 ^ 8 + header:byte(at + 3)
    end
    return u32(17), u32(21)
  end
  local res = vim.system({ 'magick', 'identify', '-format', '%w %h', file .. '[0]' }, { text = true }):wait()
  local width, height = (res.stdout or ''):match('^(%d+) (%d+)')
  return tonumber(width), tonumber(height)
end

-- What snacks' `magick identify` step would store for a view, written first so snacks skips the
-- ~200 ms spawn: every view is a 1 DPI PNG whose size is in its header.
local function write_identify_cache(link)
  local width, height = get_image_size(link)
  for _, step in ipairs(require('snacks.image.convert').convert({ src = link }).steps) do
    if step.name == 'identify' then
      local file = assert(io.open(step.file, 'w'))
      file:write(('PNG %dx%d 1x1'):format(width, height))
      file:close()
      return step.file
    end
  end
end

local function open_viewer(file)
  local width, height = get_image_size(file)
  if not width then
    return vim.notify('md_zoom: cannot read ' .. file, vim.log.levels.ERROR)
  end
  ---@type md_zoom.View
  local view = { file = file, width = width, height = height, zoom = 1, center_x = 0.5, center_y = 0.5 }

  -- A plain float: Snacks.win moves out any buffer put in its window.
  local placeholder_buf = vim.api.nvim_create_buf(false, true)
  vim.bo[placeholder_buf].bufhidden = 'wipe'
  local win = vim.api.nvim_open_win(placeholder_buf, true, {
    relative = 'editor',
    row = 0,
    col = 0,
    width = vim.o.columns,
    height = vim.o.lines - vim.o.cmdheight,
    style = 'minimal',
    border = 'none',
    zindex = 100,
  })

  local keys ---@type table<string, function>

  -- snacks leaves a replaced image drawn, and never loads again a path it showed once: each view
  -- gets a new buffer (the old one is wiped with its image) and a new hard link to its cached crop.
  local links_dir = ('%s/links-%d'):format(CACHE_DIR, vim.uv.hrtime())
  vim.fn.mkdir(links_dir, 'p')
  local shown_path, link_count, identify_files = nil, 0, {}
  local function attach()
    local path = write_view(view)
    if not path or path == shown_path or not vim.api.nvim_win_is_valid(win) then
      return
    end
    shown_path = path
    link_count = link_count + 1
    local link = ('%s/%d.png'):format(links_dir, link_count)
    vim.uv.fs_link(path, link)
    local buf = vim.api.nvim_create_buf(false, true)
    vim.bo[buf].bufhidden = 'wipe'
    for lhs, rhs in pairs(keys) do
      vim.keymap.set('n', lhs, rhs, { buffer = buf, nowait = true })
    end
    vim.api.nvim_win_set_buf(win, buf)
    identify_files[#identify_files + 1] = write_identify_cache(link)
    Snacks.image.buf.attach(buf, { src = link })
  end
  -- A burst of keys draws only its last view.
  local attach_timer = assert(vim.uv.new_timer())
  local function show()
    clamp(view)
    attach_timer:start(ATTACH_DELAY_MS, 0, vim.schedule_wrap(attach))
  end
  local function zoom(factor)
    view.zoom = view.zoom * factor
    show()
  end
  local function pan(dx, dy)
    view.center_x = view.center_x + dx * PAN_STEP / view.zoom
    view.center_y = view.center_y + dy * PAN_STEP / view.zoom
    show()
  end
  local function close()
    vim.api.nvim_win_close(win, true)
  end

  keys = {
    ['+'] = function()
      zoom(ZOOM_STEP)
    end,
    ['='] = function()
      zoom(ZOOM_STEP)
    end,
    ['-'] = function()
      zoom(1 / ZOOM_STEP)
    end,
    ['0'] = function()
      view.zoom, view.center_x, view.center_y = 1, 0.5, 0.5
      show()
    end,
    h = function()
      pan(-1, 0)
    end,
    l = function()
      pan(1, 0)
    end,
    k = function()
      pan(0, -1)
    end,
    j = function()
      pan(0, 1)
    end,
    o = function()
      vim.ui.open(view.file)
    end,
    q = close,
    ['<Esc>'] = close,
  }
  local group = vim.api.nvim_create_augroup('md_zoom', { clear = true })
  vim.api.nvim_create_autocmd('VimResized', {
    group = group,
    callback = function()
      vim.api.nvim_win_set_config(win, {
        relative = 'editor',
        row = 0,
        col = 0,
        width = vim.o.columns,
        height = vim.o.lines - vim.o.cmdheight,
      })
      shown_path = nil
      show()
    end,
  })
  vim.api.nvim_create_autocmd('WinClosed', {
    group = group,
    pattern = tostring(win),
    once = true,
    callback = function(event)
      -- snacks deletes a wiped buffer's image seconds later.
      Snacks.image.placement.clean(event.buf)
      vim.api.nvim_del_augroup_by_id(group)
      attach_timer:close()
      vim.fn.delete(links_dir, 'rf')
      for _, file in ipairs(identify_files) do
        vim.fn.delete(file)
      end
    end,
  })
  attach()
end

-- The image whose lines hold the cursor, else the one nearest to it in the window.
local function find_image(cb)
  local cursor_row = vim.api.nvim_win_get_cursor(0)[1]
  local from, to = vim.fn.line('w0'), vim.fn.line('w$')
  Snacks.image.doc.find(vim.api.nvim_get_current_buf(), function(imgs)
    local nearest_src, nearest_distance = nil, math.huge
    for _, img in ipairs(imgs) do
      local first_row = img.range and img.range[1] or img.pos[1]
      local last_row = img.range and img.range[3] or img.pos[1]
      local distance = math.max(first_row - cursor_row, cursor_row - last_row, 0)
      if distance < nearest_distance then
        nearest_src, nearest_distance = img.src, distance
      end
    end
    cb(nearest_src)
  end, { from = from, to = to + 1 })
end

function M.open()
  find_image(function(src)
    if not src then
      return vim.notify('No image or diagram in the window', vim.log.levels.WARN)
    end
    local convert = require('snacks.image.convert').convert({
      src = src,
      on_done = vim.schedule_wrap(function(convert)
        if convert:error() then
          return vim.notify('md_zoom: ' .. tostring(convert:error()), vim.log.levels.ERROR)
        end
        open_viewer(convert.file)
      end),
    })
    convert:run()
  end)
end

return M
