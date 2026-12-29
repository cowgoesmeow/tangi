local M = {}

local health = vim.health or require("health")
local h_start = health.start or health.report_start
local h_ok = health.ok or health.report_ok
local h_warn = health.warn or health.report_warn
local h_error = health.error or health.report_error
local h_info = health.info or health.report_info

local function check_binary(cmd)
  local bin = cmd[1]
  if vim.fn.executable(bin) ~= 1 then
    h_error("CLI: absent (version unknown); " .. bin .. " not found in $PATH")
    h_info("Install Tangi from https://tangi.cowgoesmoo.org or build from source")
    return false
  end

  local version = vim.fn.system({ bin, "--version" })
  if vim.v.shell_error ~= 0 then
    h_error("CLI: unknown (version unknown); `" .. bin .. " --version` failed")
    return false
  end

  local actual = vim.trim(version):match("^tangi%s+(%d+%.%d+%.%d+)$")
  local expected = require("tangi.compat").version
  local status = require("tangi.compat").compare(actual, expected)
  local message = "CLI: " .. status .. " (version " .. (actual or "unknown") .. "); plugin " .. expected
  if status == "compatible" then h_ok(message) else h_warn(message) end
  return true
end

local function check_treesitter()
  local compat = require("tangi.compat")
  for _, line in ipairs(compat.report(compat.version)) do
    if line:find(": compatible", 1, true) then h_ok(line) else h_warn(line) end
  end
  h_info("Run :TangiUpdateParser explicitly to rebuild; restart Neovim to unload an old parser. No configuration is edited.")
end

local function check_queries()
  local files = vim.api.nvim_get_runtime_file("queries/tangi/highlights.scm", true)
  if #files == 0 then
    h_error("queries/tangi/highlights.scm not found on runtime path")
    h_info("Ensure tangi.nvim is installed and on the runtime path")
    return
  end
  h_ok("highlight queries found: " .. files[1])
end

local function check_filetype()
  local ft = vim.filetype.match({ filename = "example.tg" })
  if ft == "tangi" then
    h_ok(".tg files are registered as tangi filetype")
  else
    h_error(".tg files are not registered as the tangi filetype")
    h_info("Call `require('tangi').setup()` in your config")
  end
end

function M.check()
  h_start("tangi.nvim")
  local config = require("tangi").config
  check_binary(config.cmd)
  check_filetype()
  check_queries()
  check_treesitter()
end

return M
