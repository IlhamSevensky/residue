# Popular apps (residue 0.0.0-staging+fef64d3)

| App | Version | Setup | Recorded automatically | Result | Really left | Offered | Protected | Missed | Wrong claims | Restored the same | Checks |
|---|---|---|---|---|---|---|---|---|---|---|---|
| Zoom | 7.3.55624 | msi | - | uninstalled | 5 | 4 | 4 | 0 | 0 | yes | 17 of 17 |
| Epic Games Launcher | 1.3.210.0 | wix | - | uninstalled | 4 | 5 | 0 | 0 | 0 | yes | 18 of 18 |

## Zoom

- **Offered:** strong: HKCU\Software\Zoom
- **Offered:** strong: HKCU\Software\Classes\ZoomContactCenterCall
- **Offered:** strong: HKCU\Software\Classes\ZoomPhoneCall
- **Offered:** strong: HKCU\Software\Classes\ZoomPhoneSMS
- **Shown as protected:** HKEY_LOCAL_MACHINE\SOFTWARE\ZoomUMX: Only its name says whose it is, so it can only be viewed.
- **Shown as protected:** HKEY_LOCAL_MACHINE\SOFTWARE\Clients\ZoomPBX: Shared key (clients)
- **Shown as protected:** HKEY_CURRENT_USER\Software\Clients\ZoomPBX: Shared key (clients)
- **Shown as protected:** HKEY_LOCAL_MACHINE\SOFTWARE\Zoom: Only its name says whose it is, so it can only be viewed.
- **Really left:** HKEY_LOCAL_MACHINE\SOFTWARE\ZoomUMX
- **Really left:** HKEY_CURRENT_USER\Software\Zoom
- **Really left:** HKEY_LOCAL_MACHINE\SOFTWARE\Clients\ZoomPBX
- **Really left:** HKEY_CURRENT_USER\Software\Clients\ZoomPBX
- **Really left:** HKEY_LOCAL_MACHINE\SOFTWARE\Zoom
- **Notes:** also new on the machine: C:\Users\runneradmin\AppData\Local\D3DSCache\4fd1bd4f3533d234; HKEY_CURRENT_USER\Software\Clients

## Epic Games Launcher

- **Offered:** strong: C:\ProgramData\Epic
- **Offered:** strong: C:\Program Files (x86)\Epic Games
- **Offered:** strong: HKCU\Software\Epic Games
- **Offered:** strong: HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache > C:\Program Files\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesUpdater.exe.FriendlyAppName
- **Offered:** strong: HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache > C:\Program Files\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesUpdater.exe.ApplicationCompany
- **Really left:** HKEY_CURRENT_USER\Software\Epic Games
- **Really left:** C:\Program Files (x86)\Epic Games
- **Really left:** C:\Users\runneradmin\AppData\Local\UnrealEngine
- **Really left:** C:\ProgramData\Epic
- **Notes:** its setup added 2 lines: Epic Games Launcher, Microsoft GameInput
- **Notes:** also new on the machine: HKEY_CURRENT_USER\Software\Mozilla; HKEY_LOCAL_MACHINE\SOFTWARE\Khronos\Vulkan; HKEY_LOCAL_MACHINE\SOFTWARE\WOW6432Node\Khronos; HKEY_LOCAL_MACHINE\SOFTWARE\WOW6432Node\Khronos\Vulkan; HKEY_LOCAL_MACHINE\SOFTWARE\Khronos; HKEY_CURRENT_USER\Software\Mozilla\Firefox; C:\Users\runneradmin\AppData\Roaming\Mozilla; C:\Users\runneradmin\AppData\Roaming\Mozilla\Firefox\Crash Reports; C:\Users\runneradmin\AppData\Roaming\Mozilla\Firefox; C:\Users\runneradmin\AppData\Roaming\Mozilla\Firefox\Pending Pings; C:\Users\runneradmin\AppData\Roaming\Mozilla\Firefox\Background Tasks Profiles; C:\Users\runneradmin\AppData\Local\Mozilla\Firefox
- **Notes:** not in the review, on purpose: C:\Users\runneradmin\AppData\Local\UnrealEngine
