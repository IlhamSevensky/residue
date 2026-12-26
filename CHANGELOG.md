# Changelog

Developer changelog. The version only changes on production releases (merges
into `main` with a `vX.Y.Z` tag); work on `staging` is listed under Unreleased.

## Unreleased

### Added
- Workspace with `residue-core`, `residue-scan`, `residue-winsys` and `residue-cli`.
- Report model (schema version 1) with three evidence classes: proof, strong, weak.
  Only unprotected proof findings are preselected.
- Protected rules for the Windows folder, Program Files and profile roots, system
  folder names and system registry keys.
- Command-line parsing for uninstall strings, Run values and service paths,
  including quoted and unquoted paths with spaces, `msiexec` product codes and
  `rundll32`. Commands run through shells or scripts are never judged.
- Detectors for broken `Run`/`RunOnce` values, uninstall entries whose
  uninstaller and install folder are both gone, Windows Installer entries whose
  product is no longer registered, and services whose program is gone.
- Windows readers for the registry (64-bit and 32-bit views), services, Windows
  Installer and drive types.
- `residue scan` command with a summary and a JSON report.
