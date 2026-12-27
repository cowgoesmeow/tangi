local M = {}
local api = vim.api
local function warn(message) vim.notify('Floe: ' .. message, vim.log.levels.WARN) end
local function client_for(buf)
  for _, client in ipairs(vim.lsp.get_clients({ bufnr = buf })) do
    if require('floe.lsp').is_floe(client) then return client end
  end
end
local function current()
  local buf = api.nvim_get_current_buf()
  if vim.bo[buf].filetype ~= 'floe' then warn('open a Floe buffer first'); return end
  return buf
end
function M.format(buf)
  local client = client_for(buf)
  if not client then warn('no attached language server'); return end
  vim.lsp.buf.format({ bufnr = buf, id = client.id, async = false, timeout_ms = 5000 })
end
local function action(buf, annotation)
  local client = client_for(buf)
  if not client then warn('no attached language server'); return end
  local tick = api.nvim_buf_get_changedtick(buf)
  local params = vim.lsp.util.make_range_params(0, client.offset_encoding)
  params.context = { diagnostics = {}, only = { annotation and 'refactor.rewrite' or 'quickfix' } }
  -- Import fixes are diagnostic-driven. Include only diagnostics at the cursor.
  if not annotation then
    local line = api.nvim_win_get_cursor(0)[1] - 1
    for _, diagnostic in ipairs(vim.diagnostic.get(buf, { lnum = line })) do
      if diagnostic.user_data and diagnostic.user_data.lsp then
        params.context.diagnostics[#params.context.diagnostics + 1] = diagnostic.user_data.lsp
      end
    end
  end
  client:request('textDocument/codeAction', params, function(err, actions)
    if not api.nvim_buf_is_loaded(buf) or api.nvim_buf_get_changedtick(buf) ~= tick then
      warn('buffer changed; request the action again'); return
    end
    if err then warn(err.message); return end
    local choices = {}
    for _, candidate in ipairs(actions or {}) do
      if not candidate.disabled and ((annotation and candidate.title == 'Add inferred type annotation')
        or (not annotation and candidate.title:match('^Import '))) then
        choices[#choices + 1] = candidate
      end
    end
    local function apply(selected)
      if not selected then return end
      if not api.nvim_buf_is_loaded(buf) or api.nvim_buf_get_changedtick(buf) ~= tick then
        warn('buffer changed; request the action again'); return
      end
      if selected.edit then vim.lsp.util.apply_workspace_edit(selected.edit, client.offset_encoding) end
      if selected.command then client:exec_cmd(selected.command, { bufnr = buf }) end
    end
    if #choices == 0 then warn(annotation and 'no inferred annotation available here' or 'no import available here')
    elseif #choices == 1 then apply(choices[1])
    else vim.ui.select(choices, { prompt = 'Floe import', format_item = function(item) return item.title end }, apply) end
  end, buf)
end
local function run(buf, command, extra)
  -- CLI tasks operate on disk; never silently discard or ignore modified inputs.
  local config = require('floe').config
  local root = require('floe.lsp').root(buf, config)
  for _, candidate in ipairs(api.nvim_list_bufs()) do
    local path = api.nvim_buf_get_name(candidate)
    if vim.bo[candidate].modified and (path == root or vim.startswith(path, root .. '/')) then
      warn('save modified project buffers before running ' .. command); return
    end
  end
  local argv = { vim.g.floe_executable or config.cmd[1], command }
  vim.list_extend(argv, extra or {})
  vim.system(argv, { cwd = root, text = true }, vim.schedule_wrap(function(result)
    local text = (result.stdout or '') .. (result.stderr or '')
    vim.fn.setqflist({}, ' ', { title = 'Floe ' .. command, lines = vim.split(text, '\n'),
      efm = '%f:%l:%c: %m,%f:%l: %m,%m' })
    vim.cmd('copen')
    vim.notify('Floe ' .. command .. ' exited ' .. result.code,
      result.code == 0 and vim.log.levels.INFO or vim.log.levels.ERROR)
  end))
end
local function nearest(buf)
  local ok, node = pcall(vim.treesitter.get_node, { bufnr = buf })
  if not ok then warn('nearest test requires the matching Floe parser'); return end
  while node and node:type() ~= 'test_block' do node = node:parent() end
  if not node then warn('cursor is not inside a test block'); return end
  local name = node:field('name')[1]
  local literal = name and vim.treesitter.get_node_text(name, buf)
  local decoded, value = pcall(vim.json.decode, literal or '')
  if not decoded or type(value) ~= 'string' then warn('cannot decode test name'); return end
  run(buf, 'test', { api.nvim_buf_get_name(buf), '--filter', value })
end
local function functions(buf)
  local client = client_for(buf)
  if not client then warn('no attached language server'); return end
  local tick = api.nvim_buf_get_changedtick(buf)
  client:request('textDocument/documentSymbol', { textDocument = { uri = vim.uri_from_bufnr(buf) } }, function(err, symbols)
    if err then warn(err.message); return end
    local items = {}
    local function collect(entries)
      for _, symbol in ipairs(entries or {}) do
        if symbol.kind == vim.lsp.protocol.SymbolKind.Function then
          local range = symbol.selectionRange or symbol.range or symbol.location.range
          items[#items + 1] = { bufnr = buf, lnum = range.start.line + 1,
            col = vim.str_byteindex(api.nvim_buf_get_lines(buf, range.start.line, range.start.line + 1, false)[1] or '',
              client.offset_encoding, range.start.character, false) + 1, text = symbol.name }
        end
        collect(symbol.children)
      end
    end
    if not api.nvim_buf_is_loaded(buf) or api.nvim_buf_get_changedtick(buf) ~= tick then
      warn('buffer changed; request functions again'); return
    end
    collect(symbols)
    vim.fn.setqflist({}, ' ', { title = 'Floe functions', items = items })
    vim.cmd('copen')
  end, buf)
end
local function restart(buf)
  local client = client_for(buf)
  if not client then require('floe.lsp').attach(buf, require('floe').config); return end
  local config, buffers = vim.deepcopy(client.config), vim.lsp.get_buffers_by_client_id(client.id)
  client:stop(true)
  local function start()
    if not client:is_stopped() then vim.defer_fn(start, 50); return end
    for _, attached in ipairs(buffers) do
      if api.nvim_buf_is_loaded(attached) then vim.lsp.start(config, { bufnr = attached }) end
    end
  end
  vim.defer_fn(start, 50)
end
function M.setup()
  local commands = {
    Format = M.format, Import = function(buf) action(buf, false) end,
    Annotate = function(buf) action(buf, true) end, Functions = functions,
    Check = function(buf) run(buf, 'check') end, Build = function(buf) run(buf, 'build') end,
    Test = function(buf) run(buf, 'test') end, TestNearest = nearest,
    Info = function(buf)
      local client = client_for(buf)
      vim.notify(vim.inspect({ executable = vim.g.floe_executable or require('floe').config.cmd[1],
        root = require('floe.lsp').root(buf, require('floe').config),
        lsp = client and { name = client.name, id = client.id, cmd = client.config.cmd } or false,
        format_on_save = vim.g.floe_format_on_save == true, version = require('floe').version }))
    end,
    Restart = restart,
  }
  for name, callback in pairs(commands) do
    api.nvim_create_user_command('Floe' .. name, function()
      local buf = current()
      if buf then callback(buf) end
    end, { desc = 'Floe ' .. name, force = true })
  end
end
return M
