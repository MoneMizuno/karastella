"""記錄檔：寫在工作目錄的 logs/，可關掉；寫不進去只提示一次。"""

import json

from karastella_qt.logs import Logger
from karastella_qt.settings import Settings
from karastella_qt.workdir import Workdir


def lines(path):
    return [json.loads(x) for x in path.read_text(encoding="utf-8").splitlines()]


def test_events_are_written_and_repeats_merged(tmp_path):
    s = Settings(tmp_path / "config")
    work = tmp_path / "work"
    work.mkdir()
    log = Logger("studio")
    log.reopen(s, Workdir(work, "ok"))
    log.event("warning", "settings.unknown_key", "unknown key", key="a.b")
    log.event("warning", "settings.unknown_key", "unknown key", key="a.b")
    log.event("info", "settings.unknown_key", "unknown key", key="c.d")
    log.close()
    got = lines(work / "logs" / "studio.log")
    assert [g["code"] for g in got] == ["settings.unknown_key"] * 3
    assert got[0]["args"] == {"key": "a.b"} and got[0]["severity"] == "warning"
    assert got[1]["repeated"] == 1
    assert got[2]["args"] == {"key": "c.d"}


def test_turned_off_or_without_a_workdir_nothing_is_written(tmp_path):
    s = Settings(tmp_path / "config")
    work = tmp_path / "work"
    work.mkdir()
    assert s.save({"logging.studio": False}).ok
    log = Logger("studio")
    log.reopen(s, Workdir(work, "ok"))
    log.event("info", "settings.unknown_key", "x", key="k")
    log.close()
    assert not (work / "logs").exists()
    log.reopen(s, Workdir(None, "unset"))
    log.event("info", "settings.unknown_key", "x", key="k")
    assert log.recent[-1]["code"] == "settings.unknown_key"


def test_a_failure_is_reported_once(tmp_path):
    s = Settings(tmp_path / "config")
    work = tmp_path / "work"
    work.mkdir()
    (work / "logs").write_text("not a folder", encoding="utf-8")
    failures = []
    log = Logger("studio", on_failed=failures.append)
    log.reopen(s, Workdir(work, "ok"))
    log.event("warning", "settings.unknown_key", "x", key="k")
    log.event("warning", "settings.unknown_key", "y", key="k2")
    assert len(failures) == 1
    assert any(d["code"] == "log.write_failed" for d in log.recent)
    assert (work / "logs").read_text(encoding="utf-8") == "not a folder"
