; Karastella 的安裝程式（Inno Setup 6；docs/design/branding.md §3、§4）。由 `cargo xtask release` 編譯，不要直接改輸出。
;   ISCC /DSourceDir=<發行資料夾> /DAppVersion=0.1.0-alpha.N /DFileVersion=0.1.0.N /DOutputDir=<輸出> karastella.iss
;
; - 只裝給目前使用者（不要系統管理員）：%LOCALAPPDATA%\Programs\Karastella\（§3.1）。
;   從改名前的版本（Programs\Kotonoha\）更新：裝到新位置、外掛記錄搬過來、舊位置裡屬於程式的檔刪掉
;   （fonts\、settings\ 這兩個可能有你自己的檔，不動；清空了才刪資料夾）、舊名稱的捷徑與檔案類型拿掉。
;   你自己選過別的位置的，照舊裝在那裡。
; - 會寫的東西只有：程式資料夾、開始選單的捷徑、（選了才有）桌面捷徑、（選了才有）.kstproj（含改名前的 .ktnproj）／.lrc 的檔案類型
;   （HKCU\Software\Classes）、解除安裝的登錄項目與 unins000.*。不改 PATH、不裝服務、不建排程，開機啟動預設不加（勾選才建立）、
;   不寫設定資料夾、不碰工作目錄（§3.1「不做」）。
; - 程式開著時請你先關掉，不強制結束（AppMutex＝啟動程式拿著的 mutex；§3.2）。
; - 覆蓋安裝先清掉 runtime\、app\、i18n\、adapters\、licenses\，裝出來的組合就是閘門掃過的組合（§3.2）。
; - 解除安裝只刪裝的檔；設定資料夾問你要不要一起刪（預設不刪）；工作目錄一律不碰（§3.3）。
; - 介面語言：繁中（自己翻的訊息檔，PV-120）、英文、日文、韓文；照 Windows 的介面語言自動選。
; - 播放器外掛：「播放器外掛」頁列出找得到的播放器，預設都不勾（之前裝過的照記錄預先勾）。
;   foobar2000 交給 foobar2000 自己裝（`foobar2000.exe /addcomponent <.fb2k-component>`）；Winamp、VLC、AIMP 由 karastella-adapters.exe 複製，
;   要系統管理員時只提升它（UAC 問一次）。裝了什麼記在 {app}\installed-adapters.json；解除安裝只刪記錄裡、沒被換過的檔。
;   靜默安裝：/ADAPTERS=winamp,vlc,aimp（foobar2000 會開視窗，靜默時不裝）；/ADAPTERDIR_<播放器>=<資料夾> 指定位置。

#ifndef SourceDir
  #error 要用 /DSourceDir=<發行資料夾> 編譯
#endif
#ifndef AppVersion
  #define AppVersion "0.1.0-alpha.0"
#endif
#ifndef FileVersion
  #define FileVersion "0.1.0.0"
#endif
#ifndef FontFiles
  #error 要用 /DFontFiles=<發行資料夾>.fonts.iss 編譯（tools/release.py 產生）
#endif
#ifndef OutputDir
  #define OutputDir "."
#endif

