# Timing

This chapter explains how to set times along with the music, correct errors and fine-tune finished times. If this is your first time, read [Your First Word-by-Word Lyrics in Ten Minutes](02-first-song.md) first.

> [!NOTE]
> **Existing times are never changed automatically**
>
> Times change only through operations that you perform. Every change can be undone with <kbd>Ctrl</kbd>+<kbd>Z</kbd>.

## Before you start: latency calibration

There is a fixed delay between the moment the speakers produce a sound and the moment you hear it and press a key. With Bluetooth headphones it can exceed 0.2 seconds. After calibration, the program subtracts this delay automatically.

1. Select **Playback ▸ Latency Calibration…** and check the output device.
2. Select “Start”. Four count-in beats are played, followed by 16 beats.
3. Press <kbd>F</kbd> or <kbd>J</kbd> each time you hear a beat.
4. When it is finished, select “Apply”. If the program reports that the jitter is high, measure again.

The calibration is stored separately for each output device. Calibrate again after you change headphones or speakers.

## Tap mode

**Tapping** means pressing a key while listening to the music to record a time. Press <kbd>Ctrl</kbd>+<kbd>T</kbd> to enter or leave tap mode (**Timing ▸ Tap Mode**). You can also leave it with <kbd>Esc</kbd>.

| Key | Action |
|---|---|
| <kbd>F</kbd> or <kbd>J</kbd> | Records the time and moves to the next position. For fast songs, alternate between both hands |
| <kbd>Space</kbd> | Plays or pauses. Playback starts 2 seconds earlier |
| <kbd>1</kbd> to <kbd>5</kbd> | Switches the tap target; <kbd>5</kbd> is stakes mode |
| <kbd>←</kbd> <kbd>→</kbd> <kbd>↑</kbd> <kbd>↓</kbd> | Moves to another unit or line |
| <kbd>,</kbd> <kbd>.</kbd> | Rewinds or forwards 3 seconds |
| <kbd>-</kbd> <kbd>=</kbd> | Lowers or raises the playback speed |
| <kbd>L</kbd> | Repeats the current line |
| <kbd>[</kbd> <kbd>]</kbd> | Moves the current time 50 ms earlier or later |
| <kbd>Ctrl</kbd>+<kbd>Z</kbd> | Undoes the last recorded time |

### Tap targets

| Target | Key | What is recorded |
|---|---|---|
| Line starts | <kbd>1</kbd> | The start of each line |
| Word by word | <kbd>2</kbd> | The start of each unit and the end of the line |
| Kana line | <kbd>3</kbd> | The times of the segments of the kana line. Only for lines whose kana line has its own times |
| All kana | <kbd>4</kbd> | Each kana in turn; the times of the original text and of the kana are written together |

For the “Kana Line” and “All Kana” targets, see [Readings](07-readings.md).

### Recommended order

1. Record the start of every line from beginning to end with the target “Line Starts”.
2. Then record the time of each word line by line with the target “Word by Word”. Press <kbd>L</kbd> to repeat a line until you are satisfied, and then press <kbd>↓</kbd> to move to the next line.

Positions that already have a time are marked “Will overwrite”. Press the tap key again to set them anew.

### If you record a wrong time

