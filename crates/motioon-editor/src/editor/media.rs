//! Assets and background jobs: importing files, fonts, asset layers, and the on-device analysis jobs (captions, beats, reframe, lift).

use super::*;

impl Editor {
    /// Imports files dropped onto the window into the project: copies them as assets and
    /// adds them on top as image/video layers (a single undo step).
    pub fn import_files(&mut self, paths: &[PathBuf]) {
        self.import_media(paths, true);
    }

    /// Imports files into the project; if `with_layers`, also adds a layer for each
    /// (the "+" in the Media tab only adds assets). An .srt always becomes a captions layer
    /// in the open composition (subtitles are not an asset); a bad one is left out whole,
    /// with the line that is wrong in the message.
    pub fn import_media(&mut self, paths: &[PathBuf], with_layers: bool) {
        let bundle = motioon_model::bundle_dir(self.session.locked().path());
        let format = self.format().clone();
        let comp = self.comp_id();
        let import = motioon_media::import_commands(
            &self.base,
            &bundle,
            paths,
            motioon_media::Placement {
                comp: &comp,
                format: &format,
                start: Time::ZERO,
            },
            with_layers,
        );
        let last_layer = import
            .commands
            .iter()
            .rev()
            .find_map(motioon_media::added_layer)
            .cloned();
        let mut errors = Vec::new();
        let mut subtitles = Vec::new();
        for (path, result) in import.files {
            match result {
                Ok(motioon_media::Imported::Subtitles { lines, .. }) => subtitles.push(lines),
                Ok(motioon_media::Imported::Media { .. }) => {}
                // The lead has no file name: a name's dot would keep the toast from splitting
                // it off as the headline.
                Err(e) if motioon_media::is_subtitles(&path) => {
                    errors.push(format!("Couldn't read the subtitles: {e:#}"))
                }
                Err(e) => errors.push(format!("{}: {e:#}", path.display())),
            }
        }
        if !import.commands.is_empty() {
            let n = paths.len() - errors.len();
            // A refusal joins the files that could not be read, in one toast.
            match self.try_run(format!("Add media ({n})"), import.commands) {
                Ok(()) => {
                    if last_layer.is_some() {
                        self.selection = last_layer;
                    }
                    match subtitles.as_slice() {
                        [lines] if n == 1 => {
                            self.notify_done(format!("Subtitles added: {lines} lines"))
                        }
                        _ => self.notify_done(format!("{n} files added")),
                    }
                }
                Err(e) => errors.push(e.to_string()),
            }
        }
        if !errors.is_empty() {
            self.notify_error(errors.join(" · "));
        }
    }

    /// Registers the project's font files with the UI's text system (the canvas registers them
    /// in the engine). Each file once; cheap when nothing is new.
    pub fn load_ui_fonts(&mut self, cx: &mut Context<Self>) {
        let fonts: Vec<String> = self
            .base
            .assets
            .iter()
            .filter(|a| a.kind == motioon_model::AssetKind::Font && a.path_is_safe())
            .map(|a| a.path.clone())
            .collect();
        // Nothing new (fonts are only ever added at runtime): no lock, no file system.
        if fonts.len() <= self.ui_fonts.len() {
            return;
        }
        let Some(root) = self.bundle_dir() else {
            return;
        };
        let mut new = Vec::new();
        for rel in fonts {
            let path = root.join(rel);
            if self.ui_fonts.contains(&path) {
                continue;
            }
            if let Ok(bytes) = std::fs::read(&path) {
                // The text system aborts the app on a font without a family name: leave
                // such a file out (text falls back to another font).
                if motioon_media::font_family_name(&bytes).is_some() {
                    new.push(std::borrow::Cow::Owned(bytes));
                }
                self.ui_fonts.insert(path);
            }
        }
        if !new.is_empty() {
            let _ = cx.text_system().add_fonts(new);
        }
    }

    /// Folder of the project bundle (asset paths are relative to it).
    pub fn bundle_dir(&self) -> Option<PathBuf> {
        Some(motioon_model::bundle_dir(self.session.locked().path()))
    }

