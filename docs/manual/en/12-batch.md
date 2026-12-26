# Batch Processing

This chapter explains how to process many files at once. None of the three features changes the original files: by default, the results are written to a subfolder of the working folder.

## Converting many files

1. Select **Tools ▸ Batch Convert…**.
2. Select “Add Files…” or “Add Folder…”. If “Include subfolders” is selected, the files in subfolders are added as well.
3. Choose “Output format” and the output folder.
4. Under “When the name exists”, choose “Save with a number”, “Skip” or “Replace”.
5. Select “Start”.

The result of each file is shown in the “Status” column. “Done (with losses)” means that some information cannot be stored in the chosen format; the “Details” column lists what was lost. You can stop at any time, and files that are already finished are kept.

By default, “Encoding” follows the original file. If you choose an encoding other than UTF-8, characters that it cannot represent become `?`; they are listed in the “Details” column.

If a file shows “Format not recognized” or garbled text, right-click it, choose “Set Encoding…”, and try again.

## Cleaning up song information

**Tools ▸ Batch Clean Up Song Metadata…** makes the notation of several lyrics files consistent, for example full-width or half-width colons, the separator between artists, and labels such as “Lyrics” and “Music”.

1. Add files, and choose what to make consistent.
2. Select a file to see what will change.
3. Select “Start”.

The lyrics and the times are not changed.

## Aligning versions of a song

If you have several lyrics files for the same song, for example a full version and a TV version, **Tools ▸ Align Versions of a Song…** makes their titles, artists and credits consistent.

1. Add the files. The program groups files with the same title. If a file is in the wrong group, right-click it to move it to another one.
2. For each field that differs between the versions, all variants are listed; choose the one to use. Fields that are missing in a version are filled in automatically.
3. Select “Apply”.

The lyrics and the times are not changed.
