# 介面的三語用語與選單助記符表

> **狀態**：現行用語；在實際畫面上讀起來不自然時再修改。日文已依各類軟體的慣例重寫選單與說明句。
> 依據：glossary（繁中的定義）、design/studio-ui §2.2（繁中的選單與助記符）。實際的譯文在 `apps/i18n/*.ts`；選單的原文與結構在 `apps/karastella_studio/menus.py`。改譯文時改 `.ts`，再跑 `cargo xtask i18n` 與 `cargo xtask check`。

**使用者觀點**：介面有繁中、日文、英文三種，另有韓文的測試版（譯文待校對）。這份列出主要用語的三語對照，以及完整選單（包括還沒做好的項目）在三種語言的文字與快速鍵字母（Alt 之後按的那個字母）。字母一次定完，之後加進選單的項目照這張表，不會改掉你已經用慣的鍵。

**技術觀點**：各語言照自己同類軟體的慣例寫，不從繁中直翻（日文參考 Windows 標準用語、GIMP、Markdown 編輯器、Aegisub；例：ズームイン／ズームアウト、バージョン情報、名前を付けて保存）。日文照括號寫法 `文字(&X)`，「…」放在括號後面（日文 Windows 的慣例），字母多半和繁中相同、少數照日文 Windows 的習慣（例：削除(&D)）；英文用 `&File` 的寫法，字母必須在字裡。三語各自在每一層不重複，由 `tools/check_i18n.py` 檢查（`cargo xtask check` 的 i18n 一項）。英文的數量寫成「Files: {0}」，只有一個時也合文法；要寫成句子的用分單複數的譯文（`tools/check_i18n.py` 會檢查）。

## 1. 主要用語

| 繁中 | 日文 | 英文 | 註 |
|---|---|---|---|
| 專案 | プロジェクト | project |  |
| 歌詞檔 | 歌詞ファイル | lyrics file |  |
| 工作目錄 | 作業フォルダー | working folder | 英文不用 directory：一般使用者較熟 folder |
| 程式設定資料夾 | 設定フォルダー | settings folder |  |
| 記錄檔 | ログファイル | log file |  |
| 匯出／匯出副本 | 書き出し／コピーを書き出し | export / export a copy | 「匯出」直接寫到主要輸出。讀音表與慣例 Profile 的匯出，日文寫「エクスポート」 |
| 軌 | トラック | track | 「曲」不用 track（英文用 song），免得和「軌」混淆 |
| 主軌（主歌詞） | メイントラック（メイン歌詞） | main track (main lyrics) |  |
| 翻譯軌 | 翻訳トラック | translation track |  |
| 羅馬字軌 | ローマ字トラック | romanization track |  |
| 同時歌詞軌 | 同時歌詞トラック | simultaneous lyrics track |  |
| 行／行頭／行尾 | 行／行頭／行末 | line / line start / line end |  |
| 單位 | 単位 | unit | 時間標籤單位（glossary：Word／token） |
| 時間標籤 | タイムタグ | time tag（頂層選單 Timing） | 日文沿用タイムタグ仕様書的說法；日文的「時間」分三個詞：標記本身＝タイムタグ、時間點＝時刻、時間的配置＝タイミング（字幕的開始時間、終了時間照 Aegisub 的說法） |
| 打點／打點模式 | タップ／タップモード | tap / tap mode |  |
| 打點（蓋章） | タイムタグを打つ | stamp |  |
| 打點對象 | タップ対象 | tap target |  |
| 逐字（時間） | 単位ごと（のタイムタグ） | word by word / word timings | 日文不寫「文字ごとの時間」（讀起來像機器翻譯）；也不寫「1 文字ずつ」——一個單位可能是好幾個字 |
| 播放頭 | 再生位置 | playhead | 日文選單一律寫再生位置 |
| 切分 | 区切り | segmentation |  |
| 錨點 | アンカー | anchor |  |
| 讀音 | 読み | reading |  |
| ルビ | ルビ | ruby |  |
| 雙行（對照） | 二行表示 | dual line |  |
| 假名行／假名行時間 | かな行／かな行のタイミング | kana line / kana line timing |  |
| 親文字 | 親文字 | base text |  |
| 演唱者 | 歌手 | singer | 不用「歌い手」（日本網路圈多指翻唱投稿者）；曲目資訊的 artist 譯「アーティスト／artist」 |
| 聲部：主唱／伴唱／即興／合唱 | パート：メイン／コーラス／アドリブ／全員 | part: lead / backing / ad-lib / unison | 英文「合唱」不用 chorus，免得和副歌混淆 |
| 標註（選單） | マーク | annotate |  |
| 歌詞表 | 歌詞一覧 | lyrics sheet |  |
| 強調 | 強調 | emphasis |  |
| 結尾標記 | 終了マーク | end marker |  |
| 舊檔標記 | 旧ファイルの目印 | legacy marker |  |
| 效果疊層（ASS） | エフェクトレイヤー | effect layers |  |
| 資訊行 | 情報行 | info line |  |
| 曲目資訊 | 曲情報 | song metadata |  |
| 檔頭標籤 | ヘッダータグ | header tag |  |
| 偏移（全曲偏移） | オフセット（全体オフセット） | offset (global offset) |  |
| 停留字元／停留字元補完 | 非発音文字／非発音文字のタイムタグ補完 | stall character / stall-character fill | 英文照 glossary 的 Stall Characters；日文的「停留」是公車站的意思，不用 |
| 驗證 | 検証 | validation |  |
| 提醒（診斷的嚴重度） | 提案 | suggestion | 介面用語；設定檔的鍵名照舊是 [reminders] |
| 辨識／自動分軌 | 認識／自動トラック分け | recognition / automatic track splitting |  |
| 慣例 Profile | 表記ルールのプロファイル | convention profile |  |
| 擴充外掛 | プラグイン | plug-in | 播放器的外掛寫「{播放器} 用プラグイン」 |
| 桌面歌詞 | デスクトップ歌詞 | Desktop Lyrics | 程式名稱 |
| 即時預覽 | ライブプレビュー | live preview |  |
| 透明 KTV | カラオケ風（透過） | transparent karaoke | KTV 是台灣的說法，日文、英文用卡拉 OK |
| 樣式包 | スキン | skin |  |
| 延遲校正 | 遅延補正 | latency calibration |  |
| 原樣行 | そのままの行 | verbatim line |  |
| 編碼 | 文字コード | encoding |  |
| cue（字幕的一段） | キュー | cue |  |

## 2. 完整選單（studio-ui §2.2）

- 這張表的順序、文字與字母和程式的選單一致。
- 縮排＝子選單；動態的子選單（最近開啟、各軌、演唱者名單、輸出裝置、慣例 Profile 的清單、狀態列欄位）由程式填內容，那些項目不設助記符。
- 剪下、複製、貼上、全選在 macOS 改用 Qt 自己的譯文、不帶助記符（studio-ui §2.3；等有 macOS 再做）。

