//! The goto and references requests, from key to jump or picker.

use std::path::PathBuf;

use serde_json::json;

use crate::app::{
    App,
    LspPendingRequest,
};

use super::position::wire_to_col;

impl App {
    /// `gd` — goto definition.
    pub(crate) fn lsp_goto_definition(&mut self) {
        self.lsp_send_goto("textDocument/definition", None, |buf, orig, encoding| {
            LspPendingRequest::GotoDefinition {
                buffer_id: buf,
                origin: orig,
                encoding,
            }
        });
    }

    /// `gD` — goto declaration.
    pub(crate) fn lsp_goto_declaration(&mut self) {
        self.lsp_send_goto("textDocument/declaration", None, |buf, orig, encoding| {
            LspPendingRequest::GotoDeclaration {
                buffer_id: buf,
                origin: orig,
                encoding,
            }
        });
    }

    /// `gy` — goto type definition.
    pub(crate) fn lsp_goto_type_definition(&mut self) {
        self.lsp_send_goto(
            "textDocument/typeDefinition",
            None,
            |buf, orig, encoding| LspPendingRequest::GotoTypeDefinition {
                buffer_id: buf,
                origin: orig,
                encoding,
            },
        );
    }

    /// `gi` — goto implementation.
    pub(crate) fn lsp_goto_implementation(&mut self) {
        self.lsp_send_goto(
            "textDocument/implementation",
            None,
            |buf, orig, encoding| LspPendingRequest::GotoImplementation {
                buffer_id: buf,
                origin: orig,
                encoding,
            },
        );
    }

    /// `gr` — goto references (always opens picker). LSP requires a
    /// `context: { includeDeclaration }` field on top of the standard
    /// position params; servers reject the request with a deserialization
    /// error when it's missing.
    pub(crate) fn lsp_goto_references(&mut self) {
        self.lsp_send_goto(
            "textDocument/references",
            Some(json!({ "context": { "includeDeclaration": true } })),
            |buf, orig, encoding| LspPendingRequest::GotoReferences {
                buffer_id: buf,
                origin: orig,
                encoding,
            },
        );
    }

    /// Normalize a goto-style response into a `Vec<lsp_types::Location>`.
    fn parse_goto_locations(result: serde_json::Value) -> Vec<lsp_types::Location> {
        // The result can be: null, Location, Location[], or LocationLink[].
        if result.is_null() {
            return Vec::new();
        }
        // Try GotoDefinitionResponse (covers all three variants).
        if let Ok(resp) =
            serde_json::from_value::<lsp_types::GotoDefinitionResponse>(result.clone())
        {
            return match resp {
                lsp_types::GotoDefinitionResponse::Scalar(loc) => vec![loc],
                lsp_types::GotoDefinitionResponse::Array(locs) => locs,
                lsp_types::GotoDefinitionResponse::Link(links) => links
                    .into_iter()
                    .map(|l| lsp_types::Location {
                        uri: l.target_uri,
                        range: l.target_selection_range,
                    })
                    .collect(),
            };
        }
        // Fall back to a plain Vec<Location>.
        if let Ok(locs) = serde_json::from_value::<Vec<lsp_types::Location>>(result.clone()) {
            return locs;
        }
        // Single Location.
        if let Ok(loc) = serde_json::from_value::<lsp_types::Location>(result) {
            return vec![loc];
        }
        Vec::new()
    }

