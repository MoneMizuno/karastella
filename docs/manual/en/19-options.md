# Options

In Karastella Studio, select **Tools ▸ Options…** to open the options. Changes are stored only when you select “OK” or “Apply”. Select “Restore Page Defaults” to restore the defaults of the current page.

The desktop lyrics have their own settings; see [Appearance of the Desktop Lyrics](15-appearance.md).

## General

| Item | Description |
|---|---|
| Interface language | Traditional Chinese, Japanese, English or Korean. Takes effect after a restart |
| Working folder | Where files are saved. Select “Change…” to choose another folder; the change takes effect immediately |
| Autosave interval | 1 to 60 minutes; the default is 2 minutes |
| Write a log file (Studio) | Helps to find the cause of a problem. Log files are stored in the working folder and do not contain any lyrics |
| Startup workspace | The arrangement of panels used when the program starts |

## Appearance

| Item | Description |
|---|---|
| Appearance | Follow the system, light or dark |
| Preview position, look and size | How the live preview is displayed. With “Follow desktop lyrics”, it uses the settings of the desktop lyrics |
| Timeline wheel | What turning the wheel does in the timeline: scroll vertically, scroll horizontally or zoom |
| Timeline follows playhead | How the timeline scrolls during playback |

## Output

The starting point for exports. The items have the same meaning as in the export dialog; see [Exporting](11-export.md). The choices of the last export of the same lyrics and the notation of the original file take precedence over these settings.

## Editing

| Item | Description |
|---|---|
| Lyrics sheet font, base size and density | How the lyrics sheet is displayed |
| Show whitespace, whitespace style | Whether and how to mark spaces |
| Hear the position while dragging in the timeline (when stopped) | Plays the sound at the playhead while you drag it, which makes it easier to find a position |
| Rewind/forward step | The distance moved by <kbd>,</kbd> and <kbd>.</kbd> |
| Latin text split | Whether English and similar text is split by word or by letter |
| Segmentation rules | Whether the small っ, other small kana, long vowels and so on are joined with the preceding character. Only for lines segmented from now on |

## Tapping

| Item | Description |
|---|---|
| Pre-roll | How many seconds earlier playback starts. The default is 2 seconds |
| Extra stop at the line end when tapping word by word | One more tap at the end of each line sets its end time |
| Touch tap pad | The position of the tap buttons on touch screens |
| Tap Keys… | Changes the keys used for tapping |
| Gamepad | The buttons and the latency calibration of game controllers |

## Timing and Fill

| Item | Description |
|---|---|
| Auto-fill stall characters while tapping | While you tap, adds times to characters that have none while a sound is held |
| Fill lead offset | How much earlier than the next word the added time is |
| Detection gap | A time counts as missing only if the gap is longer than this |
| Safe rendering of untimed characters | Keeps the color at the previous word during display, without changing the file |
| Last unit cap | How long the last word lasts at most if the line has no end time |

## Other pages

| Page | Contents |
|---|---|
| Suggestions | Suggestions that are no longer shown; you can restore them here |
| Audio | The output device and the calibrated latency of each device |
| Conventions | What is recognized automatically when a lyrics file is opened, for example translations, singers and information lines |
| Song Metadata | The separator between artists, and the initial choices for batch cleanup |
| Lyrics Search | The order and the folders in which the desktop lyrics look for lyrics |
| Plug-ins | The list of plug-ins, which add support for more lyrics formats |
| Privacy | Explains that the program does not connect to the internet on its own |
| Desktop Lyrics | Opens the settings of the desktop lyrics |

## Plug-ins

With **Tools ▸ Plug-ins…** you can add plug-ins that support other lyrics formats. Plug-ins run in an isolated environment: they cannot read other files or connect to the network. Make sure that you trust the source before you add the folder that contains a plug-in; the plug-in is enabled after you restart Studio. You can disable plug-ins that you do not need in the list.
