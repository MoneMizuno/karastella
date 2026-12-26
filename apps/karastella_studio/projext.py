"""專案檔的副檔名（核心 `project::EXTENSION`；docs/design/branding.md §3）：存檔一律用新的 `.kstproj`，
改名前的 `.ktnproj` 照樣能開、照樣列在自動存檔與檔案對話框裡。"""

from pathlib import Path

import karastella

# 第一個是存檔用的
PROJECT_EXTENSIONS = tuple(karastella.PROJECT_EXTENSIONS)
PROJECT_PATTERNS = [f"*.{e}" for e in PROJECT_EXTENSIONS]


def is_project_path(path):
    """依副檔名看是不是專案檔（新舊兩種都認、不分大小寫）。"""
    return Path(path).suffix.lower().lstrip(".") in PROJECT_EXTENSIONS
