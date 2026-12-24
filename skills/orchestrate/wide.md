# orchestrate a group of milestones

For a session whose goal names several milestones. You build them side by
side, check each alone, then check the group once and land it once.
parallel.md holds as well, and this page wins where they differ. Each step of a single
milestone stays: tests first, the review, the whole suite, the walk, the
retest after a fix. The hours are your goal's, not SKILL.md §8's 6: park at
them with a handoff that starts `parked: <hours>-hour stop`.

## Where you are

- `<first>` is the first milestone your goal names. You stand in its folder,
  `~/.cache/<project>-<first>/tree`, on `cloud/<project>-<first>`. That branch
  is the group's trunk. It takes shared groundwork and reviewed milestones,
  nothing else. `<first>` itself is built on a branch of its own, like the
  others.
- mem reads the milestone off the branch you stand on, so name it in each
  call: `MEM_MILESTONE=<slug> mem plan`, and so for `mem handoff` and `mem
  ask`.
- The log is the group's record. Write each line below when its step is done,
  with short shas. A fresh or summarised session reads it first and builds
  nothing twice:

      mem log --limit 1000 | grep -E ' (dispatched|built|reviewed|merged|group review|walked|landing|landed) '

  The newest line of a milestone names the step to go on from: `dispatched`,
  look at its builder's worktree; `built`, review it; `reviewed`, merge it;
  `merged`, check the group, whose review is done once a `group review` line
  says so; `walked`, land once each is; `landing`, land (§6) before anything
  else, which finishes a landing that died; `landed`, nothing: one opened again
  starts afresh.

## 1. Read the group

Read the plan of every milestone before you build one. Then settle, in this
order:

1. **Risky ones leave.** A milestone that takes real payments, changes live data or
   needs a production deploy runs alone. Put `[solo]` at the end of its
   roadmap line and hand it back before anything of it is built:

       mem roadmap > "$d/roadmap.md"
       mem roadmap --stdin < "$d/roadmap.md"
       workflow claim give <slug>

   When it is `<first>`, whose folder you stand in, give each of the others
   back instead and build it alone, by SKILL.md and parallel.md.
2. **Shared groundwork first.** A type, route, config key or seam that two or
   more plans need is yours: build it alone on the trunk, before any builder
   starts.
3. **One owner for each scarce thing.** Give each new database migration its
   number now, counted on from the highest on the trunk, in the order the
   milestones will merge. Give each builder its own port. A test account or a device goes
   to one builder at a time.
4. **Checklists.** Store one for each milestone, a line `t1`, `t2` and on for
   each acceptance line of its plan, all open:

       MEM_MILESTONE=<slug> mem plan --stdin < "$d/checklist.md"

Done when every milestone has its checklist, and no two builders that run at
once share a migration number, port, account, device or unbuilt type.

## 2. One builder for each milestone

A milestone is ready when every milestone it waits on is merged: a builder's
worktree starts at the trunk's HEAD, so it then holds their commits. Start a
builder for each ready one, at most 3 at once for JS and 2 for Rust, in one
message. Each is an `implementer` on `opus` that holds the whole milestone.
Its brief is SKILL.md §2's, with:

- GOAL and ACCEPTANCE: the plan (`mem plan <slug>`) and its checklist, worked
  in order, one commit or a few for each line.
- CONTEXT: its migration number, port and account, and what the trunk gives it.
- `VERIFY` alone on its line, as the guard reads it, then one command a line:
  targeted tests, the typecheck, the lint and the format. The whole suite is
  yours.

Log `mem log "dispatched <slug> on worktree-<name>"`. When it returns, check
that each ticked line has its `proof` line in the log and that the test named
there asserts it, then:

    mem log "built <slug> at <sha> on worktree-<name>"
    git push origin worktree-<name>:refs/heads/cloud/<project>-<slug>

Leave the push out for `<first>`, whose name the trunk has. While builders
work, review what is built and answer what they ask.

## 3. Review a milestone, then merge it