| 繁中 | 日文 | 英文 | ID |
|---|---|---|---|
| 檔案(&F) | ファイル(&F) | &File | `menu.file` |
| 　新增專案(&N) | 新規プロジェクト(&N) | &New Project | `file.new` |
| 　開啟…(&O) | 開く(&O)… | &Open… | `file.open` |
| 　最近開啟(&R) | 最近使ったファイル(&R) | Open &Recent | `menu.file.recent` |
| 　以指定方式重新開啟(&D) | 方法を指定して開き直す(&D) | Reopen Wit&h | `menu.file.reopenAs` |
| 　　指定編碼…(&E) | 文字コードを指定(&E)… | &Encoding… | `file.reopenAs.encoding` |
| 　　指定格式…(&F) | 形式を指定(&F)… | &Format… | `file.reopenAs.format` |
| 　載入音訊…(&U) | 音声ファイルを読み込む(&U)… | Load A&udio File… | `file.loadAudio` |
| 　重新定位音訊…(&L) | 音声ファイルの場所を再指定(&L)… | Re&link Audio File… | `file.relinkAudio` |
| 　工作目錄(&W) | 作業フォルダー(&W) | &Working Folder | `menu.file.workdir` |
| 　　開啟資料夾(&O) | フォルダーを開く(&O) | &Open Folder | `file.workdir.open` |
| 　　變更…(&C) | 変更(&C)… | &Change… | `file.workdir.change` |
| 　關閉(&C) | 閉じる(&C) | &Close | `file.close` |
| 　儲存專案(&S) | プロジェクトを保存(&S) | &Save Project | `file.save` |
| 　另存專案…(&A) | プロジェクトに名前を付けて保存(&A)… | Save Project &As… | `file.saveAs` |
| 　匯出(&E) | 書き出し(&E) | &Export | `file.quickExport` |
| 　匯出副本…(&P) | コピーを書き出し(&P)… | Export a Co&py… | `file.export` |
| 　輸出設定…(&T) | 出力設定(&T)… | Ou&tput Settings… | `file.outputSettings` |
| 　結束(&X) | 終了(&X) | E&xit | `file.quit` |
| 編輯(&E) | 編集(&E) | &Edit | `menu.edit` |
| 　復原(&U) | 元に戻す(&U) | &Undo | `edit.undo` |
| 　重做(&R) | やり直し(&R) | &Redo | `edit.redo` |
| 　剪下(&T) | 切り取り(&T) | Cu&t | `edit.cut` |
| 　複製(&C) | コピー(&C) | &Copy | `edit.copy` |
| 　貼上(&P) | 貼り付け(&P) | &Paste | `edit.paste` |
| 　複製時間(&M) | 時間をコピー(&M) | Copy Ti&mes | `edit.copyTimes` |
| 　特殊貼上（只貼時間）…(&S) | 時間のみ貼り付け(&S)… | Paste Times Only (&Special)… | `edit.pasteTimes` |
| 　刪除(&L) | 削除(&D) | &Delete | `edit.delete` |
| 　全選(&A) | すべて選択(&A) | Select &All | `edit.selectAll` |
| 　選取整行(&I) | 行を選択(&I) | Select &Line | `edit.selectLine` |
| 　尋找…(&F) | 検索(&F)… | &Find… | `edit.find` |
| 　找下一個(&N) | 次を検索(&N) | Find &Next | `edit.findNext` |
| 　找上一個(&V) | 前を検索(&V) | Find Pre&vious | `edit.findPrev` |
| 　取代…(&H) | 置換(&H)… | R&eplace… | `edit.replace` |
| 　移至…(&G) | 指定位置へ移動(&G)… | &Go To… | `edit.goto` |
| 檢視(&V) | 表示(&V) | &View | `menu.view` |
| 　面板(&P) | パネル(&P) | &Panels | `menu.view.panel` |
| 　　時間軸(&T) | タイムライン(&T) | &Timeline | `view.panel.timeline` |
| 　　屬性(&R) | プロパティ(&R) | P&roperties | `view.panel.properties` |
| 　　即時預覽(&V) | ライブプレビュー(&V) | Live Pre&view | `view.panel.preview` |
| 　　驗證(&D) | 検証(&D) | Vali&dation | `view.panel.validation` |
| 　　文字(&X) | テキスト(&X) | Te&xt | `view.panel.text` |
| 　　讀音(&Y) | 読み(&Y) | Readin&gs | `view.panel.reading` |
| 　　翻譯(&N) | 翻訳(&N) | Tra&nslations | `view.panel.translation` |
| 　　打點區(&K) | タップ領域(&K) | Tap &Pad | `view.panel.tapPad` |
| 　工作區(&W) | ワークスペース(&W) | &Workspace | `menu.view.workspace` |
| 　　文字整備(&1) | テキスト整理(&1) | &1 Text Prep | `view.workspace.text` |
| 　　打點(&2) | タップ(&2) | &2 Tapping | `view.workspace.tap` |
| 　　校對(&3) | 校正(&3) | &3 Proofreading | `view.workspace.proof` |
| 　　另存目前配置…(&S) | 現在のレイアウトを保存(&S)… | &Save Current Layout… | `view.workspace.save` |
| 　　管理…(&M) | 管理(&M)… | &Manage… | `view.workspace.manage` |
| 　　重設目前工作區(&R) | 現在のワークスペースをリセット(&R) | &Reset Current Workspace | `view.workspace.reset` |
| 　外觀(&A) | 外観(&A) | &Appearance | `menu.view.appearance` |
| 　　跟隨系統(&S) | システムに合わせる(&S) | Follow &System | `view.appearance.system` |
| 　　淺色(&L) | ライト(&L) | &Light | `view.appearance.light` |
| 　　深色(&D) | ダーク(&D) | &Dark | `view.appearance.dark` |
| 　縮放（跟著焦點）(&O) | ズーム（フォーカスのある領域）(&O) | Z&oom (Focused Area) | `menu.view.zoom` |
| 　　放大(&I) | ズームイン(&I) | Zoom &In | `view.zoom.in` |
| 　　縮小(&O) | ズームアウト(&O) | Zoom &Out | `view.zoom.out` |
| 　　重設(&R) | リセット(&R) | &Reset Zoom | `view.zoom.reset` |
| 　文字大小(&Z) | 文字サイズ(&Z) | Text Si&ze | `menu.view.textSize` |
| 　　放大(&I) | 大きくする(&I) | &Larger | `view.textSize.in` |
| 　　縮小(&O) | 小さくする(&O) | &Smaller | `view.textSize.out` |
| 　　重設(&R) | 標準のサイズに戻す(&R) | &Default Size | `view.textSize.reset` |
| 　讀音顯示(&R) | 読みの表示方法(&R) | Show &Readings As | `menu.view.reading` |
| 　　不顯示(&N) | 表示しない(&N) | &None | `view.reading.none` |
| 　　ルビ(&R) | ルビ(&R) | &Ruby | `view.reading.ruby` |
| 　　雙行對照(&D) | 二行表示(&D) | &Dual Line | `view.reading.twoLine` |
| 　顯示翻譯軌(&T) | 表示する翻訳トラック(&T) | Show &Translation Tracks | `menu.view.translation` |
| 　顯示同時歌詞軌(&H) | 表示する同時歌詞トラック(&H) | S&how Simultaneous Lyrics Tracks | `menu.view.simultaneous` |
| 　歌詞表欄位(&C) | 歌詞一覧の列(&C) | Lyrics Sheet &Columns | `menu.view.sheetColumns` |
| 　　行頭時間(&T) | 開始時刻(&T) | Start &Time | `view.sheetColumns.lineTime` |
| 　　演唱者(&S) | 歌手(&S) | &Singer | `view.sheetColumns.singer` |
| 　空白可視化(&B) | 空白文字を表示(&B) | Visi&ble Whitespace | `view.whitespace` |
| 　原始碼模式(&E) | ソースモード(&E) | Sourc&e Mode | `view.sourceMode` |
| 　時間軸(&M) | タイムライン(&M) | Ti&meline | `menu.view.timeline` |
| 　　放大(&I) | ズームイン(&I) | Zoom &In | `view.timeline.in` |
| 　　縮小(&O) | ズームアウト(&O) | Zoom &Out | `view.timeline.out` |
| 　　整首符合視窗(&F) | 曲全体を表示(&F) | Zoom to &Fit | `view.timeline.fit` |
| 　　放大至選取範圍(&S) | 選択範囲にズーム(&S) | Zoom to &Selection | `view.timeline.zoomSelection` |
| 　　捲動(&R) | スクロール(&R) | Sc&roll | `menu.view.timeline.scroll` |
| 　　　向左捲(&L) | 左へスクロール(&L) | Scroll &Left | `view.timeline.scroll.left` |
| 　　　向右捲(&R) | 右へスクロール(&R) | Scroll &Right | `view.timeline.scroll.right` |
| 　　　向左一頁(&P) | 左へ 1 画面(&P) | &Page Left | `view.timeline.scroll.pageLeft` |
| 　　　向右一頁(&N) | 右へ 1 画面(&N) | Pa&ge Right | `view.timeline.scroll.pageRight` |
| 　　　到開頭(&H) | 先頭へ(&H) | Go to &Start | `view.timeline.scroll.start` |
| 　　　到結尾(&E) | 末尾へ(&E) | Go to &End | `view.timeline.scroll.end` |
| 　　跟隨播放頭(&L) | 再生位置に追従(&L) | Fo&llow Playhead | `menu.view.timeline.follow` |
| 　　　翻頁(&P) | ページ送り(&P) | Turn &Pages | `view.timeline.follow.page` |
| 　　　置中(&C) | 中央に固定(&C) | Keep &Centered | `view.timeline.follow.center` |
| 　　　不跟隨(&N) | 追従しない(&N) | &Don't Follow | `view.timeline.follow.off` |
| 　　顯示軌道(&K) | 表示するレーン(&K) | S&how Lanes | `menu.view.timeline.lanes` |
| 　　　讀音(&R) | 読み(&R) | &Readings | `view.timeline.lanes.reading` |
| 　　　同時歌詞(&C) | 同時歌詞(&C) | &Simultaneous Lyrics | `view.timeline.lanes.simultaneous` |
| 　　　翻譯(&T) | 翻訳(&T) | &Translations | `view.timeline.lanes.translation` |
| 　　吸附(&N) | スナップ(&N) | S&nap | `menu.view.timeline.snap` |
| 　　　波形零交越(&Z) | ゼロクロスポイント(&Z) | &Zero Crossings | `view.timeline.snap.zeroCrossing` |
| 　　　節拍（選配）(&B) | 拍（オプション）(&B) | &Beats (Optional) | `view.timeline.snap.beat` |
| 　時間格式(&I) | 時刻の表示形式(&I) | T&ime Format | `menu.view.timeFormat` |
| 　　mm:ss.mmm(&M) | mm:ss.mmm(&M) | &mm:ss.mmm | `view.timeFormat.mmss` |
| 　　秒數(&S) | 秒(&S) | &Seconds | `view.timeFormat.seconds` |
| 　即時預覽(&V) | ライブプレビュー(&V) | Live Pre&view | `menu.view.preview` |
| 　　預覽樣式(&S) | 表示スタイル(&S) | &Style | `menu.view.preview.style` |
| 　　　透明 KTV(&K) | カラオケ風（透過）(&K) | Transparent &Karaoke | `view.preview.style.ktv` |
| 　　　視窗樣式(&W) | ウィンドウ表示(&W) | &Window | `view.preview.style.window` |
| 　　顯示翻譯(&T) | 翻訳を表示(&T) | Show &Translation | `view.preview.translation` |
| 　　預覽位置(&L) | プレビューの位置(&L) | &Location | `menu.view.preview.position` |
| 　　　右側(&R) | 右(&R) | &Right | `view.preview.position.right` |
| 　　　上方(&T) | 上(&T) | &Top | `view.preview.position.top` |
| 　　　收起(&H) | 隠す(&H) | &Hidden | `view.preview.position.hidden` |
| 　　外觀(&A) | 外観(&A) | &Appearance | `menu.view.preview.look` |
| 　　　跟隨桌面歌詞(&F) | デスクトップ歌詞に合わせる(&F) | &Follow Desktop Lyrics | `view.preview.look.follow` |
| 　　　獨立設定(&I) | 個別に設定(&I) | &Independent Settings | `view.preview.look.custom` |
| 　　　精簡條（目前這一行與下一行）(&C) | コンパクト（現在の行と次の行）(&C) | &Compact Strip (Current and Next Line) | `view.preview.look.compact` |
| 　　　從桌面歌詞複製外觀(&Y) | デスクトップ歌詞の外観をコピー(&Y) | Cop&y Appearance from Desktop Lyrics | `view.preview.look.copy` |
| 　　　編輯獨立外觀…(&E) | 個別の外観を編集…(&E) | &Edit Independent Appearance… | `view.preview.look.edit` |
| 　　字級(&Z) | 文字サイズ(&Z) | Font Si&ze | `menu.view.preview.fontSize` |
| 　　　符合預覽框(&F) | プレビュー枠に合わせる(&F) | &Fit the Preview | `view.preview.size.fit` |
| 　　　固定比例(&X) | 固定の倍率(&X) | Fi&xed Scale | `view.preview.size.fixed` |
| 　　　和桌面歌詞同大(&D) | デスクトップ歌詞と同じ大きさ(&D) | Same Size as Des&ktop Lyrics | `view.preview.size.overlay` |
| 　　　放大(&I) | 大きくする(&I) | &Larger | `view.preview.fontSize.in` |
| 　　　縮小(&O) | 小さくする(&O) | &Smaller | `view.preview.fontSize.out` |
| 　　　重設(&R) | 標準のサイズに戻す(&R) | &Default Size | `view.preview.fontSize.reset` |
| 　　預覽設定…(&P) | プレビューの設定(&P)… | &Preview Settings… | `view.preview.settings` |
| 　狀態列欄位(&S) | ステータスバーの項目(&S) | &Status Bar Fields | `menu.view.statusFields` |
| 　全螢幕(&U) | 全画面表示(&U) | F&ull Screen | `view.fullScreen` |
| 歌詞(&L) | 歌詞(&L) | &Lyrics | `menu.lyrics` |
| 　編輯此行文字(&E) | 行のテキストを編集(&E) | &Edit Line Text | `lyric.editLine` |
| 　插入行(&I) | 行を挿入(&I) | &Insert Line | `menu.lyric.insertLine` |
| 　　在上方(&A) | 上に挿入(&A) | &Above | `lyric.insertLine.above` |
| 　　在下方(&B) | 下に挿入(&B) | &Below | `lyric.insertLine.below` |
| 　分割行(&S) | 行を分割(&S) | &Split Line | `lyric.splitLine` |
| 　與下一行合併(&J) | 次の行と結合(&J) | &Join with Next Line | `lyric.joinLine` |
| 　刪除行(&D) | 行を削除(&D) | &Delete Line | `lyric.deleteLine` |
| 　配對到行…(&L) | 対応する行を指定(&L)… | Pair with &Line… | `lyric.pairTo` |
| 　移到軌(&O) | 別のトラックへ移動(&O) | M&ove to Track | `menu.lyric.moveToTrack` |
| 　　新的軌…(&N) | 新しいトラック(&N)… | &New Track… | `lyric.moveToTrack.new` |
| 　切分(&G) | 区切り(&G) | Se&gmentation | `menu.lyric.seg` |
| 　　合併單位(&M) | 単位を結合(&M) | &Merge Units | `lyric.seg.merge` |
| 　　與前一單位合併(&P) | 前の単位と結合(&P) | Merge with &Previous Unit | `lyric.seg.mergePrev` |
| 　　分割單位…(&S) | 単位を分割(&S)… | &Split Unit… | `lyric.seg.split` |
| 　　依規則重切本行…(&L) | この行を規則で区切り直す(&L)… | Re-segment &Line by Rules… | `lyric.seg.resegLine` |
| 　　依規則重切全曲…(&A) | 曲全体を規則で区切り直す(&A)… | Re-segment &All by Rules… | `lyric.seg.resegAll` |
| 　　合併 ん 與拉長的母音…(&N) | ん と伸ばす母音をまとめる(&N)… | Join ん a&nd Drawn-out Vowels… | `lyric.seg.kanaMerge` |
| 　　切分規則設定…(&R) | 区切り規則の設定(&R)… | Segmentation &Rules… | `lyric.seg.rules` |
| 　讀音(&R) | 読み(&R) | &Reading | `menu.lyric.reading` |
| 　　輸入ルビ…(&R) | ルビを入力(&R)… | Enter &Ruby… | `lyric.reading.ruby` |
| 　　輸入整行假名（雙行）…(&D) | 行全体の読みを入力（二行表示）(&D)… | Enter Kana Line (&Dual Line)… | `lyric.reading.twoLine` |
| 　　自動對齊假名(&A) | かなを自動で揃える(&A) | &Auto-Align Kana | `lyric.reading.autoAlign` |
| 　　自動推測讀音…(&G) | 読みを自動で推測(&G)… | &Guess Readings… | `lyric.reading.auto` |
| 　　ルビ ↔ 雙行轉換(&C) | ルビ／二行表示の切り替え(&C) | Swit&ch Between Ruby and Dual Line | `lyric.reading.toggleDisplay` |
| 　　假名行時間：共用主行 ↔ 獨立(&T) | かな行のタイミング：本文と共通／独立(&T) | Kana Line &Timing: Shared / Independent | `lyric.reading.kanaTiming` |
| 　　清除讀音的時間…(&E) | 読みのタイミングを消去(&E)… | Cl&ear Reading Timing… | `lyric.reading.clearTimes` |
| 　　從全假名文字檔匯入…(&I) | かな表記のテキストファイルから読み込む(&I)… | &Import from Kana Text File… | `lyric.reading.import` |
| 　　我的讀音表…(&M) | マイ読み表(&M)… | &My Readings… | `lyric.reading.table` |
| 　軌(&K) | トラック(&K) | Trac&k | `menu.lyric.track` |
| 　　新增翻譯軌…(&A) | 翻訳トラックを追加(&A)… | &Add Translation Track… | `lyric.track.addTranslation` |
| 　　新增羅馬字軌…(&R) | ローマ字トラックを追加(&R)… | Add &Romanization Track… | `lyric.track.addRomanization` |
| 　　新增同時歌詞軌…(&C) | 同時歌詞トラックを追加(&C)… | Add Simultaneous Lyri&cs Track… | `lyric.track.addSimultaneous` |
| 　　軌設定…(&S) | トラックの設定(&S)… | Track &Settings… | `lyric.track.settings` |
| 　　刪除目前軌…(&D) | 現在のトラックを削除(&D)… | &Delete Current Track… | `lyric.track.delete` |
| 　　重新對齊到行…(&L) | 行との対応付けをやり直す(&L)… | Re-align to &Lines… | `lyric.track.realign` |
| 　　翻譯行的時間依主行…(&F) | 翻訳の時間をメイン歌詞に合わせる(&F)… | Make Translation Timing &Follow Main Lyrics… | `lyric.track.followMain` |
| 　標註(&N) | マーク(&N) | A&nnotate | `menu.lyric.mark` |
| 　　演唱者(&S) | 歌手(&S) | &Singer | `menu.lyric.mark.singer` |
| 　　　無(&O) | なし(&O) | N&one | `lyric.mark.singer.none` |
| 　　　管理演唱者…(&M) | 歌手の管理(&M)… | &Manage Singers… | `lyric.mark.singer.manage` |
| 　　聲部(&P) | パート(&P) | &Part | `menu.lyric.mark.part` |
| 　　　主唱(&L) | メイン(&L) | &Lead | `lyric.mark.part.lead` |
| 　　　伴唱(&B) | コーラス(&B) | &Backing Vocals | `lyric.mark.part.backing` |
| 　　　即興(&A) | アドリブ(&A) | &Ad-lib | `lyric.mark.part.adlib` |
| 　　　合唱(&C) | 全員(&C) | &Unison | `lyric.mark.part.chorus` |
| 　　　無(&N) | なし(&N) | &None | `lyric.mark.part.none` |
| 　　強調(&E) | 強調(&E) | &Emphasis | `lyric.mark.emphasis` |
| 　　結尾標記(&F) | 終了マーク(&F) | En&d Marker | `lyric.mark.ending` |
| 　　資訊行(&I) | 情報行(&I) | &Info Line | `lyric.mark.info` |
| 　　間奏(&T) | 間奏(&T) | In&terlude | `menu.lyric.mark.interlude` |
| 　　　自動判斷(&A) | 自動判定(&A) | &Detect Automatically | `lyric.mark.interlude.auto` |
| 　　　是間奏(&Y) | 間奏にする(&Y) | Mark as &Interlude | `lyric.mark.interlude.yes` |
| 　　　不是間奏(&N) | 間奏にしない(&N) | &Not an Interlude | `lyric.mark.interlude.no` |
| 　　　這首的間奏門檻(&G) | この曲の間奏のしきい値(&G) | Interlude Gap for This S&ong | `menu.lyric.mark.interludeGap` |
| 　　　　依設定(&D) | 設定に従う(&D) | Use &Default | `lyric.mark.interludeGap.default` |
| 　　　　3 秒(&3) | 3 秒(&3) | &3 Seconds | `lyric.mark.interludeGap.3` |
| 　　　　5 秒(&5) | 5 秒(&5) | &5 Seconds | `lyric.mark.interludeGap.5` |
| 　　　　8 秒(&8) | 8 秒(&8) | &8 Seconds | `lyric.mark.interludeGap.8` |
| 　　　　10 秒(&0) | 10 秒(&0) | 1&0 Seconds | `lyric.mark.interludeGap.10` |
| 　　　　15 秒(&L) | 15 秒(&L) | 15 Seconds (&L) | `lyric.mark.interludeGap.15` |
| 　　　　20 秒(&2) | 20 秒(&2) | &20 Seconds | `lyric.mark.interludeGap.20` |
| 　套用文字面板的變更…(&X) | テキストパネルの変更を適用(&X)… | Apply Te&xt Panel Changes… | `lyric.applyText` |
| 　捨棄文字面板的變更(&V) | テキストパネルの変更を破棄(&V) | Dis&card Text Panel Changes | `lyric.discardText` |
| 　曲目資訊(&M) | 曲情報(&M) | Song &Metadata | `menu.lyric.meta` |
| 　　編輯曲目資訊…(&E) | 曲情報を編集(&E)… | &Edit Song Metadata… | `lyric.meta.edit` |
| 　　同步 [ti] 與顯示標題…(&T) | [ti] と表示タイトルを同期(&T)… | Sync [ti] and Display &Title… | `lyric.meta.syncTitle` |
| 　　由資訊區塊補齊 ar／al…(&A) | 情報ブロックから ar／al を補完(&A)… | Fill &ar/al from Info Block… | `lyric.meta.fillArtistAlbum` |
| 　　清除舊檔標記…(&K) | 旧ファイルの目印を削除(&K)… | Clear Legacy Mar&kers… | `lyric.meta.clearLegacy` |
| 播放(&P) | 再生(&P) | &Playback | `menu.playback` |
| 　播放／暫停(&P) | 再生／一時停止(&P) | &Play/Pause | `play.toggle` |
| 　停止(&S) | 停止(&S) | &Stop | `play.stop` |
| 　播放選取範圍(&A) | 選択範囲を再生(&A) | Pl&ay Selection | `play.selection` |
| 　倒退(&B) | 少し戻る(&B) | Skip &Back | `play.back` |
| 　前進(&F) | 少し進む(&F) | Skip &Forward | `play.forward` |
| 　移至開頭(&H) | 先頭に戻る(&H) | Go to S&tart | `play.home` |
| 　播放頭移到選取處(&G) | 再生位置を選択位置へ移動(&G) | &Move Playhead to Selection | `play.toSelection` |
| 　速度(&D) | 速度(&D) | Spee&d | `menu.play.speed` |
| 　　0.5×(&1) | 0.5×(&1) | &1  0.5× | `play.speed.050` |
| 　　0.75×(&2) | 0.75×(&2) | &2  0.75× | `play.speed.075` |
| 　　1.0×(&3) | 1.0×(&3) | &3  1.0× | `play.speed.100` |
| 　　1.25×(&4) | 1.25×(&4) | &4  1.25× | `play.speed.125` |
| 　　1.5×(&5) | 1.5×(&5) | &5  1.5× | `play.speed.150` |
| 　　自訂…(&C) | 任意の速度(&C)… | &Custom… | `play.speed.custom` |
| 　A-B 循環(&L) | A-B ループ(&L) | A-B &Loop | `menu.play.loop` |
| 　　啟用循環(&E) | ループ再生(&E) | &Loop Playback | `play.loop.enable` |
| 　　設定 A 點(&A) | A 点を設定(&A) | Set Point &A | `play.loop.setA` |
| 　　設定 B 點(&B) | B 点を設定(&B) | Set Point &B | `play.loop.setB` |
| 　　循環選取範圍(&S) | 選択範囲をループ(&S) | Loop &Selection | `play.loop.selection` |
| 　　循環目前行(&C) | 現在の行をループ(&C) | Loop &Current Line | `play.loop.line` |
| 　　清除循環(&X) | ループを解除(&X) | Clea&r Loop | `play.loop.clear` |
| 　音量(&V) | 音量(&V) | &Volume | `menu.play.volume` |
| 　　增大(&U) | 上げる(&U) | &Up | `play.volume.up` |
| 　　減小(&D) | 下げる(&D) | &Down | `play.volume.down` |
| 　　靜音(&M) | ミュート(&M) | &Mute | `play.volume.mute` |
| 　輸出裝置(&O) | 出力デバイス(&O) | &Output Device | `menu.play.device` |
| 　延遲校正…(&K) | 遅延補正(&K)… | Latency &Calibration… | `play.calibrate` |
| 　混入點擊音(&M) | タイムタグでクリック音を鳴らす(&M) | Cl&ick at Time Tags | `play.click` |
| 時間標籤(&T) | タイムタグ(&T) | &Timing | `menu.timing` |
| 　打點模式(&M) | タップモード(&M) | Tap &Mode | `tag.tapMode` |
| 　打樁模式（先打樁再蓋）(&K) | 区切り打ちモード（先に区切ってから打つ）(&K) | Stakes Mode — Stake First, Then Tap (&K) | `tag.stakeMode` |
| 　快速打點（全螢幕）(&V) | クイックタップ（全画面）(&V) | &Quick Tap (Full Screen) | `tag.quickTap` |
| 　依假名編輯(&R) | かなで編集(&R) | &Y  Kana-First Editing | `menu.tag.kanaEdit` |
| 　　先打樁再蓋(&S) | 先に区切ってから打つ(&S) | &Stake First, Then Tap | `tag.kanaEdit.stakeFirst` |
| 　　邊打樁邊蓋(&T) | 打ちながら区切る(&T) | Cut While &Tapping | `tag.kanaEdit.cutWhileTapping` |
| 　打點對象(&G) | タップ対象(&G) | Tap Tar&get | `menu.tag.target` |
| 　　行頭（第 1 段）(&L) | 行頭（1 回目）(&L) | &Line Starts (First Pass) | `tag.target.line` |
| 　　逐字（第 2 段）(&W) | 単位ごと（2 回目）(&W) | &Word by Word (Second Pass) | `tag.target.word` |
| 　　讀音行（目前行的假名行時間獨立時）(&R) | かな行（タイミングが独立している行のみ）(&R) | &Kana Line (Lines with Independent Kana Timing) | `tag.target.reading` |
| 　　假名（依全假名打點）(&K) | すべてのかな（かなに沿って打つ）(&K) | &All Kana (Tap Along the Kana) | `tag.target.kana` |
| 　　樁＝打樁模式（先打樁再蓋）(&S) | 区切り＝区切り打ちモード（先に区切ってから打つ）(&S) | &Stakes = Stakes Mode (Stake First, Then Tap) | `tag.target.stake` |
| 　打點（蓋章）(&S) | タイムタグを打つ(&S) | &Stamp | `tag.stamp` |
| 　設為播放頭位置(&H) | 再生位置に合わせる(&H) | Set to Play&head | `tag.setToPlayhead` |
| 　上一個單位(&P) | 前の単位(&P) | &Previous Unit | `tag.prevUnit` |
| 　下一個單位(&N) | 次の単位(&N) | &Next Unit | `tag.nextUnit` |
| 　上一行(&U) | 前の行(&U) | Previo&us Line | `tag.prevLine` |
| 　下一行(&D) | 次の行(&D) | Ne&xt Line | `tag.nextLine` |
| 　第一行(&I) | 最初の行(&I) | &J  First Line | `tag.firstLine` |
| 　最後一行(&W) | 最後の行(&W) | &W  Last Line | `tag.lastLine` |
| 　微調(&J) | 微調整(&J) | Nu&dge | `menu.tag.nudge` |
| 　　+50 ms(&1) | +50 ms(&1) | &1  +50 ms | `tag.nudge.plus50` |
| 　　−50 ms(&2) | −50 ms(&2) | &2  −50 ms | `tag.nudge.minus50` |
| 　　+100 ms(&3) | +100 ms(&3) | &3  +100 ms | `tag.nudge.plus100` |
| 　　−100 ms(&4) | −100 ms(&4) | &4  −100 ms | `tag.nudge.minus100` |
| 　　+10 ms(&5) | +10 ms(&5) | &5  +10 ms | `tag.nudge.plus10` |
| 　　−10 ms(&6) | −10 ms(&6) | &6  −10 ms | `tag.nudge.minus10` |
| 　　+1 ms(&7) | +1 ms(&7) | &7  +1 ms | `tag.nudge.plus1` |
| 　　−1 ms(&8) | −1 ms(&8) | &8  −1 ms | `tag.nudge.minus1` |
| 　　單組 +50 ms(&M) | グループ +50 ms(&M) | &M  Group +50 ms | `tag.groupShift.plus50` |
| 　　單組 −50 ms(&N) | グループ −50 ms(&N) | &N  Group −50 ms | `tag.groupShift.minus50` |
| 　　單組 +10 ms(&G) | グループ +10 ms(&G) | &G  Group +10 ms | `tag.groupShift.plus10` |
| 　　單組 −10 ms(&H) | グループ −10 ms(&H) | &H  Group −10 ms | `tag.groupShift.minus10` |
| 　　單組 +100 ms(&K) | グループ +100 ms(&K) | &K  Group +100 ms | `tag.groupShift.plus100` |
| 　　單組 −100 ms(&L) | グループ −100 ms(&L) | &L  Group −100 ms | `tag.groupShift.minus100` |
| 　設定時間…(&T) | 時刻を入力(&T)… | Set &Time… | `tag.setTime` |
| 　在錨點間自動均分(&E) | アンカー間に均等に割り振る(&E) | Distribute &Evenly Between Anchors | `tag.distribute` |
| 　整段平移…(&O) | まとめてずらす(&O)… | Shi&ft Times… | `tag.shift` |
| 　比例縮放…(&C) | 比率で伸縮(&C)… | Sc&ale Times… | `tag.scale` |
| 　清除時間(&X) | タイムタグを削除(&X) | &Clear Time Tags | `tag.clear` |
| 　停留字元補完(&F) | 非発音文字のタイムタグ補完(&F) | Stall-Character Fi&ll | `menu.tag.fill` |
| 　　套用到選取(&S) | 選択範囲に適用(&S) | Apply to &Selection | `tag.fill.selection` |
| 　　套用到全曲…(&A) | 曲全体に適用(&A)… | Apply to &All… | `tag.fill.all` |
| 　　補完設定…(&T) | 補完の設定(&T)… | Fill Se&ttings… | `tag.fill.settings` |
| 　修正零間隔重複標籤…(&Z) | 間隔ゼロで重複したタイムタグを修正(&Z)… | Fix &Zero-Gap Duplicate Tags… | `tag.fixDupZero` |
| 　修復逆序…(&Q) | 逆順のタイムタグを修正(&Q)… | Fix Out-of-O&rder Time Tags… | `tag.fixOrder` |
| 　行頭對齊第一個單位…(&L) | 行頭を最初の単位に揃える(&L)… | Al&ign Line Start to First Unit… | `tag.alignLineHead` |
| 　行尾對齊下一行的行頭…(&B) | 行末を次の行の行頭に揃える(&B)… | &B  Align Line End to Next Line Start… | `tag.fixEndOverlap` |
| 　全曲偏移（@Offset）…(&A) | 全体オフセット（@Offset）(&A)… | Global &Offset (@Offset)… | `tag.offset` |
| 工具(&O) | ツール(&O) | T&ools | `menu.tools` |
| 　驗證(&V) | 検証(&V) | &Validation | `menu.tools.validate` |
| 　　立即驗證全曲(&V) | 曲全体を今すぐ検証(&V) | &Validate Whole Song Now | `tools.validate.now` |
| 　　跳至目前問題(&G) | 現在の問題へ移動(&G) | &Go to Current Issue | `tools.validate.goto` |
| 　　下一個問題(&N) | 次の問題(&N) | &Next Issue | `tools.validate.next` |
| 　　上一個問題(&P) | 前の問題(&P) | &Previous Issue | `tools.validate.prev` |
| 　　此類提醒不再顯示(&D) | この種類の提案を今後表示しない(&D) | &Don't Show This Kind of Suggestion | `tools.validate.dontShow` |
| 　　略過這一項(&S) | この項目をスキップ(&S) | &Skip This Item | `tools.validate.skip` |
| 　　篩選(&F) | フィルター(&F) | &Filter | `menu.tools.validate.filter` |
| 　　　錯誤(&E) | エラー(&E) | &Errors | `tools.validate.filter.error` |
| 　　　警告(&W) | 警告(&W) | &Warnings | `tools.validate.filter.warning` |
| 　　　資訊(&I) | 情報(&I) | &Info | `tools.validate.filter.info` |
| 　　　提醒(&R) | 提案(&R) | &Suggestions | `tools.validate.filter.reminder` |
| 　批次轉換…(&B) | 一括変換(&B)… | &Batch Convert… | `tools.batch` |
| 　批次整理曲目資訊…(&N) | 曲情報の一括整理(&N)… | Batch Clean Up Song &Metadata… | `tools.batchMeta` |
| 　同曲多版本對齊…(&A) | 同じ曲の別バージョンを揃える(&A)… | &Align Versions of a Song… | `tools.alignVersions` |
| 　慣例 Profile(&C) | 表記ルールのプロファイル(&C) | &Convention Profiles | `menu.tools.conventions` |
| 　　依慣例辨識目前歌詞…(&R) | 表記ルールで現在の歌詞を認識(&R)… | &Recognize Current Lyrics by Convention… | `tools.conventions.recognize` |
| 　　指定每組的角色…(&G) | グループごとの役割を指定(&G)… | Assi&gn Roles per Group… | `tools.conventions.roles` |
| 　　開檔時的辨識結果…(&V) | ファイルを開いたときの認識結果(&V)… | &View Recognition Results from Opening… | `tools.conventions.openResults` |
| 　　還原開檔時的辨識(&U) | ファイルを開いたときの認識を元に戻す(&U) | &Undo Recognition from Opening | `tools.conventions.revert` |
| 　　另存目前設定…(&S) | 現在の設定を保存(&S)… | &Save Current Settings… | `tools.conventions.save` |
| 　　管理…(&M) | 管理(&M)… | &Manage… | `tools.conventions.manage` |
| 　擴充外掛…(&E) | プラグイン(&E)… | &Plug-ins… | `tools.plugins` |
| 　啟動桌面歌詞(&D) | デスクトップ歌詞を起動(&D) | Launch &Desktop Lyrics | `tools.launchLyrics` |
| 　修復捷徑…(&L) | ショートカットの修復(&L)… | Repair Shor&tcuts… | `tools.repairShortcuts` |
| 　重設所有提醒(&R) | 非表示にした提案をすべて再表示(&R) | &Reset Dismissed Suggestions | `tools.resetReminders` |
| 　鍵盤快捷鍵…(&K) | キーボードショートカット(&K)… | &Keyboard Shortcuts… | `tools.shortcuts` |
| 　選項…(&O) | オプション(&O)… | &Options… | `tools.options` |
| 說明(&H) | ヘルプ(&H) | &Help | `menu.help` |
| 　使用說明(&H) | 使い方(&H) | &Help Contents | `help.contents` |
| 　鍵盤快捷鍵一覽(&K) | キーボードショートカット一覧(&K) | &Keyboard Shortcut Reference | `help.shortcuts` |
| 　桌面歌詞支援的平台(&P) | デスクトップ歌詞の対応プラットフォーム(&P) | Desktop Lyrics &Platform Support | `help.platforms` |
| 　隱私說明(&V) | プライバシーについて(&V) | Pri&vacy Notice | `help.privacy` |
| 　開啟記錄檔位置(&L) | ログファイルの場所を開く(&L) | Open &Log Folder | `help.logs` |
| 　開發用統計…(&D) | 開発用統計(&D)… | &Development Statistics… | `help.devStats` |
| 　授權與第三方聲明(&I) | ライセンスとサードパーティ通知(&I) | L&icenses and Third-Party Notices | `help.licenses` |
| 　關於 Qt(&Q) | Qt について(&Q) | About &Qt | `help.aboutQt` |
| 　關於 {studio}(&A) | {studio} のバージョン情報(&A) | &About {studio} | `help.about` |

