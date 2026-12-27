-- Explicit commands only: do not replace TypeScript LSP handlers or user maps.
if vim.g.loaded_floe_navigation or vim.g.floe_navigation == false then return end
vim.g.loaded_floe_navigation = true
local api = vim.api
local function warn(message) vim.notify('Floe navigation: ' .. message, vim.log.levels.WARN) end
local function root_for(source)
  local package = vim.fs.root(source, { 'package.json', 'tsconfig.json' }) or vim.fs.dirname(source)
  local root = package
  for directory in vim.fs.parents(package) do
    local file = io.open(directory .. '/package.json', 'r')
    if file then
      local text = file:read('*a'); file:close()
      local ok, manifest = pcall(vim.json.decode, text)
      if ok and type(manifest) == 'table' and manifest.workspaces then root = directory; break end
    end
  end
  return root
end
local function relevant(path, root)
  local normalized = vim.fs.normalize(path)
  return normalized == root or normalized:sub(1, #root + 1) == root .. '/'
end
local function snapshot(root)
  local result = {}
  for _, buf in ipairs(api.nvim_list_bufs()) do
    local path = api.nvim_buf_get_name(buf)
    if path ~= '' and relevant(path, root) then
      if vim.bo[buf].modified then return nil end
      result[buf] = api.nvim_buf_get_changedtick(buf)
    end
  end
  return result
end
local function unchanged(root, previous)
  local current = snapshot(root)
  if not current then return false end
  for buf, tick in pairs(previous) do
    if current[buf] ~= tick then return false end
  end
  return true
end
local function navigate(kind)
  local buf = api.nvim_get_current_buf()
  local source = api.nvim_buf_get_name(buf)
  local ft = vim.bo[buf].filetype
  if source == '' or (kind ~= 'definition' and ft ~= 'floe') then warn('select a saved Floe declaration'); return end
  if kind == 'definition' and not ({typescript=true, typescriptreact=true})[ft] then
    warn('open a TypeScript or TSX source'); return
  end
  local root = root_for(source)
  local ticks = snapshot(root)
  if not ticks then warn('save modified project buffers before navigating'); return end
  local cursor = api.nvim_win_get_cursor(0)
  local config = require('floe').config
  local executable = vim.g.floe_executable or (config.cmd and config.cmd[1]) or 'floe'
  vim.system({executable, 'navigate', kind, source, tostring(cursor[1]), tostring(cursor[2])},
    {cwd=root, text=true}, vim.schedule_wrap(function(result)
      if not unchanged(root, ticks) then warn('project buffers changed; request navigation again'); return end
      if result.code ~= 0 then warn(vim.trim(result.stderr or 'navigation failed')); return end
      local ok, locations = pcall(vim.json.decode, result.stdout or '')
      if not ok or type(locations) ~= 'table' or not vim.islist(locations) then warn('invalid CLI response'); return end
      local items = {}
      for _, location in ipairs(locations) do
        if type(location.path) ~= 'string' or type(location.row) ~= 'number' or location.row < 1
          or type(location.column) ~= 'number' or location.column < 0 then warn('invalid navigation location'); return end
        local target_buf = vim.fn.bufnr(location.path)
        if target_buf ~= -1 and vim.bo[target_buf].modified then warn('target has unsaved edits'); return end
        items[#items+1] = {filename=location.path, lnum=location.row, col=location.column+1, text=location.text or ''}
      end
      if #items == 0 then vim.notify('Floe navigation: no TypeScript references'); return end
      if kind == 'references' then
        vim.fn.setqflist({}, ' ', {title='Floe TypeScript references', items=items})
        vim.cmd('copen')
      elseif #items ~= 1 then warn('ambiguous navigation target')
      else
        -- fnameescape prevents source paths from becoming Ex commands.
        vim.cmd('edit ' .. vim.fn.fnameescape(items[1].filename))
        api.nvim_win_set_cursor(0, {items[1].lnum, items[1].col-1})
      end
    end))
end
for name, kind in pairs({FloeDefinition='definition', FloeReferences='references', FloeGenerated='generated'}) do
  if vim.fn.exists(':' .. name) == 0 then
    api.nvim_create_user_command(name, function() navigate(kind) end,
      {desc='Navigate mixed TypeScript/Floe ' .. kind})
  end
end
