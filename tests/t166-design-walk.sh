#!/usr/bin/env bash
# A walk shows Saiful his mockup beside the built screen, and a plan with
# `Polish: yes` gets a polish pass he judges by number (d1-design).
source "$(dirname -- "$0")/lib.sh"
t_init

# One paragraph or section of a skill file, its lines joined by spaces.
section() { sed -n "/$2/,/$3/p" "$WF_ROOT/$1" | tr -s ' \n' ' '; }

# Behaviour 1: the mockup image, only for a plan with an `Artifacts:` line.
mock=$(section skills/dogfood/SKILL.md '^### Mockup images' '^### The polish pass')
like "$mock" '^### Mockup images This applies only when the brief gives the plan.s `Artifacts:` links\. A plan with no such line gets none of these steps\.' \
	"dogfood: the mockup image starts by saying it needs an Artifacts line"
like "$mock" "in Saiful's Chromium" "dogfood: the artifact is shot in Saiful's Chromium"
like "$mock" "resize to the Show path's viewport [(]1280 px wide when the plan names none[)], 800 px high unless it names a height" \
	"dogfood: both shots take the Show path's viewport, 1280 px by default"
like "$mock" "lay the artifact's frame over claude.ai's toolbar and popups.*position:fixed;inset:0;width:100vw;height:100vh;z-index:2147483647.*'#frame-content'.*shoot the viewport" \
	"dogfood: the mockup shot shows the artifact's frame only"
like "$mock" 'ffmpeg -y -i mockup\.png -i built\.png -filter_complex hstack=inputs=2 mockup-<n>\.png' \
	"dogfood: the two shots join mockup left with ffmpeg's hstack"
like "$mock" 'Two shots of 1280 by 800 give one image of 2560 by 800\.' "dogfood: the joined size is stated"
like "$mock" 'mem evidence add --task <milestone> --note "<link>: mockup left, built right" mockup-<n>\.png' \
	"dogfood: each image is filed as evidence"
like "$mock" 'says nothing about which side is better' "dogfood: the walker gives no verdict on the mockup"
like "$mock" 'no mockup image: <link>: <why>.*and go on: it fails no step and files no finding' \
	"dogfood: a link that cannot open is logged and the walk goes on"
like "$(section skills/orchestrate/SKILL.md '^Spawn one `dogfooder`' '^Brief the walker')" "the plan's .Artifacts:. links" \
	"orchestrate: the walker's brief carries the plan's Artifacts links"
like "$(section skills/orchestrate/SKILL.md '^The plan names no files' '^Then read the tree')" "build from the plan's words" \
	"orchestrate: the build still follows the plan's words"

# Behaviour 2: the polish pass, only on `Polish: yes` and after the Show path.
polish=$(section skills/dogfood/SKILL.md '^### The polish pass' '^## 4\.')
like "$polish" '^### The polish pass This runs only when the brief gives the plan.s line `Polish: yes`, and only after every step of the Show path passed\.' \
	"dogfood: the polish pass starts by saying it needs Polish: yes and a passed Show path"
like "$polish" '1\. Each screen of the Show path at 390 px and at 1440 px wide\.' "dogfood: polish step 1 is the two widths"
like "$polish" '2\. Each flow of the Show path with the keyboard only' "dogfood: polish step 2 is the keyboard"
like "$polish" '3\. Each screen loaded on a connection throttled to 3G with the cache off, with every layout shift recorded' \
	"dogfood: polish step 3 is 3G with every layout shift"
like "$polish" "Network.emulateNetworkConditions.*Network.setCacheDisabled|Network.setCacheDisabled.*Network.emulateNetworkConditions" \
	"dogfood: the throttle names the calls that slow the page and drop the cache"
like "$polish" "observe[(][{]type: 'layout-shift', buffered: true[}][)]" "dogfood: the layout shifts are read with a buffered observer"
like "$polish" '4\. Each finding filed with a before image.*mem finding add --milestone <slug> --step polish "polish: <what is wrong, and where>" --evidence before-<n>\.png' \
	"dogfood: polish step 4 files each finding with its before image"
