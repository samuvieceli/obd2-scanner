# Recent decisions

A short summary of the project owner's decisions that have not yet become a numbered rule or that change what to do **now**. When a decision stops applying or becomes a rule in [REGRAS-DO-PROJETO.md](REGRAS-DO-PROJETO.md), remove it from here. Keep this file short.

- **Beta version:** the `0.9.0-beta` draft is awaiting the owner's request to publish. Before publishing, wait for CI on the current `main` and rebuild the draft using **Run workflow** on `main` in the **Release** workflow.
- **Version 1.0.0:** only after the owner tests it in their own car (T15).
- **Installer:** only `.exe` and portable `.zip` (T20).
- **AI model and effort:** start with the cheapest that works and step up only when stuck; Opus 5.5 high or Fable only with the owner's approval; never `max` (T24, details in `AGENTS.md`).
- **Continuity between AIs:** always save, draft PR with a handoff card; another AI takes over after 6 hours without a push (T5, details in `AGENTS.md`).
- **Rules or CI PRs:** only merge with the `aprovado-pelo-dono` label, added by the owner (T18).
