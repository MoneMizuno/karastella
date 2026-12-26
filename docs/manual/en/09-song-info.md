# Song Information

A lyrics file can store the title, singers, album and credits of a song. Players and the desktop lyrics use this information to identify the song.

## Editing the song information

1. Select **Lyrics ▸ Song Metadata ▸ Edit Song Metadata…**.
2. Enter “Title”, “Artists” and “Album”. If there are several artists, enter one per line.
3. Enter lyricists, composers, arrangers and so on under “Credits”; select “New row” to add each item.
4. Select “Apply”.

Many lyrics files show the title and the songwriters as lyrics at the beginning. If you select “Also update display lines”, these lines are corrected as well, and their times stay the same.

## If the title is written in two ways

The title stored in the file may differ from the one shown on the screen; for example, one of them may include a subtitle.

- **Lyrics ▸ Song Metadata ▸ Sync [ti] and Display Title…** changes the title tag to match the displayed title.
- **Lyrics ▸ Song Metadata ▸ Fill ar/al from Info Block…** fills in the artist tag from the singers shown at the beginning.

## Information lines and end markers

Lines that are not lyrics, such as the title and the songwriters, are left out of validation and tapping once they are marked as information lines, and the desktop lyrics display them differently. They are recognized automatically when you open a file. To correct them:

- Select the line, and use **Lyrics ▸ Annotate ▸ Info Line**.
- For text such as “END” at the end of the lyrics, use **Lyrics ▸ Annotate ▸ End Marker**.

## Marker symbols in old lyrics files

Some old lyrics files use symbols such as ◆, ■ and ➡ to mark spaces or split points. **Lyrics ▸ Song Metadata ▸ Clear Legacy Markers…** removes these symbols. For symbols that mark split points, the units can be split at the same time.

## Other notes

- A lyrics file without tags can be edited and played normally. The “Validation” panel mentions it as “Info”, which you can ignore.
- To make several lyrics files consistent at once, see [Batch processing](12-batch.md).
