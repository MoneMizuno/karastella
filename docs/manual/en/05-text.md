# Text

This chapter explains how to edit the text of the lyrics, add and remove lines, and adjust how lines are split into units. Times that you have already set are kept whenever possible. If any time would be lost, the program always lists it and asks first.

## Editing the text of a line

1. Select any unit of the line in the lyrics sheet, and press <kbd>F2</kbd> or <kbd>Enter</kbd>.
2. Edit the text, and press <kbd>Enter</kbd> to finish. Press <kbd>Esc</kbd> to discard the change.

You can also use **Lyrics ▸ Edit Line Text**.

Words that you do not change keep their times and segmentation. When you correct a typing error, replacing one character with another, the program lists “Keep this time” and selects it in advance; usually you can simply apply it.

## Adding, removing and moving lines

| Purpose | Menu | Shortcut |
|---|---|---|
| Add a line below | **Lyrics ▸ Insert Line ▸ Below** | <kbd>Ctrl</kbd>+<kbd>Enter</kbd> |
| Add a line above | **Lyrics ▸ Insert Line ▸ Above** | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Enter</kbd> |
| Split a line at the selected unit | **Lyrics ▸ Split Line** | <kbd>Shift</kbd>+<kbd>Enter</kbd> |
| Join with the next line | **Lyrics ▸ Join with Next Line** | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>J</kbd> |
| Delete the selected lines | **Lyrics ▸ Delete Line** | |

To move lines:

1. Click the line number to select the whole line. To select several lines, hold down <kbd>Shift</kbd> and press <kbd>↓</kbd>.
2. Press <kbd>Ctrl</kbd>+<kbd>X</kbd> to cut. If the lines have times, the program first lists the times that will be removed; select “Apply” to continue.
3. Select the line before the destination, and press <kbd>Ctrl</kbd>+<kbd>V</kbd> to paste. The lines are inserted below it together with their times.

## Editing the whole song at once

The “Text” panel is convenient for pasting or rewriting a lot of text.

1. Press <kbd>Ctrl</kbd>+<kbd>1</kbd> to switch to the “Text Prep” workspace. The “Text” panel on the right lists the text of the main lyrics, one line of lyrics per line. Where a line contains a line break (a subtitle with two or more rows), the break is shown as ⏎.
2. Edit the text as in any text editor.
3. Select “Apply…” (<kbd>Ctrl</kbd>+<kbd>Enter</kbd>), check the lines that will be added, deleted and changed, and then select “Apply”.

The lyrics sheet does not change until you apply. Select “Discard” (**Lyrics ▸ Discard Text Panel Changes**) to give up the changes in the panel.

> [!NOTE]
> **When you change the order of lines**
>
> A line that has been moved is treated as deleted and added again, and its times are listed as lost. To keep them, match the new line with the original one in the “Your Choice” column of the preview.

## Segmentation

A **unit** is the smallest part that changes color and the smallest part that can have a time. When you open a file that contains only text or line times, each line is one unit. Use **Lyrics ▸ Segmentation ▸ Re-segment All by Rules…** to split the lines by the rules below. New lines that you paste or type are split right away.

- Chinese: one character is one unit.
- Japanese: one kana is one unit. The small っ (sokuon), the small ゃ, ゅ and ょ (yōon), small vowels, the long vowel mark (ー), ん and drawn-out vowels are joined with the preceding kana; for example, “もんだい” is split into “もん” and “だい”. A vowel that follows a particle begins the next word and is kept separate; for example, “君がいる” is split into “君”, “が”, “い” and “る”.
- English: one word is one unit. You can also split by letter.
- Korean: one syllable is one unit. You can also split by spaces.

### Adjusting individual units

| Purpose | Menu | Shortcut |
|---|---|---|
| Merge with the next unit, or merge all selected units into one | **Lyrics ▸ Segmentation ▸ Merge Units** | <kbd>M</kbd> |
| Merge with the previous unit | **Lyrics ▸ Segmentation ▸ Merge with Previous Unit** | <kbd>Shift</kbd>+<kbd>M</kbd> |
| Split a unit into several | **Lyrics ▸ Segmentation ▸ Split Unit…** | <kbd>S</kbd> |

To split a unit, move with <kbd>←</kbd> and <kbd>→</kbd>, press <kbd>Space</kbd> to select a split point, and press <kbd>Enter</kbd> to apply.

After merging, the time of the first unit is used. If the following units have times, they are listed and the program asks first.

### Splitting again

- **Lyrics ▸ Segmentation ▸ Re-segment Line by Rules…**
- **Lyrics ▸ Segmentation ▸ Re-segment All by Rules…**

A preview is shown before the change is applied. Lines that you adjusted by hand are not changed unless you select “Also Re-segment Manually Adjusted Lines”.

If you only want to join ん and drawn-out vowels with the preceding unit, use **Lyrics ▸ Segmentation ▸ Join ん and Drawn-out Vowels…**; the rest of the segmentation is not affected.

### Segmentation rules

Change the rules with **Lyrics ▸ Segmentation ▸ Segmentation Rules…**. Changes affect only lines that are split afterwards. To apply them to existing lines, split those lines again.

## Finding and replacing

- **Edit ▸ Find…** (<kbd>Ctrl</kbd>+<kbd>F</kbd>) and **Edit ▸ Replace…** (<kbd>Ctrl</kbd>+<kbd>H</kbd>) search the main lyrics, simultaneous lyrics, readings and translations.
- Press <kbd>F3</kbd> to find the next match, and <kbd>Shift</kbd>+<kbd>F3</kbd> to find the previous one.
- With “Ignore full/half width” selected, “A” and “Ａ” are treated as the same character.
- “Replace All…” lists every place that will change and applies the changes after you confirm.
- **Edit ▸ Go To…** (<kbd>Ctrl</kbd>+<kbd>G</kbd>) jumps to a line or a time.

## Source mode

**View ▸ Source Mode** (<kbd>Ctrl</kbd>+<kbd>/</kbd>) replaces the lyrics sheet with the original contents of the lyrics file, including every time tag, so that you can edit them directly. It is intended for users who are familiar with lyrics file formats.

1. Press <kbd>Ctrl</kbd>+<kbd>/</kbd> to switch, and edit the contents. Lines that cannot be parsed are highlighted.
2. Press <kbd>Ctrl</kbd>+<kbd>/</kbd> again to return to the lyrics sheet. The program first shows how many lines and time tags have changed. Select “Apply” to apply the changes, or “Discard Changes” to leave everything as it was.

> [!WARNING]
> The source contains only what the format can store. Anything the format cannot store, such as the segmentation, is lost when you apply the changes; it is listed in the confirmation.

## Undoing

**Edit ▸ Undo** (<kbd>Ctrl</kbd>+<kbd>Z</kbd>) and **Edit ▸ Redo** (<kbd>Ctrl</kbd>+<kbd>Y</kbd>) work for every change to the lyrics, including text, times, segmentation and all tidying features. After you close the file, changes can no longer be undone.
