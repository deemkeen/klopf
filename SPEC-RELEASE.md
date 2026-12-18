# Klopf: Release Spec

Written on 8 December 2026 against commit `5a86596`. Export this tab as `SPEC-RELEASE.md`. It adds no feature to the protocol. It covers what a stranger needs to use Klopf.

Changed on 8 December 2026: Klopf is also published on crates.io, and R4 describes the CI and the release pipeline.

## Goal

Today only the author can install Klopf. After this block, a person who has never seen it installs it, links with a second person and lets an agent fetch one file, with the README as the only help.

The block passes when this works:

1. Ben has never seen Klopf. He opens the public repository on a Mac or a Linux machine.
2. He installs Klopf with one line from the README. He needs no Rust.
3. He runs `klopf setup` and answers two questions. The daemon runs and comes back after a restart of the computer.
4. He connects his agent with one line that Klopf printed.
5. Anna sends him an invite. He links, and both check the PIN.
6. Anna shares a folder. Ben's agent lists it and fetches one file.
7. Ben needed no help from the author and at most 15 minutes. What he stumbled over is written down and fixed.

## Scope

| In | Out |
| --- | --- |
| Public repository on GitHub with CI and a release pipeline | Windows |
| Builds for macOS and Linux, an install script and the crate on crates.io | npm, auto-update |
| Setup without the web UI | Local agents block: next, with its own spec |
| The daemon as a service of the user | Discovery, mailbox, own relay |
| One line to connect an agent | Telemetry, website, pricing |
| README as the first page | New protocol messages |
| The two open findings of the Stage 2 review |  |
| Acceptance with an outside person |  |

Since 0.11.0 there is also a Homebrew tap, `deemkeen/homebrew-klopf`, outside this repository. Its formula
installs the release archives. The last job of the release, `update-tap`, runs `scripts/bump.sh <version>` there,
checks one archive against the new sum and pushes, with a deploy key that may write to the tap only
(`TAP_DEPLOY_KEY` in the environment `homebrew`, for tags `v*`). By hand, the script does the same.

## Decisions

| Decision | State |
| --- | --- |
| Platforms are macOS (arm64, x86\_64) and Linux (x86\_64, aarch64). The author tested macOS to Linux by hand. | Made |
| Klopf keeps `presets::N0`: relays and address lookup by n0. The README says so in plain words. | Made |
| No telemetry. Reach is read from release downloads, crates.io downloads and issues. | Made |
| The license stays MIT OR Apache-2.0, confirmed by the author on 8 December 2026. The first public version is 0.2.0. The crate klopf 0.0.0 on crates.io is the author's placeholder of 6 December 2026. | Made |
| Klopf prints the line that connects an agent. It does not write into the configuration of other programs. | Made |
| First sentence of the README: "Let another person's agent read a folder on your computer, with an end date and a receipt." Messages are the way there, not the headline. | Changed by the author on 9 December 2026: agents working together come first. Messages, an agent that starts when a message arrives, and so several agents on several computers on one task; shared folders follow. The README has a part "Let a message start an agent" after linking |
| Where the repository lives and what it is called. A repository `klopf` under your own account works. An organisation named `klopf` is taken on GitHub. | Open, yours |
| Publish the history or start with one new commit. The 31 commits carry your private e-mail address. | Open, yours |
| Trademark search for the name before or after publishing. | Open, yours |

Decisions on the release pipeline, added on 8 December 2026:

- **Klopf is published on crates.io as `klopf`.** Made by the author.
- **The public repository is on GitHub.** Trusted Publishing of crates.io works with GitHub Actions and GitLab.com, not with Gitea. Gitea can stay as a mirror. This narrows the open row above: only the account and the name are open.
- **A release starts with a tag that you push.** No bot changes versions or opens pull requests. Proposed: one person releases, and a bot with write access to the repository is one more thing to trust.
- **No crates.io token is stored anywhere.** The workflow gets a short-lived one through Trusted Publishing.
- **Publishing waits for your click** in the GitHub environment `release`.
- **crates.io comes last in a release.** A version there cannot be replaced, only yanked.

## What to build

### R1 Ready to be public

- `valid_segment` also refuses the Unicode direction and invisible format characters: U+200B to U+200F, U+202A to U+202E, U+2060 to U+2069 and U+FEFF.
- The build fails on a non-Unix target with one sentence: "Klopf does not support Windows yet." Today `same_node` and `same_entry` return `true` there, so the check for a swapped file would be off.
- The history and all files are checked for secrets, tokens, private host names and personal paths. The result goes into `CHECKS.md`.
- `SECURITY.md` says how to report a flaw and names the known limits: `spake2` has no audit, relays are run by n0, and a stolen API token can store a command.
- CI runs `cargo fmt --check`, `cargo clippy` and `cargo test` on macOS and Linux for every push. R4 has the full list.

