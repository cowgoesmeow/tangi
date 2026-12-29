# 0.47.0 · Protect the specification during agent edits

[Previous plan](https://github.com/cowgoesmeow/tangi/blob/v0.46.0/tangi-roadmap/TASKS.md) · [Baseline](BASELINE.md) · [Roadmap](README.md)

- Check a candidate against a separately supplied trusted source. Protect the selected signature and normalized assumptions and postcondition before solving.
- Require both the guarantee and equality to the previous implementation on the allowed domain. Report both results for a differing witness.
- Include focused source context in the JSON report and document why a fixed invocation and baseline belong outside the editing agent's control.
- Verify signature drift, weakened specifications, a passing yet inequivalent rewrite, and an equivalent rewrite. Compare against 0.46.0.
