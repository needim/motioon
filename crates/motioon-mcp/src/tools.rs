//! What each tool is called when a person sees the agent use it: what it did, in the past
//! tense ("Wrote the storyboard"), and the kind of picture that goes with it. The editor's chat
//! and the start window's bar show the same words; the editor maps the picture to its icon.

/// The picture of a tool call, by what the tool does (the editor chooses the icon for each).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolIcon {
    /// Reading the project, the docs or the workspace.
    Look,
    /// Changing the document or the workspace.
    Edit,
    /// Code: scripts and shaders.
    Code,
    /// A rendered picture: frames, a component, a reference.
    Picture,
    /// A check: the layout, the storyboard, the motion.
    Check,
    Sample,
    History,
    Font,
    Color,
    /// Something new: a project, a component, a file brought in.
    Add,
    Listen,
    Film,
    Undo,
    Redo,
    Captions,
    Beats,
    Sound,
    Copy,
    Cut,
    Layers,
    Unlink,
    Crop,
    Web,
}

/// A tool as a person sees it used.
#[derive(Debug)]
pub struct ToolInfo {
    pub name: &'static str,
    /// What the agent did with it, as a line of the conversation.
    pub done: &'static str,
    pub icon: ToolIcon,
}

const fn t(name: &'static str, done: &'static str, icon: ToolIcon) -> ToolInfo {
    ToolInfo { name, done, icon }
}

use ToolIcon::*;

/// Every tool of the server (a test checks this against the server's own list).
pub const TOOLS: &[ToolInfo] = &[
    t("add_captions", "Added captions", Captions),
    t("add_font", "Added a font", Font),
    t("add_reference", "Added a reference", Picture),
    t("add_voiceover", "Added a voiceover", Listen),
    t(
        "add_workspace_font",
        "Shared the font with the workspace",
        Add,
    ),
    t(
        "use_workspace_font",
        "Brought the font into the project",
        Add,
    ),
    t(
        "add_workspace_media",
        "Added it to the workspace's media",
        Add,
    ),
    t("analyze_beats", "Analyzed the beats", Beats),
    t("apply_ops", "Changed the video", Edit),
    t("arrange_layer", "Rearranged the layers", Layers),
    t("set_anchor", "Moved the anchor", Layers),
    t("generate_sfx", "Made a sound effect", Sound),
    t("fit_text_path", "Laid the text along a shape", Edit),
    t(
        "fit_with_blur",
        "Fitted the video over a blurred copy",
        Edit,
    ),
    t("ask_user", "Asked you", Look),
    t("audio_levels", "Listened to the sound", Listen),
    t("audio_loudness", "Measured the loudness", Listen),
    t("build_ui_demo", "Built a UI demo", Add),
    t("check_brand", "Checked the brand", Check),
    t("check_craft", "Checked the craft", Check),
    t("check_layout", "Checked the layout", Check),
    t("check_storyboard", "Checked the storyboard", Check),
    t("create_project", "Made a project", Add),
    t("cut_silences", "Cut the silences", Cut),
    t("delete_shader", "Deleted a shader", Code),
    t("delete_version", "Deleted a version", Edit),
    t("describe_workspace_media", "Described a media file", Edit),
    t("detach_audio", "Detached the audio", Unlink),
    t(
        "detach_component",
        "Made the component this project's own",
        Unlink,
    ),
    t("duplicate_layer", "Duplicated a layer", Copy),
    t("edit_storyboard", "Changed the storyboard", Edit),
    t("export_captions", "Exported the captions", Captions),
    t("export_video", "Exported the video", Film),
    t("find_speakers", "Found the speakers", Listen),
    t("fork_from_library", "Copied it from the library", Add),
    t("get_brand_kit", "Read the design system", Look),
    t("get_design_system", "Read the design system", Look),
    t("get_docs", "Read the docs", Look),
    t("get_generator", "Read a generator", Look),
    t("get_guidelines", "Read the guidelines", Look),
    t("get_history", "Read the history", History),
    t("get_layers", "Looked at the layers", Look),
    t("get_overview", "Looked at the project", Look),
    t("get_skill", "Read a skill", Look),
    t("get_storyboard", "Read the storyboard", Look),
    t("get_workspace", "Read the workspace", Look),
    t("import_file", "Imported a file", Film),
    t("import_url", "Brought in a file from the site", Picture),
    t(
        "import_workspace_media_url",
        "Imported media from the web",
        Add,
    ),
    t("inspect_reference", "Looked at a reference", Picture),
    t("inspect_website", "Read a website", Web),
    t("lift_subject", "Lifted the subject", Cut),
    t("list_assets", "Looked at the media", Look),
    t("list_components", "Looked at the components", Look),
    t("list_fonts", "Looked at the fonts", Font),
    t("list_generators", "Looked at the generators", Look),
    t("list_library", "Looked at the app library", Look),
    t("list_layers", "Listed layers", Look),
    t("list_motion_recipes", "Looked at the motion recipes", Look),
    t("list_presets", "Looked at the presets", Look),
    t("list_references", "Looked at the references", Look),
    t("list_voices", "Looked at the voices", Listen),
    t("list_integrations", "Looked at the integrations", Look),
    t("list_skills", "Looked at the skills", Look),
    t("list_versions", "Looked at the versions", Look),
    t("list_workspace_media", "Looked at the shared media", Look),
    t("normalize_loudness", "Evened out the loudness", Listen),
    t("pin_to_subject", "Pinned it to the subject", Edit),
    t("propose_brand_rule", "Proposed a brand rule", Edit),
    t(
        "record_motion_decision",
        "Recorded a motion review decision",
        Edit,
    ),
    t("redo", "Redid a step", Redo),
    t("reframe", "Reframed the video", Crop),
    t(
        "remove_workspace_media",
        "Took a file out of the media",
        Edit,
    ),
    t("rename_project", "Renamed the project", Edit),
    t("rename_workspace", "Renamed the workspace", Edit),
    t("render_brand_board", "Rendered the brand board", Picture),
    t("render_component", "Looked at a component", Picture),
    t("render_contact_sheet", "Looked at the frames", Picture),
    t("render_frame", "Looked at a frame", Picture),
    t("render_transitions", "Looked at the transitions", Picture),
    t("rerun_script", "Ran a script again", Code),
    t("review_motion", "Reviewed the motion", Check),
    t("ripple_delete", "Deleted and closed the gap", Cut),
    t("run_script", "Ran a script", Code),
    t("sample_properties", "Sampled the values", Sample),
    t("save_component", "Saved it as a component", Add),
    t("save_scene_component", "Saved a scene as a component", Add),
    t("set_component_asset", "Changed a component's media", Edit),
    t(
        "set_design_system",
        "Set the colors, type, motion and sound",
        Color,
    ),
    t("set_logo", "Set the logo", Edit),
    t("set_workspace_info", "Said what the brand is", Edit),
    t("split_layer", "Split a layer", Cut),
    t("trim_layer", "Trimmed a layer", Cut),
    t("undo", "Undid a step", Undo),
    t("use_component", "Put a component in", Add),
    t("use_generator", "Ran a generator", Add),
    t("use_workspace_media", "Brought in shared media", Add),
    t("write_guidelines", "Wrote the guidelines", Edit),
    t("write_shader", "Wrote a shader", Code),
    t("write_skill", "Wrote a skill", Edit),
    t("write_storyboard", "Wrote the storyboard", Edit),
];

