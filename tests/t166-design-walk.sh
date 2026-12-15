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

t_done
