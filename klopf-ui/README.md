# Klopf UI: spec and designs

Everything a coding agent needs to rebuild Klopf's local web UI as a conversation.
Written on 11 December 2026 against Klopf 0.4.1.

> Done. U0 to U11 are built and in the releases; U6 was decided and built as well. U12, "Ask
> Klopf", is a preview on the branch `chatdev`. `SPEC-UI.md` is kept up to date with what was
> built. The screens, the pictures and the prompt below are as they were on that day: do not run
> the prompt again.

## What is in here

| Path | What it is | How to use it |
| --- | --- | --- |
| `SPEC-UI.md` | The build spec | The rules. Where a design and the spec differ, the spec wins |
| `screens/*.html` | The nine screens, each as one plain HTML file in its first state | Open in a browser. The look to match |
| `screens/all-states/*.html` | The same screens with every step shown at once, each under a line that names its state | To see what follows a button |
| `png/` and `png/all-states/` | Pictures of both, 1280 px wide | For a quick look and for comparing a build |
| `reference/portal.css` | The stylesheet, class-based, with all tokens | The start of `static/app.css` |
| `reference/components.html` | Every component once, built with those classes only, no inline style | How pages must be written under Klopf's CSP |
| `png/components.png` | A picture of that page | |
| `src/http/static/fonts/` (in the repository) | Bricolage Grotesque and JetBrains Mono, variable, with their OFL licences | Served from `/static/fonts`; `docs/assets/fonts` keeps the same files for the website |

## Read this before using the screens

- The files under `screens/` carry inline styles because they come from a design canvas.
  Klopf's Content-Security-Policy forbids inline styles. Take values from them, never
  markup with `style="…"`. `reference/portal.css` has the same values as classes.
- They are pictures of an interface, not an application: buttons do nothing.
- The data in them is made up. The flows are the ones Klopf 0.4.1 has, except where the
  spec says "new" or "U6".
- Five things in the designs are not to be built as drawn: the role under a name
  ("Your IT service"), the square avatar of "Home server", the reply "Ask someone first"
  in screen 04, the dashed "Demo" button in screen 06, and ticked boxes that cannot be
  unticked.
- In `all-states`, one label can read "after X / after Y": the same step name is used on
  two screens. Take the half that fits the screen.

## The screens

| File | Screen |
| --- | --- |
| `04-conversation` | A conversation with a provider, with a task to approve |
| `05-files-in-a-conversation` | Shared folders, reads that ask first, files in the stream |
| `06-link-with-someone-new` | Invite and PIN, both directions |
| `07-klopf-own-conversation` | The daily summary, a knock, a share that ends soon |
| `08-share-a-folder` | Sharing a folder in three questions |
| `09-contact-sheet` | Everything about one contact |
| `10-run-and-change` | A waiting call, and a change to a task |
| `11-locked-contact` | A locked contact, and unlocking in two steps |
| `12-first-start` | The first start |

The numbers continue those of the design canvas, where 1 to 3 were an earlier variant that
is not part of this basis.

## Prompt for the coding agent

```
Read SPEC.md, SPEC-STAGE2.md, SPEC-STAGE3.md, SPEC-TASKS.md, CHECKS.md and
klopf-ui/SPEC-UI.md with klopf-ui/README.md. Open the files under klopf-ui/screens
and klopf-ui/reference. Work on a branch `ui`. Build U0 to U5 in order, one commit
each. Before U0, check the points under "Verify first" and write the results into
the spec. No protocol change, no new permission, no inline style, no request that
leaves the computer. Tests first for: no `style=` in any page, every decision by a
plain form POST, escaping of names from other computers, and the order of the side
list. After each milestone: cargo fmt, clippy, test, a section in CHECKS.md, and
compare each built page with its picture under klopf-ui/png. Do not build U6: it
waits for my decision. Stop after U5 and wait.
```
