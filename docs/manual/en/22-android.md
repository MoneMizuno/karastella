# Using Karastella on Android Phones, Tablets and TVs

Karastella for Android is a single app with a player, floating lyrics, tapping and the lyrics editor. For how to use the editor, see the earlier chapters. This chapter covers what is different on Android.

## System requirements

| Item | Requirement |
|---|---|
| Operating system | Android 11 or later (phones, tablets and Android TV) |
| Processor | ARM, 64-bit or 32-bit (plug-ins are not available on 32-bit devices) |
| Storage | About 550 MB, plus space for the downloaded file while installing |
| Screen orientation | Landscape, in either direction; in split screen, the system decides. A portrait layout will be available in a later version |

No network connection and no account are needed.

## Installing

1. In the browser on your device, download `Karastella-….apk` from the download page.
2. When the download is finished, open the file.
3. If Android says that apps from this source cannot be installed, select “Settings”, turn on the option that allows this source, and go back. The name of the option depends on the device.
4. Select “Install”.

> [!NOTE]
> **The Google Play Protect prompt**
>
> The app is not listed on Google Play, so Play Protect may show a prompt while it is being installed. Get the file from this project's download page, and compare it with the SHA-256 value shown there.

When the app is installed, you can turn off the option from step 3 again.

### Installing on a TV

TVs usually have no browser. Download the file on a computer, copy it to the TV (for example, with a USB drive), open it with a file manager app, and follow steps 3 and 4 above. If the TV has no file manager app, install one from the app store first.

During installation, you may be asked whether to turn on Google Play Protect. You can continue with the installation either way.

On a TV, you can use the remote control for the player and the settings. To tap times or edit lyrics, connect a keyboard or mouse.

## Opening the app for the first time

“Get Started” appears the first time you open the app:

- **Browse…**: choose your music.
- **Restore from Backup…**: bring back the settings, lyrics and unsaved work from an earlier backup. See [Backup and restore](#backup-and-restore).
- <kbd>✕</kbd>: look at the built-in example first. You can choose your music at any time with **File ▸ Browse…**.

### Where your music comes from

| Source | Description | Permission needed |
|---|---|---|
| Library | Music the system has already indexed | Music and audio |
| + Add folder… | A folder you choose | None |

Songs in the folders you add are copied into the app before they are played. The copies use up to about 2 GB of storage; when they exceed it, the oldest copies are removed, and those songs are copied again the next time you play them.

Audio files in the Opus format are not supported.

Lyrics files are loaded automatically when they have the same name as the audio file and are in the same folder. If your lyrics are kept in another folder, add it under “Lyrics Search” in **File ▸ Settings…**.

The app asks for a permission only when you use the feature that needs it:

| Permission | Purpose |
|---|---|
| Music and audio | Lists the music in the library. It is only read, never changed or uploaded. Android 12 and earlier use a different name for this permission |
| Display over other apps | Floating lyrics |
| Notifications | Playback controls in the notification area and on the lock screen |
| Notification access | Shows lyrics for the song playing in another music app (off by default) |
| All files | Reads music and lyrics directly from storage. If you set the working folder to a folder outside the app's own folder, it is also used to write to that folder (off by default; usually not needed) |

## Playing, tapping and editing

| To | Use |
|---|---|
| Show lyrics over other apps | **Lyrics ▸ Floating lyrics** |
| Add times only | **Lyrics ▸ Tap**, or “Tap” at the bottom of the screen |
| Open the editor | **Lyrics ▸ Edit in Studio**, or “Edit” at the bottom of the screen. Not available when the lyrics are embedded in the audio file |

Lyrics that you save in the app, and work that you have not saved yet, are kept in the app's own folder by default. Your original songs and lyrics files are only read, never changed.

A lyrics line that is wider than the screen moves sideways as it is sung. To see more of it at once, close the playlist or use a smaller font size.

> [!TIP]
> **Using the editor on a phone**
>
> A phone screen has limited height. After opening the editor, clear “Timeline” under “Panels” in the “View” menu to show the status bar and more lines in the lyrics table. Do this each time you open the editor.
>
> To leave the editor, press the Back button. With 3-button navigation, the navigation bar is hidden in the editor; swipe inward from the edge of the screen to show it.
>
> When you type with an input method such as Zhuyin, confirm the text before you tap elsewhere. Some keyboards do not send text to the app until it is confirmed.

> [!WARNING]
> **Before you uninstall the app**
>
> When you uninstall the app, Android also deletes the app's folder. Create a backup first.

## Backup and restore

A backup stores the data in the app as one file. You can restore from it on a new device, or when the app has to be uninstalled and installed again. The app does not use the cloud backup of Android, so your settings and lyrics are not backed up to your Google account.

| Item | Contents |
|---|---|
| Settings | Appearance, behavior and shortcuts |
| Saved lyrics | Files you timed or edited and saved in the app |
| Unsaved work | Autosaved files |
| Settings remembered per song | Settings you adjusted for individual songs |
| Playlists and readings | Playlists saved with “Save as playlist…”, and the readings in [My Readings](07-readings.md#my-readings) |
| Skins | Lyrics styles you added |
| Added fonts | Large files; not included by default |

A backup contains song file names and lyrics, but no passwords. Music files are not added separately; audio embedded in project files is included. Check the contents before you share a backup with anyone. If it includes embedded audio or fonts, check the copyright and licenses as well.

### Creating a backup

1. Open **File ▸ Settings…** and select “Backup and Restore”.
2. Select “Create Backup…”.
3. Choose what to include, and then select “Choose Location…”.
4. Choose where to keep the file, and save it. The file name is `karastella-date.ksbackup`.

On a TV, the button in step 3 is “Save”: you do not choose a location, and the backup is stored in the `Karastella` folder inside Download.

Keep a copy of the backup on another device or in cloud storage. If some files were too large or could not be read, the last screen lists the files that are not in the backup.

### Restoring from a backup

1. Open **File ▸ Settings…**, select “Backup and Restore”, and then “Restore from Backup…”. Right after installing, you can also select “Restore from Backup…” in “Get Started”.
2. Choose the backup file. The app checks it first and lists what it contains.
3. Confirm, and select “Restore”.

- Restoring merges the backup with your current data and does not delete lyrics from the device. If two files have the same name but different contents, both are kept.
- If “Settings” is selected, your current settings are replaced.
- You have to choose your music and lyrics folders again. Android does not allow access to folders to be carried over to another installation.
- If the backup comes from another device, this device keeps its own latency calibration. Run the calibration again.

To restore on a TV, allow access to all files so that the app can read the backup in the Download folder.

To go back to how things were before, select “Undo Last Restore” under “Backup and Restore”. Settings, the play queue position, settings remembered per song and readings go back to how they were before the restore, and later changes to them are lost. Files added by the restore are removed, except those you changed after it.

## Updating

Download the new version and install it. You do not need to uninstall the old one. Your settings, unsaved work and saved lyrics are kept.

### If the new version cannot be installed

If the version on the device has a different signature (for example, one that was built by somebody else), Android does not install the update, and says that the app was not installed or that the package conflicts. Replace it as follows:

1. In the current version, [create a backup](#creating-a-backup) and keep it outside the app, for example in the Download folder.
2. Make sure that the backup file is there, and then uninstall the app.
3. Install the new version.
4. In “Get Started”, select “Restore from Backup…” and choose the backup file.

## Uninstalling

Uninstall Karastella from the app settings of Android. The settings, saved lyrics and unsaved work in the app are deleted with it. Your music and original lyrics files are not deleted.
