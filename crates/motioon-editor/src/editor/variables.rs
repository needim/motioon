//! Saved scripts and shaders, the project's variables and the brand kit: running scripts again,
//! writing shaders, binding fields to variables, creating and removing them.

use super::*;
use crate::code_window::CodeKey;

impl Editor {
    /// Runs a saved script again (`Project::generators`), with new parameters if given: its
    /// layers are replaced in place.
    pub fn rerun_script(&mut self, id: &str, params: Option<Value>) {
        self.rerun_script_with(id, params, None);
    }

    /// [`Self::rerun_script`], optionally with new code (kept only if it runs). `true` if
    /// the script ran.
    pub fn rerun_script_with(
        &mut self,
        id: &str,
        params: Option<Value>,
        code: Option<String>,
    ) -> bool {
        match self.try_rerun_script(id, params, code) {
            Ok(done) => {
                self.notify_done(done);
                true
            }
            Err(e) => {
                self.notify_error(e.lines().next().unwrap_or("The script failed").to_string());
                false
            }
        }
    }

    /// Runs a saved script again (with new parameters or code, kept only if it runs): what
    /// happened in a line, or the whole error.
    pub fn try_rerun_script(
        &mut self,
        id: &str,
        params: Option<Value>,
        code: Option<String>,
    ) -> Result<String, String> {
        let Some((runtime, tools)) = self.tools() else {
            return Err("Scripts need the built-in server, which is not running".into());
        };
        // The script runs in a sandbox with a time limit; short enough to wait for here.
        let result = runtime.block_on(tools.rerun_saved_script(id, params, code));
        match result {
            Ok(_) => {
                self.sync_from_session();
                Ok(format!("Ran \"{id}\" again"))
            }
            Err(e) => Err(if e.trim().is_empty() {
                "The script failed".into()
            } else {
                e
            }),
        }
    }

    /// Sets one parameter of a saved script from what was typed, and runs the script again.
    /// The text is read as the kind of value the parameter already has.
    pub fn set_script_param(&mut self, id: &str, key: &str, text: &str) {
        let Some(mut params) = self
            .base
            .generators
            .iter()
            .find(|g| g.id == id)
            .map(|g| g.params.clone())
        else {
            return;
        };
        let old = params.get(key).cloned().unwrap_or(Value::Null);
        match typed_param(&old, text) {
            Ok(new) if new == old => {}
            Ok(new) => {
                params[key] = new;
                self.rerun_script(id, Some(params));
            }
            Err(e) => self.notify_error(e),
        }
    }

    /// Sets one parameter of a saved script to a value (a switch), and runs it again.
    pub fn put_script_param(&mut self, id: &str, key: &str, value: Value) {
        let params = self
            .base
            .generators
            .iter()
            .find(|g| g.id == id)
            .map(|g| g.params.clone());
        if let Some(mut params) = params {
            params[key] = value;
            self.rerun_script(id, Some(params));
        }
    }

    /// Runs the script whose parameter the color picker changed, once nothing is being
    /// dragged any more (the picker writes the parameter on every move).
    pub fn flush_script_rerun(&mut self) {
        if self.drag.is_some() || self.session.locked().is_previewing() {
            return;
        }
        if let Some(id) = self.script_rerun.take() {
            self.rerun_script(&id, None);
        }
    }

    /// A new saved script with a small example as its code, run once and opened so the code
    /// can be changed. The same thing an agent makes with `run_script(save_as)`.
    pub fn add_library_generator(&mut self, recipe: &str) {
        let Some((runtime, tools)) = self.tools() else {
            self.notify_error("Generators need the built-in server");
            return;
        };
        let id = motioon_model::naming::unique_id(recipe, |id| {
            self.base.generators.iter().any(|g| g.id == id)
        });
        let params = serde_json::json!({"start": self.time().as_secs_f64()});
        match runtime.block_on(tools.use_saved_recipe(recipe, &id, Some(params))) {
            Ok(_) => {
                self.sync_from_session();
                self.scripts_open.insert(id);
            }
            Err(e) => self.notify_error(e),
        }
    }

