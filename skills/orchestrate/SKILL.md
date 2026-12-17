---
name: orchestrate
description: Use when `workflow go` starts you on a milestone, or when asked to build an approved milestone end to end, from its plan to landed, reviewed and walked code.
---

# orchestrate

You own one milestone, from its approved plan to landed code, and then
you hand the next milestone to a fresh orchestrator. Decide what is yours
to decide, and keep going. The tests are the check.

## 0. Start

    mem context
    mem handoff
    mem wiki lessons                      # this project's lessons, if any
    mem --project workflow wiki lessons   # lessons about the workflow itself
    mem plan <slug>                       # the plan for this milestone
    mem plan                              # your checklist, when resuming

The plan names no files, so find the code yourself. Read the spec sections it cites (`mem wiki
<slug>#<section>`). An `Artifacts` link is a picture Saiful made for this
work; build from the plan's words.

Then read the tree. `git status` must be clean, and the checkout on
`main`, which is then the trunk. The one exception is the worktree recorded
for this project: when `mem project current --json` shows a `worktree`
equal to its `root`, the branch it is on (`git branch --show-current`) is
the trunk. On any other branch, or a detached HEAD, build nothing: ask
with `mem ask` and park (§8). Never switch the checkout's branch, or check
out `main`, to get past this or a `workflow go` refusal; the branch may be
another project's trunk. Read the trunk once and use it wherever
this skill says trunk. `git log --oneline -5` tells you where you are. Find the test command
with `mem project current --json` (the `verify` key) or the repo's own
scripts, and run it once.
A red trunk is yours to fix first, with a failing test that names the cause.
Read the project's flake lines, `mem log --limit 1000 | grep -F 'flake: '`:
a test file with lines in two milestones and no fix since is your first
task: fix its cause, or delete it with the reason written.
An answered polish question whose `polish:` findings are still open is
your first task, as polish.md in this folder says.
Read code as the tdd skill does, and send a `scout` subagent for a wide
read.

When the handoff or a ticked checklist says this milestone is half done,
continue from the first open task. Never redo landed work. A `parked:
local-only` handoff, which a thread wrote before threads asked Saiful
instead, says `review and walk done at <sha>` and leaves only
what it lists: build its `[local]` tasks, review the commits after that
sha, walk the steps it names, then land as §7 says. A `worktree-*`
branch with commits and no tick is a dispatched task only when this
project's `mem log` names it in a `dispatched ... on worktree-<name>` line:
read it and land it as §2 says. A `dispatching <task>` line with no
`dispatched` line after it is a launch the last session never logged:
look for its folder in `git worktree list`, and land what it holds or
dispatch the task again. Leave every other `worktree-*` branch
alone. The branches belong to the whole repo, and another orchestrator
working on another app in another worktree owns it.

In a claude.ai cloud session (`CLAUDE_CODE_REMOTE_SESSION_ID` is set), read
`cloud.md` in this skill's folder first. It changes the trunk, the pushes,
the waits and the stop.

Done when you can say what the milestone delivers, the trunk is green, and
you know the exact command for a targeted test and for the whole suite.

## 1. Cut the checklist

Turn the plan's behaviours into tasks. Each task is a vertical slice that ends
in a passing test, and each is small enough to land in under an hour. Write
them as the current plan, under a first line naming the milestone (mem
refuses a checklist without it, and the hub reads progress from it):

    # plan: <milestone-slug>

    - [ ] t1 Store a scheduled message with its send time
    - [ ] t2 List scheduled messages in the composer  [after: t1]

    mem plan --stdin < "$d/checklist.md"

`$d` is a scratch directory from `mktemp -d`, never the repo. Mark what can run at
once. Two tasks run in parallel only when they share no file, lockfile,
schema, migration, generated file, port or contract: a type, record, route,
config key or binary that one task changes and the other reads. Run such a
pair in order, or pin the shared names in both briefs. Groundwork a slice
needs (a rename, a moved module, a new seam) is its own first task, and a
change that breaks many callers lands as expand, migrate in batches, then
contract. When the plan is wrong (a
behaviour is already there, a decision contradicts the code), correct it
and record the correction: `mem decide "<what and why>" --by agent`.

Each lesson on this project's `lessons` page whose first line is `Check:`
with no enforcer named becomes your first task: a test, lint or hook that
goes red on the old mistake. Once it lands, shrink the lesson to `Check:
enforced by <path>`.

Done when every behaviour of the plan maps to at least one task, and every
unenforced check lesson has its task.

## 2. Build