[Setup]
; AppId 一旦發行就不能改（覆蓋安裝、解除安裝靠它認出同一個程式）
AppId={{63FE4EC2-39B0-44B2-BB34-63DFC0976162}
AppName=Karastella
AppVersion={#AppVersion}
AppVerName=Karastella {#AppVersion}
AppPublisher=Karastella Project
VersionInfoVersion={#FileVersion}
VersionInfoProductVersion={#FileVersion}
VersionInfoProductTextVersion={#AppVersion}
VersionInfoCompany=Karastella Project
VersionInfoDescription=Karastella Setup
; 位置：改名前的預設位置（Programs\Kotonoha）換成新的，你自己選的位置照舊（[Code] 的 InitialDir）
DefaultDirName={code:InitialDir}
UsePreviousAppDir=no
DefaultGroupName=Karastella
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
; 改名前的版本開著時也要先關（舊的互斥鎖名稱；branding §4）
AppMutex=Karastella.Studio.Running,Karastella.Lyrics.Running,Kotonoha.Studio.Running,Kotonoha.Lyrics.Running
; 不用 Restart Manager 去關別的程式（未存變更要由程式自己處理；§3.2）
CloseApplications=no
RestartApplications=no
ChangesAssociations=yes
UninstallDisplayName=Karastella
UninstallDisplayIcon={app}\Karastella Studio.exe
; 安裝程式自己的圖示（E 星空掃光，gui-style §8；tools/make_icons.py）
SetupIconFile=..\..\apps\karastella_qt\icons\studio.ico
WizardStyle=modern
ShowLanguageDialog=auto
OutputDir={#OutputDir}
OutputBaseFilename=Karastella-Setup-{#AppVersion}
Compression=lzma2/max
SolidCompression=yes

[Languages]
; 繁中：Inno 官方沒附，用自己翻的（release/installer/ChineseTraditional.isl，PV-120 暫定）
Name: "zhtw"; MessagesFile: "ChineseTraditional.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ja"; MessagesFile: "compiler:Languages\Japanese.isl"
; 韓文：Inno 官方附的語言檔；介面的韓文是測試版的翻譯（PV-118，待校對）
Name: "ko"; MessagesFile: "compiler:Languages\Korean.isl"

[CustomMessages]
; 元件（明體、黑體字型包預設勾、可以不裝，頁上不多說明）
zhtw.TypeFull=完整安裝
en.TypeFull=Full installation
ja.TypeFull=フル インストール
ko.TypeFull=전체 설치
zhtw.TypeCustom=自訂安裝
en.TypeCustom=Custom installation
ja.TypeCustom=カスタム インストール
ko.TypeCustom=사용자 지정 설치
zhtw.CompMain=Karastella 主程式
en.CompMain=Karastella
ja.CompMain=Karastella 本体
ko.CompMain=Karastella 본체
zhtw.CompMincho=明體字型包
en.CompMincho=Mincho (serif) font pack
ja.CompMincho=明朝体フォント パック
ko.CompMincho=명조체 글꼴 팩
zhtw.CompGothic=黑體字型包
en.CompGothic=Gothic (sans-serif) font pack
ja.CompGothic=ゴシック体フォント パック
ko.CompGothic=고딕체 글꼴 팩
zhtw.TaskDesktop=建立 Karastella Studio 的桌面捷徑
en.TaskDesktop=Create a desktop shortcut for Karastella Studio
ja.TaskDesktop=Karastella Studio のデスクトップ ショートカットを作成する
ko.TaskDesktop=Karastella Studio 바탕 화면 바로 가기 만들기
zhtw.TaskLyricsDesktop=建立 Karastella Lyrics（桌面歌詞）的桌面捷徑
en.TaskLyricsDesktop=Create a desktop shortcut for Karastella Lyrics (desktop lyrics)
ja.TaskLyricsDesktop=Karastella Lyrics（デスクトップ歌詞）のデスクトップ ショートカットを作成する
ko.TaskLyricsDesktop=Karastella Lyrics(데스크톱 가사) 바탕 화면 바로 가기 만들기
zhtw.TaskLyricsStartup=登入 Windows 時自動啟動 Karastella Lyrics（桌面歌詞）
en.TaskLyricsStartup=Start Karastella Lyrics (desktop lyrics) when you sign in to Windows
ja.TaskLyricsStartup=Windows にサインインしたときに Karastella Lyrics（デスクトップ歌詞）を起動する
ko.TaskLyricsStartup=Windows에 로그인할 때 Karastella Lyrics(데스크톱 가사) 자동 시작
zhtw.TaskProject=用 Karastella Studio 開啟 Karastella 專案（.kstproj）
en.TaskProject=Open Karastella projects (.kstproj) with Karastella Studio
ja.TaskProject=Karastella のプロジェクト（.kstproj）を Karastella Studio で開く
ko.TaskProject=Karastella 프로젝트(.kstproj)를 Karastella Studio로 열기
zhtw.TaskLrc=把 Karastella Studio 加進歌詞檔（.lrc）的「開啟檔案」清單
en.TaskLrc=Add Karastella Studio to "Open with" for lyric files (.lrc)
ja.TaskLrc=歌詞ファイル（.lrc）の「プログラムから開く」に Karastella Studio を追加する
ko.TaskLrc=가사 파일(.lrc)의 '연결 프로그램'에 Karastella Studio 추가
zhtw.GroupFiles=檔案類型：
en.GroupFiles=File types:
ja.GroupFiles=ファイルの種類:
ko.GroupFiles=파일 형식:
zhtw.ProjectType=Karastella 專案
en.ProjectType=Karastella project
ja.ProjectType=Karastella プロジェクト
ko.ProjectType=Karastella 프로젝트
zhtw.LrcType=歌詞（LRC）
en.LrcType=Lyrics (LRC)
ja.LrcType=歌詞（LRC）
ko.LrcType=가사(LRC)
zhtw.LrcHint=已經把 Karastella Studio 加進 .lrc 檔的「開啟檔案」清單。預設的應用程式只能由您自己在 Windows 裡選：在 .lrc 檔上按右鍵 →「開啟檔案」→「選擇其他應用程式」，或到「設定 > 應用程式 > 預設應用程式」。您目前的預設應用程式沒有被變更。
en.LrcHint=Karastella Studio was added to "Open with" for .lrc files. Windows lets only you choose the default app: right-click a .lrc file, choose "Open with" > "Choose another app", or use Settings > Apps > Default apps. Your current default app was not changed.
ja.LrcHint=.lrc ファイルの「プログラムから開く」に Karastella Studio を追加しました。既定のアプリは Windows の設定でご自身が選びます（.lrc ファイルを右クリック >「プログラムから開く」>「別のプログラムを選択」、または 設定 > アプリ > 既定のアプリ）。今の既定のアプリは変更していません。
ko.LrcHint=.lrc 파일의 '연결 프로그램'에 Karastella Studio를 추가했습니다. 기본 앱은 Windows에서 직접 선택해야 합니다. .lrc 파일을 마우스 오른쪽 단추로 클릭하고 '연결 프로그램' > '다른 앱 선택'을 고르거나, 설정 > 앱 > 기본 앱에서 바꿀 수 있습니다. 현재 기본 앱은 바뀌지 않았습니다.
zhtw.AskSettings=要一併刪除 Karastella 的設定（%1）嗎？%n%n您的工作目錄與歌詞檔一律不會被刪除。
en.AskSettings=Also delete your Karastella settings (%1)?%n%nYour working folder and your lyric files are never deleted.
ja.AskSettings=Karastella の設定（%1）も削除しますか？%n%n作業フォルダーと歌詞ファイルは削除しません。
ko.AskSettings=Karastella 설정(%1)도 삭제하시겠습니까?%n%n작업 폴더와 가사 파일은 삭제하지 않습니다.
zhtw.PlayersTitle=播放器外掛
en.PlayersTitle=Player plug-ins
ja.PlayersTitle=プレーヤーのプラグイン
ko.PlayersTitle=플레이어 플러그인
zhtw.PlayersDesc=要讓哪些播放器把播放的曲目與位置送給 Karastella 桌面歌詞？
en.PlayersDesc=Which players should send the playing track and position to Karastella Lyrics?
ja.PlayersDesc=どのプレーヤーから再生中の曲と位置を Karastella Lyrics に送りますか？
ko.PlayersDesc=어떤 플레이어에서 재생 중인 곡과 위치를 Karastella Lyrics로 보낼까요?
zhtw.PlayersNote=勾選要安裝外掛的播放器。找不到的可以按「瀏覽...」指定播放器的資料夾。播放器在 Program Files 時，會跳一次系統管理員的權限確認（只用在複製外掛）。之後也可以在桌面歌詞設定的「播放器」頁照說明自己裝。
en.PlayersNote=Select the players to install a plug-in for. Use Browse... to point to a player that was not found. Players in Program Files need administrator permission once (used only to copy the plug-in). You can also install plug-ins later by following the Players page in the Karastella Lyrics settings.
ja.PlayersNote=プラグインを入れるプレーヤーを選んでください。見つからないプレーヤーは「参照...」でフォルダーを指定できます。Program Files にあるプレーヤーには、プラグインのコピーのためだけに管理者の確認が 1 回表示されます。あとから Karastella Lyrics の設定の「プレーヤー」ページの説明どおりに入れることもできます。
ko.PlayersNote=플러그인을 설치할 플레이어를 선택하십시오. 찾지 못한 플레이어는 '찾아보기...'로 폴더를 지정할 수 있습니다. Program Files에 있는 플레이어는 플러그인 복사를 위해서만 관리자 확인이 한 번 표시됩니다. 나중에 Karastella Lyrics 설정의 '플레이어' 페이지 안내에 따라 직접 설치할 수도 있습니다.
zhtw.PlayerBrowse=瀏覽(&B)...
en.PlayerBrowse=&Browse...
ja.PlayerBrowse=参照(&B)...
ko.PlayerBrowse=찾아보기(&B)...
zhtw.PlayerNotFound=找不到（可以按「瀏覽...」指定）
en.PlayerNotFound=Not found (use Browse... to choose its folder)
ja.PlayerNotFound=見つかりません（「参照...」で指定できます）
ko.PlayerNotFound=찾을 수 없음('찾아보기...'로 지정할 수 있습니다)
zhtw.PlayerVlc4=VLC 4 還不支援（只支援 VLC 3.0.x）
en.PlayerVlc4=VLC 4 is not supported yet (VLC 3.0.x only)
ja.PlayerVlc4=VLC 4 には未対応です（VLC 3.0.x のみ）
ko.PlayerVlc4=VLC 4는 아직 지원하지 않습니다(VLC 3.0.x만 지원)
zhtw.PlayerWrongDir=這個資料夾裡沒有 %1。請選播放器安裝的資料夾。
en.PlayerWrongDir=%1 was not found in this folder. Choose the folder the player is installed in.
ja.PlayerWrongDir=このフォルダーに %1 がありません。プレーヤーをインストールしたフォルダーを選んでください。
ko.PlayerWrongDir=이 폴더에 %1이(가) 없습니다. 플레이어가 설치된 폴더를 선택하십시오.
zhtw.PlayerPickFolder=選擇 %1 的資料夾
en.PlayerPickFolder=Choose the %1 folder
ja.PlayerPickFolder=%1 のフォルダーを選択
ko.PlayerPickFolder=%1 폴더 선택
zhtw.PlayerResultTitle=播放器外掛：
en.PlayerResultTitle=Player plug-ins:
ja.PlayerResultTitle=プレーヤーのプラグイン:
ko.PlayerResultTitle=플레이어 플러그인:
zhtw.PlayerOk=%1：已安裝。
en.PlayerOk=%1: installed.
ja.PlayerOk=%1: インストールしました。
ko.PlayerOk=%1: 설치했습니다.
zhtw.PlayerFb2k=foobar2000：已交給 foobar2000。請在它跳出的視窗按「Yes」安裝元件，再按「OK」並照提示重新啟動 foobar2000。
en.PlayerFb2k=foobar2000: handed to foobar2000. In its window, click Yes to install the component, then OK, and restart foobar2000 when asked.
ja.PlayerFb2k=foobar2000: foobar2000 に渡しました。表示されるウィンドウでコンポーネントのインストールを確認してください。
ko.PlayerFb2k=foobar2000: foobar2000에 넘겼습니다. 표시되는 창에서 구성 요소 설치를 확인하십시오.
zhtw.PlayerRunning=%1：播放器正在執行，沒有安裝。請關掉播放器後，在桌面歌詞設定的「播放器」頁照說明安裝，或再執行一次安裝程式。
en.PlayerRunning=%1: the player is running, so nothing was installed. Close it, then follow the Players page in the Karastella Lyrics settings or run Setup again.
ja.PlayerRunning=%1: プレーヤーが実行中のためインストールしませんでした。プレーヤーを閉じてから、Karastella Lyrics の設定の「プレーヤー」ページの説明どおりに入れるか、もう一度セットアップを実行してください。
ko.PlayerRunning=%1: 플레이어가 실행 중이어서 설치하지 않았습니다. 플레이어를 닫은 다음 Karastella Lyrics 설정의 '플레이어' 페이지 안내에 따라 설치하거나 설치 프로그램을 다시 실행하십시오.
zhtw.PlayerConflict=%1：外掛資料夾裡已經有同名、但不是 Karastella 的檔，沒有覆寫。
en.PlayerConflict=%1: a file with the same name that is not from Karastella is already there; it was not overwritten.
ja.PlayerConflict=%1: 同じ名前の Karastella 以外のファイルがすでにあるため、上書きしませんでした。
ko.PlayerConflict=%1: 이름이 같은 Karastella가 아닌 파일이 이미 있어 덮어쓰지 않았습니다.
zhtw.PlayerDenied=%1：沒有取得系統管理員的權限，沒有安裝。
en.PlayerDenied=%1: administrator permission was not given, so nothing was installed.
ja.PlayerDenied=%1: 管理者の許可が得られなかったため、インストールしませんでした。
ko.PlayerDenied=%1: 관리자 권한을 받지 못해 설치하지 않았습니다.
zhtw.PlayerCache=%1：外掛裝好了，但 VLC 的外掛清單沒有更新，VLC 暫時不會載入它。請以系統管理員身分執行 VLC 資料夾裡的 vlc-cache-gen.exe（參數是 VLC 的 plugins 資料夾），或照 Karastella Studio「說明 ▸ 使用說明」的播放器外掛一節操作。
en.PlayerCache=%1: the plug-in is installed, but VLC's plug-in cache was not updated, so VLC will not load it yet. Run vlc-cache-gen.exe in the VLC folder as administrator (with VLC's plugins folder as the argument), or follow the player plug-ins section in Karastella Studio (Help > Contents).
ja.PlayerCache=%1: プラグインは入りましたが、VLC のプラグインキャッシュが更新されなかったため、VLC はまだ読み込みません。VLC のフォルダーにある vlc-cache-gen.exe を管理者として実行するか（引数は VLC の plugins フォルダー）、Karastella Studio の「ヘルプ ▸ 使い方」のプレーヤーのプラグインの節に従ってください。
ko.PlayerCache=%1: 플러그인은 설치되었지만 VLC의 플러그인 캐시가 갱신되지 않아 VLC가 아직 불러오지 않습니다. VLC 폴더의 vlc-cache-gen.exe를 관리자 권한으로 실행하거나(인수는 VLC의 plugins 폴더), Karastella Studio의 '도움말 ▸ 사용 설명'에서 플레이어 플러그인 항목을 따르세요.
zhtw.PlayerFailed=%1：安裝失敗（代碼 %2）。
en.PlayerFailed=%1: installation failed (code %2).
ja.PlayerFailed=%1: インストールに失敗しました（コード %2）。
ko.PlayerFailed=%1: 설치하지 못했습니다(코드 %2).
zhtw.UninstPlayersLeft=有些播放器外掛沒有刪掉（播放器正在執行、沒有權限，或檔案被換過）。記錄留在 %1。
en.UninstPlayersLeft=Some player plug-ins were not removed (the player is running, permission was not given, or the file was replaced). The record stays in %1.
ja.UninstPlayersLeft=一部のプレーヤーのプラグインを削除できませんでした（プレーヤーが実行中、許可がない、またはファイルが置き換えられています）。記録は %1 に残します。
ko.UninstPlayersLeft=일부 플레이어 플러그인을 삭제하지 못했습니다(플레이어 실행 중, 권한 없음, 또는 파일이 바뀜). 기록은 %1에 남겨 둡니다.
zhtw.OldFolderLeft=已移到新的位置。舊的程式資料夾裡還有您自己放的檔案（fonts 或 settings 資料夾），沒有刪除：%1
en.OldFolderLeft=The program has moved to a new location. The old program folder still contains files you added (the fonts or settings folder); it was not deleted: %1
ja.OldFolderLeft=新しい場所に移動しました。以前のプログラムフォルダーには追加されたファイル（fonts または settings フォルダー）が残っているため、削除していません：%1
ko.OldFolderLeft=새 위치로 옮겼습니다. 이전 프로그램 폴더에 직접 추가한 파일(fonts 또는 settings 폴더)이 남아 있어 삭제하지 않았습니다: %1
zhtw.UninstPlayersRunning=要刪除播放器外掛，請先關掉播放器，再按「確定」。
en.UninstPlayersRunning=To remove the player plug-ins, close the players first, then click OK.
ja.UninstPlayersRunning=プレーヤーのプラグインを削除するには、先にプレーヤーを閉じてから「OK」を押してください。
ko.UninstPlayersRunning=플레이어 플러그인을 삭제하려면 먼저 플레이어를 닫은 다음 '확인'을 누르십시오.

[Types]
Name: "full"; Description: "{cm:TypeFull}"
Name: "custom"; Description: "{cm:TypeCustom}"; Flags: iscustom

[Components]
Name: "main"; Description: "{cm:CompMain}"; Types: full custom; Flags: fixed
Name: "fontmincho"; Description: "{cm:CompMincho}"; Types: full
Name: "fontgothic"; Description: "{cm:CompGothic}"; Types: full

[Tasks]
Name: "desktopicon"; Description: "{cm:TaskDesktop}"; Flags: unchecked
; 桌面歌詞的捷徑與自動啟動（預設不勾，PV-115）
Name: "lyricsdesktop"; Description: "{cm:TaskLyricsDesktop}"; Flags: unchecked
Name: "lyricsstartup"; Description: "{cm:TaskLyricsStartup}"; Flags: unchecked
Name: "ktnproj"; Description: "{cm:TaskProject}"; GroupDescription: "{cm:GroupFiles}"
Name: "lrc"; Description: "{cm:TaskLrc}"; GroupDescription: "{cm:GroupFiles}"; Flags: unchecked

[InstallDelete]
; 覆蓋安裝：舊版留下的檔不混進新版（§3.2）。settings\ 與你自己放的檔不動
Type: filesandordirs; Name: "{app}\runtime"
Type: filesandordirs; Name: "{app}\app"
Type: filesandordirs; Name: "{app}\i18n"
Type: filesandordirs; Name: "{app}\adapters"
Type: filesandordirs; Name: "{app}\licenses"
Type: filesandordirs; Name: "{app}\manual"
Type: filesandordirs; Name: "{app}\dictionary"
Type: filesandordirs; Name: "{app}\icons"
; 改名前的捷徑：更新時拿掉（新名稱的照勾的工作建；branding §3）
Type: files; Name: "{autoprograms}\Kotonoha Studio.lnk"
Type: files; Name: "{autoprograms}\Kotonoha Lyrics.lnk"
Type: files; Name: "{autodesktop}\Kotonoha Studio.lnk"
Type: files; Name: "{autodesktop}\Kotonoha Lyrics.lnk"
Type: files; Name: "{userstartup}\Kotonoha Lyrics.lnk"
; 字型包：重裝時照這次勾的放（沒勾的那一包就拿掉）——只清字型包自己的檔，清單在 FontFiles 的 [InstallDelete]
;   （你自己放進 fonts\ 的字型不動）

[Files]
; 可攜標記不進安裝版（安裝版的設定在 %LOCALAPPDATA%\Karastella，程式第一次執行時才建）
Source: "{#SourceDir}\*"; DestDir: "{app}"; Excludes: "karastella-portable,kotonoha-portable,\fonts\*"; Components: main; Flags: recursesubdirs ignoreversion
; 字型包（照勾的元件；檔案清單由 tools/release.py 產生）。清單最後有自己的 [InstallDelete] 段，所以要放在 [Files] 段最後
#include FontFiles

[Icons]
Name: "{autoprograms}\Karastella Studio"; Filename: "{app}\Karastella Studio.exe"; WorkingDir: "{app}"; AppUserModelID: "Karastella.Studio"
Name: "{autoprograms}\Karastella Lyrics"; Filename: "{app}\Karastella Lyrics.exe"; WorkingDir: "{app}"; AppUserModelID: "Karastella.Lyrics"
; Rust 版桌面歌詞（PV-495）：只放開始功能表；它不設 AppUserModelID，捷徑也不指定（照執行檔辨識）
Name: "{autoprograms}\Karastella Lyrics (Rust)"; Filename: "{app}\Karastella Lyrics (Rust).exe"; WorkingDir: "{app}"
Name: "{autodesktop}\Karastella Studio"; Filename: "{app}\Karastella Studio.exe"; WorkingDir: "{app}"; AppUserModelID: "Karastella.Studio"; Tasks: desktopicon
Name: "{autodesktop}\Karastella Lyrics"; Filename: "{app}\Karastella Lyrics.exe"; WorkingDir: "{app}"; AppUserModelID: "Karastella.Lyrics"; Tasks: lyricsdesktop
; 開機自動啟動：放在「啟動」資料夾（你在工作管理員的「啟動應用程式」看得到、也關得掉）；解除安裝時一起刪
Name: "{userstartup}\Karastella Lyrics"; Filename: "{app}\Karastella Lyrics.exe"; WorkingDir: "{app}"; AppUserModelID: "Karastella.Lyrics"; Tasks: lyricsstartup

[Registry]
; 專案檔：.kstproj，與改名前的 .ktnproj（照樣能開）都指到 Karastella.Project（HKCU；PrivilegesRequired=lowest 時 HKA＝HKCU）。
; 工作的名稱 ktnproj 不改（更新時照上次勾的；改了會忘記上次的選擇）
; 解除安裝：值刪掉後機碼空了就一起刪（SP7 第一次實測：只刪值會留下空的 .ktnproj 機碼）；系統之後自己加的子機碼在就留著
Root: HKA; Subkey: "Software\Classes\.kstproj"; ValueType: string; ValueName: ""; ValueData: "Karastella.Project"; Flags: uninsdeletevalue uninsdeletekeyifempty; Tasks: ktnproj
Root: HKA; Subkey: "Software\Classes\.ktnproj"; ValueType: string; ValueName: ""; ValueData: "Karastella.Project"; Flags: uninsdeletevalue uninsdeletekeyifempty; Tasks: ktnproj
Root: HKA; Subkey: "Software\Classes\Karastella.Project"; ValueType: string; ValueName: ""; ValueData: "{cm:ProjectType}"; Flags: uninsdeletekey; Tasks: ktnproj
; 檔案類型的圖示：Studio 執行檔的第 2 個圖示資源（啟動程式的 build.rs）
Root: HKA; Subkey: "Software\Classes\Karastella.Project\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\Karastella Studio.exe"",1"; Tasks: ktnproj
Root: HKA; Subkey: "Software\Classes\Karastella.Project\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\Karastella Studio.exe"" ""%1"""; Tasks: ktnproj
; 改名前的檔案類型（Kotonoha.Project）：更新時拿掉（.ktnproj 已改指 Karastella.Project）
Root: HKA; Subkey: "Software\Classes\Kotonoha.Project"; ValueType: none; Flags: deletekey
; .lrc（Y-13）：只登錄 Studio 的檔案類型與「開啟檔案」清單，不改你的預設程式
Root: HKA; Subkey: "Software\Classes\Karastella.Studio.lrc"; ValueType: string; ValueName: ""; ValueData: "{cm:LrcType}"; Flags: uninsdeletekey; Tasks: lrc
Root: HKA; Subkey: "Software\Classes\Karastella.Studio.lrc\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\Karastella Studio.exe"" ""%1"""; Tasks: lrc
Root: HKA; Subkey: "Software\Classes\.lrc\OpenWithProgids"; ValueType: none; ValueName: "Karastella.Studio.lrc"; Flags: uninsdeletevalue; Tasks: lrc

[Run]
; 一般權限啟動（桌面歌詞以提升的權限執行會連不上播放器）
Filename: "{app}\Karastella Studio.exe"; Description: "{cm:LaunchProgram,Karastella Studio}"; Flags: nowait postinstall skipifsilent runasoriginaluser

[Code]
const
  PlayerCount = 4;
  AdapterRecord = 'installed-adapters.json';
  RcOk = 0; RcRunning = 4; RcDenied = 5; RcConflict = 6; RcUnsupported = 7; RcCache = 10;

var
  { 改名前（Programs\Kotonoha）的安裝位置：更新時搬過來（branding §4）。安裝之前讀，安裝後登錄就換成新的了 }
  PrevDir: String;
  OldFolderLeft: String;
  PlayersPage: TWizardPage;
  PlayerIds: array[0..3] of String;
  PlayerNames: array[0..3] of String;
  PlayerExes: array[0..3] of String;
  PlayerDirs: array[0..3] of String;
  PlayerChecks: array[0..3] of TNewCheckBox;
  PlayerLabels: array[0..3] of TNewStaticText;
  PlayerButtons: array[0..3] of TNewButton;

const
  UninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{63FE4EC2-39B0-44B2-BB34-63DFC0976162}_is1';

{ 上次裝在哪裡（解除安裝的登錄；沒裝過是空字串）。只裝給目前使用者，所以在 HKCU }
function PreviousDir: String;
begin
  if not RegQueryStringValue(HKCU, UninstallKey, 'InstallLocation', Result) then
    Result := '';
  Result := RemoveBackslash(Result);
end;

{ 安裝位置：沒裝過或裝在改名前的預設位置（Programs\Kotonoha）→ 新的預設位置；你自己選的位置照舊 }
function InitialDir(Param: String): String;
var
  Prev, OldDefault: String;
begin
  Prev := PreviousDir;
  OldDefault := ExpandConstant('{localappdata}\Programs\Kotonoha');
  if (Prev = '') or (CompareText(Prev, OldDefault) = 0) then
    Result := ExpandConstant('{localappdata}\Programs\Karastella')
  else
    Result := Prev;
end;

function InitializeSetup: Boolean;
begin
  PrevDir := PreviousDir;
  OldFolderLeft := '';
  Result := True;
end;

{ 從改名前的位置更新：外掛記錄搬過來（解除安裝與下次安裝照它認得舊外掛），舊位置裡屬於程式的東西刪掉；
  fonts\、settings\ 可能有你自己放的檔，不動；清空了才刪資料夾，沒清空就告訴你 }
procedure MoveOldProgramFolder;
var
  Old, App, Rec: String;
  FindRec: TFindRec;
begin
  Old := PrevDir;
  App := RemoveBackslash(ExpandConstant('{app}'));
  if (Old = '') or (CompareText(Old, App) = 0) then exit;
  { 確認是本程式的資料夾：改名前的啟動程式在裡面 }
  if not FileExists(Old + '\Kotonoha Studio.exe') then exit;
  Rec := Old + '\' + AdapterRecord;
  if FileExists(Rec) and not FileExists(App + '\' + AdapterRecord) then
    if not FileCopy(Rec, App + '\' + AdapterRecord, True) then
      Log('could not copy the old adapter record: ' + Rec);
  if FindFirst(Old + '\*', FindRec) then
  begin
    try
      repeat
        if (FindRec.Name <> '.') and (FindRec.Name <> '..')
          and (CompareText(FindRec.Name, 'fonts') <> 0) and (CompareText(FindRec.Name, 'settings') <> 0) then
        begin
          if FindRec.Attributes and FILE_ATTRIBUTE_DIRECTORY <> 0 then
            DelTree(Old + '\' + FindRec.Name, True, True, True)
          else
            DeleteFile(Old + '\' + FindRec.Name);
        end;
      until not FindNext(FindRec);
    finally
      FindClose(FindRec);
    end;
  end;
  { fonts\、settings\ 是空的也刪掉，資料夾才清得掉 }
  RemoveDir(Old + '\fonts');
  RemoveDir(Old + '\settings');
  if not RemoveDir(Old) then
    OldFolderLeft := Old;
  Log('moved from the old program folder: ' + Old + ' (left: ' + OldFolderLeft + ')');
end;

procedure InitPlayers;
begin
  PlayerIds[0] := 'fb2k';   PlayerNames[0] := 'foobar2000'; PlayerExes[0] := 'foobar2000.exe';
  PlayerIds[1] := 'winamp'; PlayerNames[1] := 'Winamp';     PlayerExes[1] := 'winamp.exe';
  PlayerIds[2] := 'vlc';    PlayerNames[2] := 'VLC';        PlayerExes[2] := 'vlc.exe';
  PlayerIds[3] := 'aimp';   PlayerNames[3] := 'AIMP';       PlayerExes[3] := 'AIMP.exe';
end;

function HasExe(Dir, Exe: String): Boolean;
begin
  Result := (Dir <> '') and FileExists(AddBackslash(Dir) + Exe);
end;

{ 登錄值裡的路徑（"C:\...\uninstall.exe",0 這類）取出資料夾 }
function DirFromValue(Value: String): String;
var
  P: Integer;
begin
  Value := Trim(Value);
  if (Length(Value) > 0) and (Value[1] = '"') then
  begin
    Delete(Value, 1, 1);
    P := Pos('"', Value);
    if P > 0 then Value := Copy(Value, 1, P - 1);
  end
  else
  begin
    P := Pos(',', Value);
    if P > 0 then Value := Copy(Value, 1, P - 1);
  end;
  if (Value <> '') and (Pos('.', ExtractFileName(Value)) > 0) then
    Value := ExtractFileDir(Value);
  Result := RemoveBackslashUnlessRoot(Value);
end;

function DirFromUninstallKey(Name, Exe: String): String;
var
  Roots: array[0..2] of Integer;
  Values: array[0..2] of String;
  I, J: Integer;
  V, D: String;
begin
  Result := '';
  Roots[0] := HKLM64; Roots[1] := HKLM32; Roots[2] := HKCU;
  Values[0] := 'InstallLocation'; Values[1] := 'DisplayIcon'; Values[2] := 'UninstallString';
  for I := 0 to 2 do
    for J := 0 to 2 do
      if RegQueryStringValue(Roots[I], 'Software\Microsoft\Windows\CurrentVersion\Uninstall\' + Name, Values[J], V) then
      begin
        D := DirFromValue(V);
        if HasExe(D, Exe) then
        begin
          Result := D;
          exit;
        end;
      end;
end;

function GuessDir(Index: Integer): String;
var
  Exe, D: String;
begin
  Exe := PlayerExes[Index];
  D := ExpandConstant('{param:ADAPTERDIR_' + PlayerIds[Index] + '|}');
  if HasExe(D, Exe) then begin Result := RemoveBackslashUnlessRoot(D); exit; end;
  case Index of
    0: begin
         Result := DirFromUninstallKey('foobar2000', Exe);
         if Result = '' then
           if HasExe(ExpandConstant('{commonpf64}\foobar2000'), Exe) then Result := ExpandConstant('{commonpf64}\foobar2000')
           else if HasExe(ExpandConstant('{commonpf32}\foobar2000'), Exe) then Result := ExpandConstant('{commonpf32}\foobar2000');
       end;
    1: begin
         Result := DirFromUninstallKey('Winamp', Exe);
         if (Result = '') and HasExe(ExpandConstant('{commonpf32}\Winamp'), Exe) then Result := ExpandConstant('{commonpf32}\Winamp');
       end;
    2: begin
         Result := '';
         if RegQueryStringValue(HKLM64, 'Software\VideoLAN\VLC', 'InstallDir', D) and HasExe(D, Exe) then Result := RemoveBackslashUnlessRoot(D)
         else if HasExe(ExpandConstant('{commonpf64}\VideoLAN\VLC'), Exe) then Result := ExpandConstant('{commonpf64}\VideoLAN\VLC');
       end;
    3: begin
         Result := DirFromUninstallKey('AIMP', Exe);
         if Result = '' then
           if HasExe(ExpandConstant('{commonpf64}\AIMP'), Exe) then Result := ExpandConstant('{commonpf64}\AIMP')
           else if HasExe(ExpandConstant('{commonpf32}\AIMP'), Exe) then Result := ExpandConstant('{commonpf32}\AIMP');
       end;
  end;
end;

function IsVlc4(Dir: String): Boolean;
var
  MS, LS: Cardinal;
begin
  Result := GetVersionNumbers(AddBackslash(Dir) + 'vlc.exe', MS, LS) and ((MS shr 16) >= 4);
end;

function WasInstalled(Id: String): Boolean;
var
  Text: AnsiString;
begin
  Result := LoadStringFromFile(ExpandConstant('{app}\' + AdapterRecord), Text) and (Pos('"player":"' + Id + '"', String(Text)) > 0);
end;

procedure RefreshPlayer(Index: Integer);
begin
  if PlayerDirs[Index] = '' then
  begin
    PlayerLabels[Index].Caption := CustomMessage('PlayerNotFound');
    PlayerChecks[Index].Enabled := False;
    PlayerChecks[Index].Checked := False;
  end
  else if (Index = 2) and IsVlc4(PlayerDirs[Index]) then
  begin
    PlayerLabels[Index].Caption := PlayerDirs[Index] + ' - ' + CustomMessage('PlayerVlc4');
    PlayerChecks[Index].Enabled := False;
    PlayerChecks[Index].Checked := False;
  end
  else
  begin
    PlayerLabels[Index].Caption := PlayerDirs[Index];
    PlayerChecks[Index].Enabled := True;
  end;
end;

procedure BrowseClick(Sender: TObject);
var
  I: Integer;
  D: String;
begin
  for I := 0 to PlayerCount - 1 do
    if Sender = PlayerButtons[I] then
    begin
      D := PlayerDirs[I];
      if BrowseForFolder(FmtMessage(CustomMessage('PlayerPickFolder'), [PlayerNames[I]]), D, False) then
      begin
        if HasExe(D, PlayerExes[I]) then
        begin
          PlayerDirs[I] := RemoveBackslashUnlessRoot(D);
          RefreshPlayer(I);
          if PlayerChecks[I].Enabled then PlayerChecks[I].Checked := True;
        end
        else
          MsgBox(FmtMessage(CustomMessage('PlayerWrongDir'), [PlayerExes[I]]), mbError, MB_OK);
      end;
    end;
end;

procedure InitializeWizard;
var
  I, Top: Integer;
  Note: TNewStaticText;
begin
  InitPlayers;
  PlayersPage := CreateCustomPage(wpSelectTasks, CustomMessage('PlayersTitle'), CustomMessage('PlayersDesc'));
  Note := TNewStaticText.Create(PlayersPage);
  Note.Parent := PlayersPage.Surface;
  Note.AutoSize := False;
  Note.WordWrap := True;
  Note.Width := PlayersPage.SurfaceWidth;
  // 高度一律照 DPI 換算（ScaleY）：沒給高度的控制項用的是 96 DPI 的預設像素，放大縮放時字會被切掉（VM 上 150%／175% 實際看到）
  Note.Height := ScaleY(60);
  Note.Caption := CustomMessage('PlayersNote');
  Top := Note.Top + Note.Height + ScaleY(8);
  for I := 0 to PlayerCount - 1 do
  begin
    PlayerDirs[I] := GuessDir(I);
    PlayerChecks[I] := TNewCheckBox.Create(PlayersPage);
    PlayerChecks[I].Parent := PlayersPage.Surface;
    PlayerChecks[I].Top := Top;
    PlayerChecks[I].Width := PlayersPage.SurfaceWidth - ScaleX(100);
    PlayerChecks[I].Height := ScaleY(17);
    PlayerChecks[I].Caption := PlayerNames[I];
    PlayerButtons[I] := TNewButton.Create(PlayersPage);
    PlayerButtons[I].Parent := PlayersPage.Surface;
    PlayerButtons[I].Width := ScaleX(90);
    PlayerButtons[I].Height := ScaleY(23);
    PlayerButtons[I].Left := PlayersPage.SurfaceWidth - PlayerButtons[I].Width;
    PlayerButtons[I].Top := Top - ScaleY(2);
    PlayerButtons[I].Caption := CustomMessage('PlayerBrowse');
    PlayerButtons[I].OnClick := @BrowseClick;
    PlayerLabels[I] := TNewStaticText.Create(PlayersPage);
    PlayerLabels[I].Parent := PlayersPage.Surface;
    PlayerLabels[I].Left := ScaleX(18);
    PlayerLabels[I].Top := Top + ScaleY(22);
    PlayerLabels[I].Width := PlayersPage.SurfaceWidth - ScaleX(120);
    PlayerLabels[I].AutoSize := False;
    PlayerLabels[I].Height := ScaleY(18);
    RefreshPlayer(I);
    Top := Top + ScaleY(50);
  end;
end;

// 之前裝過的預先勾（要等選好程式資料夾，程式資料夾的常數才有值）
var
  PlayersPrechecked: Boolean;

procedure CurPageChanged(CurPageID: Integer);
var
  I: Integer;
begin
  if (CurPageID = PlayersPage.ID) and not PlayersPrechecked then
  begin
    PlayersPrechecked := True;
    for I := 0 to PlayerCount - 1 do
      PlayerChecks[I].Checked := PlayerChecks[I].Enabled and WasInstalled(PlayerIds[I]);
  end;
end;

function Selected(Index: Integer): Boolean;
var
  Want: String;
begin
  if WizardSilent then
  begin
    Want := ',' + Lowercase(ExpandConstant('{param:ADAPTERS|}')) + ',';
    Result := (Index <> 0) and (PlayerDirs[Index] <> '') and (Pos(',' + PlayerIds[Index] + ',', Want) > 0);
  end
  else
    Result := PlayerChecks[Index].Checked and PlayerChecks[Index].Enabled;
end;

function Helper: String;
begin
  Result := ExpandConstant('{app}\karastella-adapters.exe');
end;

{ 一般權限跑一次；沒有權限（5）才提升權限再跑，提升的那一次拿不到結束碼，用 verify 確認結果 }
function InstallAdapter(Index: Integer): Integer;
var
  Params: String;
  Rc, Err: Integer;
begin
  Params := 'install ' + PlayerIds[Index] + ' "' + PlayerDirs[Index] + '" "' + ExpandConstant('{app}') + '"';
  if not Exec(Helper, Params, '', SW_HIDE, ewWaitUntilTerminated, Rc) then
  begin
    Result := 1;
    exit;
  end;
  if Rc = RcDenied then
  begin
    if not ShellExec('runas', Helper, Params, '', SW_HIDE, ewWaitUntilTerminated, Err) then
    begin
      Result := RcDenied;
      exit;
    end;
    Params := 'verify ' + PlayerIds[Index] + ' "' + PlayerDirs[Index] + '" "' + ExpandConstant('{app}') + '"';
    if not Exec(Helper, Params, '', SW_HIDE, ewWaitUntilTerminated, Rc) then Rc := 1;
  end;
  Result := Rc;
end;

procedure InstallPlayers;
var
  I, Rc, Err: Integer;
  Lines, Line: String;
begin
  Lines := '';
  for I := 0 to PlayerCount - 1 do
    if Selected(I) then
    begin
      if I = 0 then
      begin
        { foobar2000 自己裝元件、照它自己的元件管理（不由我們複製）。要加 /addcomponent：只給檔名時 foobar2000 把它
          當成要播的檔（「Unsupported file format」；在 SP7 的測試虛擬機上遇到）；加了才開「Preferences ▸ Components」
          並問要不要安裝 }
        ExecAsOriginalUser(AddBackslash(PlayerDirs[0]) + 'foobar2000.exe',
          '/addcomponent "' + ExpandConstant('{app}\adapters\foobar2000\foo_karastella.fb2k-component') + '"', PlayerDirs[0], SW_SHOWNORMAL, ewNoWait, Err);
        Line := CustomMessage('PlayerFb2k');
      end
      else
      begin
        Rc := InstallAdapter(I);
        case Rc of
          RcOk: Line := FmtMessage(CustomMessage('PlayerOk'), [PlayerNames[I]]);
          RcRunning: Line := FmtMessage(CustomMessage('PlayerRunning'), [PlayerNames[I]]);
          RcConflict: Line := FmtMessage(CustomMessage('PlayerConflict'), [PlayerNames[I]]);
          RcDenied: Line := FmtMessage(CustomMessage('PlayerDenied'), [PlayerNames[I]]);
          RcUnsupported: Line := PlayerNames[I] + ': ' + CustomMessage('PlayerVlc4');
          RcCache: Line := FmtMessage(CustomMessage('PlayerCache'), [PlayerNames[I]]);
        else
          Line := FmtMessage(CustomMessage('PlayerFailed'), [PlayerNames[I], IntToStr(Rc)]);
        end;
      end;
      Log('player adapter ' + PlayerIds[I] + ': ' + Line);
      Lines := Lines + #13#10 + Line;
    end;
  if (Lines <> '') and not WizardSilent then
    MsgBox(CustomMessage('PlayerResultTitle') + #13#10 + Lines, mbInformation, MB_OK);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
  begin
    { 先搬舊資料夾（外掛記錄到位），再裝外掛：輔助程式照記錄移除改名前的舊外掛 }
    MoveOldProgramFolder;
    InstallPlayers;
    if (OldFolderLeft <> '') and not WizardSilent then
      MsgBox(FmtMessage(CustomMessage('OldFolderLeft'), [OldFolderLeft]), mbInformation, MB_OK);
    if WizardIsTaskSelected('lrc') and not WizardSilent then
      MsgBox(CustomMessage('LrcHint'), mbInformation, MB_OK);
  end;
end;

procedure UninstallPlayers;
var
  Rec, Params: String;
  Rc, Err: Integer;
begin
  Rec := ExpandConstant('{app}\' + AdapterRecord);
  if not FileExists(Rec) then exit;
  Params := 'uninstall "' + ExpandConstant('{app}') + '"';
  if not Exec(Helper, Params, '', SW_HIDE, ewWaitUntilTerminated, Rc) then Rc := 1;
  if (Rc = RcRunning) and not UninstallSilent then
  begin
    MsgBox(CustomMessage('UninstPlayersRunning'), mbInformation, MB_OK);
    if not Exec(Helper, Params, '', SW_HIDE, ewWaitUntilTerminated, Rc) then Rc := 1;
  end;
  if Rc = RcDenied then
    ShellExec('runas', Helper, Params, '', SW_HIDE, ewWaitUntilTerminated, Err);
  if FileExists(Rec) then
  begin
    Log('player adapters left: ' + Rec);
    if not UninstallSilent then
      MsgBox(FmtMessage(CustomMessage('UninstPlayersLeft'), [Rec]), mbInformation, MB_OK);
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Dir, OldDir, Shown: String;
begin
  if CurUninstallStep = usUninstall then
    UninstallPlayers;
  if CurUninstallStep = usPostUninstall then
  begin
    { 設定資料夾：新的，與改名前搬移時保留的舊的（branding §4）；一起問一次，預設不刪 }
    Dir := ExpandConstant('{localappdata}\Karastella');
    OldDir := ExpandConstant('{localappdata}\Kotonoha');
    Shown := '';
    if DirExists(Dir) then Shown := Dir;
    if DirExists(OldDir) then
    begin
      if Shown <> '' then Shown := Shown + ', ';
      Shown := Shown + OldDir;
    end;
    if (Shown <> '') and not UninstallSilent then
      if MsgBox(FmtMessage(CustomMessage('AskSettings'), [Shown]), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
      begin
        if DirExists(Dir) then DelTree(Dir, True, True, True);
        if DirExists(OldDir) then DelTree(OldDir, True, True, True);
      end;
  end;
end;
