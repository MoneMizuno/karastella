# How Lyrics Are Found

When a song is played, the desktop lyrics look for its lyrics in the following order and stop at the first match:

1. **Working folder**: a lyrics file with the same name as the audio file. Only the top level is searched.
2. **Next to the audio file (same name)**: a lyrics file with the same name in the same folder as the audio file.
3. **Lyrics folders**: folders that you specify, with or without their subfolders.
4. **Embedded lyrics**: the lyrics tag in the audio file.

For example, `song.lrc` is looked for when `song.flac` is played. In the lyrics folders, lyrics files named “artist - title” are matched as well.

## Specifying a lyrics folder

1. Open the “Lyrics Search” page in the desktop lyrics settings.
2. Under “Lyrics folders”, select “Add…” to choose a folder, and select “Include Subfolders” if necessary.

On the same page you can change the search order or turn off locations that you do not need.

## If the file names are not exactly the same

- Uppercase and lowercase letters, full-width and half-width characters, and extra spaces are ignored.
- With “Fuzzy file name matching” selected, notes in parentheses are ignored in a second comparison. For example, `song (Remastered).flac` matches `song.lrc`.

## If the wrong lyrics are shown

Choose “Choose Lyrics…” from the menu of the notification area icon, and select the correct file from the files that were found. From then on, that file is used for this song.

If the correct file is not in the list, give it the same name as the audio file, place it next to the audio file, in the working folder or in a lyrics folder, and choose “Find Lyrics Again”.

When a lyrics file is changed, the desktop lyrics reload it automatically. If they do not, choose “Find Lyrics Again”.

## If the lyrics are out of sync

| Situation | What to do |
|---|---|
| Only this song is out of sync | Use “Timing Adjustment” in the menu of the notification area icon. A positive value makes the lyrics later |
| Every song is off by the same amount | Adjust “Global time offset” on the “Timing” page of the settings |
| Only one player is out of sync | Adjust the time offset of that player on the “Timing” page of the settings |

If you do not know the amount, use “Tap to Align” in “Timing Adjustment”: select the button at the moment the next line begins, and the program works out the amount.

The adjustment returns to zero when the song changes. If you choose “Remember for This Song”, it is applied automatically the next time you play the same song. None of these adjustments changes the lyrics file. To correct the lyrics file itself, choose “Open Current Lyrics in Editor”.

## If characters appear in the form of another region

Some characters are written differently in Chinese and Japanese. The program chooses the form according to the lyrics. If the result is wrong, specify Japanese, Traditional Chinese or Simplified Chinese with “Han Characters in This Song” in the menu of the notification area icon.
