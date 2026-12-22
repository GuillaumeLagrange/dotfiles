---
name: spec-desk
description: >-
  Layout and rules of Guillaume's local spec folders (`<session>/specs/<slug>/`
  with desk.md, spec.md, notes.md, diagrams/). Use whenever working on a spec
  draft with him, creating or reorganising a spec folder, answering his notes
  in desk.md, or preparing a Linear handoff from one. Complements the
  repository's write-spec skill, which defines the spec format itself.
---

# Spec desk

A spec in progress lives in `~/codspeed/sessions/<session>/specs/<slug>/`, outside git. Guillaume
opens it from nvim by title (`<leader>fd`), so the folder name and the title matter, not the COD id.

```
specs/<slug>/              slug: a few words of the title, kebab-case
  desk.md                  open decisions and hard parts only; what Guillaume reads and writes
  spec.md                  the spec in its handoff shape (write-spec's format)
  notes.md                 everything else: decided, verified in code, research, format gaps
  diagrams/<name>.after.json  a projection's extraction; nvim redraws <name>.png on save
  diagrams/<name>.before.json the other side, when the projection shows a change
  linear-*.md              snapshots of the Linear description and documents, to diff the handoff
```

## spec.md

Starts with front matter, which the handoff strips:

```
---
title: <the Linear issue title>
issue: COD-1234
---
```

The body is the Linear description to be. Mermaid stays in fenced blocks (nvim renders them inline);
projections are PNGs in `diagrams/`, linked with a relative path until the handoff uploads them.

Linear writes mentions as tags (`<issue id="…" label="COD-123" href="…" />`, `<pull-request …/>`).
Write them as links in the local files (`[COD-123](https://linear.app/codspeed/issue/COD-123)`, the
issue URL without its slug, which nvim would wrap as long text even though it hides it; a PR keeps
its `label` and `href`), converting them when pulling from Linear; keep the tags only in the
`linear-*.md` snapshots.

A projection's JSON starts with `"protocolVersion": 0` and a `schema` (`architecture/v0`, `graph/v0`,
`dag/v0`, `database/v0`, `api/v0`…), whose name is the renderer nvim draws it with. Draw it by hand with
write-spec's `scripts/save-projection.sh <renderer> <name>.cmp.json <name>.after.json [<name>.before.json]`,
then `projections show --from <name>.cmp.json --png <name>.png`, when Guillaume's nvim is not the one
saving it.

## desk.md

Only what needs Guillaume. Each item is a `##` card, nothing else at that level:

```
## ❓ <the decision, as a question>
<why it is hard, one or two lines>
- **A:** <option>: <cost in a few words>
- **B:** <option>: <cost in a few words>
Leaning: <option>, <one-line reason>
<diagram, when one makes the choice clearer: a mermaid block or an image link>

## ⚠️ <a hard part: a risk or constraint nobody owns yet>
<one or two lines, and the question it raises>
```

- `❓` and `⚠️` open the heading: the picker counts them.
- No preamble, no summaries, no "verified" lists, no history of how a question evolved.
- When a card is answered, remove it from desk.md: the outcome goes to notes.md (Decided, with who and
  where) and to spec.md (Decided, Alternatives considered, or the section it changes).
- Guillaume answers under a card or in `<!-- … -->` notes; read the file's diff since your last
  round before replying, and act on every answer.

## notes.md

Free-form working memory, sectioned by `##`: Decided, Verified in the code, Format gaps, Research,
Open threads. Long findings go here, never in desk.md. Keep it current; drop what became false.

## Linear

Push and pull only when Guillaume asks. The handoff is spec.md without its front matter, its local
image links replaced by uploads (write-spec's rules apply). Refresh `linear-snapshot.md` after each
push.

While desk.md holds cards, the handoff opens with a `## 🚧 WIP: open points` section, before the
summary: one bullet per card, its question and options in a line or two, then a `---` line (without
it, Linear merges these bullets into the summary's list). It marks the spec as work
in progress; once desk.md is empty, the push leaves it out and the spec is ready for review. The
section lives only in the handoff, never in spec.md.