Each milestone is reviewed alone, on its own branch. Start three `reviewer`
subagents in one message on `<trunk>..worktree-<name>`, with SKILL.md §5's
brief for this one plan, and share its behaviours out among them. Once all three
have returned, and not before, start a fourth on their findings: it tries to
refute each one and marks it. A mark is only a hint: you read the code for each
finding, and a finding is dropped by you alone, with the `review finding
dropped` line of §5. Fix each real `[blocks]` test-first on the milestone's
branch.

    mem log "reviewed <slug> at <sha>: <real> of <all> blocks real"

`<all>` is the `[blocks]` faults the three found, one that two of them named
counted once, and `<real>` those you fixed.

Merge one milestone at a time. Read its whole diff yourself, `git diff
<trunk>...worktree-<name>`. Rebase its branch when the trunk moved, as §2 of
SKILL.md does, and merge it with `git merge --ff-only worktree-<name>`. `<from>` is
the trunk's sha before the merge, and `workflow land` reads both:

    mem log "merged <slug> at <sha> from <from>"
    workflow touched-tests --since <from>

Run each test file it prints before the next merge. Keep the builder's
branch until the group has landed.

## 4. Check the group once

After the last merge:

1. **Group review.** One `reviewer` reads the whole range, from origin's main
   to the trunk, for where the milestones meet: a file two of them changed, a
   route or record one writes and the other reads, two migrations. Above
   16,000 added lines, split the range between reviewers so that none gets
   more. Fix its `[blocks]`, then `mem log "group review done at <sha>"`.
2. **The turn.** Go through parallel.md's walk turn once for the group: take
   it, rebase, renumber, `workflow turn verify`, deploy staging.
3. **Walks.** Every milestone's Show path is walked on the trunk, by a
   `dogfooder` of its own, and each ends with its line `mem log "walked
   <slug> at <sha>"`, or `mem log "no walk: <slug> <why>"`. Walkers run at the
   same time only when each opens a copy of the product of its own. On a
   shared staging, one after another. No walker starts while the whole suite
   runs.
4. **After the last fix**, run `workflow turn verify` once more. A fix may
   change what another milestone walked: walk each step that opens a file it
   changed again and log that milestone's `walked` line at the new sha. For a
   milestone none of whose steps can reach it, `mem log "tests-only after
   <sha>: <slug> <why no step reaches it>"`.

## 5. A stuck milestone

A milestone is stuck when a question for Saiful, or a second failed attempt,
stops it. The others go on.

- Ask with `mem ask` when it needs him, push its branch as in §2, with
  `--force-with-lease` once it was rebased, and park it alone. The handoff
  names its branch, since `<first>`'s is only here:

      MEM_MILESTONE=<slug> mem handoff --set "parked: <why, the question id, its branch, how to resume>"

- Hand back each milestone that waits on it: `workflow claim give <slug>`.
- When it was merged already, take it off the trunk: copy its fixes onto its
  own branch, find its commits with `git log --oneline origin/main..HEAD`, and
  drop them with `git rebase --onto <the commit before its first> <its last>`,
  and so for each later fix of it. Run the whole suite again, and each walk
  its files were in the way of.

Once he answers, rebase the trunk on origin's main, give the milestone's
migrations the next free numbers after the highest there, and go through §3 to
§6 for it.

## 6. Land once

Write a handoff for each milestone that lands, with the same text in each:
for every milestone its tasks, review and walk findings and minutes, from its
`dispatched` line to its `merged` line, then the group's total.

    MEM_MILESTONE=<slug> mem handoff --set "Next: <next milestone>. <the numbers>"

Then land, as the last command:

    workflow land

It pushes main once and ticks every merged milestone. A line `land: refused: <slug> ...` names one that is not
reviewed, not merged, not walked, or changed since its walk: clear it and land again. When
it was cut off, run it again.

A parked milestone stays open, and your folder stays with it. Then end the
session as SKILL.md §8 says.
