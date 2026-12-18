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
    h_info("Install Floe from https://floe.dev or build from source")
    return false
  end

  local version = vim.fn.system({ bin, "--version" })
  if vim.v.shell_error ~= 0 then
    h_error("CLI: unknown (version unknown); `" .. bin .. " --version` failed")
    return false
  end

  local actual = vim.trim(version):match("[Ff]loe%s+(%S+)")
  local expected = require("floe.compat").version
  local status = require("floe.compat").compare(actual, expected)
  local message = "CLI: " .. status .. " (version " .. (actual or "unknown") .. "); plugin " .. expected
  if status == "compatible" then h_ok(message) else h_warn(message) end
  return true
end

local function check_treesitter()
  local compat = require("floe.compat")
  for _, line in ipairs(compat.report(compat.version)) do
    if line:find(": compatible", 1, true) then h_ok(line) else h_warn(line) end
  end
  h_info("Run :FloeUpdateParser explicitly to rebuild; restart Neovim to unload an old parser. No configuration is edited.")
end

local function check_queries()
  local files = vim.api.nvim_get_runtime_file("queries/floe/highlights.scm", true)
  if #files == 0 then
    h_error("queries/floe/highlights.scm not found on runtime path")
    h_info("Ensure floe.nvim is installed and on the runtime path")
    return
  end
  h_ok("highlight queries found: " .. files[1])
end

local function check_filetype()
  local ft = vim.filetype.match({ filename = "example.fl" })
  if ft == "floe" then
    h_ok(".fl files are registered as floe filetype")
  else
    h_error(".fl files are not registered as the floe filetype")
    h_info("Call `require('floe').setup()` in your config")
  end
end

function M.check()
  h_start("floe.nvim")
  local config = require("floe").config
  check_binary(config.cmd)
  check_filetype()
  check_queries()
  check_treesitter()
end

return M