/// The tool named `name` (as the server lists it, without a client's prefix).
pub fn tool(name: &str) -> Option<&'static ToolInfo> {
    TOOLS.iter().find(|t| t.name == name)
}

/// The words of `text` that look like a tool's name (lowercase words joined by `_`, the first
/// one a tool's first word: `render_…`, `check_…`) but name no tool, no operation of
/// `apply_ops` and no argument of a tool (or a value one takes). A text agents read that
/// names one of them recommends something the server does not have (a tool renamed since),
/// so the tests of every such text expect none.
pub fn unknown_names(text: &str) -> Vec<String> {
    let known = known_names();
    let verbs: Vec<&str> = TOOLS
        .iter()
        .filter_map(|t| t.name.split('_').next())
        .collect();
    let mut unknown: Vec<String> = Vec::new();
    for word in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
        let looks_like_a_tool = word.split_once('_').is_some_and(|(verb, rest)| {
            verbs.contains(&verb)
                && !rest.is_empty()
                && !rest.ends_with('_')
                && !rest.contains("__")
                && word
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        });
        if looks_like_a_tool && !known.contains(word) && !unknown.iter().any(|u| u == word) {
            unknown.push(word.to_string());
        }
    }
    unknown
}

/// The tools' names, the operations the docs show (`{"op": "<name>"`), and the arguments of
/// every tool with the values they take, at any depth.
fn known_names() -> std::collections::HashSet<String> {
    fn arguments(schema: &serde_json::Value, known: &mut std::collections::HashSet<String>) {
        match schema {
            serde_json::Value::Object(map) => {
                if let Some(properties) = map.get("properties").and_then(|p| p.as_object()) {
                    known.extend(properties.keys().cloned());
                }
                if let Some(values) = map.get("enum").and_then(|v| v.as_array()) {
                    known.extend(values.iter().filter_map(|v| v.as_str()).map(str::to_string));
                }
                map.values().for_each(|v| arguments(v, known));
            }
            serde_json::Value::Array(items) => items.iter().for_each(|v| arguments(v, known)),
            _ => {}
        }
    }
    let mut known: std::collections::HashSet<String> =
        TOOLS.iter().map(|t| t.name.to_string()).collect();
    let docs = crate::docs::find(None)
        .unwrap_or_default()
        .replace("\"op\":\"", "\"op\": \"");
    known.extend(
        docs.split("\"op\": \"")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            .map(str::to_string),
    );
    for tool in crate::MotioonServer::tool_router().list_all() {
        arguments(
            &serde_json::Value::Object((*tool.input_schema).clone()),
            &mut known,
        );
    }
    known
}
