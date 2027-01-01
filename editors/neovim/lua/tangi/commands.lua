local M = {}
local api = vim.api
local function warn(message) vim.notify('Tangi: ' .. message, vim.log.levels.WARN) end
local function client_for(buf)
  for _, client in ipairs(vim.lsp.get_clients({ bufnr = buf })) do
    if require('tangi.lsp').is_tangi(client) then return client end
  end
end
local function current()
  local buf = api.nvim_get_current_buf()
  if vim.bo[buf].filetype ~= 'tangi' then warn('open a Tangi buffer first'); return end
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
  local ticks = {}
  for _, candidate in ipairs(api.nvim_list_bufs()) do
    local path = api.nvim_buf_get_name(candidate)
    if api.nvim_buf_is_loaded(candidate) and path ~= '' then
      ticks[candidate] = { tick = api.nvim_buf_get_changedtick(candidate), path = path }
    end
  end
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
  require('tangi.inputs').track(require('tangi.lsp').project_root(buf), function(input_err, inputs)
    if input_err then warn(tostring(input_err)); return end
    local function current_action()
      if not api.nvim_buf_is_loaded(buf) or api.nvim_buf_get_changedtick(buf) ~= tick then return false end
      for candidate, previous in pairs(ticks) do
        if inputs.affects(previous.path) and (not api.nvim_buf_is_loaded(candidate)
          or api.nvim_buf_get_name(candidate) ~= previous.path
          or api.nvim_buf_get_changedtick(candidate) ~= previous.tick) then return false end
      end
      for _, candidate in ipairs(api.nvim_list_bufs()) do
        if not ticks[candidate] and api.nvim_buf_is_loaded(candidate) and vim.bo[candidate].modified
          and inputs.affects(api.nvim_buf_get_name(candidate)) then return false end
      end
      return true
    end
    if not current_action() then warn('inputs changed; request the action again'); return end
    client:request('textDocument/codeAction', params, function(err, actions)
      if not current_action() then warn('inputs changed; request the action again'); return end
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
        inputs.current(function(check_err, valid)
          if check_err then warn(tostring(check_err)); return end
          if not valid or not current_action() then warn('inputs changed; request the action again'); return end
          if selected.edit then vim.lsp.util.apply_workspace_edit(selected.edit, client.offset_encoding) end
          if selected.command then client:exec_cmd(selected.command, { bufnr = buf }) end
        end)
      end
      if #choices == 0 then warn(annotation and 'no inferred annotation available here' or 'no import available here')
      elseif #choices == 1 then apply(choices[1])
      else vim.ui.select(choices, { prompt = 'Tangi import', format_item = function(item) return item.title end }, apply) end
    end, buf)
  end)
