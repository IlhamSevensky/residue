# Changelog

All notable changes to Residue. Entries are grouped as **Added**, **Changed**,
**Fixed**, **Removed** and **Security**, always compared with the last production
release. Work lands on `staging` under **Unreleased**. A release moves that list
under a new version, bumps the version, merges `staging` into `main` and tags the
commit `vX.Y.Z`. The version is not bumped for staging-only changes. See
[CONTRIBUTING.md](CONTRIBUTING.md).

## [Unreleased]

### Added
- Recording new apps on its own, if switched on in setup or in Settings: a small service
  (`residue-recorder`, new crates `residue-recorder` and `residue-watch`) that listens while
  a setup runs and leaves notes that Residue makes app records of. It has an account of its
  own with hardly any rights, one folder to write to and no way to the internet. The setup
  file now holds two programs and has a new ending; quiet installs take `--record-apps` and
  `--no-record-apps`. New optional record fields `installs[].automatic` and `unseen`. See
  `docs/install-recording.md`.
- The app and its setup speak English and Indonesian. English is the default; the choice is
  made in setup or in Settings and kept in `settings.json` (`language`). Reports, records and
  the command line stay in English. Texts live in a new crate, `residue-text`; see
  `docs/translating.md`. Each line of `whats-new.json` now has a text for each language.
- Residue's own setup, in its own look (see `docs/installing.md`). It installs to a folder
  that only administrators can change, in Program Files or in another folder or drive;
  FAT32, exFAT, network and removable drives are refused with the reason. A newer version
  replaces the old one in one step, and everything goes back when a step fails. The setup
  file is the program itself with an ending that says so. Quiet command lines for install,
  update and uninstall.
- A clean removal of Residue, from Installed apps or, for a portable one, from Settings:
  program, data, the administrators' folder and registry keys. When Quarantine isn't
  empty it asks first: restore everything, or delete it permanently.
- Looking for updates: release versions ask GitHub for the newest release at most once a
  day, which can be switched off, or with Check now. Installing starts only after Update,
  and only a file whose size and SHA-256 match is installed. Settings are kept in
  `settings.json`.
- Quarantine keeps every item through a power cut, a full drive or a record that another
  program holds, also in the middle of a restore: registry changes are on disk before a
  copy goes, and files that the record doesn't explain are never deleted. Record version 2
  (new state `restoring`, new fields `ended` and `wanted`; version 1 still works).
- Residue finishes the item at hand when it is closed or when Windows shuts down, and the
  next start says how many items are where. A restore that was interrupted can go on.
- Residue opens once for each person. A second start brings the window forward.
- "Save a copy" for a removal whose record can't be used. Removals made by a newer version
  can't be deleted by an older one.
- A message instead of a silent end when Windows has no memory left for a scan, when the
  graphics driver fails or when something breaks inside Residue. Reports about such errors
  hold no file names and stay on the PC (`reports` in the data folder).
- "What's new" in Settings, and for a new version before it is installed.
- The details of a folder show how much of it is cache, settings and sign-in data,
  personal files and other data (new optional report field `contents.inside`), with a
  choice to move only the cache. `residue remove --only-cache`.
- A list of more than 1,800 known apps and their folders, adapted from Winapp2 (CC BY-SA
  4.0). It names the app a folder came from, and makes it a "Likely leftover" when what
  shows that the app is installed is gone. Never preselected. New evidence kinds
  `known_app`, `known_app_gone` and `ran_before`.
- App sounds and firewall rules whose file or program is gone ("Safe to remove").
- Folders in Steam's libraries that no installed game uses, and Package Cache folders
  that no installed app needs ("Likely leftovers").
- Caches of developer tools (npm, Gradle, Cargo and others) in a group of their own at
  the end of the results, with their total size (new optional report field `group`,
  evidence kind `cache_of_tool`). Never selected by themselves.
- Apps installed with Scoop or Chocolatey count as installed.
- Components (`CLSID`), file types and Explorer menu entries under
  `HKLM\SOFTWARE\Classes` that start something in the folder of an app that is known to be
  removed ("Likely leftovers", coverage source `components_and_menus`).
- Names are compared by whole words, so an installed "Zephyr" no longer hides what
  "Zephyrnote" left. A leftover with a name like that of an installed app says so, is never
  selected and never "Safe to remove" (evidence kind `similar_name`). A folder whose name
  is an installed app's with more small letters after it ("Zephyrdata") is left out, and one
  with a longer name than the removed app's ("Orbit Networks") is at most a "Possible
  leftover".
