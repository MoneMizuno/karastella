"""代碼的機器可讀表（diagnostics §5、§6、§11）與給 pyside6-lupdate 抓的翻譯鍵（§4.1）。

由 `cargo xtask i18n` 從 docs/spec/diagnostics.md 產生，不要手改；`cargo xtask check` 會比對。
"""

# 代碼 → (種類, 嚴重度, 參數, 選句參數, 選句的值)
# 參數：(名稱, 型別, 句中, 可省略)；型別照 diagnostics §3.3（count＝次數、duration＝長度…）。
# 嚴重度：None＝不是診斷（ReadError、WriteError、IoError、會失去的分類）；varies＝照外掛送來的等級。
CODES = {
    "time.negative": ("read", "error", (), None, ()),
    "time.out_of_range": ("read", "error", (), None, ()),
    "time.extra_tag": ("read", "error", (), None, ()),
    "time.malformed_tag": ("read", "error", (), None, ()),
    "time.nonstandard_tag": ("read", "info", (("form", "select", False, False),), "form", ("minute_digits", "second_digits", "hour_digits", "minute_over_59", "second_over_59", "fraction_digits", "comma", "dot_form", "hours", "seconds_only", "colon_form", "empty_field", "negative_sign", "spaces", "bracket")),
    "time.player_mismatch": ("read", "warning", (("form", "select", False, False),), "form", ("minute_digits", "second_digits", "minute_over_59", "second_over_59", "fraction_digits", "comma", "dot_form", "no_hours", "negative_sign", "k_fraction")),
    "time.tag_like_text": ("read", "info", (), None, ()),
    "line.repeat_with_word_times": ("read", "warning", (("copies", "count", True, False),), None, ()),
    "reading.unresolved_time": ("read", "warning", (("number", "number", True, False),), None, ()),
    "reading.ruby_overlap": ("read", "warning", (("first", "number", False, True), ("second", "number", False, True)), None, ()),
    "reading.ruby_invalid": ("read", "error", (("reason", "select", False, False),), "reason", ("fields", "base", "time", "reading")),
    "reading.ruby_numbering": ("read", "warning", (), None, ()),
    "reading.ruby_unused": ("read", "info", (("number", "number", True, False),), None, ()),
    "reading.ruby_time_dropped": ("read", "error", (), None, ()),
    "text.decode_replaced": ("read", "error", (("count", "count", True, False),), None, ()),
    "text.encoding_guessed": ("read", "info", (("encoding", "encoding", True, False), ("basis", "select", False, False), ("level", "enum", False, False)), "basis", ("utf16_pattern", "statistics", "escape_sequence", "utf8_lenient")),
    "text.encoding_uncertain": ("read", "warning", (("encoding", "encoding", True, False), ("reason", "select", False, False), ("alternatives", "encodings", False, True)), "reason", ("low_evidence", "suspicious_chars", "fallback")),
    "text.encoding_mismatch": ("read", "warning", (("encoding", "encoding", True, False), ("detected", "encoding", True, False), ("level", "enum", False, False)), None, ()),
    "text.leading_bom": ("read", "info", (), None, ()),
    "meta.conflicting_offset": ("read", "warning", (), None, ()),
    "meta.offset_out_of_range": ("read", "error", (), None, ()),
    "meta.offset_invalid": ("read", "warning", (("key", "string", True, False),), None, ()),
    "meta.duplicate_tag": ("read", "info", (("key", "string", True, False),), None, ()),
    "meta.unknown_tag": ("read", "info", (("key", "string", True, False),), None, ()),
    "meta.multiple_tags_in_line": ("read", "info", (), None, ()),
    "cue.bad_timing": ("read", "error", (("missing", "select", False, False),), "missing", ("both", "start", "end")),
    "cue.missing_index": ("read", "info", (), None, ()),
    "cue.missing_blank": ("read", "info", (), None, ()),
    "cue.blank_line": ("read", "info", (), None, ()),
    "cue.stray_text": ("read", "info", (), None, ()),
    "cue.timing_extra": ("read", "info", (), None, ()),
    "vtt.bad_signature": ("read", "error", (), None, ()),
    "vtt.not_utf8": ("read", "warning", (), None, ()),
    "vtt.unclosed_tag": ("read", "warning", (), None, ()),
    "vtt.late_block": ("read", "warning", (), None, ()),
    "vtt.header_line": ("read", "info", (), None, ()),
    "vtt.stray_block": ("read", "info", (), None, ()),
    "vtt.duplicate_id": ("read", "info", (), None, ()),
    "vtt.ignored_tag": ("read", "info", (), None, ()),
    "vtt.bad_lang": ("read", "info", (), None, ()),
    "ass.bad_format": ("read", "error", (), None, ()),
    "ass.bad_event": ("read", "error", (), None, ()),
    "ass.player_mismatch": ("read", "warning", (("kind", "select", False, False),), "kind", ("key_case", "brace_escape")),
    "ass.k_no_param": ("read", "warning", (), None, ()),
    "ass.k_bad_param": ("read", "warning", (), None, ()),
    "ass.k_negative": ("read", "warning", (), None, ()),
    "ass.unknown_section": ("read", "info", (), None, ()),
    "ass.missing_script_type": ("read", "info", (), None, ()),
    "ass.missing_format": ("read", "info", (), None, ()),
    "ass.nonstandard_format": ("read", "info", (), None, ()),
    "ass.stray_event": ("read", "info", (), None, ()),
    "ass.unknown_style": ("read", "info", (), None, ()),
    "ass.k_sum": ("read", "info", (), None, ()),
    "ass.karaoke_template": ("read", "info", (), None, ()),
    "ass.fx_without_source": ("read", "info", (), None, ()),
    "plugin.reserved_attr": ("read", "error", (("key", "string", True, False),), None, ()),
    "diag.truncated": ("read", "info", (("code", "code", True, False), ("dropped", "count", True, False)), None, ()),
    "time.non_monotonic": ("validate", "warning", (("time", "time", True, False), ("prev", "time", True, False)), None, ()),
    "time.zero_gap": ("validate", "warning", (("time", "time", True, False),), None, ()),
    "time.start_after_end": ("validate", "warning", (("start", "time", True, False), ("end", "time", True, False)), None, ()),
    "time.effective_negative": ("validate", "warning", (("time", "time", True, False),), None, ()),
    "time.beyond_duration": ("validate", "warning", (("time", "time", True, False), ("duration", "duration", True, False), ("count", "count", True, False)), None, ()),
    "line.head_after_first_word": ("validate", "warning", (("head", "time", True, False), ("first", "time", True, False)), None, ()),
    "track.overlap": ("validate", "info", (("end", "time", True, False), ("start", "time", True, False)), None, ()),
    "reading.time_before_base": ("validate", "warning", (("time", "time", True, False), ("base", "time", True, False)), None, ()),
    "reading.after_next_tag": ("validate", "warning", (("time", "time", True, False), ("next", "time", True, False)), None, ()),
    "reading.mid_grapheme": ("validate", "warning", (), None, ()),
    "reading.unaligned": ("validate", "reminder", (), None, ()),
    "stall.untagged": ("validate", "reminder", (), None, ()),
    "text.legacy_marker": ("validate", "info", (("marker", "string", True, False),), None, ()),
    "meta.title_mismatch": ("validate", "info", (("title", "string", True, False), ("display", "string", True, False)), None, ()),
    "meta.missing_artist_album": ("validate", "info", (("missing", "select", False, False),), "missing", ("artist", "album", "both")),
    "recognize.suggest_simultaneous": ("recognize", "info", (("reason", "select", False, False),), "reason", ("word_times", "same_class", "same_text", "duet")),
    "recognize.unclassified": ("recognize", "info", (("reason", "select", False, False),), "reason", ("no_column", "ambiguous", "maybe_translation", "other")),
    "recognize.incomplete": ("recognize", "info", (("cap", "select", False, False),), "cap", ("time", "compute")),
    "recognize.layer_copy": ("recognize", "info", (("count", "count", True, False),), None, ()),
    "recognize.record_unmatched": ("recognize", "info", (("count", "count", True, False),), None, ()),
    "struct.duplicate_id": ("project", "error", (("id", "int", True, False), ("new_id", "int", True, False)), None, ()),
    "struct.main_track": ("project", "error", (("problem", "select", False, False),), "problem", ("missing", "multiple")),
    "struct.dangling_ref": ("project", "error", (("ref", "select", False, False),), "ref", ("pair", "singer", "after_line")),
    "struct.invalid_reading": ("project", "error", (("rule", "select", False, False),), "rule", ("segments", "base", "span", "first_segment")),
    "struct.invalid_field": ("project", "error", (("field", "select", False, False),), "field", ("passthrough", "reading_end", "reading_unaligned", "scheme")),
    "struct.invalid_value": ("project", "error", (("problem", "select", False, False), ("pointer", "pointer", False, False)), "problem", ("enum", "type", "range")),
    "project.unknown_field": ("project", "info", (("pointer", "pointer", True, False),), None, ()),
    "project.newer_version": ("project", "info", (("component", "select", False, False), ("version", "int", False, False), ("supported", "int", False, False)), "component", ("container", "ir", "recognition")),
    "format.unknown": ("detect", "error", (("best", "format", False, True), ("score", "int", False, True)), None, ()),
    "format.plugin_required": ("detect", "info", (), None, ()),
    "meta.inconsistent_credit": ("detect", "info", (("kind", "select", False, False), ("variants", "count", True, False)), "kind", ("label", "colon")),
    "limit.file_size": ("read_error", None, (("limit", "bytes", True, False), ("actual", "bytes", True, False)), None, ()),
    "limit.line_count": ("read_error", None, (("limit", "count", True, False),), None, ()),
    "limit.unit_count": ("read_error", None, (("limit", "count", True, False),), None, ()),
    "limit.line_length": ("read_error", None, (("limit", "bytes", True, False),), None, ()),
    "limit.timeout": ("read_error", None, (("limit", "duration", True, False),), None, ()),
    "plugin.invalid_output": ("read_error", None, (("plugin", "plugin", True, False), ("rule", "select", False, False), ("pointer", "pointer", False, True)), "rule", ("schema", "duplicate_id", "main_track", "dangling_ref", "invalid_reading", "invalid_field", "encoding", "diagnostic", "size", "source")),
    "plugin.read_failed": ("read_error", None, (("plugin", "plugin", True, False), ("reason", "select", False, False), ("message", "string", False, True)), "reason", ("error", "crashed", "timeout", "out_of_memory", "suspended")),
    "project.bad_container": ("read_error", None, (("reason", "select", False, False),), "reason", ("not_zip", "corrupt", "no_project_json", "unsupported_method", "encrypted", "bad_path", "duplicate_name")),
    "project.bad_json": ("read_error", None, (("reason", "select", False, False),), "reason", ("syntax", "not_object", "not_project", "no_lyric")),
    "project.too_large": ("read_error", None, (("what", "select", False, False), ("limit", "bytes_or_count", False, False)), "what", ("entries", "json_size", "json_depth", "entry_size", "total_size", "ratio")),
    "write.negative_time": ("write_error", None, (("count", "count", True, False),), None, ()),
    "write.out_of_range": ("write_error", None, (("count", "count", True, False), ("max", "time", True, False)), None, ()),
    "write.plugin_failed": ("write_error", None, (("plugin", "plugin", True, False), ("reason", "select", False, False), ("rule", "select", False, True), ("message", "string", False, True)), "reason", ("error", "crashed", "timeout", "out_of_memory", "suspended", "invalid_output")),
    "io.not_found": ("io_error", None, (("path", "path", True, False), ("op", "enum", False, False), ("os_error", "int", False, True)), None, ()),
    "io.permission_denied": ("io_error", None, (("path", "path", True, False), ("op", "enum", False, False), ("os_error", "int", False, True)), None, ()),
    "io.locked": ("io_error", None, (("path", "path", True, False), ("op", "enum", False, False), ("os_error", "int", False, True)), None, ()),
    "io.sandbox_denied": ("io_error", None, (("path", "path", True, False), ("op", "enum", False, False), ("os_error", "int", False, True)), None, ()),
    "io.is_directory": ("io_error", None, (("path", "path", True, False), ("op", "enum", False, False), ("os_error", "int", False, True)), None, ()),
    "io.not_regular_file": ("io_error", None, (("path", "path", True, False), ("op", "enum", False, False), ("os_error", "int", False, True)), None, ()),
    "io.invalid_name": ("io_error", None, (("path", "path", True, False), ("op", "enum", False, False), ("os_error", "int", False, True)), None, ()),
    "io.path_too_long": ("io_error", None, (("path", "path", True, False), ("op", "enum", False, False), ("os_error", "int", False, True)), None, ()),
    "io.disk_full": ("io_error", None, (("path", "path", True, False), ("op", "enum", False, False), ("os_error", "int", False, True)), None, ()),
    "io.read_failed": ("io_error", None, (("path", "path", True, False), ("op", "enum", False, False), ("os_error", "int", False, True)), None, ()),
    "io.write_failed": ("io_error", None, (("path", "path", True, False), ("op", "enum", False, False), ("os_error", "int", False, True)), None, ()),
    "io.link": ("io_error", None, (("path", "path", True, False), ("op", "enum", False, False), ("os_error", "int", False, True)), None, ()),
    "io.exists": ("io_error", None, (("path", "path", True, False), ("op", "enum", False, False), ("os_error", "int", False, True)), None, ()),
    "loss.word_time": ("loss", None, (), None, ()),
    "loss.word_end": ("loss", None, (), None, ()),
    "loss.line_end": ("loss", None, (), None, ()),
    "loss.unit_boundary": ("loss", None, (), None, ()),
    "loss.rounding": ("loss", None, (), None, ()),
    "loss.rounding_push": ("loss", None, (), None, ()),
    "loss.encoding": ("loss", None, (), None, ()),
    "loss.reading": ("loss", None, (), None, ()),
    "loss.reading_time": ("loss", None, (), None, ()),
    "loss.reading_clamped": ("loss", None, (), None, ()),
    "loss.reading_unaligned": ("loss", None, (), None, ()),
    "loss.reading_form": ("loss", None, (), None, ()),
    "loss.reading_span": ("loss", None, (), None, ()),
    "loss.pair_time": ("loss", None, (), None, ()),
    "loss.unpaired_line": ("loss", None, (), None, ()),
    "loss.track": ("loss", None, (), None, ()),
    "loss.singer": ("loss", None, (), None, ()),
    "loss.part": ("loss", None, (), None, ()),
    "loss.emphasis": ("loss", None, (), None, ()),
    "loss.meta": ("loss", None, (), None, ()),
    "loss.offset_tag": ("loss", None, (), None, ()),
    "loss.passthrough": ("loss", None, (), None, ()),
    "loss.format_attrs": ("loss", None, (), None, ()),
    "loss.line_break": ("loss", None, (), None, ()),
    "loss.text_as_tag": ("loss", None, (), None, ()),
    "loss.duration_cap": ("loss", None, (), None, ()),
    "loss.untimed": ("loss", None, (), None, ()),
    "export.repeat_lines_split": ("export", "info", (("count", "count", True, False),), None, ()),
    "export.precision_raised": ("export", "info", (), None, ()),
    "export.extension_mismatch": ("export", "info", (("suggested", "string", True, False), ("chosen", "string", True, False)), None, ()),
    "export.ruby_skipped": ("export", "info", (("reason", "select", False, False),), "reason", ("entries", "line_limit", "verify")),
    "export.line_too_long": ("export", "info", (("count", "count", True, False), ("limit", "int", True, False)), None, ()),
    "export.readback_unchecked": ("export", "info", (("stage", "enum", False, True),), None, ()),
    "export.readback_split": ("export", "info", (("count", "count", True, False),), None, ()),
    "export.reopen_encoding": ("export", "info", (("file", "file", True, False), ("detected", "encoding", True, False)), None, ()),
    "export.utf16_no_bom": ("export", "info", (("file", "file", True, False),), None, ()),
    "export.reopen_unknown": ("export", "info", (("file", "file", True, False),), None, ()),
    "export.reopen_other_format": ("export", "info", (("file", "file", True, False), ("format", "format", True, False)), None, ()),
    "export.record_not_transferred": ("export", "info", (), None, ()),
    "export.player_mismatch_kept": ("export", "info", (("count", "count", True, False),), None, ()),
    "export.singer_not_written": ("export", "info", (("count", "count", True, False),), None, ()),
    "export.cr_newline": ("export", "info", (), None, ()),
    "export.cue_order_kept": ("export", "info", (("count", "count", True, False),), None, ()),
    "export.ass_no_bom": ("export", "info", (), None, ()),
    "export.ass_long_time": ("export", "info", (), None, ()),
    "export.ass_fx_stale": ("export", "info", (), None, ()),
    "export.ass_layers_stale": ("export", "info", (("count", "count", True, False),), None, ()),
    "export.ass_furigana_visible": ("export", "info", (), None, ()),
    "export.ass_partial_ruby": ("export", "info", (("count", "count", True, False),), None, ()),
    "export.ass_fullwidth_flag": ("export", "info", (("count", "count", True, False),), None, ()),
    "overlay.lyrics_not_found": ("runtime", "info", (), None, ()),
    "overlay.reload_failed": ("runtime", "warning", (("path", "path", True, False), ("cause", "code", True, False)), None, ()),
    "overlay.display_limit": ("runtime", "warning", (), None, ()),
    "overlay.display_failed": ("runtime", "error", (), None, ()),
    "overlay.simultaneous_overflow": ("runtime", "info", (), None, ()),
    "overlay.slow_ui": ("runtime", "info", (("what", "select", False, False), ("ms", "duration", True, False)), "what", ("menu", "save", "ui_state")),
    "overlay.record_unmatched": ("runtime", "info", (("count", "count", True, False),), None, ()),
    "discovery.folder_limit": ("runtime", "warning", (("limit", "int", True, False),), None, ()),
    "overlay.lyrics_problems": ("runtime", "info", (("count", "count", True, False),), None, ()),
    "overlay.font_missing": ("runtime", "warning", (("font", "string", True, False),), None, ()),
    "overlay.glyph_missing": ("runtime", "warning", (("script", "string", True, False), ("font", "string", False, True)), None, ()),
    "overlay.hotkey_failed": ("runtime", "warning", (("hotkey", "string", True, False), ("reason", "select", False, False)), "reason", ("in_use", "unsupported", "permission", "invalid_key", "os_error")),
    "ipc.pipe_busy": ("runtime", "error", (), None, ()),
    "ipc.desktop_unavailable": ("runtime", "warning", (), None, ()),
    "ipc.version_mismatch": ("runtime", "warning", (("player", "player", True, False), ("side", "select", False, False), ("plugin_version", "int", False, True), ("lyrics_version", "int", False, True)), "side", ("plugin_older", "lyrics_older")),
    "ipc.timeout": ("runtime", "warning", (("player", "player", True, False),), None, ()),
    "ipc.bad_message": ("runtime", "warning", (("player", "player", False, True), ("fault", "enum", False, True)), None, ()),
    "ipc.adapter_log": ("runtime", "varies", (("player", "player", True, False),), None, ()),
    "channel.untrusted_peer": ("runtime", "error", (), None, ()),
    "channel.bad_message": ("runtime", "warning", (), None, ()),
    "channel.timeout": ("runtime", "warning", (("app", "select", False, False),), "app", ("studio", "lyrics")),
    "channel.launch_failed": ("runtime", "error", (("app", "select", False, False),), "app", ("studio", "lyrics")),
    "skin.rejected": ("runtime", "warning", (("skin", "string", True, False), ("reason", "select", False, False)), "reason", ("not_declarative", "too_large", "too_many_files", "bad_manifest", "path_escape", "link", "too_deep", "bad_font", "color_font", "case_clash", "bad_name", "unknown_format", "bad_extension", "unreadable")),
    "skin.not_found": ("runtime", "warning", (("skin", "string", True, False),), None, ()),
    "skin.asset_failed": ("runtime", "warning", (("skin", "string", True, False), ("asset", "string", True, False)), None, ()),
    "skin.key_ignored": ("runtime", "info", (("skin", "string", True, False), ("key", "string", True, False)), None, ()),
    "skin.value_ignored": ("runtime", "info", (("skin", "string", True, False), ("key", "string", True, False)), None, ()),
    "skin.file_skipped": ("runtime", "info", (("skin", "string", True, False), ("asset", "string", True, False)), None, ()),
    "skin.file_unused": ("runtime", "info", (("skin", "string", True, False), ("asset", "string", True, False)), None, ()),
    "skin.font_shadowed": ("runtime", "info", (("skin", "string", True, False), ("family", "string", True, False)), None, ()),
    "font.rejected": ("runtime", "error", (("path", "path", True, False), ("reason", "select", False, False)), "reason", ("bad_font", "unsupported", "too_large", "too_many")),
    "settings.invalid_value": ("runtime", "warning", (("key", "string", True, False),), None, ()),
    "settings.corrupt": ("runtime", "error", (("line", "int", False, True), ("file", "string", False, True)), None, ()),
    "settings.unknown_key": ("runtime", "info", (("key", "string", True, False), ("source", "select", False, True)), None, ()),
    "settings.newer_version": ("runtime", "warning", (), None, ()),
    "settings.not_writable": ("runtime", "warning", (), None, ()),
    "settings.workdir_unavailable": ("runtime", "warning", (("reason", "select", False, False),), "reason", ("missing", "read_only")),
    "log.write_failed": ("runtime", "warning", (("path", "path", True, False),), None, ()),
    "plugin.api_mismatch": ("runtime", "warning", (("plugin", "plugin", True, False), ("source", "select", False, False), ("expected", "int", False, True), ("actual", "int", False, True)), "source", ("export", "descriptor")),
    "plugin.bad_descriptor": ("runtime", "warning", (("path", "path", True, False), ("rule", "select", False, False)), "rule", ("size", "toml", "unknown_key", "missing", "type", "range", "version", "id_mismatch", "duplicate_format", "module", "link")),
    "plugin.load_failed": ("runtime", "error", (("plugin", "plugin", True, False), ("reason", "select", False, True)), None, ()),
    "plugin.duplicate": ("runtime", "info", (("plugin", "plugin", True, False), ("path", "path", True, False)), None, ()),
    "plugin.sniff_failed": ("runtime", "info", (("plugin", "plugin", True, False),), None, ()),
    "plugin.suspended": ("runtime", "warning", (("plugin", "plugin", True, False),), None, ()),
    "audio.missing": ("runtime", "warning", (("path", "path", True, False),), None, ()),
    "audio.decode_failed": ("runtime", "error", (("path", "path", True, False),), None, ()),
    "audio.hash_mismatch": ("runtime", "warning", (("path", "path", True, False),), None, ()),
    "audio.length_mismatch": ("runtime", "warning", (("path", "path", True, False), ("expected", "duration", True, False), ("actual", "duration", True, False)), None, ()),
    "audio.playback_stopped": ("runtime", "warning", (("reason", "select", False, False),), "reason", ("device_removed", "stream_error", "system")),
    "audio.too_large": ("runtime", "error", (("path", "path", True, False), ("what", "select", False, False), ("limit", "bytes", False, False)), "what", ("file", "pcm")),
    "audio.output_failed": ("runtime", "error", (("reason", "select", False, False),), "reason", ("no_device", "device_not_found", "backend")),
}


