# Contributing

Thank you for helping improve mlxtop. Bug reports, documentation, provider
fixtures and focused implementation changes are all useful contributions.

## Before opening a change

Run the local checks:

macOS builds require Xcode Command Line Tools (including the macOS SDK and
libclang) for the safe `libproc` wrapper's generated bindings. The crate
denies unsafe Rust outside the IOKit bindings in `ioreport::native`.

~~~sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
python3 -m unittest discover -s scripts -p 'test_*.py'
shellcheck scripts/cicd.sh scripts/coverage.sh scripts/install.sh scripts/package-dmg.sh scripts/package-release.sh
cargo build --release --locked
python3 scripts/uat.py --binary target/release/mlxtop
~~~

CI runs the Rust checks and simulation UAT on macOS, Linux and Windows.
On Windows use `python scripts/uat.py --binary target/release/mlxtop.exe`.
Other Python tests on Windows cover the usage recorder only.

### Simulation acceptance tests

Run `python3 scripts/uat.py` to build and check the release binary in one step.
The suite uses temporary home and config directories. Each runner tests all
three simulated platforms. The same checks run before release packaging.
CI and private RC staging add `--full` to repeat all 48 polls under two
time zones. Use `--captures target/uat` for local JSON and
plain-text frames. No hardware measurements or recordings are needed.

