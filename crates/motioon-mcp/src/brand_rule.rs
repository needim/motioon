use motioon_model::workspace::{Workspace, WorkspaceCommand};
use tokio_util::sync::CancellationToken;

use super::{Answer, CallToolResult, Choice, ContentBlock, McpError, MotioonServer, Waited, fail};
use rmcp::schemars;

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub(super) struct Proposal {
    pub rule: String,
    pub scope: String,
    pub reason: String,
    pub correction: String,
    pub replaces: Option<String>,
}

const SAVE: &str = "Save to brand";
const KEEP: &str = "Keep for this video";

impl MotioonServer {
    pub(super) async fn propose_brand_rule_impl(
        &self,
        args: Proposal,
        cancel: CancellationToken,
    ) -> Result<CallToolResult, McpError> {
        let [rule, scope, reason, correction] =
            [&args.rule, &args.scope, &args.reason, &args.correction].map(|s| s.trim());
        if [rule, scope, reason, correction]
            .iter()
            .any(|s| s.is_empty() || s.contains(['\n', '\r']))
        {
            return fail(
                "propose_brand_rule: rule, scope, reason and correction must each be a nonempty line. Nothing was changed.",
            );
        }
        if !self.questions.attended() {
            return fail(
                "propose_brand_rule: no editor is open to confirm the rule. Nothing was changed.",
            );
        }
        let (dir, name, before) = {
            let session = self.session()?;
            let Some(ws) = session.workspace() else {
                return fail(
                    "propose_brand_rule: this project has no workspace. Nothing was changed.",
                );
            };
            (
                ws.dir().to_path_buf(),
                ws.workspace().name.clone(),
                ws.workspace().guidelines.clone(),
            )
        };
        let line = format!("- **{scope}:** {rule} ({reason})");
        let prefix = format!("- **{scope}:** {rule}");
        if before
            .lines()
            .any(|old| old == prefix || old.starts_with(&format!("{prefix} (")))
        {
            return fail(
                "propose_brand_rule: that rule is already in Guidelines. Nothing was changed.",
            );
        }
        let (next, replacement) = if let Some(old) = args.replaces.as_deref() {
            if old.trim().is_empty() || before.lines().filter(|line| *line == old).count() != 1 {
                return fail(
                    "propose_brand_rule: replaces must match exactly one existing Guidelines line. Read get_guidelines. Nothing was changed.",
                );
            }
            let mut next = before
                .lines()
                .map(|line_before| {
                    if line_before == old {
                        line.as_str()
                    } else {
                        line_before
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            if before.ends_with('\n') {
                next.push('\n');
            }
            (next, format!("\nReplaces: {old}"))
        } else {
            let heading = "## Learned brand rules";
            let next = if let Some(at) = before.lines().position(|s| s == heading) {
                let mut lines = before.lines().collect::<Vec<_>>();
                lines.insert(at + 1, &line);
                format!("{}\n", lines.join("\n"))
            } else if before.trim().is_empty() {
                format!("{heading}\n\n{line}\n")
            } else {
                format!("{}\n\n{heading}\n\n{line}\n", before.trim_end())
            };
            (next, String::new())
        };
        let (id, answer) = self.questions.ask(
            format!("Save a rule for {name}?\nScope: {scope}\nRule: {rule}\nWhy: {reason}\nYour correction: {correction}{replacement}"),
            vec![Choice { label: SAVE.into(), detail: None }, Choice { label: KEEP.into(), detail: None }],
            false,
        );
        let accepted = matches!(
            self.questions.wait(id, answer, Some(&cancel)).await,
            Waited::Answer(Answer::Chose(label)) if label == SAVE
        );
        if !accepted || cancel.is_cancelled() {
            return Ok(CallToolResult::success(vec![ContentBlock::text(
                "Brand rule not saved.",
            )]));
        }
        let mut session = self.session()?;
        if session
            .workspace()
            .is_none_or(|ws| ws.dir() != dir || ws.workspace().guidelines != before)
            || !Workspace::load(&dir).is_ok_and(|ws| ws.guidelines == before)
        {
            return fail(
                "propose_brand_rule: Guidelines changed while you were waiting. Read get_guidelines and propose again. Nothing was changed.",
            );
        }
        if cancel.is_cancelled() {
            return Ok(CallToolResult::success(vec![ContentBlock::text(
                "Brand rule not saved.",
            )]));
        }
        if let Err(e) = session.execute_workspace(
            "Save brand rule",
            vec![WorkspaceCommand::SetGuidelines { text: next }],
        ) {
            return fail(format!("propose_brand_rule: {e}"));
        }
        Ok(CallToolResult::success(vec![ContentBlock::text(
            "Saved the rule to brand Guidelines.",
        )]))
    }
}
