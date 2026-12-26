"""Qt Quick 的繪製退路（boot.renderer_fallback）：Linux 建不起 OpenGL 時改用軟體繪製，
`KARASTELLA_RENDERER` 可以手動指定。設定繪製方式是整個程式的全域狀態，這裡把 `QQuickWindow.setGraphicsApi` 換成記錄器，
不真的改到其他測試。實際的效果在 Linux 測試環境上驗過（QT_XCB_GL_INTEGRATION=none 時原本空白、改用軟體繪製後畫得出來）。"""

import sys

import pytest
from karastella_qt import boot
from PySide6.QtQuick import QQuickWindow, QSGRendererInterface

SOFTWARE = QSGRendererInterface.GraphicsApi.Software


@pytest.fixture
def calls(monkeypatch, qapp):
    got = []
    monkeypatch.setattr(QQuickWindow, "setGraphicsApi", staticmethod(got.append))
    monkeypatch.delenv("KARASTELLA_RENDERER", raising=False)
    return got


def test_linux_without_opengl_uses_software(calls, monkeypatch):
    monkeypatch.setattr(sys, "platform", "linux")
    monkeypatch.setattr(boot, "_opengl_possible", lambda: False)
    assert boot.renderer_fallback() == "software"
    assert calls == [SOFTWARE]


def test_linux_with_opengl_keeps_the_default(calls, monkeypatch):
    monkeypatch.setattr(sys, "platform", "linux")
    monkeypatch.setattr(boot, "_opengl_possible", lambda: True)
    assert boot.renderer_fallback() == "default"
    assert calls == []


def test_windows_and_macos_do_not_probe(calls, monkeypatch):
    """Windows（Direct3D，Qt 自己退到 WARP）與 macOS（Metal）不試 OpenGL。"""
    monkeypatch.setattr(boot, "_opengl_possible", lambda: pytest.fail("不該試 OpenGL"))
    for platform in ("win32", "darwin"):
        monkeypatch.setattr(sys, "platform", platform)
        assert boot.renderer_fallback() == "default"
    assert calls == []


def test_manual_choice(calls, monkeypatch):
    monkeypatch.setattr(sys, "platform", "linux")
    monkeypatch.setattr(boot, "_opengl_possible", lambda: False)
    monkeypatch.setenv("KARASTELLA_RENDERER", "opengl")
    assert boot.renderer_fallback() == "default"
    monkeypatch.setattr(sys, "platform", "win32")
    monkeypatch.setenv("KARASTELLA_RENDERER", "software")
    assert boot.renderer_fallback() == "software"
    assert calls == [SOFTWARE]


def test_the_probe_runs_here(qapp):
    """這台（有顯示卡或 WARP 的 Windows、CI 的離屏）上探測本身不會出錯。"""
    assert boot._opengl_possible() in (True, False)
