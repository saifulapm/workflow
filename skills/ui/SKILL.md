---
name: ui
description: "Use when a UI project's look is designed or judged, or a screen is built: the design pair's method, a screen on UI SDK read from its installed docs, and the shot set a look review reads."
---

# ui

This skill holds the method and never one project's look. A project's look
lives on its wiki page `design` (`mem wiki design`), which the design pair
writes. Three parts: how the pair makes and judges, how a screen is built on
UI SDK, and how a shot set is captured.

A designer loads all of it. Whoever builds a screen reads §2 and the
project's design page. An implementer on a task with no screen does not load
this skill.

## 1. The design pair

Two `designer` subagents, one on Fable (`model: fable`) and one on Opus
(`model: opus`), get the same job and the same brief. A job is a design page,
a board or a screen artifact to make, or a milestone's shot set to judge.
The caller is the session that runs the grill or the orchestrator. It adds no
look opinion of its own, and Saiful is asked no look call.

Before you start the pair, say what the two run on. Each brief asks the
designer to begin its answer with one line, `model: <name and id>`, as its
own system prompt states them. Write the run line from those two answers,
never from the `model` you passed:

    mem log "design pair ran on: fable (<what Fable said>), opus (<what Opus said>)"

When either model does not start, or answers that it runs on the other one,
stop: one model never decides alone. Ask with `mem ask --for human` and park.

### Making

1. Fable drafts. It writes the page's markdown or the artifact's HTML in the
   scratch directory the brief names, and returns the path.
2. Opus critiques the draft: numbered changes, each with what to change and
   why. Log the count: `mem log "design critique: <n> changes asked for:
   <the gist>"`.
3. Fable revises once, against every change, and says which it took.
4. Opus reads the revision and lists the changes it still holds. Fable
   applies each of those as written, and nothing else.

The caller then stores the page (`mem wiki design --stdin`) or publishes the
artifact. The caller never edits the drafter's file: record its sha256
before the publish and publish that path unchanged. A refused publish goes
back to the drafter with the refusal.

### Judging

1. Each designer judges the same shot set alone, against the screen's
   artifact and the design page, or the design page alone when the plan
   reads `Artifacts: none`.
2. Each is sent the other's findings and answers what it keeps, drops and
   still holds.
3. The caller files one result: every finding both hold and every finding
   either still holds, each with `mem finding add --milestone <milestone>
   --step <screen> "<finding>"` and the shot as `--evidence`.
4. Fix each finding test-first where a test can hold the fix, close it with
   `mem finding close <id> --by <commit>`, capture the touched screens again,
   and have the pair look again at those.
5. A finding still open after two fix rounds is diagnosed (the diagnose
   skill), then parks the milestone.
6. The pass, only when `mem finding list --open` prints none for the
   milestone: `mem log "look reviewed <milestone> at <sha>"`, where `<sha>`
   is the HEAD the shots were taken from. A commit after it makes the line
   stale: capture and judge again.

A walker's taste notes go to the pair as input, not to Saiful and not to
ideas.

### What a designer judges

Hierarchy, spacing, alignment, density, type, colour, states, the first paint
against the settled screen, and anything that looks unfinished. The bar is a
product made by a large team with a design system: dense, quiet app screens,
not a landing page with a hero. No number passes or fails a screen; layout
shift and load time are evidence. A finding names the screen, what is wrong
and what right looks like. A designer may ask the caller for one more shot.

### The design page

The project's wiki page `design`, with these sections. `mem wiki lint` wants
a page under 8,000 bytes and a section under 2,000: past that, a section
keeps a short list on `design` and moves its detail to a page it links, such
as `design-patterns`.

- `Tokens`: colour roles, the spacing unit and the radius, with their
  `--ui-*` values when the project uses UI SDK's web.css.
- `Type`: families, the scale, weights.
- `Layout`: the shell, the grid, density, and the two widths, 390 and 1280 px.
- `Patterns`: each page kind, and each part UI SDK does not ship (a data
  table, a sidebar, a card, an empty state) and how it is built.
- `States`: loading, empty, error, focus, motion.
- `Loading`: what draws at first paint and what may arrive later, so nothing
  shifts or redraws.

The pair writes it from the spec's surfaces, the product's subject, and the
reference products the project names. A board comes with it: one artifact
that shows the tokens and the main patterns. No approval follows.

### Artifacts

Every screen of a UI milestone has its artifact before its build starts, and
the build follows it. An artifact Saiful made for a screen is the starting
point; the pair builds on it. The exception is a project whose screens
Saiful ruled are judged running: its plans read `Artifacts: none (#<ruling>)`,
no screen artifact is made, and the design pages stand in for them.

For a UI SDK project, an artifact draws with `@ui-sdk/web` on the design
page's tokens:

- The script is `https://cdn.jsdelivr.net/npm/@ui-sdk/web@<version>/browser/web.js`
  at an exact version at least two weeks old, which the Artifact tool
  requires. During the betas that is older than the product's pin.
- An artifact blocks outside stylesheets, so that version's
  `browser/web.css` is downloaded into the scratch directory and published as
  the artifact's own file, linked by a relative path.
- The drafter reads that version's docs from jsdelivr,
  `https://cdn.jsdelivr.net/npm/@ui-sdk/web@<version>/docs/llms.txt` and its
  component pages, not the installed ones.
- The page sets the design page's `--ui-*` values on `:root`, and writes one
  status line at its top that says whether every component it uses loaded
  (each tag defined with `customElements.get`).

