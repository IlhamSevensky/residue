# Security

Residue moves files, registry entries, services and scheduled tasks, and can do so as
administrator. Security problems are taken seriously, also in this alpha.

## Reporting a problem

Please don't open a public issue. Use GitHub's private form instead:
**[Report a vulnerability](https://github.com/IlhamSevensky/residue/security/advisories/new)**.
Only the maintainer can read it.

What helps: the version (shown in **Settings**), your Windows version, what an attacker
could do, and the steps to repeat it. Please leave out personal data such as a full scan
report.

Residue is a one-person project, so there is no promised response time. You are told
when the problem is confirmed and when a fix is out, and credited if you want to be.

## What counts

- Getting Residue or its administrator helper to change something the person didn't agree to
- Getting around the protected rules, the allow-list or the check right before a removal
- Changing a Quarantine record so that a restore writes somewhere else
- Starting another program through an uninstall command or a file path
- Getting the recording service to write where not every program may, outside its folder, to reach the internet or to do
  anything but listen, or getting Residue to trust more in its notes than names

A wrong label is not a security problem, but please
[report it](https://github.com/IlhamSevensky/residue/issues/new/choose) too.

## Supported versions

There is no release yet. Fixes go into the newest test build from `staging`.
Dependencies are checked against the RustSec advisory database whenever they change.

How the safeguards work: [Removal and Quarantine](docs/removal-and-quarantine.md) and
[Automatic recording](docs/install-recording.md#automatic-recording).