    pub fn new_script(&mut self) {
        let Some((runtime, tools)) = self.tools() else {
            self.notify_error("Scripts need the built-in server, which is not running");
            return;
        };
        let id = motioon_model::naming::unique_id_joined("script", "", |id| {
            self.base.generators.iter().any(|g| g.id == id)
        });
        let generator = motioon_model::Generator {
            id: id.clone(),
            code: NEW_SCRIPT.replace("{id}", &id),
            params: serde_json::json!({ "items": ["One", "Two", "Three"], "size": 96 }),
            seed: 1,
            layers: Vec::new(),
            parameters: Vec::new(),
            origin: None,
        };
        match runtime.block_on(tools.create_saved_script(generator)) {
            Ok(_) => {
                self.sync_from_session();
                self.notify_done(format!("Created script \"{id}\""));
                self.scripts_open.insert(id);
            }
            Err(e) => {
                self.notify_error(e.lines().next().unwrap_or("The script failed").to_string())
            }
        }
    }

    /// Reads the project's shaders again if a file was added, removed or changed
    /// (an agent's `write_shader` writes them too).
    pub(crate) fn refresh_shaders(&mut self) {
        let Some(dir) = self
            .bundle
            .as_ref()
            .map(|b| b.join(motioon_model::bundle::SHADERS_DIR))
        else {
            return;
        };
        let mut found: Vec<(String, std::path::PathBuf, Option<std::time::SystemTime>)> =
            std::fs::read_dir(&dir)
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|entry| {
                    let path = entry.path();
                    if path.extension().and_then(|e| e.to_str()) != Some("wgsl") {
                        return None;
                    }
                    let name = path.file_stem()?.to_str()?.to_string();
                    let modified = entry.metadata().and_then(|m| m.modified()).ok();
                    Some((name, path, modified))
                })
                .collect();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        // A file that could not be read is read again: making it readable (its permissions)
        // need not change its time.
        let same = found.len() == self.shaders.len()
            && found
                .iter()
                .zip(&self.shaders)
                .all(|(f, s)| f.0 == s.name && f.2 == s.modified && s.code.is_ok());
        if same {
            return;
        }
        self.shaders = found
            .into_iter()
            .map(|(name, path, modified)| crate::editor::ShaderFile {
                name,
                code: std::fs::read_to_string(path).map_err(|e| e.to_string()),
                modified,
            })
            .collect();
    }

    /// A new shader with a small example as its code, opened so it can be changed.
    pub fn new_shader(&mut self) {
        let name = motioon_model::naming::unique_id_joined("shader", "", |name| {
            self.shaders.iter().any(|s| s.name == name)
        });
        if self.save_shader(&name, NEW_SHADER) {
            self.scripts_open
                .insert(CodeKey::Shader(name.clone()).to_string());
        }
    }

    /// Writes a shader if it compiles; otherwise says what is wrong and keeps the
    /// file as it was. `true` if it was written.
    pub fn save_shader(&mut self, name: &str, code: &str) -> bool {
        match self.try_save_shader(name, code) {
            Ok(done) => {
                self.notify_done(done);
                true
            }
            Err(e) => {
                let first = e
                    .lines()
                    .find(|l| !l.trim().is_empty())
                    .unwrap_or("it does not compile");
                self.notify_error(format!("Shader not saved: {first}"));
                false
            }
        }
    }

    /// Writes a shader if it compiles: what happened in a line, or the compiler's whole
    /// message (with the line and column).
    pub fn try_save_shader(&mut self, name: &str, code: &str) -> Result<String, String> {
        let Some(bundle) = self.bundle.as_ref() else {
            return Err("the project has no folder to keep shaders in".into());
        };
        motioon_engine::custom_shader::save(bundle, name, code).map_err(|e| e.to_string())?;
        self.refresh_shaders();
        // Layers that use it are drawn again with the new code.
        self.rendered = None;
        Ok(format!("Saved shader \"{name}\""))
    }

    /// Saves the code of a script, a shader or the storyboard, as the code window does.
    pub fn try_save_code(&mut self, key: &CodeKey, code: &str) -> Result<String, String> {
        match key {
            CodeKey::Storyboard => self.try_save_storyboard(code),
            CodeKey::Shader(name) => self.try_save_shader(name, code),
            CodeKey::Script(id) => self.try_rerun_script(id, None, Some(code.to_string())),
        }
    }

    /// How many layers have this shader among their effects.
    pub(crate) fn shader_users(&self, name: &str) -> usize {
        self.base
            .compositions
            .iter()
            .flat_map(|c| &c.layers)
            .filter(|l| {
                l.effects.iter().any(|e| {
                    matches!(&e.kind, motioon_model::EffectKind::Shader { name: n, .. } if n == name)
                })
            })
            .count()
    }

    /// Deletes a shader's file. Not while a layer uses it (the layer would silently lose
    /// the effect), and not undoable: the file is not part of the document.
    pub fn remove_shader(&mut self, name: &str, cx: &mut gpui::Context<Self>) {
        let users = self.shader_users(name);
        if users > 0 {
            self.notify_warning(format!(
                "\"{name}\" is used by {}: remove the effect there first",
                crate::theme::count(users, "layer")
            ));
            return;
        }
        let Some(file) = self
            .bundle
            .as_ref()
            .and_then(|b| motioon_model::bundle::shader_path(b, name).ok())
        else {
            return;
        };
        match std::fs::remove_file(&file) {
            Ok(()) => {
                let key = CodeKey::Shader(name.to_string());
                self.scripts_open.remove(&key.to_string());
                // Its code window has nothing left to save.
                if let Some(handle) = self.code_windows.remove(&key) {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                }
                self.refresh_shaders();
                self.notify_done(format!("Deleted shader \"{name}\""));
            }
            Err(e) => self.notify_error(format!("Shader not deleted: {e}")),
        }
    }

    /// Downloads a brand font's family from Google Fonts into the project, in the weight
    /// the brand uses (what an agent does with `add_font`).
    pub fn fetch_brand_font(&mut self, role: &str) {
        let Some(font) = self
            .base
            .effective_brand(&self.inherited)
            .fonts
            .iter()
            .find(|f| f.id == role)
            .cloned()
        else {
            return;
        };
        self.spawn_job("Font", move |project, bundle| {
            // The whole family: a layer may use the role with a weight of its own.
            let added = motioon_media::add_google_font(
                &bundle,
                &font.family,
                &[],
                font.italic,
                &project.assets,
            )?;
            if added.assets.is_empty() {
                return Ok(JobDone::message(format!(
                    "{} is already in the project",
                    added.family
                )));
            }
            let commands = added
                .assets
                .iter()
                .map(|a| Command::AddAsset {
                    asset: Box::new(a.clone()),
                })
                .collect();
            Ok(
                JobDone::message(format!("Added {} from Google Fonts", added.family))
                    .edit("Add font", commands),
            )
        });
    }

    /// Reads a website and puts its colors and fonts into the brand kit (what an agent does
    /// with `inspect_website` and `set_brand`). Colors and font roles the kit already has
    /// are kept; one undo step.
    pub fn brand_from_site(&mut self, url: String) {
        let url = if url.contains("://") {
            url
        } else {
            format!("https://{url}")
        };
        self.spawn_job("Website", move |project, _| {
            let site = motioon_media::inspect_website(&url)?;
            let mut brand = project.brand.clone();
            let before = (brand.colors.len(), brand.fonts.len());
            for (id, value) in site_colors(&site) {
                let Ok(value) = value.parse::<motioon_model::Color>() else {
                    continue;
                };
                if brand.colors.iter().any(|c| c.id == id || c.value == value) {
                    continue;
                }
                brand.colors.push(motioon_model::BrandColor {
                    id,
                    name: String::new(),
                    value,
                });
            }
            let families: Vec<&motioon_media::FontUse> = site
                .fonts
                .iter()
                .filter(|f| f.source != motioon_media::FontSource::System)
                .collect();
            for (role, font) in ["heading", "body"].iter().zip(families) {
                if brand.fonts.iter().any(|f| f.id == *role) {
                    continue;
                }
                brand.fonts.push(motioon_model::BrandFont {
                    id: role.to_string(),
                    family: font.family.clone(),
                    weight: if *role == "heading" { 700.0 } else { 400.0 },
                    italic: false,
                    size: None,
                });
            }
            let added = (brand.colors.len() - before.0, brand.fonts.len() - before.1);
            if added == (0, 0) {
                return Ok(JobDone::message(
                    "Nothing new on that site: the brand kit already has its colors and fonts"
                        .into(),
                ));
            }
            Ok(JobDone::message(format!(
                "Brand from {}: {}, {} added",
                site.title.trim(),
                crate::theme::count(added.0, "color"),
                crate::theme::count(added.1, "font")
            ))
            .edit("Brand from website", vec![Command::SetBrand { brand }]))
        });
    }

    pub fn remove_script(&mut self, id: &str) {
        let cmd = Command::RemoveGenerator { id: id.to_string() };
        self.run("Remove script", [cmd]);
    }

    /// If the field is bound to a variable, the variable's id (a brand color with the `brand.` prefix).
    /// Also counts as bound if the text content is entirely `{{id}}`.
    pub fn bound_var(&self, layer: &LayerId, path: &str) -> Option<String> {
        match self.raw_value(layer, path)? {
            Value::Object(o) => o.get("var")?.as_str().map(str::to_string),
            Value::String(t) => t
                .strip_prefix("{{")
                .and_then(|r| r.strip_suffix("}}"))
                .filter(|id| !id.is_empty() && !id.contains(['{', '}']))
                .map(|id| id.trim().to_string()),
            _ => None,
        }
    }

    /// Display name and value of a variable (in the picker and the chip).
    pub fn var_label(&self, id: &str) -> Option<(String, String)> {
        if let motioon_model::VarRef::Brand(c) = motioon_model::VarRef::parse(id) {
            let brand = self.base.effective_brand(&self.inherited);
            // A type role's size: "heading size", in px at the main format.
            if brand.color(c).is_none()
                && let Some(role) = c.strip_suffix(".size")
            {
                let value = self.base.lookup_var(id, &self.inherited)?;
                return Some((format!("{role} size"), value.as_text()));
            }
            let b = brand.color(c)?;
            let name = if b.name.is_empty() { &b.id } else { &b.name };
            return Some((name.clone(), b.value.to_string()));
        }
        let v = self.base.variables.iter().find(|v| v.id == id)?;
        let name = if v.name.is_empty() { &v.id } else { &v.name };
        Some((name.clone(), v.value.as_text()))
    }

    /// Opens the picker with an empty search (its popover gives the search the focus).
    pub fn start_var_picker(
        &mut self,
        layer: LayerId,
        path: String,
        kind: VarKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_inline(cx);
        self.vars.open = Some(VarPicker { layer, path, kind });
        self.vars
            .search
            .update(cx, |i, cx| i.set_value("", window, cx));
    }

    /// Compatible variables to show in the picker: (id, name, value, is color).
    /// Text and number variables for text, color variables and brand colors for color, numbers for numbers.
    pub fn var_candidates(
        &self,
        kind: VarKind,
        query: &str,
    ) -> Vec<(String, String, String, bool)> {
        let q = query.trim().to_lowercase();
        let hit = |id: &str, name: &str| {
            q.is_empty() || id.to_lowercase().contains(&q) || name.to_lowercase().contains(&q)
        };
        let mut out = Vec::new();
        for v in &self.base.variables {
            let ok = matches!(
                (kind, &v.value),
                (VarKind::Text, VarValue::Text(_) | VarValue::Number(_))
                    | (VarKind::Color, VarValue::Color(_))
                    | (VarKind::Number, VarValue::Number(_))
            );
            let name = if v.name.is_empty() { &v.id } else { &v.name };
            if ok && hit(&v.id, name) {
                out.push((
                    v.id.clone(),
                    name.clone(),
                    v.value.as_text(),
                    matches!(v.value, VarValue::Color(_)),
                ));
            }
        }
        if kind == VarKind::Number {
            // The brand's type sizes, for a text's size.
            for f in &self.base.effective_brand(&self.inherited).fonts {
                let id = format!("brand.{}.size", f.id);
                if f.size.is_some()
                    && hit(&id, &f.id)
                    && let Some(value) = self.base.lookup_var(&id, &self.inherited)
                {
                    out.push((id, format!("{} size", f.id), value.as_text(), false));
                }
            }
        }
        if kind == VarKind::Color {
            for b in &self.base.effective_brand(&self.inherited).colors {
                let name = if b.name.is_empty() { &b.id } else { &b.name };
                if hit(&b.id, name) {
                    out.push((b.var_id(), name.clone(), b.value.to_string(), true));
                }
            }
        }
        out
    }

    /// Binds the field in the picker to the `var_id` variable.
    pub fn bind_var(&mut self, var_id: &str) {
        let Some(picker) = self.vars.open.take() else {
            return;
        };
        let value = match picker.kind {
            VarKind::Text => Value::String(format!("{{{{{var_id}}}}}")),
            _ => json!({ "var": var_id }),
        };
        self.run(
            "Bind to variable",
            [Edit::set(&picker.layer, &picker.path, value)],
        );
    }

    /// Breaks the binding; the field keeps the variable's current value as a fixed value.
    pub fn detach_var(&mut self, layer: &LayerId, path: &str) {
        let Some((comp, i)) = self.project.find_layer(layer) else {
            return;
        };
        // `self.project` is the resolved-bindings state: the current value is taken from here.
        let Some(value) = inspect::layer_value(&comp.layers[i], path) else {
            return;
        };
        self.run("Unbind", [Edit::set(layer, path, value)]);
    }

    /// Creates a new variable from the field's current value and binds the field to it.
    pub fn create_var_from_field(&mut self) {
        let Some(picker) = self.vars.open.clone() else {
            return;
        };
        let Some((comp, i)) = self.project.find_layer(&picker.layer) else {
            return;
        };
        let current = inspect::layer_value(&comp.layers[i], &picker.path);
        let (base, value, name) = match picker.kind {
            VarKind::Text => {
                let t = current
                    .as_ref()
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                ("text", VarValue::Text(t), "Text")
            }
            VarKind::Color => {
                let c = current
                    .as_ref()
                    .and_then(Value::as_str)
                    .and_then(|s| s.parse().ok())
                    .unwrap_or_else(|| "#ffffff".parse().expect("color"));
                ("color", VarValue::Color(c), "Color")
            }
            VarKind::Number => {
                let n = current.as_ref().and_then(Value::as_f64).unwrap_or(0.0);
                ("number", VarValue::Number(n), "Number")
            }
        };
        let id = motioon_model::naming::unique_id_joined(base, "", |id| {
            self.base.variables.iter().any(|v| v.id == id)
        });
        let bind = match picker.kind {
            VarKind::Text => Value::String(format!("{{{{{id}}}}}")),
            _ => json!({ "var": id }),
        };
        let edits = [
            Command::SetVariable {
                variable: motioon_model::Variable {
                    id: id.clone(),
                    name: name.to_string(),
                    value,
                },
            }
            .into(),
            Edit::set(&picker.layer, &picker.path, bind),
        ];
        self.vars.open = None;
        if self.run("Create and bind variable", edits) {
            self.notify_status(format!(
                "Created variable '{id}'; you can change its name and value in the project panel."
            ));
        }
    }

    /// Adds a new variable (`kind`: "text" | "color" | "number"); the id is derived from the type.
    pub fn add_variable(&mut self, kind: &str) {
        let (base, value, name) = match kind {
            "color" => (
                "color",
                VarValue::Color("#3d9aff".parse().expect("color")),
                "Color",
            ),
            "number" => ("number", VarValue::Number(0.0), "Number"),
            _ => ("text", VarValue::Text("Text".into()), "Text"),
        };
        let id = motioon_model::naming::unique_id_joined(base, "", |id| {
            self.base.variables.iter().any(|v| v.id == id)
        });
        let variable = motioon_model::Variable {
            id,
            name: name.to_string(),
            value,
        };
        self.run("Add variable", [Command::SetVariable { variable }]);
    }

    pub fn remove_variable(&mut self, id: String) {
        let cmd = Command::RemoveVariable { id: id.clone() };
        // Refused only when layers use it: said with what to do instead.
        if self.try_run("Delete variable", [cmd]).is_err() {
            self.notify_status(format!(
                "'{id}' is used by layers; unbind it from those layers before deleting."
            ));
        } else {
            self.offer_undo("Deleted variable");
        }
    }

    /// Adds a color or font to the brand kit.
    pub fn add_brand_item(&mut self, font: bool) {
        let mut brand = self.base.brand.clone();
        let base = if font { "font" } else { "color" };
        let id = motioon_model::naming::unique_id_joined(base, "", |id| {
            brand.colors.iter().any(|c| c.id == id) || brand.fonts.iter().any(|f| f.id == id)
        });
        if font {
            brand.fonts.push(motioon_model::BrandFont {
                id,
                family: "Helvetica Neue".into(),
                weight: 400.0,
                italic: false,
                size: None,
            });
        } else {
            brand.colors.push(motioon_model::BrandColor {
                id,
                name: String::new(),
                value: "#ffffff".parse().expect("color"),
            });
        }
        self.run("Brand kit", [Command::SetBrand { brand }]);
    }

    pub fn remove_brand_item(&mut self, id: &str) {
        let mut brand = self.base.brand.clone();
        brand.colors.retain(|c| c.id != id);
        brand.fonts.retain(|f| f.id != id);
        let cmd = Command::SetBrand { brand };
        // Refused only when layers use it: said with what to do instead.
        if self.try_run("Brand kit", [cmd]).is_err() {
            self.notify_status(format!(
                "'brand.{id}' is used by layers; unbind it from those layers before deleting."
            ));
        } else {
            self.offer_undo("Removed from brand kit");
        }
    }
}