    /// Whether something holds the asset (a layer, a background or a reference): then it
    /// can't be removed.
    pub fn asset_in_use(&self, id: &motioon_model::AssetId) -> bool {
        self.base.asset_users(id).iter().any(|u| u.holds())
    }

    /// Adds the asset on top as a new layer starting at the playhead and selects it.
    pub fn add_asset_layer(&mut self, id: &motioon_model::AssetId) {
        let Some(asset) = self.base.assets.iter().find(|a| &a.id == id).cloned() else {
            return;
        };
        let format = self.format().clone();
        let comp = self.comp_id();
        let t = self.time();
        let place = motioon_media::Placement {
            comp: &comp,
            format: &format,
            start: if t < Time::from_secs_f64(self.duration()) {
                t
            } else {
                Time::ZERO
            },
        };
        let Some(cmd) = motioon_media::place_asset_command(&self.base, &asset, place) else {
            return;
        };
        let Some(new_id) = motioon_media::added_layer(&cmd).cloned() else {
            return;
        };
        if self.run("Add media", [cmd]) {
            self.selection = Some(new_id);
        }
    }

    /// Removes an unused asset from the list (the file stays in the bundle).
    pub fn remove_asset(&mut self, id: &motioon_model::AssetId) {
        if self.run("Remove media", [Command::RemoveAsset { id: id.clone() }]) {
            self.offer_undo("Removed media");
        }
    }

