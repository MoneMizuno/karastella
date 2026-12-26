# The Main Window

This chapter explains the parts of the Karastella Studio main window and how to arrange them for the task at hand.

## Overview

![The main window with areas numbered 1 to 7](../images/en/ch3-1-window.png "The main window (“Tapping” workspace)")

| No. | Area | Purpose |
|---|---|---|
| 1 | Menu bar | Every feature is in the menus. To open a menu with the keyboard, hold down <kbd>Alt</kbd> and press the underlined letter of its name. |
| 2 | Transport bar | Play, stop, rewind and forward, current time, speed, loop, tap mode, volume and the name of the audio file. |
| 3 | Lyrics sheet | Each row is one line of lyrics. Each cell is a unit, with its start time below; the last cell is the end time of the whole line. |
| 4 | Live preview | Shows the current lyrics in the style of the desktop lyrics. |
| 5 | Panels | “Properties”, “Readings”, “Translations” and “Validation” share the same place; select a tab to switch. |
| 6 | Timeline | The waveform of the audio and the position of every unit. The vertical line is the playhead. |
| 7 | Status bar | Results and error messages on the left; the format, output location, output device, number of problems, text size and file name on the right. “●” after the file name means that there are unsaved changes. |

> [!TIP]
> **Right-click anywhere**
>
> Right-click the lyrics sheet, the timeline, the preview, a panel or the status bar to see what you can do there. The commands are the same as in the menu bar.

## Selecting

Most features work on the current selection.

- Select a unit by clicking it. To select a continuous range, drag with the left mouse button, or hold down <kbd>Shift</kbd> and click another unit.
- Hold down <kbd>Ctrl</kbd> and click other units to add ranges that are not adjacent. Some features work only on one continuous range; in that case the status bar explains why. Press <kbd>Esc</kbd> to return to a single range.
- Click the “Start” column to select the start time of a line.
- With the keyboard, <kbd>←</kbd> and <kbd>→</kbd> move to the previous and next unit, and <kbd>↑</kbd> and <kbd>↓</kbd> to the previous and next line. Hold down <kbd>Shift</kbd> to extend the selection.
- **Edit ▸ Select Line** extends the selection to the whole line.

## Workspaces

A workspace is an arrangement of panels. Switch to the one that fits your current task instead of opening and closing panels one by one.

| Workspace | Shortcut | Suitable for | Arrangement |
|---|---|---|---|
| Text Prep | <kbd>Ctrl</kbd>+<kbd>1</kbd> | Pasting lyrics, editing text, segmentation, readings, translations | The “Text” panel on the right, “Readings” and “Translations” below |
| Tapping | <kbd>Ctrl</kbd>+<kbd>2</kbd> | Setting times | The live preview and the panels on the right, a taller timeline below |
| Proofreading | <kbd>Ctrl</kbd>+<kbd>3</kbd> | Checking the result and finding problems | A larger live preview on the right, the timeline and “Validation” below |

![The Text Prep workspace: the text of the whole song on the right and the reading panel below](../images/en/ch3-2-text.png "The “Text Prep” workspace")

- Drag the title of a panel to move it. If you drag it out of the window, it becomes a separate window that you can place on another display.
- Reopen a closed panel from **View ▸ Panels**.
- Save your own arrangement with **View ▸ Workspace ▸ Save Current Layout…**. With **View ▸ Workspace ▸ Manage…** you can rename and delete workspaces or choose the one used at startup.
- **View ▸ Workspace ▸ Reset Current Workspace** restores the original arrangement.

## Live preview

The live preview shows the current lyrics in the style of the desktop lyrics and reflects your edits and taps immediately. The following settings are in **View ▸ Live Preview**, and also in the menu that appears when you right-click the preview.

| Item | Description |
|---|---|
| Style | Transparent karaoke or windowed |
| Location | On the right, at the top, or hidden |
| Appearance | “Follow Desktop Lyrics” uses the same fonts and colors; “Independent Settings” lets you choose others; “Compact Strip (Current and Next Line)” takes up the least space |
| Font size | “Fit the Preview” scales automatically; you can also use a fixed scale or the size of the desktop lyrics |
| Show translation | Whether to show the translation as well |

## Text size and appearance

- Hold down <kbd>Ctrl</kbd> and turn the mouse wheel to change the size of the area under the pointer: the text size in the lyrics sheet, or the visible time range in the timeline. With the keyboard, use <kbd>Ctrl</kbd>+<kbd>+</kbd> and <kbd>Ctrl</kbd>+<kbd>-</kbd>; <kbd>Ctrl</kbd>+<kbd>0</kbd> restores the original size.
- **View ▸ Text Size** changes only the lyrics sheet and the text panel.
- **View ▸ Appearance** offers “Follow System”, “Light” and “Dark”.
- **View ▸ Visible Whitespace** marks the spaces in the lyrics, which makes it easy to find unnecessary ones.
- **View ▸ Lyrics Sheet Columns** shows or hides the “Start Time” and “Singer” columns. **View ▸ Status Bar Fields** chooses what the status bar shows.
- **View ▸ Time Format** switches between minutes and seconds, or seconds only.

## Interface language

On the “General” page of **Tools ▸ Options…**, you can switch between Traditional Chinese, Japanese, English and Korean. Restart the program after changing the language.
