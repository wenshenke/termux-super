//! Pure mapping helpers between the file-engine models and the ui-pages DTOs.
//!
//! These functions hold no JNI / runtime state, so they can be exercised by
//! host unit tests directly.

use std::path::Path;

use file_engine::fs_ops::rename_batch::{CaseOp, RenameRule as EngineRenameRule};
use file_engine::fs_ops::ConflictDecision as EngineDecision;
use file_engine::privilege::PermissionDetection;
use file_engine::text::{LineEnding, TextEncoding};
use ui_pages::{
    ArchiveEntry, CaseRule, ChannelInfo, ChannelKind, ChannelProbe, RenamePreview, RenameRule,
    TrashEntry,
};

/// Maximum number of text lines handed to the preview overlay.
pub const PREVIEW_MAX_LINES: usize = 1500;
/// HEX chunk handed to the HEX editor per page.
pub const HEX_CHUNK: usize = 4096;
/// Largest text file decoded for the editor (2 MiB).
pub const TEXT_BYTE_CAP: u64 = 2 * 1024 * 1024;

/// Split a decoded text into lines, truncated to [`PREVIEW_MAX_LINES`].
pub fn split_preview_lines(text: &str) -> (Vec<String>, bool) {
    let all: Vec<String> = text.lines().map(str::to_owned).collect();
    let truncated = all.len() > PREVIEW_MAX_LINES;
    let kept: Vec<String> = all.into_iter().take(PREVIEW_MAX_LINES).collect();
    (kept, truncated)
}

/// Human-readable encoding label understood by the editor overlay.
pub fn encoding_label(encoding: TextEncoding) -> String {
    encoding.label().to_owned()
}

/// Parse a stored newline convention label back to the engine enum.
pub fn parse_line_ending(label: &str) -> LineEnding {
    match label {
        "CRLF" => LineEnding::Crlf,
        "LF" => LineEnding::Lf,
        _ => LineEnding::Mixed,
    }
}

/// Render a newline convention as the overlay status label.
pub fn line_ending_label(ending: LineEnding) -> String {
    match ending {
        LineEnding::Lf => "LF".to_owned(),
        LineEnding::Crlf => "CRLF".to_owned(),
        LineEnding::Mixed => "Mixed".to_owned(),
    }
}

/// Translate the ui-pages batch-rename rule into the file-engine rule.
///
/// The UI exposes a combined rule (find/replace, regex, sequence template and
/// case conversion); only one of those dimensions is active in a given rule,
/// matching how the overlay edits them.
pub fn engine_rule(rule: &RenameRule) -> EngineRenameRule {
    if rule.case != CaseRule::Keep {
        let op = match rule.case {
            CaseRule::Upper => CaseOp::ToUpper,
            // Lowercase and Capitalize both map to the engine's lowercasing op;
            // capitalization is a display-only approximation the engine has no
            // dedicated variant for.
            CaseRule::Lower | CaseRule::Capitalize => CaseOp::ToLower,
            CaseRule::Keep => CaseOp::ToUpper,
        };
        return EngineRenameRule::Case(op);
    }

    if !rule.sequence_template.is_empty() {
        let pad = sequence_pad(&rule.sequence_template);
        return EngineRenameRule::Number {
            template: rule.sequence_template.clone(),
            start: 1,
            pad,
        };
    }

    if rule.regex {
        return EngineRenameRule::Regex {
            pattern: rule.find.clone(),
            replacement: rule.replacement.clone(),
        };
    }

    EngineRenameRule::Replace {
        from: rule.find.clone(),
        to: rule.replacement.clone(),
        case_sensitive: true,
    }
}

/// Count the placeholder width in a `{001}` style template.
fn sequence_pad(template: &str) -> usize {
    let Some(start) = template.find('{') else {
        return 3;
    };
    let Some(end) = template.find('}') else {
        return 3;
    };
    let inner = &template[start + 1..end];
    inner.chars().filter(|c| c.is_ascii_digit()).count().max(3)
}

/// Map an engine trash entry onto the overlay DTO.
pub fn map_trash_entry(entry: &file_engine::fs_ops::TrashEntry) -> TrashEntry {
    TrashEntry {
        name: entry.name.clone(),
        original_path: entry.original_path.clone(),
        deleted_at: (entry.trashed_at as i64) * 1000,
        size: entry.size,
    }
}

/// Map an engine archive entry onto the overlay DTO.
pub fn map_archive_entry(entry: &file_engine::archive::entry::ArchiveEntry) -> ArchiveEntry {
    let name = entry
        .path
        .rsplit('/')
        .next()
        .unwrap_or(&entry.path)
        .to_owned();
    ArchiveEntry {
        name,
        is_dir: entry.is_dir,
        size: entry.size,
        compressed: entry.compressed_size.unwrap_or(0),
        encrypted: false,
    }
}

/// Map a permission detection outcome onto the channel status card feed.
pub fn map_channel(detection: &PermissionDetection) -> ChannelInfo {
    let (channel, probe) = match detection.active_mode {
        file_engine::privilege::PermissionMode::Root => {
            (ChannelKind::Root, ChannelProbe::Available)
        }
        file_engine::privilege::PermissionMode::Shizuku => {
            (ChannelKind::Shizuku, ChannelProbe::Available)
        }
        file_engine::privilege::PermissionMode::Normal => (
            ChannelKind::Normal,
            if detection.guidance.is_empty() {
                ChannelProbe::Available
            } else {
                ChannelProbe::Restricted
            },
        ),
    };
    ChannelInfo {
        channel,
        probe,
        guide: detection.guidance.clone(),
    }
}

