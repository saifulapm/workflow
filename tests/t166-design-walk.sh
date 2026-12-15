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
like "$mock" "resize to the Show path's viewport [(]1280 px wide when the plan names none[)]" \
	"dogfood: both shots take the Show path's viewport, 1280 px by default"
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
like "$(section skills/orchestrate/SKILL.md '^Spawn one `dogfooder`' '^Brief the walker')" "its .Polish:. line" \
	"orchestrate: the walker's brief carries the plan's Polish line"

t_done
