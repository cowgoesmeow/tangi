---
name: tangi-release
description: Plan, implement or review a Tangi roadmap in one temporary JJ workspace, verify or publish a Tangi release, update the local CLI or a requested consumer pin, or check stale Tangi workspaces.
---

- [Plan, review and verify](references/candidate.md): one temporary JJ workspace, one release bookmark and one draft PR to `dev`. Work inline by default. Keep task commits separate, batch independent review at the integrated candidate, then qualify the stable build. This overrides generic per-issue worktree and PR rules.

Use only the requested phase. A request to prepare a release is not permission to publish it. Keep hosted CI off; use JJ and local checks rather than the generic `ship` and `land` automation.

- [Plan, review and verify](references/candidate.md): one temporary JJ workspace, one release bookmark and one draft PR to `dev` per release. Separate tasks by commit, never by workspace, bookmark or PR. This overrides generic per-issue worktree rules.
- [Promote and distribute](references/distribution.md): after explicit approval, promote the reviewed tree and publish through mise. Local CLI and Wavelength updates are separate requests.

After publication and verification, remove only that release's temporary workspace. From `default`, use `jj workspace list` to confirm its identity and path. Verify ownership, a clean and inactive workspace, and all work merged into both `dev` and `main` before `jj workspace remove <name>`. If unsure, leave it and report why. Preserve `default`, `tangi-docs` and other agents' work. Never prune sibling projects or infer ownership from a directory name.
