# Recent decisions

A short summary of the project owner's decisions that have not yet become a numbered rule or that change what to do **now**. When a decision stops applying or becomes a rule in [REGRAS-DO-PROJETO.md](REGRAS-DO-PROJETO.md), remove it from here. Keep this file short.

- **Beta version:** the `0.9.0-beta` draft exists on GitHub, but it **must not be published** until the owner asks. Before publishing, rebuild the draft from the current `main` (`release.yml` workflow, "Run workflow").
- **Version 1.0.0:** only after the owner tests it in their own car (T15).
- **Installer:** only `.exe` and portable `.zip` (T20).
- **Debug mode (approved, in progress):** a log of the conversations with the adapter and of errors, exportable as a zip, so an AI can diagnose problems without guessing.
- **Parallel work:** independent tasks run at the same time, each on its own *branch* (T18).
- **Interrupted work** (usage limit) resumes on its own; save progress (commit/push) when credits are running out (T5).
