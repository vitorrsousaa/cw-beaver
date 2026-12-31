# Beaver: technical manual

Every command and setting. To install and start, see the [README](../README.md).

## `beaver run`

```sh
beaver run "add a --max-attempts flag to beaver run"
```

What it does:

1. Creates a git worktree for the task on a new branch under `.beaver/worktrees/`: the issue's key (`CWS-12`) for a card made from a Linear issue, `beaver/<slug>` for any other.
2. Packs a small context: the repo's rules file (`AGENTS.md`, `CLAUDE.md`, `INDEX.md` or `index.md`), a generated map of the repository (updated for the task's worktree and capped at 32 KiB), plus any file named in the task.
3. Runs the official Claude Code CLI in the worktree: `claude -p --output-format json --append-system-prompt <context>`.
4. Runs the checks from `beaver.toml` (by default `cargo build`, `cargo clippy -- -D warnings`, `cargo test`).
5. If a check fails, sends the agent only the compressed errors (not the whole log), resuming the same session, up to `max_attempts` (default 3).
6. Commits each verified step on the task branch and prints attempts, tokens and cost read from Claude's JSON.
7. Logs every run as JSONL in `.beaver/runs/`, the seed of an evaluation suite.

The result stays on the branch for you to review and merge. A failed run leaves its last changes uncommitted in the worktree.

`--max-attempts <N>` (at least 1) overrides `max_attempts` from `beaver.toml` for a single run.

`--base <REV>` starts the task branch from `<REV>` instead of `HEAD`. `REV` is resolved with `git rev-parse`, so any commit, branch or tag works; an unknown revision fails before a worktree is created.

## `beaver.toml`

Optional, at the repo root. Defaults shown:

```toml
setup = []              # prepare the worktree before the agent starts; see below
checks = ["cargo build", "cargo clippy -- -D warnings", "cargo test"]
fixes = ["cargo fmt"]   # run before the checks on every attempt; failures ignored
max_attempts = 3

[agent]
command = "claude"
# model = "sonnet"
permission_mode = "acceptEdits"
allowed_tools = ["Bash(cargo *)", "Bash(git status *)", "Bash(git diff *)"]
sandbox = false # see below
extra_args = []
keep_env = []   # see below
```

Checks run with `sh -c` inside the worktree and stop at the first failure. Any command works, so non-Rust repos just list their own (`npm test`, `make check`…).

A new worktree has only what git tracks, so dependencies are missing. `setup` runs in it at the start of every run, before the agent: `setup = ["npm ci"]`. Use commands that are quick when there is nothing to do, since a retried card runs them again. If one fails, the card fails with its error and no agent is called.

### Gates

`[gates]` holds rules on what a card may change. Beaver reads them from the diff itself, with no model involved, so an agent cannot talk its way past one. They run after every attempt, before `checks`, and again on the branch right before a merge or a pull request, which covers commits added after the run.

```toml
[gates]
allow = ["apps/web/src/**"]           # a card changes only these; empty means any file
block = ["apps/web/src/**/auth/**"]   # only a developer changes these, even inside allow
max_files = 5                         # 0 means no limit
max_lines = 100                       # added plus removed; 0 means no limit
```

| Gate | Fails when |
|---|---|
| `scope` | a changed file is outside `allow` or inside `block` |
| `size` | the change is over `max_files` or `max_lines` |
| `shortcuts` | an added line silences a tool: `@ts-ignore`, `eslint-disable`, `.only(`, `it.skip(`, `--no-verify`... Set `forbid` to replace the list |
| `tests` | the change removes more test cases than it adds |
| `secrets` | an added line looks like an access token or private key, or a `.env` file is added |

A failed gate goes back to the agent like a failed check. If the task cannot be done within the rules, the agent is told to stop and ask the person. In a glob, `**` spans folders and each folder or file name takes at most one `*`.

### Analysis before the first run

`[triage]` has a read-only agent look at the code before a card's first run and say how hard the task is, so nobody pays for a run that could not end well.

```toml
[triage]
enabled = true
max_files = 3             # most files the task may need; the lower of this and [gates] max_files counts
max_complexity = "low"    # low, medium or high
rules = "Write in Portuguese."   # what else to look at, in your words
# agent = "triage"        # built in; [agents.triage] replaces it, for another model for instance
```

The agent reports the complexity, the files it expects to change, about how many lines, and what would need a developer (a server change, a permission, a calculation, a shared component, a vague task). It does not decide. Beaver compares the report with `[triage]` and `[gates]`, and the card stops when any limit is passed, any file is outside `allow` or inside `block`, or the agent names something for a developer.

- **It fits:** the card goes on to the run, and the gates still check the real change.
- **It does not:** the card goes to **Needs a dev** with the reasons, and no code is written. Edit it, or answer in the card, and it is analysed again.
- **No readable answer:** the card goes to Failed. Silence is never a yes.

A card that already has a branch is not analysed, nor is one that fitted and whose text did not change. With `[branch] from`, the agent reads the newest commit of that branch, in a temporary checkout. The cost counts on the card and toward `max_cost_usd`.

Rules you allow from a card's blocked-command list go to `.beaver/allow.toml` (same shape: `[agent] allowed_tools`, `[agents.<name>] allowed_tools`), a local file that is not committed and is added to the lists in beaver.toml.

With `sandbox = true` the agent's shell runs in Claude Code's sandbox, passed with `--settings`: writes only in the card's worktree and the cargo and npm caches, network only to crates.io, registry.npmjs.org, github.com and api.anthropic.com. Sandboxed commands run without an `allowed_tools` rule, so chained commands (`cd web && npx tsc | tail`) work too. The built-in reviewer and planner never use it, since they only read. When the sandbox cannot start (macOS needs `sandbox-exec`, Linux `bwrap` and `socat`), the card says so and the agent runs with `allowed_tools` alone.

`permission_mode = "auto"` lets Claude Code's classifier decide each action instead of a list of rules; it works headless with `claude -p`. A refused call shows on the card with the classifier's reason, and allowing its rule lets it through next time. Models without the classifier (haiku) start in `default` instead, and the card says so.

When `beaver` itself runs inside a Claude Code session (`CLAUDECODE` is set), it removes `CLAUDECODE` and every `CLAUDE_*` variable from the agent's environment, so `claude` starts the way it does in your terminal instead of inheriting the parent session's ids, messaging socket or bare mode. `ANTHROPIC_*` is left alone. List any `CLAUDE_*` you need to keep in `keep_env`.

**No checks, no automatic merge.** A project whose `beaver.toml` has no `checks` never merges or opens a pull request on its own: a passed card stays in Review with a note saying so (a person can still merge it). When such a card reaches Review, beaver looks at the project again; if it now finds a stack, it stores the proposed `checks` and `fixes` in `.beaver/proposed-checks.json` and the Config tab shows them with an Accept button, which writes them into `beaver.toml` and keeps its other keys. With autopilot on, the proposal is applied at once and a note on the card lists the checks.

## Run log

