-- Run: nvim --headless -u NONE -l editors/neovim/tests/tasks.lua
vim.opt.runtimepath:prepend(vim.fn.getcwd() .. '/editors/neovim')
local tangi = require('tangi')
tangi.config.cmd = { 'mise', 'exec', 'tangi@0.32.0', '--', 'tangi', 'lsp' }
local expected = { 'mise', 'exec', 'tangi@0.32.0', '--', 'tangi', 'check' }
assert(vim.deep_equal(tangi.command('check'), expected))
assert(tangi.config.cmd[#tangi.config.cmd] == 'lsp')
vim.g.tangi_executable = '/explicit/tangi'
assert(vim.deep_equal(tangi.command('test'), { '/explicit/tangi', 'test' }))
vim.g.tangi_executable = nil
local root = vim.fn.tempname()
vim.fn.mkdir(root, 'p')
local buf = vim.api.nvim_get_current_buf()
vim.api.nvim_buf_set_name(buf, root .. '/main.tg')
vim.bo.filetype = 'tangi'
package.loaded['tangi.lsp'] = {
  project_root = function() return root end,
  contains = function(path, directory) return path:sub(1, #directory + 1) == directory .. '/' end,
  is_tangi = function(client) return client.name == 'tangi' or client.name == 'tangi-lsp' end,
}
local pending, messages = {}, {}
vim.system = function(argv, options, callback)
  pending[#pending + 1] = { argv = vim.deepcopy(argv), callback = callback }
end
vim.notify = function(message) messages[#messages + 1] = message end
require('tangi.commands').setup()
local inputs, validations = require('tangi.inputs'), 0
local track = inputs.track
inputs.track = function(path, done, cancelled)
  track(path, function(err, tracker)
    if tracker then
      local check = tracker.current
      tracker.current = function(callback)
        check(function(...)
          callback(...)
          validations = validations + 1
        end)
      end
    end
    done(err, tracker)
  end, cancelled)
end
local function finish(index, result, validates)
  assert(vim.wait(1000, function() return pending[index] ~= nil end), 'missing task/probe ' .. index)
  local before = validations
  pending[index].callback(result)
  if validates then
    assert(vim.wait(1000, function() return validations > before end), 'metadata validation did not finish')
  else
    local flushed = false
    vim.schedule(function() flushed = true end)
    assert(vim.wait(1000, function() return flushed end))
  end
end
vim.cmd('TangiCheck')
assert(vim.wait(1000, function() return pending[1] ~= nil end))
vim.cmd('TangiBuild')
assert(vim.wait(1000, function() return pending[2] ~= nil end))
finish(1, { stdout = '--diagnostics-json', code = 0 })
assert(#pending == 2, 'superseded probe launched a task')
finish(2, { stdout = '--diagnostics-json', code = 0 })
assert(vim.deep_equal(pending[3].argv, { 'mise', 'exec', 'tangi@0.32.0', '--', 'tangi', 'build', '--diagnostics-json' }))
vim.api.nvim_buf_set_lines(buf, 0, -1, false, { 'edited' })
vim.bo.modified = false
finish(3, { stdout = 'stale result', stderr = '', code = 0 })
assert(#messages == 0, 'edited task published output')
vim.cmd('TangiCheck')
finish(4, { stdout = '', code = 0 })
finish(5, { stdout = 'current result', stderr = '', code = 0 }, true)
assert(messages[#messages] == 'Tangi check exited 0')
vim.g.tangi_navigation = true
vim.cmd('runtime plugin/tangi_navigation.lua')
vim.cmd('TangiReferences')
assert(vim.deep_equal(pending[6].argv, { 'mise', 'exec', 'tangi@0.32.0', '--', 'tangi', 'navigate', 'references', root .. '/main.tg', '1', '0' }))
local linked = root .. '-linked.tg'
local unrelated = root .. '-unrelated.tg'
vim.fn.writefile({ 'import { value } from "../' .. vim.fs.basename(linked) .. '"' }, root .. '/main.tg')
vim.fn.writefile({ 'const value = 1' }, linked)
vim.cmd('TangiCheck')
finish(7, { stdout = '--diagnostics-json', code = 0 })
local count = #messages
vim.fn.setqflist({}, ' ', { title = 'previous result', items = {} })
vim.fn.writefile({ 'const value = 2' }, linked)
finish(8, { stdout = 'stale linked result', stderr = '', code = 0 }, true)
assert(#messages == count, 'closed linked edit published stale success')
assert(vim.fn.getqflist({ title = 0 }).title == 'previous result', 'stale linked task replaced quickfix')
vim.cmd('TangiCheck')
finish(9, { stdout = '--diagnostics-json', code = 0 })
vim.fn.writefile({ 'const other = 1' }, unrelated)
finish(10, { stdout = '', stderr = '', code = 0 }, true)
assert(messages[#messages] == 'Tangi check exited 0', 'unrelated sibling discarded valid task')
local restarted = {}
local original_start, original_clients = vim.lsp.start, vim.lsp.get_clients
vim.lsp.start = function(config) restarted[#restarted + 1] = config end
local native = { name = 'tangi-lsp', config = { cmd = { '/native/wrapper', '--pin', 'old', 'lsp' }, root_dir = '/native/root',
  settings = { native = true } }, attached_buffers = { [buf] = true } }
function native:stop() end
function native:is_stopped() return true end
vim.lsp.get_clients = function() return { native } end
vim.cmd.TangiRestart()
assert(vim.wait(1000, function() return #restarted == 1 end))
assert(vim.deep_equal(restarted[1], native.config), 'restart replaced native wrapper, root or settings')
native.config.tangi_managed = true
vim.g.tangi_executable = '/managed/new-tangi'
vim.cmd.TangiRestart()
assert(vim.wait(1000, function() return #restarted == 2 end))
assert(vim.deep_equal(restarted[2].cmd, { '/managed/new-tangi', 'lsp' }), 'managed restart ignored changed executable')
assert(restarted[2].root_dir == root, 'managed restart ignored task root')
vim.lsp.start, vim.lsp.get_clients = original_start, original_clients
vim.fn.delete(linked)
vim.fn.delete(unrelated)
vim.fn.delete(root, 'rf')