### R2 Setup without the web UI

- `klopf setup --name <your name> --device <name of this computer>` does what the first page of the web UI does today. On a terminal without the flags it asks the two questions. It installs the service, starts the daemon, stores the names and prints the next step.
- `klopf service install`, `remove`, `restart` and `status`. On macOS this is a LaunchAgent in `~/Library/LaunchAgents`, on Linux a systemd user unit in `~/.config/systemd/user`. The daemon runs as the user, never as root, and is started again after a failure.
- The service file carries the `PATH` of the shell that installed it. Without it, a command such as `claude` under "When a message arrives" is not found. The Agents page says "claude was not found" when the program of a command is missing.
- On a Linux machine nobody is logged in to, the user unit stops at logout. `klopf setup` turns on linger for the account, without root (2026-12-13; before, it only printed the command).
- Without systemd, `klopf setup` says so and prints the `klopf daemon` line.
- `--json` on `setup`, `status`, `invite`, `link` and `contacts` prints one JSON line, so an agent with a shell can do the setup for its user.

### R3 Connecting an agent

- `klopf agent add <name>` and `klopf agent connect <name>` print the lines that connect an agent: one for Claude Code, one for Codex, and the JSON for every other MCP client. Each line has the full path to `klopf` when it is not on the `PATH`.
- `AGENTS.md` in the repository tells an agent with a shell how to install Klopf, run the setup and connect itself. It repeats the rule of the skill: linking, sharing and everything under "Your user's" stay with the person.

### R4 CI, releases and install

**CI** is the workflow `ci.yml`. It runs on every push and pull request:

- `cargo fmt --check`, `cargo clippy -- -D warnings` and `cargo test --locked` on macOS and Linux.
- A build with Rust 1.91, the `rust-version` of the crate.
- `cargo publish --dry-run --locked`. A crate that would not publish fails here and not on the day of a release.
- `cargo deny check advisories licenses`, also once a week without a push. A known flaw in a dependency then shows up by itself.
- Every action is pinned to a commit, and the token of the workflow can only read. Dependabot proposes updates for actions and crates.

**The crate:**

- `publish = false` goes. `Cargo.toml` gains `repository`, `readme`, `keywords` and `categories`.
- `include` limits the package to `src`, `Cargo.toml`, `Cargo.lock`, `README.md` and both license files. The specs and `CHECKS.md` stay in the repository.
- `cargo install klopf --locked` builds Klopf with Rust 1.91 or newer.
- `[package.metadata.binstall]` points to the release archives, so `cargo binstall klopf` loads a binary and builds nothing.

**Once, by you:**

1. Create the repository on GitHub.
2. Add the environment `release` with yourself as required reviewer.
3. On crates.io, in the settings of the crate, add the repository, the workflow `release.yml` and the environment `release` as trusted publisher.

**A release** is the workflow `release.yml`. It runs on a tag `v*`:

1. You set the version in `Cargo.toml`, write its section in `CHANGELOG.md` and push the tag, for example `v0.2.0`.
2. The workflow stops when the tag, the version in `Cargo.toml` and the newest section of `CHANGELOG.md` do not name the same version.
3. It runs the checks of the CI again.
4. It builds the four targets. Each archive holds `klopf`, both license files and the README. A file `SHA256SUMS` lists the checksums, and each archive gets a build attestation.
5. It creates the GitHub release as a draft, with the section of the changelog as its text.
6. It waits for your approval in the environment `release`.
7. It publishes the crate: `rust-lang/crates-io-auth-action` gives a short-lived token, and `cargo publish --locked` uses it.
8. It publishes the draft release.

A tag with a suffix, such as `v0.2.0-rc.1`, runs steps 2 to 5, marks the release as a pre-release and publishes no crate. So the pipeline can be tried without using up a version on crates.io.

When step 7 fails, the draft stays a draft and nothing is public. When step 8 fails after step 7, run it again: the crate is out, and the release only needs publishing.

**Install:**

- `install.sh` in the repository finds the system and the processor, loads the newest release, checks the SHA-256, puts `klopf` into `~/.local/bin` and prints "Next: klopf setup". It never uses `sudo`. It says when `~/.local/bin` is not on the `PATH`. `KLOPF_VERSION` picks a version.
- Running `install.sh` again updates Klopf and restarts the service when one is installed.
- The README names three ways in this order: `install.sh`, `cargo binstall klopf`, `cargo install klopf --locked`.
- To remove Klopf: `klopf service remove`, then delete the binary. The data directory stays, and the README says where it is.

