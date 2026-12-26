"""專案覆寫的設定（選項的「只用在本專案」；design/dialogs §9.2「範圍」、settings §4）。

- 存在專案檔的 `settings`，由核心的 Session 管（`set_project_settings` 是一個復原步驟、算未存變更）。
- `effective(settings, session)`：使用者全域的值疊上這份專案的覆寫——Studio 端讀「能被專案覆寫的鍵」時一律用它
  （匯出、往返檢查在核心那邊疊）。
- 只有 settings §8「專案」欄打 ✓ 的鍵能覆寫（`Settings.project_keys`）；專案檔裡其他的鍵照原樣留著、不採用。
"""

import json

from karastella_qt.settings import Settings


def project_keys():
    return set(Settings.project_keys())


def overrides(session):
    """這份專案覆寫、會採用的值：{"表格.鍵": 值}（核心驗證過；不能覆寫或不合的鍵不列）。沒有文件時是空的。"""
    if session is None:
        return {}
    try:
        v = json.loads(session.project_values())
    except ValueError:
        return {}
    return v if isinstance(v, dict) else {}


class Effective:
    """全域（`karastella.toml`）疊上專案覆寫；`get(鍵, 預設)`。"""

    def __init__(self, settings, session):
        loaded = settings.load() if settings is not None else None
        self.values = dict(loaded.values) if loaded is not None else {}
        self.project = overrides(session)
        self.values.update(self.project)

    def get(self, key, default=None):
        v = self.values.get(key)
        return default if v is None else v


def effective(settings, session):
    return Effective(settings, session)
