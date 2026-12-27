## Cloud test of residue 0.0.0-staging+d0ec3ce

116 passed, 0 failed

| | Check | Detail |
|---|---|---|
| note | This machine came with 7-Zip 26.06 (x64); it was removed first |  |
| note | Chocolatey's record of 7zip.install was removed first |  |
| pass | Installed 7-Zip 26.06 (its own .exe installer, all users) | 7-Zip 26.06 (x64) |
| pass | Installed VLC media player 3.0.24 (NSIS, all users) | VLC media player |
| pass | Installed KeePassXC 2.8.0 (MSI (Windows Installer), all users) | KeePassXC |
| pass | Installed WinMerge 2.16.60 (Inno Setup, all users) | WinMerge x64 |
| pass | Installed Notepad++ 8.9.8.1 (NSIS, all users) | Notepad++ (64-bit x64) |
| pass | While installed, nothing of 7-Zip is offered |  |
| pass | While installed, nothing of VLC media player is offered |  |
| pass | While installed, nothing of KeePassXC is offered |  |
| pass | While installed, nothing of WinMerge is offered |  |
| pass | While installed, nothing of Notepad++ is offered |  |
| pass | No personal folder is offered (all installed) |  |
| pass | 7-Zip was uninstalled with its own uninstaller |  |
| pass | VLC media player was uninstalled with its own uninstaller |  |
| pass | KeePassXC was uninstalled with its own uninstaller |  |
| pass | WinMerge's program folder was deleted by hand |  |
| pass | 7-Zip: every folder it left is found (first scan ever) |  |
| pass | VLC media player: every folder it left is found (first scan ever) | weak: C:\Users\runneradmin\AppData\Roaming\vlc; weak: C:\Program Files\VideoLAN |
| pass | KeePassXC: every folder it left is found (first scan ever) | weak: C:\Users\runneradmin\AppData\Roaming\KeePassXC |
| pass | WinMerge: every folder it left is found (first scan ever) | proof: HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\WinMerge_is1; proof: C:\ProgramData\Microsoft\Windows\Start Menu\Programs\WinMerge\User's Guide.lnk; proof: C:\ProgramData\Microsoft\Windows\Start Menu\Programs\WinMerge\WinMerge.lnk; proof: HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\WinMerge.exe; proof: HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\WinMergeU.exe; strong: HKLM\SOFTWARE\WOW6432Node\Classes\CLSID\{AA6F8426-159F-418E-9FE3-EFB0C46C3DBF} (32-bit) |
| pass | Notepad++, still installed, is not offered (first scan ever) |  |
| pass | No personal folder is offered (first scan ever) |  |
| pass | 7-Zip: every folder it left is found (scanned before) |  |
| pass | VLC media player: every folder it left is found (scanned before) | strong: C:\Program Files\VideoLAN; strong: C:\Users\runneradmin\AppData\Roaming\vlc |
| pass | KeePassXC: every folder it left is found (scanned before) | strong: C:\Users\runneradmin\AppData\Roaming\KeePassXC |
| pass | WinMerge: every folder it left is found (scanned before) | proof: HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\WinMerge_is1; proof: C:\ProgramData\Microsoft\Windows\Start Menu\Programs\WinMerge\User's Guide.lnk; proof: C:\ProgramData\Microsoft\Windows\Start Menu\Programs\WinMerge\WinMerge.lnk; proof: HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\WinMerge.exe; proof: HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\WinMergeU.exe; strong: HKLM\SOFTWARE\WOW6432Node\Classes\CLSID\{AA6F8426-159F-418E-9FE3-EFB0C46C3DBF} (32-bit) |
| pass | Notepad++, still installed, is not offered (scanned before) |  |
| pass | No personal folder is offered (scanned before) |  |
| pass | No folder with any installed app inside is offered (18 apps checked) |  |
| pass | The settings key HKCU\Software\7-Zip of a removed app is found in the same scan |  |
| pass | The settings key HKCU\Software\Thingamahoochie of a removed app is found in the same scan |  |
| pass | WinMerge's shortcuts are listed under WinMerge | WinMerge: C:\ProgramData\Microsoft\Windows\Start Menu\Programs\WinMerge\User's Guide.lnk; WinMerge: C:\ProgramData\Microsoft\Windows\Start Menu\Programs\WinMerge\WinMerge.lnk |
| note | Also offered, from the machine itself: proof: service edgeupdate; proof: service edgeupdatem; proof: task \MicrosoftEdgeUpdateBrowserReplacementTask; proof: task \MicrosoftEdgeUpdateTaskMachineCore{386EB828-4B9D-4E98-A4F6-79C7C2A84FCA}; proof: task \MicrosoftEdgeUpdateTaskMachineUA{54B524B1-C376-4135-BEF5-4D347987C0A0}; weak: C:\Users\runneradmin\AppData\Roaming\Adobe; weak: C:\ProgramData\dbg |  |
| pass | Refused to remove HKCU\Software\7-Zip (settings, view only) |  |
| pass | Refused to remove task \Microsoft\Windows\UpdateOrchestrator\USO_UxBroker (protected) |  |
| pass | KeePassXC was installed again after the scan: its folder is refused | Skipped  C:\Users\runneradmin\AppData\Roaming\KeePassXC: The new scan no longer lists it, so an app may use it again.; Error: 1 skipped |
| pass | Details show the right folder: C:\Users\runneradmin\AppData\Roaming\KeePassXC |  |
| pass | Details show the right folder: C:\Program Files\VideoLAN |  |
| pass | Details show the right folder: C:\Users\runneradmin\AppData\Roaming\vlc |  |
| pass | All 3 chosen folders are in Quarantine | 13 items moved: C:\Users\runneradmin\AppData\Roaming\KeePassXC; C:\Users\runneradmin\AppData\Roaming\vlc; task \MicrosoftEdgeUpdateBrowserReplacementTask; task \MicrosoftEdgeUpdateTaskMachineCore{386EB828-4B9D-4E98-A4F6-79C7C2A84FCA}; task \MicrosoftEdgeUpdateTaskMachineUA{54B524B1-C376-4135-BEF5-4D347987C0A0}; service edgeupdate; service edgeupdatem; C:\ProgramData\Microsoft\Windows\Start Menu\Programs\WinMerge\User's Guide.lnk; C:\ProgramData\Microsoft\Windows\Start Menu\Programs\WinMerge\WinMerge.lnk; HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\WinMerge_is1; HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\WinMerge.exe; HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\WinMergeU.exe; C:\Program Files\VideoLAN |
| pass | Every moved item is gone from its place |  |
| pass | Nothing was skipped |  |
| pass | Nothing moved that the scan did not offer |  |
| pass | All 13 items came back the same (contents, dates, settings, permissions) |  |
| pass | All 9 items were deleted permanently | C:\Users\runneradmin\AppData\Roaming\KeePassXC; C:\Users\runneradmin\AppData\Roaming\vlc; C:\ProgramData\Microsoft\Windows\Start Menu\Programs\WinMerge\User's Guide.lnk; C:\ProgramData\Microsoft\Windows\Start Menu\Programs\WinMerge\WinMerge.lnk; HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\WinMerge_is1; HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\WinMerge.exe; HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\WinMergeU.exe; HKLM\SOFTWARE\WOW6432Node\Classes\CLSID\{AA6F8426-159F-418E-9FE3-EFB0C46C3DBF} (32-bit); C:\Program Files\VideoLAN |
| pass | No quarantined files are left on disk |  |
| pass | Notepad++ (still installed) was not touched |  |
| pass | All personal files are still there, unchanged |  |
| pass | Notepad++ still starts |  |
| pass | After cleaning, only settings keys and empty Start menu folders of the removed apps are listed | strong: C:\ProgramData\Microsoft\Windows\Start Menu\Programs\WinMerge; weak: HKCU\Software\7-Zip; weak: HKCU\Software\Thingamahoochie |
| pass | The empty Start menu folder WinMerge is found | still registered with Windows: the Store package WinMerge |
| pass | The empty Start menu folder WinMerge can be removed |  |
| pass | 7-Zip is in Residue's list of installed apps |  |
| pass | VLC media player is in Residue's list of installed apps |  |
| pass | KeePassXC is in Residue's list of installed apps |  |
| pass | WinMerge is in Residue's list of installed apps |  |
| pass | Notepad++ is in Residue's list of installed apps |  |
| pass | Before 7-Zip: Apps doesn't ask to review what was already moved |  |
| pass | 7-Zip was uninstalled from Residue | its own .exe installer, all users; its uninstaller asked 2 times: 7-Zip 26.06 (x64) Uninstall: Uninstall \| 7-Zip 26.06 (x64) Uninstall: Close |
| pass | 7-Zip: no part of it is still listed as an installed app |  |
| pass | 7-Zip: only its own things are offered | strong: HKCU\Software\7-Zip; strong: HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache > C:\Program Files\7-Zip\7zFM.exe.FriendlyAppName; strong: HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache > C:\Program Files\7-Zip\7zFM.exe.ApplicationCompany; strong: HKLM\SOFTWARE\7-Zip |
| pass | 7-Zip: no file type or component is offered that was there before it |  |
| pass | 7-Zip: every folder it left is found after the uninstall | 0 folders |
| pass | 7-Zip: all it left is in Quarantine and gone from its place | 3 of 3: HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache > C:\Program Files\7-Zip\7zFM.exe.FriendlyAppName; HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache > C:\Program Files\7-Zip\7zFM.exe.ApplicationCompany; HKCU\Software\7-Zip |
| pass | Before VLC media player: Apps doesn't ask to review what was already moved |  |
| pass | VLC media player was uninstalled from Residue | NSIS, all users; its uninstaller asked 4 times: Installer Language: OK \| VLC media player Uninstall : Next > \| VLC media player Uninstall : Uninstall \| VLC media player Uninstall : Finish |
| pass | VLC media player: no part of it is still listed as an installed app |  |
| pass | VLC media player: only its own things are offered | proof: C:\Program Files\VideoLAN; strong: C:\Users\runneradmin\AppData\Roaming\vlc; strong: HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache > C:\Program Files\VideoLAN\VLC\vlc.exe.FriendlyAppName; strong: HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache > C:\Program Files\VideoLAN\VLC\vlc.exe.ApplicationCompany |
| pass | VLC media player: no file type or component is offered that was there before it |  |
| pass | VLC media player: every folder it left is found after the uninstall | 2 folders |
| pass | VLC media player: all it left is in Quarantine and gone from its place | 4 of 4: HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache > C:\Program Files\VideoLAN\VLC\vlc.exe.FriendlyAppName; HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache > C:\Program Files\VideoLAN\VLC\vlc.exe.ApplicationCompany; C:\Users\runneradmin\AppData\Roaming\vlc; C:\Program Files\VideoLAN |
| pass | Undo brought everything of VLC back the same |  |
| pass | Before KeePassXC: Apps doesn't ask to review what was already moved |  |
| pass | KeePassXC was uninstalled from Residue | MSI (Windows Installer), all users; its uninstaller asked 1 times: Windows Installer: Yes |
| pass | KeePassXC: no part of it is still listed as an installed app |  |
| pass | KeePassXC: only its own things are offered | strong: C:\Users\runneradmin\AppData\Roaming\KeePassXC; strong: HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache > C:\Program Files\KeePassXC\KeePassXC.exe.FriendlyAppName; strong: HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache > C:\Program Files\KeePassXC\KeePassXC.exe.ApplicationCompany |
| pass | KeePassXC: no file type or component is offered that was there before it |  |
| pass | KeePassXC: every folder it left is found after the uninstall | 1 folders |
| pass | KeePassXC: all it left is in Quarantine and gone from its place | 3 of 3: HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache > C:\Program Files\KeePassXC\KeePassXC.exe.FriendlyAppName; HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache > C:\Program Files\KeePassXC\KeePassXC.exe.ApplicationCompany; C:\Users\runneradmin\AppData\Roaming\KeePassXC |
| pass | Before WinMerge: Apps doesn't ask to review what was already moved |  |
| pass | WinMerge was uninstalled from Residue | Inno Setup, all users; its uninstaller asked 2 times: WinMerge Uninstall: Yes \| WinMerge Uninstall: OK |
| pass | WinMerge: no part of it is still listed as an installed app |  |
| pass | WinMerge: only its own things are offered | strong: C:\Program Files\WinMerge; strong: HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache > C:\Program Files\WinMerge\WinMergeU.exe.FriendlyAppName; strong: HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache > C:\Program Files\WinMerge\WinMergeU.exe.ApplicationCompany |
| pass | WinMerge: no file type or component is offered that was there before it |  |
| pass | WinMerge: every folder it left is found after the uninstall | 1 folders |
| pass | A program folder with a personal document in it is not marked safe | strong: C:\Program Files\WinMerge |
| pass | WinMerge: all it left is in Quarantine and gone from its place | 2 of 2: HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache > C:\Program Files\WinMerge\WinMergeU.exe.FriendlyAppName; HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache > C:\Program Files\WinMerge\WinMergeU.exe.ApplicationCompany |
| pass | The personal document in the program folder is still there |  |
| pass | Notepad++ was not touched by any of the uninstalls |  |
| pass | All personal files are still there after the uninstalls |  |
| pass | 7-Zip: its installation was recorded | 17 items, 1 not confirmed |
| pass | 7-Zip: every new folder is in its record | C:\Program Files\7-Zip |
| pass | 7-Zip: its line in Installed apps is in its record |  |
| pass | 7-Zip: nothing of the other apps is in its record |  |
| note | 7-Zip: also recorded: HKLM\Software\Classes\CLSID\{23170F69-40C1-278A-1000-000100020000}; HKLM\SOFTWARE\Classes\WOW6432Node\CLSID\{23170F69-40C1-278A-1000-000100020000} (32-bit); HKLM\Software\Microsoft\Windows\CurrentVersion\App Paths\7zFM.exe; HKLM\SOFTWARE\WOW6432Node\Classes\CLSID\{23170F69-40C1-278A-1000-000100020000} (32-bit) |  |
| pass | VLC media player was installed while Residue recorded (NSIS, all users) |  |
| pass | VLC media player: its installation was recorded | 260 items, 1 not confirmed |
| pass | VLC media player: every new folder is in its record | C:\Program Files\VideoLAN |
| pass | VLC media player: its line in Installed apps is in its record |  |
| pass | VLC media player: nothing of the other apps is in its record |  |
| note | VLC media player: also recorded: HKLM\Software\Classes\.3ga; HKLM\Software\Classes\.669; HKLM\Software\Classes\.a52; HKLM\Software\Classes\.ac3; HKLM\Software\Classes\.amr; HKLM\Software\Classes\.amv; HKLM\Software\Classes\.aob; HKLM\Software\Classes\.ape; HKLM\Software\Classes\.b4s; HKLM\Software\Classes\.bik; HKLM\Software\Classes\.caf; HKLM\Software\Classes\.cue; HKLM\Software\Classes\.dav; HKLM\Software\Classes\.divx; HKLM\Software\Classes\.drc; HKLM\Software\Classes\.dts; HKLM\Software\Classes\.dv; HKLM\Software\Classes\.dvr-ms; HKLM\Software\Classes\.evo; HKLM\Software\Classes\.f4v; HKLM\Software\Classes\.flv; HKLM\Software\Classes\.gvi; HKLM\Software\Classes\.gxf; HKLM\Software\Classes\.ifo; HKLM\Software\Classes\.it |  |
| pass | KeePassXC was installed while Residue recorded (MSI (Windows Installer), all users) |  |
| pass | KeePassXC: its installation was recorded | 12 items, 1 not confirmed |
| pass | KeePassXC: every new folder is in its record | C:\Program Files\KeePassXC |
| pass | KeePassXC: its line in Installed apps is in its record |  |
| pass | KeePassXC: nothing of the other apps is in its record |  |
| note | KeePassXC: also recorded: HKLM\Software\Classes\.kdbx; HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall\{7B154FB8-DD64-452C-9B09-64AD98205DE1} |  |
| pass | WinMerge was installed while Residue recorded (Inno Setup, all users) |  |
| pass | WinMerge: its installation was recorded | 19 items, 1 not confirmed |
| pass | WinMerge: every new folder is in its record | C:\Program Files\WinMerge |
| pass | WinMerge: its line in Installed apps is in its record |  |
| pass | WinMerge: nothing of the other apps is in its record |  |
| note | WinMerge: also recorded: HKLM\Software\Classes\Interface\{46C062C2-0497-4004-9FAC-06E4021DA550}; HKLM\Software\Classes\TypeLib\{B8AA7CCC-2D80-4FCB-BF92-145831C091F6}; HKLM\Software\Classes\WOW6432Node\CLSID\{AA6F8426-159F-418E-9FE3-EFB0C46C3DBF} (32-bit); HKLM\Software\Classes\WOW6432Node\Interface\{46C062C2-0497-4004-9FAC-06E4021DA550} (32-bit); HKLM\SOFTWARE\WOW6432Node\Classes\CLSID\{AA6F8426-159F-418E-9FE3-EFB0C46C3DBF} (32-bit) |  |
| pass | 7-Zip, removed after its recording: every folder it left is found |  |
| pass | 7-Zip: the folders on its record are at least likely leftovers |  |
| pass | VLC media player, removed after its recording: every folder it left is found | strong: C:\Program Files\VideoLAN; strong: C:\Users\runneradmin\AppData\Roaming\vlc |
| pass | VLC media player: the folders on its record are at least likely leftovers | strong: C:\Program Files\VideoLAN; strong: C:\Users\runneradmin\AppData\Roaming\vlc |
| pass | KeePassXC, removed after its recording: every folder it left is found | strong: C:\Users\runneradmin\AppData\Roaming\KeePassXC |
| pass | KeePassXC: the folders on its record are at least likely leftovers | strong: C:\Users\runneradmin\AppData\Roaming\KeePassXC |
| pass | WinMerge, removed after its recording: every folder it left is found |  |
| pass | WinMerge: the folders on its record are at least likely leftovers |  |
| pass | Notepad++ is not offered after the recordings |  |