To reproduce a failure, use the reported platform and poll with
`--simulate-at` and either `--once --json` or `--simulate-screen 166x42`.
See the [simulation guide](docs/USER_GUIDE.md#simulate-a-mac).

A new test must fail without the change it tests. To check, copy the file
aside, undo the change, run the one test, then copy the file back.

### Coverage gate

Production line coverage must stay at or above 90 percent on macOS and
Linux, the platforms CI measures (Windows code has no coverage gate). Install the tools once, then run the gate:

~~~sh
cargo install cargo-llvm-cov --locked
rustup component add llvm-tools-preview
scripts/coverage.sh
~~~

Cargo, rustc and the LLVM coverage tools must use matching toolchains. If
multiple Rust installations are present, select the intended toolchain before
running the gate. `LLVM_COV` and `LLVM_PROFDATA` can point to matching tools.

The script writes `coverage.json`, `summary.txt` and `uncovered.txt` to
`target/coverage/` (override with `COVERAGE_DIR`) and fails below
`COVERAGE_MIN_LINES` (default `90`). Tests live only in `src/tests/`; each
module declares `#[cfg(test)] #[path = "tests/<module>.rs"] mod tests;`. The
report excludes exactly `(^|/)src/tests/[^/]+\.rs$`, so the denominator is all
production Rust compiled for the host platform. The script refuses to run if a
production file contains `cfg(coverage)`, `coverage(off)`, `cfg(not(test))`,
or any other `#[cfg(test)]` item. Code that reads the host goes through the
`host::Host` seam, so collectors are tested with recorded command and file
fixtures instead of being excluded.

After running the gate, generate a browsable report from the same profiles:

~~~sh
cargo llvm-cov report --html --output-dir target/coverage \
  --ignore-filename-regex '(^|/)src/tests/[^/]+\.rs$'
~~~

Open `target/coverage/html/index.html`. CI uploads the JSON, summary and
uncovered-line reports as `coverage-macos-latest` and `coverage-ubuntu-latest`
artifacts. Coverage describes code exercised by tests; review assertions and
missing cases alongside the percentage.

For UI changes, test both the interactive dashboard and the static report:

~~~sh
./target/release/mlxtop
./target/release/mlxtop --once
~~~

## Release candidates

Use SemVer release candidates before a final release: `1.1.2-rc.1`,
`1.1.2-rc.2`, then `1.1.2`. Increment the positive RC number for each new
candidate of the same target version. When starting a new target version,
restart at `rc.1`.

A candidate is a series of commits, one per change, each with its tests and
its documentation. The last commit changes only the version and the
changelog. Its message is `X.Y.Z-rc.N: summary`.

1. Run the [local checks](#before-opening-a-change) and the
   [coverage gate](#coverage-gate). Coverage is the gate that most often
   stops a release, so run it for every candidate, not only the last one.
2. Update `docs/USER_GUIDE.md`, and `docs/CHART_SPEC.md` for a chart, for
   anything a user sees. Update the README's runtime table when a runtime's
   readings change.
3. Bump the version. The `mlxtop` entry in `Cargo.lock` must change with
   `Cargo.toml`:

   ~~~sh
   sed -i '' 's/^version = "X.Y.Z-rc.N"/version = "X.Y.Z-rc.M"/' Cargo.toml   # GNU sed: sed -i
   cargo update -p mlxtop --offline -q
   ~~~

4. Add `## X.Y.Z-rc.N — YYYY-MM-DD` at the top of `CHANGELOG.md`. Write it
   to [Writing release notes](#writing-release-notes): a short summary, then
   one item per change. Each item says what the user sees now and what was
   wrong before. Check it with `python3 scripts/check_release_notes.py`. CI
   fails a newest section that breaks the rules.

The CLI and dashboard obtain their version from Cargo. Rebuild with
`cargo build --locked` and check `./target/debug/mlxtop --version`.

Build and test candidates on your own machine: `python3 scripts/rc.py push
HOST` builds a native RC locally, stages it on a matching remote test host
(for example an Apple Silicon Mac running the runtime under test) and leaves
stable installs untouched; `python3 scripts/rc.py run HOST` opens it there.
`rc.py` refuses a version that is not `X.Y.Z-rc.N`. When a script runs
`push`, give it `< /dev/null` so nothing waits on the terminal. See
[Private RC testing over SSH](docs/USER_GUIDE.md#private-rc-testing-over-ssh).

Then try the candidate against a real runtime and read every view it
changes, at a large and a small terminal size. Tests miss what depends on
real request timing, real terminal sizes and real terminals. Three bugs in
3.7.1 showed up only there: a label one column too long and two KV cache
colours wrong. Check these by hand too:

- a change to what mlxtop sends or reads at start-up (the background query
  for theme `auto`): run it with an empty `HOME`, so a saved theme does not
  take part, in a terminal that answers and in one that does not;
- a change to keys: type them on another layout (`в` is the D key on a
  Russian layout), plus one key that does nothing, as a control;
- `mlxtop proxy`: send a streamed request through it, read its state file
  while the request runs, then stop the proxy and check it says so.

Say in the pull request what was tried live and what was not.

To offer a candidate to testers, publish it as a GitHub prerelease: follow
[Publishing a release](#publishing-a-release) with a `vX.Y.Z-rc.N` tag.
`mlxtop update --rc` installs the newest published release or prerelease.
Prereleases never become GitHub's latest release, so the README links,
`scripts/install.sh`, `scripts/install.ps1` and plain `mlxtop update` keep
following the latest final release and need no per-release edits.

## Writing release notes

Release notes are for someone who uses mlxtop and wants to know whether to
update. They are not a record of the work. A version's `CHANGELOG.md`
section becomes its GitHub release page word for word, so write it for that
reader.

1. **Open with a summary.** Two or three plain sentences say what the
   release is about, in the user's terms.
2. **Lead with what people will notice.** Use the headings `Highlights`,
   `Also improved` and `Fixed`, in that order, and at most five highlights.
3. **One change, one item.** Give a highlight a plain title in bold, then
   one to four short sentences. Say what the user sees now, and what was
   wrong before if it was a bug.
4. **Write about the screen, the command or the setting.** Leave out how it
   was built: function names, polling details, data structures. Leave out
   tests, refactoring and CI changes altogether.
5. **Keep sentences short.** One idea each, under 20 words where you can
   and never over 30. No semicolons. Make "mlxtop" or "you" the subject.
6. **Show the screen where it helps.** A code span with what appears, such
   as `draft 39% ▃▃▄▅`, beats a description of it.
7. **Say who it is for.** Name the engine or platform when a change applies
   to only one.
8. **Keep it to a screen.** A patch release or a candidate has at most 450
   words, a larger release 800. When it runs over, small items become one
   line each or go.
9. **End a final release with how to update.**

An item written as a record of the work:

> **The runtime's port is found from its process.** mlxtop asked each
> runtime at its default port, so a server started on another port was not
> found, and a default port held by something else was asked instead. mlxtop
> now reads which TCP ports the runtime's processes listen on (`lsof` on
> macOS, `ss` on Linux) and asks there: the default where the runtime listens
> on it, else its one port, else the first of its ports that answers.

The same item written for its reader:

> **mlxtop finds the engine's port by itself.** An engine started on another
> port used to go unnoticed. mlxtop now looks up the ports the engine's
> process listens on and connects there. A port or URL you set in the config
> still wins.

`python3 scripts/check_release_notes.py` checks the newest section for what
can be measured: the summary, sentence and item length, semicolons, the
word limit, and headings for work a user never sees. CI runs it with the
script tests. It can't tell whether the notes are clear. Before a release,
read them as someone who has never seen the code, and rewrite any item that
needs the source to be understood.

The same rules apply to the README and to pull request descriptions.

## Publishing a release

GitHub-hosted runners build every published release asset, for final
releases and for release candidates offered as prereleases.

1. Update the version in `Cargo.toml` and `Cargo.lock`, add a
   `## X.Y.Z — YYYY-MM-DD` section to `CHANGELOG.md` (a candidate may add
   `## X.Y.Z-rc.N — YYYY-MM-DD`; without one its notes are a one-line
   placeholder), and merge the change through a pull request. Write the
   section to [Writing release notes](#writing-release-notes). A final
   release has one section for the whole release, not one per candidate:
   the final section replaces the candidates' sections and is written new
   for someone updating from the last final release. Run
   `python3 scripts/check_release_notes.py` on it. The same commit updates
   the README's "What's new" section and adds every external contributor
   in the release to the README's Credits. Merge only when every check on
   the pull request has passed. Fix a failure and push again, never merge
   past it.
2. Pass the QA judge. `cargo test` already runs its rules on every screen
   (`every_screen_passes_the_qa_judge`: the anomaly colour only where the
   model is slowed, no noise phrases, panels and borders whole, at five
   terminal sizes). Before a final release, also have a model review the
   same screens against the UX rules; it fails on a blocker:

   ~~~sh
   QA_JUDGE_URL=http://127.0.0.1:8000/v1 python3 scripts/qa_judge.py --report qa.md
   ~~~

   Any OpenAI-compatible local server works; set `QA_JUDGE_API_KEY` if it
   needs a key. Attach `qa.md` to the release pull request.
3. Tag the merge commit on `main` and push the tag:

   ~~~sh
   git tag -a vX.Y.Z -m "mlxtop X.Y.Z" && git push origin vX.Y.Z
   ~~~

4. The `Release` workflow tests and builds on native runners: the Apple
   Silicon macOS archive and DMG installer, static musl archives for Linux
   x86_64 and ARM64, and a Windows x86_64 zip. `scripts/collect_licenses.py`
   bundles the dependency license texts once for all targets,
   `scripts/package-release.sh` assembles each archive with
   `BUILD-INFO.json`, and one `SHA256SUMS` covers all five downloads. The
   job checks that the tag matches the packaged version before it creates
   the release. The release's notes are the version's changelog section, so
   they are reviewed in the pull request of step 1.
5. A final `vX.Y.Z` tag needs nothing more. The workflow publishes the
   release once every asset is attached, as Latest when it is the highest
   version, and opens the Homebrew tap's bump pull request; the tap builds
   the bottles and publishes them (see [Homebrew](#homebrew)). A
   `vX.Y.Z-rc.N` tag stays a draft prerelease; review it and publish it:

   ~~~sh
   gh release edit vX.Y.Z-rc.N --draft=false   # a candidate stays a prerelease
   ~~~

6. For a final release, check that Homebrew delivers the new version once
   the tap's `brew pr-pull` run has finished:

   ~~~sh
   brew update && brew info --json=v2 maximpri/tap/mlxtop | jq -r '.formulae[0].versions.stable'
   ~~~

   Check that the release is Latest and has six files: the DMG, three
   `.tar.gz`, the Windows `.zip` and `SHA256SUMS`:

   ~~~sh
   gh release view vX.Y.Z -R maximpri/mlxtop --json isLatest,assets --jq '[.isLatest, (.assets | length)]'
   ~~~

7. Tell the reporters of the issues the release fixes that it is out, then
   close the issues. An issue stays open until its fix is in a final
   release, even if a candidate already has it.

Merged pull request branches are deleted by GitHub in both repositories, and
the tap deletes a bump's branch after publishing it.

### When a release goes wrong

- **A build or test job failed.** Re-run the failed jobs for a flaky
  failure. If code must change, fix it on `main`; move the tag
  (`git tag -d vX.Y.Z && git push --delete origin vX.Y.Z`, then tag again)
  only if nothing was published, otherwise bump the patch version.
- **The release job failed after creating a draft.** A final release is
  published only after its assets are attached, so a failed job leaves a
  draft. Delete the draft and keep the tag
  (`gh release delete vX.Y.Z --yes`), then re-run the job.
- **A published release is bad.** Mark the previous release Latest
  (`gh release edit vPREV --latest`) so the install scripts fall back to it,
  then publish a fixed patch release. `mlxtop update` never installs an
  older version, so users who already updated need the patch; anyone can
  pin a version with `MLXTOP_VERSION=X.Y.Z` on either install script.
- **Homebrew.** Revert the tap's bump commit. If the `homebrew` job failed or
  was skipped, run `scripts/bump-homebrew-tap.sh vX.Y.Z` by hand; it does
  nothing when the tap already has that version or its branch.

Pull requests that change the workflow or packaging scripts run the same
builds without publishing; the assets are attached to the run as artifacts.

Deploy a published or draft release to a test host with
`scripts/cicd.sh --release vX.Y.Z --host HOST`. It picks the archive for the
host's platform and verifies it against `SHA256SUMS` before installing.

### Homebrew

The [maximpri/tap](https://github.com/maximpri/homebrew-tap) formula installs
with `brew install maximpri/tap/mlxtop`. A final release bumps it without a
manual step:

1. The Release workflow's `homebrew` job runs
   `scripts/bump-homebrew-tap.sh vX.Y.Z`: it points the formula at the tag's
   source archive, drops the bottle block and opens a `mlxtop-X.Y.Z` pull
   request on the tap.
2. The tap's `brew test-bot` builds the bottles for macOS and Linux.
3. When that passes, the tap's `publish bump` workflow starts `brew pr-pull`,
   which uploads the bottles, pushes the formula to `main` and deletes the
   branch.

The job needs the repository secret `HOMEBREW_TAP_TOKEN`: a fine-grained
personal access token for `maximpri/homebrew-tap` with read and write access
to Contents and Pull requests. A pull request opened with the workflow's own
token would not start the tap's CI. Without the secret the job warns and
skips. To bump by hand, with `gh` logged in:

~~~sh
scripts/bump-homebrew-tap.sh vX.Y.Z            # --dry-run shows the change
~~~

`packaging/homebrew-core/` holds the formula and steps for submitting to
homebrew-core.

## Source layout

`main.rs` only declares modules and enters the application. `cli` handles arguments
and startup; `app` owns navigation, selection and alarms; `ui` and the dashboard
modules render terminal views. `terminal` owns restoration and the event loop.

`domain` contains shared observations. `collector` combines platform counters and
provider telemetry; `sampler` runs it off the UI thread. `history`, `request_history`
and `operator_history` own storage separately from rendering. `analysis` and
`diagnosis` interpret measured conditions; they do not render widgets.
`run` keeps what a run amounted to; `conversations` infers the client
conversations from how their prompts grow.

`host`, `platform`, `processes`, `gpu`, and `process_memory` own system inputs.
`omlx`, `providers`, `provider_native`, and `transport` own API collection.
`proxy` is `mlxtop proxy`, which forwards a client's requests to an engine
that reports nothing while it works and writes counts and timings to a
state file that `providers` reads. `proxy_observe` reads those counts from
the responses passing through.
`terminal_background` asks the terminal for its background colour at start
for theme `auto`, and `key_layout` maps keys typed on a Cyrillic or Greek
layout to the Latin keys in the same place.
`runtime_diagnostics` carries sanitized connection observations and capability
information. `report` supplies the shared doctor/panel text and the static report.
`config`, `logging`, `formatting`, `parsing`, `json`, and `theme` provide scoped support.

Use explicit imports and crate-local interfaces. Keep core collection independent
of terminal widgets, provider errors free of response bodies/credentials, and all
test-only fixtures under `src/tests/` so coverage includes all production code.

### Run, conversation and session

The screen says "session" for two things, so the code gives each its own
word:

- **Run**: one mlxtop process, from its start (or a reset, `r`) to its
  exit: `run::Run`, `collector.run`. The screen calls it the session: the
  session summary (`u`), `Biggest limit this session`. Earlier runs are
  those whose usual speeds `baseline_store` keeps (`EarlierRuns`); the
  screen, the JSON and the metrics say earlier sessions.
- **Conversation**: a client's chain of requests, inferred from how its
  prompt grows: `conversations::Tracker`. One with a lane of its own is
  lettered `A`, `B`, …; a single request under 2,000 tokens is a side call,
  drawn among the one-off calls. The screen, the Journal and the JSON call
  a conversation a session (`session A`, the sessions panel, `sessions[]`).
- **A runtime's own session** (mlx-serve's `/metrics.json` `sessions`,
  oMLX's `scope=session` totals, an HTTP login) keeps the runtime's word
  and is neither.

Identifiers and comments use run and conversation. On-screen text, JSON
keys and metric names keep "session": changing them changes what users
read and the snapshot's schema.

## Design boundaries

Follow the [UX design rules](docs/UX_DESIGN.md) for naming, typography, color,
layout, metric semantics and interaction. Chart titles use lowercase words
with acronyms preserved: `prompt load`, `generation`, `GPU`.
The [chart specification](docs/CHART_SPEC.md) is mandatory for every chart:
use consistent green/yellow/red bands where defined, preserve captured colors,
and automatically scale numeric axes in their actual units. Only percentages
use 0–100. Consolidate related readings instead of duplicating summary cards.

- Keep Overview focused on current health and LLM impact.
- Keep Processes focused on live process/resource inspection.
- Keep Journal focused on meaningful historical transitions.
- Never display historical provider values as live telemetry.
- Show telemetry provenance and age whenever a provider API is unavailable.
- Pick each chart's form from its data, as the
  [chart forms](docs/CHART_SPEC.md#chart-forms) table sets out: areas for
  levels, bars from zero for bursty rates, stacked columns for composition. One
  displayed column maps to one captured sample. Overview shares a trailing
  window and zoom across time series, widening samples for larger panels
  without decimation. New samples enter on the right. Gaps must remain
  disconnected, and a sample's recorded severity tone must not be recolored by
  a later refresh. Bars show raw values. If a line needs smoothing, make it causal and
  derive it from the current drawable resolution using only the samples up to
  that point. Keep raw readings and captured tones unchanged; never recalculate
  history from a future or centered display-time window.
- Treat color as a secondary cue. Every visible severity or operating condition
  must also have a semantic label that does not depend on color perception.
- Keep unavailable counters as unavailable; do not substitute a healthy zero.
- Preserve visual hierarchy: serving throughput is the outcome; GPU, memory,
  paging and compression are supporting evidence.
- Use responsive disclosure instead of squeezing cards or columns. A medium
  terminal must retain status, throughput, prompt sizes and resource readings; process-table
  columns may collapse in documented priority order.
- Keep keyboard hints contextual to the active view and reserve color for
  identity, severity and selected state rather than decoration.
- Add text only when it tells the operator something the screen does not
  already show; prefer an icon, meter or mark with a value beside it (see the
  [UX design rules](docs/UX_DESIGN.md#say-it-once-show-it-if-you-can)).
- Keep provider network/authentication and metric parsing out of the native
  collector. Add or extend a provider adapter instead; process signatures may
  be used only for lightweight detection and labeling.

## Pull requests

Describe the user-visible behavior, the platform assumptions, and the checks
you ran. Include a terminal screenshot for substantial layout changes when
possible.

Do not include API keys, prompts, private logs or other workload data in an
issue, fixture or screenshot. Report suspected vulnerabilities according to
[SECURITY.md](SECURITY.md).

## Contribution license

By submitting a contribution, you confirm that you have the right to provide
it and agree that it is licensed under the project's MIT License.
