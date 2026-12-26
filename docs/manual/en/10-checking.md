# Checking

The program checks the lyrics all the time and lists problems in the “Validation” panel. Look through it once before you export.

## Viewing problems

- Open **View ▸ Panels ▸ Validation**, or press <kbd>Ctrl</kbd>+<kbd>3</kbd> to switch to the “Proofreading” workspace.
- “Errors 0 / Warnings 0” in the status bar shows the current numbers of errors and warnings. Click it to open the panel.
- Double-click an item to jump to its position (**Tools ▸ Validation ▸ Go to Current Issue**). Press <kbd>F8</kbd> and <kbd>Shift</kbd>+<kbd>F8</kbd> to move to the next and previous problem.

| Type | Meaning |
|---|---|
| Error | Part of the file cannot be read correctly and was skipped or corrected |
| Warning | A time may be wrong and cause problems during playback |
| Info | For your information; playback is not affected |
| Suggestion | Something that can be improved but does not have to be |

The lyrics are checked automatically while you edit, so you do not need to start it yourself. **Tools ▸ Validation ▸ Validate Whole Song Now** (<kbd>F7</kbd>) checks the whole song again.

## Common problems

| Message | What to do |
|---|---|
| This time is earlier than the previous one | A word has an earlier time than the word before it, usually because of a wrong key press while tapping. Set it again. If it occurs throughout the song, use **Timing ▸ Fix Out-of-Order Time Tags…** |
| Two neighboring times are the same | The first word passes in an instant. Use **Timing ▸ Fix Zero-Gap Duplicate Tags…**, or tap again |
| The start is later than the explicit end | The end time of the line is too early. Adjust the end of the line |
| This line overlaps the previous line | A line starts before the previous one has ended. If this is not intended, use **Timing ▸ Align Line End to Next Line Start…** |
| Line start after first unit | Use **Timing ▸ Align Line Start to First Unit…** |
| Past the end of the song | A time is later than the end of the audio, usually because the audio and the lyrics are different versions |
| There are stall characters without time tags | Spaces or punctuation where a sound is held have no time. Use **Timing ▸ Stall-Character Fill ▸ Apply to All…** |
| This line has a kana line that is not aligned to units | The kana and the kanji do not match. See [Readings](07-readings.md) |
| Many players cannot read this time notation | The original file uses an unusual notation. Exporting it again changes it to the standard one |

> [!NOTE]
> A warning does not always need to be fixed. For example, in a song where two people take turns, it is correct for lines to overlap.

## Items you do not need

- For items of the type “Suggestion”: select the item, and use **Tools ▸ Validation ▸ Don't Show This Kind of Suggestion**. Suggestions of the same kind are no longer listed.
- If a recognition suggestion made when the file was opened does not apply, for example a suggestion to move a line to a simultaneous lyrics track: select the item, and use **Tools ▸ Validation ▸ Skip This Item**.
- **Tools ▸ Reset Dismissed Suggestions** brings back the kinds of suggestions you turned off. It does not bring back individual items you skipped; to do that, use **Edit ▸ Undo** after skipping.
- With **Tools ▸ Validation ▸ Filter** you can show only errors or warnings.