- After an uninstall, more is listed when Windows itself shows whose it is ("Likely
  leftovers"): what names files in the app's own folder (compatibility settings, names
  Explorer remembers, event log sources, `SharedDLLs`, firewall rules, settings for
  everyone, the list for default apps) and what is named after its programs ("Open with",
  crash reports, `LocalDumps`, network tracing). A scan lists compatibility settings, event
  log sources and default apps whose files or settings are gone. New evidence kinds
  `points_to_app` and `named_after_program`; coverage sources `names_of_programs` and
  `default_apps`.
- After an uninstall, file extensions that only the removed app opened are listed, all in one
  line ("Likely leftovers"). An extension that another app opens too, or that holds anything
  else, is left out.
- A folder that was recorded, but has neither the app's nor its maker's name, is a "Possible
  leftover": other tools can use it as well.
- The copy that an uninstaller makes of itself in the folder for temporary files no longer
  counts as a portable app of the same maker.
- What a scan can only show, because only the review after an uninstall can be sure of it,
  says so. A file extension that the uninstaller emptied says that.
- What a recording saw a setup make is asked who uses it now, by the same rules as
  everything else. A folder in the data of another app, such as a plugin, and what is in the
  maker's folder are then "Possible leftovers" instead of protected.
- After an uninstall, folders with the app's name in Common Files, in the folder for
  temporary files and in the user's own folder (`.app`) are listed too.
- An app with a similar name no longer hides what a removed app left when it can't be what
  uses it. When it may, the leftover is "Possible" and says why.
- Settings lists the folders Residue remembers for each app, and can forget them.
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
- Shortcut detector: Start menu, desktop and Startup folder shortcuts (current
  user and all users) whose target is gone, or whose Windows Installer product is
  no longer registered. Folder links and junctions are not followed.
- Scheduled task detector: tasks whose every action starts a program that is
  gone. Tasks with actions that can't be checked are left out; tasks under
  `\Microsoft` are shown but protected.
- App Paths entries and SharedDLLs counters that point to files that are gone.
  SharedDLLs counters for files in the Windows folder are shown but protected.
- App record format, version 1 (see `docs/app-record.md`): what belongs to one app,
  shared by uninstalling an app and recording an installation.
- Uninstalling one app (see `docs/uninstalling.md`): the Apps screen lists classic, Windows
  Installer, Store, Steam and Epic apps with search and sorting. Residue records what
  belongs to an app, runs its own uninstaller, follows the processes it hands over to,
  and shows what is left for Quarantine. The installed apps list decides whether the app
  is gone. Pending restarts and uninstalls that end while Residue is closed are picked up
  at the next start. Apps without a working uninstaller can go to Quarantine.
- An app that is installed in more than one way counts as uninstalled only when all of
  them are gone. Small Store packages that classic installers add for their Explorer menu
  are treated as a part of the app.
- The empty folder an uninstalled app's folder was in (`Program Files\<maker>`) is
  offered too, and restoring an empty folder works when the folder exists again.
- From the test with popular apps: another app that the same setup installed keeps its
  line, services, tasks and folders while it is installed; what starts a program in a
  folder that stays, stays too; link types such as `mailto` and Squirrel's temporary
  folder are nobody's leftovers; the setup file that a recording names no longer holds
  the app's folders back, and without a recording the reason names the file in Downloads;
  data named after the program, settings made by the uninstaller and the 32-bit half of a
  settings key are listed; items that can't be removed are marked "View only" (new
  optional report field `view_only`), and `residue remove` passes over them.
- An empty Start menu folder can be removed. It is only selected when the app whose
  shortcuts were in it was just uninstalled.
- A scheduled task whose owner Residue couldn't set again is no longer moved, and one that
  was moved before can be restored. Such a task, and a service or task with a saved
  password, is listed under "View only" and never selected. A restored settings key belongs to the user
  or to Windows again, at every level, when Residue runs as administrator.
- The reason an item is protected names what holds it: the app, another app of the same
  maker, or the service, task, shortcut or program.
- Settings for all users that an uninstalled app left are listed without a recording too
  (view only). A Store package whose app was deleted by hand no longer hides the app's
  empty Start menu folder.
- In that review only, an app's settings key under `HKCU\Software` and folders one level
  deeper (`AppData\<maker>\<app>`) can be moved to Quarantine. Neither is preselected.
- `residue apps`, `uninstall` and `leftovers` commands, and `remove --app`.
- Install recording (see `docs/install-recording.md`): Residue can write down which
  files and settings an installer creates. It runs only when started, asks once for
  administrator permission to see which program makes what, and also works without.
  Updates, two apps from one setup, other programs working at the same time and a
  restart in the middle are told apart. Records can be viewed and deleted, and stay
  on the PC. App records have new optional fields `unconfirmed`, `installs` and
  `programs`.
- Scans use recordings: what a recorded app made is never shown as a leftover while
  the app is installed, and is a "Likely leftover" with the reason once it is gone.
  A recording alone never makes anything "Safe to remove". New evidence kinds
  `created_during_install`, `linked_during_install` and `appeared_during_install`.
