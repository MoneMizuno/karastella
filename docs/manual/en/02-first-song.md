# Your First Word-by-Word Lyrics in Ten Minutes

In this chapter you use the sample files to turn plain lyrics into lyrics that change color word by word as they are sung. The finished `.lrc` file can be used by players and by the desktop lyrics.

> [!NOTE]
> **Before you start**
>
> The sample files are in `manual\sample` in the program folder:
>
> - **Song of the Starry Sky.lrc**: eight lines of lyrics, text only, without times.
> - **Song of the Starry Sky.wav**: a melody of about 37 seconds, one note for each word.
>
> The sample files are not changed. Your finished files are stored in the working folder you have chosen.

## Opening the lyrics and the audio

1. Select **File ▸ Open…** (<kbd>Ctrl</kbd>+<kbd>O</kbd>) and open “Song of the Starry Sky.lrc”.
2. Select **File ▸ Load Audio File…** (<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>O</kbd>) and open “Song of the Starry Sky.wav”.

The lyrics sheet lists eight lines. The “Start” column shows “—”, which means that the line has no time yet. The timeline below shows the waveform of the audio.

![The main window: the lyrics sheet has eight lines whose start times are dashes, and the timeline below shows a waveform](../images/en/ch2-1-open.png "After opening the lyrics and the audio")

## Splitting each line into words

1. Select **Lyrics ▸ Segmentation ▸ Re-segment All by Rules…**.
2. Check the “After” column in the preview, and then select the apply button.

Each cell after splitting is a **unit**, the smallest part that changes color. In English, one word is one unit. In Chinese, one character is one unit. In Japanese, small kana such as っ and ょ, and vowels sung together with the kana before them, as in てい and ない, are joined automatically.

![The preview window: whole lines on the left, separate words on the right](../images/en/ch2-2-split.png "You can check the result before applying it, and undo it with Ctrl+Z afterwards")

## Setting the start time of each line

1. Select the first line in the lyrics sheet.
2. Press <kbd>Ctrl</kbd>+<kbd>T</kbd> to enter tap mode, and then press <kbd>1</kbd> to set the tap target to “Line Starts”. The first time, “Auto-Fill Stall Characters While Tapping” is explained; select “Not Now” to continue.
3. Press <kbd>Space</kbd> to start playback.
4. Press <kbd>F</kbd> or <kbd>J</kbd> each time a line starts. The program records the time and moves to the next line.
5. When all eight lines are done, press <kbd>Space</kbd> to stop playback, and then press <kbd>Esc</kbd> to leave tap mode.

![Tap mode: the first four lines have times, and the fifth line is selected](../images/en/ch2-3-heads.png "Four lines are timed; the program is waiting for the fifth")

> [!NOTE]
> **If you make a mistake**
>
> Press <kbd>Space</kbd> to pause, and then press <kbd>Ctrl</kbd>+<kbd>Z</kbd> to undo. When you start playback again, it begins slightly before that line so that you have time to get ready.

## Setting the time of each word

1. Press <kbd>Ctrl</kbd>+<kbd>Home</kbd> to return to the first line.
2. Press <kbd>Ctrl</kbd>+<kbd>T</kbd> to enter tap mode, and then press <kbd>2</kbd> to set the tap target to “Word by Word”.
3. Press <kbd>Space</kbd> to start playback.
4. Press <kbd>F</kbd> or <kbd>J</kbd> as each word is sung. When a line ends, **press it once more** to set the end time of the line.
5. When everything is done, press <kbd>Space</kbd> to stop playback, and then press <kbd>Esc</kbd>.

![Tapping word by word: the first two lines are complete, the third is in progress, and the preview changes color word by word](../images/en/ch2-4-words.png "The live preview at the upper right changes color as you tap")

> [!TIP]
> **If the song is too fast**
>
> - Change the speed on the toolbar from “1×” to “0.75×” or “0.5×”. The pitch does not change, and the recorded times are not affected.
> - Press <kbd>L</kbd> to repeat the current line. You can tap again on every repetition; the last one counts.

## Checking the result

1. Press <kbd>Alt</kbd>+<kbd>Home</kbd> to return to the beginning, press <kbd>Space</kbd> to play, and check in the live preview that the color changes in time with the melody.
2. To adjust a unit, select it in the lyrics sheet, and then press <kbd>[</kbd> (50 ms earlier) or <kbd>]</kbd> (50 ms later).

![Finished: every word and line end in the eight lines has a time](../images/en/ch2-5-done.png "Every word and every line end has a time")

## Exporting the lyrics file

1. Select **File ▸ Export a Copy…** (<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>E</kbd>).
2. Make sure that “Format” is **A2 LRC**.
3. Select “Export”.

![The export dialog: the format is A2 LRC, and the information that will be lost is listed below](../images/en/ch2-6-export.png "Set the format to A2 LRC")

> [!NOTE]
> When the lyrics have word times, “Format” is set to “A2 LRC” at first, which keeps the time of each word. If you choose a format that can store only the time of each line, such as “Simple LRC”, **the time of each word is not kept**, and the program first asks for confirmation (“Word Timing Will Not Be Kept”). Any other information that will be lost is listed at the bottom of the dialog.

The exported file is stored in the working folder. If you open it with Notepad, you can see a time before every word:

```
[00:01.50]<00:01.50>A <00:02.00>song <00:02.50>lights <00:03.00>up <00:03.50>the <00:04.00>sky<00:04.64>
```

## Saving a project (optional)

If you want to continue editing later, select **File ▸ Save Project** (<kbd>Ctrl</kbd>+<kbd>S</kbd>). A project file (`.kstproj`) keeps the segmentation, the location of the audio and all settings, while a lyrics file keeps only the text and the times.

> [!NOTE]
> **Next steps**
>
> - Show these lyrics while playing music: [Connecting a player](14-players.md)
> - Add readings (ruby) to Japanese lyrics: [Readings](07-readings.md)
> - Make the times more accurate: latency calibration in [Timing](06-timing.md)
