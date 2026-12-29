-- Run: nvim --headless -u NONE -l editors/neovim/tests/inputs.lua
vim.opt.runtimepath:prepend(vim.fn.getcwd() .. '/editors/neovim')
local root = vim.fn.tempname()
local inputs = require('tangi.inputs')
local function collect(path)
  local completed, failure, tracker
  inputs.track(path, function(err, value) completed, failure, tracker = true, err, value end)
  assert(vim.wait(3000, function() return completed end), 'input discovery did not finish')
  assert(not failure, tostring(failure))
  return assert(tracker)
end
local function current(tracker)
  local completed, failure, valid
  tracker.current(function(err, value) completed, failure, valid = true, err, value end)
  assert(vim.wait(3000, function() return completed end), 'metadata validation did not finish')
  assert(not failure, tostring(failure))
  return valid
end
local function verify()
  for _, name in ipairs({ '/app', '/shared', '/shared/declarations', '/shared/components' }) do vim.fn.mkdir(root .. name, 'p') end
  vim.fn.writefile({ '{"tangi":{"outDir":"generated"},"exports":{".":"./dist/index.js","types":"./dist/index.d.ts"}}' }, root .. '/app/package.json')
  vim.fn.writefile({ '{"tangi":{"outDir":"generated"}}' }, root .. '/shared/package.json')
  vim.fn.writefile({
    'import { Value } from "../shared/types"',
    'import { Declaration } from "../shared/declarations"',
    'import { Component } from "../shared/components"',
    'import { Built } from "../shared/generated/index"',
    'import { LocalBuilt } from "./dist/index.js"',
  }, root .. '/app/main.tg')
  local dependencies = { '/shared/types.d.ts', '/shared/declarations/index.d.ts', '/shared/components/index.tsx' }
  for _, name in ipairs(dependencies) do vim.fn.writefile({ 'export type Value = number' }, root .. name) end
  local tracker = collect(root .. '/app')
  for _, name in ipairs({ '/app/dist', '/app/generated', '/shared/generated' }) do
    vim.fn.mkdir(root .. name, 'p')
    vim.fn.writefile({ 'export const value = 1' }, root .. name .. '/index.js')
    vim.fn.writefile({ 'export declare const value: number' }, root .. name .. '/index.d.ts')
  end
  assert(current(tracker), 'build outputs invalidated their own result')
  assert(not tracker.affects(root .. '/app/generated/index.d.ts'), 'generated declarations became task inputs')
  vim.fn.writefile({ 'unrelated' }, root .. '/unrelated.tg')
  assert(current(tracker), 'unrelated sibling invalidated the task')
  for _, name in ipairs(dependencies) do
    tracker = collect(root .. '/app')
    assert(tracker.has(root .. name), 'missing declaration/index dependency: ' .. name)
    vim.fn.writefile({ 'export type Value = string' }, root .. name)
    assert(not current(tracker), 'closed declaration edit remained current: ' .. name)
  end
  tracker = collect(root .. '/app')
  vim.fn.writefile({ 'const added = 1' }, root .. '/app/new.tg')
  assert(not current(tracker), 'new source file remained current')
  local config = root .. '/app/tangi.jsonc'
  local base = root .. '/base.jsonc'
  vim.fn.writefile({ '{ "extends": "../base.jsonc", }' }, config)
  tracker = collect(root .. '/app')
  assert(tracker.affects(config) and tracker.affects(base))
  vim.fn.writefile({ '{}' }, base)
  assert(not current(tracker), 'created inherited configuration remained current')
  vim.fn.mkdir(root .. '/app/node_modules', 'p')
  local link = root .. '/app/node_modules/pkg'
  vim.fn.writefile({ 'import { x } from "pkg"' }, root .. '/app/main.tg')
  assert(vim.uv.fs_symlink(root .. '/missing', link))
  tracker = collect(root .. '/app')
  assert(current(tracker))
  vim.fn.mkdir(root .. '/missing', 'p')
  assert(not current(tracker), 'restored package remained current')
  tracker = collect(root .. '/app')
  assert(vim.uv.fs_unlink(link))
  assert(vim.uv.fs_symlink(root .. '/shared', link))
  assert(not current(tracker), 'retargeted package remained current')
end
local ok, err = xpcall(verify, debug.traceback)
vim.fn.delete(root, 'rf')
if not ok then error(err) end
print('Neovim input metadata passed: generated exports/imports, closed declarations, index.tsx, source additions and unrelated siblings')
