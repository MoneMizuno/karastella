# Translations, Simultaneous Lyrics and Singers

Besides the main lyrics, a song can have translations, romanization, and other lyrics that are sung at the same time. Each of these is kept in its own **track** and shown below the corresponding main line in the lyrics sheet.

## Adding a translation

1. Select **Lyrics ▸ Track ▸ Add Translation Track…**. Enter the language of the translation in “Language”, for example `en` or `zh-Hant`, and select “Add”.
2. Open the “Translations” panel (**View ▸ Panels ▸ Translations**, or press <kbd>Ctrl</kbd>+<kbd>1</kbd> to switch to the “Text Prep” workspace).
3. Type the translation to the right of each main line, press <kbd>Enter</kbd> to finish, and press <kbd>↓</kbd> to move to the next line.

![The translation panel: the main lyrics on the left, the translation on the right](../images/en/ch8-1-translation.png "Entering a translation line by line in the “Translations” panel")

Translations use the times of the main lyrics and do not need to be tapped. If you need more than one translation, repeat these steps, and then choose which one to edit under “Track”.

Romanization works the same way; use **Lyrics ▸ Track ▸ Add Romanization Track…**.

### If the original file already contains translations

When you open a lyrics file, the program moves translations to a translation track automatically. If the result is wrong:

- If only a few lines are wrong, select them and move them to the right track with **Lyrics ▸ Move to Track**.
- If the whole song is wrong, use **Tools ▸ Convention Profiles ▸ Assign Roles per Group…** to specify which line of each group is the original text, the kana, the translation or the romanization.

### If translations belong to the wrong lines

Select the translation line, and use **Lyrics ▸ Pair with Line…** to specify the main line it belongs to. To assign a whole track again, use **Lyrics ▸ Track ▸ Re-align to Lines…**.

**Lyrics ▸ Track ▸ Make Translation Timing Follow Main Lyrics…** changes the times of the translation to match the main lyrics. Use it when a translation has old times that are out of sync with the main lyrics.

## Simultaneous lyrics

If two people sing different lyrics at the same time, or a harmony part has its own lyrics, put them in a simultaneous lyrics track. The desktop lyrics show both parts, each changing color on its own.

1. Select **Lyrics ▸ Track ▸ Add Simultaneous Lyrics Track…**. “Default part” is usually “Backing Vocals”.
2. Enter the lyrics: in the “Translations” panel, choose the simultaneous lyrics under “Track” and type next to the paired main line; or select existing lines in the lyrics sheet and move them with **Lyrics ▸ Move to Track**.
3. Click a line of the simultaneous lyrics in the lyrics sheet, and press <kbd>Ctrl</kbd>+<kbd>T</kbd> to tap. Simultaneous lyrics have their own times, separate from the main lyrics.

## Singers

For songs with several singers, you can mark who sings each line. The desktop lyrics show them in different colors.

1. Select **Lyrics ▸ Annotate ▸ Singer ▸ Manage Singers…**, select “Add…” to enter a name, and choose a color if you like. Otherwise a color is assigned automatically.
2. Select lines of lyrics, and choose the singer from **Lyrics ▸ Annotate ▸ Singer**. You can choose several singers for lines sung together.

Lines in a lyrics file that begin with a name and a colon are recognized as singers automatically when you open the file.

**Parts** mark lead vocals, backing vocals, ad-libs and unison singing; set them with **Lyrics ▸ Annotate ▸ Part**. **Lyrics ▸ Annotate ▸ Emphasis** marks the selected text, which the desktop lyrics underline by default. You can change the styles of backing vocals and emphasis in the settings of the desktop lyrics.

## Interludes

If there is a blank line (a line with a time but no text) between two lines, and the gap reaches the threshold (5 seconds by default), the desktop lyrics treat it as an interlude and show an indicator. If the result is not what you want, you can adjust it:

- **Lyrics ▸ Annotate ▸ Interlude ▸ Interlude Gap for This Song** specifies how many seconds a gap must last to count as an interlude.
- You can specify each blank line individually: select the line, and choose “Mark as Interlude” or “Not an Interlude” from **Lyrics ▸ Annotate ▸ Interlude**.

These settings are stored in the project file and on this computer. They are not written to the lyrics file.

## Managing tracks

- **Lyrics ▸ Track ▸ Track Settings…** changes the name, language and type.
- **Lyrics ▸ Track ▸ Delete Current Track…** removes the whole track. The main lyrics track cannot be deleted.
- To hide a translation, you do not need to delete it: clear it in **View ▸ Show Translation Tracks**. For simultaneous lyrics, use **View ▸ Show Simultaneous Lyrics Tracks**.
