local M = {}
local uv = vim.uv or vim.loop
local ignored = { node_modules = true, ['.git'] = true, ['.jj'] = true, ['.tangi'] = true, target = true, dist = true }
local cancelled = {}
local function source_file(path)
  local name = vim.fs.basename(path)
  return name:match('%.tg$') or name:match('%.tsx?$') or name:match('%.jsx?$') or name:match('%.jsonc?$')
    or name == 'mise.toml' or name == '.mise.toml' or name == '.tool-versions'
end
local function within(root, path) return path == root or path:sub(1, #root + 1) == root .. '/' end
local function signature(stat)
  if not stat then return false end
  return table.concat({ stat.dev, stat.ino, stat.mode, stat.size, stat.mtime.sec, stat.mtime.nsec, stat.ctime.sec, stat.ctime.nsec }, ':')
end
local function async(body, done, is_cancelled)
  local thread, resume
  local function await(operation, ...)
    local descriptor_operation = operation == uv.fs_open or operation == uv.fs_fstat or operation == uv.fs_read or operation == uv.fs_close
    if not descriptor_operation and is_cancelled and is_cancelled() then error(cancelled, 0) end
    local arguments = { ... }
    arguments[#arguments + 1] = function(err, value)
      vim.schedule(function() resume(err, value) end)
    end
    operation(unpack(arguments))
    local err, value = coroutine.yield()
    if not descriptor_operation and is_cancelled and is_cancelled() then error(cancelled, 0) end
    return err, value
  end
  thread = coroutine.create(function() return body(await) end)
  resume = function(...)
    local ok, value = coroutine.resume(thread, ...)
    if not ok then
      if value == cancelled then done(nil) else done(value) end
    elseif coroutine.status(thread) == 'dead' then done(nil, value) end
  end
  resume()
end
local function candidates(base)
  local result = {}
  local function add(path) result[#result + 1] = path end
  if base:match('%.tg$') then add(base) else add(base .. '.tg'); add(base .. '/index.tg') end
  if base:match('%.tsx?$') then add(base) end
  local stem = base:gsub('%.jsx?$', ''):gsub('%.tsx?$', '')
  for _, suffix in ipairs({ '.ts', '.tsx', '.d.ts' }) do add(stem .. suffix) end
  for _, suffix in ipairs({ '/index.ts', '/index.tsx', '/index.d.ts', '', '.js', '.json' }) do add(base .. suffix) end
  return result
end

-- All filesystem discovery and validation uses libuv callbacks. Source bytes are
-- read once; final publication checks only tracked metadata and directory names.
function M.track(root, done, is_cancelled)
  async(function(await)
    local files, directories, visited, output_cache, outputs = {}, {}, {}, {}, {}
    local links = {}
    local function stat(path)
      local err, value = await(uv.fs_stat, path)
      if err and not err:match('ENOENT') and not err:match('ENOTDIR') then error(err) end
      return value
    end
    local function read(path)
      local err, fd = await(uv.fs_open, path, 'r', 438)
      if err then
        if err:match('ENOENT') or err:match('ENOTDIR') then return end
        error(err)
      end
      local stat_err, info = await(uv.fs_fstat, fd)
      local read_err, source
      if info then read_err, source = await(uv.fs_read, fd, info.size, 0) end
      await(uv.fs_close, fd)
      if stat_err or read_err then error(stat_err or read_err) end
      return source
    end
    local function output_for(dir)
      if output_cache[dir] ~= nil then return output_cache[dir] end
      local source = read(dir .. '/package.json')
      local output
      if source then
        output = dir .. '/.tangi'
        local ok, package = pcall(vim.json.decode, source)
        if ok and type(package) == 'table' and type(package.tangi) == 'table' and type(package.tangi.outDir) == 'string' then
          output = vim.fs.normalize(dir .. '/' .. package.tangi.outDir)
        end
        outputs[output] = true
      else
        local parent = vim.fs.dirname(dir)
        output = parent and parent ~= dir and output_for(parent) or false
      end
      output_cache[dir] = output
      return output
    end
    local function excluded(path)
      for part in path:gmatch('[^/]+') do if ignored[part] then return true end end
      local output = output_for(vim.fs.dirname(path))
      return output and within(output, path) or false
    end
    local function inventory(dir)
      local err, scan = await(uv.fs_scandir, dir)
      if err then
        if err:match('ENOENT') then return end
        error(err)
      end
      local entries = {}
      while true do
        local name, kind = uv.fs_scandir_next(scan)
        if not name then break end
        local path = dir .. '/' .. name
        if (kind == 'directory' or source_file(path)) and not excluded(path) then
          entries[#entries + 1] = { name = name, kind = kind }
        end
      end
      table.sort(entries, function(a, b) return a.name < b.name end)
      return entries
    end
    local function describe(entries)
      if not entries then return false end
      local names = {}
      for _, entry in ipairs(entries) do names[#names + 1] = entry.kind .. ':' .. entry.name end
      return table.concat(names, '\n')
    end
    local walk, visit
    visit = function(path)
      path = vim.fs.normalize(path)
      if visited[path] or excluded(path) then return end
      visited[path] = true
      local info = stat(path)
      files[path] = signature(info)
      if not info or info.type ~= 'file' then return end
      local err, canonical = await(uv.fs_realpath, path)
      if err then error(err) end
      if canonical ~= path then files[canonical] = signature(stat(canonical)) end
      if path:match('%.jsonc$') then
        local source = read(path) or ''
        for raw in source:gmatch('"extends"%s*:%s*("[^"]+%.jsonc")') do
          local ok, base = pcall(vim.json.decode, raw)
          if ok and base:match('^%.%.?/') then visit(vim.fs.dirname(path) .. '/' .. base) end
        end
        return
      end
      if not (path:match('%.tg$') or path:match('%.tsx?$') or path:match('%.jsx?$')) then return end
      local source = read(path)
      if not source then return end
      local imports = {}
      for _, prefix in ipairs({ 'from%s*', 'import%s*%(?%s*', 'require%s*%(%s*' }) do
        for dependency in source:gmatch(prefix .. [=[["']([^"']+)["']]=]) do imports[dependency] = true end
      end
      for dependency in pairs(imports) do
        if dependency:sub(1, 1) ~= '.' then
          local name = dependency:match('^(@[^/]+/[^/]+)') or dependency:match('^([^/]+)')
          local dir = vim.fs.dirname(path)
          while name and dir do
            local link = dir .. '/node_modules/' .. name
            local target = stat(link)
            links[link] = target and (target.dev .. ':' .. target.ino) or false
            local link_err, entry = await(uv.fs_lstat, link)
            if link_err and not link_err:match('ENOENT') and not link_err:match('ENOTDIR') then error(link_err) end
            if entry then
              if entry.type == 'link' and target and target.type == 'directory' then
                local real_err, target = await(uv.fs_realpath, link)
                if real_err then error(real_err) end
                walk(target)
              end
              break
            end
            local parent = vim.fs.dirname(dir)
            if parent == dir then break end
            dir = parent
          end
        else
          local base = vim.fs.normalize(vim.fs.dirname(path) .. '/' .. dependency)
          for _, candidate in ipairs(candidates(base)) do
            if not excluded(candidate) then
              local entry = stat(candidate)
              if not entry then files[candidate] = false
              elseif entry.type == 'file' then visit(candidate); break end
            end
          end
        end
      end
    end
    walk = function(dir)
      local err, canonical = await(uv.fs_realpath, dir)
      if err then error(err) end
      if directories[canonical] ~= nil then return end
      local entries = inventory(canonical)
      directories[canonical] = describe(entries)
      for _, entry in ipairs(entries or {}) do
        local path = canonical .. '/' .. entry.name
        if entry.kind == 'directory' then walk(path) else visit(path) end
      end
    end
    walk(root)
    local ancestor = root
    while ancestor do
      for _, name in ipairs({ 'tangi.config.tg', 'tangi.jsonc', 'package.json' }) do visit(ancestor .. '/' .. name) end
      if files[ancestor .. '/package.json'] or files[ancestor .. '/tangi.config.tg'] or files[ancestor .. '/tangi.jsonc'] then break end
      local parent = vim.fs.dirname(ancestor)
      if parent == ancestor then break end
      ancestor = parent
    end
    local tracker = {}
    function tracker.has(path) return files[path] ~= nil end
    function tracker.affects(path)
      if files[path] ~= nil then return true end
      if not within(root, path) or not source_file(path) then return false end
      for part in path:gmatch('[^/]+') do if ignored[part] then return false end end
      for output in pairs(outputs) do if within(output, path) then return false end end
      return true
    end
    function tracker.current(callback)
      -- Reuse the collector's async stat/inventory closures with a fresh await.
      async(function(current_await)
        await = current_await
        for link, before in pairs(links) do
          local target = stat(link)
          if (target and (target.dev .. ':' .. target.ino) or false) ~= before then return false end
        end
        for path, before in pairs(files) do if signature(stat(path)) ~= before then return false end end
        for dir, before in pairs(directories) do if describe(inventory(dir)) ~= before then return false end end
        return true
      end, callback)
    end
    return tracker
  end, done, is_cancelled)
end
return M
