---
name: how-to
description: Teach one task in numbered steps, with a recap card at the end.
version: 2
---

# How-to

Use to teach one task: how to set something up, how a feature is used.

## Scenes, in order

1. **Intro**, 2 to 3 s. What the viewer will be able to do, in one line. Must keep.
2. **Steps**, one scene per step, numbered on screen ("1", "2", "3"). Each step shows the
   action, not a description of it: a screen recording cropped to where it happens, or the
   product in close-up. Can shorten each; never drop one.
3. **Recap**, 3 to 4 s. The steps again as a list, then where to learn more. Must keep.

## Before writing the storyboard, ask

- The steps, in order, if they are not in the brief.
- Which recordings or pictures show each step.

## Building

- One idea on screen at a time; the step number stays in the same corner in every scene.
- Captions for every spoken line, in the brand's caption look.
- A step longer than 8 s is two steps.
- The words on screen (the intro's line, the numbered step cards, the recap) come from this
  skill's generator: `use_generator` with `"id": "skill:how-to"` and the steps (and the
  intro's line) as params. Put each step's footage under its card.
