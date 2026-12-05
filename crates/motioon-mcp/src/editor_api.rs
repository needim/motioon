//! What the editor does through the same code paths as the agents' tools, without MCP: saved
//! scripts and generators, references and workspace components. Each call is the tool's own
//! core, so a person and an agent get the same atomic step and the same refusals.

use motioon_model::Generator;
use serde_json::Value;

use crate::{
    ComponentAssetArgs, MotioonServer, ReferenceArgs, RerunScriptArgs, RunScriptArgs,
    SaveComponentArgs, SaveSceneComponentArgs, ToolError, UseComponentArgs, UseGeneratorArgs,
};

fn text(result: Result<String, ToolError>) -> Result<String, String> {
    result.map_err(|e| e.to_string())
}

impl MotioonServer {
    /// Runs and saves a new generator together with its layers, in one undo step. A failed
    /// run leaves neither a saved script nor partial layers in the document.
    pub async fn create_saved_script(&self, generator: Generator) -> Result<String, String> {
        text(
            self.run_script_core(RunScriptArgs {
                code: generator.code,
                params: Some(generator.params),
                seed: Some(generator.seed),
                dry_run: false,
                label: Some("New script".into()),
                save_as: Some(generator.id),
            })
            .await,
        )
    }

    /// Runs the saved script `id` again, with `params` and `code` if given (otherwise those of
    /// its last run). The message says what was replaced; an error says what went wrong and
    /// changes nothing (new code is kept only if the run succeeds).
    pub async fn rerun_saved_script(
        &self,
        id: &str,
        params: Option<Value>,
        code: Option<String>,
    ) -> Result<String, String> {
        text(
            self.rerun_script_core(RerunScriptArgs {
                id: id.to_string(),
                params,
                seed: None,
                code,
                dry_run: false,
            })
            .await,
        )
    }

    /// Runs a Library generator and saves it as `save_as`, as `use_generator` does.
    pub async fn use_saved_recipe(
        &self,
        id: &str,
        save_as: &str,
        params: Option<Value>,
    ) -> Result<String, String> {
        text(
            self.insert_library_generator(UseGeneratorArgs {
                id: id.into(),
                save_as: save_as.into(),
                params,
            })
            .await,
        )
    }

    /// Adds a visual reference, as `add_reference` does. `picked_file`: `source` is a file the
    /// person chose in the system's file picker, which may be anywhere.
    pub async fn add_visual_reference(
        &self,
        id: String,
        source: String,
        picked_file: bool,
    ) -> Result<String, String> {
        let args = ReferenceArgs {
            id,
            source,
            from: None,
            to: None,
            note: None,
        };
        text(
            self.add_reference_core(args, picked_file, Default::default())
                .await,
        )
    }

    /// Saves the composition `comp`, or its scene `scene`, as a workspace component, as
    /// `save_component` and `save_scene_component` do.
    pub async fn save_workspace_component(
        &self,
        comp: String,
        id: String,
        scene: Option<String>,
        about: String,
    ) -> Result<String, String> {
        text(match scene {
            Some(scene) => {
                self.save_scene_component_core(SaveSceneComponentArgs {
                    id,
                    scene,
                    comp: Some(comp),
                    name: None,
                    about,
                    update: false,
                    include_background_audio: false,
                })
                .await
            }
            None => self.save_component_package(
                SaveComponentArgs {
                    id,
                    comp,
                    name: None,
                    about,
                    update: false,
                },
                None,
                true,
            ),
        })
    }

    /// Puts the workspace component `id` into `comp` at `start`, as `use_component` does.
    pub async fn insert_workspace_component(
        &self,
        comp: String,
        id: String,
        start: String,
    ) -> Result<String, String> {
        text(
            self.use_component_core(UseComponentArgs {
                id,
                comp: Some(comp),
                start: Some(start),
            })
            .await,
        )
    }

    /// Replaces a media source of a component use, as `set_component_asset` does.
    pub async fn replace_component_media(
        &self,
        comp: String,
        source: String,
        asset: Option<String>,
    ) -> Result<String, String> {
        text(
            self.set_component_asset_core(ComponentAssetArgs {
                comp,
                source,
                asset,
            })
            .await,
        )
    }
}
