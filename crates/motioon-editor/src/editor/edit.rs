//! The one way the editor changes the document: an edit is built where the person acted and
//! run here, which writes it to the format being edited, reports a refusal and keeps the
//! batch one undo step.

use motioon_model::{ApplyError, Command, FormatId, LayerId, LockExt};
use serde_json::Value;

use super::Editor;

/// A change the editor makes to the document.
pub(crate) enum Edit {
    /// A value of a layer. On the main format it is written to the layer; in another format
    /// its layout values stay in that format (`SetInFormat`) and the rest goes to the layer.
    Set {
        layer: LayerId,
        path: String,
        value: Value,
    },
    /// A command that is the same in every format.
    Command(Command),
}

impl Edit {
    pub(crate) fn set(layer: &LayerId, path: impl Into<String>, value: Value) -> Self {
        Edit::Set {
            layer: layer.clone(),
            path: path.into(),
            value,
        }
    }

    /// The command this edit is in `format` (`None`: the main one).
    pub(super) fn command(self, format: Option<&FormatId>) -> Command {
        match (self, format) {
            (Edit::Command(command), _) => command,
            (Edit::Set { layer, path, value }, None) => {
                Command::SetLayerValue { layer, path, value }
            }
            (Edit::Set { layer, path, value }, Some(format)) => Command::SetInFormat {
                format: format.clone(),
                layer,
                path,
                value,
            },
        }
    }
}

impl From<Command> for Edit {
    fn from(command: Command) -> Self {
        Edit::Command(command)
    }
}

impl Editor {
    /// The edits as commands for the format being edited.
    fn commands(&self, edits: impl IntoIterator<Item = impl Into<Edit>>) -> Vec<Command> {
        let format = (!self.is_primary_format()).then_some(&self.format_id);
        edits
            .into_iter()
            .map(|e| e.into().command(format))
            .collect()
    }

    /// Runs the edits as one undo step named `label`, without reporting a refusal (for a
    /// caller that shows it its own way). An empty batch changes nothing; it only drops the
    /// preview a drag left.
    pub(crate) fn try_run(
        &mut self,
        label: impl Into<String>,
        edits: impl IntoIterator<Item = impl Into<Edit>>,
    ) -> Result<(), ApplyError> {
        let commands = self.commands(edits);
        let mut session = self.session.locked();
        if commands.is_empty() {
            session.end_preview();
            return Ok(());
        }
        session.execute(label, commands)
    }

    /// Runs the edits as one undo step named `label`; a refusal is shown as an error toast.
    /// `false` when it was refused (nothing changed then).
    pub(crate) fn run(
        &mut self,
        label: impl Into<String>,
        edits: impl IntoIterator<Item = impl Into<Edit>>,
    ) -> bool {
        match self.try_run(label, edits) {
            Ok(()) => true,
            Err(e) => {
                self.notify_error(e.to_string());
                false
            }
        }
    }

    /// Shows the edits on the canvas without an undo step, as a drag does while it moves;
    /// a refusal is shown as an error toast and the canvas keeps the last preview. The
    /// commands it showed, for the drag to run when it ends (`None` when refused).
    pub(crate) fn preview(
        &mut self,
        edits: impl IntoIterator<Item = impl Into<Edit>>,
    ) -> Option<Vec<Command>> {
        let commands = self.commands(edits);
        let result = self.session.locked().preview(commands.clone());
        match result {
            Ok(()) => Some(commands),
            Err(e) => {
                self.notify_error(e.to_string());
                None
            }
        }
    }
}