**Versions:**

- `klopf --version` prints the version, and the commit when the build knows it. A build from the crate knows only the version.
- A CLI that talks to a daemon of another version says: "The daemon runs 0.2.0, this is 0.2.1. Run `klopf service restart`."
- A daemon that finds a newer database than it knows refuses to start with one sentence. An older one is moved forward as today.

### R5 README as the first page

In this order, with the status section gone:

1. One sentence on what Klopf is, then four commands with Anna and Ben.
2. Install, setup, connect your agent.
3. Link with a person and check the PIN.
4. Share a folder, fetch a file.
5. Two uses, each with its commands: two people, and your own laptop with your own server.
6. What Klopf does not do, and the known limits: both computers must be online to exchange, a queued message waits at most 24 hours, a file has at most 10 MiB, 10 MiB over a public relay took 84 seconds, no Windows.
7. Security in five lines, with a link to `SECURITY.md`.
8. Build from source, last.

The README promises nothing about agents on one computer talking to each other. That is the local agents block.

### R6 Acceptance

The pass test at the top, with one outside person on macOS or Linux. The steps of M13 can run in the same session. The author watches and does not help.

## Milestones

| Milestone | Contains | Done when |
| --- | --- | --- |
| R1 | Findings, history check, `SECURITY.md`, CI | CI is green on both systems |
| R2 | `klopf setup`, service, `--json` | A new machine is set up with one command and survives a restart |
| R3 | Connect lines, `AGENTS.md` | Claude Code and Codex connect with the printed line |
| R4 | CI, crate, release pipeline, `install.sh`, versions | A tag with a suffix gives a pre-release with four archives, and a machine without Rust installs from it |
| R5 | README | A reader finds install, setup and the first share without scrolling back |
| R6 | Acceptance | The pass test passes |

## Verify first

Check these before R2 and R4 and write the results here.

- [x] A binary loaded with `curl` starts on a Mac that never built Klopf, without a warning from the system.
  Checked 2026-12-09 on macOS 27.2 (arm64), on the author's Mac, since no other Mac was at hand: a release build, packed with `tar czf`, served from `127.0.0.1` and loaded with `curl`. Neither the archive nor the unpacked binary has `com.apple.quarantine`; `klopf --version` runs without a dialog. The binary carries the linker's ad-hoc signature (`flags=adhoc,linker-signed`), which is all Apple silicon needs to run it. `spctl --assess` says "rejected" (not notarized), but Gatekeeper only checks quarantined files. Apple DTS confirms that curl does not quarantine (developer.apple.com/forums/thread/666452). A download through a browser is quarantined and blocked; since macOS 15 only System Settings → Privacy & Security lets it run. So the README installs with curl, and says `xattr -d com.apple.quarantine klopf` for a browser download. A second Mac that never built Klopf stays a check for R6.
- [x] A static Linux build (musl) works with iroh, `ring` and the bundled SQLite. If not, build against the oldest glibc the runners offer.
  Open: no Linux and no container runtime here (the local Rust has no musl target and Docker is not running). R4 builds the Linux targets for musl with a plain `cargo build --target …-musl` on native Linux runners, x86_64 and arm64, (`musl-tools` for the C parts of `ring` and SQLite); the first pre-release tag shows whether it builds and starts. If it does not, the fallback is glibc on `ubuntu-24.04`/`ubuntu-24.04-arm`.
  Built on 9 December 2026 by `release.yml` for v0.2.0 on `ubuntu-24.04` and `ubuntu-24.04-arm` with `musl-tools`; `klopf --version` ran on both runners. Not yet run on a Linux machine outside CI.
- [x] A daemon started by the LaunchAgent still shows notices through `osascript` and finds `claude` with the stored `PATH`.
  Checked 2026-12-09 on macOS 27.2 with two throwaway LaunchAgents in the GUI domain (`launchctl bootstrap gui/<uid>`), removed afterwards. Both ran `osascript -e 'display notification …'` with exit code 0. With the installing shell's `PATH` in `EnvironmentVariables`, `command -v claude` found `~/.local/bin/claude`; without it launchd's `PATH` is `/usr/bin:/bin:/usr/sbin:/sbin` and `claude` is missing. So the service file must carry `PATH`. Whether the notice was shown on screen is for the person in front of the Mac to see; the agent runs in the user's GUI session, which is where notices are allowed.
- [ ] A daemon started by the systemd user unit shows notices through `notify-send` on a desktop, and keeps running on a server after logout with linger on.
  Open: no Linux machine here. Known from systemd: a user unit gets `DISPLAY`/`DBUS_SESSION_BUS_ADDRESS` only if the session imported them (`systemctl --user import-environment`, done by most desktops); without a bus `notify-send` fails and Klopf only logs the notice. Without linger the user manager, and the daemon, stop at the last logout. To check on a desktop and on a server before R6.
