# orchestrate in a parallel project

For a session whose `MEM_MILESTONE` is set, or whose goal names several
milestones: `workflow go` started it in a project that builds several at the same time. These rules
change the trunk, the pushes, the walk, the landing and the end. Everything else in
SKILL.md holds.

Look first for a landing that died: `mem log --limit 1000 | grep -F
' <milestone> at '`. When its newest line starts `landing`, run `workflow land`
before you build. It finishes a milestone that main has already.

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
- The installs here are copies of the main checkout's, and that checkout stays
  at the commit it had. Compare your lockfile with the one there (`git worktree
  list` names it first). When they differ, run the project's install here before
  the first test, and again after a rebase that changed the lockfile.
- Another milestone may hold a port, a device or a test account. Take one that
  is free, and never stop a process you did not start.

## Push each landed task

After each task lands on the trunk, and after each fix:

    git push origin cloud/<project>-<milestone>

Saiful's standing yes covers this push in a parallel project, and the push
hook lets only this branch through. Another machine carries on from it when
this one is gone. A tag, a release and a production deploy still ask.

## The walk turn

The milestones of this project share one staging and one trunk, so one at a
time rebases, tests, deploys, walks and lands. It holds the walk turn. With
every task landed on your branch, take it:

    workflow turn take

- `turn: yours`: go on below. The turn stays yours while your session lives,
  however long a fix in the middle of the walk takes.
- `turn: held by <machine> <run>`, exit 3: do the review (SKILL.md §5), its
  fixes and whatever else needs no staging. Then wait in the background. The
  wait ends when the turn is yours, or when its line says why nobody can tell
  whether the holder lives:

      while t=$(workflow turn take); [ $? = 3 ] && [ "$t" = "${t%;*}" ]; do sleep 120; done; echo "$t"

- The same line ending in `; <machine> is offline` or `; the hub cannot say
  ...`: take once more after ten minutes. When it still says so, no run may
  take that turn by itself. Note the turn's sha, from `git ls-remote origin
  refs/heads/turn/<project>`, and ask `mem ask --for saiful "<machine> holds
  the walk turn of <project> and does not answer: wait for it, or may I take
  the turn?"`. Only with his yes, free that very turn, then take it; the lease
  keeps one that changed hands since:

      WORKFLOW_ALLOW_PUSH=1 git push --force-with-lease=refs/heads/turn/<project>:<sha> origin :refs/heads/turn/<project>

Inside the turn, in this order:

1. Rebase on origin's main, and bring the submodules along:

       git fetch -q origin
       git rebase origin/main
       git submodule update --init

   Settle a conflict yourself, with the turn still yours: read what the other
   milestone meant from its plan, and keep both behaviours. Ask with `mem ask
   --for saiful` only when the two want opposite ones.
2. Renumber your new database migrations. When main now holds one with the
   number of yours, rename yours to the next free number, in order, and
   change each place that names it. When staging ran one under its old number,
   as after a park, rename its row in the migration tool's own table there too,
   before the deploy, or it runs twice. For Cloudflare D1: `UPDATE d1_migrations
   SET name = '<new file>' WHERE name = '<old file>'` on the staging database.
3. Test it. This pushes the rebased branch first. The turn keeps the sha that
   passed, and `workflow land` does not test that sha again:

       workflow turn verify

4. Deploy staging, when the project has one. It now serves main plus this
   milestone alone.
5. Walk (SKILL.md §6). Start the walker after `turn verify` returns: the guard
   refuses one beside a whole suite. The walk line names a sha of the rebased
   branch. Fix what it finds on the branch, push, deploy staging again and walk
   again as §6 says. After the last fix, run `workflow turn verify` once more.
6. Land, as below. That ends the turn.

Before you park, end a rebase that stands stopped on a conflict with `git rebase
--abort`, then give the turn up with `workflow turn give`. It pushes your
branch, rebased or not. A resumed run takes the turn again and starts from step
1.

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

   It rebases the branch on origin's main, runs the test command unless the
   turn verified that sha, pushes main as a fast-forward, ticks the milestone,
   gives up its claim and its turn, removes the worktree and starts the next
   ready milestone. Never push main, tick the roadmap or run `workflow go`
   yourself.

When it stops before the push, nothing reached main:

- `land: take the turn first: ...`: another run holds the turn, because yours
  was given up or your session was taken for dead. Take it, and start from
  its step 1.
- `ask: trunk moved: <files> conflict ...`: the turn is still yours. Start
  from its step 1.
- `land: refused: ...`: the walk does not cover the code. Walk the steps it
  names, then land again.
- Red tests: fix them on the branch, push and land again.

After it landed, a line `land: kept <path>` names a worktree that still holds
files no commit has. Look at them with `git -C <path> status`, and say in your
last message what they are.

## Park

As SKILL.md §8 says. The claim stays, so no other run takes the milestone,
and other milestones go on. A handoff that starts `parked:` frees the walk
turn too, if you did not give it up.
