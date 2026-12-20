-- Linear's uploads (`uploads.linear.app`) answer 401 without the API key. `resolve` downloads one with
-- the `linear` CLI's token into the cache, once: an upload's URL never changes content, and its
-- signature query, when present, is left out of the cache key.

local M = {}

local UPLOAD_URL = '^https://uploads%.linear%.app/([^?#]+)'
local cache_dir = vim.fn.stdpath('cache') .. '/linear-uploads'
local authorization

local function get_authorization()
  if authorization == nil then
    local res = vim.system({ 'linear', '--no-input', 'auth', 'token' }, { text = true }):wait()
    authorization = res.code == 0 and ('Authorization: ' .. vim.trim(res.stdout)) or false
  end
  return authorization
end

---@return string? path of the downloaded upload, nil when src is not one or the download failed
function M.resolve(src)
  local upload_path = src:match(UPLOAD_URL)
  if not upload_path then
    return nil
  end
  -- Named with the extension of its content type, which snacks picks its converter by.
  local base = cache_dir .. '/' .. upload_path:gsub('/', '-')
  local cached = vim.fn.glob(base .. '.*', false, true)[1]
  if cached then
    return cached
  end
  local header = get_authorization()
  if not header then
    return nil
  end
  vim.fn.mkdir(cache_dir, 'p')
  local part = base .. '.part'
  local res = vim.system({ 'curl', '-fsSL', '--max-time', '10', '-H', header, '-o', part, '-w', '%{content_type}', src }, { text = true }):wait()
  if res.code ~= 0 then
    vim.uv.fs_unlink(part)
    return nil
  end
  local path = base .. '.' .. (res.stdout:match('^image/([%w+-]+)') or 'png'):gsub('%+xml$', '')
  vim.uv.fs_rename(part, path)
  return path
end

return M