- `residue record`, `recordings` and `forget` commands.
- Removal with undo (see `docs/removal-and-quarantine.md`): selected items move to Quarantine and
  can be restored one by one or all at once. The undo record is written before an
  item is touched, every item is checked again right before it moves, and an
  interrupted removal is reported and can be undone. Record format version 1.
- Quarantine screen: sizes, restore, a reminder after 30 days, and permanent deletion
  behind a one-second hold. Residue never deletes by itself.
- Selecting on the Results screen: safe items start selected, folders can be
  selected after their details were viewed, and items can be ignored
  (`ignored.json`, format version 1).
- Items outside the user's own account go through a short-lived administrator helper
  and an administrators-only quarantine whose records are sealed in `HKLM`.
- `residue remove`, `quarantine`, `restore` and `delete` commands.
- Running programs, and portable programs the user started before, now count as
  owners of their folders. The last change of a folder is found at any depth, and
  the report has what is inside it (new optional field `contents`).
- Weak findings ("Possible leftovers"), never preselected: folders in Program Files,
  ProgramData and AppData that no installed app, service, task, shortcut or
  startup entry uses; data of Store apps that are no longer installed; and keys
  under HKCU\Software that no app or publisher name claims. Junctions, links and
  cloud placeholders are skipped. Folder findings carry their size.
- "Open with" entries (`Software\Classes\Applications`) whose every command
  starts a program that is gone.
- File types the current user's apps registered (`HKCU\Software\Classes`) whose
  every command starts a program that is gone ("Likely leftovers", since a file type
  can be shared), and font entries whose font file is gone.
- Owner history: each scan remembers which installed app used which folder, in
  `history.json` in Residue's own data folder (format version 1, stays on the
  PC). When that app is later uninstalled and the folder stays, the folder is
  shown as "Likely leftovers" (`strong`) with the app's name, instead of a weak hint.
- Every source is read once per scan and shared by all detectors.
- Windows readers for the registry (64-bit and 32-bit views), services, Windows
  Installer and drive types.
- `residue scan` command with a summary and a JSON report. Protected findings are
  labelled Protected with the reason, and not counted as safe to remove.
- From the first test with real apps on cloud Windows: a Start menu shortcut is
  named after its Start menu folder (WinMerge's "User's Guide" belongs to
  WinMerge); an Installed apps entry that is itself a leftover no longer hides
  that app's other leftovers in the same scan; empty Start menu folders are
  found (new evidence kind `empty_folder`); folders that environment variables
  such as PATH point to, and data folders of developer tools on PATH (Android
  SDK, Azure Functions tools, Chocolatey, NuGet, pipx, kind), count as in use.
- From the test with popular apps: folders of shared runtimes and SDKs (GTK,
  babl, GEGL, fontconfig, GSettings, Branch) are shown as protected, whatever
  their version number; a data folder named after something else also counts as
  in use while its app is installed or an environment variable names it (Epic's
  `UnrealEngineLauncher`, Android SDK with `ANDROID_HOME`, Azure Functions tools
  with Visual Studio); the scan's progress now moves while folders are checked
  instead of standing at 55%.
- Plainer wording throughout the app and the command line, closer to how
  Windows words things: "Show details", "0 bytes", short item explanations.
- Tuned against real scans: App Paths is read once (it is shared between
  the 64-bit and 32-bit registry, so it was counted twice); Steam's and the Epic
  Games Launcher's installed games and the program names in installed apps'
  folders now count as owners of data folders; shared components (CEF, Unity,
  Unreal Engine, crash reporters, updaters, anti-cheat) and parts of Windows are
  shown as protected; folders changed in the last 30 days are marked; names that
  start with another app's name join its card; possible leftovers under 1 MB
  are folded apart. New evidence kind `recently_changed` in the report.
- Program names that say nothing (`setup.exe`, `unins000.exe`, `update.exe`)
  are named after their folder, and a dotted name such as
  `OneDrive.Sync.Service` joins its app's card when that app has one.