Run the first task alone. It proves the recipe: the test command, the
fixtures and the build. Then work the ready set.

**Solo** when the task is small, depends on the last one, or touches shared
files. Use the tdd skill yourself, in the checkout, and commit on the trunk.

**Delegate** when two or more ready tasks are file-disjoint. Spawn
`implementer` subagents with the Agent tool. Run
at most 2 at once for Rust and 3 for JS on this 7.3 GB machine. Pick the
model by difficulty: `opus` for cross-cutting design or subtle logic,
`sonnet` for a precise, well-specified slice. The brief is the product, so
write it whole:

    GOAL        one sentence, the outcome
    SCOPE       paths it may write, paths it must not
    CONTEXT     behaviour numbers, file:line pointers, spec sections, the exact
                signatures it consumes or must provide
    ACCEPTANCE  the failing test to write first and what it asserts
    VERIFY      the exact targeted test command, the typecheck, then the
                app's lint and format
    STOP        what sends it back to you instead of improvising

Write VERIFY as plain commands, one per line, with tools by path: each from
the worktree root, or as `cd <subfolder> && <command>`. The implementer runs
each as a call of its own, and Claude Code refuses most chained ones. A task
that adds a dependency gets it installed in the main checkout before you
dispatch it, since the implementer may not run pnpm, or you build it solo.
A guard over a command family is briefed as an allowlist: it starts from
every command of that family and names the exceptions ("every `mem`
subcommand but these reads"), never a list of commands to refuse, and its
test runs one command of each kind.

Give pointers, not pasted files. Log each launch before it starts, `mem log
"dispatching <task> from <sha>"`, and its branch once the launch returns, so
a fresh orchestrator can find it: `mem log "dispatched <task> on
worktree-<name>"`. The branch is `worktree-agent-<id>`, from the
agent id the launch returns; if the launch does not name it, log the line
when the subagent returns, before landing it. While subagents work, do the
next solo task or write the next brief. A finished subagent is a queue
event, not an interrupt.

**Stalls.** Only a side effect is progress: a new commit or changed file in
the subagent's worktree (`git -C <worktree> log -1 --format=%cr`, `git -C
<worktree> status --short`), or a new line in its progress file. A subagent
waiting on a question is not stuck, so answer it. Between tasks, check every
running one. An implementer with nothing new for 20 minutes is stuck: stop it
with TaskStop, then dispatch the task again with a better brief, or build it
yourself.

**Land each result yourself.** A worktree subagent commits on its own branch,
`worktree-<name>`, cut from the trunk, in the folder `$w` below names.
Read its diff (`git diff <trunk>...worktree-<name>`) and check
it stayed in scope and its test asserts the behaviour, not the
implementation. Rerun its targeted test in its worktree, `$w` below, as
a subshell, `(cd "$w" && <targeted test>)`, or with `git -C "$w"`: a bare
`cd` into a worktree is refused. Then run each line below as a Bash
call of its own and read its result: a line chained after the merge runs
even when the merge failed, and is refused. A variable does not carry
between calls, so print `$w` once and write the path out after that.

    w="$(git rev-parse --path-format=absolute --git-common-dir)/../.claude/worktrees/<name>"
    git -C "$w" rebase <trunk>    # when the trunk moved; retest there
    git merge --ff-only worktree-<name>
    git worktree remove "$w"
    git branch -d worktree-<name>
    mem plan --tick <id>
    mem log "<what landed, in one line>"

git removes a worktree holding a submodule only with `--force`: use it
once `git -C "$w" status --porcelain --ignore-submodules=none` prints
nothing, never on a worktree that holds work.

The WorktreeCreate hook makes each worktree ready to build, so a brief
needs no SETUP step. A subagent that returns with no commit leaves its
folder and branch: remove both the same way.

A subagent that fails, or returns something you would not merge, gets one fresh
attempt with a better brief at `effort: high`. After that, do the task
yourself.

Done when every task is ticked and landed on the trunk.

## 3. Test cadence

- **Per task.** The test file the task touched, plus the typecheck. Seconds,
  not minutes.
- **Per wave.** After a batch of merges, run the full suite once in the
  background, with the runner's flag that reports every failure (`cargo
  test --no-fail-fast`), and keep working. After merging parallel slices,
  nothing else lands until that run is green: slices that pass alone can
  fail together. On a red gate, rerun each failed file alone: the wave is
  green when the verify exits 0, or when every failed file passes alone.
  A file red alone stops new work: find the commit, then follow the
  diagnose skill. A red that two fixes did not turn green parks the
  milestone (§8).
- **Flakes.** A test that fails, then passes on a rerun with no code
  change, is a flake: log it with `mem log "flake: <test file> failed then
  passed at <sha>"`. It gets never a sleep or a retry until green. A flake
  in a file the milestone's diff touched blocks the review until a commit
  fixes its cause, or deletes the test and says why. One in a file the diff
  never touched is a finding: file it with `mem finding add --milestone
  <slug> --step flake`.
- **Never in a hook.** The git hooks run only the hygiene check.

A suite over about two minutes is a lesson, and splitting it a task.

## 4. Decide, don't stall

Yours, decided and recorded with `mem decide "<what and why>" --by agent`:
everything reversible inside this repo. That covers names, structure, a
library the plan left open, a test's shape, a correction to the plan, and a
step order.

Saiful's, asked without waiting, and only his to answer:

    mem ask --for saiful "<question>" --option "<a>" --option "<b>" --recommend "<a>"

These are pushing, deploying or publishing anything (but `workflow release`
of a checks milestone, §7); real money or a real
payment; deleting data; a message to a person; a security call (auth,
permissions, secrets); and a taste call the plan and spec leave open, with
no default to take. A staging deploy runs without asking; a production
deploy asks each time. An answer of Saiful's that gives a standing yes for
a step in this project covers that step: cite the answer's id and do not
ask again. A standing yes never covers a production deploy, and a push or
a tag asks each time, but for `workflow release` (§7). Ask, then keep
working on everything that does not depend on the answer. Check `mem questions` between tasks.

A message with no tool call ends your turn, and an unattended run stops
there. None of these is a reason to stop: a summary that announces your
next step, an offer to carry on, a list of decisions that blocks nothing,
or a sense that this is a good place to report. Put such text in the same
message as your next tool call, and carry on with whatever does not depend
on Saiful's answer. You stop when the milestone has landed (§7) or parked
(§8).

Never weaken, skip or delete a test to make it pass. Never push, but for
`workflow release` of a checks milestone (§7).

## 5. Review once

Before the review, run every check the plan's own sections name, not only
the tasks' checks, and fix what fails. When every task has landed and the
suite is green, spawn one `reviewer` subagent, then start
`workflow watch --quiet 10m <its output file>` in the background. When that
exits, stop the reviewer and launch it again. Give it the commit range, the
plan slug, the spec sections and review focus, word for word, and each
correction you recorded with `mem decide`. It returns findings marked
`[blocks]` or `[later]`.

Check each finding in the code; drop false or cosmetic ones.
Log each drop with the line that refutes it: `mem log "review finding
dropped: <finding>; <file:line> shows <why>"`.
Fix each real `[blocks]` finding test-first, in one pass with no second
review. A `[later]` finding becomes `mem idea "<finding>"`.

## 6. Dogfood once

Spawn one `dogfooder` subagent. Give it the milestone's Show path (the
roadmap line's `Show:` and the plan's behaviours, as numbered steps
a user takes), the project's launch command, the `verify` wiki page if any,
the writes the plan lets one party cause (a form) for
its forged-write check, and the plan's `Artifacts:` links and `Polish:` line.
It walks the real product on an isolated surface and files each defect with
`mem finding add`. A UI-free milestone runs its examples or CLI once
yourself, not a walk. A walk you run ends as the dogfooder's does, with
`mem log "walked <milestone> at <sha>"` once every step passed, and a milestone with nothing to open logs
`mem log "no walk: <why>"`: `workflow land` refuses a milestone with
neither, and code changed after the walked sha. After fixes, the last walk
logs the sha it walked.