- Press <kbd>Space</kbd> immediately to pause, and then press <kbd>Ctrl</kbd>+<kbd>Z</kbd>. The cursor returns to that position, and you can play and try again.
- If only a few words are wrong, there is no need to tap again; see [Fine-tuning](#fine-tuning).

> [!TIP]
> **If the keys do not respond**
>
> If the status bar says “Tapping paused”, the focus is not in the lyrics sheet. Click the lyrics sheet, and continue tapping.

## Quick Tap

**Timing ▸ Quick Tap (Full Screen)** (<kbd>Shift</kbd>+<kbd>F11</kbd>) shows the current lyrics in full screen with larger buttons. It is suitable for touch screens, handheld gaming PCs and game controllers. The keys are the same as in tap mode; press <kbd>Esc</kbd> to return.

### Game controllers

Connect an Xbox-compatible controller and it works without any setup.

| Controller | Action |
|---|---|
| <kbd>LB</kbd>, <kbd>RB</kbd>, <kbd>A</kbd> | Tap |
| <kbd>B</kbd> | Undo |
| D-pad | Move |
| <kbd>LT</kbd>, <kbd>RT</kbd> | Rewind, forward |
| <kbd>X</kbd> | Switch the tap target |
| <kbd>Y</kbd> | Repeat this line |
| Left stick | Lower or raise the speed |
| <kbd>Start</kbd> | Play or pause |
| <kbd>Back</kbd> (hold for 1 second) | Exit |

You can change the buttons on the “Tapping” page of **Tools ▸ Options…**. Controllers also have a delay; calibrate it on the same page.

## Stakes mode

If a song is too fast to decide on both the split points and the times at once, listen first and mark where to split, and then tap.

1. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>T</kbd> to enter stakes mode (**Timing ▸ Stakes Mode — Stake First, Then Tap**).
2. Move character by character with <kbd>←</kbd> and <kbd>→</kbd>, and press <kbd>F</kbd> or <kbd>Enter</kbd> where you want to split. Press it again to remove the split.
3. Press <kbd>Tab</kbd> to switch between the original text and the reading.
4. When you are done, press <kbd>Ctrl</kbd>+<kbd>T</kbd> to return to tap mode.

In tap mode you can also press <kbd>Shift</kbd>+<kbd>F</kbd> to record a time and split at the same moment.

## Playback and loops

- **Playback ▸ Play Selection** (<kbd>P</kbd>) plays only the selected part.
- **Playback ▸ Move Playhead to Selection** (<kbd>G</kbd>) moves the playback position to the selected unit.
- **Playback ▸ A-B Loop ▸ Loop Selection** (<kbd>Shift</kbd>+<kbd>L</kbd>) repeats the selected part.
- To repeat any range, use **Playback ▸ A-B Loop ▸ Set Point A** and **Playback ▸ A-B Loop ▸ Set Point B** at its start and end. Turn the loop on and off with **Playback ▸ A-B Loop ▸ Loop Playback** (<kbd>\</kbd>), and remove the range with **Playback ▸ A-B Loop ▸ Clear Loop**.
- **Playback ▸ Speed** offers 0.5× to 1.5×. The pitch does not change, and times recorded at a slower speed are the same as at normal speed.
- **Playback ▸ Click at Time Tags** adds a click at every time, which helps you check by ear whether the times are correct.
- **Playback ▸ Volume** and **Playback ▸ Output Device** affect only the editor and do not change the settings of Windows.

## Timeline

The timeline shows the waveform of the audio and the position of every unit.

- Click the time ruler or the waveform to move the playhead there.
- Hold down <kbd>Ctrl</kbd> and turn the wheel to zoom, or hold down <kbd>Shift</kbd> to scroll sideways. **View ▸ Timeline ▸ Zoom to Fit** shows the whole song; **View ▸ Timeline ▸ Zoom to Selection** enlarges the selected part.
- **View ▸ Timeline ▸ Follow Playhead** chooses how the timeline scrolls during playback: “Turn Pages”, “Keep Centered” or “Don't Follow”.
- **View ▸ Timeline ▸ Show Lanes** shows readings, simultaneous lyrics and translations.
- While **View ▸ Timeline ▸ Snap ▸ Zero Crossings** is on, times that you drag snap to the nearest zero crossing of the waveform.

## Fine-tuning

Select a unit, and press these keys to adjust its time:

| Amount | Earlier | Later |
|---|---|---|
| 1 ms | <kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>←</kbd> | <kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>→</kbd> |
| 10 ms | <kbd>Alt</kbd>+<kbd>←</kbd> | <kbd>Alt</kbd>+<kbd>→</kbd> |
| 50 ms | <kbd>[</kbd> | <kbd>]</kbd> |
| 100 ms | <kbd>Ctrl</kbd>+<kbd>[</kbd> | <kbd>Ctrl</kbd>+<kbd>]</kbd> |

If several units are selected, they move together. If the start of the line and the first unit have the same time, they also move together.

- In the timeline, drag the left edge of a block to move the start time of that unit. Drag the right edge of the last block to change the end time of the line. Press <kbd>Esc</kbd> to cancel.
- **Timing ▸ Set Time…** (<kbd>Shift</kbd>+<kbd>T</kbd>) lets you type a time.
- **Timing ▸ Set to Playhead** (<kbd>T</kbd>) sets the time to the current playback position.
- **Timing ▸ Clear Time Tags** (<kbd>Backspace</kbd>) removes only the times and keeps the text.

## Adjusting many lines at once

### If a whole section is early or late

1. Select the lines to adjust.
2. Select **Timing ▸ Shift Times…** (<kbd>Shift</kbd>+<kbd>O</kbd>).
3. Enter the shift in milliseconds; a positive value means later. You can also choose “Whole Song”.
4. Select “Apply”.

### If the beginning is right but the lyrics gradually drift

The lyrics and the audio have different lengths. Select the whole section, use **Timing ▸ Scale Times…**, and enter the correct value of the last time in “Target End Time”.

### Adjusting only the display without changing the tags

**Timing ▸ Global Offset (@Offset)…** stores an offset value and does not change any time tags. Not every player supports this tag; if it must work everywhere, shift the times instead.

### If a chorus has the same rhythm

If the second chorus has the same rhythm as the first, you do not need to tap it again:

1. Select all lines of the first chorus, and press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>C</kbd> (**Edit ▸ Copy Times**).
2. Set the time of the first word of the second chorus, and select that word.
3. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>V</kbd> (**Edit ▸ Paste Times Only (Special)…**), and choose “Align to the selected character’s original time”.
4. Select “Preview…”, check the result, and select “Apply”.

If the first word has no time yet, you can also move the playhead to the start of the chorus and choose “Shift to the playhead”. “Matching words” skips words that differ between the two choruses; “In sequence” assigns the times one by one without comparing the text.

## Filling in missing times

- **Timing ▸ Distribute Evenly Between Anchors** (<kbd>D</kbd>): select a part that has times before and after it, and the units without times in between are distributed evenly. This is suitable for very fast passages that you fine-tune afterwards.
- **Timing ▸ Stall-Character Fill ▸ Apply to Selection**: when a word is held, the spaces or punctuation after it have no time and the color passes them too early. This feature adds a time just before the next word. You can change the position in **Timing ▸ Stall-Character Fill ▸ Fill Settings…**.

Both features only fill in missing times and never change existing ones.

## Fixing problems with times

Most of the timing problems listed by [validation](10-checking.md) can be fixed in one step. Each feature first lists the places that will change, and you decide whether to apply.

| Feature | Problem it fixes |
|---|---|
| **Timing ▸ Fix Zero-Gap Duplicate Tags…** | Two neighboring words have exactly the same time |
| **Timing ▸ Fix Out-of-Order Time Tags…** | A word has an earlier time than the word before it |
| **Timing ▸ Align Line Start to First Unit…** | The start of the line and the first word have different times |
| **Timing ▸ Align Line End to Next Line Start…** | A line ends after the next line has started |
