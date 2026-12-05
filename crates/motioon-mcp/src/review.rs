//! A look at the session's project without an MCP client: the layout check and a contact
//! sheet. Used by the agent evaluation (`motioon-agent/examples/eval.rs`) to judge what an
//! agent produced with the same tools the agent itself verifies its work with.

use motioon_model::LockExt;

use crate::{CheckLayoutArgs, ContactSheetArgs, MotioonServer, ToolError};

pub struct Review {
    /// The composition inspected; other compositions are not covered by this review.
    pub composition: String,
    /// The `check_layout` report for every format.
    pub layout: String,
    /// Layout issues found (off canvas, outside the safe area, text too small).
    pub layout_issues: usize,
    /// Formats actually checked; the contact sheet still uses the first project format.
    pub formats: Vec<String>,
    pub issues: Vec<crate::layout::LayoutIssue>,
    /// False if layout checking failed.
    pub layout_complete: bool,
    /// Eight frames across the selected composition, as a PNG. `None` if rendering failed.
    pub contact_sheet: Option<Vec<u8>>,
    /// A failed review is not a clean layout result.
    pub errors: Vec<String>,
}

impl Review {
    pub fn status(&self) -> &'static str {
        if !self.errors.is_empty() || !self.layout_complete {
            "failed"
        } else if self.formats.is_empty() {
            "no_enabled_formats"
        } else if self.layout_issues > 0 {
            "warnings"
        } else {
            "complete"
        }
    }
}

impl MotioonServer {
    /// Inspects a composition (the main one without `comp`) without changing the project's
    /// saved main composition.
    pub fn review(&self, comp: Option<&str>) -> Review {
        let composition = comp
            .map(str::to_string)
            .unwrap_or_else(|| self.session.locked().project().main.to_string());
        let mut errors = Vec::new();
        let checked = self.check_layout_core(CheckLayoutArgs {
            comp: Some(composition.clone()),
            format: None,
            samples: None,
        });
        let (layout, check) = match checked {
            Ok((report, check)) => (report, Some(check)),
            Err(ToolError::Refused(text)) => {
                errors.push(text.clone());
                (text, None)
            }
            Err(ToolError::Failed(e)) => {
                let message = format!("check_layout failed: {e}");
                errors.push(message.clone());
                (message, None)
            }
        };
        let layout_complete = check.is_some();
        let (formats, issues) = check.map(|c| (c.formats, c.issues)).unwrap_or_default();
        let sheet = self.contact_sheet_core(ContactSheetArgs {
            comp: Some(composition.clone()),
            from: None,
            to: None,
            count: Some(8),
            columns: Some(4),
            scale: Some(0.25),
            format: None,
        });
        let contact_sheet = match sheet {
            Ok(sheet) => Some(sheet.png),
            Err(ToolError::Refused(detail)) => {
                errors.push(format!("contact sheet was not rendered: {detail}"));
                None
            }
            Err(ToolError::Failed(e)) => {
                errors.push(format!("contact sheet failed: {e}"));
                None
            }
        };
        Review {
            composition,
            layout,
            layout_issues: issues.len(),
            formats,
            issues,
            layout_complete,
            contact_sheet,
            errors,
        }
    }
}
