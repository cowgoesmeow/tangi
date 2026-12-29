local M = {}

-- Compile the grammar paired with this checkout's queries and compiler.
local editors = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h:h:h")
local install_info = {
  url = editors .. "/tree-sitter-tangi",
  files = { "src/parser.c" },
}

local function register_with_legacy_nvim_treesitter()
  if vim.fn.filereadable(install_info.url .. "/src/parser.c") == 0 then return false end
  local ok, parsers = pcall(require, "nvim-treesitter.parsers")
  if not ok or type(parsers.get_parser_configs) ~= "function" then
    return false
  end
  local configs = parsers.get_parser_configs()
  if not configs.tangi then
    configs.tangi = { install_info = install_info, filetype = "tangi" }
  end
  return true
end

local function parser_available()
  return #vim.api.nvim_get_runtime_file("parser/tangi.*", true) > 0
end

local function start_highlighting(bufnr)
  if not parser_available() then
    return
  end
  vim.treesitter.language.register("tangi", "tangi")
  pcall(vim.treesitter.start, bufnr, "tangi")
end

function M.setup()
  register_with_legacy_nvim_treesitter()

  vim.api.nvim_create_autocmd("FileType", {
    group = vim.api.nvim_create_augroup("TangiTreesitter", { clear = true }),
    pattern = "tangi",
    callback = function(args)
      start_highlighting(args.buf)
    end,
  })
  for _, buf in ipairs(vim.api.nvim_list_bufs()) do
    if vim.api.nvim_buf_is_loaded(buf) and vim.bo[buf].filetype == "tangi" then start_highlighting(buf) end
  end
end

-- Only an explicit user command writes a parser. Never change editor config.
function M.update()
  local source = install_info.url
  if vim.fn.filereadable(source .. "/src/parser.c") == 0 then
    error("This installed Tangi package has no parser sources. Run `tangi install-neovim` to update the matching runtime and parser, then restart Neovim")
  end
  local target = vim.fn.stdpath("data") .. "/site/parser/tangi.so"
  if vim.fn.has("win32") == 1 then
    error("Build src/parser.c as a shared library and install parser/tangi.dll on your runtime path")
  end
  local directory = vim.fn.fnamemodify(target, ":h")
  if vim.fn.isdirectory(directory) == 0 then
    vim.fn.mkdir(directory, "p")
    -- Refresh Neovim's cache of existing runtime directories on first install.
    vim.o.runtimepath = vim.o.runtimepath
  end
  local candidates = vim.api.nvim_get_runtime_file("parser/tangi.*", true)
  local uv = vim.uv or vim.loop
  local function canonical(path)
    return uv.fs_realpath(path) or vim.fn.fnamemodify(path, ":p"):gsub("/$", "")
  end
  local destination_runtime = canonical(vim.fn.fnamemodify(target, ":h:h"))
  local candidate_runtime = candidates[1] and canonical(vim.fn.fnamemodify(candidates[1], ":h:h"))
  local destination_visible = false
  for _, runtime in ipairs(vim.api.nvim_list_runtime_paths()) do
    local directory = canonical(runtime)
    if directory == destination_runtime then
      destination_visible = true
      break
    end
    if directory == candidate_runtime then
      error("Tangi parser update blocked by shadowing runtime file: " .. candidates[1]
        .. ". Remove that parser or reorder runtimepath so " .. target .. " is first, then retry :TangiUpdateParser")
    end
  end
  if not destination_visible then
    error("Tangi parser destination is not on runtimepath: " .. destination_runtime
      .. ". Add it to runtimepath before retrying :TangiUpdateParser")
  end
  local temporary = target .. ".tmp-" .. vim.fn.getpid()
  local output = vim.fn.system({ "cc", "-shared", "-fPIC", "-I", source .. "/src",
    "-o", temporary, source .. "/src/parser.c" })
  if vim.v.shell_error ~= 0 then
    vim.fn.delete(temporary)
    error("Tangi parser build failed: " .. output)
  end
  -- Validate in a fresh process: this editor may already have loaded an old
  -- grammar. Compilation alone does not establish Neovim ABI compatibility.
  local validate = string.format(
    "local ok, err = pcall(function() vim.opt.runtimepath:prepend(%q); "
      .. "vim.treesitter.language.add('tangi', { path = %q }); "
      .. "local result = require('tangi.compat').parser(); "
      .. "assert(result.status == 'compatible', result.detail) end); "
      .. "if not ok then print(err); vim.cmd('cquit 1') end",
    editors .. "/neovim", temporary)
  local validation = vim.fn.system({ vim.v.progpath, "--headless", "-u", "NONE",
    "-i", "NONE", "-n", "-c", "lua " .. validate, "-c", "qa!" })
  if vim.v.shell_error ~= 0 then
    vim.fn.delete(temporary)
    error("Tangi parser validation failed; existing parser unchanged: " .. validation)
  end
  local ok, err = (vim.uv or vim.loop).fs_rename(temporary, target)
  if not ok then
    vim.fn.delete(temporary)
    error("Cannot install Tangi parser: " .. tostring(err))
  end
  vim.notify("Tangi parser updated at " .. target .. "; restart Neovim, then :checkhealth tangi")
  return target
end

return M
