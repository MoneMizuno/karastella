# Command-Line Tool

You can use `karastella.exe` in the program folder from Command Prompt or PowerShell. It is suitable for scripts. Its messages are in English.

The following examples assume that you are in the folder that contains the lyrics files and that the program folder has been added to `PATH`. Otherwise, enter the full path.

## Checking the format

```
karastella detect song.lrc
```

Shows the format and encoding of the file.

## Converting a file

```
karastella convert --to srt -o song.srt song.lrc
```

The output file is written to the current folder. To write to another location, specify the working folder with `--workdir`:

```
karastella convert --workdir D:\Lyrics --to a2 -o song.lrc song.kra
```

| Format | Code |
|---|---|
| A2 LRC | `a2` |
| Simple LRC | `simple` |
| タイムタグ仕様書 (time-tag specification) | `spec` |
| LRC ([mm:ss.xxx]) | `dot` |
| SRT, WebVTT, ASS | `srt`, `vtt`, `ass` |

## Converting many files

```
karastella batch --to a2 --outdir converted "*.lrc"
```

Converts all `.lrc` files in the current folder to A2 LRC and writes them to the `converted` folder.

## Validating a file

```
karastella validate song.lrc
```

Lists the problems in the file. With `--fail-on warning`, an error code is returned if there is any warning, which is useful for automated checks.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Success |
| 1 | A file could not be processed |
| 2 | Invalid arguments |
| 3 | Internal error |
| 4 | Validation failed |

For all parameters, run `karastella --help`.
