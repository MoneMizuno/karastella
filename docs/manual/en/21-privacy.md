# Privacy, Licenses and Reporting Problems

## Privacy

Karastella does not connect to the internet on its own: it does not check for updates, send usage data or download anything. The player plug-ins communicate only with the desktop lyrics on the same computer.

When you open or save a file at a network location (such as a NAS or a shared folder), the operating system connects to that location.

The program writes data to these locations:

| Location | Contents |
|---|---|
| Working folder | Files that you save and export, autosaves, skins, log files |
| Settings folder | Settings, recently opened files, choices remembered for individual songs, and the readings and fonts you have added |

The settings folder is `%LOCALAPPDATA%\Karastella` for the installed version, and `settings` in the program folder for the portable version.

In addition, **Tools ▸ Repair Shortcuts…** creates or removes shortcuts in the Start menu, on the desktop and in the Startup folder, according to what you select.

Windows itself keeps a record of recently used files and folders, which this program cannot control. For the full statement, select **Help ▸ Privacy Notice**.

For where the Android version writes data and which permissions it uses, see [Using Karastella on Android Phones, Tablets and TVs](22-android.md).

## Licenses

Karastella is open-source software released under the MIT License or the Apache License 2.0. You can use it free of charge, including for commercial purposes.

For the third-party components and their licenses, select **Help ▸ Licenses and Third-Party Notices**, or see `licenses` in the program folder. The interface uses Qt; see **Help ▸ About Qt**.

Lyrics are protected by the copyright of their respective owners. Before you create or distribute lyrics files, make sure that you have the right to do so.

## Reporting problems

When you report a problem, please include the following if possible:

- The version shown in **Help ▸ About Karastella Studio**; select “Copy” to copy it.
- The versions of the operating system and the player.
- The steps that led to the problem, and the message shown on the screen.
- The log files: **Help ▸ Open Log Folder**. They do not contain any lyrics but may contain file names; look through them before you send them.

Please do not attach copyrighted lyrics or audio files.