    /// File picker: selected files are added only as assets.
    pub fn pick_media_files(&mut self, cx: &mut Context<Self>) {
        let rx = crate::system::pick_paths(
            cx,
            gpui::PathPromptOptions {
                files: true,
                directories: false,
                multiple: true,
                prompt: Some("Add".into()),
            },
        );
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |e, cx| {
                    e.import_media(&paths, false);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Runs a long analysis (speech recognition, Vision, rhythm) in the background.
    /// One job at a time; the change it made is run when it lands (`JobDone::edit`) and the
    /// result is shown in the status bar.
    pub(crate) fn spawn_job(
        &mut self,
        label: &'static str,
        work: impl FnOnce(Project, PathBuf) -> anyhow::Result<JobDone> + Send + 'static,
    ) {
        if self.job.is_some() {
            return;
        }
        let Some(bundle) = self.bundle.clone() else {
            return;
        };
        let session = self.session.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.job = Some(Job { label, rx });
        self.notify_working("job", format!("{label}…"));
        std::thread::spawn(move || {
            let project = session.locked().project().clone();
            let result = work(project, bundle).map_err(|e| format!("{label} failed: {e:#}"));
            let _ = tx.send(result);
        });
    }

    /// Transcribes the speech of an audio/video layer and adds a caption layer (a single undo step).
    pub fn generate_captions(&mut self, source: LayerId) {
        let comp = self.comp_id();
        self.generate_captions_with(CaptionRequest {
            comp,
            source: Some(source),
            locale: None,
            look: "classic",
            place: motioon_model::CaptionPlace::Bottom,
            entrance: None,
        });
    }

    /// Captions as the Captions tab asks for them: from one layer or all the sound of a
    /// composition, in a language (or the user's languages tried in turn), with a look and a
    /// position. One undo step.
    pub fn generate_captions_with(&mut self, request: CaptionRequest) {
        self.spawn_job("Captions", move |project, bundle| {
            let CaptionRequest {
                comp,
                source,
                locale,
                look,
                place,
                entrance,
            } = request;
            let look = motioon_model::caption_look(look).map_err(anyhow::Error::msg)?;
            let comp = match &source {
                Some(source) => layer_comp(&project, source)?,
                None => project
                    .composition(&comp)
                    .ok_or_else(|| anyhow::anyhow!("no composition '{comp}'"))?,
            };
            let id = project.unique_layer_id("captions");
            let options = motioon_media::CaptionOptions {
                locale,
                hints: Vec::new(),
                style: look.style,
            };
            let format = project
                .main_format()
                .ok_or_else(|| anyhow::anyhow!("the project has no formats"))?;
            let layer = match &source {
                Some(source) => motioon_media::captions_for_layer(
                    &project, &bundle, comp, source, format, &options, &id,
                )?,
                None => motioon_media::captions_for_composition(
                    &project, &bundle, comp, format, &options, &id,
                )?,
            };
            let motioon_model::LayerKind::Captions(captions) = &layer.kind else {
                anyhow::bail!("captions were not made");
            };
            let words = captions.words.len();
            let changes = motioon_model::caption_changes(Some(look), Some(place), format, captions);
            let mut cmds = vec![Command::AddLayer {
                comp: comp.id.clone(),
                index: None,
                overrides: Vec::new(),
                layer: Box::new(layer),
            }];
            cmds.extend(
                changes
                    .into_iter()
                    .map(|(path, value)| Command::SetLayerValue {
                        layer: id.as_str().into(),
                        path: path.into(),
                        value,
                    }),
            );
            if let Some(kind) = entrance {
                cmds.push(Command::SetLayerValue {
                    layer: id.as_str().into(),
                    path: "entrance".into(),
                    value: serde_json::json!({"kind": kind, "by": "word", "duration": "0.2s"}),
                });
            }
            Ok(JobDone::message(format!("Captions added ({words} words)"))
                .edit("Generate captions", cmds))
        });
    }

    /// Speaks the text with the best voice of the language (the system's voice without one)
    /// and adds it at the playhead as an audio layer of the open composition.
    pub fn speak_voiceover(&mut self, text: String, locale: Option<String>) {
        let comp = self.comp_id();
        let start = motioon_model::Time::from_secs_f64(self.playhead_time().max(0.0));
        self.spawn_job("Voiceover", move |project, bundle| {
            let voice = locale.as_deref().and_then(motioon_media::voice_for);
            let made = motioon_media::voiceover_commands(
                &project,
                &bundle,
                &comp,
                motioon_media::Speech::Mac {
                    text: &text,
                    voice: voice.as_ref().map(|v| v.name.as_str()),
                    rate: None,
                },
                start,
            )?;
            let length = made.length.map_or_else(String::new, |d| format!(", {d}"));
            Ok(JobDone::message(match voice {
                Some(v) => format!("Voiceover added: {}{length}", v.name),
                None => format!("Voiceover added{length}"),
            })
            .edit("Voiceover", made.commands))
        });
    }

    /// Speaks the text with an ElevenLabs voice (the one chosen, else one that speaks the
    /// caption language) and adds it at the playhead as an audio layer of the open
    /// composition, its words' times kept for captions.
    pub fn speak_voiceover_eleven(
        &mut self,
        text: String,
        locale: Option<String>,
        voice: Option<(String, String)>,
    ) {
        let comp = self.comp_id();
        let start = motioon_model::Time::from_secs_f64(self.playhead_time().max(0.0));
        self.spawn_job("Voiceover", move |project, bundle| {
            let (voice_id, voice_name) = match voice {
                Some(v) => v,
                None => {
                    let voices = motioon_media::elevenlabs::voices(None)?;
                    let v = motioon_media::elevenlabs::voice_for(&voices, locale.as_deref())
                        .ok_or_else(|| anyhow::anyhow!("the ElevenLabs account has no voices"))?;
                    (v.id.clone(), v.short_name().to_string())
                }
            };
            let request = motioon_media::elevenlabs::SpeechRequest {
                text,
                voice_id,
                voice_name: voice_name.clone(),
                model: None,
                language: locale,
                speed: None,
            };
            let made = motioon_media::voiceover_commands(
                &project,
                &bundle,
                &comp,
                motioon_media::Speech::ElevenLabs(&request),
                start,
            )?;
            let length = made.length.map_or_else(String::new, |d| format!(", {d}"));
            Ok(JobDone::message(format!(
                "Voiceover added: {voice_name} (ElevenLabs){length}"
            ))
            .edit("Voiceover", made.commands))
        });
    }

    /// Cuts the pauses (or with `fillers`, only the hesitations) out of a voice, closing the
    /// gaps: one undo step.
    pub fn cut_silences(&mut self, source: LayerId, fillers: bool) {
        self.spawn_job(
            if fillers {
                "Finding fillers"
            } else {
                "Finding pauses"
            },
            move |project, bundle| {
                let comp = layer_comp(&project, &source)?;
                let options = motioon_media::TightenOptions {
                    silences: !fillers,
                    fillers,
                    ..Default::default()
                };
                let t =
                    motioon_media::tighten_commands(&project, &bundle, comp, &source, &options)?;
                if t.commands.is_empty() {
                    return Ok(JobDone::message(
                        if fillers {
                            "No filler words found"
                        } else {
                            "No pauses to cut"
                        }
                        .to_string(),
                    ));
                }
                Ok(JobDone::message(if fillers {
                    format!("Cut {} filler words: {} shorter", t.fillers.len(), t.taken)
                } else {
                    format!("Cut {} pauses: {} shorter", t.silences, t.taken)
                })
                .edit(
                    if fillers { "Cut fillers" } else { "Cut pauses" },
                    t.commands,
                ))
            },
        );
    }

    /// Makes a layer follow the subject of a video layer (position keyframes): motion tracking.
    pub fn pin_to_subject(&mut self, layer: LayerId, video: LayerId) {
        self.spawn_job("Tracking", move |project, bundle| {
            let comp = layer_comp(&project, &video)?;
            let format = project
                .formats
                .first()
                .ok_or_else(|| anyhow::anyhow!("the project has no format"))?;
            let pinned = motioon_media::pin_commands(
                &project,
                &bundle,
                comp,
                format,
                &video,
                &layer,
                Default::default(),
            )?;
            Ok(
                JobDone::message(format!("Following the subject: {} keyframes", pinned.keys))
                    .edit("Follow subject", pinned.commands),
            )
        });
    }

    /// Gives each word of a captions layer its speaker and a color for each; one undo step.
    pub fn find_speakers(&mut self, layer: LayerId) {
        self.spawn_job("Finding speakers", move |project, bundle| {
            let found = motioon_media::speaker_commands(&project, &bundle, &layer, 2)?;
            Ok(JobDone::message(if found.count > 1 {
                format!("{} speakers: each has a color", found.count)
            } else {
                "One speaker: the voices could not be told apart".into()
            })
            .edit("Find speakers", found.commands))
        });
    }

    /// How loud the open composition's mix is (a message: the mix and its loudest sound).
    pub fn measure_loudness(&mut self) {
        let comp = self.comp_id();
        self.spawn_job("Measuring loudness", move |project, bundle| {
            let c = project
                .composition(&comp)
                .ok_or_else(|| anyhow::anyhow!("no composition '{comp}'"))?;
            let l = motioon_media::comp_loudness(&project, &bundle, c);
            Ok(JobDone::message(match l.mix.integrated {
                Some(i) => format!(
                    "Mix: {i:.1} LUFS, peak {:.1} dB (social platforms: \u{2212}14 LUFS)",
                    l.mix.peak_db
                ),
                None => "The mix is silent".into(),
            }))
        });
    }

    /// Brings the open composition's mix to `target` LUFS; one undo step.
    pub fn normalize_loudness(&mut self, target: f64) {
        let comp = self.comp_id();
        self.spawn_job("Normalizing loudness", move |project, bundle| {
            let c = project
                .composition(&comp)
                .ok_or_else(|| anyhow::anyhow!("no composition '{comp}'"))?;
            let (commands, before, change) =
                motioon_media::normalize_commands(&project, &bundle, c, target)?;
            if change.abs() < 0.1 {
                return Ok(JobDone::message(format!("Already at {target:.0} LUFS")));
            }
            Ok(JobDone::message(format!(
                "{:.1} \u{2192} {target:.0} LUFS: every sound {} {:.1} dB",
                before.integrated.unwrap_or(target),
                if change > 0.0 { "up" } else { "down" },
                change.abs()
            ))
            .edit("Normalize loudness", commands))
        });
    }

    /// Finds the beats of an audio/video layer and keeps them on it (one undo step); the
    /// timeline marks them and things snap to them.
    pub fn find_beats(&mut self, source: LayerId) {
        self.spawn_job("Beat analysis", move |project, bundle| {
            let comp = layer_comp(&project, &source)?;
            let (a, saved) = motioon_media::beats_for_layer(&project, &bundle, comp, &source)?;
            if !a.is_rhythmic() {
                return Ok(JobDone::message(
                    "No clear beat found (speech or non-rhythmic audio)".into(),
                ));
            }
            Ok(
                JobDone::message(format!("{} BPM, {} beats", a.tempo, a.beats.len())).edit(
                    "Find beats",
                    vec![Command::SetLayerValue {
                        layer: source,
                        path: "beats".into(),
                        value: serde_json::json!(saved),
                    }],
                ),
            )
        });
    }

    /// Reframes a video layer for the current format by tracking the subject.
    pub fn reframe_layer(&mut self, source: LayerId) {
        let format = self.format_id.clone();
        self.spawn_job("Reframing", move |project, bundle| {
            let comp = layer_comp(&project, &source)?;
            let f = project
                .format(&format)
                .ok_or_else(|| anyhow::anyhow!("No '{format}' format"))?;
            let (commands, path, samples) =
                motioon_media::reframe_commands(&project, &bundle, comp, &source, f)?;
            Ok(JobDone::message(format!(
                "Reframed: subject in {samples} frames, {} keyframes",
                path.keys.len()
            ))
            .edit("Reframe", commands))
        });
    }

    /// Shows a video whole in the current format over a blurred, muted copy of itself shown
    /// only there (`fit_blur_commands`, as an agent's fit_with_blur).
    pub fn fit_layer_with_blur(&mut self, source: LayerId) {
        let format = self.format_id.clone();
        self.spawn_job("Fit with blur", move |project, _| {
            let comp = layer_comp(&project, &source)?;
            let f = project
                .format(&format)
                .ok_or_else(|| anyhow::anyhow!("No '{format}' format"))?;
            let (commands, backdrop) = motioon_media::fit_blur_commands(&project, comp, &source, f)?;
            Ok(JobDone::message(format!(
                "Shown whole over \"{backdrop}\", a blurred copy (change both when trimming or moving)"
            ))
            .edit("Fit with blur", commands))
        });
    }

    /// Segments the subject in an image and adds it as a new aligned layer.
    pub fn lift_layer(&mut self, source: LayerId) {
        self.spawn_job("Subject lift", move |project, bundle| {
            let comp = layer_comp(&project, &source)?;
            let (commands, _) =
                motioon_media::lift_subject_commands(&project, &bundle, comp, &source)?;
            Ok(JobDone::message(
                "Subject lifted: move a layer under it to put it behind the subject".into(),
            )
            .edit("Lift subject", commands))
        });
    }

    pub(super) fn poll_job(&mut self) {
        let Some(job) = &self.job else {
            return;
        };
        match job.rx.try_recv() {
            Ok(result) => {
                let label = job.label;
                self.job = None;
                // The job's change is run here, as every edit of the editor is.
                let result = result.and_then(|done| match done.edit {
                    Some((name, commands)) => self
                        .try_run(name, commands)
                        .map(|()| done.message)
                        .map_err(|e| format!("{label} failed: {e}")),
                    None => Ok(done.message),
                });
                self.notify_result("job", result);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.job = None;
                self.dismiss_toast("job");
            }
        }
    }
}

/// What the Captions tab asks for.
#[derive(Clone, Debug)]
pub struct CaptionRequest {
    /// The composition whose whole sound is used when there is no `source`.
    pub comp: motioon_model::CompId,
    /// One audio or video layer; `None`: all the sound.
    pub source: Option<LayerId>,
    /// "tr-TR"…; `None`: the user's languages, the one that hears the most.
    pub locale: Option<String>,
    /// A [`motioon_model::CAPTION_LOOKS`] id.
    pub look: &'static str,
    pub place: motioon_model::CaptionPlace,
    pub entrance: Option<motioon_model::EntranceKind>,
}
