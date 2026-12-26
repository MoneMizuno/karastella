# Troubleshooting

## Desktop lyrics

### No lyrics are shown while a song is playing

Check the following in order:

1. The icon of the desktop lyrics is in the notification area, and “Show Desktop Lyrics” is selected.
2. Right-click the icon. The current song is shown at the top of the menu. If it says “No player is playing”, the plug-in is not connected; see [Connecting a player](14-players.md).
3. If it says “No lyrics found”, make sure that the lyrics file has the same name as the audio file, or choose “Choose Lyrics…”.
4. Check that the player and the desktop lyrics run with the same permission. If one of them runs as administrator, the other must as well.

### The lyrics are earlier or later than the sound

- By the same amount for every song: adjust “Global time offset” on the “Timing” page of the desktop lyrics settings. This is usually necessary with Bluetooth headphones.
- Only for one song: use “Timing Adjustment” in the menu of the notification area icon.
- Correct at the beginning but gradually drifting: the lyrics and the audio are different versions. Use other lyrics, or correct them in the editor with **Timing ▸ Scale Times…**.

### The lyrics do not change color word by word

The lyrics file does not contain the times of the words. Open it with Notepad: if there is a time only at the beginning of each line, the lyrics are timed line by line. Add the times of the words in the editor, and export as A2 LRC.

### Text is shown as boxes

The current font does not contain these characters. On the “Fonts and Languages” page of the desktop lyrics settings, change “Font style” to “Serif (Mincho)” or “Sans-serif (Gothic)”.

### Characters appear in the wrong regional form

Specify the language with “Han Characters in This Song” in the menu of the notification area icon.

## Editor

### The text is garbled when a file is opened

Use **File ▸ Reopen With ▸ Encoding…**; see [Opening and Saving](04-files.md).

### Saving or exporting is not possible

The working folder has not been set or no longer exists, for example because an external drive was removed. Choose it again with **File ▸ Working Folder ▸ Change…**.

### The title bar says “Read-Only”

The file is outside the working folder. You can edit it normally; when you save, a copy is stored in the working folder and the original file is not changed.

“Read-Only” is also shown for a project that was saved by a newer version or whose contents have structural problems. Such a project can only be viewed, not saved. If it was saved by a newer version, update the program.

### Tap mode cannot be started

Audio must be loaded first. Use **File ▸ Load Audio File…**.

### The recorded times are always late

Run **Playback ▸ Latency Calibration…**; see [Timing](06-timing.md).

### Nothing happens when a tap key is pressed

Click the lyrics sheet to return the focus to it. Input methods are turned off automatically in tap mode, so you do not need to switch them.

### The program was not closed properly. Is my work lost?

Start the program again. It lists the items that can be recovered; see [Opening and Saving](04-files.md).

## Installation

### A player plug-in was not installed

The installer shows the reason. Usually the player was still running. Close the player, and run the installer again.

### Can I use the software on Windows 10?

This release has been tested on Windows 11. Windows 10 is outside the scope of support.

### Do I need a network connection?

No. The program does not connect to the internet on its own and does not update itself. Get new versions from the download page.