/// How a script parameter is shown for editing: numbers and texts as they are, lists of
/// numbers or texts with commas ("40, 72, 55"), anything else as JSON.
pub fn param_text(value: &Value) -> String {
    let plain = |v: &Value| match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(number_text(n)),
        _ => None,
    };
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => number_text(n),
        Value::Array(items) if !items.is_empty() && items.iter().all(|v| plain(v).is_some()) => {
            items
                .iter()
                .filter_map(plain)
                .collect::<Vec<_>>()
                .join(", ")
        }
        other => other.to_string(),
    }
}

/// A number as a person writes it: 14, not 14.0.
fn number_text(n: &serde_json::Number) -> String {
    match n.as_f64() {
        Some(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{f:.0}"),
        _ => n.to_string(),
    }
}

/// A whole number is stored as one (14, not 14.0), so the script and the file see what was
/// typed.
fn whole_or_float(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        serde_json::json!(n as i64)
    } else {
        serde_json::json!(n)
    }
}

/// What was typed for a script parameter, as the kind of value it had (`old`): a number
/// (arithmetic allowed), a text, a comma-separated list of numbers or texts, or JSON.
pub fn typed_param(old: &Value, text: &str) -> Result<Value, String> {
    let text = text.trim();
    let number = |t: &str| {
        crate::calc::eval(t)
            .filter(|n| n.is_finite())
            .map(whole_or_float)
    };
    match old {
        Value::Number(_) => number(text).ok_or_else(|| format!("\"{text}\" is not a number")),
        Value::String(_) => Ok(Value::String(text.to_string())),
        Value::Array(items)
            if !items.is_empty() && items.iter().all(|v| v.is_number() || v.is_string()) =>
        {
            let parts: Vec<&str> = text
                .split(',')
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .collect();
            if items.iter().all(Value::is_number) {
                parts
                    .iter()
                    .map(|p| number(p).ok_or_else(|| format!("\"{p}\" is not a number")))
                    .collect::<Result<Vec<_>, _>>()
                    .map(Value::Array)
            } else {
                Ok(Value::Array(
                    parts.iter().map(|p| Value::String(p.to_string())).collect(),
                ))
            }
        }
        _ => serde_json::from_str(text).map_err(|e| format!("Not valid JSON: {e}")),
    }
}

