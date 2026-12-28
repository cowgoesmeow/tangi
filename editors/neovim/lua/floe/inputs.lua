local M = {}
function M.snapshot(root)
  local files, seen = {}, {}
  local directories, walk = {}, nil
  local function visit(path)
    path = vim.fs.normalize(path)
    if seen[path] then return end
    seen[path] = true
    local file = io.open(path, 'rb')
    if not file then files[path] = false; return end
    local source = file:read('*a'); file:close()
    files[path] = source
    local real = (vim.uv or vim.loop).fs_realpath(path)
    if real then files[real] = source end
    for dependency in source:gmatch([=[["']([^"']+)["']]=]) do
      if dependency:sub(1, 1) ~= '.' then
        local name = dependency:match('^(@[^/]+/[^/]+)') or dependency:match('^([^/]+)')
        local dir = vim.fs.dirname(path)
        while name and dir do
          local link = dir .. '/node_modules/' .. name
          local stat = (vim.uv or vim.loop).fs_lstat(link)
          if stat then
            if stat.type == 'link' then
              local target = (vim.uv or vim.loop).fs_realpath(link)
              if target then walk(target) end
            end
            break
          end
          local parent = vim.fs.dirname(dir)
          if parent == dir then break end
          dir = parent
        end
      else
        local base = vim.fs.normalize(vim.fs.dirname(path) .. '/' .. dependency)
        local found = false
        if base:sub(-3) == '.js' then
          for _, suffix in ipairs({ '.fl', '.ts', '.tsx' }) do
            local candidate = base:sub(1, -4) .. suffix
            local stat = (vim.uv or vim.loop).fs_stat(candidate)
            if stat and stat.type == 'file' then visit(candidate); found = true; break end
          end
        end
        for _, suffix in ipairs(found and {} or { '', '.fl', '.ts', '.tsx', '.js', '.json', '/index.fl', '/index.ts' }) do
          local candidate = base .. suffix
          local stat = (vim.uv or vim.loop).fs_stat(candidate)
          if stat and stat.type == 'file' then visit(candidate); found = true; break end
        end
        if not found then files[base] = false end
      end
    end
  end
  walk = function(dir)
    local canonical = (vim.uv or vim.loop).fs_realpath(dir)
    if not canonical or directories[canonical] then return end
    directories[canonical] = true
    local output = dir .. '/.floe'
    local manifest = io.open(dir .. '/package.json', 'rb')
    if manifest then
      local ok, package = pcall(vim.json.decode, manifest:read('*a')); manifest:close()
      if ok and type(package.floe) == 'table' and type(package.floe.outDir) == 'string' then
        output = vim.fs.normalize(dir .. '/' .. package.floe.outDir)
      end
    end
    local scan = (vim.uv or vim.loop).fs_scandir(dir)
    if not scan then return end
    while true do
      local name, kind = (vim.uv or vim.loop).fs_scandir_next(scan)
      if not name then break end
      if name ~= 'node_modules' and name ~= '.git' and name ~= '.jj' and name ~= '.floe' and name ~= 'target' and name ~= 'dist'
        and vim.fs.normalize(dir .. '/' .. name) ~= output then
        local path = dir .. '/' .. name
        if kind == 'directory' then walk(path)
        elseif name:match('%.fl$') or name:match('%.tsx?$') or name:match('%.jsx?$') or name:match('%.json$')
          or name == 'mise.toml' or name == '.mise.toml' or name == '.tool-versions' then visit(path) end
      end
    end
  end
  walk(root)
  return files
end
function M.same(a, b)
  for path, source in pairs(a) do if b[path] ~= source then return false end end
  for path, source in pairs(b) do if a[path] ~= source then return false end end
  return true
end
return M
