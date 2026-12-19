# orchestrate in a parallel project

For a session whose `MEM_MILESTONE` is set: `workflow go` started it on one
of several milestones of this project that run at the same time. These rules
change the trunk, the pushes, the landing and the end. Everything else in
SKILL.md holds.

## Where you build

- You stand in this milestone's own worktree,
  `~/.cache/<project>-<milestone>/tree`, on `cloud/<project>-<milestone>`.
  That branch is the trunk wherever SKILL.md says trunk. Never build in the
  main checkout, and never change its branch.
- `mem plan`, `mem handoff` and the runner are this milestone's own: mem reads
  `MEM_MILESTONE`. The wiki, the log, the questions and the roadmap are the
  whole project's, so name the milestone in each log line.
- Put your own worktrees and repo copies inside
  `~/.cache/<project>-<milestone>/`. The walk's `walk.log` and screenshots go
  there too.
- Another milestone may hold a port, a device or a test account. Take one that
  is free, and never stop a process you did not start.

## Push each landed task

After each task lands on the trunk, and after each fix:

    git push origin cloud/<project>-<milestone>

Saiful's standing yes covers this push in a parallel project, and the push
hook lets only this branch through. Another machine carries on from it when
this one is gone. A tag, a release and a production deploy still ask.

## Land

This takes the place of SKILL.md §7, steps 1, 2 and 5. `workflow land` takes
away the folder you stand in, so do everything else first:

1. The review, the walk and their fixes are done, each commit is pushed, and
   `git status` is clean.
2. Record the lessons as §7 step 3 says.
3. Write `mem handoff --set "Next: <next milestone>. <slug> landed. <the
   numbers>."`
4. Land, as the last command of the session:

       workflow land

   It rebases the branch on origin's main, runs the test command, pushes main
   as a fast-forward, ticks the milestone, gives up its claim, removes the
   worktree and starts the next ready milestone. Never push main, tick the
   roadmap or run `workflow go` yourself.

When it stops before the push, nothing reached main:

- `ask: trunk moved: <files> conflict ...`: rebase on origin's main yourself
  and settle it. Read what the other milestone meant from its plan, and keep
  both behaviours. Ask with `mem ask --for saiful` only when the two want
  opposite ones. Then run the tests, push and land again.
- `land: refused: ...`: the walk does not cover the code. Walk the steps it
  names, then land again.
- Red tests: fix them on the branch, push and land again.

After it landed, a line `land: kept <path>` names a worktree that still holds
files no commit has. Look at them with `git -C <path> status`, and say in your
last message what they are.

## Park

As SKILL.md §8 says. The claim stays, so no other run takes the milestone,
and other milestones go on.
