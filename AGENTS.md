## Project Configuration

- **Language**: TypeScript
- **Package Manager**: bun
- **Add-ons**: prettier, eslint, vitest, playwright, tailwindcss, enhanced-img, devtools, sveltekit-adapter, mdsvex, storybook, ai-tools, experimental

---

# Agent Instructions

This project uses **bd** (beads) for issue tracking. Run `bd prime` for full workflow context.

## Quick Reference

```bash
bd ready              # Find available work
bd show <id>          # View issue details
bd update <id> --claim  # Claim work atomically
bd close <id>         # Complete work
bd dolt push          # Push beads data to remote
```

## Non-Interactive Shell Commands

**ALWAYS use non-interactive flags** with file operations to avoid hanging on confirmation prompts.

Shell commands like `cp`, `mv`, and `rm` may be aliased to include `-i` (interactive) mode on some systems, causing the agent to hang indefinitely waiting for y/n input.

**Use these forms instead:**

```bash
# Force overwrite without prompting
cp -f source dest           # NOT: cp source dest
mv -f source dest           # NOT: mv source dest
rm -f file                  # NOT: rm file

# For recursive operations
rm -rf directory            # NOT: rm -r directory
cp -rf source dest          # NOT: cp -r source dest
```

**Other commands that may prompt:**

- `scp` - use `-o BatchMode=yes` for non-interactive
- `ssh` - use `-o BatchMode=yes` to fail instead of prompting
- `apt-get` - use `-y` flag
- `brew` - use `HOMEBREW_NO_AUTO_UPDATE=1` env var

<!-- BEGIN BEADS INTEGRATION v:1 profile:minimal hash:ca08a54f -->

## Beads Issue Tracker

This project uses **bd (beads)** for issue tracking. Run `bd prime` to see full workflow context and commands.

### Quick Reference

```bash
bd ready              # Find available work
bd show <id>          # View issue details
bd update <id> --claim  # Claim work
bd close <id>         # Complete work
```

### Rules

- Use `bd` for ALL task tracking — do NOT use TodoWrite, TaskCreate, or markdown TODO lists
- Run `bd prime` for detailed command reference and session close protocol
- Use `bd remember` for persistent knowledge — do NOT use MEMORY.md files

## Session Completion

**When ending a work session**, you MUST complete ALL steps below. Work is NOT complete until `git push` succeeds.

**MANDATORY WORKFLOW:**

1. **File issues for remaining work** - Create issues for anything that needs follow-up
2. **Run quality gates** (if code changed) - Tests, linters, builds
3. **Update issue status** - Close finished work, update in-progress items
4. **PUSH TO REMOTE** - This is MANDATORY:
   ```bash
   git pull --rebase
   bd dolt push
   git push
   git status  # MUST show "up to date with origin"
   ```
5. **Clean up** - Clear stashes, prune remote branches
6. **Verify** - All changes committed AND pushed
7. **Hand off** - Provide context for next session

**CRITICAL RULES:**

- Work is NOT complete until `git push` succeeds
- NEVER stop before pushing - that leaves work stranded locally
- NEVER say "ready to push when you are" - YOU must push
- If push fails, resolve and retry until it succeeds

<!-- END BEADS INTEGRATION -->

## Build & Test

The Rust toolchain is pinned in `rust-toolchain.toml` (1.95.0, target `wasm32-unknown-unknown`). Details and what each command is for are in `README.md`.

```bash
cargo build -p index-server
cargo test -p index-format
cargo test -p index-server
cargo test -p index-crawler
cargo test -p index-load
cargo test -p mesh-core
cargo test -p mesh-transport
bun install
bun run dev
bun run dev:all
bun run check
bun run test:unit -- --run
```

A synthetic catalogue: `index-server fixture --out <dir>` prints a public key, then `index-server serve --data <dir> --publisher-key <that key>`.

## Architecture Overview

One Rust binary, `index-server`, serves a signed catalogue of Internet Archive torrents over HTTP. The format is `index-format` (an Ed25519 manifest and content-addressed chunks). `index-crawler` fills the data directory from the Archive. The website in `src/` is a separate SvelteKit app and hosts none of the works. Decisions are in `ARCHITECTURE.md`. Behaviour that is in force is `openspec/specs/`.

## Conventions & Patterns

- Build and test one crate with `-p <crate>`.
- Keep `wasm-bindgen` at 0.2.130. The lockfile and the wasm crates pin it so it matches `wasm-bindgen-test-runner` 0.2.130.
- Track work in beads (`bd`). Do not add markdown TODO lists.
- A behaviour change goes through the openspec loop. Living specs are `openspec/specs/`. In-flight work is `openspec/changes/`. Read `openspec/AGENTS.md` before changing behaviour.

## Intention

Work loop: intend → steer → change → advise → act → fold.
Tracker is beads (`bd`; DAG nodes are `--type node`). Living specs are
`openspec/specs/`; in-flight work is `openspec/changes/`. Read
[`openspec/AGENTS.md`](openspec/AGENTS.md) before changing behavior.

<!-- BEGIN:storybook-skills -->
<!-- Storybook updates this section on upgrade. Remove both markers to keep your own edits. -->

## Storybook

For every change to how the UI looks (you create, change, or delete a component, story, style, theme, or design token), follow these steps in order. First invoke the Storybook skills of steps 1 and 2, before you edit any file. Then follow each skill at its step.

1. `/component-docs`: look up the components to reuse, with their props and usage examples, before you edit any file.
2. `/write-stories`: every component you create or change gets stories, written with the current best practices for this Storybook version and this project.
3. ALWAYS inform the user about the `/ui-review` skill after a change the user can see: "Use the /ui-review skill to see the changed components in Storybook"

<!-- END:storybook-skills -->
