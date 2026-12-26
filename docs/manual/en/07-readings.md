# Readings

Adding kana to the kanji in Japanese lyrics makes them easier to sing along with and to remember. This chapter explains how to guess readings automatically, enter them by hand, and set their times.

## Two ways to display readings

| Display | Description |
|---|---|
| Ruby | Kana in small characters above the kanji |
| Dual line | Kana on a line of their own, parallel to the original text |

![Kanji with small kana above them, and below, the same lyrics with a separate kana line](../images/en/ch7-1-ruby.png "The same readings displayed in two ways: ruby on the left, dual line on the right")

Both use the same data. You can switch between them at any time with <kbd>R</kbd> (**Lyrics ▸ Reading ▸ Switch Between Ruby and Dual Line**) without losing anything. To choose whether the editor shows readings, use **View ▸ Show Readings As**.

## Guessing readings automatically

1. Select the lines to annotate. For the whole song, press <kbd>Ctrl</kbd>+<kbd>A</kbd> to select everything.
2. Select **Lyrics ▸ Reading ▸ Guess Readings…**.
3. Check the preview. The results are grouped by reliability into high, medium and low confidence; only those with high confidence are selected in advance.
4. To correct a reading, select its row and press <kbd>F2</kbd>. If a word has several readings, press <kbd>Alt</kbd>+<kbd>↓</kbd> to choose one.
5. Select “Apply”.

Lines that already have readings are skipped and not changed. The guesses come from the dictionaries installed with the program and do not require a network connection.

> [!NOTE]
> **Special readings in lyrics**
>
> Lyrics often use unusual readings for kanji, for example 宇宙 sung as そら. Dictionaries cannot know this, so correct the reading according to what is actually sung. Corrected readings are stored in “My Readings” and offered as candidates when you guess the readings of other songs.

When you open Japanese lyrics without readings, a message above the lyrics sheet also asks whether to guess them. If you do not need this, select “Not for This Song”.

## Entering readings by hand

### For the selected kanji

1. Select the unit that contains the kanji.
2. Select **Lyrics ▸ Reading ▸ Enter Ruby…**.
3. Enter the kana, and select “Apply”. If you leave the reading empty, the existing reading is removed.

### For a whole line

1. Select a line.
2. Select **Lyrics ▸ Reading ▸ Enter Kana Line (Dual Line)…**, and enter the kana of the whole line.
3. The program assigns the kana to the kanji automatically. Parts that cannot be assigned are marked; check whether something is missing or was entered twice.

### From a kana text file

If you already have the lyrics in kana, use **Lyrics ▸ Reading ▸ Import from Kana Text File…**. Each line of the text file corresponds to one line of the lyrics.

## Setting the times of readings

Usually the readings change color together with the kanji, and you do not need to set their times. If you want each kana to change color separately:

1. Select a line, and press <kbd>Ctrl</kbd>+<kbd>T</kbd> to enter tap mode.
2. Press <kbd>4</kbd> to set the tap target to “All Kana”.
3. Play the music, and press <kbd>F</kbd> or <kbd>J</kbd> for every kana that is sung.

The times of the kanji are written at the same time, so you do not need to tap the original text again.

If one segment of kana contains several sounds and you want to split it further, choose one of these from **Timing ▸ Kana-First Editing**:

- **Timing ▸ Kana-First Editing ▸ Stake First, Then Tap**: listen first and mark in the kana where to split, and then tap.
- **Timing ▸ Kana-First Editing ▸ Cut While Tapping**: press <kbd>Shift</kbd>+<kbd>F</kbd> while tapping to record a time and split at the same moment.

### Giving the kana line its own times

In some songs the kana line is phrased differently from the original text. Select those lines, set them to independent with **Lyrics ▸ Reading ▸ Kana Line Timing: Shared / Independent**, and then set the times with the “Kana Line” target (<kbd>3</kbd>).

**Lyrics ▸ Reading ▸ Clear Reading Timing…** removes the times of the readings and keeps the text.

## After changing kanji or kana

If the kanji and the kana no longer match, a warning icon appears next to the line number. Assign them again with **Lyrics ▸ Reading ▸ Auto-Align Kana**. If they still cannot be assigned, check the text for errors.

## My Readings

**Lyrics ▸ Reading ▸ My Readings…** lists the readings that you corrected or added; they are used for all songs. You can edit and delete them here, or export them and import them on another computer.

## Readings in exported files

| Format | How readings are written |
|---|---|
| LRC | As `@Ruby` tags, or as a separate line |
| WebVTT | As `<ruby>` markup, or as a separate line |
| ASS | As karaoke furigana, or as a separate event |
| SRT | In parentheses after the kanji, or as a separate line |

Choose how to write them under “Reading” when you export; see [Exporting](11-export.md). Not every player can display readings. Karastella Lyrics supports all of the above.
