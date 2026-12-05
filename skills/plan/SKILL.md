---
name: plan
description: "Use when a spec is settled, or Saiful asks for a plan before building something that touches more than a couple of files: cut milestones, write their plans, get one approval."
---

# plan

One sitting writes the roadmap and every milestone's plan, and asks Saiful
once. Work in a scratch directory, never the checkout: `d=$(mktemp -d)`. In
a claude.ai cloud session, read `cloud.md` in this folder first: it changes
how you ask and how you end.

A plan is markdown for the agents that build the milestone. The
orchestrator cuts its checklist from it, and the reviewer reads the landed
work against it. Saiful reviews the roadmap, not the plans. When he wants
to see something, he makes a claude.ai artifact, and the plan links it.

In a monorepo, a new app or theme is a project of its own before anything
is written for it: `mem project add <dir>`, a worktree on a branch of its
own recorded with `mem project worktree`, and every command run from the
app's folder in that worktree, so its spec, decisions and roadmap land in
its project (README, "Two apps of one monorepo at once"). The root project
holds only work on the repo as a whole.

## 1. Read

Read the spec page the grill named, `spec` or `spec-<topic>`, one section at a
time (`mem wiki <page> --sections`, then `mem wiki <page>#<section>`), `verify` (in a project that runs in its Claude Project, its
`Cloud` section too: what a cloud session runs there), the decisions
(`mem search --kind ruling --limit 100`), the ideas filed for later
(`mem search --kind idea --limit 100`; each one this work covers is a
behaviour or an Out of scope line, since ideas are written and seldom read),
the artifacts Saiful made for this work (`mem search artifact`, and the links in
the spec), the lessons past runs left (`mem wiki lessons` and `mem --project
workflow wiki lessons`), which the acceptance lines and the review focus
answer, and the repo's entry points. When the work comes from an audit, a
review or an older list, `rg` each item it names in the code and record
what is already there with `mem decide`: a built item is no behaviour to
plan. Any fact the plan relies on, such as a
crate version, an API parameter or a limit, gets checked this session (`npx
ctx7@latest`, or measure it) and dated. Find the fast test command and note
how long the suite takes.

## 2. Settle the forks

