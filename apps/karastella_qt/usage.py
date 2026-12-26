"""開發用的使用計數器的入口。

實作在 `usage_dev.py`，只有 alpha 的發行物裡有（還有讓它作用的 `channel.txt`，由 tools/release.py 放）。
開發樹、測試、beta 以後的發行物都沒有 `channel.txt`，這裡的函式什麼都不做；beta 以後連 `usage_dev.py` 都不放
（閘門擋）。只記程式自己定的 ID 的次數，不記歌詞、檔名、路徑；不連網路。
"""

from pathlib import Path

CHANNEL_FILE = Path(__file__).resolve().parent / "channel.txt"

_active = None  # 作用中的 usage_dev.Counter


def channel():
    try:
        return CHANNEL_FILE.read_text(encoding="utf-8").strip()
    except OSError:
        return ""


def enabled():
    if channel() != "alpha":
        return False
    try:
        import karastella_qt.usage_dev  # noqa: F401
    except ImportError:
        return False
    return True


def bump(key, n=1):
    """記一次（沒作用時什麼都不做）。`key` 一定要是程式自己定的 ID，不可以帶使用者的內容。"""
    if _active is not None:
        _active.bump(key, n)


def install(app_name, app, settings, registry, logger=None, version="", force=False):
    """作用的條件成立時掛上計數，回傳 Counter；不然回 None。`force` 只給測試用（開發樹沒有 channel.txt）。"""
    global _active
    if settings is None or not (force or enabled()):
        return None
    from karastella_qt import usage_dev

    _active = usage_dev.install(app_name, app, settings, registry, logger, version)
    return _active


def uninstall():
    """測試用：拿掉作用中的計數器。"""
    global _active
    _active = None


def other(settings, app_name):
    """另一個程式（Studio 看桌面歌詞的）存下來的計數；沒有時回 None。"""
    if settings is None:
        return None
    state, _kept, _diags = settings.ui_state()
    d = state.get(f"dev_usage_{app_name}") if isinstance(state, dict) else None
    return d if isinstance(d, dict) else None
