# The polish verdict

Read this when the plan holds the line `Polish: yes` and its walk ran the
dogfood skill's polish pass, or when your milestone starts with a polish
answer an earlier milestone left. A polish finding is a `mem finding`
whose text starts `polish:`. Saiful judges each one; no agent does.

## The question

Once the walk's polish pass is done, send one question for the milestone,
never one per finding. Number the findings from 1 in the order the walker
filed them, and attach each before image (`mem evidence cat <finding id> >
"$d/before-<n>.png"`):

    mem ask --for saiful "<slug> polish, nothing waits on this: <n> findings. 1 #<id> <text>. 2 #<id> <text>. ... Answer with the numbers you accept, such as 1 3, or none." --attach "$d/before-1.png" --attach "$d/before-2.png"

A question carries at most 5 files: past 5 findings, attach the images of
1 to 5 and name each later finding's id, whose image the hub's evidence
page shows. Once a pass has run, a re-walk's brief leaves the `Polish:`
line out, so a milestone asks one question; a walk that failed before its
pass gives the line to its re-walk. A pass that finds nothing asks nothing and logs `mem log
"polish: 0 findings in <slug>"`.

## The answer

An answer of `1 3` means findings 1 and 3 are fixed in this milestone,
each test-first like any finding, each with an after image of the same
region filed with `mem evidence add --task <slug> --note "polish <n>
after" after-<n>.png`, and closed with `mem finding close <id> --by
<commit>`. Every other one closes with `mem finding close <id> --by "not
taken"`. An answer of `none` closes them all as `not taken`, and they still
count: with 4 findings the handoff reads `polish: 0 of 4`. Then log
`mem log "polish: <accepted> of <total> in <slug>"`, the line every later
count reads.

The milestone lands without the answer: build, review and land as the
skill says, and never wait on it. An answer in before §7 is this
milestone's. An answer that comes after the landing
is the next milestone's: at its start (§0) an answered polish question
(`mem questions`; `mem show <id>` gives its full text, each number with
its finding id) whose findings are still open makes the accepted ones its first task,
built and closed as above, and the rest close as `not taken`, with the
log line naming the milestone that asked.

## The handoff

A `Polish: yes` milestone's handoff states its own count, `polish:
<accepted> of <total>`: with 2 of 4 accepted it reads `polish: 2 of 4`,
and with the answer still open `polish: answer #<id> open, <total>
findings`. Then the project's total over its polish milestones, from the
latest count line of each slug, counting only the answered ones and a `0
findings` line as 0 of 0: `polish so far: 5 of 9 in 2 milestones`.

    mem log --limit 1000 | grep -E '  polish: [0-9]+ (of|findings)'

The trial ends at 2 answered polish milestones. Under half accepted, the
handoff adds `polish trial: under half, remove`; at half or more, as at 5
of 9, it adds `polish trial: keep`; 0 of 0 is under half. A milestone
that closes an earlier milestone's polish findings writes these lines too,
so a late second answer still ends the trial.
