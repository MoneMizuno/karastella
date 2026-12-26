"""指定每組的角色（暫定 PV-167）：開檔的自動分軌猜錯時（例：假名行被當成同時歌詞），直接說「每組第 1／2／3
行是什麼」，整首一起重新分軌，不用逐行改。

- 組：主軌裡同時開始、排在一起的行（兩行以上）。第 1 行固定是原文（假名行要掛在它上面）。
- 流程：先還原開檔時的辨識（能還原的；一個復原步驟）→ 對話框列前三組、每個位置選一種角色 → 套用（核心
  `roles_plan`＋`convention_commit`；一個復原步驟 `recognize_roles`）。取消時把還原那一步退回去。
- 翻譯、羅馬字、同時歌詞各建一條新的軌（同一種只建一條）。
- 指定的角色記進這首記住的設定（核心 `song_record` 的 `roles`）：下次開同一首時核心照它先還原、再重新分軌。
- 組由核心算（`role_groups`），Rust 版 Studio 用同一個函式。
"""

from karastella_qt.dialogs import Dialog
from karastella_qt.i18n import translate
from PySide6.QtCore import Qt
from PySide6.QtWidgets import QComboBox, QDialogButtonBox, QGridLayout, QLabel, QVBoxLayout

# (角色, 名稱)；main＝留在主軌
ROLES = ("main", "kana", "translation", "romanization", "simultaneous")
# 每個位置預設的角色（第 1 行固定原文；三行式＝原文＋假名＋翻譯）
DEFAULTS = ("main", "kana", "translation")
# 列出的組數、每組最多幾行
SHOWN = 3
MAX_LINES = 6


def role_text(role):
    return {
        "main": translate("Roles", "原文（留在主軌）"),
        "kana": translate("Roles", "假名行"),
        "translation": translate("Roles", "翻譯"),
        "romanization": translate("Roles", "羅馬字"),
        "simultaneous": translate("Roles", "同時歌詞"),
    }[role]


def line_text(row):
    units = row[7]
    return "".join(u[1] for u in units) if units else (row[8] or "")


def groups_of(session):
    """主軌裡同時開始、排在一起的行（兩行以上；核心 `role_groups`）：[[列, …], …]。"""
    out = []
    for ids in session.role_groups():
        g = []
        for line in ids:
            r = session.row_of_line(line)
            if r is not None:
                g.append(session.rows(r, r + 1)[0])
        if len(g) >= 2:
            out.append(g)
    return out


def changed_lines(groups, roles):
    """照 `roles` 會離開主軌的行數：每組第 2 行起，角色不是原文的行。"""
    return sum(1 for g in groups for p in range(1, min(len(g), len(roles))) if roles[p] != "main")


class RolesDialog(Dialog):
    def __init__(self, parent, groups):
        super().__init__(parent)
        self.setObjectName("dialog.roles")
        self.setWindowTitle(translate("Roles", "指定每組的角色"))
        shown = groups[:SHOWN]
        n = min(MAX_LINES, max(len(g) for g in shown))
        col = QVBoxLayout(self)
        intro = QLabel(
            translate("Roles", "同時開始的行視為一組（此曲共 {0} 組）。請參照下方前幾組，指定每組第幾行的類別，將套用至整首。").format(len(groups))
        )
        intro.setWordWrap(True)
        intro.setTextFormat(Qt.TextFormat.PlainText)
        col.addWidget(intro)
        grid = QGridLayout()
        for k in range(len(shown)):
            head = QLabel(translate("Roles", "第 {0} 組").format(k + 1))
            grid.addWidget(head, 0, k + 1)
        grid.addWidget(QLabel(translate("Roles", "角色")), 0, len(shown) + 1)
        self.boxes = []
        for p in range(n):
            grid.addWidget(QLabel(translate("Roles", "第 {0} 行").format(p + 1)), p + 1, 0)
            for k, g in enumerate(shown):
                cell = QLabel(line_text(g[p]) if p < len(g) else "—")
                cell.setTextFormat(Qt.TextFormat.PlainText)
                cell.setObjectName(f"roles.cell.{p}.{k}")
                grid.addWidget(cell, p + 1, k + 1)
            box = QComboBox()
            box.setObjectName(f"roles.role.{p}")
            for role in ROLES:
                box.addItem(role_text(role), role)
            default = DEFAULTS[p] if p < len(DEFAULTS) else "main"
            box.setCurrentIndex(ROLES.index(default))
            # 第 1 行固定是原文（假名行要掛在它上面）
            box.setEnabled(p > 0)
            grid.addWidget(box, p + 1, len(shown) + 1)
            self.boxes.append(box)
        col.addLayout(grid)
        note = QLabel(translate("Roles", "會先還原開檔時的自動分軌；翻譯、羅馬字、同時歌詞各建一條新的軌。"))
        note.setWordWrap(True)
        note.setTextFormat(Qt.TextFormat.PlainText)
        col.addWidget(note)
        buttons = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok | QDialogButtonBox.StandardButton.Cancel)
        buttons.button(QDialogButtonBox.StandardButton.Ok).setText(translate("Roles", "套用"))
        buttons.button(QDialogButtonBox.StandardButton.Cancel).setText(translate("Roles", "取消"))
        buttons.accepted.connect(self.accept)
        buttons.rejected.connect(self.reject)
        col.addWidget(buttons)

    def roles(self):
        return [b.currentData() for b in self.boxes]

    def set_role(self, position, role):
        self.boxes[position].setCurrentIndex(ROLES.index(role))
