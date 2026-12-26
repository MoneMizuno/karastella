# Opening and Saving

This chapter explains which files you can open, how project files differ from lyrics files, and what to do when a file is not displayed correctly.

## Opening lyrics

Select **File ▸ Open…** (<kbd>Ctrl</kbd>+<kbd>O</kbd>). You can open the following files:

| Type | Extension |
|---|---|
| Project | `.kstproj` |
| LRC lyrics (word by word or line by line) | `.lrc`, `.kra` |
| Plain text | `.txt` |
| Subtitles | `.srt`, `.vtt`, `.ass`, `.ssa` |

The program detects the format from the contents of the file, not from its extension.

You can also paste lyrics directly without a file: select **File ▸ New Project** (<kbd>Ctrl</kbd>+<kbd>N</kbd>), and then press <kbd>Ctrl</kbd>+<kbd>V</kbd> in the lyrics sheet. The pasted content can be plain text, or LRC or subtitles with times.

**File ▸ Open Recent** lists the 20 most recently used files.

> [!NOTE]
> **The original file is not overwritten**
>
> The changes you make after opening a lyrics file exist only in the program. The original file stays the same until you export and choose to replace it.

## Automatic recognition when a file is opened

Many lyrics files contain translations, romanization or song information in the same file. When you open a file, the program recognizes them automatically, moves translations to a translation track, marks information lines, and reports the result above the lyrics sheet.

![The message above the lyrics sheet after a file with translations was opened](../images/en/ch4-1-recognized.png "After opening a lyrics file that contains translations")

- Select “View…” to check each item. You can revert individual items that are not correct.
- Select “Revert” to revert the whole recognition at once, or use **Tools ▸ Convention Profiles ▸ Undo Recognition from Opening**.
- After you close the message, you can still open the results with **Tools ▸ Convention Profiles ▸ View Recognition Results from Opening…**.
- To run the recognition again after making changes, use **Tools ▸ Convention Profiles ▸ Recognize Current Lyrics by Convention…**.

You can change the recognition rules on the “Conventions” page of **Tools ▸ Options…**, save them as a set with **Tools ▸ Convention Profiles ▸ Save Current Settings…**, and switch between sets later with **Tools ▸ Convention Profiles ▸ Manage…**.

## If the text is garbled

Older lyrics files may not be stored as Unicode. The program detects the encoding automatically. If the result is wrong:

1. Select **File ▸ Reopen With ▸ Encoding…**.
2. Choose an encoding, and check in “Preview (first 20 lines):” that the text is correct. Common encodings are Shift_JIS for Japanese, Big5 for Traditional Chinese and GBK for Simplified Chinese.
3. Select “Reopen”.

If you select “Remember this encoding for this file”, it is applied the next time you open the same file.

If the program detects the wrong format, use **File ▸ Reopen With ▸ Format…**.

## Loading audio

Select **File ▸ Load Audio File…** (<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>O</kbd>). WAV, FLAC, MP3, M4A and MP4 (AAC), AAC and Ogg Vorbis are supported.

If the audio file was moved or renamed, the program reports that it cannot be found when you open the project. Specify the new location with **File ▸ Relink Audio File…**; the program checks whether it is the same file.

If the audio file is at a network location (for example `\\NAS\music`), the program connects automatically only to hosts you have used on this computer (you have opened a file from there, or specified an audio file there). For any other host, it does not connect and only shows the location in the status bar. Once you have confirmed the source, specify the audio file with the same command; from then on it opens automatically.

> [!WARNING]
> **Use the same version of the audio**
>
> Different versions of a song often have introductions of different lengths. If you switch to another version, all the times will be off.

## Project files and lyrics files

| | Project file (`.kstproj`) | Lyrics file (`.lrc` and others) |
|---|---|---|
| Purpose | Keeping your work in progress | For players and other programs |
| Contents | Lyrics, times, segmentation, readings, translations, singers, the location of the audio and all settings | Lyrics and times, and whatever else the format can store |
| How to create | **File ▸ Save Project** (<kbd>Ctrl</kbd>+<kbd>S</kbd>) | **File ▸ Export**, **File ▸ Export a Copy…** |

A lyrics file cannot always store everything. If you want to continue editing later, save a project.

- The program asks for a file name the first time you save. Project files can be saved only in the working folder or one of its subfolders. **File ▸ Working Folder ▸ Open Folder** opens the working folder in File Explorer.
- In “Save Project As”, you can select “Embed audio” to include the audio file in the project, which makes it easy to move to another computer. The project file becomes larger accordingly.
- “●” in the title bar and the status bar means that there are unsaved changes. The program asks whether to save them before you close the file, open another one or exit.

## Autosave and recovery

The program saves a recovery file every 2 minutes in the `autosave` folder of the working folder. It never overwrites your project file.

If the program was not closed properly, for example because of a power failure, it lists the items that can be recovered the next time it starts:

- “Recover”: opens the autosaved contents. The original project file is not changed; save again if necessary.
- “Discard…”: deletes that autosave.
- “Decide Later”: keeps the file and asks again at the next start.

When you sign out of Windows, shut down, or the computer restarts after an update, unsaved changes are kept in the autosave and are listed in the same way at the next start.

You can change the autosave interval on the “General” page of **Tools ▸ Options…**.