## 3. 只在右鍵選單出現的指令（studio-ui §3.1）

| 繁中 | 日文 | 英文 | ID |
|---|---|---|---|
| 從這裡播放(&P) | ここから再生(&P) | &Play from Here | `context.playHere` |
| 播放頭移到這裡(&H) | 再生位置をここに移動(&H) | Move Play&head Here | `context.playheadHere` |
| 在這裡設定 A 點(&A) | ここを A 点に設定(&A) | Set Point &A Here | `context.loopAHere` |
| 在這裡設定 B 點(&B) | ここを B 点に設定(&B) | Set Point &B Here | `context.loopBHere` |

- 這四個的助記符是本份新定的（studio-ui §3.2 只列項目、沒寫字母）。

### 3.1 只有快捷鍵的指令（studio-ui §4.2）

| 繁中 | 日文 | 英文 | ID |
|---|---|---|---|
| 速度降一級 | 速度を一段階下げる | Slower | `play.speed.slower` |
| 速度升一級 | 速度を一段階上げる | Faster | `play.speed.faster` |

- 不在選單裡、沒有助記符；文字給快捷鍵編輯器與工具提示用。

## 4. 待確認事項

- 用語：§1 的日文、英文，有日文、英文使用者的意見時再調整（特別是「工作目錄＝working folder」「同時歌詞軌＝simultaneous lyrics track」「合唱＝unison」「時間標籤選單＝Timing」）。
- 助記符：§2、§3 的三語字母。
- 「停留字元」的日文「非発音文字」是暫定的新造詞（促音「っ」嚴格說不是不發音，目前尚無定論）：先沿用，之後有日文使用者的意見再換；英文 Stall-Character Fill 照 glossary。
- 代碼的句子（diagnostics 的代碼，三語）在 `apps/i18n/codes_*.ts`。

