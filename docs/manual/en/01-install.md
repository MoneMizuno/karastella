# Installation and First Start

The software consists of two programs: **Karastella Studio**, the lyrics editor, and **Karastella Lyrics**, the desktop lyrics display. They are installed together and can be used separately.

In Karastella Studio, press <kbd>F1</kbd> (**Help ▸ Help Contents**) to open this manual at any time. It is stored in the program folder and needs no internet connection.

## System requirements

| Item | Requirement |
|---|---|
| Operating system | Windows 11 (64-bit). Windows 10 is outside the tested configurations of this release. |
| Disk space | About 600 MB |
| Player (for desktop lyrics) | foobar2000 2.x, AIMP 5, Winamp 5.9 or VLC 3.0 |

You do not need to install any runtime libraries, and no network connection is required.

## Choosing the installer or the portable version

| | Installer | Portable version |
|---|---|---|
| File you download | `Karastella-Setup-….exe` | A compressed archive; extract it and it is ready to use |
| Where settings are stored | `%LOCALAPPDATA%\Karastella` | `settings` in the program folder |
| Start menu shortcuts and file associations | Created by the installer | None |
| Best for | Using one computer regularly | Keeping on a USB drive, or using on several computers |

Both versions have the same features.

## Installing

1. Run `Karastella-Setup-….exe`.
2. If “Windows protected your PC” appears, select “More info”, check that the app name is correct, and then select “Run anyway”.
3. Choose the components to install. The “Mincho (serif) font pack” and the “Gothic (sans-serif) font pack” are used by the desktop lyrics to display Chinese, Japanese and Korean text. Installing both is recommended.
4. Choose the shortcuts and file types you need. Select “Open Karastella projects (.kstproj) with Karastella Studio” if you want to open project files by double-clicking them.
5. On the “Player plug-ins” page, select the players you use. The desktop lyrics need a plug-in to know the playback position. Close the players before you install.
6. Select “Install”.

The installer installs the software for the current user only and does not need administrator permission. If a player is located in `Program Files`, it asks for permission once for each player in order to copy the plug-in.

> [!NOTE]
> **The SmartScreen prompt and application control**
>
> SmartScreen assesses installers by the reputation of their publisher. It shows “Windows protected your PC” the first time an installer without an Authenticode signature is run. If the computer is offline, it shows “SmartScreen can't be reached right now” instead; select “Run”. Get the file from this project's download page, and compare it with the SHA-256 value shown there.
>
> Computers with Smart App Control set to “On” only run programs that have a signature or an established cloud reputation. They are outside the scope of this release.

## Starting the editor for the first time

When you open Karastella Studio for the first time, it asks you to choose a **working folder**.

1. Select “Choose…”.
2. Select a folder. A folder named “Karastella” in “Documents” is recommended.

Lyrics, projects, exported files, autosaves and log files are always written to the working folder; files in other folders are only read and never changed. You can open lyrics files from any location, but they are saved in the working folder. The program settings, and the fonts and readings you add, are kept in a separate settings folder; see [Privacy, Licenses and Reporting Problems](21-privacy.md).

If you select “Later”, you can still open and view lyrics, but you cannot save or export. You can set the folder later with **File ▸ Working Folder ▸ Change…**.

> [!NOTE]
> The program folder and the settings folder cannot be used as the working folder. If you choose the root of a drive, your user folder or a system folder, the program asks you to confirm; choosing a dedicated folder instead is recommended. When you change the working folder, files in the old location stay where they are.

## Starting the desktop lyrics for the first time

When you open Karastella Lyrics for the first time, it lists the players found on this computer and how to install the plug-in for each. For details, see [Connecting a player](14-players.md).

The desktop lyrics have no main window. Look for the icon in the notification area at the right end of the taskbar, and right-click it to use the program. If you cannot find it, select “^” to show hidden icons.

## Updating

Run the new installer; you do not need to uninstall the old version first. Your settings and working folder are kept. Close Karastella Studio and Karastella Lyrics before you update: the installer does not close running programs by force.

For the portable version, extract the new version to a new folder and copy the `settings` folder from the old one.

## Uninstalling

Uninstall Karastella from **Settings › Apps › Installed apps** in Windows.

- The program folder, the shortcuts and the player plug-ins copied by the installer are removed. Close your players first.
- The foobar2000 component is managed by foobar2000 and is not removed. Remove it in foobar2000 under **File › Preferences › Components**.
- The uninstaller asks whether to delete your settings; by default they are kept.
- The working folder and your lyrics files are never deleted.

To remove the portable version, delete its folder.