- The Residue app (Slint): a Scan screen with the big scan
  button and "Run as administrator", a progress ring with what is being read, and
  a Results screen grouped by label (Safe to remove, Likely leftovers, Possible
  leftovers, Protected; the last two start folded), one card per app and label with the items
  behind it and what they take up, a note that this version only looks, and a
  "Scroll for more" hint. The Results screen fits the window: two columns on a
  wide window (up to four on a very wide one), one on a narrow one, long paths
  wrap, and the window can be made as small as 720 x 560. Export report asks where to save the JSON
  (Windows' Save As, starting in the reports folder) and shows the file in File
  Explorer. Mica on Windows 11 22H2 and later, the Windows light or dark theme, Windows 11 style
  card hover, and no animations when Windows turns them off. Settings shows the
  version, the data folder and the Slint attribution.
- App icon: the scan ring. Staging builds carry an amber "S" badge.
- Branch and release rules (CONTRIBUTING.md), a Release workflow that tags and
  publishes the setup file and the portable program, a daily `cargo audit` check, and `whats-new.json` for
  the in-app "What's new".
- Staging and production builds are told apart: staging builds are named
  "Residue Staging", show `-staging+<commit>` in their
  version and keep their data in `%LOCALAPPDATA%\Residue Staging`. Reports have a
  new `channel` field (`staging` or `prod`).
- The Review button moves to a bar under the list once it has scrolled out of view,
  and a total under 1 MB is shown in KB.

### Fixed
- "Save a copy" starts in Documents and refuses Residue's own folders, which go when Residue
  is removed. Removing Residue now deletes only what Residue made there; anything else stays,
  and the last page says where.
- Setup, an update and an uninstall close a Residue that is open. They also closed a window
  that the window library keeps for itself, and then the program ran on without a window.
- When a folder is left alone because an app has a file in it open, the reason names that
  app again.
- The language box in setup can be read when Windows uses its light theme.
- While Residue reads the folders of an app you want to uninstall, the button says
  "Checking…" with a turning ring instead of only being grey, also after "Check again".
  When reading breaks off, the dialog closes and says so instead of waiting forever.
- The other places that waited silently now show it in the same way. In Quarantine the
  button that was pressed says "Restoring…", "Deleting…" or "Copying…" and the others are
  grey until it is done. "Stop waiting" says "Stopping…", and Cancel in setup says
  "Finishing…" once it is too late to cancel, with the reason beside it. In the side bar a
  ring turns on the open tab and the tabs that can't be opened yet are grey; Settings stays
  open to use. Screen readers hear what is going on too.
- Windows' own kinds of things, such as `HKLM\SOFTWARE\Classes\DVD`, are no longer offered
  as an app's file type when that app was the only one with an entry in it (found with VLC).
- A folder that another installed app uses too, such as Thunderbird's with Betterbird, is no
  longer a leftover of the app that was removed. A folder that is open in a program, or was
  written to after its app was last seen, is at most a "Possible leftover" and says why.
- When a restore is refused because something new is in the old place, "Save a copy" gives
  the old files back next to it.
- The settings keys of installed Electron apps, and folders of MKVToolNix, Pidgin and
  TortoiseSVN, are no longer listed while the app is installed.
- "Open with" entries for everyone were listed twice, once as 32-bit.
- A folder in Steam's library whose name begins like that of an installed game is listed.

### Performance
- A scan takes about half the time: scheduled tasks, shortcuts and Store packages are read
  side by side, large folders are read by several workers, and files aren't opened for what
  their folder's listing already says. Moving a large folder profits as well.
- Registry entries that are moved or restored together share a record on disk, which takes a
  fraction of the time. What is written before an item is touched hasn't changed.
- Only the parts of Slint that Residue uses are built in.
- `scan_times` (an example of `residue-removal`) shows what a scan spends its time on.

### Security
- As administrator, Residue works in the person's own folders and settings only with the
  rights that the person's programs have, so a link that another program puts there can't
  lead it anywhere else (`account::with_usual_rights`). Moving goes from handle to handle,
  and parents of a restored item are made one at a time and never through a link.
- The program holds its own file while Windows asks for administrator permission, also for
  the recorder.
- Paths with a stream, a wildcard, or a dot or space at the end of a part are refused:
  Windows reads them as another path than the one that was checked.
- Folders in an uninstall command come from Windows before the environment.
- A portable Residue with a stray OpenGL library next to it draws without OpenGL.
- The feed address for update tests, which only staging builds take, has to be this PC.
- Workflows name actions by commit, and the job that publishes a release runs no build.
- What starts a program of an installed app is protected, whatever the record of an
  uninstalled app says: any program of the person can write such a record.
- A release comes with the license texts of everything in it (`third-party-licenses.txt`).
- A registry key is moved, saved and restored through one open handle and never through a
  link, however quickly another program changes it. Nobody but administrators can change a
  restored key until it is whole.
- The recording service keeps no more than fits: programs, things of one installation,
  waiting reports and notes all have a limit (`docs/install-recording.md`). A renamed folder
  with letters that change their length in lower case no longer ends it.
- What a variable in a path stands for is asked from Windows. A path with a variable that
  a program changed isn't judged.
- A key for everyone that names files of Windows as well can only be viewed, and lists that
  drivers and apps share are nobody's own.
- Settings for everyone in a maker's key stay when another installed app of the maker keeps
  something in it, whatever a recording says.
- Crash reports go to Quarantine from the person's own folder only.
- The `.reg` file next to a moved key leaves out names with a line break.
