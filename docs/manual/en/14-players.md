# Connecting a Player

Karastella Lyrics follows your player to show the lyrics. The player needs a plug-in that reports the current song and position.

## Supported players

| Player | Version |
|---|---|
| foobar2000 | 2.x (32-bit and 64-bit) |
| AIMP | 5.x (64-bit) |
| Winamp | 5.9 |
| VLC | 3.0 (64-bit). VLC 4 is not supported |

## Installing with the installer (recommended)

Run the Karastella installer, and select your players on the “Player plug-ins” page. If Karastella is already installed, run the installer again to add the plug-ins.

- Close the players before you install.
- foobar2000 shows its own confirmation window. Select “Yes”, and restart foobar2000 when asked.
- If a player is not found, select “Browse...” and choose the folder that contains it. This also works for portable players.

## Installing by hand

The portable version has no installer, so you copy the plug-in files yourself. On the “Players” page of the desktop lyrics settings, select a player and then “Open Plug-in Folder” to find the files.

### foobar2000

1. In foobar2000, open **File › Preferences › Components**.
2. Drag `foo_karastella.fb2k-component` to the list, and select “OK”.
3. Restart foobar2000.

### AIMP

1. Close AIMP.
2. Copy the `aimp_karastella` folder to `Plugins` in the AIMP folder.
3. Start AIMP.

### Winamp

1. Close Winamp.
2. Copy `gen_karastella.dll` to `Plugins` in the Winamp folder.
3. Start Winamp.

### VLC

1. Close VLC.
2. Copy `libkarastella_plugin.dll` to `plugins\control` in the VLC folder.
3. Update the plug-in list of VLC: right-click the “Start” button, choose “Terminal (Admin)”, enter the following command, and press <kbd>Enter</kbd>. If VLC is installed in another location, change both paths.

   ```powershell
   & "C:\Program Files\VideoLAN\VLC\vlc-cache-gen.exe" "C:\Program Files\VideoLAN\VLC\plugins"
   ```
4. Start VLC, open **Tools › Preferences**, change “Show settings” in the lower-left corner to “All”, and select Karastella under **Interface › Control interfaces**.

## Checking the connection

1. Start Karastella Lyrics and your player, and play a song that has a lyrics file. In the editor, you can also use **Tools ▸ Launch Desktop Lyrics**.
2. Right-click the icon in the notification area. The current song and its source are shown at the top of the menu.

If several players are open, the desktop lyrics follow the one that started playing most recently. To always use a certain player, choose it under “Source Player” in the menu of the notification area icon.

> [!NOTE]
> **If your player runs as administrator**
>
> Karastella Lyrics must also run as administrator; otherwise the two cannot communicate. Normally neither of them needs administrator permission.

If no lyrics are shown, see [Troubleshooting](20-troubleshooting.md).