## 5. 繁中訊息的用語風格

介面訊息採用 Windows XP 時代微軟繁中的技術用語：死板但專業，例如「檔案名稱、目錄名稱或磁碟區標籤語法錯誤。」「檔案不在了」「取代之後原本的內容就不見了。」這類口語對一般人親切，但技術使用者讀久了會覺得冗贅，因此不採用。

### 5.1 規則

1. **書面語、完整主述**：先陳述狀態或原因，再說結果或要使用者做什麼。「無法讀取「X」。檔案不存在，或您沒有讀取這個檔案的權限。」
2. **不用口語助詞與口語動補**：「了」（表完成時改「已…」）、「就」、「喔」、「吧」、「一下」（動作的「按一下」除外）、「不見了」、「弄」、「搞」、「先…再說」。
3. **狀態用「已／未／無法／找不到」**：已變更、已設定、未套用、未選取、無法開啟、找不到檔案、存取被拒、已毀損（不用「損毀」）。
4. **動作用固定術語**（§5.2），按鈕與訊息裡的說法一致。
5. **確認句固定兩段**：第一段陳述（「「X」已經存在。」），第二段問句（「要取代現有的檔案嗎？」）；後果另起一句、用「將」（「取代後，原有的內容將無法復原。」）。
6. **稱呼**：要稱呼時用「您」（XP 時代的慣例）；能省略主詞就省略。
7. **路徑、檔名用「」括起**；數值與單位照現行。