A Shopify screen's artifact is plain markup and the project's CSS.

The caller publishes the file and saves its link:

    mem save --title "artifact: <screen>" "<what it shows>: <url>"

## 2. A screen on UI SDK

A Shopify project uses no UI SDK: a Shopify app uses Polaris, a Shopify
theme plain Tailwind. The rest of this part is for every other project.

**The installed docs are the list.** Never name a component from memory or
from a list in a page. Read, in the project:

- `node_modules/@ui-sdk/<framework>/docs/llms.txt`, the index, then
  `node_modules/@ui-sdk/<framework>/docs/components/<name>.md` for each part
  you use: its composition, props, state attributes and CSS variables.
- `node_modules/@ui-sdk/core/skills/ui-sdk/SKILL.md` and its `references/`,
  the vendor's skill.

Both match the installed version, so a component that ships later is found
the same way. The vendor's `npx skills add` line and its AGENTS.md note are
not used.

**One exact pin.** A project pins one exact `@ui-sdk` version for the core
and its adapter, with no range sign (`0.1.0-beta.17`, never `^`). A bump is a
task of its own. When pnpm refuses the pin for its age, list it in
`minimumReleaseAgeExclude`.

**Groundwork first.** A UI milestone's first task is groundwork: the pin, the
design page's tokens on `:root`, and the test setup with the vendor's jsdom
stubs and its strict flag, from the vendor skill's testing reference. Import
web.css as it is (`@import "@ui-sdk/core/web.css";`): it declares its own
`ui-sdk` layer, and an open dialog adds a reset to that same layer at run
time, so web.css imported into `layer(ui-sdk)` nests under the reset and the
dialog draws see-through with no backdrop.

**The agent test is each screen's first red test.** Every control has a
name, each control the screen needs is in the agent's snapshot, and one step
per control succeeds through the agent bridge. A destructive control carries
`data-agent-confirm`, and the agent's press on it is refused until the test
allows it. Read the vendor's agent-ready and testing references for the
calls. The bridge stays in tests and walks; shipping it is the project's
call.

**Parts UI SDK does not ship** are built as the design page's `Patterns`
says: plain markup and CSS, a composition of shipped parts, or a primitive
on the core behaviours. Never hand-roll a `role=` a shipped component covers,
never write a bare `<button>`, `<input>`, `<select>` or `<textarea>` where a
UI SDK part belongs, and never import `@ui-sdk/core/internal/*`.

**Colour and layout are checked in a real browser**, never in jsdom: text
contrast 4.5:1, control edges, focus rings and state fills 3:1.

**A web-components page paints as it stays.** Written as the docs show,
a server-sent page paints unstyled until its script runs, then shifts.
So the served HTML writes each part as it stands once its script has run:
its `data-slot`, role, first ARIA state and the ids its labels point at,
copied from the page's own DOM after upgrade. The page's stylesheet gives
each tag the display its script injects when it defines the tag (the
`ui-sdk-web-*` style in `<head>`, such as `display: contents` on
`ui-select-trigger`), inside `:where()` in the `ui-sdk` layer, since an
undefined tag is inline. The text of a `ui-select-value` is served so the
first paint shows it, and cleared in the same task just before the parts
are defined: the select keeps text it finds as the page's own and never
replaces it. An alert dialog's title is written when it opens, so the
closed dialog is named by its trigger, as React leaves it. The server never
sees the hash, so for a load whose hash names another state (a list's
`#page-3`) a script in the head marks such a load before the first paint,
and the parts that state redraws stay hidden at their height until the page
draws it. Two checks hold it: a test that starting the page changes no
attribute or text of the served HTML parsed inert, and a real browser with
every script held back 2 seconds, on every state its address can name, a
hash state included, where each screen's layout shift at 390 and 1280 px is
0 and no part paints a state the address does not name.

## 3. A shot set

The caller captures one shot set for both designers, on the code the walk
saw:

- each screen and state the plan's `Screens:` line names,
- at 390 and 1280 px,
- each as a first-paint shot and a settled shot,
- with the layout shift and the load timings the browser reports.

A milestone with two or more screens adds one move between two of them, shot
100 ms after the click and settled: a page visit that redraws everything is
what reads as reloading.

Capture it once, with `shots.js` in this skill's folder, on an isolated
playwright-cli browser, never Saiful's: two browsers at once are too many for
this machine, and both designers read the same files. Copy it to a scratch
directory outside the repo and replace `const job = JOB;` with the job:

    {"base": "<origin>", "out": "<folder>",
     "states": [{"screen", "state", "path", "click"?}],
     "move": {"name", "from", "click", "keep"}}

A state is the page at `path`, or the page once `click` (a Playwright
selector) is made on it settled, such as a row menu open. The move opens
`from`, marks the `keep` element (the header), makes the click and checks
the element after it. Then:

    playwright-cli -s=<session> open about:blank
    playwright-cli -s=<session> run-code --filename <scratch>/shots.js | sed -n '/^### Result/{n;p;}' > <out>/metrics.json

For each state at 390 and 1280 px it saves
`<screen>-<state>-<width>-first.png`, the first frame painted (a state's
click: the next frame), and `-settled.png` once the load, the network and
the fonts are done. The move saves `move-<name>-<width>-100ms.png` and
`-settled.png`. `metrics.json` holds each shot's layout shift and timings,
and for the move `kept`: false means the click loaded a new document or
redrew the header, which reads as reloading. Give the designers the folder,
each screen's artifact, if the plan has them, and the design page.