A fork is an open choice that changes what gets built. A plan holds none.
Ask Saiful each fork the spec leaves open before you write a plan: in the
chat, as one numbered round with your recommended answer for each (the
grill skill's format), or, when he is not in the chat, with `mem ask --for
saiful "<question>" --option "<a>" --option "<b>" --recommend "<a>"`, which
the hub shows with a button per option. Record each answer with `mem decide
"<decision and why>" --by saiful`.

A mechanical call, one with a right answer, is yours. Make it and record it
with `mem decide --by agent`.

Done when every fork has a recorded answer.

## 3. The roadmap

Milestone one is the walking skeleton: every layer the product will have, in
its thinnest form, joined end to end, so the product opens. Every later
milestone is a vertical slice, one thing a user does from the screen down to
the store. Order them by what removes the biggest unknown next. A v1 has 3 to
8 milestones.

    # roadmap: shop

    - [ ] m1-skeleton The app opens in the admin
          Show: install on the dev store, open the app, the three nav items open empty pages
    - [ ] m2-orders Orders are created from the desk  [after: m1-skeleton]
          Show: open Orders, create one for a customer, see it in the list with its number

A slug is lowercase letters, digits and dashes. A milestone whose Show path
cannot be written is a layer, not a milestone. Fold it into the first
milestone that needs it.

## 4. A plan per milestone

Write `"$d/<slug>.md"` in this shape:

    # plan: m2-orders

    Goal: a shop owner creates an order from the desk and finds it by its number.
    Show: open Orders, create one for a customer, see it in the list with its number
    Spec: spec#orders, spec-orders#numbering
    Screens: Orders list (loaded, empty), New order
    Design: design#layout, design-patterns#orders
    Artifacts: [Orders list](https://claude.ai/artifact/<id>), [New order](https://claude.ai/artifact/<id>)

    ## Decisions
    - Order numbers count per shop from 1001. (saiful, #4KQ2M9TX)

    ## Behaviours

    ### 1. A new order shows first in the list, with its number
    The owner picks a customer and products, then saves. The list shows the
    order with its number, customer and total.
    Acceptance:
    - [ ] the first order of a new shop is number 1001
    - [ ] an order saved after another one is listed above it
    After: none

    ## Shared
    - Order: number, customer, lines, total, created.

    ## Out of scope
    - Refunds, which m4-refunds takes.

    ## Review focus
    - Saving twice while the first save is in flight makes one order, not two.

The rules:

1. Split by behaviour, never by file, layer or order of work. A behaviour is
   what someone can now do or see, a vertical slice the orchestrator turns
   into tasks. Use at most 5.
2. Each behaviour's heading is a sentence that is true or false once the
   milestone lands, in about 12 words.
3. Describe behaviour, not code. Name modules, records and interfaces by
   their domain names. File paths, line numbers and code go stale between
   the plan and the build, and the orchestrator reads the code itself.
4. Each acceptance line is an outcome someone can observe, with a literal
   value, so it becomes a failing test as written. A line with no value
   ("errors are handled", "works on mobile") gets one or goes.
5. `Decisions` lists the settled answers this milestone builds on, each with
   who took it and its id. `After` names the behaviours that land first. A
   fact you checked keeps its date.
6. `Artifacts` links each claude.ai artifact this milestone builds on, as
   `[what it shows](<url>)`. The hub shows the plan with that link, which is
   where Saiful opens it again. Write what the artifact settled into the
   behaviours in words, since the agents build from the plan. Leave the line
   out when there is none.
7. `Review focus` lists up to five inputs or states the spec implies and a
   person will meet, most likely first, each with what they would expect.
   Pin each with an acceptance line on the behaviour it belongs to. The
   orchestrator hands this list to the reviewer.
8. Write short sentences in the active voice. Quote Saiful's words; do not
   reword them.
9. In a project that runs in its Claude Project (its `verify` page has a
   `Cloud` section), say so in a line under `Show`: `Runs on: cloud`. A
   cloud session runs what verify's `Cloud` section says it can, Saiful's
   logged-in Chromium and the device's terminal through the `device` command
   (adb, podman, gh, cf and deploys, with the device's own logins), an
   Android emulator on the device, through `device amx`, and GitHub's
   runs, job summaries and workflow dispatches through `gh` and `workflow
   land`. What none of those reach (a phone or tablet in hand, a Mac for
   iOS, hardware, a login no device or environment holds) is a task for
   Saiful's hands: a question whose options are `done` and `hold`. The
   behaviour says what the thread asks him to do, and its acceptance what
   the thread checks after his `done`. His approval or choice is a question
   too: the behaviour says what the thread asks him, and its acceptance
   names the ruling his answer records. Write every acceptance line and the
   Show path's steps for a cloud session to check: a headless browser, a
   CLI or TUI in tmux, a local server. Each milestone carries its own
   device work, so production moves, and is walked, in the milestone that
   changed it.
10. Run each command the Show path and the acceptance lines name once, from
   a scratch copy in `$d`, before you store the plan, and drive the flow
   the Show path walks on today's product. A command that fails for any
   reason but the missing behaviour is wrong as written: dactyl m29's
   `node --test sdk/test` cannot run in Node 24, and palmshop m9's journey
   tapped cards that do not tap. Fix the line, and record what you ran.
   An acceptance line that already passes on the base names nothing to
   build: drop it, or rewrite the behaviour as what is still missing
   (workflow m2b-clean-commits' outbox log, on main since e31789d;
   m3-ask-not-park's `--blank`, on main since w9).
11. Each number a plan promises (a count, a share, a cost, a time)
   names where it was counted: the production query, log or file, and its date.
   A number read off the code is a guess. lareys-trendsi m21 promised D1
   reads "under half" from three catalog loads it counted in the code;
   production showed two per run. Measure such a number on production, or
   cut it, before you store the plan.
12. A UI milestone, one that adds or changes a screen, has two more lines
   beside `Artifacts`. `Screens:` names each screen with the states to judge
   in parentheses, `Design:` the design page sections it builds on, and
   `Artifacts` links one artifact per screen, in the `Screens:` order, each
   link's text starting with the screen's name: `[Orders list](<url>)`.
   Acceptance keeps the behaviour's literal values (labels, counts,
   amounts). The look gets no acceptance line: the design pair passes it.

**A UI milestone's design.** When the project has no `design` page, the
design pair writes it and its board before you plan the milestone, as the
grill skill's §8 says. Then, in the same sitting, the pair makes each
screen's artifact in the states its `Screens:` line names (§1 of the ui
skill). An artifact Saiful made for a screen (`mem search artifact`) is the
starting point: the pair builds on it, and the plan links his right after
the pair's, its text also starting with the screen's name: `[Orders
list](<url>), [Orders list, Saiful's](<his url>)`. A Shopify screen's artifact is plain markup and the project's CSS,
with no `@ui-sdk`. Save each link with `mem save --title "artifact:
<screen>" "<what it shows>: <url>"`. A plan missing a screen's artifact link is not stored: mem
refuses it. claude.ai publishes 200 artifacts a day, so a sitting that
would pass that plans fewer milestones. When Saiful ruled that a project's
screens are judged running, with no artifact drawn, the pair makes none: the
plan writes `Artifacts: none (#<ruling>)`, citing that ruling, and keeps its
`Screens:` line, and the build and the look review follow the design pages.

Store each plan as written. mem refuses one whose first line is not
`# plan: <slug>`.

    mem plan <slug> --stdin < "$d/<slug>.md"

Done when every milestone on the roadmap has a stored plan with a review
focus, every behaviour has an acceptance line with a literal value, and
every command a plan names has run once as written.

## 5. Store the roadmap and ask once

    mem roadmap --stdin < "$d/roadmap.md"
    mem roadmap --status draft

Saiful reviews the roadmap once. In the chat, show it as a numbered list of
each milestone's slug, title, Show path and what it waits on, and ask him to
approve it or say what to change. When he is not in the chat, ask through
the hub:

    mem ask --for saiful "Review the <name> roadmap" --options approve,changes --recommend approve

The hub's roadmap page answers that question with Approve or Request
changes, and opens each milestone's plan as text.

Apply each change he asks for, store the roadmap and the plans it touches
again, and ask again. Done when he approved.

## 6. Approve and start

    mem roadmap --status approved
    workflow go <project>

The hub's Approve sets the status itself. `workflow go` starts the first
milestone's orchestrator in its own amx pane. Each orchestrator starts the
next one when its milestone lands. Done when `workflow go` printed the
orchestrator's name, or Saiful said to wait.

When it refuses the folder or its branch, do what the refusal says: record
the folder, or give the project a worktree of its own. Never switch a
checkout's branch or check out `main` to get past it, and never offer
Saiful that as a choice: the branch is another project's trunk.