### 5.2 用語對照

| 口語（現在） | 改成 |
|---|---|
| 不在了、不見了 | 不存在、找不到 |
| 讀不到、打不開 | 無法讀取、無法開啟 |
| 壞了 | 已毀損 |
| 改過了 | 已變更（內容）、已修改（設定） |
| 設好了、量好了 | 已設定、量測完成 |
| 沒有套用 | 未套用變更 |
| 丟掉 | 捨棄 |
| 收起來 | 隱藏 |
| 打開（視窗、檔案） | 開啟 |
| 點一下 | 按一下 |
| 照…（做） | 依… |
| 你勾的 | 您選取的 |
| 讀不出（時間、數字） | 無法解析；值不對時「不是有效的…」 |
| 看不懂、認不得、認不出 | 無法辨識；分類時「無法判斷」 |
| 寫不出、寫不進去、註冊不了、開不了 | 無法寫出、無法寫入、無法註冊、無法開啟 |
| 照原樣保留、原文照留 | 已保留原樣、並保留原文 |
| 照讀、照算 | 已依原寫法讀取、已依原值計算 |
| 當作 0、當作沒寫 | 以 0 處理、視為未設定 |
| 沒有…、沒…（表未做） | 未… |
| 拿掉 | 移除 |
| 太大、太多、太長 | 過大、過多、過長 |
| 當掉了 | 異常終止 |
| 這次、這一次 | 本次 |
| 這個格式 | 此格式 |
| 程式照常 | 程式繼續執行 |
| 和（並列、比較） | 與 |
| 不能寫、不能用、清不掉、存不進去 | 無法寫入、無法使用、無法清除、無法儲存 |
| 只在這次執行有效 | 僅在本次執行期間有效 |
| 還沒…（設定） | 尚未… |
| 記不住、記不下來 | 無法記住（程式記得的選擇、位置、設定一律說「記住」；「記錄」只用在記錄檔、讀音表與次數） |
| 這裡只能看 | 此處僅供檢視 |
| 不能和…互相包含（規則） | 不得與…互相包含 |
| （例：…） | （例如…） |
| 壞掉的、損壞 | 毀損的、已毀損 |
| 存（檔案）、改動、那裡（位置） | 儲存、修改內容、該處 |
| 讀不懂的地方 | 無法解析之處 |
| 存好了、復原了、改用了（完成） | 已儲存、已復原、已改用 |
| X 不了、X 不出來、打不開（失敗） | 無法 X、無法寫出、無法開啟 |
| 剛剛改過了，請再做一次 | 已變更，請重新執行 |
| 都已經…了，沒有要改的 | 均已…，無需變更 |
| 當（作為）、搬到 | 作為、移至 |
| 留著、一起（配對、時間） | 保留、連同 |
| 把 X 拖進、把 X 移到、收進（位置） | 將 X 拖放至、將 X 移至、收在…中 |
| 不必、不用（不需要做） | 不需 |
| 讀不回來、對不回來 | 無法讀回、無法對應 |
| 目前不在、接回來（螢幕） | 目前未連接、重新連接 |
| 是空的、挑一個、點一首（清單、選歌） | 沒有歌曲、選擇、點選 |
| 照了、沒照（記住的設定） | 已套用、未套用 |
| 在表裡、改名保留、猜的 | 在表中、重新命名並保留、推測 |
| 對不上（假名與原文、時間） | 與…不一致、不一致 |
| 開著（預覽、模式）、沒有開 | 開啟期間、未開啟 |
| 對不齊、沒對上、對上 | 未對齊、未對上、已對齊 |
| 沒有做任何事、要改的地方（行） | 未做任何變更、需要變更之處（的行） |
| 你（的覆寫、的樣式包）、蓋在…上面 | 您（的覆寫、的樣式包）、套用在…之上 |
| 細修、按住連續、換一首歌就歸零 | 細調、按住可連續調整、換曲時歸零 |
| 這一頁只說明，不能改；這裡的變更馬上存 | 此頁僅供說明，無法變更；此處的變更會立即儲存 |
| 每蓋一下就補、標過的時間一律不動 | 每蓋一次章即補上、已標記的時間一律不變更 |
| 照原樣、寫進去、拿掉、各自一個、換算進時間（選項值） | 保持原樣、寫入、移除、各自獨立、換算至時間 |
| 會丟（影響預覽的結果、按鈕、篩選） | 將捨棄（「套用（將捨棄 N 個時間）」「只看將捨棄的」；dialogs §2 同步） |
| 要你選、丟什麼、你的選擇（影響預覽的結果與欄名） | 需要選擇、捨棄項目、您的選擇（dialogs §2 同步） |
| 你改的、從候選挑的、你加的（讀音表「怎麼來的」） | 您修改的、從候選中選取的、您新增的 |
| 你、你的（稱呼） | 您、您的；「你現在的平台」→「您目前的平台」、「蓋過」→「已被…覆蓋」 |
| 怎麼來的、用在、最後一次（欄名） | 來源、使用於、上次使用 |
| 跳過（自動推測讀音的分區、摘要） | 略過（與影響預覽一致） |
| 要補、已補、沒套上、加進來、跳到那一行 | 將補上、已補上、未套用、加入、跳至該行 |
| 照我的讀音表（這首／別首歌學到的） | 依我的讀音表（取自本曲／取自其他歌曲）；「我的讀音表」照「我的文件」慣例保留 |
| 認不出、整組不分、沒處理完、丟了哪些時間、搬行時拿掉、改錨、沒有原文可以照寫、可能分錯（辨識結果的分區） | 無法辨識、未分軌、未處理完成、捨棄的時間、移動行時移除、變更錨點、無原文可保持原樣寫出、可能分軌錯誤（dialogs §9、studio-ui §1.9 的分區清單同步） |
| 這首不自動分軌、這首不用（勾選框、提示列按鈕） | 此曲不自動分軌、此曲不使用；規格敘述裡的「這首不自動分軌」是功能名稱，指同一功能 |
| 勾著的是還原著的／會套用的 | 勾選的項目即為已還原／將會套用 |
| 這一下沒有蓋、沒開、關了（Rust 版打點、循環） | 此次未蓋章、未開啟、已關閉循環；「擱置」是 tap-flow 定義的狀態名稱，保留 |
| 只用在這次、沒存起來、認不出（延遲校正結果） | 僅套用於本次、無法儲存、無法識別 |
| 對不上這一行、沒有對到的 | 與此行不一致、未對應的 |
| 從沒存過、原來的歌詞檔、從清單拿掉、刪不掉它、還沒動、上次沒有正常結束、下面是（自動存檔與復原） | 從未儲存、原始歌詞檔、從清單移除、無法將其刪除、尚未變更、上次未正常結束、以下是 |
| 打開、關著、沒有開、換了、中斷了、同步好了、排好了、這首（歌）、照（某設定）找、帶你去、藏起來、讀得到、照樣播、對方停了、用不到、拖中間、兩指、要什麼、拿來做什麼、不給的話、先不要（Android） | 開啟、關閉、未開啟、已變更、已中斷、已同步、已重新排序、此曲／此歌曲、依……尋找、引導您前往、隱藏、能讀取、繼續播放、對方結束後、不需要、拖曳中央、雙指、所需權限、用途、若不允許、現在不要 |
| 掛不上、切法沒有變、跨了好幾行、這一次不做、沒有地方放、不勾就丟掉、明寫的、不動、你聽到的、主歌詞軌上不用、作用在、判斷不出來、正在轉、被別的程式佔用、看不懂、時間是負的、先放、量好了（切分、整理、軌道、匯出、批次、剪貼簿、校正） | 無法套用、切分沒有變更、跨越多行、本次未執行、無處可放、未勾選即捨棄、明確寫出的、不變更、您聽到的、不適用於主歌詞軌、僅適用於、無法判斷、正在轉換、正由其他程式使用、無法辨識、為負值、先播放、量測完成（術語表登錄的功能名稱照登錄的寫） |
| 那些字會、有幾項沒有做到、讀進來時已經切好、對照用這裡不改、沒有補、跟著、照它、算一組、照下面的樣子、照常要用、改了之後新出現、照樣可以、對不上、還沒做好、記住了、要靠……才知道、讀不了、已經有值（Studio 其餘與桌面歌詞） | 這些文字將、下列項目未能完成、讀入時已完成切分、供對照此處不修改、未補上、隨……移動、將依此設定、視為一組、請參照下方、仍使用、變更後將新增、仍可、無法對應、尚未完成、已記住、需透過……取得、無法讀取、已有值 |
| 複製了、選目標的第一個字用、沒在播放、會預捲、改這一個、改前一個、清除這個時間、不能用 | 已複製、請選取目標的第一個字再使用、未播放、將預捲、修改此時間、修改前一個時間、清除此時間、無法使用 |
| 照（照主行、照全假名打點、照假名編輯、照相同的字／照順序、照原本的時間、照上一行、照原檔與設定、照設定、照原文字） | 依（「照」一律寫「依」，功能名稱一併；glossary 註記舊稱） |
| 這首歌（診斷訊息 overlay.lyrics_not_found、加入的資料夾） | 此歌曲 |
| 快速上手的說明（第一次先做、你聽到的、管幾個字、打一整行、會失去的、你平常用的、改了會自動重讀、要先關掉再放） | 初次使用時請先執行、您聽到的、涵蓋的字數、輸入整行、將遺失的、您慣用的、內容變更後會自動重新讀取、放入前請先關閉；操作步驟用「請……」 |
| 拿掉（從紀錄拿掉、拿掉的ルビ、拿掉前綴、拿掉了這根樁）、看不懂（時間）、認不出（格式）、打開（控制面板、選單、設定）、太長、沒有套用成功、寫不出、沒有開啟、對不回、只讀 | 移除（從紀錄中移除、移除的ルビ、移除前綴、已移除此樁）、無效／不是有效的時間、無法辨識、開啟、過長、未能套用、無法寫出、未開啟、無法對應、唯讀（意思是讀取其中一部分時寫「僅讀取」） |
| 還沒…（狀態）、還沒有…（時間、演唱者、記錄檔） | 尚未…、尚無… |
| 沒有可以…的、沒有要改的、沒有要整理的地方 | 沒有可…的、無需變更、沒有需要整理之處 |
| 這一版還不能…、這一版先不… | 目前版本無法…、目前版本不… |
| 沒有改、沒有改成功、還在執行、已經開著 | 未變更、無法變更、仍在執行中、已在執行中 |
| 這裡、這裡改的、一起改、自己的（單位、段落） | 此處、此處的變更、一併改為、獨立的／該段的 |
| 怎麼裝、哪一個、哪一份、用哪一份歌詞 | 安裝方式、詳細資料請參閱…、使用的歌詞 |
| 放進、勾（動詞）、先關掉 X | 放入、勾選、請先關閉 X |
| 錄到 X、錄錯了、停 2 秒就錄完、接著按、沒有接手把、換（對象）、放慢、加快（按鍵與手把） | 已錄製 X、如有錯誤、停止 2 秒後結束錄製、請繼續按、未連接、切換、降低速度、提高速度 |
| 時間跟著字、跟著主行、跟著系統、跟著哪一個播放器 | 時間隨文字移動、依主行、跟隨系統、跟隨的播放器 |
| 要…嗎（接在逗號後面） | 陳述句以句號結束，問句另起一句（§5.1 第 5 項） |