    /// Read line `row` (0-based) of the file at `path`, for converting an LSP
    /// location's wire column into hjkl's internal char index when the
    /// target buffer may not be open yet.
    ///
    /// Prefers an already-open slot's rope — authoritative, reflects unsaved
    /// edits the server doesn't know about yet — and falls back to reading
    /// the file straight off disk (a goto/reference target is usually
    /// unopened). Returns `None` when neither source has the line; callers
    /// treat that as "cannot convert" and fall back to the raw wire column
    /// rather than panic — a defensible degrade since a target file that
    /// vanished between the response and this call is already an edge case.
    fn line_text_for_path(&self, path: &std::path::Path, row: usize) -> Option<String> {
        if let Some(slot) = self.slots.iter().find(|s| {
            s.filename.as_ref().is_some_and(|p| {
                let abs = if p.is_absolute() {
                    p.clone()
                } else {
                    std::env::current_dir().unwrap_or_default().join(p)
                };
                abs == path
            })
        }) {
            let rope = slot.buffer().rope();
            return if row < rope.len_lines() {
                Some(hjkl_buffer::rope_line_str(&rope, row))
            } else {
                None
            };
        }
        let text = std::fs::read_to_string(path).ok()?;
        text.lines().nth(row).map(|s| s.to_string())
    }

    /// Convert an LSP `Location`'s wire-unit start position to hjkl's
    /// internal char-index `(row, col)`, using `encoding` and the target
    /// file's line text (looked up via [`Self::line_text_for_path`]). Falls
    /// back to treating the wire column as-is when the line text can't be
    /// found (see that method's doc comment) — better than refusing to jump
    /// at all, and only wrong on the rare path where the fallback triggers.
    fn convert_location_start(
        &self,
        path: &std::path::Path,
        loc: &lsp_types::Location,
        encoding: hjkl_lsp::PositionEncoding,
    ) -> (usize, usize) {
        let row = loc.range.start.line as usize;
        let wire_col = loc.range.start.character;
        let col = match self.line_text_for_path(path, row) {
            Some(line) => wire_to_col(&line, wire_col, encoding),
            None => wire_col as usize,
        };
        (row, col)
    }

    /// Jump the cursor (and possibly switch buffer) to `loc`.
    fn jump_to_location(
        &mut self,
        loc: &lsp_types::Location,
        encoding: hjkl_lsp::PositionEncoding,
    ) {
        let target_path: Option<PathBuf> = {
            let url: url::Url = match url::Url::parse(loc.uri.as_str()) {
                Ok(u) => u,
                Err(_) => return,
            };
            hjkl_lsp::uri::to_path(&url)
        };
        let (row, col) = match target_path.as_ref() {
            Some(tp) => self.convert_location_start(tp, loc, encoding),
            None => (
                loc.range.start.line as usize,
                loc.range.start.character as usize,
            ),
        };

        // Determine if target matches an already-open slot.
        let slot_idx = if let Some(ref tp) = target_path {
            self.slots.iter().position(|s| {
                s.filename.as_ref().is_some_and(|p| {
                    let abs_p = if p.is_absolute() {
                        p.clone()
                    } else {
                        std::env::current_dir().unwrap_or_default().join(p)
                    };
                    &abs_p == tp
                })
            })
        } else {
            None
        };

        if let Some(idx) = slot_idx {
            // Already open — switch if needed, then move cursor.
            if idx != self.focused_slot_idx() {
                self.switch_to(idx);
            }
        } else if let Some(ref tp) = target_path {
            // Open new slot.
            match self.open_new_slot(tp.clone()) {
                Ok(idx) => {
                    self.switch_to(idx);
                    self.check_and_arm_opened_slot(idx);
                }
                Err(e) => {
                    self.bus.error(format!("LSP goto: {e}"));
                    return;
                }
            }
        } else {
            self.bus.error("LSP goto: non-file URI");
            return;
        }

        self.active_editor_mut().jump_cursor(row, col);
        // jump_cursor only sets cursor; the engine doesn't auto-scroll on
        // host-side jumps. Reveal the cursor before syncing the focused
        // window's stored top_row/top_col back from the editor viewport.
        self.active_editor_mut().ensure_cursor_in_scrolloff();
        self.sync_viewport_from_editor();
    }