- [x] The exact lines that add an MCP server in the current Claude Code and Codex.
  From the docs on 2026-12-09 (code.claude.com/docs/en/mcp; developers.openai.com/codex/mcp), not run here:
  Claude Code: `claude mcp add --transport stdio --scope user klopf -- /full/path/klopf mcp --agent tax` (options before the name, the server command after `--`; scopes `local` (default), `project`, `user`).
  Codex: `codex mcp add klopf -- /full/path/klopf mcp --agent tax`, or in `~/.codex/config.toml` the table `[mcp_servers.klopf]` with `command = "/full/path/klopf"` and `args = ["mcp", "--agent", "tax"]`.
- [x] The CI runners for all four targets are free for a public repository.
  From docs.github.com (GitHub-hosted runners) and actions/runner-images on 2026-12-09, all free for public repositories: `macos-15` (arm64), `macos-15-intel` (x86_64), `ubuntu-24.04` (x86_64), `ubuntu-24.04-arm` (aarch64). `macos-13` is retired; the macOS 15 images retire on 2027-11-29, after that `macos-26` and `macos-26-intel`. `ubuntu-22.04` is deprecated and retires on 2027-04-17, so it is not used.

* [x] `cargo publish --dry-run --locked` passes, and the package is far below the 10 MB limit of crates.io.
  Checked 2026-12-09 with the R4 `Cargo.toml`: 74 files, 1.2 MiB, 311.9 KiB compressed. The dry run also found `serde` 1.0.229 yanked in `Cargo.lock`; it moved to 1.0.230 (with `serde_core` and `serde_derive`), no new dependency. The output is in CHECKS.md.
* [x] Trusted Publishing accepts the workflow `release.yml` with the environment `release` for the crate `klopf`.
  From the docs on 2026-12-09 (crates.io/docs/trusted-publishing): a trusted publisher for GitHub takes the owner, the repository, the workflow file name and an optional environment, and it can only be added to a crate that exists, by one of its owners. `klopf` 0.0.0 exists, so no token is needed at all. `rust-lang/crates-io-auth-action` needs `id-token: write` and gives `steps.<id>.outputs.token`, valid 30 minutes and revoked after the job. crates.io also has a per-crate switch to accept only Trusted Publishing. Open until the repository exists: adding the publisher is step 3 of "Once, by you".
  Yes: on 9 December 2026 `release.yml` published `klopf` 0.2.0 through the environment `release`, and crates.io marks the version as published by Trusted Publishing.
* [ ] `cargo binstall klopf` finds the archives of a pre-release under the chosen names.
  From the cargo-binstall docs on 2026-12-09 (SUPPORT.md, v1.29.0): `pkg-url = "{ repo }/releases/download/v{ version }/klopf-v{ version }-{ target }.tar.gz"`, `bin-dir = "klopf-v{ version }-{ target }/{ bin }{ binary-ext }"`, `pkg-fmt = "tgz"` match the archives of release.yml. binstall takes the version from crates.io, and a pre-release is never published there, so `cargo binstall klopf` cannot find 0.2.0-rc.1 by name. To try it against a pre-release: `cargo binstall --manifest-path Cargo.toml --disable-strategies quick-install,compile klopf` in a checkout whose `Cargo.toml` says 0.2.0-rc.1, or `--git <repository> --tag v0.2.0-rc.1`. On Linux binstall falls back from the `gnu` to the `musl` target name. Open until the first pre-release exists.
* [x] Build attestations are free for a public repository.
  From github.com/actions/attest-build-provenance on 2026-12-09: available in public repositories on all current GitHub plans; private repositories need Enterprise Cloud. The job needs `id-token: write`, `attestations: write` and `contents: read`. Version 4 of the action wraps `actions/attest`; release.yml uses attest-build-provenance v4.2.2, pinned.

## Tests

- `klopf setup` twice: the second run changes nothing and says that Klopf is set up.
- The written service file names the user's binary, the stored `PATH` and no root.
- `install.sh` refuses an archive with a wrong checksum and leaves the old binary in place.
- A file name with U+202E is refused by `valid_segment`.
- Every `--json` output is one line and parses.
- A CLI and a daemon of different versions give the sentence above.

* The release workflow stops on a tag `v0.2.1` when `Cargo.toml` says 0.2.0.
* A tag `v0.2.0-rc.1` creates a pre-release and starts no publish job.
* The package that `cargo package --list` prints holds no spec, no `CHECKS.md` and nothing from `target`.
