-- Run: nvim --headless -u NONE -l editors/neovim/tests/tasks.lua
vim.opt.runtimepath:prepend(vim.fn.getcwd() .. '/editors/neovim')
local floe = require('floe')
floe.config.cmd = { 'mise', 'exec', 'floe@0.32.0', '--', 'floe', 'lsp' }
local expected = { 'mise', 'exec', 'floe@0.32.0', '--', 'floe', 'check' }
assert(vim.deep_equal(floe.command('check'), expected))
assert(floe.config.cmd[#floe.config.cmd] == 'lsp')
vim.g.floe_executable = '/explicit/floe'
assert(vim.deep_equal(floe.command('test'), { '/explicit/floe', 'test' }))
vim.g.floe_executable = nil
local root = vim.fn.tempname()
vim.fn.mkdir(root, 'p')
local buf = vim.api.nvim_get_current_buf()
vim.api.nvim_buf_set_name(buf, root .. '/main.fl')
vim.bo.filetype = 'floe'
package.loaded['floe.lsp'] = {
  project_root = function() return root end,
  contains = function(path, directory) return path:sub(1, #directory + 1) == directory .. '/' end,
}
local pending, messages = {}, {}
vim.system = function(argv, options, callback)
  pending[#pending + 1] = { argv = vim.deepcopy(argv), callback = callback }
end
vim.notify = function(message) messages[#messages + 1] = message end
require('floe.commands').setup()
local function finish(index, result)
  pending[index].callback(result)
  local flushed = false
  vim.schedule(function() flushed = true end)
  assert(vim.wait(1000, function() return flushed end))
end
vim.cmd('FloeCheck')
vim.cmd('FloeBuild')
finish(1, { stdout = '--diagnostics-json', code = 0 })
assert(#pending == 2, 'superseded probe launched a task')
finish(2, { stdout = '--diagnostics-json', code = 0 })
assert(vim.deep_equal(pending[3].argv, { 'mise', 'exec', 'floe@0.32.0', '--', 'floe', 'build', '--diagnostics-json' }))
vim.api.nvim_buf_set_lines(buf, 0, -1, false, { 'edited' })
vim.bo.modified = false
finish(3, { stdout = 'stale result', stderr = '', code = 0 })
assert(#messages == 0, 'edited task published output')
vim.cmd('FloeCheck')
finish(4, { stdout = '', code = 0 })
finish(5, { stdout = 'current result', stderr = '', code = 0 })
assert(messages[#messages] == 'Floe check exited 0')
vim.g.floe_navigation = true
vim.cmd('runtime plugin/floe_navigation.lua')
vim.cmd('FloeReferences')
assert(vim.deep_equal(pending[6].argv, { 'mise', 'exec', 'floe@0.32.0', '--', 'floe', 'navigate', 'references', root .. '/main.fl', '1', '0' }))
local linked = root .. '-linked.fl'
local unrelated = root .. '-unrelated.fl'
vim.fn.writefile({ 'import { value } from "../' .. vim.fs.basename(linked) .. '"' }, root .. '/main.fl')
vim.fn.writefile({ 'const value = 1' }, linked)
vim.cmd('FloeCheck')
finish(7, { stdout = '--diagnostics-json', code = 0 })
local count = #messages
vim.fn.setqflist({}, ' ', { title = 'previous result', items = {} })
vim.fn.writefile({ 'const value = 2' }, linked)
finish(8, { stdout = 'stale linked result', stderr = '', code = 0 })
assert(#messages == count, 'closed linked edit published stale success')
assert(vim.fn.getqflist({ title = 0 }).title == 'previous result', 'stale linked task replaced quickfix')
vim.cmd('FloeCheck')
finish(9, { stdout = '--diagnostics-json', code = 0 })
vim.fn.writefile({ 'const other = 1' }, unrelated)
finish(10, { stdout = '', stderr = '', code = 0 })
assert(messages[#messages] == 'Floe check exited 0', 'unrelated sibling discarded valid task')
vim.fn.delete(linked)
vim.fn.delete(unrelated)
vim.fn.delete(root, 'rf')