like "$(section skills/orchestrate/SKILL.md '^Spawn one `dogfooder`' '^Brief the walker')" "and .Polish:. line" \
	"orchestrate: the walker's brief carries the plan's Polish line"

# Behaviour 3: one question numbers the polish findings, and the milestone
# lands without waiting on it.
verdict=$(tr -s ' \n' ' ' < "$WF_ROOT/skills/orchestrate/polish.md")
like "$verdict" 'send one question for the milestone, never one per finding\. Number the findings from 1' \
	"polish: one question numbers the findings from 1"
like "$verdict" 'mem ask --for saiful "<slug> polish' "polish: the question is Saiful's"
like "$verdict" '--attach "[$]d/before-1\.png"' "polish: the question attaches each before image"
like "$verdict" 'past 5 findings, attach the images of 1 to 5 and name each later finding.s id' \
	"polish: a question past five findings still goes as one"
like "$verdict" 'An answer of `1 3` means findings 1 and 3 are fixed in this milestone, .*each with an after image' \
	"polish: an accepted number is fixed with an after image"
like "$verdict" 'Every other one closes with `mem finding close <id> --by "not taken"`' \
	"polish: every finding not accepted closes as not taken"
like "$verdict" 'An answer of `none` closes them all as `not taken`.*with 4 findings the handoff reads `polish: 0 of 4`' \
	"polish: none closes all four and still counts"
like "$verdict" 'A pass that finds nothing asks nothing and logs `mem log "polish: 0 findings in <slug>"`' \
	"polish: a pass with no findings asks nothing"
like "$verdict" 'The milestone lands without the answer.*never wait on it' "polish: the milestone does not wait on the answer"
like "$verdict" 'at its start [(]§0[)] an answered polish question [(][^)]*[)] whose findings are still open makes the accepted ones its first task' \
	"polish: a late answer is the next milestone's first task"
like "$(section skills/orchestrate/SKILL.md '^Read the project.s flake lines' '^When the handoff')" \
	'polish:.*findings.*polish\.md' "orchestrate: the start reads a late polish answer through polish.md"
like "$(section skills/orchestrate/SKILL.md '^Fix each finding' '^## 7')" 'with the diagnose skill, but a .polish:. one: follow polish\.md' \
	"orchestrate: a polish finding waits on Saiful's verdict, not the fix loop"

# Behaviour 4: each polish milestone's handoff states its count, the
# project's total and, after two, the trial's end.
like "$verdict" 'handoff states its own count, `polish: <accepted> of <total>`: with 2 of 4 accepted it reads `polish: 2 of 4`' \
	"polish: the handoff states the milestone's count"
like "$verdict" '`polish so far: 5 of 9 in 2 milestones`' "polish: the handoff states the project's total"
like "$verdict" 'mem log "polish: <accepted> of <total> in <slug>"' "polish: each count is logged for the next total"
like "$verdict" 'Under half accepted, the handoff adds `polish trial: under half, remove`' \
	"polish: under half at two milestones says remove"
like "$verdict" 'at half or more, as at 5 of 9, it adds `polish trial: keep`' "polish: 5 of 9 says keep"
like "$(section skills/orchestrate/SKILL.md '^4\. `mem handoff --set' '^5\. `workflow go')" 'Polish: yes.*polish\.md' \
	"orchestrate: a polish milestone's handoff adds polish.md's lines"

# The review of d1-design: the trial's end, a late answer, a re-walk.
like "$verdict" 'The trial ends at 2 answered polish milestones\.' "polish: the trial verdict waits for two milestones"
like "$verdict" 'A milestone that closes an earlier milestone.s polish findings writes these lines too' \
	"polish: a late second answer still ends the trial"
like "$verdict" 'Once a pass has run, a re-walk.s brief leaves the `Polish:` line out' "polish: a re-walk asks no second question"
like "$verdict" 'a walk that failed before its pass gives the line to its re-walk' "polish: a failed first walk still gets its pass"
like "$verdict" 'mem questions.*mem show <id>' "polish: the start finds a late answer with mem questions"
like "$polish" 'Append a line to the progress file as each polish step ends' "dogfood: the polish pass keeps the walk log moving"
like "$mock" 'a Chromium that does not attach' "dogfood: a Chromium that will not attach is a link that cannot open"

t_done