end
local task_generation = 0
local function run(buf, command, extra)
  local root = require('tangi.lsp').project_root(buf)
  task_generation = task_generation + 1
  local generation, ticks, inputs = task_generation, {}, nil
  for _, candidate in ipairs(api.nvim_list_bufs()) do
    local path = api.nvim_buf_get_name(candidate)
    if api.nvim_buf_is_loaded(candidate) and path ~= '' then
      ticks[candidate] = { tick = api.nvim_buf_get_changedtick(candidate), path = path, modified = vim.bo[candidate].modified }
    end
  end
  local function current_run()
    if generation ~= task_generation then return false end
    for candidate, previous in pairs(ticks) do
      if inputs.affects(previous.path) and (not api.nvim_buf_is_loaded(candidate)
        or api.nvim_buf_get_name(candidate) ~= previous.path
        or api.nvim_buf_get_changedtick(candidate) ~= previous.tick or vim.bo[candidate].modified) then return false end
    end
    for _, candidate in ipairs(api.nvim_list_bufs()) do
      local path = api.nvim_buf_get_name(candidate)
      if api.nvim_buf_is_loaded(candidate) and path ~= '' and inputs.affects(path) and not ticks[candidate] then return false end
    end
    return true
  end
  require('tangi.inputs').track(root, function(err, tracker)
    if generation ~= task_generation then return end
    if err then warn(tostring(err)); return end
    if not tracker then return end
    inputs = tracker
    for _, previous in pairs(ticks) do
      if previous.modified and inputs.affects(previous.path) then
        warn('save modified project buffers before running ' .. command); return
      end
    end
    if not current_run() then return end
    local argv = require('tangi').command(command)
    vim.list_extend(argv, extra or {})
    if command == 'watch' then
      vim.cmd('botright new')
      vim.bo.bufhidden = 'wipe'
      if vim.fn.jobstart(argv, { cwd = root, term = true }) <= 0 then warn('could not start watch') end
      return
    end
    local options, structured = { cwd = root, text = true }, false
    local function finished(result)
      if not current_run() then return end
      inputs.current(function(check_err, valid)
        if not current_run() then return end
        if check_err then warn(tostring(check_err)); return end
        if not valid then return end
        local text = (result.stdout or '') .. (result.stderr or '')
        local items, has_error = {}, false
        for _, line in ipairs(vim.split(result.stderr or '', '\n')) do
          local ok, diagnostic = pcall(vim.json.decode, line)
          if ok and type(diagnostic) == 'table' and diagnostic.type == 'diagnostic' then
            has_error = has_error or diagnostic.severity == 'Error'
            local path = diagnostic.file
            if not path:match('^[/\\]') and not path:match('^%a:[/\\]') then path = root .. '/' .. path end
            items[#items + 1] = { filename = path, lnum = diagnostic.line, col = diagnostic.column,
              text = diagnostic.message, type = diagnostic.severity == 'Error' and 'E' or 'W' }
          end
        end
        vim.fn.setqflist({}, ' ', { title = 'Tangi ' .. command, items = items })
        if #items > 0 then vim.cmd('copen') end
        if result.code ~= 0 and not has_error then vim.notify(text, vim.log.levels.ERROR)
        elseif not structured and text ~= '' then vim.notify(text) end
        vim.notify('Tangi ' .. command .. ' exited ' .. result.code,
          result.code == 0 and vim.log.levels.INFO or vim.log.levels.ERROR)
      end)
    end
    local probe = require('tangi').command(command)
    probe[#probe + 1] = '--help'
    vim.system(probe, options, vim.schedule_wrap(function(help)
      if not current_run() then return end
      if (help.stdout or ''):find('--diagnostics-json', 1, true) then
        structured = true
        argv[#argv + 1] = '--diagnostics-json'
      end
      vim.system(argv, options, vim.schedule_wrap(finished))
    end))
  end, function() return generation ~= task_generation end)
end
-- Tangi strings use scalar Unicode escapes (including \u{...}), not JSON
-- surrogate pairs. Preserve unknown escapes exactly as the lexer does.
local function test_name(literal)
  if not literal or literal:sub(1, 1) ~= '"' or literal:sub(-1) ~= '"' then return end
  local pieces, index, last = {}, 2, #literal - 1
  local escapes = { n = '\n', t = '\t', r = '\r', ['\\'] = '\\', ['"'] = '"', ['0'] = '\0' }
  while index <= last do
    local char = literal:sub(index, index)
    if char ~= '\\' then
      pieces[#pieces + 1] = char
      index = index + 1
    else
      local escaped = literal:sub(index + 1, index + 1)
      if escaped == 'u' then
        local hex, finish
        if literal:sub(index + 2, index + 2) == '{' then
          finish = literal:find('}', index + 3, true)
          hex = finish and literal:sub(index + 3, finish - 1)
        else
          hex, finish = literal:sub(index + 2, index + 5), index + 5
          if #hex ~= 4 then return end
        end
        local code = hex and hex:match('^%x+$') and tonumber(hex, 16)
        if not code or code == 0 or code > 0x10ffff or (code >= 0xd800 and code <= 0xdfff) then return end
        pieces[#pieces + 1] = vim.fn.nr2char(code)
        index = finish + 1
      else
        pieces[#pieces + 1] = escapes[escaped] or ('\\' .. escaped)
        index = index + 2
      end
    end
  end
  return table.concat(pieces)
end
local function nearest(buf)
  local ok, node = pcall(vim.treesitter.get_node, { bufnr = buf })
  if not ok then warn('nearest test requires the matching Tangi parser'); return end
  while node and node:type() ~= 'test_block' do node = node:parent() end
  if not node then warn('cursor is not inside a test block'); return end
  local name = node:field('name')[1]
  local literal = name and vim.treesitter.get_node_text(name, buf)
  local value = test_name(literal)
  if not value or value:find('\0', 1, true) then warn('cannot pass test name to the CLI'); return end
  for sibling in node:parent():iter_children() do
    if sibling:type() == 'test_block' and sibling ~= node then
      local other = sibling:field('name')[1]
      if other and test_name(vim.treesitter.get_node_text(other, buf)) == value then
        warn('duplicate test name; rename one test before running Test Nearest'); return
      end
    end
  end
  run(buf, 'test', { api.nvim_buf_get_name(buf), '--filter=' .. value, '--exact' })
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
    vim.fn.setqflist({}, ' ', { title = 'Tangi functions', items = items })
    vim.cmd('copen')
  end, buf)
end
local function restart(buf)
  local client = client_for(buf)
  if not client then require('tangi.lsp').attach(buf, require('tangi').config); return end
  local config, buffers = vim.deepcopy(client.config), vim.tbl_keys(client.attached_buffers)
  if config.tangi_managed then
    config.cmd = require('tangi').command('lsp')
    config.root_dir = require('tangi.lsp').project_root(buf)
  end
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
    Watch = function(buf) run(buf, 'watch', { '--explain' }) end,
    Test = function(buf) run(buf, 'test') end, TestNearest = nearest,
    Info = function(buf)
      local client = client_for(buf)
      vim.notify(vim.inspect({ executable = vim.g.tangi_executable or require('tangi').config.cmd[1],
        root = require('tangi.lsp').root(buf, require('tangi').config),
        lsp = client and { name = client.name, id = client.id, cmd = client.config.cmd } or false,
        format_on_save = vim.g.tangi_format_on_save == true, version = require('tangi').version }))
    end,
    Restart = restart,
  }
  for _, name in ipairs({ 'Build', 'Watch' }) do
    vim.lsp.commands['tangi.' .. name:lower()] = function(command, context)
      local buf = context.bufnr
      if not buf or not api.nvim_buf_is_loaded(buf) or vim.bo[buf].filetype ~= 'tangi' then return end
      if not command.arguments or command.arguments[1] ~= vim.uri_from_bufnr(buf) then return end
      commands[name](buf)
    end
  end
  api.nvim_create_autocmd('BufWritePost', {
    group = api.nvim_create_augroup('TangiAutoBuild', { clear = true }),
    pattern = '*.tg', callback = function(event)
      if vim.g.tangi_build_on_save == true and vim.bo[event.buf].filetype == 'tangi' then
        commands.Build(event.buf)
      end
    end,
  })
  local function attach(buf)
    for name, callback in pairs(commands) do
      api.nvim_buf_create_user_command(buf, 'Tangi' .. name, function()
        local current_buf = current()
        if current_buf then callback(current_buf) end
      end, { desc = 'Tangi ' .. name, force = true })
    end
  end
  vim.api.nvim_create_autocmd('FileType', {
    group = api.nvim_create_augroup('TangiCommands', { clear = true }),
    pattern = 'tangi', callback = function(event) attach(event.buf) end,
  })
  for _, buf in ipairs(api.nvim_list_bufs()) do
    if api.nvim_buf_is_loaded(buf) and vim.bo[buf].filetype == 'tangi' then attach(buf) end
  end
end
return M
