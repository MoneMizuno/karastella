# Exporting

Exporting writes the lyrics you are editing to a file that players and other programs can read.

## Choosing a format

| Purpose | Recommended format |
|---|---|
| Desktop lyrics, or players that support word-by-word display | A2 LRC |
| Players that display only whole lines | Simple LRC |
| Japanese karaoke software | タイムタグ仕様書 (time-tag specification) |
| Video players and video editing | SRT |
| Video on web pages | WebVTT |
| Karaoke effects made with subtitle software | ASS |

If you are not sure, choose **A2 LRC**. Most players that display only whole lines can open it as well, but some may show the time tags as text; in that case, use Simple LRC.

## Exporting a file

1. Select **File ▸ Export a Copy…** (<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>E</kbd>).
2. Choose “Format”, and check the location in “File”. Files can be written only to the working folder.
3. Read the description at the bottom. Information that will be lost is listed item by item, for example the times of the words.
4. Select “Export”. If a file with the same name exists, the program asks whether to replace it.

> [!WARNING]
> **If word times will not be kept**
>
> If the chosen format cannot store the times of the words, the program asks first, and the default button is “Cancel”. After you confirm once, it does not ask again as long as you keep exporting the same lyrics in the same format.

### Main options

| Option | Description |
|---|---|
| Reading | How to write the readings, or whether to leave them out |
| Translation | “Inline (bilingual)” writes the translation to the same file; “Separate translation file” writes it to another file |
| Decimals | The precision of the times. “Auto” is suitable in most cases |
| Encoding | UTF-8 is suitable in most cases. Change it only for old programs that do not support Unicode. Characters that the chosen encoding cannot represent become `?`; the program asks before it exports them |
| Global offset | “Keep as offset tag” or “Apply to times”. Choose the latter if your player does not support offset tags |

The dialog starts with the choices of the last export of these lyrics. For the first export, it follows the notation of the original file.

## Always exporting to the same file

1. When you export, select “Make this the main output”.
2. From then on, just press <kbd>Ctrl</kbd>+<kbd>E</kbd> (**File ▸ Export**) to write the file with the same settings, without a dialog.

The status bar shows the current main output; click it to change it (**File ▸ Output Settings…**). If the file was changed by another program after the last export, the program shows the dialog instead, so that nothing is overwritten by mistake.

> [!TIP]
> **Watching the desktop lyrics while you edit**
>
> While the desktop lyrics are open, press <kbd>Ctrl</kbd>+<kbd>E</kbd> to export, and they are updated immediately.

## Letting the desktop lyrics find the file

If the lyrics file has the same name as the audio file, the desktop lyrics find it automatically, for example `song.lrc` for `song.flac`. The export dialog suggests the name of the audio file, and tells you whether the desktop lyrics can find the file.

## Changing the defaults

- “Save as Preferred…” stores the current choices as the starting point for all songs.
- Detailed settings are on the “Output” page of **Tools ▸ Options…**.