    /// Handle a goto-flavour response (definition/declaration/type/implementation).
    pub(crate) fn handle_goto_response(
        &mut self,
        _buffer_id: hjkl_lsp::BufferId,
        _origin: (usize, usize),
        result: Result<serde_json::Value, hjkl_lsp::RpcError>,
        kind_label: &str,
        encoding: hjkl_lsp::PositionEncoding,
    ) {
        let val = match result {
            Ok(v) => v,
            Err(e) => {
                self.bus.error(format!("LSP {kind_label}: {}", e.message));
                return;
            }
        };
        let locs = Self::parse_goto_locations(val);
        if locs.is_empty() {
            self.bus.warn(format!("no {kind_label} found"));
            return;
        }
        if locs.len() == 1 {
            self.jump_to_location(&locs[0], encoding);
        } else {
            self.open_lsp_locations_picker(&locs, kind_label, encoding);
        }
    }

    /// Handle a references response — always opens picker (even single result).
    pub(crate) fn handle_references_response(
        &mut self,
        _buffer_id: hjkl_lsp::BufferId,
        _origin: (usize, usize),
        result: Result<serde_json::Value, hjkl_lsp::RpcError>,
        encoding: hjkl_lsp::PositionEncoding,
    ) {
        let val = match result {
            Ok(v) => v,
            Err(e) => {
                self.bus.error(format!("LSP references: {}", e.message));
                return;
            }
        };
        let locs = Self::parse_goto_locations(val);
        if locs.is_empty() {
            self.bus.warn("no references found");
            return;
        }
        // Populate the location list (#184 phase 3) so `:lopen` / `]l` / `[l`
        // work on the references, in addition to the fuzzy picker below.
        self.set_loclist_from_locations(&locs, encoding);
        self.open_lsp_locations_picker(&locs, "references", encoding);
    }

    /// Convert LSP locations into location-list entries (#184 phase 3).
    fn set_loclist_from_locations(
        &mut self,
        locs: &[lsp_types::Location],
        encoding: hjkl_lsp::PositionEncoding,
    ) {
        let entries: Vec<hjkl_quickfix::QfEntry> = locs
            .iter()
            .filter_map(|loc| {
                let url: url::Url = url::Url::parse(loc.uri.as_str()).ok()?;
                let path = hjkl_lsp::uri::to_path(&url)?;
                let (row, col) = self.convert_location_start(&path, loc, encoding);
                Some(hjkl_quickfix::QfEntry {
                    path,
                    row,
                    col,
                    kind: hjkl_quickfix::QfKind::Info,
                    message: "reference".to_string(),
                })
            })
            .collect();
        self.set_loclist(entries);
    }

    /// Open a picker over a set of LSP locations.
    fn open_lsp_locations_picker(
        &mut self,
        locs: &[lsp_types::Location],
        kind_label: &str,
        encoding: hjkl_lsp::PositionEncoding,
    ) {
        use crate::picker_action::AppAction;

        // Strip the editor's cwd so files inside the project show as
        // relative paths (`apps/hjkl/src/main.rs`) instead of absolute
        // ones. Files outside cwd keep their full path.
        let cwd = std::env::current_dir().ok();

        // Build (label, action) pairs.
        let entries: Vec<(String, AppAction)> = locs
            .iter()
            .filter_map(|loc| {
                let url: url::Url = url::Url::parse(loc.uri.as_str()).ok()?;
                let path = hjkl_lsp::uri::to_path(&url)?;
                let (row, col) = self.convert_location_start(&path, loc, encoding);
                let display_path = cwd
                    .as_ref()
                    .and_then(|c| path.strip_prefix(c).ok())
                    .map_or_else(|| path.display().to_string(), |p| p.display().to_string());
                let label = format!("{display_path}:{}: col {}", row + 1, col + 1);
                // Use OpenPathAtLine for the action — goto_line is 1-based.
                Some((
                    label,
                    AppAction::OpenPathAtLine(path, (row as u32).saturating_add(1)),
                ))
            })
            .collect();

        if entries.is_empty() {
            self.bus.warn(format!("no {kind_label} found"));
            return;
        }

        let source = Box::new(crate::picker_sources::StaticListSource::new(
            kind_label.to_string(),
            entries,
        ));
        self.picker = Some(crate::picker::Picker::new(source));
    }
}