### 5.3 改寫範例

| 現在 | 改成 |
|---|---|
| 讀不到「song.lrc」：檔案不在了，或 App 沒有讀取權限。 | 無法讀取「song.lrc」。檔案不存在，或您沒有讀取這個檔案的權限。 |
| 「song.lrc」已經存在，要取代它嗎？現有的檔：2000-01-01 00:00　取代之後原本的內容就不見了。 | 「song.lrc」已經存在（修改日期：2000-01-01 00:00）。要取代現有的檔案嗎？取代後，原有的內容將無法復原。 |
| demo.kstproj 有未儲存的變更　要先儲存嗎？ | 「demo.kstproj」已經變更。要儲存變更嗎？ |
| 記住的歌詞檔不在了：照一般的順序找。 | 找不到先前指定的歌詞檔，改依預設的搜尋順序尋找。 |
| 上次匯出的資料夾不見了：{0} | 找不到上次匯出的資料夾：「{0}」 |
| 工作目錄設好了。 | 已設定工作目錄。 |
| 捷徑都照你勾的設定好了。 | 已依您選取的項目建立捷徑。 |
| 文件剛剛改過了，請再做一次。 | 文件已在操作期間變更，請重新執行。 |
| 我的讀音表：檔案壞了，先不學也不改（在「我的讀音表…」可以清除）。 | 「我的讀音表」檔案已毀損，已停止學習與修改。可在「我的讀音表…」中清除。 |
| 「{0}」已經有了，要取代嗎？ | 「{0}」已經存在。要取代嗎？ |
| 全部取消勾選了，沒有套用。 | 未選取任何項目，未套用變更。 |
| 第 {0} 行不在了；沒有套用。 | 第 {0} 行已不存在，未套用變更。 |
| 預覽開著時歌詞改過了，沒有套用；請重新推測。 | 預覽期間歌詞已變更，未套用結果。請重新執行推測。 |
| 這個專案有較新版本存的資料，其中 %n 個欄位所在的地方你改過了，這次存檔會丟掉它們。要繼續嗎？ | 這個專案包含較新版本寫入的資料，其中 %n 個欄位位於您修改過的部分，儲存時將會捨棄。要繼續嗎？ |
| 控制面板收起來了，桌面歌詞照常執行。要再打開：再啟動一次桌面歌詞，或用系統匣的「顯示控制面板」。要結束：按「結束桌面歌詞」。 | 控制面板已隱藏，桌面歌詞仍在執行中。若要再次顯示，請重新啟動桌面歌詞，或按一下系統匣圖示的「顯示控制面板」。若要結束，請按一下「結束桌面歌詞」。 |
| 量好了 | 量測完成。 |

### 5.4 範圍與做法

- **範圍**：訊息（錯誤、確認、警告、狀態列與提示列、診斷代碼的句子）、說明文字、選項旁的提示。
- **逐句判讀、逐句改寫，不用腳本取代**：同一個詞在不同的句子裡意思不同，整批取代會改錯。
- 日文、英文、韓文的翻譯表都以繁中原文當鍵：改了繁中，三語的譯文要搬到新的鍵上；`cargo xtask check` 的 i18n 一項會擋下漏掉的。
- **診斷代碼的句子**：畫面上的繁中是 `apps/i18n/codes_zh_TW.ts` 的譯文（鍵是代碼 ID，Qt 版與 Rust 版都讀它），不是 `docs/spec/diagnostics.md` 的說明欄（那是給開發者的規格）。改繁中只動譯文，鍵與其他語言不受影響；`{參數}` 必須原樣保留。
- 日文、英文本來就照各自的軟體慣例（§1），本節只規範繁中。
