local root = assert(vim.env.TANGI_EDITOR_ROOT)
local fixture = assert(vim.env.TANGI_EDITOR_FIXTURE)
vim.opt.runtimepath:prepend(fixture .. "/editors/neovim")
local target = vim.fn.stdpath("data") .. "/site/parser/tangi.so"
local function bytes(path)
  local file = assert(io.open(path, "rb"))
  local content = file:read("*a")
  file:close()
  return content
end
require("tangi").setup({ cmd = { vim.env.TANGI_EDITOR_BINARY, "lsp" } })
local compat = require("tangi.compat")
local function check()
  local result = compat.parser()
  assert(result.status == "compatible", vim.inspect(result))
  local source = "const address = user |> send(_.profile.name, _.email)"
  local tree = vim.treesitter.get_string_parser(source, "tangi"):parse()[1]
  assert(not tree:root():has_error(), "installed parser rejected pipe projections")
  local query = assert(vim.treesitter.query.get("tangi", "highlights"))
  local projections = 0
  for id, node in query:iter_captures(tree:root(), source) do
    if query.captures[id] == "variable.parameter" and vim.treesitter.get_node_text(node, source) == "_" then
      projections = projections + 1
    end
  end
  assert(projections == 2, "installed query missed pipe projections")

  local offer = bytes(root .. "/crates/tangi-cli/tests/build_interop/offer.tg")
  local parsed = vim.treesitter.get_string_parser(offer, "tangi"):parse()[1]:root()
  assert(not parsed:has_error(), "installed parser rejected a guarded selection")
  for id, node in query:iter_captures(parsed, offer) do
    if query.captures[id] == "keyword" and vim.treesitter.get_node_text(node, offer) == "when" then
      return
    end
  end
  error("installed query missed the match guard")
end
if arg[1] == "first" then
  assert(vim.fn.isdirectory(vim.fn.stdpath("data") .. "/site") == 0)
  assert(compat.parser().status == "absent")
  vim.cmd("TangiUpdateParser")
  check()
elseif arg[1] == "rejected" then
  local before = bytes(target)
  local ok, err = pcall(vim.cmd, "TangiUpdateParser")
  assert(not ok and tostring(err):find("validation failed", 1, true), tostring(err))
  assert(bytes(target) == before, "failed validation replaced the old parser")
  assert(#vim.fn.glob(target .. ".tmp-*", false, true) == 0, "temporary parser leaked")
elseif arg[1] == "shadow" then
  local shadow = fixture .. "/shadow/parser/tangi.so"
  vim.fn.mkdir(vim.fn.fnamemodify(shadow, ":h"), "p")
  vim.fn.writefile(vim.fn.readfile(target, "b"), shadow, "b")
  vim.opt.runtimepath:prepend(fixture .. "/shadow")
  local before = bytes(target)
  local shadow_before = bytes(shadow)
  local ok, err = pcall(vim.cmd, "TangiUpdateParser")
  assert(not ok and tostring(err):find(shadow, 1, true), tostring(err))
  assert(bytes(target) == before and bytes(shadow) == shadow_before, "shadowing failure modified a parser")
elseif arg[1] == "stale" then
  local result = compat.parser()
  assert(result.status == "stale", vim.inspect(result))
  vim.cmd("TangiUpdateParser")
  -- A process that already loaded a grammar must restart, not claim the new
  -- on-disk library has replaced its loaded language.
  assert(compat.parser().status == "stale")
elseif arg[1] == "lower-priority" then
  local lower = fixture .. "/lower/parser/tangi.so"
  vim.fn.mkdir(vim.fn.fnamemodify(lower, ":h"), "p")
  vim.fn.writefile(vim.fn.readfile(target, "b"), lower, "b")
  local previous = bytes(lower)
  assert(vim.fn.delete(target) == 0)
  vim.opt.runtimepath:append(fixture .. "/lower")
  assert(vim.api.nvim_get_runtime_file("parser/tangi.*", true)[1] == lower)
  vim.cmd("TangiUpdateParser")
  assert(vim.api.nvim_get_runtime_file("parser/tangi.*", true)[1] == target,
    "new parser did not take precedence over the lower-priority installation")
  assert(bytes(lower) == previous, "update modified the lower-priority installation")
  check()
else
  check()
  local client = assert(vim.lsp.start({ name = "custom-tangi-alias", cmd = { vim.env.TANGI_EDITOR_BINARY, "lsp" }, root_dir = fixture }))
  assert(vim.wait(10000, function()
    local c = vim.lsp.get_client_by_id(client)
    return c and c.initialized
  end, 10), "Tangi LSP did not initialize")
  local report = table.concat(compat.report(compat.version), "\n")
  assert(report:find("Running LSP: compatible (version " .. compat.version .. ")", 1, true), report)
  local seen = {}
  vim.health = {
    start = function() end,
    ok = function(message) seen[#seen + 1] = message end,
    warn = function(message) seen[#seen + 1] = message end,
    error = function(message) error(message) end,
    info = function() end,
  }
  require("tangi.health").check()
  assert(table.concat(seen, "\n"):find("CLI: compatible", 1, true))
  assert(compat.compare(nil, compat.version) == "unknown")
  assert(compat.compare("0.7.0", compat.version) == "stale")
  vim.lsp.get_client_by_id(client):stop(true)
end
print("editor fixture " .. arg[1] .. ": OK")
vim.cmd("qa!")
