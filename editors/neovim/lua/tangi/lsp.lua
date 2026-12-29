local M = {}

function M.is_tangi(client)
  return client.name == "tangi" or client.name == "tangi-lsp"
    or (client.server_info and client.server_info.name == "tangi-lsp")
end

function M.root(buf, config)
  local path = vim.api.nvim_buf_get_name(buf)
  local marker = vim.fs.find(config.root_markers, {
    upward = true, path = vim.fs.dirname(path),
  })[1]
  return marker and vim.fs.dirname(marker) or (path ~= "" and vim.fs.dirname(path) or vim.fn.getcwd())
end

-- Match the CLI's implicit project selection: package.json takes precedence
-- over every tsconfig ancestor, and lockfiles never create package boundaries.
function M.project_root(buf)
  local directory = vim.fs.dirname(vim.api.nvim_buf_get_name(buf))
  local marker = vim.fs.find("package.json", { upward = true, path = directory })[1]
    or vim.fs.find("tsconfig.json", { upward = true, path = directory })[1]
  return marker and vim.fs.dirname(marker) or directory
end

function M.contains(path, root, windows)
  if path == "" then return false end
  local function normalize(value)
    value = vim.fs.normalize((value:gsub("\\", "/"))):gsub("/+$", "")
    if windows or vim.fn.has("win32") == 1 then value = value:lower() end
    return value
  end
  path, root = normalize(path), normalize(root)
  return path == root or vim.startswith(path, root .. "/")
end

function M.attach(buf, config)
  if vim.g.tangi_lsp == false then return end
  for _, client in ipairs(vim.lsp.get_clients({ bufnr = buf })) do
    if M.is_tangi(client) then return end
  end
  -- Native user configurations own attachment and their settings.
  if vim.lsp.is_enabled and (vim.lsp.is_enabled("tangi-lsp") or vim.lsp.is_enabled("tangi")) then return end
  vim.lsp.start({
    name = "tangi", cmd = require('tangi').command('lsp'), root_dir = M.project_root(buf),
    tangi_managed = true,
    capabilities = config.capabilities, on_attach = config.on_attach,
    settings = config.settings, init_options = config.init_options,
  }, { bufnr = buf, reuse_client = function(client, candidate)
    return client.config.tangi_managed == true and client.config.root_dir == candidate.root_dir
      and vim.deep_equal(client.config.cmd, candidate.cmd)
  end })
end

function M.setup(config)
  local group = vim.api.nvim_create_augroup("TangiLsp", { clear = true })
  vim.api.nvim_create_autocmd("FileType", {
    group = group, pattern = "tangi",
    callback = function(args) M.attach(args.buf, config) end,
  })
  vim.api.nvim_create_autocmd("BufWritePre", {
    group = group, pattern = "*.tg",
    callback = function(args)
      if vim.g.tangi_format_on_save == true then require("tangi.commands").format(args.buf) end
    end,
  })
  for _, buf in ipairs(vim.api.nvim_list_bufs()) do
    if vim.api.nvim_buf_is_loaded(buf) and vim.bo[buf].filetype == "tangi" then M.attach(buf, config) end
  end
end

return M