def _keys(translate):
    """翻譯鍵（diagnostics §4.1）：`代碼`、`代碼#label`、`代碼#選句參數=值`。不會被呼叫，只給 lupdate 抓。

    句子裡有次數參數的鍵多傳一個 n，lupdate 才把它當成要分單複數的訊息（§4.2）。
    """
    translate("Codes", "time.negative")
    translate("Codes", "time.negative#label")
    translate("Codes", "time.out_of_range")
    translate("Codes", "time.out_of_range#label")
    translate("Codes", "time.extra_tag")
    translate("Codes", "time.extra_tag#label")
    translate("Codes", "time.malformed_tag")
    translate("Codes", "time.malformed_tag#label")
    translate("Codes", "time.nonstandard_tag")
    translate("Codes", "time.nonstandard_tag#label")
    translate("Codes", "time.nonstandard_tag#form=minute_digits")
    translate("Codes", "time.nonstandard_tag#form=second_digits")
    translate("Codes", "time.nonstandard_tag#form=hour_digits")
    translate("Codes", "time.nonstandard_tag#form=minute_over_59")
    translate("Codes", "time.nonstandard_tag#form=second_over_59")
    translate("Codes", "time.nonstandard_tag#form=fraction_digits")
    translate("Codes", "time.nonstandard_tag#form=comma")
    translate("Codes", "time.nonstandard_tag#form=dot_form")
    translate("Codes", "time.nonstandard_tag#form=hours")
    translate("Codes", "time.nonstandard_tag#form=seconds_only")
    translate("Codes", "time.nonstandard_tag#form=colon_form")
    translate("Codes", "time.nonstandard_tag#form=empty_field")
    translate("Codes", "time.nonstandard_tag#form=negative_sign")
    translate("Codes", "time.nonstandard_tag#form=spaces")
    translate("Codes", "time.nonstandard_tag#form=bracket")
    translate("Codes", "time.player_mismatch")
    translate("Codes", "time.player_mismatch#label")
    translate("Codes", "time.player_mismatch#form=minute_digits")
    translate("Codes", "time.player_mismatch#form=second_digits")
    translate("Codes", "time.player_mismatch#form=minute_over_59")
    translate("Codes", "time.player_mismatch#form=second_over_59")
    translate("Codes", "time.player_mismatch#form=fraction_digits")
    translate("Codes", "time.player_mismatch#form=comma")
    translate("Codes", "time.player_mismatch#form=dot_form")
    translate("Codes", "time.player_mismatch#form=no_hours")
    translate("Codes", "time.player_mismatch#form=negative_sign")
    translate("Codes", "time.player_mismatch#form=k_fraction")
    translate("Codes", "time.tag_like_text")
    translate("Codes", "time.tag_like_text#label")
    translate("Codes", "line.repeat_with_word_times", None, 1)
    translate("Codes", "line.repeat_with_word_times#label")
    translate("Codes", "reading.unresolved_time")
    translate("Codes", "reading.unresolved_time#label")
    translate("Codes", "reading.ruby_overlap")
    translate("Codes", "reading.ruby_overlap#label")
    translate("Codes", "reading.ruby_invalid")
    translate("Codes", "reading.ruby_invalid#label")
    translate("Codes", "reading.ruby_invalid#reason=fields")
    translate("Codes", "reading.ruby_invalid#reason=base")
    translate("Codes", "reading.ruby_invalid#reason=time")
    translate("Codes", "reading.ruby_invalid#reason=reading")
    translate("Codes", "reading.ruby_numbering")
    translate("Codes", "reading.ruby_numbering#label")
    translate("Codes", "reading.ruby_unused")
    translate("Codes", "reading.ruby_unused#label")
    translate("Codes", "reading.ruby_time_dropped")
    translate("Codes", "reading.ruby_time_dropped#label")
    translate("Codes", "text.decode_replaced", None, 1)
    translate("Codes", "text.decode_replaced#label")
    translate("Codes", "text.encoding_guessed")
    translate("Codes", "text.encoding_guessed#label")
    translate("Codes", "text.encoding_guessed#basis=utf16_pattern")
    translate("Codes", "text.encoding_guessed#basis=statistics")
    translate("Codes", "text.encoding_guessed#basis=escape_sequence")
    translate("Codes", "text.encoding_guessed#basis=utf8_lenient")
    translate("Codes", "text.encoding_uncertain")
    translate("Codes", "text.encoding_uncertain#label")
    translate("Codes", "text.encoding_uncertain#reason=low_evidence")
    translate("Codes", "text.encoding_uncertain#reason=suspicious_chars")
    translate("Codes", "text.encoding_uncertain#reason=fallback")
    translate("Codes", "text.encoding_mismatch")
    translate("Codes", "text.encoding_mismatch#label")
    translate("Codes", "text.leading_bom")
    translate("Codes", "text.leading_bom#label")
    translate("Codes", "meta.conflicting_offset")
    translate("Codes", "meta.conflicting_offset#label")
    translate("Codes", "meta.offset_out_of_range")
    translate("Codes", "meta.offset_out_of_range#label")
    translate("Codes", "meta.offset_invalid")
    translate("Codes", "meta.offset_invalid#label")
    translate("Codes", "meta.duplicate_tag")
    translate("Codes", "meta.duplicate_tag#label")
    translate("Codes", "meta.unknown_tag")
    translate("Codes", "meta.unknown_tag#label")
    translate("Codes", "meta.multiple_tags_in_line")
    translate("Codes", "meta.multiple_tags_in_line#label")
    translate("Codes", "cue.bad_timing")
    translate("Codes", "cue.bad_timing#label")
    translate("Codes", "cue.bad_timing#missing=both")
    translate("Codes", "cue.bad_timing#missing=start")
    translate("Codes", "cue.bad_timing#missing=end")
    translate("Codes", "cue.missing_index")
    translate("Codes", "cue.missing_index#label")
    translate("Codes", "cue.missing_blank")
    translate("Codes", "cue.missing_blank#label")
    translate("Codes", "cue.blank_line")
    translate("Codes", "cue.blank_line#label")
    translate("Codes", "cue.stray_text")
    translate("Codes", "cue.stray_text#label")
    translate("Codes", "cue.timing_extra")
    translate("Codes", "cue.timing_extra#label")
    translate("Codes", "vtt.bad_signature")
    translate("Codes", "vtt.bad_signature#label")
    translate("Codes", "vtt.not_utf8")
    translate("Codes", "vtt.not_utf8#label")
    translate("Codes", "vtt.unclosed_tag")
    translate("Codes", "vtt.unclosed_tag#label")
    translate("Codes", "vtt.late_block")
    translate("Codes", "vtt.late_block#label")
    translate("Codes", "vtt.header_line")
    translate("Codes", "vtt.header_line#label")
    translate("Codes", "vtt.stray_block")
    translate("Codes", "vtt.stray_block#label")
    translate("Codes", "vtt.duplicate_id")
    translate("Codes", "vtt.duplicate_id#label")
    translate("Codes", "vtt.ignored_tag")
    translate("Codes", "vtt.ignored_tag#label")
    translate("Codes", "vtt.bad_lang")
    translate("Codes", "vtt.bad_lang#label")
    translate("Codes", "ass.bad_format")
    translate("Codes", "ass.bad_format#label")
    translate("Codes", "ass.bad_event")
    translate("Codes", "ass.bad_event#label")
    translate("Codes", "ass.player_mismatch")
    translate("Codes", "ass.player_mismatch#label")
    translate("Codes", "ass.player_mismatch#kind=key_case")
    translate("Codes", "ass.player_mismatch#kind=brace_escape")
    translate("Codes", "ass.k_no_param")
    translate("Codes", "ass.k_no_param#label")
    translate("Codes", "ass.k_bad_param")
    translate("Codes", "ass.k_bad_param#label")
    translate("Codes", "ass.k_negative")
    translate("Codes", "ass.k_negative#label")
    translate("Codes", "ass.unknown_section")
    translate("Codes", "ass.unknown_section#label")
    translate("Codes", "ass.missing_script_type")
    translate("Codes", "ass.missing_script_type#label")
    translate("Codes", "ass.missing_format")
    translate("Codes", "ass.missing_format#label")
    translate("Codes", "ass.nonstandard_format")
    translate("Codes", "ass.nonstandard_format#label")
    translate("Codes", "ass.stray_event")
    translate("Codes", "ass.stray_event#label")
    translate("Codes", "ass.unknown_style")
    translate("Codes", "ass.unknown_style#label")
    translate("Codes", "ass.k_sum")
    translate("Codes", "ass.k_sum#label")
    translate("Codes", "ass.karaoke_template")
    translate("Codes", "ass.karaoke_template#label")
    translate("Codes", "ass.fx_without_source")
    translate("Codes", "ass.fx_without_source#label")
    translate("Codes", "plugin.reserved_attr")
    translate("Codes", "plugin.reserved_attr#label")
    translate("Codes", "diag.truncated", None, 1)
    translate("Codes", "diag.truncated#label")
    translate("Codes", "time.non_monotonic")
    translate("Codes", "time.non_monotonic#label")
    translate("Codes", "time.zero_gap")
    translate("Codes", "time.zero_gap#label")
    translate("Codes", "time.start_after_end")
    translate("Codes", "time.start_after_end#label")
    translate("Codes", "time.effective_negative")
    translate("Codes", "time.effective_negative#label")
    translate("Codes", "time.beyond_duration", None, 1)
    translate("Codes", "time.beyond_duration#label")
    translate("Codes", "line.head_after_first_word")
    translate("Codes", "line.head_after_first_word#label")
    translate("Codes", "track.overlap")
    translate("Codes", "track.overlap#label")
    translate("Codes", "reading.time_before_base")
    translate("Codes", "reading.time_before_base#label")
    translate("Codes", "reading.after_next_tag")
    translate("Codes", "reading.after_next_tag#label")
    translate("Codes", "reading.mid_grapheme")
    translate("Codes", "reading.mid_grapheme#label")
    translate("Codes", "reading.unaligned")
    translate("Codes", "reading.unaligned#label")
    translate("Codes", "stall.untagged")
    translate("Codes", "stall.untagged#label")
    translate("Codes", "text.legacy_marker")
    translate("Codes", "text.legacy_marker#label")
    translate("Codes", "meta.title_mismatch")
    translate("Codes", "meta.title_mismatch#label")
    translate("Codes", "meta.missing_artist_album")
    translate("Codes", "meta.missing_artist_album#label")
    translate("Codes", "meta.missing_artist_album#missing=artist")
    translate("Codes", "meta.missing_artist_album#missing=album")
    translate("Codes", "meta.missing_artist_album#missing=both")
    translate("Codes", "recognize.suggest_simultaneous")
    translate("Codes", "recognize.suggest_simultaneous#label")
    translate("Codes", "recognize.suggest_simultaneous#reason=word_times")
    translate("Codes", "recognize.suggest_simultaneous#reason=same_class")
    translate("Codes", "recognize.suggest_simultaneous#reason=same_text")
    translate("Codes", "recognize.suggest_simultaneous#reason=duet")
    translate("Codes", "recognize.unclassified")
    translate("Codes", "recognize.unclassified#label")
    translate("Codes", "recognize.unclassified#reason=no_column")
    translate("Codes", "recognize.unclassified#reason=ambiguous")
    translate("Codes", "recognize.unclassified#reason=maybe_translation")
    translate("Codes", "recognize.unclassified#reason=other")
    translate("Codes", "recognize.incomplete")
    translate("Codes", "recognize.incomplete#label")
    translate("Codes", "recognize.incomplete#cap=time")
    translate("Codes", "recognize.incomplete#cap=compute")
    translate("Codes", "recognize.layer_copy", None, 1)
    translate("Codes", "recognize.layer_copy#label")
    translate("Codes", "recognize.record_unmatched", None, 1)
    translate("Codes", "recognize.record_unmatched#label")
    translate("Codes", "struct.duplicate_id")
    translate("Codes", "struct.duplicate_id#label")
    translate("Codes", "struct.main_track")
    translate("Codes", "struct.main_track#label")
    translate("Codes", "struct.main_track#problem=missing")
    translate("Codes", "struct.main_track#problem=multiple")
    translate("Codes", "struct.dangling_ref")
    translate("Codes", "struct.dangling_ref#label")
    translate("Codes", "struct.dangling_ref#ref=pair")
    translate("Codes", "struct.dangling_ref#ref=singer")
    translate("Codes", "struct.dangling_ref#ref=after_line")
    translate("Codes", "struct.invalid_reading")
    translate("Codes", "struct.invalid_reading#label")
    translate("Codes", "struct.invalid_reading#rule=segments")
    translate("Codes", "struct.invalid_reading#rule=base")
    translate("Codes", "struct.invalid_reading#rule=span")
    translate("Codes", "struct.invalid_reading#rule=first_segment")
    translate("Codes", "struct.invalid_field")
    translate("Codes", "struct.invalid_field#label")
    translate("Codes", "struct.invalid_field#field=passthrough")
    translate("Codes", "struct.invalid_field#field=reading_end")
    translate("Codes", "struct.invalid_field#field=reading_unaligned")
    translate("Codes", "struct.invalid_field#field=scheme")
    translate("Codes", "struct.invalid_value")
    translate("Codes", "struct.invalid_value#label")
    translate("Codes", "struct.invalid_value#problem=enum")
    translate("Codes", "struct.invalid_value#problem=type")
    translate("Codes", "struct.invalid_value#problem=range")
    translate("Codes", "project.unknown_field")
    translate("Codes", "project.unknown_field#label")
    translate("Codes", "project.newer_version")
    translate("Codes", "project.newer_version#label")
    translate("Codes", "project.newer_version#component=container")
    translate("Codes", "project.newer_version#component=ir")
    translate("Codes", "project.newer_version#component=recognition")
    translate("Codes", "format.unknown")
    translate("Codes", "format.unknown#label")
    translate("Codes", "format.plugin_required")
    translate("Codes", "format.plugin_required#label")
    translate("Codes", "meta.inconsistent_credit", None, 1)
    translate("Codes", "meta.inconsistent_credit#label")
    translate("Codes", "meta.inconsistent_credit#kind=label", None, 1)
    translate("Codes", "meta.inconsistent_credit#kind=colon", None, 1)
    translate("Codes", "limit.file_size")
    translate("Codes", "limit.file_size#label")
    translate("Codes", "limit.line_count", None, 1)
    translate("Codes", "limit.line_count#label")
    translate("Codes", "limit.unit_count", None, 1)
    translate("Codes", "limit.unit_count#label")
    translate("Codes", "limit.line_length")
    translate("Codes", "limit.line_length#label")
    translate("Codes", "limit.timeout")
    translate("Codes", "limit.timeout#label")
    translate("Codes", "plugin.invalid_output")
    translate("Codes", "plugin.invalid_output#label")
    translate("Codes", "plugin.invalid_output#rule=schema")
    translate("Codes", "plugin.invalid_output#rule=duplicate_id")
    translate("Codes", "plugin.invalid_output#rule=main_track")
    translate("Codes", "plugin.invalid_output#rule=dangling_ref")
    translate("Codes", "plugin.invalid_output#rule=invalid_reading")
    translate("Codes", "plugin.invalid_output#rule=invalid_field")
    translate("Codes", "plugin.invalid_output#rule=encoding")
    translate("Codes", "plugin.invalid_output#rule=diagnostic")
    translate("Codes", "plugin.invalid_output#rule=size")
    translate("Codes", "plugin.invalid_output#rule=source")
    translate("Codes", "plugin.read_failed")
    translate("Codes", "plugin.read_failed#label")
    translate("Codes", "plugin.read_failed#reason=error")
    translate("Codes", "plugin.read_failed#reason=crashed")
    translate("Codes", "plugin.read_failed#reason=timeout")
    translate("Codes", "plugin.read_failed#reason=out_of_memory")
    translate("Codes", "plugin.read_failed#reason=suspended")
    translate("Codes", "project.bad_container")
    translate("Codes", "project.bad_container#label")
    translate("Codes", "project.bad_container#reason=not_zip")
    translate("Codes", "project.bad_container#reason=corrupt")
    translate("Codes", "project.bad_container#reason=no_project_json")
    translate("Codes", "project.bad_container#reason=unsupported_method")
    translate("Codes", "project.bad_container#reason=encrypted")
    translate("Codes", "project.bad_container#reason=bad_path")
    translate("Codes", "project.bad_container#reason=duplicate_name")
    translate("Codes", "project.bad_json")
    translate("Codes", "project.bad_json#label")
    translate("Codes", "project.bad_json#reason=syntax")
    translate("Codes", "project.bad_json#reason=not_object")
    translate("Codes", "project.bad_json#reason=not_project")
    translate("Codes", "project.bad_json#reason=no_lyric")
    translate("Codes", "project.too_large")
    translate("Codes", "project.too_large#label")
    translate("Codes", "project.too_large#what=entries")
    translate("Codes", "project.too_large#what=json_size")
    translate("Codes", "project.too_large#what=json_depth")
    translate("Codes", "project.too_large#what=entry_size")
    translate("Codes", "project.too_large#what=total_size")
    translate("Codes", "project.too_large#what=ratio")
    translate("Codes", "write.negative_time", None, 1)
    translate("Codes", "write.negative_time#label")
    translate("Codes", "write.out_of_range", None, 1)
    translate("Codes", "write.out_of_range#label")
    translate("Codes", "write.plugin_failed")
    translate("Codes", "write.plugin_failed#label")
    translate("Codes", "write.plugin_failed#reason=error")
    translate("Codes", "write.plugin_failed#reason=crashed")
    translate("Codes", "write.plugin_failed#reason=timeout")
    translate("Codes", "write.plugin_failed#reason=out_of_memory")
    translate("Codes", "write.plugin_failed#reason=suspended")
    translate("Codes", "write.plugin_failed#reason=invalid_output")
    translate("Codes", "io.not_found")
    translate("Codes", "io.not_found#label")
    translate("Codes", "io.permission_denied")
    translate("Codes", "io.permission_denied#label")
    translate("Codes", "io.locked")
    translate("Codes", "io.locked#label")
    translate("Codes", "io.sandbox_denied")
    translate("Codes", "io.sandbox_denied#label")
    translate("Codes", "io.is_directory")
    translate("Codes", "io.is_directory#label")
    translate("Codes", "io.not_regular_file")
    translate("Codes", "io.not_regular_file#label")
    translate("Codes", "io.invalid_name")
    translate("Codes", "io.invalid_name#label")
    translate("Codes", "io.path_too_long")
    translate("Codes", "io.path_too_long#label")
    translate("Codes", "io.disk_full")
    translate("Codes", "io.disk_full#label")
    translate("Codes", "io.read_failed")
    translate("Codes", "io.read_failed#label")
    translate("Codes", "io.write_failed")
    translate("Codes", "io.write_failed#label")
    translate("Codes", "io.link")
    translate("Codes", "io.link#label")
    translate("Codes", "io.exists")
    translate("Codes", "io.exists#label")
    translate("Codes", "loss.word_time")
    translate("Codes", "loss.word_time#label")
    translate("Codes", "loss.word_end")
    translate("Codes", "loss.word_end#label")
    translate("Codes", "loss.line_end")
    translate("Codes", "loss.line_end#label")
    translate("Codes", "loss.unit_boundary")
    translate("Codes", "loss.unit_boundary#label")
    translate("Codes", "loss.rounding")
    translate("Codes", "loss.rounding#label")
    translate("Codes", "loss.rounding_push")
    translate("Codes", "loss.rounding_push#label")
    translate("Codes", "loss.encoding")
    translate("Codes", "loss.encoding#label")
    translate("Codes", "loss.reading")
    translate("Codes", "loss.reading#label")
    translate("Codes", "loss.reading_time")
    translate("Codes", "loss.reading_time#label")
    translate("Codes", "loss.reading_clamped")
    translate("Codes", "loss.reading_clamped#label")
    translate("Codes", "loss.reading_unaligned")
    translate("Codes", "loss.reading_unaligned#label")
    translate("Codes", "loss.reading_form")
    translate("Codes", "loss.reading_form#label")
    translate("Codes", "loss.reading_span")
    translate("Codes", "loss.reading_span#label")
    translate("Codes", "loss.pair_time")
    translate("Codes", "loss.pair_time#label")
    translate("Codes", "loss.unpaired_line")
    translate("Codes", "loss.unpaired_line#label")
    translate("Codes", "loss.track")
    translate("Codes", "loss.track#label")
    translate("Codes", "loss.singer")
    translate("Codes", "loss.singer#label")
    translate("Codes", "loss.part")
    translate("Codes", "loss.part#label")
    translate("Codes", "loss.emphasis")
    translate("Codes", "loss.emphasis#label")
    translate("Codes", "loss.meta")
    translate("Codes", "loss.meta#label")
    translate("Codes", "loss.offset_tag")
    translate("Codes", "loss.offset_tag#label")
    translate("Codes", "loss.passthrough")
    translate("Codes", "loss.passthrough#label")
    translate("Codes", "loss.format_attrs")
    translate("Codes", "loss.format_attrs#label")
    translate("Codes", "loss.line_break")
    translate("Codes", "loss.line_break#label")
    translate("Codes", "loss.text_as_tag")
    translate("Codes", "loss.text_as_tag#label")
    translate("Codes", "loss.duration_cap")
    translate("Codes", "loss.duration_cap#label")
    translate("Codes", "loss.untimed")
    translate("Codes", "loss.untimed#label")
    translate("Codes", "export.repeat_lines_split", None, 1)
    translate("Codes", "export.repeat_lines_split#label")
    translate("Codes", "export.precision_raised")
    translate("Codes", "export.precision_raised#label")
    translate("Codes", "export.extension_mismatch")
    translate("Codes", "export.extension_mismatch#label")
    translate("Codes", "export.ruby_skipped")
    translate("Codes", "export.ruby_skipped#label")
    translate("Codes", "export.ruby_skipped#reason=entries")
    translate("Codes", "export.ruby_skipped#reason=line_limit")
    translate("Codes", "export.ruby_skipped#reason=verify")
    translate("Codes", "export.line_too_long", None, 1)
    translate("Codes", "export.line_too_long#label")
    translate("Codes", "export.readback_unchecked")
    translate("Codes", "export.readback_unchecked#label")
    translate("Codes", "export.readback_split", None, 1)
    translate("Codes", "export.readback_split#label")
    translate("Codes", "export.reopen_encoding")
    translate("Codes", "export.reopen_encoding#label")
    translate("Codes", "export.utf16_no_bom")
    translate("Codes", "export.utf16_no_bom#label")
    translate("Codes", "export.reopen_unknown")
    translate("Codes", "export.reopen_unknown#label")
    translate("Codes", "export.reopen_other_format")
    translate("Codes", "export.reopen_other_format#label")
    translate("Codes", "export.record_not_transferred")
    translate("Codes", "export.record_not_transferred#label")
    translate("Codes", "export.player_mismatch_kept", None, 1)
    translate("Codes", "export.player_mismatch_kept#label")
    translate("Codes", "export.singer_not_written", None, 1)
    translate("Codes", "export.singer_not_written#label")
    translate("Codes", "export.cr_newline")
    translate("Codes", "export.cr_newline#label")
    translate("Codes", "export.cue_order_kept", None, 1)
    translate("Codes", "export.cue_order_kept#label")
    translate("Codes", "export.ass_no_bom")
    translate("Codes", "export.ass_no_bom#label")
    translate("Codes", "export.ass_long_time")
    translate("Codes", "export.ass_long_time#label")
    translate("Codes", "export.ass_fx_stale")
    translate("Codes", "export.ass_fx_stale#label")
    translate("Codes", "export.ass_layers_stale", None, 1)
    translate("Codes", "export.ass_layers_stale#label")
    translate("Codes", "export.ass_furigana_visible")
    translate("Codes", "export.ass_furigana_visible#label")
    translate("Codes", "export.ass_partial_ruby", None, 1)
    translate("Codes", "export.ass_partial_ruby#label")
    translate("Codes", "export.ass_fullwidth_flag", None, 1)
    translate("Codes", "export.ass_fullwidth_flag#label")
    translate("Codes", "overlay.lyrics_not_found")
    translate("Codes", "overlay.lyrics_not_found#label")
    translate("Codes", "overlay.reload_failed")
    translate("Codes", "overlay.reload_failed#label")
    translate("Codes", "overlay.display_limit")
    translate("Codes", "overlay.display_limit#label")
    translate("Codes", "overlay.display_failed")
    translate("Codes", "overlay.display_failed#label")
    translate("Codes", "overlay.simultaneous_overflow")
    translate("Codes", "overlay.simultaneous_overflow#label")
    translate("Codes", "overlay.slow_ui")
    translate("Codes", "overlay.slow_ui#label")
    translate("Codes", "overlay.slow_ui#what=menu")
    translate("Codes", "overlay.slow_ui#what=save")
    translate("Codes", "overlay.slow_ui#what=ui_state")
    translate("Codes", "overlay.record_unmatched", None, 1)
    translate("Codes", "overlay.record_unmatched#label")
    translate("Codes", "discovery.folder_limit")
    translate("Codes", "discovery.folder_limit#label")
    translate("Codes", "overlay.lyrics_problems", None, 1)
    translate("Codes", "overlay.lyrics_problems#label")
    translate("Codes", "overlay.font_missing")
    translate("Codes", "overlay.font_missing#label")
    translate("Codes", "overlay.glyph_missing")
    translate("Codes", "overlay.glyph_missing#label")
    translate("Codes", "overlay.hotkey_failed")
    translate("Codes", "overlay.hotkey_failed#label")
    translate("Codes", "overlay.hotkey_failed#reason=in_use")
    translate("Codes", "overlay.hotkey_failed#reason=unsupported")
    translate("Codes", "overlay.hotkey_failed#reason=permission")
    translate("Codes", "overlay.hotkey_failed#reason=invalid_key")
    translate("Codes", "overlay.hotkey_failed#reason=os_error")
    translate("Codes", "ipc.pipe_busy")
    translate("Codes", "ipc.pipe_busy#label")
    translate("Codes", "ipc.desktop_unavailable")
    translate("Codes", "ipc.desktop_unavailable#label")
    translate("Codes", "ipc.version_mismatch")
    translate("Codes", "ipc.version_mismatch#label")
    translate("Codes", "ipc.version_mismatch#side=plugin_older")
    translate("Codes", "ipc.version_mismatch#side=lyrics_older")
    translate("Codes", "ipc.timeout")
    translate("Codes", "ipc.timeout#label")
    translate("Codes", "ipc.bad_message")
    translate("Codes", "ipc.bad_message#label")
    translate("Codes", "ipc.adapter_log")
    translate("Codes", "ipc.adapter_log#label")
    translate("Codes", "channel.untrusted_peer")
    translate("Codes", "channel.untrusted_peer#label")
    translate("Codes", "channel.bad_message")
    translate("Codes", "channel.bad_message#label")
    translate("Codes", "channel.timeout")
    translate("Codes", "channel.timeout#label")
    translate("Codes", "channel.timeout#app=studio")
    translate("Codes", "channel.timeout#app=lyrics")
    translate("Codes", "channel.launch_failed")
    translate("Codes", "channel.launch_failed#label")
    translate("Codes", "channel.launch_failed#app=studio")
    translate("Codes", "channel.launch_failed#app=lyrics")
    translate("Codes", "skin.rejected")
    translate("Codes", "skin.rejected#label")
    translate("Codes", "skin.rejected#reason=not_declarative")
    translate("Codes", "skin.rejected#reason=too_large")
    translate("Codes", "skin.rejected#reason=too_many_files")
    translate("Codes", "skin.rejected#reason=bad_manifest")
    translate("Codes", "skin.rejected#reason=path_escape")
    translate("Codes", "skin.rejected#reason=link")
    translate("Codes", "skin.rejected#reason=too_deep")
    translate("Codes", "skin.rejected#reason=bad_font")
    translate("Codes", "skin.rejected#reason=color_font")
    translate("Codes", "skin.rejected#reason=case_clash")
    translate("Codes", "skin.rejected#reason=bad_name")
    translate("Codes", "skin.rejected#reason=unknown_format")
    translate("Codes", "skin.rejected#reason=bad_extension")
    translate("Codes", "skin.rejected#reason=unreadable")
    translate("Codes", "skin.not_found")
    translate("Codes", "skin.not_found#label")
    translate("Codes", "skin.asset_failed")
    translate("Codes", "skin.asset_failed#label")
    translate("Codes", "skin.key_ignored")
    translate("Codes", "skin.key_ignored#label")
    translate("Codes", "skin.value_ignored")
    translate("Codes", "skin.value_ignored#label")
    translate("Codes", "skin.file_skipped")
    translate("Codes", "skin.file_skipped#label")
    translate("Codes", "skin.file_unused")
    translate("Codes", "skin.file_unused#label")
    translate("Codes", "skin.font_shadowed")
    translate("Codes", "skin.font_shadowed#label")
    translate("Codes", "font.rejected")
    translate("Codes", "font.rejected#label")
    translate("Codes", "font.rejected#reason=bad_font")
    translate("Codes", "font.rejected#reason=unsupported")
    translate("Codes", "font.rejected#reason=too_large")
    translate("Codes", "font.rejected#reason=too_many")
    translate("Codes", "settings.invalid_value")
    translate("Codes", "settings.invalid_value#label")
    translate("Codes", "settings.corrupt")
    translate("Codes", "settings.corrupt#label")
    translate("Codes", "settings.unknown_key")
    translate("Codes", "settings.unknown_key#label")
    translate("Codes", "settings.newer_version")
    translate("Codes", "settings.newer_version#label")
    translate("Codes", "settings.not_writable")
    translate("Codes", "settings.not_writable#label")
    translate("Codes", "settings.workdir_unavailable")
    translate("Codes", "settings.workdir_unavailable#label")
    translate("Codes", "settings.workdir_unavailable#reason=missing")
    translate("Codes", "settings.workdir_unavailable#reason=read_only")
    translate("Codes", "log.write_failed")
    translate("Codes", "log.write_failed#label")
    translate("Codes", "plugin.api_mismatch")
    translate("Codes", "plugin.api_mismatch#label")
    translate("Codes", "plugin.api_mismatch#source=export")
    translate("Codes", "plugin.api_mismatch#source=descriptor")
    translate("Codes", "plugin.bad_descriptor")
    translate("Codes", "plugin.bad_descriptor#label")
    translate("Codes", "plugin.bad_descriptor#rule=size")
    translate("Codes", "plugin.bad_descriptor#rule=toml")
    translate("Codes", "plugin.bad_descriptor#rule=unknown_key")
    translate("Codes", "plugin.bad_descriptor#rule=missing")
    translate("Codes", "plugin.bad_descriptor#rule=type")
    translate("Codes", "plugin.bad_descriptor#rule=range")
    translate("Codes", "plugin.bad_descriptor#rule=version")
    translate("Codes", "plugin.bad_descriptor#rule=id_mismatch")
    translate("Codes", "plugin.bad_descriptor#rule=duplicate_format")
    translate("Codes", "plugin.bad_descriptor#rule=module")
    translate("Codes", "plugin.bad_descriptor#rule=link")
    translate("Codes", "plugin.load_failed")
    translate("Codes", "plugin.load_failed#label")
    translate("Codes", "plugin.duplicate")
    translate("Codes", "plugin.duplicate#label")
    translate("Codes", "plugin.sniff_failed")
    translate("Codes", "plugin.sniff_failed#label")
    translate("Codes", "plugin.suspended")
    translate("Codes", "plugin.suspended#label")
    translate("Codes", "audio.missing")
    translate("Codes", "audio.missing#label")
    translate("Codes", "audio.decode_failed")
    translate("Codes", "audio.decode_failed#label")
    translate("Codes", "audio.hash_mismatch")
    translate("Codes", "audio.hash_mismatch#label")
    translate("Codes", "audio.length_mismatch")
    translate("Codes", "audio.length_mismatch#label")
    translate("Codes", "audio.playback_stopped")
    translate("Codes", "audio.playback_stopped#label")
    translate("Codes", "audio.playback_stopped#reason=device_removed")
    translate("Codes", "audio.playback_stopped#reason=stream_error")
    translate("Codes", "audio.playback_stopped#reason=system")
    translate("Codes", "audio.too_large")
    translate("Codes", "audio.too_large#label")
    translate("Codes", "audio.too_large#what=file")
    translate("Codes", "audio.too_large#what=pcm")
    translate("Codes", "audio.output_failed")
    translate("Codes", "audio.output_failed#label")
    translate("Codes", "audio.output_failed#reason=no_device")
    translate("Codes", "audio.output_failed#reason=device_not_found")
    translate("Codes", "audio.output_failed#reason=backend")
