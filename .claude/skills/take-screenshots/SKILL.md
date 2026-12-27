---
name: take-screenshots
description: Takes pictures of every Residue screen in English and Indonesian, dark or light, without Windows. Use it after a change to a .slint file or a text, for the pictures in a pull request, and to check that a longer text still fits.
---

# Take pictures of the app

The preview goes through the app by itself, with made-up apps, and saves what it shows.
It works on Linux and macOS; on Linux without a screen it needs `xvfb-run`.

```sh
sh .claude/skills/take-screenshots/take.sh /tmp/pictures          # dark
sh .claude/skills/take-screenshots/take.sh /tmp/pictures light
```

About a minute after the build, `/tmp/pictures/en` and `/tmp/pictures/id` hold one picture
for each screen: `home`, `results`, `details-1`, `review`, `quarantine`, `apps`, `record`,
`settings`, `setup-install` and so on. The ones that begin with `switched-` were taken after
the language was changed with the app open.

1. Open the pictures that your change touches, in both languages. Look for texts that are
   cut off or overlap, a button that moved out of its row, English in the Indonesian
   pictures, and numbers or dates in the wrong form.
2. A screen that has no picture yet gets a step in `crates/app/src/tour.rs`. What it needs
   can come from the made-up data (`desk.rs`, `apps/fake.rs`, `tape.rs`, `own.rs`) or from
   a `RESIDUE_PREVIEW_…` variable.

What these pictures can't show: Segoe's icons and letters (other fonts take their place,
usually a little wider), Mica and Acrylic, and Windows' own dialogs. For those, use the CI
build on Windows, and say in the pull request which kind of picture it is.