/// Split an absolute reveal target into its parent directory and the entry name
/// that should be highlighted.
pub fn reveal_target(abs: &str) -> (String, Vec<String>) {
    let path = Path::new(abs);
    match path.file_name() {
        Some(name) => {
            let parent = path
                .parent()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| "/".to_owned());
            (parent, vec![name.to_string_lossy().into_owned()])
        }
        None => (abs.to_owned(), Vec::new()),
    }
}

/// Translate a UI conflict decision into the engine copy/move decision.
///
/// `Compare` pauses the transfer in the UI; the engine has no compare
/// callback, so it maps to cancel so the worker does not guess an overwrite.
pub fn engine_decision(decision: ui_pages::ConflictDecision) -> EngineDecision {
    match decision {
        ui_pages::ConflictDecision::Skip => EngineDecision::Skip,
        ui_pages::ConflictDecision::Overwrite => EngineDecision::Overwrite,
        ui_pages::ConflictDecision::KeepBoth => EngineDecision::KeepBoth,
        ui_pages::ConflictDecision::Compare => EngineDecision::Cancel,
    }
}

/// Re-key an engine rename preview onto the overlay DTO.
pub fn map_rename_preview(preview: &file_engine::fs_ops::RenamePreview) -> RenamePreview {
    RenamePreview {
        original: preview.old_name.clone(),
        proposed: preview.new_name.clone(),
        conflict: preview.conflict,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_lines_truncate() {
        let text = (0..PREVIEW_MAX_LINES + 10)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let (lines, truncated) = split_preview_lines(&text);
        assert!(truncated);
        assert_eq!(lines.len(), PREVIEW_MAX_LINES);
    }

    #[test]
    fn newline_labels_round_trip() {
        assert_eq!(line_ending_label(LineEnding::Lf), "LF");
        assert_eq!(line_ending_label(LineEnding::Crlf), "CRLF");
        assert_eq!(parse_line_ending("LF"), LineEnding::Lf);
        assert_eq!(parse_line_ending("CRLF"), LineEnding::Crlf);
        assert_eq!(parse_line_ending("?"), LineEnding::Mixed);
    }

    #[test]
    fn replace_rule_maps_find_and_replace() {
        let rule = RenameRule {
            find: "a".to_owned(),
            replacement: "b".to_owned(),
            regex: false,
            sequence_template: String::new(),
            case: CaseRule::Keep,
        };
        match engine_rule(&rule) {
            EngineRenameRule::Replace { from, to, .. } => {
                assert_eq!(from, "a");
                assert_eq!(to, "b");
            }
            other => panic!("unexpected rule {other:?}"),
        }
    }

    #[test]
    fn regex_rule_maps_pattern_and_replacement() {
        let rule = RenameRule {
            find: r"^x".to_owned(),
            replacement: "y".to_owned(),
            regex: true,
            sequence_template: String::new(),
            case: CaseRule::Keep,
        };
        match engine_rule(&rule) {
            EngineRenameRule::Regex {
                pattern,
                replacement,
            } => {
                assert_eq!(pattern, "^x");
                assert_eq!(replacement, "y");
            }
            other => panic!("unexpected rule {other:?}"),
        }
    }

    #[test]
    fn sequence_rule_maps_template_and_pad() {
        let rule = RenameRule {
            find: String::new(),
            replacement: String::new(),
            regex: false,
            sequence_template: "photo_{001}.jpg".to_owned(),
            case: CaseRule::Keep,
        };
        match engine_rule(&rule) {
            EngineRenameRule::Number {
                template,
                start,
                pad,
            } => {
                assert_eq!(template, "photo_{001}.jpg");
                assert_eq!(start, 1);
                assert_eq!(pad, 3);
            }
            other => panic!("unexpected rule {other:?}"),
        }
    }

    #[test]
    fn compare_decision_maps_to_cancel() {
        assert!(matches!(
            engine_decision(ui_pages::ConflictDecision::Compare),
            EngineDecision::Cancel
        ));
        assert!(matches!(
            engine_decision(ui_pages::ConflictDecision::Overwrite),
            EngineDecision::Overwrite
        ));
    }

    #[test]
    fn channel_normal_with_guidance_is_restricted() {
        let detection = file_engine::privilege::PermissionDetection {
            su_available: false,
            rish_available: false,
            active_mode: file_engine::privilege::PermissionMode::Normal,
            guidance: "请安装 Shizuku 或授予 root".to_owned(),
        };
        let info = map_channel(&detection);
        assert_eq!(info.channel, ChannelKind::Normal);
        assert_eq!(info.probe, ChannelProbe::Restricted);
        assert_eq!(info.guide, detection.guidance);
    }

    #[test]
    fn reveal_target_splits_parent_and_name() {
        let (parent, selected) = reveal_target("/data/data/com.example/files/report.txt");
        assert_eq!(parent, "/data/data/com.example/files");
        assert_eq!(selected, vec!["report.txt".to_owned()]);
    }

    #[test]
    fn archive_entry_name_takes_last_segment() {
        let entry = file_engine::archive::entry::ArchiveEntry {
            path: "res/layout/activity_main.xml".to_owned(),
            is_dir: false,
            size: 12,
            compressed_size: Some(5),
            mtime: None,
            symlink: None,
        };
        let mapped = map_archive_entry(&entry);
        assert_eq!(mapped.name, "activity_main.xml");
        assert_eq!(mapped.size, 12);
        assert_eq!(mapped.compressed, 5);
    }
}
