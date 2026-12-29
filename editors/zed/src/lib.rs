use zed_extension_api::{self as zed, settings::LspSettings, Command, LanguageServerId, Worktree};

struct Tangi;

impl zed::Extension for Tangi {
    fn new() -> Self {
        Self
    }

    fn language_server_command(
        &mut self,
        id: &LanguageServerId,
        worktree: &Worktree,
    ) -> zed::Result<Command> {
        let settings = LspSettings::for_worktree(id.as_ref(), worktree)?;
        let binary = settings.binary;
        let configured = binary.as_ref().and_then(|b| b.path.clone());
        let command = configured.or_else(|| worktree.which("tangi")).ok_or_else(|| {
            "Tangi compiler not found. Install the verified Tangi CLI and expose it on your project shell PATH (including mise), or set lsp.tangi.binary.path to an installed compiler. Automatic downloads are disabled because this extension cannot authenticate release bytes.".to_string()
        })?;
        let mut env = worktree.shell_env();
        if let Some(overrides) = binary.as_ref().and_then(|b| b.env.as_ref()) {
            for (name, value) in overrides {
                env.retain(|(existing, _)| existing != name);
                env.push((name.clone(), value.clone()));
            }
        }
        let args = binary
            .and_then(|b| b.arguments)
            .unwrap_or_else(|| vec!["lsp".into()]);
        Ok(Command { command, args, env })
    }
}

zed::register_extension!(Tangi);