/// The brand colors a site suggests, as (id, hex): the theme color, then the colors its
/// stylesheets name or use most, without the grays. At most five.
pub(crate) fn site_colors(site: &motioon_media::SiteInfo) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut add = |id: String, hex: &str| {
        let hex = hex.to_lowercase();
        if out.len() < 5 && !out.iter().any(|(i, h)| *h == hex || *i == id) {
            out.push((id, hex));
        }
    };
    if let Some(theme) = &site.theme_color {
        add("primary".into(), theme);
    }
    for (n, color) in site.colors.iter().filter(|c| !c.neutral).enumerate() {
        // A color the site names (`--accent`) keeps that name.
        let named = color
            .vars
            .first()
            .map(|v| v.trim_start_matches('-').replace(['_', ' '], "-"))
            .filter(|v| !v.is_empty() && v.len() <= 24);
        let id = named.unwrap_or_else(|| match n {
            0 => "primary".to_string(),
            1 => "accent".to_string(),
            n => format!("color{}", n + 1),
        });
        add(id, &color.hex);
    }
    out
}

/// What a new script starts as: enough to show params, layer ids and one animation.
const NEW_SCRIPT: &str = r##"// One text layer per item. Change the parameters above, or this code.
const items = params.items ?? [];
return items.map((text, i) => ({
  id: `{id}-${i}`,
  kind: "text",
  text,
  size: params.size ?? 96,
  fill: "#ffffff",
  transform: {
    position: [540, 700 + i * 160],
    opacity: {keyframes: [{t: `${0.2 + i * 0.15}s`, v: 0}, {t: `${0.7 + i * 0.15}s`, v: 1}]},
  },
}));
"##;