Brief the walker to append one line per step to
`~/.cache/<project>-<milestone>/walk.log`. Start `workflow watch --quiet 10m`
on it and the walker's scratch folder, with `run_in_background: true`. When
it exits, TaskStop the walker, log the walk from the lines it wrote, and
launch a fresh walker from the last step the file shows.

Fix each finding (`mem finding list --open`) with the diagnose skill, but
a `polish:` one: follow polish.md. Its tight loop starts from the finding's
evidence, and the fix closes it with `mem finding close <id> --by <commit>`.
A finding no tight loop reproduces closes with `--by "not reproduced: <what
you ran>"`. A taste call goes to Saiful with `mem ask --for saiful`, an
undriveable surface with `mem ask --for human`. Then spawn the dogfooder
once more on the failed steps and the steps your fixes touched. Two failed walks of the same step go to Saiful.

## 7. Land and hand over

1. Run the full suite on the trunk and show it green. A checks milestone
   of workflow (a slug starting `c1-`, `c2-` or `c3-`, or `checks-next`)
   then releases itself under Saiful's standing yes: run `workflow release
   --milestone <slug>` and show its output. It pushes workflow main and the
   dotfiles pin, and tells him; a refusal asks him as any other push does.
2. `mem roadmap --tick <slug>`, then `mem plan --clear`. Landing
   `checks-next` itself, first shrink each lesson it built to `Check:
   enforced by <path>`, then after the tick run `workflow check refill`.
3. Keep the lessons. Write down the numbers: wall clock, tasks, solo versus
   delegated, failed attempts, review and dogfood findings, and time spent
   waiting. Then record at most three lessons. A lesson is something a future
   run would otherwise repeat, written as what happened, the rule, and how
   to apply it, under a first line that tags it `Check:` (a test, lint or
   hook could catch the mistake) or `Judgement:`. Lessons about this project
   go on its `lessons` page. Lessons about the workflow go on the workflow
   project's page:

       mem wiki lessons > "$d/l.md"    # add the lesson under its date
       mem wiki lessons --stdin --note "<the lesson in a line>" < "$d/l.md"
       mem --project workflow wiki lessons ...   # the same, for the workflow

   Prefer a check (a test, a lint, a hook) to a skill line, and a skill line
   to a note: the next orchestrator turns each unenforced check into its
   first task. Before you add a lesson, search both pages and
   `lessons-older` for its mistake. One already there happened again, so
   its rule did not hold: make it a `Check:` instead of writing it twice.
   Delete a lesson whose mistake can no longer happen, and keep
   the page under 8 KB. For each workflow lesson you write as `Check:
   unenforced`, run `workflow check add "<its heading>"`. When it prints
   `checks-next holds 5`, run the `run:` line it printed after your own
   step 5, never in its place. A refusal that names a running workflow
   orchestrator is fine: a full checks-next starts first when that one
   lands. When it prints `full`, the Check waits on the lessons page for
   the next refill.
4. `mem handoff --set "Next: <next milestone>. <slug> landed at <sha>. <the
   numbers>."`, and for a `Polish: yes` milestone the lines polish.md names.
