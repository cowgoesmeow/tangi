---
name: floe-release
description: Plan or review a Privfloe roadmap, integrate task PRs, verify or publish a Floe release, update the local CLI or a requested consumer pin, or check stale Floe workspaces.
---

# Floe release workflow

Use only the requested phase. A request to prepare a release is not permission to publish it. Keep hosted CI off; use JJ and local checks rather than the generic `ship` and `land` automation.

- [Plan, review and verify](references/candidate.md): task PRs target the draft release bookmark, not `dev` or `main`.
- [Promote and distribute](references/distribution.md): after explicit approval, promote the reviewed tree and publish through mise. Local CLI and Wavelength updates are separate requests.

For cleanup, use `jj workspace list` in Floe. Confirm ownership, merged work and a clean, inactive workspace before forgetting it and removing its directory. Preserve `default`, unmerged changes and other agents' work. Never prune sibling projects or infer ownership from a directory name.
