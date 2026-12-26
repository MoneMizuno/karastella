"""照假名編輯（先打樁再蓋、邊打樁邊蓋；tap-flow §2.7；暫定，PV-168）：在 Studio 外面做的「準備全假名、只在假名上
打逐字時間」變成一種編輯方式，和現有的打點、打樁並存（不新增資料模型）。

進去時自動：讀音顯示切成雙行、時間軸的讀音列打開、游標落在假名上；假名對不上原文的行先說（行號旁有警示圖示）。
- B-1 先打樁再蓋：進打樁模式、游標換到讀音那一列——聽著循環的那一行先把拍點切好（不寫時間），再按 4 照全假名打點。
- B-2 邊打樁邊蓋：進打點模式、打點對象 4（照全假名打點）；Shift＋打點鍵＝切出游標那一站的第一拍再蓋（核心
  `tap_split_kana`，切與蓋同一步復原），打點鍵＝照現在的站蓋。
「把時間對回原文」不用另外做：對象 4 每一站本來就同時寫假名與原文（tap-flow §2.7）。
"""

from karastella_qt.i18n import translate
from PySide6.QtCore import QObject


class KanaEdit(QObject):
    def __init__(self, win, document, registry, tapping, staking):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.tapping = tapping
        self.staking = staking
        registry.action("tag.kanaEdit.stakeFirst").triggered.connect(self.stake_first)
        registry.action("tag.kanaEdit.cutWhileTapping").triggered.connect(self.cut_while_tapping)

    def _say(self, text):
        self.win.statusBar().showMessage(text, 8000)

    def _prepare(self):
        """讀音顯示切成雙行、時間軸的讀音列打開。沒有文件時 False。"""
        s = self.doc.session
        if s is None or s.row_count() == 0:
            self._say(translate("KanaEdit", "沒有可依假名編輯的歌詞。"))
            return False
        for cid in ("view.reading.twoLine", "view.timeline.lanes.reading"):
            a = self.reg.action(cid)
            if a.isEnabled() and not a.isChecked():
                a.trigger()
        return True

    def _misaligned_note(self):
        n = len(self.doc.table.model_.misaligned())
        return translate("KanaEdit", "有 {0} 行假名與原文不一致（行號旁有警示圖示）。").format(n) if n else ""

    def stake_first(self):
        """先打樁再蓋：進打樁模式、游標在讀音那一列。"""
        if not self._prepare():
            return
        if not self.staking.active:
            self.staking.enter()
        if not self.staking.active:
            return
        if self.staking.cursor is not None and self.staking.cursor[2] == "text":
            self.staking.toggle_row()
        text = translate("KanaEdit", "依假名編輯（先打樁再蓋）：在假名上切好拍點，再按 4 依全假名打點。")
        note = self._misaligned_note()
        self._say(translate("KanaEdit", "{0} {1}").format(text, note) if note else text)

    def cut_while_tapping(self):
        """邊打樁邊蓋：進打點模式、打點對象 4；Shift＋打點鍵＝切出那一站的第一拍再蓋。"""
        if not self._prepare():
            return
        if self.staking.active:
            self.staking.exit()
        if not self.tapping.active:
            self.tapping.enter_mode()
        if not self.tapping.active:
            # 進不去（例：沒有音訊）：打點模式已經在狀態列說明了
            return
        self.tapping.set_target("kana")
        text = translate("KanaEdit", "依假名編輯（邊打樁邊蓋）：Shift＋打點鍵＝切出此站的第一拍再蓋；打點鍵＝依目前的站蓋。")
        note = self._misaligned_note()
        self._say(translate("KanaEdit", "{0} {1}").format(text, note) if note else text)