5. `workflow go <project>`. It starts the next milestone's orchestrator in
   its own amx pane, or says the roadmap is done, or refuses because the
   roadmap is not approved yet, or because the folder is another
   project's, or because the project is paused. Show its output. A
   refusal is a normal end, and never a reason to switch a branch.

Done when the goal's conditions all show in this conversation.

## 8. Park

When nothing is left that does not wait on Saiful, park the milestone. File
the open question with `mem ask --for human`, write `mem handoff --set
"parked: <where you stopped, the question id, how to resume>; active: <n>
min"` and `mem log
"parked: <why>"`, and say so. The handoff must start with `parked:`: that
word is how the hub tells a parked milestone from a stalled one, and a
stalled one rings his phone. Just before you stop, run `mem questions`
once more: an answer that came in while you were parking is yours to act
on now, because the hub saw this session live and left the answer to it.
If one did, carry on instead of stopping. Otherwise end your own session with `amx stop
--force "$AMX_ID"`: a session that only stops talking idles at its prompt,
which the hub and `workflow go` read as a live orchestrator, so nothing
could resume the milestone. Once he answers
the last question this session asked, the hub has this machine `amx
resume` this very session with his answers as its first message; if amx
no longer has it, a fresh orchestrator starts from your handoff.

The 6-hour stop counts active time: the sum of the spans from each start or
resume to the next park, read with `date` at each. Each parked handoff ends
with `active: <n> min`, the sum so far, and a resumed session adds its own
span to it, so a run parked twice leaves both waits out. Started 05:32,
parked 07:02 (`active: 90 min`), resumed 11:09: at 11:19 the active time is
100 min, so no stop. Carrying on after a park is a resume, and a session
started after a 6-hour stop counts from 0. At 360 min, write a handoff starting `parked: 6-hour
stop, <where you stopped>`, then `amx stop --force "$AMX_ID"`.

## Hygiene

Nothing you write outside the product's code goes in the repo: no plan,
notes, logs, screenshots or checklists. They go to mem, or to a `mktemp -d`
directory while you work. Commits and comments follow the tdd skill's voice. Every
commit passes `workflow hygiene --staged`: the hook runs it, or you do
before a suite-hook repo's `--no-verify`. Skip it nowhere else. Fix what it names.