Each run writes `.beaver/runs/<unix-ms>-<slug>.jsonl` with `run_start`, one `attempt` per try (agent usage and cost, each check's result and compressed errors, commit) and `run_end` (the summary). `.beaver/` is added to `.git/info/exclude`, so it never shows up in `git status`.

Each attempt's agent result also carries `tools` (every tool call the agent made, with the model turn that made it, a one-line detail and whether it failed) and `turns` (one entry per model turn, with its token usage and how many tool calls it made), so you can see where turns and tokens go. The run's summary prints a `tools:` line with call counts by name, most used first.

## `beaver eval`

```sh
beaver eval
```

Replays a versioned suite of tasks through `beaver run` and reports attempts, tokens and cost per case, so changes to beaver can be measured against a fixed baseline. The suite defaults to `evals/suite.toml` (override with `--suite <PATH>`):

```toml
[[case]]
name = "max-attempts-flag"        # unique, used in output
base = "<commit>"                 # revision the case starts from
task = "Add a --max-attempts ..." # the task text
# checks = ["cargo test"]         # optional; overrides beaver.toml's checks for this case
```

`--case <NAME>` (repeatable) runs only the named cases. `--max-attempts <N>` works as in `beaver run`. `--keep` leaves each case's worktree and branch in place instead of removing them when the case finishes.

Each case writes one line to `.beaver/evals/<unix-ms>.jsonl`; the command exits 1 if any case did not pass.

`--repeat <N>` (at least 1, default 1) runs each case N times, each on a fresh worktree, so a change can be judged against run-to-run noise. With N above 1 the table has one row per case: the pass rate as `k/N`, then the mean ± the 95% confidence half-width of attempts, turns, tokens and cost. Each run still writes its own line to the results file, with a `repeat` number (0-based). The cost is multiplied by N: `--repeat 3` on a suite costs about three times as much. It applies to `--suite bench` too, where a case's repeats run one after another.

`beaver eval --compare <A> <B> [--json]` compares two results files and says, per case and metric, whether B is `better`, `worse` or `noise` against A. It runs nothing and reads no `beaver.toml`; it conflicts with `--suite`, `--case`, `--max-attempts`, `--keep`, `--review` and `--route`. A value with a `/` (or an existing path) is used as given; a bare name is a file under `<repo>/.beaver/evals/`. Lines of one case name (which already carries its ` [route]`) are that case's runs, so use files made with `--repeat`.

- Pass rate, tokens, cost, turns (`attempts` for older lines) and duration are compared. Tokens, cost, turns and duration are lower-is-better, judged by a Welch 95% interval of mean(B) − mean(A) (t table up to 30 degrees of freedom, floored; 1.96 above). An interval that excludes 0 is `better` (lower) or `worse`; one that includes 0 is `noise`. With no variance on either side, any difference decides.
- Pass rate is judged on counts: with at least 3 runs on each side, 2 or more fewer passes in B is `worse`, 2 or more extra is `better`, anything else `noise`. One run says nothing about a flaky agent, which is why a side with fewer than 2 runs makes every verdict `noise` (interval `n/a`, with a note to use `--repeat`).
- Totals over the cases in both files show pass counts and summed means with the % change; they get no verdict. Cases in one file only are listed as `only in A` / `only in B`.
- `--json` prints `a`, `b`, `cases` (`name`, `route`, `presence`, `metrics` with `a`, `b`, `diff`, `interval`, `verdict`), `totals` and `worse`.
- Exit code: 0 normally, 2 when any case is `worse`, 1 for an unreadable file.

### Cases from history

```sh
beaver eval --from-history [--limit N] [--out PATH] [--verify]
```

Writes a suite from beaver's own merged `beaver:` commits, so `beaver eval` measures the kind of task beaver really gets. It runs no agent: it reads git (every reachable non-merge commit, newest first) and writes `--out` (default `evals/history.toml`; not committed by default). `--limit N` (at least 1) keeps the newest N cases. `--limit`, `--out` and `--verify` need `--from-history`. Load the file with `beaver eval --suite <PATH>`.

A commit becomes a case when its subject starts with `beaver:` (not `beaver: merge ...`), it has a parent, changes at most 15 files and adds at least one `#[test]`. The case is named from the subject plus the short sha, starts from the parent (`base`), has the subject and body as its `task`, and its `checks` are `cargo fmt --check`, `cargo build`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, then one proof check per added test:

```sh
cargo test -q -- --exact <path> 2>&1 | grep -q '1 passed'
```

`<path>` is `<name>` for a test in `tests/<file>.rs`, and `<module>::tests::<name>` for a test in `mod tests` of `src/<module>.rs`. A test whose path cannot be derived with certainty is skipped and counted. A name already in the parent's file is not an added test. The command prints the number of cases and the skips by reason.

`--verify` runs each case's proofs in detached worktrees (it builds with cargo, so it is slow) and drops a case whose proof already passes on the base (`proof passes on base`) or fails on the commit (`proof fails on commit`), listing each drop with its reason.

### Outcome metrics

```sh
beaver eval --outcomes [--days N]
```

`GET /api/outcomes?project=<id>&days=N` returns the same report as JSON (`days` defaults to 7; a non-numeric value is a 400). It reports whether landed work sticks, one row per Done card with a `landed_sha`, and runs nothing:

- **Window**: a commit counts when its committer time is after the card landed and at most `days` after it. `window_open` is true until the window has passed.
- **`reverted`**: a commit in the window on the checked-out branch whose message contains `This reverts commit <sha>` for one of the card's commits or the landing commit. The card's commits are derived from the landing commit (a merge's second parent, or `base..landed_sha` after a fast-forward; just the landing commit when the card has no `base`).
- **`followup_fix`**: a commit in the window, not one of the card's own, that changes a file the card changed and whose subject has a word starting with `fix`, `bug` or `revert` (`fixture` does not match).
- Each row also has `review_rounds` (null without a review), `attempts`, `cost_usd` and the matching commit shas. A `landed_sha` missing from the repo gives that row an `error` and leaves the rest alone.
- Totals: cards landed, `% reverted` and `% with follow-up fix` over cards whose window has closed, mean review rounds over cards with a review, and cost per landed card. A rate with nothing to divide is null.

These are heuristics, not proof. A fix on the same file may be unrelated, and a revert or fix that does not say so in its message is missed. Reverts made by hand, and PR or squash merges (on a remote the landed sha changes), are not detected: only local merges and merge commits are covered.

### Cost and waiting

A project's Overview shows, from the board alone (the `flow` field of `GET /api/projects/{id}/overview`):

- **Cost per delivered card**: what every card cost, failed ones included, over the cards in Done. A card merged through a GitHub pull request counts, unlike in the outcome metrics above.
- **Mean time per stage**, over the cards that went through it, the open stage included. A card waiting for an answer is in its own stage (`question`), and so is one whose pull request is open (`pull_request`).
- **The slowest stage**, Backlog aside.

Time is recorded as a card changes stage, so a card made before this existed counts from its next change.

### Benchmark

```sh
beaver eval --suite bench
```

`evals/bench.toml` is the second suite: 12 realistic cases (Rust, TypeScript web, Python, a three-card plan with `depends_on`, two parallel cards that conflict on one file, a flaky test and a failing web build), each on a small fixture repository in `evals/fixtures/<case>/` with its own `beaver.toml`. A case passes when its `pass` command succeeds in the finished repository. Cases whose `requires` program (`python3`, `npm`, `cargo`) is missing are skipped.

It runs real agents, so it costs real money: roughly the price of a dozen small cards, a few dollars on a Sonnet-class model, and `npm` cases need network for `npm install`. Run a few cases with `--case <NAME>`.

To add a case, copy a fixture folder to `evals/fixtures/<name>/` (a tiny repo with its own `beaver.toml` and `checks`), then add a `[[case]]` to `evals/bench.toml` with `name`, `fixture`, `request` (or `cards`, each `{ id, request, depends_on }`), `pass`, `requires` and `timeout_secs`. The `pass` command may only use `sh`, `cargo`, `python3` and `npm`, and it must fail on the untouched fixture; `cargo test --test bench_suite_files` checks both.

### `[bench]`: gate updates and run on a schedule

```toml
[bench]
suite = "bench"      # evals/bench.toml; a path ending in .toml also works. Default: none
gate = true          # an update installs only if every case passes. Default: false
every_hours = 24     # `beaver serve` runs the suite when its last result is older. 0 = off
max_cost_usd = 5.0   # a scheduled run stops before its next case once it cost this much. 0 = no cap
gate_mode = "all-pass"  # or "no-regression". Default: all-pass
repeat = 1           # how many times a gate run repeats the suite. Default: 1
```

Unknown keys are rejected, `max_cost_usd` cannot be negative, and `gate` and `every_hours` need a `suite`. `repeat` is at least 1, and above 1 it needs `gate_mode = "no-regression"`; `gate_mode = "no-regression"` needs `gate = true`.

- **`gate`**: the update gate (build, checks, `evals/suite.toml`) also runs the suite in the new revision's worktree. What blocks the swap depends on `gate_mode`.
- **`gate_mode = "all-pass"`** (default): a failed or timed out case blocks the swap with `bench case failed: <name>`; skipped cases do not.
- **`gate_mode = "no-regression"`**: the suite runs `repeat` times and the result is compared, as in `beaver eval --compare`, with the last accepted baseline. The swap is refused only when a case is `worse` outside the noise on pass/fail, `cost_usd` or `turns`, with `regression: <case> cost_usd, <case> turns` naming each one. Duration is reported but never blocks. A case failing in both runs is no regression, and skipped cases are left out. With no baseline, the run becomes the baseline and `beaver: no baseline for <suite>; this run is the baseline` goes to stderr.
- **`repeat`**: a gate run costs and takes `repeat` times the suite. `max_cost_usd` caps only scheduled runs, so gate runs are uncapped.
- **Baseline**: `.beaver/evals/baseline-<suite>.json` holds `{"results": "<file in .beaver/evals>"}`. Every swap that passes the gate, in either mode, moves it to that run's result file, so a project can switch modes without losing its baseline.
- **`every_hours`**: each server tick starts one background run when the newest `.beaver/evals/*.jsonl` for that suite is older than the interval. It never runs two at once, and not while the worker is paused or finish mode holds new cards. When `max_cost_usd` is reached the run ends with a `stopped` line in its result file saying why.

## `beaver index`

```sh
beaver index
```

Builds or updates a hash index of the repository at `.beaver/index.json`: for every tracked file plus untracked, non-ignored file (skipping binaries and files over 1 MiB), the git blob hash, size, line count and a list of symbols found by simple line-based patterns (Rust, TypeScript/JavaScript, Python, Go). Updating is incremental — a file whose hash hasn't changed since the last run keeps its stored entry instead of being re-read.

It also renders a compact markdown map from that index to `.beaver/index.md`, one line per file (path, line count and symbols, test helpers under `mod tests` dropped, capped at 40 symbols). `beaver run` regenerates this map for the task's worktree before the first attempt and includes it in the context pack right after the rules files, so the agent stops exploring the repo with `cat`, `ls` and `grep` to find things the map already shows.

### Retrieval

`beaver run` also puts the code most related to the card's text in the context pack, after the files the task names and before shared blocks. It ranks the files of the index by BM25 on the terms stored in `.beaver/index.json` (no embeddings, no network), and packs the matching symbols of each (or the head of the file when none match), each wrapped as `<file path="...">` with a `[retrieved: matches ...]` line. Files already in the pack are not repeated. The run log's `run_start` event has a `retrieved` list with each slice's `path`, `symbol`, `score`, matched terms (`why`) and `bytes`. If the index cannot be built, nothing is retrieved and the run goes on.

```toml
[retrieval]
enabled = true     # false: the pack is the same as without retrieval
max_bytes = 24576  # total size of the retrieved slices
max_files = 8
```

## Board (`beaver serve` + `web/`)

The web app is where you organize and run the work. `beaver serve` manages several projects (git repositories); each has its own kanban board, and an "All projects" board shows every card together.

**Adding a project** starts from the git repositories beaver finds in the usual code folders (`~/code`, `~/dev`, `~/Developer`, `~/projects`, `~/Documents/projects` and the like, two levels deep), most recently touched first. Search them, browse folders, paste a path, or drop a folder from the Finder; a dropped folder is matched by name, since browsers don't hand over its path. Picking one looks inside before anything is written: the stacks it can check (Rust, Node, Python and Go, at the root or one folder down, with the package manager from the lockfile), the rules files agents will read (`AGENTS.md`, `CLAUDE.md`, `INDEX.md`), and the number of files. Without a `beaver.toml` it proposes one with those checks, which you edit before adding; a repository's own `beaver.toml` is kept as it is. Adding writes it and builds the repository map (`.beaver/index.md`), so the first card doesn't wait for it. No model is called.

**Starting a new project** from an empty folder: `POST /api/projects/start` with `{ parent, name, description?, kind?, github?: { enabled, private } }`. beaver creates `parent/<slug of name>` (`parent` defaults to `~/Documents/projects`, and is created if missing), runs `git init -b main`, writes `README.md` and, when a description is given, an `AGENTS.md` from it, writes `beaver.toml` (from the stacks it finds), makes the first commit (with a fallback identity when git has none) and registers the project. Existing files in the folder are never overwritten or deleted. It refuses with a 400 a folder inside another git repository or one that is already a project. With a description it also creates a Backlog card "Set up the project", whose spec asks for a working skeleton, an `AGENTS.md` with the rules, and the build, lint and test commands as `checks` in `beaver.toml`; the response carries it as `task`. With `github.enabled` it also runs `gh repo create <name> --private|--public --source . --remote origin` (private by default); if `gh` is missing, not logged in or fails, the local project is still created and the response has `githubError`.

| Column | What happens |
|---|---|
| Backlog | Drafts. Edit, reorder, nothing runs. |
| In progress | Queued cards wait here, with a dashed border and their place in line. A worker takes them by priority, then from the top, up to `maxParallel` agents at once across all projects (Settings, default 2), and does `beaver run` on the card's title and details. The card shows the agent's latest action; open it for the live feed. |
| Review | The agent is done. Read the diff, then Merge (into the branch checked out in the repo) or Discard back to the backlog. With `land = "pr"` the pull request opens as soon as the card gets here, and the card shows its checks. |
| Ready for QA | Only with `[qa]`. Every check of the pull request passed; a person tests it. See [Ready for QA](#ready-for-qa). |
| Needs a dev | Only with `[triage]`. The analysis before the first run found the task too big or too sensitive. No code was written. See [Analysis before the first run](#analysis-before-the-first-run). |
| Failed | Out of attempts, agent error, or the server stopped. Edit and Retry, or Discard. |
| Done | Merged. |

Drag a Backlog card to In progress to queue it, a queued one back to Backlog, or within each to reorder; the other moves happen on their own or through the card's buttons. Each project also has a Config tab (its `beaver.toml`) and an Evals tab.

**Keeping track of the team.** Every card has a number that never changes (`#12`, or `WEB-12` with `[board] prefix = "WEB"` in `beaver.toml`, also set in Config), shown on the card and used in its link (`#/p/<project>/t/12`). A card has a priority, P0 (urgent) to P3 (low), P2 by default: the queue and autopilot's Backlog planning go by priority first, then by the board's order, and a card dragged among cards of another priority takes theirs. A card can be an **epic**: it never runs and is not planned, it groups the cards whose parent it is (the planner's split-off cards stay under their card, so epic > task > subtask), shows how many are done, and moves to Done with its last card. The bar above the board searches by text or number, filters by priority, agent and epic, sorts by priority, newest or recently updated, and groups each column by epic. The **Team** view shows each agent and its load, what is running with its latest step, what comes next in the queue, what waits for you in Review, what failed, and each epic's progress.

**Cards that share files wait for each other.** A card's `touches` are the files or folders it is expected to change. The planner sets them; when a card is queued with none, beaver predicts them from the files its text names and the files whose indexed symbols (`fn`, `struct`, `enum`, `trait`) it mentions, at most 8. A queued card whose `touches` overlap those of a Running card in the same project does not start; the board card and its panel say `Waiting for #N: shares <files>` until that card leaves Running. The reason is computed on every read (`waitingOn` in the task JSON) and never stored.

Each card is a conversation. It holds your messages, the planner's spec, a summary of each run, the reviewer's comments and every status change, and shows what the agent is doing while it runs. What you type goes to whoever holds the card:

| Column | Your message |
|---|---|
| Backlog | Goes to the planner, which rewrites the card. |
| In progress, queued | Is added to the card's details. |
| Review, Ready for QA | Is a change request: the agent continues on the same branch, and its new commits go to the same pull request. |
| Needs a dev | Is added to the card's details, and the code is analysed again. |
| Failed | Tells the agent what to fix, on the same branch. |

On a phone the board shows one column at a time, and a card opens full screen.

Each project also has a **Chat** tab: conversations with beaver about that board. It sees every card (what is running and its latest action, what failed and why, what it cost) and reads the repository, read-only. Ask what is going on, or describe work and it writes the cards. It can create, edit, queue and plan cards; it cannot merge, discard or delete, and it never edits code. Conversations are kept in `.beaver/chat/`, and a reply resumes the same `claude` session.

```sh
cargo run -q -- serve            # API + worker on 127.0.0.1:7778
cd web && npm install && npm run dev   # board on http://localhost:7777
```

Or build the web app once and let beaver serve it: `cd web && npm run build`, then `beaver serve --web web/dist` and open http://127.0.0.1:7778.

Projects live in `~/.beaver/projects.json` (`BEAVER_HOME` overrides). Each project's cards are JSON files in its own `.beaver/board/` (with one `.chat.jsonl` per card), never committed.

**Pause, update and restart** (Settings → Server, and Pause on the board): Pause stops the worker from starting new cards while running ones finish, and stays paused across restarts. When beaver runs from its own source checkout (`target/debug/beaver` or `target/release/beaver`), Update and restart pulls (fast-forward only), builds beaver with the same profile, rebuilds the web app when `--web` is that checkout's `web/dist` (running `npm ci` when its packages changed), then restarts in place with the same arguments once no agent, planner or chat reply is working. New cards wait meanwhile. If a step fails, the server keeps running and Settings shows the error. Restart does only the last step.

## Autopilot and limits

By default every card stops at a person twice: someone queues it, and someone merges it. A project can hand both to beaver:

```toml
max_cost_usd = 3          # stop a card once its runs cost this much (0: no cap)

[autopilot]
queue = true              # cards the planner wrote, and their subtasks, go straight to the queue
plan = true               # when the queue runs dry, plan the next Backlog card by priority (one at a time; needs queue; never an epic)
land = "merge"            # "merge": merge a card on its own once checks pass and the reviewer approves; "pr": open a GitHub pull request instead
answer_after_minutes = 30 # a card waiting for answers takes the suggested ones after this long (absent: waits for a person)

[review]
enabled = true            # required by land = "merge" and "pr": beaver lands only what the reviewer approved

[agent]
timeout_minutes = 45      # stop one agent call after this long (0: never)
idle_minutes = 10         # stop it when it prints nothing for this long: stuck
```

With `plan = true` the Backlog is the to-do list: whenever a worker slot is free and the queue is empty, the planner takes the top Backlog card that nobody touched yet (no runs, no error, not split off another card), one card at a time across all projects, and queues it. Planning keeps pace with the work instead of planning everything up front, so reorder the Backlog to set the priority. A card the planner fails on keeps its error and is skipped; write to it to plan it again.

**Asking.** When the brief does not answer a decision that changes the work, the planner or an implementing agent ends its answer with an `ASK:` line, a JSON array of up to five questions (`id`, `text`, `why`, `options`, `suggested`, `multi`, `free_text`, like the chat's). The card then waits: a planner card stays in Backlog and an agent card stays in the queue, both skipped by the worker and by autopilot planning, while other cards keep running. No checks run and nothing is committed. beaver posts the questions on the card and sends one push notification, `<project> needs you`. Answer with `POST /api/tasks/{id}/answer` and `{"answers": [{"id": "...", "text": "..."}]}` (every question, no empty answer; 409 if the card is not waiting). A planner card is planned again with the answers in its request; an agent card goes first in the queue and continues on its branch and session with the answers as Q and A lines. With `answer_after_minutes`, a card nobody answered in that long takes each question's `suggested` option (or "Use your best judgment and say what you chose."), says so on the card, and continues; `0` answers on the next tick.

`land = "merge"` merges into the branch checked out in the repository. To review the night's work in the morning, check out an integration branch (say `beaver/integration`) before you leave and merge that one yourself.

`land = "pr"` pushes the card's branch to `origin` and opens a pull request with the `gh` CLI (log in with `gh auth login`) as soon as the card reaches Review, whatever the reviewer agent said: the pull request is where people review. The card stays in Review with a link to it. A later change request pushes its commits to the same pull request. Beaver never merges it: once it is merged on GitHub, the card moves to Done and its branch and worktree here are removed (checked once a minute).

Limits that keep it safe to leave running:

- **Budget for 24 hours** (Settings): once agents spent this much across all projects, no new card starts until older spending rolls off. Running cards finish. Spending is recorded in `~/.beaver/spend.jsonl`.
- **Usage limits**: when the `claude` CLI reports the plan's usage or rate limit, the card goes back to the queue (it was not its fault) and the worker starts nothing until the reset, or backs off 15, 30, then 60 minutes when the reset time is unknown. The board shows the pause and a Resume now button.
- **Restarts**: on autopilot, a card that was running when the server stopped goes back to the queue; otherwise it goes to Failed for a person to look at.

The board shows an Autopilot chip on projects that have it, and whatever is holding the worker back.

## Issue tracker (Linear)

Import Linear issues as Backlog cards, and report back when a card lands:

```toml
[tracker]
kind = "linear"        # the only kind so far
team = "ENG"           # team key (required)
project = "App"        # optional: only issues in this project
label = "beaver"         # optional: only issues with this label
done = true            # move the issue to done when its card lands (default false)
done_state = "Shipped" # optional: name of the done state; else the team's first completed state
states = ["Ready to Start"] # optional: only issues in these states are listed and imported
read_only = true       # never comment on an issue nor move it (cannot go with done)
required = true        # a card runs only if it was made from an issue
```

**One issue at a time.** New task has a Linear task field: pick an issue from the list, or paste a key (`CWS-12`) or a link, and press Pull. The form is filled with the issue's title and description, which you can edit before queuing. The same is `POST /api/tasks` with `"issue": "CWS-12"`. beaver refuses an issue of another team, a closed one, one assigned to someone who is not the owner of the API key, and one already on the board.

The API key is never in `beaver.toml`. beaver reads `BEAVER_LINEAR_API_KEY`, else the file `linear_api_key` in beaver's home (`~/.beaver`, or `BEAVER_HOME`), which is written with mode 0600. In the web app, the project's Config screen shows a Tracker section (only when `[tracker]` is set) with `Key stored` or `No key`, a password field that saves or replaces the key (it is never shown back), and an `Import issues` button that answers `Imported N, skipped M`. Issues already on the board are skipped. Cards from Linear link back to the issue in their panel.

## Branch and commits

```toml
[branch]
from = "origin/main"   # fetched before each new card; unset: the commit checked out in the project's folder

[commit]
conventional = true    # type(CWS-12): subject, in English
check = "node_modules/.bin/commitlint"  # optional: reads the message on stdin, runs in the card's worktree
```

A card made from an issue gets the issue's key as its branch (`CWS-12`; `CWS-12-2` when that branch exists here or in the remote). Any other card keeps `beaver/<slug>`.

With `conventional`, the agent ends with a `COMMIT:` and a `SUMMARY:` line and beaver writes the message from them: the issue is the scope, the summary is the body. A `commit` gate checks the type, the length and that the subject is plain English, then runs `check`; a refused message goes back to the agent like any failed check, and counts as an attempt. The pull request takes its title from the first commit and its text from the issue, the summary and the files changed.

## Ready for QA

```toml
[autopilot]
land = "pr"

[qa]
enabled = true                                     # needs land = "pr"
label = "ephemeral-env"                            # optional: added to the pull request when the card gets there
url = "https://app-{issue}.preview.example.com"    # optional: shown on the card; {issue} is the key in lowercase
test_dir = "~/Code/qa-tools"                       # optional, with test_prompt: gives the card a Test button
test_prompt = "Test {issue} at {url}. The pull request is {pr}, on branch {branch}."
```

beaver looks at the pull request of each Review card once a minute and shows on the card how many checks finished. When all of them passed (skipped ones count) in two looks in a row, on the same commit and with no conflict, the card moves to Ready for QA and the label is added, for projects whose CI brings up a test environment from a label. A failed check is said once in the conversation and the card stays in Review.

If the reviewer agent still has comments, the card waits in Review even with every check green: ask for the changes, or press **Send to QA**.

With `test_dir` and `test_prompt`, a card in Ready for QA has a **Test** button. It opens a terminal in `test_dir` with a Claude Code session that starts from `test_prompt`, so a person can sign in, follow the test and decide what is posted. `{issue}`, `{url}`, `{pr}` and `{branch}` come from the card, and a card that lacks one of them says which. Before opening, beaver checks that `url` answers. The button only shows in a browser on the machine beaver runs on. beaver does not read the result: merge the pull request, or say on the card what failed and send it back.

## Triggers: GitHub and Slack

Triggers turn outside events into card work. Both are off until a project's `beaver.toml` asks for them.

```toml
[triggers.github]
label = "beaver"        # open issues with this label become Backlog cards (empty: off)
poll_seconds = 120    # polling interval
comments = false      # a PR comment starting with "@beaver " sends its Review card back
ci_fix = false        # a failing CI on the card's PR sends it back with the failure log
ci_fix_max = 2        # how many times CI may send a card back

[triggers.slack]
channel = "C0123456"  # a message mentioning the bot here becomes a card (empty: off)
poll_seconds = 15
```

Slack also posts each card's column changes (running, review, failed, done) once in the message's thread.

### Polling and webhooks

By default beaver **polls**: GitHub through the `gh` CLI (whatever it is logged into) and Slack through its Web API. Polling needs no public address. When `beaver serve` is reachable from GitHub and Slack (behind its login, with a public URL you set up yourself), they can **push** events instead; the handlers call the same functions polling does, so a card ends up the same either way. Webhooks and polling can run together: an issue or comment is never handled twice.

| Endpoint | Signature | Events |
|---|---|---|
| `POST /api/hooks/github` | `X-Hub-Signature-256` (HMAC-SHA256 of the body) | `issues` (opened, reopened or labelled with the project's `label`), `issue_comment` (created on a PR, `comments = true`), `check_suite` (completed and failed, `ci_fix = true`) |
| `POST /api/hooks/slack` | `X-Slack-Signature` over `v0:<timestamp>:<body>`; a timestamp more than 5 minutes old is refused | Slash commands: `/beaver <request>` creates a Backlog card in the project whose `[triggers.slack] channel` is the command's channel (else the first project with a Slack channel). Slack's `url_verification` challenge is answered. |

These two routes need no session cookie, since GitHub and Slack cannot log in; a missing or wrong signature gets `401` and changes nothing. Issues go to every project whose `label` is on the issue; comments and CI failures go to the card whose `pr_url` is the PR.

In GitHub, add a webhook with content type `application/json` and the events above; in Slack, point a slash command's Request URL at the Slack endpoint.

### Where tokens and secrets live

Never in `beaver.toml`. They are files in beaver's home (`~/.beaver`, or `BEAVER_HOME`), written with mode 0600:

| File | What | Set with |
|---|---|---|
| `slack-token` | The Slack bot token (polling and thread replies) | `PUT /api/triggers/slack-token` with `{"token": "..."}` |
| `github-webhook-secret` | The secret of the GitHub webhook | `PUT /api/triggers/github-webhook-secret` with `{"secret": "..."}` |
| `slack-signing-secret` | Slack's signing secret | `PUT /api/triggers/slack-signing-secret` with `{"secret": "..."}` |

These calls need a session or API token like any other, and `GET` on the same path answers only `{"present": true|false}`: a stored value is never returned. With no secret stored, the matching webhook is disabled (`404`). GitHub itself is reached through `gh`, so its login is `gh`'s own.

## Deploys

A project can tell beaver how to put merged code live. Without a `[deploy]` section nothing changes: beaver never deploys.

```toml
[deploy]
command = "fly deploy"                 # shell command, run in the repository root (or "ssh host ./deploy.sh")
when = "manual"                        # "manual" (default): the Deploy button; "auto": after each successful push
timeout_minutes = 10                   # the command and the health check get this long in total (default 10, at least 1)
health_url = "https://app.example.com/health"   # optional: polled with `curl -fsS` until it answers 2xx
rollback = "fly releases rollback"     # optional: shell command run when the deploy fails
```

- **`command`**: without it nothing deploys. Output goes to a log under `.beaver/deploys/`.
- **`when = "auto"`**: a deploy starts after a merged card is pushed (right after the merge when `push = "off"`; with `push = "manual"` it waits for the Push button). **`"manual"`**: the project Overview shows a Deploy button.
- **`health_url`** needs `curl` on the PATH. **`rollback`** runs only when the deploy fails.
- **One at a time, held after a failure.** A failed deploy holds the project: no deploy (auto or manual) starts until you press Retry or Clear on the Overview, which shows "Deploy failed" with the reason and the log. A push notification is sent.
- **In the web app.** The Overview shows the latest deploy (running, succeeded or failed, when, its log); a Done card that triggered it shows the status and the log. Config explains the section.

## Running `beaver serve` as a service

```sh
beaver service install    # start now, and on every login/boot; restarts on crash
beaver service uninstall  # stop it and remove the unit
```

On macOS this writes `~/Library/LaunchAgents/com.beaver.beaver.plist` (`RunAtLoad` and `KeepAlive` both true) and loads it with `launchctl`. Check it with:

```sh
launchctl list | grep beaver
```

On Linux this writes a systemd **user** unit at `~/.config/systemd/user/beaver.service` (`Restart=on-failure`) and enables it with `systemctl --user`. Check it with:

```sh
systemctl --user status beaver
```

Either way `beaver serve`'s output goes to `~/.beaver/serve.log` (override the data directory with `BEAVER_HOME`, which moves the log with it); on Linux you can also use `journalctl --user -u beaver`. `beaver service install` uses whichever `beaver` binary is currently running and a `PATH` wide enough to find `claude` (your shell's `PATH` plus the common install locations), so install it by running the same `beaver` you use from the terminal. `beaver service uninstall` stops the process and removes the unit file; it leaves `~/.beaver` and your projects untouched.

## VPS mode: Docker Compose and Postgres

For a hosted `beaver serve` on a VPS, `Registry` (projects, settings, spend — everything else in `~/.beaver`) can live in Postgres instead of flat files: set `DATABASE_URL` and it connects there, creating its tables itself (`CREATE TABLE IF NOT EXISTS`) on every connection. Unset, it behaves exactly as described above, local files under `BEAVER_HOME`. Per-project boards and chat (`beaver.toml`, `.beaver/board/`, `.beaver/chat/`) always stay on the filesystem next to each repository — only the cross-project registry moves.

The schema is also kept as a plain file, `packaging/postgres/schema.sql`, for applying by hand or for tools that expect a migration file:

```sh
psql "$DATABASE_URL" -f packaging/postgres/schema.sql
```

### Running with Docker Compose

```sh
docker compose up -d --build
```

This builds the web app and `beaver` (`Dockerfile`), and starts two services (`docker-compose.yml`):

- `postgres`: Postgres 16, with a named volume (`beaver-postgres`) so projects/settings/spend survive a restart.
- `beaver`: `beaver serve --web /app/web/dist`, on `0.0.0.0:7778` (published to the host as `7778:7778`), with `DATABASE_URL` already pointing at the `postgres` service and `BEAVER_HOME=/data` (a second named volume, `beaver-data`, for the local `paused` flag and logs).

Open `http://<vps-address>:7778` for the board. Before anything can run, Claude Code itself needs to be logged in **inside the container** — `beaver` only starts the `claude` CLI it finds, same as a local install:

```sh
docker compose run --rm beaver claude auth login
```

`docker-compose.yml` bind-mounts `~/.claude` into the container so that login persists across restarts without repeating it.

The worker also needs to reach the git repositories it manages. Bind-mount the folder holding them (`BEAVER_PROJECTS_DIR`, default `./projects`, mounted at `/projects`) — one mount for a folder of repos, or add more mounts for repositories that live elsewhere — then add each one from the board's "Add project" dialog using its path *inside the container* (e.g. `/projects/my-app`), not the path on the host.

Environment variables the `beaver` service reads:

| Variable | Default (in `docker-compose.yml`) | Purpose |
|---|---|---|
| `DATABASE_URL` | `postgres://beaver:beaver@postgres:5432/beaver` | Selects the Postgres registry backend. |
| `BEAVER_HOME` | `/data` | Where the local `paused` flag and `serve.log` live. |
| `BEAVER_PROJECTS_DIR` | `./projects` (host) | Folder bind-mounted at `/projects`, holding the repositories to register. |

Change the Postgres credentials and `DATABASE_URL` together if you edit `docker-compose.yml`; the default `beaver`/`beaver` pair is meant for a VPS where the database is not reachable from outside the Compose network.

### Testing the Postgres backend

`crates/beaver/src/projects.rs` mirrors its three `Registry` unit tests against Postgres, `#[ignore]`d so a plain `cargo test` never needs a database. Run them against a real one with:

```sh
docker run --rm -d --name beaver-test-pg -p 55432:5432 -e POSTGRES_PASSWORD=beaver -e POSTGRES_DB=beaver postgres:16-alpine
DATABASE_URL=postgres://postgres:beaver@localhost:55432/beaver cargo test -p beaver --lib projects:: -- --ignored
docker stop beaver-test-pg
```

Each test truncates the registry's tables first, so the same database can be reused between runs.

## Agents

A card can be given a role. Roles are profiles in `beaver.toml`; each one changes what the agent gets and may do, not how it talks:

```toml
[agents.web]
description = "Frontend: React, the design tokens"
prompt = "Use the tokens in web/src/styles.css; no new colors."
skills = ["docs/web.md"]          # files added to its context
checks = ["cd web && npx tsc --noEmit"]
paths = ["web/**"]                # auto-picked when a card names a file under here
model = "sonnet"

[review]
enabled = true                    # a reviewer reads the diff after the checks pass
max_rounds = 1
```

A profile can also set its own environment variables, which override the
same-named ones from `[agent.env]`. This is the supported way to route a
profile's tasks through a different Anthropic-compatible provider or tier,
such as a cheap OpenRouter-routed model for low-stakes work, without beaver
knowing anything about the provider:

```toml
[agents.cheap]
description = "Cheap tasks, routed through OpenRouter"
model = "openrouter/some-cheap-model"

[agents.cheap.env]
ANTHROPIC_BASE_URL = "https://openrouter.ai/api/v1"
ANTHROPIC_AUTH_TOKEN = "sk-or-..."
```

Two roles are built in:

- **planner**: "Plan with planner" on a Backlog card. It reads the repo (read-only), rewrites the card as a spec with a done criterion, picks a role, and splits big requests into subtasks.
- **reviewer**: with `[review] enabled`, after the checks pass it reads the diff and approves or sends comments back to the implementer, up to `max_rounds`. Its verdict shows on the card in Review.

From Review you can also send the card back with a comment; the agent continues on the same branch. On the command line: `beaver run --agent web "task"`.

### Cards that read the web

A card counts as reading the web when the config it runs with (the base `[agent]`, or its profile) allows a `WebFetch` or `WebSearch` rule, or uses `permission_mode = "bypassPermissions"`. Rules added only in `.beaver/allow.toml` count, for the profile they are added to. A profile's web rule does not make the base `[agent]` count. The built-in `research` profile reads the web.

Such a card can both read pages someone else wrote and run the shell, so it must run isolated: an `[env]` container, or `sandbox = true` with an agent that applies the sandbox (Claude Code) and a sandbox that can start here. Otherwise the card fails before the agent starts, and the error names the reason and says to set `sandbox = true` under `[agent]` or to add `[env]`. Ordinary cards keep the old behavior: a missing sandbox only posts a note.

Autopilot never merges such a card or opens a pull request for it, whatever `[autopilot] land` says. It stops in Review with the status "read web content: a person merges this", and a person reads the diff and merges by hand (Merge on the card). The reviewer is told the diff may contain changes made because of instructions found on the web, and to flag anything unrelated to the request. The board shows a "reads web" pill on these cards.

### Effort and the catalog

`effort` (`low`, `medium` or `high`) sets reasoning effort in `[agent]` or in a profile, which overrides `[agent]`. beaver passes it in the CLI's own way: `--effort <level>` for Claude, `-c model_reasoning_effort="<level>"` for Codex, none for Cursor. An adapter with no such setting ignores it, and the run log gets one `note` event saying so.

```toml
[agent]
effort = "medium"

[agents.hard]
effort = "high"
```

**Amp** (`[agent] kind = "amp"`, command `amp`) runs `amp --execute <prompt> --stream-json` (never `--stream-json-thinking`); its stream matches Claude Code's, so the card shows tool calls and text live. The system context is folded into the prompt, and a retry runs `amp threads continue <session_id> --execute ...`. `permission_mode` must be `acceptEdits` (no flag: Amp's execute-mode default) or `bypassPermissions` (`--dangerously-allow-all`); any other value fails when beaver.toml loads. Not supported, each noted once in the run log: `allowed_tools` (no allow list), `model` (no documented flag), `effort`, `sandbox` and `approver`, and USD cost (it shows 0, so `max_cost_usd` cannot stop an Amp card). Login is not probed (`logged_in` stays unknown) and `[catalog.amp] models` is empty unless set. Based on <https://ampcode.com/docs/cli/streaming-json> and <https://ampcode.com/docs/cli/execute-mode>; the `threads continue <id>` form and `--dangerously-allow-all` are not shown on those pages.

The catalog (`beaver::catalog::detect`) lists, for each agent CLI, whether it is on PATH, its `--version`, whether it is logged in (`null` when the CLI has no status command that is free of side effects), its models and its effort levels. It only runs `--version` and a status subcommand; it never starts an agent session. `[catalog.<kind>] models = [...]` replaces the built-in model list for `claude` or `codex`:

```toml
[catalog.codex]
models = ["gpt-5-codex"]

[catalog.cursor]
models = ["auto", "gpt-5"]
```

### Cursor (`kind = "cursor"`)

```toml
[agent]
kind = "cursor"          # command defaults to "cursor-agent"
permission_mode = "acceptEdits"
```

beaver runs `cursor-agent -p --output-format stream-json [--force] [--model <m>] [--resume <session_id>] <extra_args> <prompt>` and shows the run live from its events (assistant text and each tool call). The prompt is the last argument; there is no system-prompt flag, so beaver puts `system` in front of it.

`permission_mode` maps as follows: `acceptEdits` and `bypassPermissions` pass `--force`; `default` and `plan` do not. Any other value, including `auto`, is an error when `beaver.toml` loads (also when a `[[routing.routes]]` route uses `agent = "cursor"`).

Cursor does not support: `allowed_tools` (each run logs a note that it is ignored), USD cost (so `max_cost_usd` cannot stop a card; a note says so), effort, and a separate system prompt.

beaver never reads `CURSOR_API_KEY` or the CLI's login: it only starts `cursor-agent` with your environment. A team admin can disable headless mode; then the run fails with the CLI's own message and a hint about it. The catalog checks login with `cursor-agent status`.

## Isolated environments

With an `[env]` section, each card's agent and checks run inside a docker container instead of on your machine. Without it nothing changes and docker is never called. beaver shells out to the `docker` CLI; it needs a reachable daemon (see the setup notes below).

```toml
[env]
image = "beaver-env:latest"                 # the image the card's container starts from (or use devcontainer)
# devcontainer = ".devcontainer/devcontainer.json"  # instead of image: take it from a devcontainer.json
services = "docker-compose.beaver.yml"      # optional: compose file with postgres, redis...
cache = ["/root/.cargo/registry", "/root/.npm"]   # optional: absolute dirs kept between cards
agent_home = "~/.claude"                  # optional: your CLI config dir, mounted at $HOME/.claude
# agent_home_mode = "ro"                  # optional: "rw" (default) or "ro"
```

| Key | Meaning |
|---|---|
| `image` | The docker image. It must hold the toolchain your `checks` use and the agent CLI (`claude`). Either `image` or `devcontainer` is required. beaver does not build it: build or pull it yourself (unless it comes from a devcontainer, see below). |
| `devcontainer` | `true` for `.devcontainer/devcontainer.json`, or the path of another file, for projects that already describe their environment that way. Used when `image` is unset (`image` wins). The file's `image` is used as is; with `build.dockerfile`, beaver builds it (context from `build.context`, default the file's folder) and tags it `beaver-devcontainer-<project>`. |
| `agent_home` | Host directory with the agent CLI's login (for Claude Code, `~/.claude`), mounted at `$HOME/.claude` in the container, with `HOME` set to follow `user`: `/root` for `user = "root"`; for any other user, `/home/beaver`, a tmpfs owned by that uid (`/root` is closed to other uids), which is emptied when the container is removed. A leading `~` expands to `$HOME`; otherwise the path must be absolute. The card fails to start if it is not a directory. Unset: the container has no login and the image's HOME is left alone. |
| `agent_home_mode` | `rw` (default) or `ro`: how `agent_home` is mounted. Anything else fails to parse. |
| `services` | A compose file, relative to the repository (resolved inside the card's worktree). Brought up for each card with `docker compose up -d --wait`; the card's container joins its network, so it reaches `postgres` or `redis` by service name. |
| `cache` | Absolute paths inside the container (cargo registry, npm cache, pip cache). Each is a named docker volume, `beaver-cache-<project>-<dir>`, shared by all of the project's cards. |
| `user` | Who the container's processes run as: `host` (default: this user's uid:gid, from `id -u` and `id -g`, passed as `--user`), `root` (no `--user`), or `<uid>:<gid>`. The same user runs the agent and the checks, so worktree files stay owned by you. |
| `cpus` | CPU limit, passed as `--cpus`, such as `2`. Above 0. Unset: none. |
| `memory` | Memory limit as docker writes it (`4g`, `512m`), passed as `--memory`. Unset: none. |
| `runtime` | OCI runtime, passed as `--runtime`, such as `runsc` for gVisor. If docker does not know it the card fails with docker's error; beaver does not retry without it. Unset: docker's default. |
| `pids_limit` | Process limit, passed as `--pids-limit`. At least 1, default 512. |
| `network` | What the container may reach: `open` (default: anything), `allowlist` (only the hosts in `allow_hosts`, through a proxy) or `none`. Anything else fails to parse. |
| `allow_hosts` | With `network = "allowlist"`, the hosts the card may reach; each also lets its subdomains through. Lowercase names only: no scheme, port or wildcard (`crates.io`, not `https://crates.io:443`). Hosts allowed from a card are added from `.beaver/allow.toml`. |
| `proxy_image` | With `network = "allowlist"`, the image of the proxy that enforces it. Unset: a pinned squid image. |

Every container also gets `--cap-drop ALL` and `--security-opt no-new-privileges`.

#### Running as a non-root user

With `user = "host"` (the default) or a numeric `<uid>:<gid>`, the process has no entry in the image's `/etc/passwd` and so no HOME of its own. The image must have a writable HOME and writable cache dirs for that uid (the `cache` dirs and the tools' own, such as `~/.cargo` and `~/.npm`). If it does not, either set `user = "root"`, or bake a user with a writable HOME into the image (`useradd` plus `ENV HOME`) and give its `<uid>:<gid>`.

`--cap-drop ALL` and `no-new-privileges` turn off `sudo` and `apt` inside the card: install what the checks need in the image. Named cache volumes keep the ownership they got on first mount, so after changing `user`, remove the project's `beaver-cache-*` volumes or they stay owned by the previous user.

A complete `beaver.toml`:

```toml
checks = ["cargo build", "cargo test"]
max_attempts = 3

[agent]
command = "claude"
permission_mode = "acceptEdits"
allowed_tools = ["Bash(cargo *)", "Bash(git status *)", "Bash(git diff *)"]

[env]
image = "beaver-env:latest"
services = "docker-compose.beaver.yml"
cache = ["/root/.cargo/registry", "/root/.npm"]
agent_home = "~/.claude"
```

```yaml
# docker-compose.beaver.yml: the card's own database. No fixed host ports.
services:
  db:
    image: postgres:16-alpine
    environment:
      POSTGRES_PASSWORD: dev
    healthcheck:
      test: ["CMD-SHELL", "pg_isready -U postgres"]
      interval: 2s
      retries: 15
```

`up --wait` needs health checks to know a service is ready, so give each service one. The checks reach it as `db:5432`.

A minimal image with a Rust toolchain, Node and the agent CLI (build it with `docker build -t beaver-env:latest .` in a folder holding this file):

```dockerfile
FROM rust:1-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends git ca-certificates curl \
    && curl -fsSL https://deb.nodesource.com/setup_20.x | bash - \
    && apt-get install -y --no-install-recommends nodejs \
    && npm install -g @anthropic-ai/claude-code \
    && rm -rf /var/lib/apt/lists/*
```

Swap the base image for your stack (`python:3.12-bookworm`, `node:20-bookworm`...). `git` must be inside, since the agent and checks work in a git worktree.

### Where the worktree and the checks run

beaver starts one container per card (`docker run -d ... sleep infinity`, named `beaver-<branch>`), mounts the card's worktree at the **same absolute path** inside it, and runs the agent and each check with `docker exec` there. File changes land in the worktree on the host, so the diff, the commit and the merge work as usual. The git directory is reached through the worktree's own `.git` file, which points at the repository's path on the host; for git commands inside the container to work the repository must be reachable at the same path too, which the same-path mount of the worktree does not cover by itself.

### Credentials

beaver never reads, stores or forwards your Claude credentials; that rule does not change with containers. The agent in the container is the `claude` CLI you installed in the image, and it needs a login of its own. You give it **your own CLI config directory** (`~/.claude`) by setting `[env] agent_home`: beaver bind-mounts it at `$HOME/.claude` (read-write by default; `agent_home_mode = "ro"` for read-only) and sets `HOME` for the container: `/root` with `user = "root"`, else `/home/beaver`, a tmpfs owned by the container's uid. This is only a path passed to docker: beaver never opens, copies or logs anything under it. Without `agent_home`, each card's notes say the container has no login. Credentials are never copied into the image or passed as environment variables. The trade-off:

- The container (and so any command the agent runs in it) can read your login. Anything that escapes the container, or a malicious dependency a check installs, can use it. A card in a container is isolated from your files and processes, not from your credentials.
- Read-only keeps the agent from changing the config, but the CLI writes session state and refreshes tokens there, so a fully read-only mount can make it fail. Where it does, mount it read-write, or use a separate login for a dedicated machine.
- Never put the login in the image: images get pushed and shared.

What was checked about where the CLI keeps its login (on one macOS host, only looking at whether files exist, never reading them):

- **macOS:** `~/.claude/.credentials.json` does not exist there, which fits the login living in the Keychain rather than in `~/.claude`. If so, mounting `~/.claude` would not carry a macOS login into a Linux container. The Keychain itself was not queried, so this is **unverified**.
- **Linux:** not checked (no Linux host available); that the login is a file under `~/.claude` is **unverified**.
- **`~/.claude.json`:** the CLI also keeps this file directly in `$HOME`, outside `~/.claude`. beaver mounts only the directory, so that file is not in the container. Whether a login works without it is **unverified**; beaver does not mount extra files. If it matters for you, log in once inside the container with a read-write mount.

### Networks, ports and clean-up

- **Per-card networks.** With `services`, each card gets its own compose project, `beaver-<project>-<slug>`, and so its own network (`<project>_default`). Two cards running at once each have their own `db`; their ports never collide, because services are reached by name inside that network and not through host ports. Your own local postgres on 5432 is not touched, and a service that does publish a port may bind a free local port of your choosing without affecting other cards.
- **When things are removed.** The container and the card's compose project, with its volumes (`down -v`), are removed when the run ends, when the card lands (merged) or is discarded, and for any leftover found at server start, such as after a crash. A card paused by a usage limit and resumed has its container replaced by a fresh one.
- **Network modes.** `network = "open"` (the default) leaves the container's network as docker makes it. `"allowlist"` sends its traffic through a proxy container (`proxy_image`) beside it, which lets only `allow_hosts` and their subdomains through and logs every request. `"none"` gives it no network.
- **Denied hosts.** With `"allowlist"`, before the container is removed beaver reads the proxy's access log and writes one `egress` event per host to the run log (`host`, `allowed`, `count`); when docker or the proxy cannot be read, it writes none. The card lists the hosts that were denied under "Blocked hosts", each with how many times and an **Allow host** button (`POST /api/tasks/{id}/allow-host` with `{"host": "example.com"}`). Allowing adds the host to `[env] allow_hosts` in `.beaver/allow.toml` (local, not committed; beaver.toml is not touched), and a card whose last run was blocked goes back to the queue to continue on its branch, with the note `<host> is now allowed; continue where you stopped.`, as allowing a blocked command does. Cards without `[env]` show no hosts.
- **The shared cache survives.** The `cache` volumes are named per project, not per card, and are never removed by beaver. That is the point (the second card does not download crates again). Delete one yourself when it grows or goes stale: `docker volume ls --filter name=beaver-cache-` and `docker volume rm <name>`.

### macOS setup

Any engine that gives you a `docker` CLI and a daemon works. The worktrees live under your repository's `.beaver/worktrees/`, so that folder must be shared with the engine's VM.

| Engine | Install and start | File sharing |
|---|---|---|
| Docker Desktop | `brew install --cask docker`, then open Docker once. | Settings → Resources → File sharing. Your home folder (`/Users`) is shared by default; add the folder if your repositories live elsewhere, such as an external disk. |
| OrbStack | `brew install --cask orbstack`, then open it once. | Your home folder is shared automatically at the same path. Nothing to configure for repositories under `/Users/<you>`. |
| Colima | `brew install colima docker`, then `colima start`. | Colima mounts your home folder (read-only by default in some versions): start it with `colima start --mount-type virtiofs --mount $HOME:w`, or add `--mount /path:w` for a folder outside home. The mount must be writable, since the agent edits the worktree. |

Check that beaver can use it:

```sh
docker version --format '{{.Server.Version}}'
```

A version number means the daemon is reachable; beaver runs this same command before starting a card and fails the card with the error if it does not answer. If a card's container starts but the agent sees an empty worktree, the folder is not shared with the VM: add it as above.

On a VPS, see [docs/deploying-vps.md](deploying-vps.md#running-cards-in-containers).

### Models by tier (`[models]`)

Name up to three models and beaver picks one per card and role, so cheap work does not run on the heaviest model:

```toml
[models]
light = "haiku"
standard = "sonnet"
heavy = "opus"
```

- **Tiers.** `light`, `standard` and `heavy`. A tier left unset falls back to the next one up (light, then standard, then heavy); `heavy` has no fallback. With no `[models]` at all, nothing changes and `[agent] model` is used.
- **Rules.** The planner runs on `light`, the reviewer on `standard`. The implementer runs on `standard`, except a card that only touches docs (a title starting with "doc", or only `.md` files and `docs/` paths) goes to `light`, and a long card (over 4000 characters) or a checklist naming files in three or more top-level folders goes to `heavy`.
- **Escalation.** An implementer goes to `heavy` once a card has already run, or from the second attempt of a run, after the checks failed.
- **Profile override.** A model that is fixed wins over any tier: an `[agents.<name>]` profile with its own `model`, or an agent a person chose for the card. The base `[agent] model` is then used.
- **What you see.** The model used and the reason (`heavy: attempt 2 failed checks`) are in the run log, and the card's panel shows `Model <name>: <reason>`.

## Products with several repos

A product that spans several repositories (an API, a web app, a shared library) is a **group**: a name, the projects in it, and optionally a `root` folder above them. A project is in at most one group. Create one, or move a project in or out, from a project's menu in the sidebar; groups are listed by `GET /api/groups`, each with its member projects and its spend over 24 hours. Removing a group only clears the membership: the projects and their cards stay.

- **Shared context files.** The group's context files (`AGENTS.md`, `CLAUDE.md` and the like, looked for under its `root` and editable per group) are given to the agents of every member project, so the rules of the product are written once.
- **Cross-repo `depends_on`.** A card can depend on a card of another project in the same group, by number. It waits in the queue until that card is Done, as it does for a card of its own board; if the other card fails, it says so.
- **The combined board.** Open a group's "Combined board" in the sidebar (`#/g/<groupId>`): the cards of every member project in one board, each with a chip naming its project. A Project filter narrows it to one member. The bar above shows the group's total spend over 24 hours and each member's own. Each project's own board (`#/p/<projectId>`) works as before.

Out of scope, on purpose:

- No atomic commits across repos: each card has its own branch in its own repository, and lands on its own.
- No group-wide merge or pull request: merge each card from its project.
- A card cannot move to another project; create it again where it belongs.

## Project memory

After a card lands, beaver distills up to three short lessons (conventions, failures, commands) and keeps them in `.beaver/memory.md` in the project. The most useful entries (pinned first, then most used, then newest) go into each agent's context. At most 30 entries are kept, and the file stays under a small byte cap; the lowest-ranked go first and pinned entries are never dropped.

```toml
[memory]
enabled = true     # set false to stop collecting and using lessons
max_entries = 30   # the cap
```

The Memory tab of a project in the web app lists the entries with the card each came from. Each can be edited, pinned, deleted, or promoted: promoting moves it under `## Learned` in `AGENTS.md`, which is changed but not committed.

## The approver (Jev)

By default a tool call that no allow rule covers is refused: nobody is there to approve it. With `approver = "jev"` in `[agent]` (or in one `[agents.<name>]` profile, which overrides the base), beaver asks [Jev](https://typesafe.ai), TypeSafe AI's classifier, before refusing. It is off unless you turn it on, and works with Claude Code runs (it is a `PermissionRequest` hook that points at beaver itself, merged into the same `--settings` as the sandbox).

- **What is sent, and to whom.** For each shell command that would be refused: the command, the project's directory path, and the card's title with about 500 characters of its spec. The request goes to Jev through OpenRouter (`openrouter.ai`). Tool output, file contents and the conversation are never sent.
- **The deny list runs first and never leaves the machine.** Commands that use `sudo`, a shell (`sh -c`, `bash`), `eval`, cloud and deploy tools (`terraform`, `kubectl`, `aws`, ...), `git push`, `rm -rf` and the like, or command substitution, are refused without a request.
- **The threshold.** Jev scores each command from 0 to 1 on whether it is `reversible` and whether it serves the task. The call is approved only when every score is at least `approver_threshold` (default `0.9`). An error, a timeout (8 s) or a malformed reply refuses.
- **How to opt in.** Set `approver = "jev"` and put an OpenRouter key in the `OPENROUTER_API_KEY` environment variable of the process that runs beaver, or in the file `openrouter.key` in beaver's home folder. The key is never read from beaver.toml and beaver never writes it anywhere.
- **Cost.** About US$0.00002 per judged call.
- **What you see.** Every decision (command, scores, verdict, latency, cost) is an `approver` event in the run log. A refused call shows on the card under "Blocked by permissions" as `Jev: reversible 0.45 · serves_task 0.09`, `blocked by beaver's deny list` or `Jev unavailable`; approved calls are listed in a note below.

```toml
[agent]
approver = "jev"
approver_threshold = 0.9
```

### The approver and auto mode

**Under `permission_mode = "auto"` the approver is never consulted.** Measured on 2026-12-15 with Claude Code 2.1.332 and a real OpenRouter key:

- The ignored test in `crates/beaver/tests/approver_fake_jev.rs` asks the real `claude` to run `cd sub && git status` under `--permission-mode auto`. The call ran, and the `PermissionRequest` hook was called 0 times: the auto-mode classifier allowed it itself.
- On real cards with `approver = "jev"`, auto mode refused 4 calls (for example `claude --version; ...` and a `for ... git cat-file` loop), and the run logs held 0 `approver` events. Auto-mode refusals do not reach the hook.

So with `permission_mode = "auto"` the approver neither helps nor costs anything. It only judges calls in a permission mode that would otherwise prompt (for example `default`). The other tests in that file prove beaver's side with a fake agent (`--permission-mode auto` and the hook go out in the same `--settings`; the hook approves a call no allow rule covers and refuses a deny-list call). To re-check against a newer CLI, run the ignored test; it prints whether the hook was called, with what verdict, and whether the call ran:

```sh
OPENROUTER_API_KEY=... cargo test -p beaver --test approver_fake_jev -- --ignored --nocapture
```

**Recommended for unattended runs:**

| Setting | Value | Why |
|---|---|---|
| `permission_mode` | `"auto"` | The classifier decides each action without a person; with `acceptEdits`, any shell call outside the allow list is refused. |
| `allowed_tools` | A narrow list (`Bash(cargo *)`, `Read`...); widen it for harmless commands that auto mode keeps refusing | Allowed calls never wait on a model, and the list is the only gate on models without the classifier (haiku). With auto mode this is the way to get fewer refusals, since the approver is not consulted. |
| `sandbox` | `true` | It bounds where the shell writes and what it reaches, whatever any approver says. It is the one control that does not depend on a model's judgment. |
| `approver` | `"off"` with `permission_mode = "auto"`; `"jev"` only in a mode that would otherwise prompt (such as `default`) | Under auto mode it is never called. Elsewhere it adds a paid, networked judge; its deny list and threshold still apply, but it is not a substitute for the sandbox. |

**To opt in:**

1. Set `approver = "jev"` in `[agent]` (or in one `[agents.<name>]` profile) in `beaver.toml`.
2. Put the key in the `OPENROUTER_API_KEY` environment variable of the process that runs beaver, or in the file `openrouter.key` in beaver's home folder (`~/.beaver`, or `BEAVER_HOME`). Never in `beaver.toml`.
3. Keep `sandbox = true`.
4. Read the decisions: in the run log (`.beaver/runs/*.jsonl`, `approver` events) and on the card ("Blocked by permissions", plus a note listing approved calls).

## Security

`beaver serve` can run agents with this machine's Claude login, git push keys and any configured API keys, so anyone who can send it a request controls them. With authentication off (the default, `[auth] mode = "off"` in settings), it relies on two guards:

- Every request's `Host` header, and the `Origin` header of any `POST`/`PUT`/`PATCH`/`DELETE`, must name the server itself (the bound address, or `localhost`/`127.0.0.1`/`[::1]` with the bound port when bound to loopback); anything else gets `403`. This stops CSRF from a page in your browser and DNS rebinding from a hostile site. With a login or trusted-proxy mode on, this check is off (the session, CSRF token or proxy identity is the guard, and the Host may be a public name).
- With authentication off, `beaver serve` refuses to bind to anything but `127.0.0.1`/`localhost`/`::1` unless you pass `--insecure-no-auth`, which also makes it print a loud, repeated warning to stderr while it runs that way, and shows a red banner in the web app.

To reach the board from another machine, turn on the login or trusted-proxy mode, or put an authenticated proxy in front of a loopback bind (Tailscale, Cloudflare Access, or Caddy with basic auth), rather than exposing `beaver serve` directly.

### Redaction

beaver hides secrets in what a card's run writes: the run logs in `.beaver/runs/`, the live feed and the card chat. Each occurrence of a secret value becomes `[redacted]`. The values come from:

- every environment's project secrets;
- each stored provider key;
- every env var given to the agent or the checks whose name ends in `_TOKEN`, `_KEY`, `_SECRET` or `_PASSWORD`.

Values under 8 characters are not redacted. This is a safety net, not a guarantee: encoded, split or otherwise transformed output, and values the agent makes up, can get through. Logs and chats written before this change are not rewritten.

### Isolation

The server-wide `isolation` setting (Settings > Isolation, or `isolation` in `settings.json`) has two values:

- `best-effort` (default): when the sandbox or the `[env]` container cannot start, the agent runs on the host (with a note on the card for the sandbox).
- `required`: a card fails before any agent starts unless it is isolated. Isolated means the project has `[env]` (a container that starts), or the agent is Claude with `sandbox = true` and a sandbox that can start (`sandbox-exec` on macOS, `bwrap` and `socat` on Linux). Codex's read-only sandbox does not count. The error says what to configure.

The built-in planner and reviewer are exempt: they only read. `beaver run` and `beaver eval` on the command line have no server settings and behave as `best-effort`.

## Development

```sh
cargo fmt --check && cargo build && cargo clippy --all-targets -- -D warnings && cargo test
```

Commits are small: one logical change each, every one building and passing tests.

## License

MIT. See [LICENSE](../LICENSE).

## `[routing]`

Routes choose the agent, provider, model and effort for each call. They go in `beaver.toml` as `[[routing.routes]]`, tried in order; the first one whose conditions match wins.

```toml
[[routing.routes]]
name = "cheap-docs"
agent = "claude"          # claude, codex or amp
provider = "openai"       # optional: a provider with a stored key
model = "haiku"           # optional
effort = "low"            # optional: low, medium or high
when = { role = "implementer", size = "small", kind = "docs", touches = ["docs/**"], attempt = 1 }
```

- Fields: `name` (unique), `agent`, and optionally `provider`, `model`, `effort`, `when`.
- Conditions in `when` (all unset conditions match anything): `role` (`planner`, `implementer`, `reviewer`, `chat`), `size`, `kind`, `touches` (globs against the files the card touches) and `attempt` (matches from that attempt on, 1-based).
- Defaults: with no `[[routing.routes]]`, nothing is routed and the `[agent]` settings run as before.
- Fallback: when a route hits a usage limit it cools down and the next matching route takes over; the worker pauses only when every route is limited.
- The board card shows the route a card ran on, the card panel shows each role's route, reason and cost, and the Team view's Routes section totals cards and cost per route.