/// What a new shader starts as: a gentle wave.
const NEW_SHADER: &str = r#"// @param strength 0.5 0 1
// @param speed 2 0 10
fn effect(pos: vec2<f32>) -> vec4<f32> {
    let shift = sin(pos.y * 0.05 + time() * speed()) * 20.0 * strength() * scale();
    return sample(pos + vec2<f32>(shift, 0.0));
}
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_site_suggests_its_named_and_most_used_colors() {
        let color = |hex: &str, neutral: bool, vars: &[&str]| motioon_media::ColorUse {
            hex: hex.into(),
            count: 1,
            neutral,
            vars: vars.iter().map(|v| v.to_string()).collect(),
        };
        let site = motioon_media::SiteInfo {
            theme_color: Some("#FF5500".into()),
            colors: vec![
                color("#ffffff", true, &[]),
                color("#ff5500", false, &["--brand"]),
                color("#2e2459", false, &["--accent_dark"]),
                color("#357edd", false, &[]),
            ],
            ..Default::default()
        };
        assert_eq!(
            site_colors(&site),
            [
                ("primary".to_string(), "#ff5500".to_string()),
                ("accent-dark".to_string(), "#2e2459".to_string()),
                ("color3".to_string(), "#357edd".to_string()),
            ]
        );
    }

    #[test]
    fn script_parameters_are_typed_as_what_they_were() {
        // Numbers: plain, or a little arithmetic.
        assert_eq!(typed_param(&json!(40), "72"), Ok(json!(72)));
        assert_eq!(typed_param(&json!(40), "30 + 12"), Ok(json!(42)));
        assert_eq!(typed_param(&json!(40), "1.5"), Ok(json!(1.5)));
        // Whole numbers are shown and stored without a decimal point, whatever they were.
        assert_eq!(param_text(&json!(14.0)), "14");
        assert_eq!(param_text(&json!(0.25)), "0.25");
        assert_eq!(param_text(&json!([40.0, 72.5])), "40, 72.5");
        assert!(typed_param(&json!(40), "many").is_err());
        // Texts stay texts, even when they look like something else.
        assert_eq!(
            typed_param(&json!("brand.primary"), "#ff0000"),
            Ok(json!("#ff0000"))
        );
        assert_eq!(typed_param(&json!("Q1"), "42"), Ok(json!("42")));
        // Lists are typed with commas and shown the same way.
        assert_eq!(param_text(&json!([40, 72, 55])), "40, 72, 55");
        assert_eq!(
            typed_param(&json!([40, 72]), "10, 20,30"),
            Ok(json!([10, 20, 30]))
        );
        assert!(typed_param(&json!([40, 72]), "10, x").is_err());
        assert_eq!(param_text(&json!(["Mon", "Tue"])), "Mon, Tue");
        assert_eq!(
            typed_param(&json!(["Mon"]), "Sat, Sun"),
            Ok(json!(["Sat", "Sun"]))
        );
        // Anything else is JSON.
        assert_eq!(param_text(&json!({"a": 1})), "{\"a\":1}");
        assert_eq!(
            typed_param(&json!({"a": 1}), "{\"a\": 2}"),
            Ok(json!({"a": 2}))
        );
        assert!(typed_param(&json!(null), "{oops").is_err());
    }
}
