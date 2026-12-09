# Recent decisions

A short summary of the project owner's decisions that have not yet become a numbered rule or that change what to do **now**. When a decision stops applying or becomes a rule in [REGRAS-DO-PROJETO.md](REGRAS-DO-PROJETO.md), remove it from here. Keep this file short.

- **Beta version:** the `0.9.0-beta` draft is awaiting the owner's request to publish. The GitHub draft is still from the 2026-12-01 `main` (`eb67a76`). Before publishing, wait for CI on the current `main` and rebuild the draft using **Run workflow** on `main` in the **Release** workflow.
- **Before the next car test:** the program installed on the owner's computer is older than `main` (old recording format, without the 2026-12-03 fixes). The owner should install the newest "Versão de teste" from the Releases page (see `docs/TESTAR-NO-WINDOWS.md`).
- **Actions only the owner does on GitHub:** dismiss [Dependabot alert #1](https://github.com/samuvieceli/obd2-scanner/security/dependabot/1) (`glib`, Linux build only) as "Vulnerable code is not actually used"; add the `aprovado-pelo-dono` label to the PRs that wait for it (list in T18).
