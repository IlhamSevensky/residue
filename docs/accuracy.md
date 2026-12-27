# The accuracy check

Residue is right when it offers what a removed app left, and wrong when it offers what
someone still needs. A wrong claim weighs more: a leftover that isn't found only takes
space. This check holds both, on real Windows, for every change on `staging`.

`tests/accuracy/stories.ps1` has made-up apps that leave known things behind, and **traps**:
things that look the same and belong to an app that stays, to a portable program, to a person
or to Windows. Each story runs on a machine of its own, at the same time as the others:

| Story | What is uninstalled, and what is next to it |
|---|---|
| `alone` | Zephyrnote, which leaves 42 things of every kind |
| `shorter-name`, `longer-name`, `same-maker`, `all-neighbours` | The same, next to installed apps with a name or a maker that is alike |
| `portable-copy` | The same, while a portable copy of it goes on using its data |
| `common-word` | Orbit, whose name and `launcher.exe` many others have too |
| `common-word-portable`, `portable-other-maker`, `portable-same-maker` | The same, next to a portable program called Orbit |
| `short-name-goes`, `long-name-goes` | Zephyr next to Zephyr Tools, and the other way around |
| `nothing-goes` | Nothing. A scan may not offer anything of the app that is there |

Some also run with `recorded`: Residue recorded the setup.

Each story asks at five moments: while everything is installed, right after Residue
uninstalled the app (`review`), in a scan after that (`later`), in a scan after the ticked things went
(`cleaned`), and on a PC where Residue never saw the app (`first`).

## What fails

These hold for any change, and nothing can switch them off:

- A trap is offered as more than a possible leftover.
- Anything is offered that nobody planted, or while the app is still installed.
- A trap changes when everything ticked or likely is moved to Quarantine.
- Something doesn't come back the same.

Besides, every answer has to be the one in `tests/accuracy/expected`: `ticked`, `likely`,
`possible`, `view` (view only), `held` (protected) or `none` (not mentioned). So a leftover
that is found, or no longer found, is always a visible change.

## Changing a rule

1. Give every new rule or place at least one trap: the thing that looks the same and isn't
   a leftover.
2. Run CI on your branch. The run fails and lists each answer that changed.
3. When every change is meant, `sh tests/accuracy/accept.sh <CI run id>` writes the new
   answers. Look at each line in `git diff`, and say in the commit what got better and
   what got worse.

The scripts change the machine, so they only run on GitHub's.
