//! Scenario tests: the real editor, driven like a user would drive it.
//!
//! Each test starts the editor on a copy of the test project with its window behind every
//! other window (`MOTIOON_DEBUG_BACKGROUND`: no focus, no cursor), sets it up with the
//! editor's own commands (`select`, `time`, …), sends it clicks, drags and keys through the
//! control file (`debug_control.rs`) and checks what ended up in
//! `project.json`. Targets are named (`layer-dblclick title`, `target-click pick-bold`), not
//! given as coordinates, so the tests don't depend on where things are drawn.
//!
//! They need a logged-in macOS session and open a window, so they are not part of the
//! default run:
//!
//!   cargo test --release -p motioon-editor --test scenarios -- --ignored --test-threads=1

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

struct Ui {
    child: Child,
    dir: PathBuf,
    ctl: PathBuf,
    batches: u64,
    /// Batches handled by the code window's own control file (`<ctl>.code`).
    code_batches: u64,
}

impl Ui {
    /// Starts the editor on a copy of the test project, changed by `setup`, with the `title`
    /// layer selected and the Inspector scrolled to its text section.
    fn open(setup: impl FnOnce(&mut Value), env: &[(&str, &str)]) -> Ui {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("motioon-ui-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("test.motioon");
        motioon_model::bundle::copy_project(
            &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon"),
            &dir,
        )
        .unwrap();
        let file = dir.join("project.json");
        let mut doc: Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        setup(&mut doc);
        std::fs::write(&file, serde_json::to_string_pretty(&doc).unwrap()).unwrap();

        Ui::launch(dir, root.join("control"), env)
    }

    /// Starts the editor on the project at `dir` and sets it up: `options` are environment
    /// variables (`MOTIOON_…`, `HOME`) and the editor's setup commands (`select`, `time`, …;
    /// see [`SETUP`]).
    fn launch(dir: PathBuf, ctl: PathBuf, options: &[(&str, &str)]) -> Ui {
        let child = Ui::start(&dir, &ctl, options);
        let mut ui = Ui {
            child,
            dir,
            ctl,
            batches: 0,
            code_batches: 0,
        };
        ui.wait_for_window();
        ui.set_up(options);
        ui
    }

    /// The editor's setup commands (`editor/debug.rs`), in the order they run, with what a
    /// test starts with unless it gives its own: the `title` layer selected, the playhead at
    /// 2.5 s and the Inspector scrolled to its text section. A command given an empty value
    /// is sent alone (`select`: nothing selected). The Inspector is scrolled after a
    /// transition is selected, which scrolls it to its top.
    const SETUP: [(&'static str, Option<&'static str>); 19] = [
        ("left-tab", None),
        ("enter", None),
        ("select", Some("title")),
        ("format", None),
        ("format-menu", None),
        ("time", Some("2.5")),
        ("right-tab", None),
        ("chat", None),
        ("ask", None),
        ("attach", None),
        ("import", None),
        ("segment", None),
        ("inspector-scroll", Some("520")),
        ("field", None),
        ("color-picker", None),
        ("export-formats", None),
        ("export", None),
        ("overlay", None),
        ("prompt", None),
    ];

    /// An environment variable rather than a setup command.
    fn is_env(name: &str) -> bool {
        name.starts_with(|c: char| c.is_ascii_uppercase())
    }

    /// A couple of frames (the layers are measured while drawing), then the setup commands
    /// in one batch; one the editor refused fails the test.
    fn set_up(&mut self, options: &[(&str, &str)]) {
        self.send("redraw");
        self.send("redraw");
        for (name, _) in options {
            assert!(
                Ui::is_env(name) || Ui::SETUP.iter().any(|(n, _)| n == name),
                "no setup command '{name}'"
            );
        }
        let lines: Vec<String> = Ui::SETUP
            .iter()
            .filter_map(|(name, default)| {
                let value = options
                    .iter()
                    .rev()
                    .find(|(n, _)| n == name)
                    .map(|(_, v)| *v)
                    .or(*default)?;
                Some(if value.is_empty() {
                    name.to_string()
                } else {
                    format!("{name} {value}")
                })
            })
            .collect();
        self.send(&lines.join("\n"));
        let errors = std::fs::read_to_string(format!("{}.errors", self.ctl.display()));
        assert!(
            errors.as_deref().unwrap_or("").is_empty(),
            "the editor refused its setup: {}",
            errors.unwrap_or_default()
        );
    }

    /// Starts the editor on the project at `dir`, driven through the control file, with the
    /// environment variables of `options`.
    fn start(dir: &std::path::Path, ctl: &std::path::Path, options: &[(&str, &str)]) -> Child {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_motioon-editor"));
        cmd.arg(dir)
            .env("MOTIOON_DEBUG_BACKGROUND", "1")
            // Otherwise the editor starts itself again (to hold its own privacy permissions)
            // and the window belongs to that second process, which `Drop` would not stop.
            .env("MOTIOON_RESPONSIBLE", "1")
            .env("MOTIOON_DEBUG_CONTROL", ctl)
            // Fixed pane sizes (Inspector width, timeline height), not the ones saved on
            // this machine.
            .env("MOTIOON_DEBUG_PANES", "360,260")
            // A home of its own, not this machine's: the preferences saved here (scrubbing,
            // panels, the magnet) are changed by the person using the editor and by other
            // tests, and a test must not depend on them. A test passes its own `HOME` to
            // start from other preferences.
            .env("HOME", Ui::home(dir))
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for (k, v) in options.iter().filter(|(k, _)| Ui::is_env(k)) {
            cmd.env(k, v);
        }
        cmd.spawn().expect("the editor starts")
    }

    /// The home a test's editor runs in: next to its project, with the left panel open and
    /// the first-run tips already seen.
    fn home(dir: &std::path::Path) -> PathBuf {
        let home = dir
            .parent()
            .expect("the project is in the test's folder")
            .join("home");
        let prefs = home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME);
        if !prefs.join("ui.json").exists() {
            std::fs::create_dir_all(&prefs).unwrap();
            std::fs::write(
                prefs.join("ui.json"),
                r#"{"left_open": true, "tips_done": true}"#,
            )
            .unwrap();
        }
        home
    }

    /// The control file is watched once the window is up.
    fn wait_for_window(&self) {
        let done = self.done_file();
        let started = Instant::now();
        while !done.exists() {
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "the editor did not open a window"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Quits the editor and opens the same project again, as it was left, set up as
    /// [`Ui::launch`] does.
    fn reopen(&mut self, options: &[(&str, &str)]) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(self.done_file());
        let _ = std::fs::remove_file(&self.ctl);
        self.batches = 0;
        // A code window of the last run is gone with it.
        let _ = std::fs::remove_file(format!("{}.code.done", self.ctl.display()));
        self.code_batches = 0;
        self.child = Ui::start(&self.dir, &self.ctl, options);
        self.wait_for_window();
        self.set_up(options);
    }

    fn done_file(&self) -> PathBuf {
        PathBuf::from(format!("{}.done", self.ctl.display()))
    }

    /// Sends one command and waits until the editor has handled it and drawn the frames
    /// after it (a selection opens its text box while drawing, and the box takes the keys of
    /// the next command). Waiting for a fixed time instead fails now and then on a busy
    /// machine.
    fn send(&mut self, command: &str) {
        self.write(command);
        self.write("redraw");
        self.write("redraw");
    }

    /// Sends one command to the open code window (and draws a frame after it), waiting
    /// until the window is there and has handled it.
    fn send_code(&mut self, command: &str) {
        let ctl = PathBuf::from(format!("{}.code", self.ctl.display()));
        let done = PathBuf::from(format!("{}.code.done", self.ctl.display()));
        for command in [command, "redraw", "redraw"] {
            let started = Instant::now();
            while !done.exists() {
                assert!(
                    started.elapsed() < Duration::from_secs(15),
                    "no code window"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            std::fs::write(&ctl, format!("{command}\n")).unwrap();
            loop {
                let handled = std::fs::read_to_string(&done)
                    .ok()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .unwrap_or(0);
                if handled > self.code_batches {
                    self.code_batches = handled;
                    break;
                }
                assert!(
                    started.elapsed() < Duration::from_secs(15),
                    "the code window did not handle: {command}"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    /// Sends a command that closes the code window: nothing will say it was handled.
    fn send_code_closing(&mut self, command: &str) {
        std::fs::write(
            format!("{}.code", self.ctl.display()),
            format!("{command}\n"),
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(500));
        self.send("redraw");
    }

    /// Writes one command and waits until the editor says it has handled it.
    fn write(&mut self, command: &str) {
        std::fs::write(&self.ctl, format!("{command}\n")).unwrap();
        let started = Instant::now();
        loop {
            let handled = std::fs::read_to_string(self.done_file())
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok())
                .unwrap_or(0);
            if handled > self.batches {
                self.batches = handled;
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(15),
                "the editor did not handle: {command}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Where a target is on screen: `x y w h`.
    fn bounds(&mut self, name: &str) -> [f64; 4] {
        self.try_bounds(name)
            .unwrap_or_else(|| panic!("nothing called {name} is on screen"))
    }

    /// Where a target of the code window is, if it is drawn there (it has a control file of
    /// its own: targets are found in the window they are drawn in).
    fn try_code_bounds(&mut self, name: &str) -> Option<[f64; 4]> {
        self.send_code(&format!("bounds {name}"));
        let text = std::fs::read_to_string(format!("{}.code.bounds", self.ctl.display())).ok()?;
        let v: Vec<f64> = text
            .split_whitespace()
            .filter_map(|n| n.parse().ok())
            .collect();
        v.try_into().ok()
    }

    /// Where a target is, if it has been drawn.
    fn try_bounds(&mut self, name: &str) -> Option<[f64; 4]> {
        self.write(&format!("bounds {name}"));
        let text = std::fs::read_to_string(format!("{}.bounds", self.ctl.display())).unwrap();
        let v: Vec<f64> = text
            .split_whitespace()
            .filter_map(|n| n.parse().ok())
            .collect();
        v.try_into().ok()
    }

    fn viewport(&mut self) -> [f64; 2] {
        self.write("viewport");
        let text = std::fs::read_to_string(format!("{}.viewport", self.ctl.display())).unwrap();
        let values: Vec<f64> = text
            .split_whitespace()
            .map(|v| v.parse().unwrap())
            .collect();
        values
            .try_into()
            .expect("the viewport has a width and height")
    }

    fn assert_compact_viewport(&mut self) {
        let actual = self.viewport();
        assert_eq!(
            actual[0], 960.0,
            "compact setup must use the requested width: {actual:?}"
        );
        // GPUI creates a full-size-content AppKit window from a content rectangle.
        // AppKit can report one extra point of height after that conversion.
        assert!(
            (620.0..=621.0).contains(&actual[1]),
            "compact setup must retain the requested height (at most one AppKit point): {actual:?}"
        );
    }

    fn project(&self) -> Value {
        serde_json::from_str(&std::fs::read_to_string(self.dir.join("project.json")).unwrap())
            .unwrap()
    }

    /// A layer of the main composition, as saved.
    fn layer(&self, id: &str) -> Value {
        let project = self.project();
        project["compositions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == project["main"])
            .and_then(|c| {
                c["layers"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|l| l["id"] == id)
            })
            .cloned()
            .unwrap_or(Value::Null)
    }
}

impl Drop for Ui {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(root) = self.dir.parent() {
            let _ = std::fs::remove_dir_all(root);
        }
    }
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn moving_the_anchor_keeps_the_layer_put_in_a_format_that_places_it_on_its_own() {
    // Scrolled so the anchor picker is in the inspector's visible part: a target drawn in the
    // part scrolled out of view has bounds, but a click there reaches nothing.
    let mut ui = Ui::open(|_| {}, &[("inspector-scroll", "300")]);
    let own = |ui: &Ui| {
        ui.project()["formats"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == "1x1")
            .and_then(|f| {
                f["overrides"]
                    .as_array()?
                    .iter()
                    .find(|o| o["layer"] == "title" && o["path"] == "transform.position")
                    .map(|o| o["value"].clone())
            })
            .unwrap()
    };
    let before = own(&ui);
    ui.send("time 1.5");
    ui.send("target-click anchor-0.5-1");
    assert_eq!(ui.layer("title")["transform"]["anchor"], json!([0.5, 1.0]));
    // The square format's own position moved down with it, as the main one did.
    let after = own(&ui);
    assert_eq!(after[0].as_f64(), before[0].as_f64(), "{before} → {after}");
    assert!(
        after[1].as_f64().unwrap() > before[1].as_f64().unwrap() + 10.0,
        "{before} → {after}"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_style_bar_styles_the_selected_text() {
    let mut ui = Ui::open(|_| {}, &[]);
    ui.send("layer-dblclick title");

    ui.send("target-click pick-bold");
    assert_eq!(
        ui.layer("title")["spans"],
        json!([{"match": "motioon", "weight": 800.0}])
    );
    ui.send("target-click pick-italic");
    assert_eq!(
        ui.layer("title")["spans"],
        json!([{"match": "motioon", "weight": 800.0, "italic": true}])
    );
    // Turning both off leaves no styled part behind.
    ui.send("target-click pick-bold");
    ui.send("target-click pick-italic");
    assert_eq!(ui.layer("title")["spans"], Value::Null);
    // The text itself was never touched.
    assert_eq!(ui.layer("title")["text"], "motioon");

    // A line under it and capitals, for this part only; off again leaves nothing.
    ui.send("target-click pick-underline");
    ui.send("target-click pick-caps");
    assert_eq!(
        ui.layer("title")["spans"],
        json!([{"match": "motioon", "decoration": "underline", "case": "upper"}])
    );
    assert_eq!(
        ui.layer("title")["text"],
        "motioon",
        "capitals are shown, not typed"
    );
    ui.send("target-click pick-underline");
    ui.send("target-click pick-caps");
    assert_eq!(ui.layer("title")["spans"], Value::Null);

    // The color button only opens the picker: nothing is colored until a color is picked.
    ui.send("target-click pick-color");
    assert_eq!(ui.layer("title")["spans"], Value::Null);
    // A pick in the square gives the selection a color of its own.
    ui.send("target-drag color-sv 0.9 0.1 0.3 0.6");
    let spans = ui.layer("title")["spans"].clone();
    assert_eq!(spans[0]["match"], "motioon", "{spans}");
    let color = spans[0]["color"].as_str().unwrap_or_default().to_string();
    assert!(color.starts_with('#') && color != "#ffffff", "{spans}");
    // Another pick changes that part, it does not add a second one.
    ui.send("target-drag color-sv 0.3 0.6 0.7 0.3");
    let spans = ui.layer("title")["spans"].clone();
    assert_eq!(spans.as_array().map(Vec::len), Some(1), "{spans}");
    assert_ne!(
        spans[0]["color"].as_str().unwrap_or_default(),
        color,
        "{spans}"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_part_selected_by_dragging_is_styled_from_the_inspector() {
    // "Styled parts" is under the typography rows (the case and the numbers among them).
    let mut ui = Ui::open(|_| {}, &[("inspector-scroll", "900")]);
    ui.send("layer-dblclick title");
    // Drag over the right end of the word: a few of its last letters.
    ui.send("layer-drag title 0.72 0.5 0.99 0.5");
    inspector_reveal(&mut ui, "span-add");
    ui.send("target-click span-add");

    let spans = ui.layer("title")["spans"].clone();
    let part = spans[0]["match"].as_str().unwrap_or_default().to_string();
    assert_eq!(spans.as_array().map(Vec::len), Some(1), "{spans}");
    assert!(
        !part.is_empty() && part.len() < "motioon".len() && "motioon".ends_with(&part),
        "the end of the word is styled: {spans}"
    );
    assert!(spans[0]["color"].is_string(), "{spans}");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn committing_an_easing_returns_undo_to_the_document() {
    let mut ui = Ui::open(
        |_| {},
        &[
            ("segment", "title transform.scale 0"),
            ("inspector-scroll", "260"),
        ],
    );
    // Compare the model value: saving may write whole numbers as 1.0 instead of 1.
    let scale = |ui: &Ui| {
        serde_json::from_value::<motioon_model::Property<motioon_model::Vec2>>(
            ui.layer("title")["transform"]["scale"].clone(),
        )
        .unwrap()
    };
    let before = scale(&ui);
    ui.send("target-click ease-input");
    ui.send("key cmd-a");
    ui.send("type 0.8");
    ui.send("key enter");
    let changed = scale(&ui);
    assert_ne!(changed, before, "the spring bounce was committed");
    ui.send("key cmd-z");
    assert_eq!(scale(&ui), before);
    ui.send("key cmd-shift-z");
    assert_eq!(scale(&ui), changed);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn keyframes_are_added_and_removed_in_the_value_graph() {
    let mut ui = Ui::open(
        |_| {},
        &[
            ("time", "0.6"),
            ("segment", "title transform.scale 0"),
            ("inspector-scroll", "260"),
        ],
    );
    let keys = |ui: &Ui| {
        ui.layer("title")["transform"]["scale"]["keyframes"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    };
    assert_eq!(keys(&ui).len(), 2);

    // A double click on the curve adds a keyframe there, with the value the curve has.
    ui.send("target-dblclick value-graph 0.5 0.5");
    let added = keys(&ui);
    assert_eq!(added.len(), 3, "{added:?}");
    let value = added[1]["v"][0].as_f64().unwrap();
    assert!((0.8..=1.1).contains(&value), "on the curve: {value}");

    // Dragging the first keyframe up raises its value; x and y of the scale move together.
    let before = added[0]["v"][0].as_f64().unwrap();
    ui.send("target-drag value-graph 0.025 0.9 0.025 0.6");
    let moved = keys(&ui);
    let (x, y) = (
        moved[0]["v"][0].as_f64().unwrap(),
        moved[0]["v"][1].as_f64().unwrap(),
    );
    assert!(x > before, "{before} → {x}");
    assert_eq!(x, y);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_saved_script_runs_again_from_the_left_panel() {
    let code = r##"
        return params.heights.map((h, i) => ({
            id: `bar-${i}`, name: `Bar ${i + 1}`, kind: "shape",
            shape: {type: "rect", size: [params.wide ? 200 : 100, h]}, fill: "#ffffff",
            transform: {position: [200 + i * 220, 700], anchor: [0.5, 1]},
        }));
    "##;
    let mut ui = Ui::open(
        |doc| {
            doc["generators"] = json!([{
                "id": "bars", "code": code,
                "params": {"heights": [120, 240], "wide": false}, "layers": []
            }]);
        },
        &[],
    );
    assert_eq!(ui.layer("bar-0"), Value::Null);

    left_reveal(&mut ui, "script-run:bars");

    ui.send("target-click script-run:bars");
    assert_eq!(ui.layer("bar-0")["shape"]["size"], json!([100.0, 120.0]));
    assert_eq!(ui.layer("bar-1")["shape"]["size"], json!([100.0, 240.0]));
    assert_eq!(
        ui.project()["generators"][0]["layers"],
        json!(["bar-0", "bar-1"])
    );

    // Closed, a script is one line; opened, each parameter has a row of its own.
    // A list is typed with commas...
    left_reveal(&mut ui, "script-toggle:bars");
    ui.send("target-click script-toggle:bars 0.3 0.5");
    left_reveal(&mut ui, "script-param:bars:heights");
    ui.send("target-click script-param:bars:heights");
    ui.send("type 50, 60, 70");
    ui.send("key enter");
    assert_eq!(
        ui.project()["generators"][0]["params"]["heights"],
        json!([50, 60, 70])
    );
    assert_eq!(ui.layer("bar-2")["shape"]["size"], json!([100.0, 70.0]));
    // ...and a yes / no is a switch.
    left_reveal(&mut ui, "script-param:bars:wide");
    ui.send("target-click script-param:bars:wide");
    assert_eq!(ui.project()["generators"][0]["params"]["wide"], json!(true));
    assert_eq!(ui.layer("bar-0")["shape"]["size"], json!([200.0, 50.0]));
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_script_color_is_picked_or_bound_to_a_brand_color() {
    let code = r##"
        return [{
            id: "swatch", kind: "shape", shape: {type: "rect", size: [200, 200]},
            fill: params.color.startsWith("#") ? params.color : {var: params.color},
            transform: {position: [540, 700]},
        }];
    "##;
    let mut ui = Ui::open(
        |doc| {
            doc["generators"] = json!([{
                "id": "tile", "code": code, "params": {"color": "#ff0000"}, "layers": []
            }]);
        },
        &[],
    );
    let color = |ui: &Ui| ui.project()["generators"][0]["params"]["color"].clone();
    left_reveal(&mut ui, "script-toggle:tile");
    ui.send("target-click script-toggle:tile 0.3 0.5");

    // The swatch opens the color picker; dragging in it changes the parameter, and the
    // script runs again when the drag is over.
    left_reveal(&mut ui, "script-param:tile:color");
    ui.send("target-click script-param:tile:color 0.1 0.5");
    ui.send("redraw");
    ui.send("target-drag color-sv 0.9 0.1 0.3 0.6");
    ui.send("redraw");
    let picked = color(&ui);
    assert!(picked.is_string() && picked != "#ff0000", "{picked}");
    assert_eq!(ui.layer("swatch")["fills"][0]["color"], picked);

    // The project's colors are one click away: the parameter then names the brand color.
    // (A click elsewhere closes the picker, which sits over the palette.)
    ui.send("layer-click card");
    left_reveal(&mut ui, "script-color:tile:color:brand.primary");
    ui.send("target-click script-color:tile:color:brand.primary");
    assert_eq!(color(&ui), "brand.primary");
    assert_eq!(
        ui.layer("swatch")["fills"][0]["color"],
        json!({"var": "brand.primary"})
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_script_is_saved_only_if_its_new_code_runs() {
    let mut ui = Ui::open(
        |doc| {
            doc["generators"] = json!([{
                "id": "bars", "code": "return [{id: 'a', kind: 'null'}];",
                "params": {}, "layers": []
            }]);
        },
        &[],
    );
    let code = |ui: &Ui| ui.project()["generators"][0]["code"].clone();
    left_reveal(&mut ui, "script-toggle:bars");
    ui.send("target-click script-toggle:bars 0.3 0.5");
    // The pencil opens the code in a window of its own.
    left_reveal(&mut ui, "script-edit:bars");
    ui.send("target-click script-edit:bars");

    // Code that does not run is not kept: the error stays in the window.
    ui.send_code("key cmd-a");
    ui.send_code("type return [");
    ui.send_code("key cmd-s");
    assert_eq!(code(&ui), "return [{id: 'a', kind: 'null'}];");
    assert!(ui.try_code_bounds("code-error").is_some(), "no error shown");

    // Code that runs is, and its layers are there.
    ui.send_code("key cmd-a");
    ui.send_code("type return [];");
    ui.send_code("key cmd-s");
    assert_eq!(code(&ui), "return [];");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_code_window_opens_at_the_top_and_asks_before_closing_unsaved_code() {
    // "Save" is the answer to the question on closing (the sheet can't be shown here).
    let mut ui = Ui::open(
        |doc| {
            doc["generators"] = json!([{
                "id": "bars", "code": "return [];", "params": {}, "layers": []
            }]);
        },
        &[("MOTIOON_DEBUG_PROMPT_ANSWER", "0")],
    );
    let code = |ui: &Ui| ui.project()["generators"][0]["code"].clone();
    left_reveal(&mut ui, "script-toggle:bars");
    ui.send("target-click script-toggle:bars 0.3 0.5");
    left_reveal(&mut ui, "script-edit:bars");
    ui.send("target-click script-edit:bars");
    // What is typed first lands on the first line.
    ui.send_code("type // top");
    ui.send_code("key enter");
    // ⌘W with the change not saved: saved (it runs), then closed.
    ui.send_code_closing("key cmd-w");
    assert_eq!(code(&ui), "// top\nreturn [];");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_caption_look_and_position_are_picked_in_the_captions_tab() {
    let home = TestHome::new("captions-tab", r#"{"left_open": true}"#);
    let (k, v) = home.env();
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    comp["layers"].as_array_mut().unwrap().push(json!({
                        "id": "cc", "kind": "captions", "duration": "2s",
                        "words": [{"text": "hello", "t": "0s", "d": "0.5s"}]
                    }));
                }
            }
        },
        &[("left-tab", "captions"), ("select", ""), (k, v.as_str())],
    );
    // A look: the captions layer there is takes it at once. (The looks are in a closed
    // section that names the one in use: opened, then scrolled to.)
    left_reveal(&mut ui, "captions-look");
    ui.send("target-click captions-look");
    left_reveal(&mut ui, "caption-look:box");
    ui.send("target-click caption-look:box");
    let cc = ui.layer("cc");
    assert_eq!(
        (&cc["style"], &cc["font"]["family"]),
        (&json!("box"), &json!("Avenir Next")),
        "{cc}"
    );
    // And the position (back up to it).
    ui.send("wheel 150 300 20");
    ui.send("target-click captions-place:top");
    assert_eq!(ui.layer("cc")["layout"]["v"], "top", "{}", ui.layer("cc"));
    // Each is one undo step.
    ui.send("target-click tl-ruler 0.1 0.5");
    ui.send("key cmd-z");
    assert_ne!(ui.layer("cc")["layout"]["v"], "top");
    assert_eq!(ui.layer("cc")["font"]["family"], "Avenir Next");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_voiceover_is_spoken_from_the_captions_tab() {
    let home = TestHome::new("voiceover", r#"{"left_open": true}"#);
    let (k, v) = home.env();
    // Spoken on this Mac whatever ElevenLabs key the machine has.
    let mut ui = Ui::open(
        |_| {},
        &[
            ("left-tab", "captions"),
            (k, v.as_str()),
            ("ELEVENLABS_API_KEY", ""),
        ],
    );
    // In a closed section of its own.
    open_voiceover(&mut ui);
    left_reveal(&mut ui, "voiceover-text");
    ui.send("target-click voiceover-text");
    ui.send("type Fresh bread every morning.");
    left_reveal(&mut ui, "voiceover-speak");
    ui.send("target-click voiceover-speak");
    let started = Instant::now();
    let voice = loop {
        let main = ui.project();
        let found = main["compositions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == main["main"])
            .and_then(|c| {
                c["layers"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|l| l["name"] == "Voiceover")
            })
            .cloned();
        if let Some(layer) = found {
            break layer;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "no voiceover layer"
        );
        std::thread::sleep(Duration::from_millis(200));
        // A background window does not redraw by itself: drawing picks the finished job up.
        ui.send("frames 1");
    };
    assert_eq!(voice["kind"], "audio", "{voice}");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn without_elevenlabs_connected_the_voiceover_sends_to_integrations() {
    let home = TestHome::new("voiceover-integrations", r#"{"left_open": true}"#);
    let (k, v) = home.env();
    // Not connected (a home of its own has no integrations), and no key in the environment.
    let mut ui = Ui::open(
        |_| {},
        &[
            ("left-tab", "captions"),
            (k, v.as_str()),
            ("ELEVENLABS_API_KEY", ""),
        ],
    );
    open_voiceover(&mut ui);
    assert!(
        ui.try_bounds("voiceover-integrations").is_none(),
        "not connected, the section starts on this Mac's voices"
    );
    left_reveal(&mut ui, "voiceover-engine:elevenlabs");
    ui.send("target-click voiceover-engine:elevenlabs");
    ui.send("frames 2");
    assert!(
        ui.try_bounds("voiceover-integrations").is_some(),
        "no way to the Integrations page"
    );
    assert!(
        ui.try_bounds("voiceover-voice").is_none(),
        "a voice to choose with ElevenLabs not connected"
    );
    // The app's integrations are one press away at the top right as well.
    assert!(ui.try_bounds("integrations-button").is_some());
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_pauses_of_a_voice_are_cut_from_the_inspector() {
    let home = TestHome::new("cut-pauses", r#"{"left_open": true}"#);
    let (k, v) = home.env();
    // Long enough for the whole voice wherever the playhead is.
    let longer = |doc: &mut Value| {
        let main = doc["main"].clone();
        for comp in doc["compositions"].as_array_mut().unwrap() {
            if comp["id"] == main {
                comp["duration"] = json!("12s");
            }
        }
    };
    let mut ui = Ui::open(
        longer,
        &[
            ("left-tab", "captions"),
            (k, v.as_str()),
            ("ELEVENLABS_API_KEY", ""),
        ],
    );
    let length = |ui: &Ui| -> f64 {
        let doc = ui.project();
        let comp = doc["compositions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == doc["main"])
            .unwrap()
            .clone();
        comp["duration"]
            .as_str()
            .unwrap()
            .trim_end_matches('s')
            .parse()
            .unwrap()
    };
    // A voice with a long pause in it, from the voiceover box (in its own closed section).
    open_voiceover(&mut ui);
    left_reveal(&mut ui, "voiceover-text");
    ui.send("target-click voiceover-text");
    ui.send("type Fresh bread. [[slnc 1500]] Every morning.");
    left_reveal(&mut ui, "voiceover-speak");
    ui.send("target-click voiceover-speak");
    let started = Instant::now();
    while ui.layer("voiceover").is_null() {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "no voiceover layer"
        );
        std::thread::sleep(Duration::from_millis(200));
        ui.send("frames 1");
    }
    let before = length(&ui);
    // Opened again with it selected: the Inspector shows its buttons.
    ui.reopen(&[("select", "voiceover")]);
    open_inspector_tools(&mut ui);
    inspector_reveal(&mut ui, "cut-pauses");
    ui.send("target-click cut-pauses");
    let started = Instant::now();
    while length(&ui) == before {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "nothing was cut"
        );
        std::thread::sleep(Duration::from_millis(200));
        ui.send("frames 1");
    }
    let taken = before - length(&ui);
    assert!(taken > 0.9 && taken < 1.6, "{taken}s cut");
    // One undo step brings it all back.
    ui.send("key cmd-z");
    assert_eq!(length(&ui), before);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_layer_follows_the_subject_of_a_video_from_its_menu() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    let layers = comp["layers"].as_array_mut().unwrap();
                    layers.insert(
                        0,
                        json!({"id": "clip-a", "kind": "video", "asset": "clip",
                        "transform": {"position": [540, 960], "scale": [2, 2]}}),
                    );
                }
            }
        },
        &[],
    );
    ui.send("target-rclick row:cta 0.1 0.5");
    ui.send("target-click layer-menu-follow");
    let started = Instant::now();
    while ui.layer("cta")["transform"]["position"]["keyframes"].is_null() {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the button does not follow anything"
        );
        std::thread::sleep(Duration::from_millis(200));
        ui.send("frames 1");
    }
    let keys = ui.layer("cta")["transform"]["position"]["keyframes"]
        .as_array()
        .unwrap()
        .len();
    assert!(keys >= 2, "{keys} keyframes");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_video_is_slowed_down_and_ramped_in_the_inspector() {
    let mut ui = Ui::open(
        |doc| {
            // A clip with sound: keeping its pitch is a choice of its sound.
            for asset in doc["assets"].as_array_mut().unwrap() {
                if asset["id"] == "clip" {
                    asset["has_audio"] = json!(true);
                }
            }
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    comp["layers"].as_array_mut().unwrap().push(json!({
                        "id": "clip-a", "kind": "video", "asset": "clip", "duration": "1.5s"
                    }));
                }
            }
        },
        &[("select", "clip-a")],
    );
    // Half speed: the same part of the clip takes twice as long.
    inspector_reveal(&mut ui, "speed:0.5");
    ui.send("target-click speed:0.5");
    let clip = ui.layer("clip-a");
    assert_eq!(
        (&clip["speed"], &clip["duration"]),
        (&json!(0.5), &json!("3s")),
        "{clip}"
    );
    // A ramp: keyframes, and a length that plays the same part again.
    ui.send("target-click speed:ramp");
    let clip = ui.layer("clip-a");
    assert!(
        clip["speed"]["keyframes"]
            .as_array()
            .is_some_and(|k| k.len() == 4),
        "{clip}"
    );
    // At another speed, the pitch can be kept.
    inspector_reveal(&mut ui, "keep-pitch");
    ui.send("target-click keep-pitch");
    assert_eq!(ui.layer("clip-a")["keep_pitch"], json!(true));
    ui.send("key cmd-z");
    // Each is one undo step.
    ui.send("key cmd-z");
    assert_eq!(ui.layer("clip-a")["speed"], json!(0.5));
    ui.send("key cmd-z");
    assert!(ui.layer("clip-a")["speed"].is_null(), "back to 1×");
    assert_eq!(ui.layer("clip-a")["duration"], "1.5s");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn motion_blur_is_turned_on_and_off_in_the_inspector() {
    let mut ui = Ui::open(|_| {}, &[("select", "cta")]);
    // A check in the Layer section.
    inspector_reveal(&mut ui, "motion-blur");
    ui.send("target-click motion-blur");
    assert_eq!(
        ui.layer("cta")["motion_blur"]["angle"],
        json!(180.0),
        "{}",
        ui.layer("cta")
    );
    // Once on: how long the smear is and how smooth.
    inspector_reveal(&mut ui, "motion-blur-angle:360");
    ui.send("target-click motion-blur-angle:360");
    inspector_reveal(&mut ui, "motion-blur-samples:24");
    ui.send("target-click motion-blur-samples:24");
    let mb = ui.layer("cta")["motion_blur"].clone();
    assert_eq!(
        (&mb["angle"], &mb["samples"]),
        (&json!(360.0), &json!(24)),
        "{mb}"
    );
    inspector_reveal(&mut ui, "motion-blur");
    ui.send("target-click motion-blur");
    assert!(ui.layer("cta")["motion_blur"].is_null());
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_transition_is_put_on_given_a_kind_and_a_length_and_taken_off_in_the_inspector() {
    let mut ui = Ui::open(|_| {}, &[("select", "cta")]);
    // The Transitions section sits under Timing; its In menu starts at None.
    inspector_reveal(&mut ui, "transition-in-kind");
    ui.send("target-click transition-in-kind");
    ui.send("target-click transition-in-fade");
    assert_eq!(
        ui.layer("cta")["transition_in"],
        json!({"kind": "fade", "duration": "0.5s"}),
        "{}",
        ui.layer("cta")
    );
    ui.send("target-click transition-in-kind");
    ui.send("target-click transition-in-slide_up");
    inspector_reveal(&mut ui, "transition-in-length:0.8");
    ui.send("target-click transition-in-length:0.8");
    assert_eq!(
        ui.layer("cta")["transition_in"],
        json!({"kind": "slide_up", "duration": "0.8s"})
    );
    ui.send("key cmd-z");
    assert_eq!(ui.layer("cta")["transition_in"]["duration"], "0.5s");
    inspector_reveal(&mut ui, "transition-in-kind");
    ui.send("target-click transition-in-kind");
    ui.send("target-click transition-in-none");
    assert!(ui.layer("cta")["transition_in"].is_null());
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_layer_s_duration_is_typed_in_timing_and_runs_to_the_end_without_one() {
    let mut ui = Ui::open(|_| {}, &[("select", "cta")]);
    inspector_reveal(&mut ui, "field-value-duration-None");
    ui.send("target-click field-value-duration-None");
    ui.send("type 1.5");
    ui.send("key enter");
    assert_eq!(ui.layer("cta")["duration"], json!("1.5s"));
    ui.send("key cmd-z");
    assert!(ui.layer("cta")["duration"].is_null());
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_brand_type_size_is_set_in_definitions_and_a_text_bound_to_it_and_unbound() {
    let mut ui = Ui::open(|_| {}, &[("left-tab", "definitions"), ("select", "title")]);
    left_reveal(&mut ui, r#"inline-FontSize("heading")"#);
    ui.send(r#"target-click inline-FontSize("heading")"#);
    ui.send("type 110");
    ui.send("key enter");
    let heading = ui.project()["brand"]["fonts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "heading")
        .cloned()
        .unwrap();
    assert_eq!(heading["size"], json!(110.0), "{heading}");
    // The title's size picks it from the brand's type sizes.
    ui.send("target-click bind-title-size");
    ui.send("target-click var-item-brand.heading.size");
    assert_eq!(
        ui.layer("title")["size"],
        json!({"var": "brand.heading.size"})
    );
    // Unbound, it keeps the size it showed.
    ui.send("target-click detach-title-size");
    assert_eq!(ui.layer("title")["size"], json!(110.0));
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn what_is_off_brand_is_listed_in_definitions_and_bound_in_one_step() {
    let mut ui = Ui::open(|_| {}, &[("left-tab", "definitions")]);
    // The fixture's button is the brand's violet written out, its titles in its family.
    // Its header says how many and binds them all, the list closed under it.
    left_reveal(&mut ui, "brand-bind");
    ui.send("target-click brand-bind");
    assert_eq!(
        ui.layer("cta")["fills"][0]["color"],
        json!({"var": "brand.violet"}),
        "{}",
        ui.layer("cta")
    );
    assert_eq!(ui.layer("subtitle")["font"]["brand"], json!("body"));
    ui.send("key cmd-z");
    assert_eq!(ui.layer("cta")["fills"][0]["color"], json!("#8b5cf6"));
    assert!(ui.layer("subtitle")["font"]["brand"].is_null());
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_transition_is_put_at_a_cut_from_the_layer_menu_as_the_agent_s_op_does() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    let layers = comp["layers"].as_array_mut().unwrap();
                    for (id, start) in [("one", "0s"), ("two", "2s")] {
                        layers.push(json!({"id": id, "kind": "shape",
                            "shape": {"type": "rect", "size": [400, 400]},
                            "transform": {"position": [540, 960]},
                            "start": start, "duration": "2s"}));
                    }
                }
            }
        },
        &[("select", "two")],
    );
    ui.send("target-rclick row:two 0.1 0.5");
    ui.send("target-click layer-menu-transition-start");
    // The cut at 2 s: "two" fades in over "one", which runs on under it.
    assert_eq!(
        ui.layer("two")["transition_in"],
        json!({"kind": "fade", "duration": "0.5s"})
    );
    assert_eq!(ui.layer("one")["duration"], json!("2.5s"));
    ui.send("key cmd-z");
    assert!(ui.layer("two")["transition_in"].is_null());
    assert_eq!(ui.layer("one")["duration"], json!("2s"));
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn caption_words_are_given_an_entrance_in_the_captions_tab() {
    let home = TestHome::new("captions-entrance", r#"{"left_open": true}"#);
    let (k, v) = home.env();
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    comp["layers"].as_array_mut().unwrap().push(json!({
                        "id": "cc", "kind": "captions", "duration": "2s",
                        "words": [{"text": "hello", "t": "0s", "d": "0.5s"}]
                    }));
                }
            }
        },
        &[("left-tab", "captions"), ("select", ""), (k, v.as_str())],
    );
    ui.send("target-click captions-entrance:rise");
    assert_eq!(
        ui.layer("cc")["entrance"]["kind"],
        "rise",
        "{}",
        ui.layer("cc")
    );
    ui.send("target-click captions-entrance:off");
    assert!(ui.layer("cc")["entrance"].is_null());
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_precomp_shows_what_is_inside_and_is_looped_and_slowed() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    comp["layers"].as_array_mut().unwrap().push(json!({
                        "id": "tag", "kind": "precomp", "comp": "shapes", "duration": "4s"
                    }));
                }
            }
        },
        &[("select", "tag")],
    );
    // Its bar holds the layers inside it.
    assert!(
        ui.try_bounds("precomp-strip:tag").is_some(),
        "no contents in the bar"
    );
    inspector_reveal(&mut ui, "precomp-loop");
    ui.send("target-click precomp-loop");
    assert_eq!(ui.layer("tag")["loop"], json!(true), "{}", ui.layer("tag"));
    inspector_reveal(&mut ui, "speed:0.5");
    ui.send("target-click speed:0.5");
    let tag = ui.layer("tag");
    assert_eq!(
        (&tag["speed"], &tag["duration"]),
        (&json!(0.5), &json!("8s")),
        "{tag}"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_library_component_from_elements_goes_into_the_composition_as_a_copy() {
    let home = TestHome::new("components", r#"{"left_open": true}"#);
    let (k, v) = home.env();
    let mut ui = Ui::open(|_| {}, &[("left-tab", "elements"), (k, v.as_str())]);
    // The gallery is below the shapes and the generators.
    left_reveal(&mut ui, "component:quote");
    ui.send("target-click component:quote");
    assert_eq!(
        ui.layer("quote")["kind"],
        "precomp",
        "the component is in as a precomp"
    );
    assert!(
        ui.project()["compositions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == "quote")
    );
    assert!(
        ui.project()["variables"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["id"] == "author")
    );
    // One undo step takes it all out.
    ui.send("key cmd-z");
    assert!(ui.layer("quote").is_null());
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_workspace_component_from_elements_goes_in_live() {
    // A project in a workspace with a component of its own, "end-card".
    let root = std::env::temp_dir().join(format!("motioon-use-component-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let space = root.join("Acme.motioonspace");
    let dir = space.join("projects/test.motioon");
    motioon_model::bundle::copy_project(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon"),
        &dir,
    )
    .unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version": 1, "name": "Acme"}"#,
    )
    .unwrap();
    std::fs::create_dir_all(space.join("components")).unwrap();
    std::fs::write(
        space.join("components/end-card.json"),
        motioon_model::library::component("sale").unwrap().json(),
    )
    .unwrap();
    let mut ui = Ui::launch(dir, root.join("control"), &[("left-tab", "elements")]);
    left_reveal(&mut ui, "component:end-card");
    ui.send("target-click component:end-card");
    assert_eq!(
        ui.layer("end-card")["kind"],
        "precomp",
        "it is in as a precomp"
    );
    let linked = ui.project()["compositions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "end-card")
        .map(|c| c["component"].clone());
    assert_eq!(
        linked,
        Some(json!("end-card")),
        "the composition follows the workspace's component"
    );
    ui.send("key cmd-z");
    assert!(ui.layer("end-card").is_null(), "one undo step takes it out");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_layer_pulses_on_the_saved_beats_from_its_menu() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    comp["layers"].as_array_mut().unwrap().insert(0, json!({
                        "id": "music", "kind": "audio", "asset": "beat", "beats": [0.5, 1.0, 1.5, 2.0]
                    }));
                }
            }
        },
        &[],
    );
    ui.send("target-rclick row:card 0.1 0.5");
    ui.send("target-click layer-menu-beat");
    let scale = &ui.layer("card")["transform"]["scale"]["keyframes"];
    assert!(
        scale.as_array().is_some_and(|k| k.len() > 4),
        "{}",
        ui.layer("card")
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn caption_words_are_given_an_entrance_in_the_inspector() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    comp["layers"].as_array_mut().unwrap().push(json!({
                        "id": "cc", "kind": "captions", "duration": "2s",
                        "words": [{"text": "hello", "t": "0s", "d": "0.5s"}]
                    }));
                }
            }
        },
        &[("select", "cc"), ("inspector-scroll", "800")],
    );
    ui.send("target-click cap-entrance:pop");
    assert_eq!(
        ui.layer("cc")["entrance"]["kind"],
        "pop",
        "{}",
        ui.layer("cc")
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_text_animator_starts_in_a_color_set_in_the_inspector() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    comp["layers"].as_array_mut().unwrap().push(json!({
                        "id": "wave", "kind": "text", "text": "Hello", "size": 90,
                        "animators": [{"unit": "char", "stagger": "0.05s", "duration": "0.5s",
                                       "from": {"opacity": 0, "blur": 12}}]
                    }));
                }
            }
        },
        &[("select", "wave"), ("inspector-scroll", "2000")],
    );
    ui.send("target-click ta-color-0");
    let from = ui.layer("wave")["animators"][0]["from"].clone();
    assert_eq!(
        (&from["color"], &from["blur"]),
        (&json!("#ffd60a"), &json!(12.0)),
        "{from}"
    );
    ui.send("target-click ta-color-0");
    assert!(ui.layer("wave")["animators"][0]["from"]["color"].is_null());
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_subject_of_a_video_is_lifted_from_the_inspector() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    comp["layers"].as_array_mut().unwrap().push(json!({
                        "id": "clip-a", "kind": "video", "asset": "clip", "duration": "2s"
                    }));
                }
            }
        },
        &[("select", "clip-a")],
    );
    open_inspector_tools(&mut ui);
    inspector_reveal(&mut ui, "lift");
    ui.send("target-click lift");
    let started = Instant::now();
    while ui.layer("clip-a-subject").is_null() {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "nothing was lifted"
        );
        std::thread::sleep(Duration::from_millis(300));
        ui.send("frames 1");
    }
    assert_eq!(ui.layer("clip-a-subject-matte")["mask"], "luminance");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_video_is_fitted_whole_over_a_blurred_copy_from_the_inspector() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    comp["layers"].as_array_mut().unwrap().push(json!({
                        "id": "clip-a", "kind": "video", "asset": "clip", "duration": "2s"
                    }));
                }
            }
        },
        &[("select", "clip-a"), ("format", "1x1")],
    );
    open_inspector_tools(&mut ui);
    inspector_reveal(&mut ui, "fit-blur");
    ui.send("target-click fit-blur");
    let started = Instant::now();
    while ui.layer("clip-a-backdrop").is_null() {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "no blurred copy was made"
        );
        std::thread::sleep(Duration::from_millis(200));
        ui.send("frames 1");
    }
    let backdrop = ui.layer("clip-a-backdrop");
    assert_eq!(
        backdrop["hidden"],
        json!(true),
        "hidden but in the square format"
    );
    assert_eq!(backdrop["effects"][0]["type"], json!("blur"));
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_fade_s_easing_shows_only_once_there_is_a_fade() {
    let mut ui = Ui::open(with_music, &[("select", "music")]);
    inspector_reveal(&mut ui, "field-value-fade_in-None");
    assert!(
        ui.try_bounds("fade-ease:fade_in").is_none(),
        "no fade, no easing"
    );
    ui.send("target-click field-value-fade_in-None");
    ui.send("type 0.5");
    ui.send("key enter");
    assert_eq!(ui.layer("music")["fade_in"], json!("0.5s"));
    inspector_reveal(&mut ui, "fade-ease:fade_in");
    assert!(
        ui.try_bounds("fade-ease:fade_out").is_none(),
        "only the fade that is set"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_sound_is_made_deeper_from_the_inspector() {
    let mut ui = Ui::open(with_music, &[("select", "music")]);
    // Scrolled until the pitch row is in the inspector's visible part.
    for scroll in [0, 200, 400, 600, 800] {
        ui.send(&format!("inspector-scroll {scroll}"));
        let [_, y, _, h] = ui.try_bounds("pitch:-3").unwrap_or([0.0, -1.0, 0.0, 0.0]);
        if y >= 0.0 && y + h < ui.viewport()[1] * 0.6 {
            break;
        }
    }
    ui.send("target-click pitch:-3");
    assert_eq!(ui.layer("music")["pitch"], json!(-3.0));
}

/// The test project with a music layer in its main composition.
fn with_music(doc: &mut Value) {
    let main = doc["main"].clone();
    for comp in doc["compositions"].as_array_mut().unwrap() {
        if comp["id"] == main {
            comp["layers"].as_array_mut().unwrap().push(json!({
                "id": "music", "kind": "audio", "asset": "beat", "duration": "4s", "volume": 0.5
            }));
        }
    }
}

/// The music layer's volume as saved (1, full volume, when it is not written).
fn music_volume(ui: &Ui) -> f64 {
    ui.layer("music")["volume"].as_f64().unwrap_or(1.0)
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_volume_drag_is_one_undo_step_on_whole_percents_and_finds_full_volume() {
    let mut ui = Ui::open(
        with_music,
        &[("select", "music"), ("inspector-scroll", "0")],
    );
    // From 50% (a tenth along the 0–500% track) to three fifths along: 300%.
    ui.send("target-drag volume-slider 0.1 0.5 0.6 0.5");
    let loud = music_volume(&ui);
    assert!((loud - 3.0).abs() <= 0.03, "{loud}");
    assert!(
        (loud * 100.0 - (loud * 100.0).round()).abs() < 1e-6,
        "not a whole percent: {loud}"
    );
    // Near 100% the slider holds on it, so the original level can be found again.
    ui.send("target-drag volume-slider 0.6 0.5 0.215 0.5");
    assert_eq!(music_volume(&ui), 1.0);
    // Each drag was one step back, however many values it went through.
    ui.send("key cmd-z");
    assert_eq!(music_volume(&ui), loud);
    ui.send("key cmd-z");
    assert_eq!(music_volume(&ui), 0.5);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_volume_drag_on_an_animated_sound_keys_the_playhead() {
    let mut ui = Ui::open(
        |doc| {
            with_music(doc);
            let main = doc["main"].clone();
            let comp = doc["compositions"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|c| c["id"] == main)
                .unwrap();
            let music = comp["layers"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|l| l["id"] == "music")
                .unwrap();
            music["volume"] = json!({"keyframes": [{"t": "0s", "v": 0.5}, {"t": "4s", "v": 0.5}]});
        },
        &[("select", "music"), ("inspector-scroll", "0")],
    );
    let keys = |ui: &Ui| {
        ui.layer("music")["volume"]["keyframes"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    };
    ui.send("target-drag volume-slider 0.1 0.5 0.4 0.5");
    let after = keys(&ui);
    assert_eq!(after.len(), 3, "{after:?}");
    assert!(
        after
            .iter()
            .any(|k| k["v"].as_f64().is_some_and(|v| (v - 2.0).abs() <= 0.03)),
        "no key at 200%: {after:?}"
    );
    ui.send("key cmd-z");
    assert_eq!(keys(&ui).len(), 2);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_inspector_shows_a_scroll_bar_that_a_click_scrolls() {
    // A text's Inspector, much taller than the panel.
    let mut ui = Ui::open(|_| {}, &[("select", "title"), ("inspector-scroll", "0")]);
    // Scrolled a little: the bar shows at the panel's right edge.
    ui.send("target-wheel layer-inspector-scroll -2");
    let top = ui.bounds("font-family")[1];
    // A click low on the bar scrolls the panel down there.
    let [x, y, w, h] = ui.bounds("layer-inspector-scroll");
    ui.send(&format!("click {} {}", x + w - 5.0, y + h * 0.95));
    let after = ui
        .try_bounds("font-family")
        .map_or(f64::NEG_INFINITY, |b| b[1]);
    assert!(
        after < top - 100.0,
        "the panel did not scroll: {top} -> {after}"
    );
}

/// Where the main composition's first marker is, as a part of its duration (-1 for none).
fn first_marker_fraction(ui: &Ui) -> f64 {
    let project = ui.project();
    let comp = project["compositions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == project["main"])
        .unwrap()
        .clone();
    let secs = |v: &Value| -> f64 {
        v.as_str()
            .and_then(|s| s.trim_end_matches('s').parse().ok())
            .unwrap_or(-1.0)
    };
    let at = comp["markers"]
        .as_array()
        .and_then(|m| m.first())
        .map(|m| secs(&m["time"]));
    at.unwrap_or(-1.0) / secs(&comp["duration"])
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_menu_command_without_a_cmd_key_runs_from_the_command_palette() {
    // Add / Remove Marker is in the menu bar through its twin (its key, M, has no ⌘).
    let mut ui = Ui::open(|_| {}, &[("select", "")]);
    assert!(first_marker_fraction(&ui) < 0.0, "no marker");
    ui.send("key cmd-k");
    ui.send("type Add / Remove Marker");
    ui.send("key enter");
    assert!(first_marker_fraction(&ui) >= 0.0);
    // The palette was closed by running it: M is the document's again.
    ui.send("key m");
    assert!(first_marker_fraction(&ui) < 0.0, "no marker");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_command_palette_opens_on_what_was_run_last() {
    let mut ui = Ui::open(|_| {}, &[("select", "")]);
    ui.send("key cmd-k");
    ui.send("type Add / Remove Marker");
    ui.send("key enter");
    assert!(first_marker_fraction(&ui) >= 0.0, "a marker");
    // Nothing typed: the first row is the command run last, so Enter runs it again.
    ui.send("key cmd-k");
    ui.send("key enter");
    assert!(
        first_marker_fraction(&ui) < 0.0,
        "the marker was taken off again"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_timeline_zoom_slider_zooms_on_a_click_and_fits_when_dragged_to_its_start() {
    let mut ui = Ui::open(|_| {}, &[("select", "")]);
    // A click halfway along zooms in (animated): a quarter along the ruler is no longer a
    // quarter of the time.
    ui.send("target-click tl-zoom-slider 0.5 0.5");
    ui.send("frames 30");
    ui.send("target-click tl-ruler 0.25 0.5");
    ui.send("key m");
    let zoomed = first_marker_fraction(&ui);
    assert!(zoomed >= 0.0 && (zoomed - 0.25).abs() > 0.05, "{zoomed}");
    ui.send("key m");
    // Dragged past its start, the whole composition is in view again.
    ui.send("target-drag tl-zoom-slider 0.5 0.5 -0.3 0.5");
    ui.send("target-click tl-ruler 0.25 0.5");
    ui.send("key m");
    let fitted = first_marker_fraction(&ui);
    assert!((fitted - 0.25).abs() < 0.05, "{fitted}");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_mix_is_brought_to_minus_14_lufs_and_a_meter_shows_it_playing() {
    let mut ui = Ui::open(with_music, &[("select", ""), ("inspector-scroll", "0")]);
    ui.send("target-click normalize-loudness");
    let started = Instant::now();
    while ui.layer("music")["volume"] == json!(0.5) {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the volume did not change"
        );
        std::thread::sleep(Duration::from_millis(200));
        ui.send("frames 1");
    }
    // The level meter keeps its place whether playing or not (where there is a sound device
    // to play on): pressing play moves nothing.
    let stopped = ui.try_bounds("level-meter");
    ui.send("key space");
    ui.send("frames 10");
    assert_eq!(
        ui.try_bounds("level-meter"),
        stopped,
        "the meter moved when playing started"
    );
    if stopped.is_none() {
        eprintln!("no level meter: no sound device here?");
    }
}

/// A mono 48 kHz WAV: voice-like tones over (from s, to s, pitch Hz), silence between.
fn voices_wav(path: &std::path::Path, pieces: &[(f64, f64, f64)], length: f64) {
    let rate = 48_000u32;
    let samples: Vec<i16> = (0..(length * rate as f64) as usize)
        .map(|i| {
            let t = i as f64 / rate as f64;
            pieces
                .iter()
                .find(|(a, b, _)| t >= *a && t < *b)
                .map_or(0, |(_, _, f)| {
                    let tau = std::f64::consts::TAU;
                    (((t * f * tau).sin() * 0.3 + (t * f * 2.0 * tau).sin() * 0.15) * 20000.0)
                        as i16
                })
        })
        .collect();
    let data = (samples.len() * 2) as u32;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&[1, 0, 1, 0]);
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 2).to_le_bytes());
    wav.extend_from_slice(&[2, 0, 16, 0]);
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data.to_le_bytes());
    for v in samples {
        wav.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, wav).unwrap();
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_speakers_of_captions_are_found_in_the_inspector() {
    // An interview: a microphone each, one speaking after the other.
    let mut ui = Ui::open(
        |doc| {
            doc["assets"].as_array_mut().unwrap().extend([
                json!({"id": "mic-a", "path": "assets/a.wav", "kind": "audio", "duration": "4s"}),
                json!({"id": "mic-b", "path": "assets/b.wav", "kind": "audio", "duration": "4s"}),
            ]);
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    let layers = comp["layers"].as_array_mut().unwrap();
                    layers.push(json!({"id": "a", "kind": "audio", "asset": "mic-a"}));
                    layers.push(json!({"id": "b", "kind": "audio", "asset": "mic-b"}));
                    layers.push(json!({"id": "cc", "kind": "captions", "duration": "4s", "words": [
                        {"text": "hello", "t": "0.2s", "d": "0.6s"}, {"text": "hi", "t": "2.2s", "d": "0.6s"}]}));
                }
            }
        },
        &[],
    );
    voices_wav(&ui.dir.join("assets/a.wav"), &[(0.0, 1.5, 150.0)], 4.0);
    voices_wav(&ui.dir.join("assets/b.wav"), &[(2.0, 3.5, 150.0)], 4.0);
    ui.reopen(&[("select", "cc"), ("inspector-scroll", "700")]);
    ui.send("target-click find-speakers");
    let started = Instant::now();
    while ui.layer("cc")["speakers"].is_null() {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "no speakers: {}",
            ui.layer("cc")
        );
        std::thread::sleep(Duration::from_millis(200));
        ui.send("frames 1");
    }
    let cc = ui.layer("cc");
    assert_eq!(
        (&cc["words"][0]["speaker"], &cc["words"][1]["speaker"]),
        (&json!(0), &json!(1)),
        "{cc}"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_caption_line_is_retyped_and_the_font_changed_in_the_inspector() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    comp["layers"].as_array_mut().unwrap().push(json!({
                        "id": "cc", "kind": "captions", "duration": "2s",
                        "words": [{"text": "helo", "t": "0s", "d": "0.4s"},
                                  {"text": "wrld", "t": "0.4s", "d": "0.4s"}]
                    }));
                }
            }
        },
        // The transcript in view (the font box is above it: see below).
        &[("select", "cc")],
    );
    inspector_scroll_to(&mut ui, "cap-line-0");
    // A double click on the line edits it, in place: the box takes the line's room.
    // Measured in its list: the inspector around it may settle by half a pixel.
    let in_list = |ui: &mut Ui| {
        let (line, list) = (ui.bounds("cap-line-0"), ui.bounds("cap-lines"));
        [line[0] - list[0], line[1] - list[1], line[2], line[3]]
    };
    let line = in_list(&mut ui);
    ui.send("target-dblclick cap-line-0");
    assert_eq!(
        in_list(&mut ui),
        line,
        "the line moved when it was opened for editing"
    );
    // Enter keeps it, with the words' times.
    ui.send("key cmd-a");
    ui.send("type hello world");
    ui.send("key enter");
    let cc = ui.layer("cc");
    assert_eq!(
        (&cc["words"][0]["text"], &cc["words"][1]["text"]),
        (&json!("hello"), &json!("world")),
        "{cc}"
    );
    assert_eq!(cc["words"][1]["t"], "0.4s", "{cc}");

    // The font: the same picker as a text layer's (Enter takes the first match).
    ui.reopen(&[("select", "cc")]);
    inspector_reveal(&mut ui, "font-family");
    ui.send("target-click font-family");
    ui.send("type Futura");
    ui.send("key enter");
    assert_eq!(
        ui.layer("cc")["font"]["family"],
        "Futura",
        "{}",
        ui.layer("cc")
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_wheel_over_the_transcript_scrolls_the_transcript() {
    // Sixty words, three to a line: a list taller than its box.
    let words: Vec<Value> = (0..60)
        .map(
            |i| json!({"text": format!("w{i}"), "t": format!("{}s", i as f64 * 0.3), "d": "0.25s"}),
        )
        .collect();
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    comp["layers"].as_array_mut().unwrap().push(json!({
                        "id": "cc", "kind": "captions", "duration": "18s", "words": words.clone()
                    }));
                }
            }
        },
        &[("select", "cc")],
    );
    inspector_scroll_to(&mut ui, "cap-lines");
    // Settled where it was scrolled to before measuring.
    ui.send("frames 30");
    let (list, first) = (ui.bounds("cap-lines"), ui.bounds("cap-line-0"));
    ui.send("target-wheel cap-lines -3 0.5 0.3");
    ui.send("frames 30");
    // The Inspector around it may settle by a pixel; a scroll of it would move tens.
    let now = ui.bounds("cap-lines");
    assert!(
        (now[1] - list[1]).abs() <= 1.5,
        "the Inspector scrolled: {now:?} from {list:?}"
    );
    assert!(
        ui.bounds("cap-line-0")[1] < first[1],
        "the transcript did not scroll"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn an_image_attached_to_a_message_is_kept_in_the_project_until_taken_off() {
    let poster = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/assets/poster.png");
    let mut ui = Ui::open(
        |_| {},
        &[
            ("right-tab", "assistant"),
            ("attach", poster.to_str().unwrap()),
        ],
    );
    let dir = ui.dir.join("chat/attachments");
    let attached = || -> Vec<PathBuf> {
        std::fs::read_dir(&dir)
            .map(|d| {
                d.filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.is_file())
                    .collect()
            })
            .unwrap_or_default()
    };
    // Copied into the project, shown above the message box.
    assert_eq!(attached().len(), 1, "{:?}", attached());
    assert!(ui.try_bounds("attachment-0").is_some(), "not shown");
    // The × takes it off, and out of the project.
    ui.send("target-click attachment-remove-0");
    assert!(attached().is_empty(), "{:?}", attached());
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_chat_shows_the_agents_plan_its_frames_and_its_commands() {
    // A sample chat (no agent is started): a plan, a frame from the project's image, the
    // context's use and two slash commands.
    let mut ui = Ui::open(|_| {}, &[("right-tab", "assistant"), ("chat", "done")]);
    assert!(ui.try_bounds("agent-plan").is_some(), "no plan");
    let frames: Vec<_> = std::fs::read_dir(ui.dir.join("chat/frames"))
        .map(|d| d.filter_map(|e| e.ok()).collect())
        .unwrap_or_default();
    assert_eq!(frames.len(), 1, "the frame was not kept with the chat");
    // Typing a slash command lists the matching ones; a click puts it in the box.
    ui.send("target-click assistant-input");
    ui.send("type /com");
    assert!(
        ui.try_bounds("slash-command:compact").is_some(),
        "no command list"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn sending_while_the_assistant_is_busy_preserves_the_draft() {
    let mut ui = Ui::open(|_| {}, &[("right-tab", "assistant"), ("chat", "busy")]);
    ui.send("target-click assistant-input");
    ui.send("type /com");
    ui.bounds("slash-command:compact");
    ui.send("key enter");
    // The matching command is drawn only while the original text remains in the input.
    ui.bounds("slash-command:compact");
    ui.bounds("assistant-stop");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn escape_closes_assistant_menus_with_the_prompt_focused_or_unfocused() {
    let mut ui = Ui::open(|_| {}, &[("right-tab", "assistant"), ("chat", "done")]);
    for focused in [false, true] {
        if focused {
            ui.send("target-click assistant-input");
            ui.send("type /com");
        }
        for (trigger, contents) in [
            ("assistant-history", "assistant-history-menu"),
            ("assistant-provider", "assistant-provider:Claude"),
        ] {
            ui.send(&format!("target-click {trigger}"));
            ui.bounds(contents);
            ui.send("key escape");
            assert!(ui.try_bounds(contents).is_none(), "{contents} stayed open");
        }
        if focused {
            ui.bounds("slash-command:compact");
        }
    }
}

#[test]
#[ignore = "opens the editor and a local Node.js ACP fixture; run with --ignored"]
fn the_assistant_answers_through_the_editors_own_server() {
    let root = std::env::temp_dir().join(format!("motioon-assistant-turn-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("test.motioon");
    motioon_model::bundle::copy_project(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon"),
        &dir,
    )
    .unwrap();
    let home = Ui::home(&dir);
    // Discovery finds only this local adapter, which reads the document through the editor's
    // MCP server and ends its turn at once; no real provider or CLI runs.
    let adapter = motioon_agent::agents_dir(&home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME))
        .join("node_modules/@agentclientprotocol/claude-agent-acp/dist/index.js");
    std::fs::create_dir_all(adapter.parent().unwrap()).unwrap();
    std::fs::write(adapter, include_str!("fixtures/held_context_agent.cjs")).unwrap();
    std::fs::write(
        home.join("context-control.json"),
        r#"{"probe":"initial","finish":1}"#,
    )
    .unwrap();
    let bin = home.join(".local/bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("claude"), "#!/bin/sh\nexit 99\n").unwrap();
    let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .unwrap();
    let path = path.to_string_lossy().into_owned();
    let mut ui = Ui::launch(
        dir.clone(),
        root.join("control"),
        &[("PATH", path.as_str()), ("prompt", "Hello")],
    );
    let history = dir.join("chat/history.json");
    let started = Instant::now();
    loop {
        let text = std::fs::read_to_string(&history).unwrap_or_default();
        if text.contains("Reply for turn 1: complete.") {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the agent's reply did not reach the chat: {text}\nevents: {}",
            std::fs::read_to_string(home.join("context-events.jsonl")).unwrap_or_default()
        );
        ui.send("redraw");
        std::thread::sleep(Duration::from_millis(50));
    }
    let events = std::fs::read_to_string(home.join("context-events.jsonl")).unwrap();
    assert!(
        events.contains(r#""kind":"probe""#) && events.contains("Project "),
        "the agent read the open project through the editor's server: {events}"
    );
    // The turn is over: a second message is taken, not refused as "still working".
    std::fs::write(
        home.join("context-control.json"),
        r#"{"probe":"initial","finish":2}"#,
    )
    .unwrap();
    ui.send("prompt Again");
    let started = Instant::now();
    while !std::fs::read_to_string(&history)
        .unwrap_or_default()
        .contains("Reply for turn 2: complete.")
    {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the second turn did not run"
        );
        ui.send("redraw");
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(ui);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn an_agents_question_is_answered_in_the_chat() {
    // Asked as ask_user asks; the chat comes to the front with a button per choice.
    let mut ui = Ui::open(|_| {}, &[("ask", "Which opening?|Bold|Calm")]);
    assert!(
        ui.try_bounds("agent-question").is_some(),
        "the question is not shown"
    );
    ui.send("target-click question-choice:Calm");
    std::thread::sleep(Duration::from_millis(200));
    let answer = std::fs::read_to_string(ui.dir.join(".cache/answer.txt")).unwrap_or_default();
    assert_eq!(answer, "Chose(\"Calm\")");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_canvas_cursor_moves_between_lines() {
    let mut ui = Ui::open(
        |doc| {
            for comp in doc["compositions"].as_array_mut().unwrap() {
                for layer in comp["layers"].as_array_mut().unwrap() {
                    if layer["id"] == "title" {
                        layer["text"] = json!("ab\ncd");
                    }
                }
            }
        },
        &[],
    );
    // The word on the second line is selected; ← puts the cursor before it, ↑ takes it to
    // the line above, and what is typed lands there.
    ui.send("layer-dblclick title 0.5 0.75");
    ui.send("key left");
    ui.send("key up");
    ui.send("type X");
    ui.send("key enter");
    let text = ui.layer("title")["text"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let (first, second) = text.split_once('\n').unwrap_or((&text, ""));
    assert_eq!(second, "cd", "{text:?}");
    assert!(
        first.contains('X') && first.replace('X', "") == "ab",
        "{text:?}"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_script_is_started_from_the_panel() {
    let mut ui = Ui::open(|_| {}, &[]);
    // "+" on Scripts: a script with example code, run once, its layers in the document.
    ui.send("left-tab project");
    left_reveal(&mut ui, "add-script");
    ui.send("target-click add-script");
    let project = ui.project();
    let script = &project["generators"][0];
    assert_eq!(script["id"], "script");
    assert_eq!(
        script["layers"],
        json!(["script-0", "script-1", "script-2"])
    );
    assert_eq!(ui.layer("script-1")["text"], "Two");
    // Creating the script and its example layers is one action to undo or redo.
    ui.send("key cmd-z");
    assert!(
        ui.project()["generators"]
            .as_array()
            .is_none_or(|g| g.is_empty())
    );
    for id in ["script-0", "script-1", "script-2"] {
        assert!(
            ui.layer(id).is_null(),
            "{id} survived undoing script creation"
        );
    }
    ui.send("key cmd-shift-z");
    assert_eq!(
        ui.project()["generators"][0]["layers"],
        json!(["script-0", "script-1", "script-2"])
    );
    assert_eq!(ui.layer("script-1")["text"], "Two");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_shader_is_written_used_and_deleted() {
    // The layer's Effects section is near the end of the Inspector.
    let mut ui = Ui::open(|_| {}, &[]);

    // "+" on Shaders: a file in the bundle that compiles.
    ui.send("left-tab project");
    left_reveal(&mut ui, "add-shader");
    ui.send("target-click add-shader");
    let file = ui.dir.join("shaders/shader.wgsl");
    let written = std::fs::read_to_string(&file).unwrap_or_default();
    assert!(written.contains("fn effect"), "{written:?}");

    // Code that does not compile is not written (edited in the shader's own window).
    left_reveal(&mut ui, "script-edit:shader:shader");
    ui.send("target-click script-edit:shader:shader");
    ui.send_code("key cmd-a");
    ui.send_code("type fn effect(");
    ui.send_code("key cmd-s");
    assert_eq!(std::fs::read_to_string(&file).unwrap_or_default(), written);

    // "Add effect" on the selected layer lists it, under the built-in effects.
    inspector_reveal(&mut ui, "effect-add");
    ui.send("target-click effect-add");
    ui.send("target-click fx-add-shader:shader");
    let effects = ui.layer("title")["effects"].clone();
    let last = effects
        .as_array()
        .and_then(|e| e.last())
        .cloned()
        .unwrap_or_default();
    assert_eq!(last["type"], "shader", "{effects}");
    assert_eq!(last["name"], "shader", "{effects}");

    // A shader a layer uses is not deleted; one nothing uses is.
    left_reveal(&mut ui, "shader-remove:shader");
    ui.send("target-click shader-remove:shader");
    assert!(file.is_file(), "deleted while a layer uses it");
    left_reveal(&mut ui, "add-shader");
    ui.send("target-click add-shader");
    let second = ui.dir.join("shaders/shader2.wgsl");
    assert!(second.is_file());
    left_reveal(&mut ui, "shader-remove:shader2");
    ui.send("target-click shader-remove:shader2");
    assert!(!second.is_file());
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn menus_longer_than_their_box_show_a_scrollbar() {
    let mut ui = Ui::open(|_| {}, &[("inspector-scroll", "490")]);
    // The font list: every family on this Mac.
    ui.send("target-click font-family");
    ui.bounds("font-search");
    ui.bounds("scrollbar:font-list-scrollbar");
    // The keyboard shortcuts (⌘/ is the menu's, which a background window's keys do not reach).
    ui.reopen(&[("overlay", "shortcuts")]);
    ui.send("redraw");
    ui.bounds("scrollbar:shortcuts-scrollbar");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_typography_of_a_text_is_set_in_the_inspector() {
    // The typography rows are near the top of the Text section; the line height is typed
    // into its field as the editor opens.
    let mut ui = Ui::open(|_| {}, &[("field", "line_height;;1;1.4;1")]);
    inspector_reveal(&mut ui, "font-family");
    let font = |ui: &Ui| ui.layer("title")["font"].clone();
    assert_eq!(ui.layer("title")["line_height"], 1.4);

    // The family: search, then Enter takes the first match.
    ui.send("target-click font-family");
    ui.send("type Courier New");
    ui.send("key enter");
    assert_eq!(font(&ui)["family"], "Courier New");

    // A brand font stands for the family the brand kit gives that role.
    ui.send("target-click font-family");
    ui.send("target-click font-item:heading");
    assert_eq!(font(&ui), json!({"brand": "heading"}));
    // The role keeps its family, and the layer takes another weight of it. Only the
    // weights the family has are offered (the project has Figtree in 400, 600 and 800).
    ui.send("target-click font-style");
    ui.send("target-click font-weight:600");
    assert_eq!(font(&ui), json!({"brand": "heading", "weight": 600.0}));
    ui.send("target-click font-style");
    ui.send("target-click font-weight:brand");
    assert_eq!(font(&ui), json!({"brand": "heading"}));

    // Back to a family of its own; then the style menu: a weight, and italic.
    ui.send("target-click font-family");
    ui.send("type Georgia");
    ui.send("key enter");
    ui.send("target-click font-style");
    ui.send("target-click font-weight:700");
    ui.send("target-click font-style");
    ui.send("target-click font-italic");
    let now = font(&ui);
    assert_eq!(now["family"], "Georgia");
    assert_eq!(now["weight"], 700.0);
    assert_eq!(now["italic"], true);
    assert!(now.get("brand").is_none(), "{now}");

    inspector_reveal(&mut ui, "text-align:right");
    ui.send("target-click text-align:right");
    assert_eq!(ui.layer("title")["align"], "right");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_text_gets_a_line_a_case_and_tabular_numbers() {
    // These rows are under the typography ones.
    let mut ui = Ui::open(|_| {}, &[]);
    // Behind a disclosure, closed until opened.
    inspector_reveal(&mut ui, "type-more");
    assert!(
        ui.try_bounds("text-decoration:underline").is_none(),
        "shown closed"
    );
    ui.send("target-click type-more");
    inspector_reveal(&mut ui, "text-decoration:underline");
    ui.send("target-click text-decoration:underline");
    inspector_reveal(&mut ui, "text-case:upper");
    ui.send("target-click text-case:upper");
    inspector_reveal(&mut ui, "text-numbers:tabular");
    ui.send("target-click text-numbers:tabular");
    let title = ui.layer("title");
    assert_eq!(title["decoration"], "underline");
    assert_eq!(title["case"], "upper");
    assert_eq!(title["tabular_numbers"], true);
    assert_eq!(title["text"], "motioon", "capitals are shown, not typed");
    // Back to the font's own figures: nothing is written for it.
    inspector_reveal(&mut ui, "text-numbers:proportional");
    ui.send("target-click text-numbers:proportional");
    assert!(ui.layer("title").get("tabular_numbers").is_none());
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_text_is_bent_with_the_arc_and_its_curve_changed_from_the_inspector() {
    // The path rows are under the typography ones.
    let mut ui = Ui::open(|_| {}, &[]);
    // A straight text has no Curve.
    assert!(ui.try_bounds("field-value-curve-None").is_none());
    // The Arc bends it: a curve, not a path, so the bend can animate from straight.
    inspector_reveal(&mut ui, "text-path:arc");
    ui.send("target-click text-path:arc");
    let title = ui.layer("title");
    assert_eq!(title["curve"], 120.0, "{title}");
    assert!(title.get("path").is_none(), "{title}");
    inspector_reveal(&mut ui, "field-value-curve-None");
    ui.send("target-click field-value-curve-None");
    ui.send("type 60");
    ui.send("key enter");
    assert_eq!(ui.layer("title")["curve"], 60.0);
    // Round a circle instead: a path, and no curve as well.
    inspector_reveal(&mut ui, "text-path:circle");
    ui.send("target-click text-path:circle");
    let title = ui.layer("title");
    assert_eq!(title["path"]["shape"]["type"], "ellipse", "{title}");
    assert!(title.get("curve").is_none(), "{title}");
    // One undo step: the arc of 60° again, with its row.
    ui.send("key cmd-z");
    let title = ui.layer("title");
    assert_eq!(title["curve"], 60.0, "{title}");
    assert!(title.get("path").is_none(), "{title}");
    ui.send("redraw");
    assert!(ui.try_bounds("field-value-curve-None").is_some());
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_text_is_put_on_a_path_turned_round_and_taken_off_from_the_inspector() {
    // The path rows are under the typography ones.
    let mut ui = Ui::open(|_| {}, &[]);
    inspector_reveal(&mut ui, "text-path:circle");
    ui.send("target-click text-path:circle");
    let path = ui.layer("title")["path"].clone();
    assert_eq!(path["shape"]["type"], "ellipse", "{path}");
    assert_eq!(path["shape"]["start"], 90.0, "{path}");
    ui.send("target-click text-path:wave");
    assert_eq!(ui.layer("title")["path"]["shape"]["type"], "path");
    // Its points are edited on the canvas: the middle one, in the middle of the box, dragged
    // down.
    let middle = |ui: &Ui| ui.layer("title")["path"]["shape"]["points"][1]["position"][1].as_f64();
    let before = middle(&ui).expect("a middle point");
    ui.send("target-click text-path-edit");
    ui.send("layer-drag title 0.5 0.5 0.5 1.5");
    let after = middle(&ui).expect("a middle point");
    assert!(
        after > before + 5.0,
        "the point moved down: {before} → {after}"
    );
    ui.send("key escape");
    inspector_reveal(&mut ui, "text-path-direction:flip");
    ui.send("target-click text-path-direction:flip");
    assert_eq!(ui.layer("title")["path"]["flip"], true);
    ui.send("target-click text-path:none");
    assert!(ui.layer("title").get("path").is_none());
    // Each choice is one undo step: back on the turned-round wave.
    ui.send("key cmd-z");
    assert!(
        middle(&ui).unwrap_or_default() > before + 5.0,
        "with its point where it was put"
    );
    let path = ui.layer("title")["path"].clone();
    assert_eq!(path["shape"]["type"], "path", "{path}");
    assert_eq!(path["flip"], true, "{path}");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_point_of_a_texts_path_is_animated_from_the_inspector() {
    let mut ui = Ui::open(|_| {}, &[("time", "1")]);
    inspector_reveal(&mut ui, "text-path:wave");
    ui.send("target-click text-path:wave");
    inspector_reveal(&mut ui, "text-path-edit");
    ui.send("target-click text-path-edit");
    // Dragging the middle point selects it: its position shows, with keyframe buttons.
    ui.send("layer-drag title 0.5 0.5 0.5 1.5");
    let point = |ui: &Ui| ui.layer("title")["path"]["shape"]["points"][1]["position"].clone();
    let moved = point(&ui);
    inspector_reveal(&mut ui, "key-path.shape.points.1.position-Some(0)");
    ui.send("target-click key-path.shape.points.1.position-Some(0)");
    let keys = point(&ui)["keyframes"].clone();
    assert_eq!(keys.as_array().map(Vec::len), Some(1), "{keys}");
    assert_eq!(keys[0]["t"], "1s", "{keys}");
    assert_eq!(keys[0]["v"], moved, "{keys}");

    // At the start, still editing it, the point typed somewhere else: a second keyframe,
    // the first kept.
    ui.send("key home");
    inspector_reveal(&mut ui, "field-value-path.shape.points.1.position-Some(1)");
    ui.send("target-click field-value-path.shape.points.1.position-Some(1)");
    ui.send("type 40");
    ui.send("key enter");
    let keys = point(&ui)["keyframes"].clone();
    let times: Vec<_> = keys
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k["t"].clone())
        .collect();
    assert_eq!(times, [json!("0s"), json!("1s")], "{keys}");
    assert_eq!(keys[1]["v"], moved, "{keys}");
    assert_eq!(keys[0]["v"][1], 40.0, "{keys}");

    // Its handles are keyed the same way: the one going out, at the start.
    let handle = ui.layer("title")["path"]["shape"]["points"][1]["handle_out"].clone();
    inspector_reveal(&mut ui, "key-path.shape.points.1.handle_out-Some(0)");
    ui.send("target-click key-path.shape.points.1.handle_out-Some(0)");
    let keys = ui.layer("title")["path"]["shape"]["points"][1]["handle_out"]["keyframes"].clone();
    assert_eq!(keys.as_array().map(Vec::len), Some(1), "{keys}");
    assert_eq!(keys[0]["t"], "0s", "{keys}");
    assert_eq!(keys[0]["v"], handle, "{keys}");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_selection_and_edited_points_are_drawn_beyond_the_edge_of_the_composition() {
    // The title, on a wave, moved mostly off the left edge of the composition.
    let mut ui = Ui::open(
        |doc| {
            for comp in doc["compositions"].as_array_mut().unwrap() {
                for layer in comp["layers"].as_array_mut().unwrap() {
                    if layer["id"] == "title" {
                        layer["parent"] = Value::Null;
                        layer["transform"]["position"] = json!([0, 400]);
                        layer["path"] = json!({"shape": {"type": "path", "points": [
                            {"position": [0, 60]}, {"position": [300, 0]}, {"position": [600, 60]}
                        ]}});
                    }
                }
            }
        },
        &[("inspector-scroll", "900")],
    );
    ui.send("redraw");
    let picture = ui.bounds("canvas-picture");
    let area = ui.bounds("canvas-overlay");
    // Drawn where it can be seen: left of the picture (where the composition has ended), in
    // the canvas area.
    let shown_off_the_left = |at: [f64; 4]| {
        at[0] + at[2] < picture[0]
            && at[0] >= area[0]
            && at[1] >= area[1]
            && at[1] <= area[1] + area[3]
    };
    for corner in ["selection-corner-0", "selection-corner-3"] {
        let at = ui.bounds(corner);
        assert!(
            shown_off_the_left(at),
            "{corner} at {at:?}, the picture at {picture:?}, the canvas at {area:?}"
        );
    }
    // Its path's points, while they are edited.
    ui.send("target-click text-path-edit");
    ui.send("redraw");
    let first = ui.bounds("edit-point-0");
    assert!(
        shown_off_the_left(first),
        "the first point at {first:?}, the picture at {picture:?}, the canvas at {area:?}"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_text_gets_a_second_line_and_a_wrap_width() {
    // The wrap width is typed into its field as the editor opens.
    let mut ui = Ui::open(|_| {}, &[("field", "max_width;;Auto;300;1")]);
    assert_eq!(ui.layer("title")["max_width"], 300.0);

    // On the canvas: the word is selected, → puts the cursor after it, ⇧↵ starts a line.
    ui.send("layer-dblclick title");
    ui.send("key right");
    ui.send("key shift-enter");
    ui.send("type below");
    ui.send("key enter");
    let text = ui.layer("title")["text"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(text.contains("\nbelow"), "{text:?}");
    assert_eq!(text.matches('\n').count(), 1, "{text:?}");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_selection_frame_scales_from_an_edge_and_rotates_from_outside_a_corner() {
    let mut ui = Ui::open(
        |doc| {
            for comp in doc["compositions"].as_array_mut().unwrap() {
                for layer in comp["layers"].as_array_mut().unwrap() {
                    if layer["id"] == "title" {
                        layer["transform"]["scale"] = json!([1, 1]);
                    }
                }
            }
        },
        &[],
    );
    let transform = |ui: &Ui| ui.layer("title")["transform"].clone();
    let number = |v: &Value| v.as_f64().unwrap_or(f64::NAN);

    // The right edge, pulled outwards: wider, not taller. The anchor is in the middle, so
    // from half the width to 0.7 of it is 1.4 times.
    ui.send("layer-drag title 1.0 0.5 1.2 0.5");
    let scale = transform(&ui)["scale"].clone();
    assert!((number(&scale[0]) - 1.4).abs() < 0.06, "{scale}");
    assert_eq!(number(&scale[1]), 1.0, "{scale}");

    // The bottom edge: taller, and the width stays what it became.
    ui.send("layer-drag title 0.5 1.0 0.5 1.5");
    let scale = transform(&ui)["scale"].clone();
    assert!((number(&scale[0]) - 1.4).abs() < 0.06, "{scale}");
    assert!((number(&scale[1]) - 2.0).abs() < 0.2, "{scale}");

    // Just outside the bottom right corner, dragged down and to the left around the middle:
    // the layer turns clockwise, and its scale is left alone.
    assert!(
        transform(&ui)
            .get("rotation")
            .is_none_or(|r| number(r) == 0.0)
    );
    ui.send("layer-drag title 1.03 1.12 0.5 1.6");
    let now = transform(&ui);
    let rotation = number(&now["rotation"]);
    assert!(rotation > 10.0 && rotation < 120.0, "{now}");
    assert_eq!(now["scale"], scale, "{now}");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_content_box_edits_several_lines() {
    let mut ui = Ui::open(|_| {}, &[("inspector-scroll", "400")]);
    // A click selects the text; → puts the cursor at its end. ⇧↵ starts a line, ↵ is done.
    ui.send("target-click text-content");
    ui.send("key right");
    ui.send("key shift-enter");
    ui.send("type second");
    ui.send("key shift-enter");
    ui.send("type third");
    ui.send("key enter");
    assert_eq!(ui.layer("title")["text"], "motioon\nsecond\nthird");

    // ↑ goes up a line in the box: what is typed lands in the second one.
    ui.send("target-click text-content");
    ui.send("key right");
    ui.send("key up");
    ui.send("type !");
    ui.send("key enter");
    let text = ui.layer("title")["text"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let lines: Vec<&str> = text.split('\n').collect();
    assert_eq!(lines.len(), 3, "{text:?}");
    assert_eq!((lines[0], lines[2]), ("motioon", "third"), "{text:?}");
    assert!(
        lines[1].contains('!') && lines[1].replace('!', "") == "second",
        "{text:?}"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_style_keeps_the_line_that_was_just_typed() {
    let mut ui = Ui::open(|_| {}, &[]);
    // A second line typed on the canvas, not yet finished with ↵.
    ui.send("layer-dblclick title");
    ui.send("key right");
    ui.send("key shift-enter");
    ui.send("type below");
    // All of it selected and made bold: the text the style lands on has both lines, not
    // the text from before the typing.
    ui.send("key cmd-a");
    ui.send("target-click pick-bold");
    let title = ui.layer("title");
    assert_eq!(title["text"], "motioon\nbelow");
    assert_eq!(
        title["spans"],
        json!([{"match": "motioon\nbelow", "weight": 800.0}])
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_sound_fades_in_and_out_from_its_handles_on_the_timeline() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    comp["layers"].as_array_mut().unwrap().push(json!({
                        "id": "music", "kind": "audio", "asset": "beat",
                        "start": "0s", "duration": "3s"
                    }));
                }
            }
        },
        &[],
    );
    let secs = |v: &Value| -> f64 {
        v.as_str()
            .and_then(|s| s.trim_end_matches('s').parse().ok())
            .unwrap_or(0.0)
    };
    assert!(ui.layer("music").get("fade_in").is_none());

    // The handle near the start, dragged inwards (to the right): a fade in.
    ui.send("target-drag fade-in:music 0.5 0.5 4.5 0.5");
    let fade_in = secs(&ui.layer("music")["fade_in"]);
    assert!(fade_in > 0.0, "{}", ui.layer("music"));
    // Written in seconds, as a person or an agent would read it.
    let written = ui.layer("music")["fade_in"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(
        written.ends_with('s') && !written.ends_with("fl"),
        "{written}"
    );
    // The one near the end, dragged inwards (to the left): a fade out.
    ui.send("target-drag fade-out:music 0.5 0.5 -3.5 0.5");
    let music = ui.layer("music");
    let fade_out = secs(&music["fade_out"]);
    assert!(fade_out > 0.0, "{music}");
    assert_eq!(secs(&music["fade_in"]), fade_in, "{music}");

    // Dragged past the other fade: it stops where the two meet.
    // (Far, but inside the window: the events a driven window is sent end at its edge.)
    ui.send("target-drag fade-in:music 0.5 0.5 60 0.5");
    let music = ui.layer("music");
    let total = secs(&music["fade_in"]) + secs(&music["fade_out"]);
    assert!((total - 3.0).abs() < 0.05, "{music}");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn opening_a_layer_with_its_arrow_does_not_start_moving_it() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    comp["layers"].as_array_mut().unwrap().push(json!({
                        "id": "music", "kind": "audio", "asset": "beat",
                        "start": "0s", "duration": "3s", "fade_in": "1s"
                    }));
                }
            }
        },
        &[],
    );
    // The arrow is a click of its own: going over the other rows afterwards shows no line
    // where the layer would be dropped.
    ui.send("target-click expand:music");
    ui.send("target-move row:card 0.5 0.8");
    ui.send("target-move row:title 0.5 0.8");
    assert!(
        ui.try_bounds("drop-line").is_none(),
        "the arrow started a drag"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn each_fade_has_a_row_and_an_easing_of_its_own() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    comp["layers"].as_array_mut().unwrap().push(json!({
                        "id": "music", "kind": "audio", "asset": "beat",
                        "start": "0s", "duration": "3s",
                        "fade_in": "1s", "fade_out": "1s"
                    }));
                }
            }
        },
        &[("select", "music")],
    );
    let secs = |v: &Value| -> f64 {
        v.as_str()
            .and_then(|s| s.trim_end_matches('s').parse().ok())
            .unwrap_or(0.0)
    };
    // A sound's layer opens into a row for each fade.
    ui.send("target-click expand:music");

    // The diamond at the full end of the fade in, dragged left: a shorter fade.
    ui.send("target-drag fade-key:fade_in 0.5 0.5 -3.5 0.5");
    let music = ui.layer("music");
    let fade_in = secs(&music["fade_in"]);
    assert!(fade_in > 0.0 && fade_in < 1.0, "{music}");
    assert_eq!(music["fade_out"], "1s", "{music}");

    // The easing in the middle of the fade out's row opens the easing editor on it; a
    // preset picked there is the fade out's alone.
    ui.send("target-click fade-seg:fade_out");
    ui.send("target-click ease-dropdown");
    ui.send("target-click ease-item:Linear");
    let music = ui.layer("music");
    assert_eq!(music["fade_out_ease"], "linear", "{music}");
    assert!(music.get("fade_in_ease").is_none(), "{music}");

    // And the fade in's is its own.
    ui.send("target-click fade-seg:fade_in");
    ui.send("target-click ease-dropdown");
    ui.send("target-click ease-item:Linear");
    let music = ui.layer("music");
    assert_eq!(music["fade_in_ease"], "linear", "{music}");
    assert_eq!(music["fade_out_ease"], "linear", "{music}");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_wheel_over_an_open_menu_scrolls_the_menu_not_the_panel_behind_it() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    comp["layers"].as_array_mut().unwrap().push(json!({
                        "id": "music", "kind": "audio", "asset": "beat",
                        "start": "0s", "duration": "3s",
                        "fade_in": "1s", "fade_out": "1s"
                    }));
                }
            }
        },
        &[("select", "music")],
    );
    ui.send("target-click expand:music");
    ui.send("target-click fade-seg:fade_out");
    ui.send("target-click ease-dropdown");
    let button = ui.bounds("ease-dropdown");
    let item = ui.bounds("ease-item:Linear");

    // Over the menu: the menu's list moves, the inspector under it stays.
    ui.send("target-wheel ease-item:Hold -3");
    ui.send("frames 30");
    assert_eq!(
        ui.bounds("ease-dropdown"),
        button,
        "the inspector scrolled under the menu"
    );
    assert!(
        ui.bounds("ease-item:Linear")[1] < item[1],
        "the menu did not scroll"
    );

    // With the menu closed, the same wheel scrolls the inspector (it is tall enough to).
    ui.send("key escape");
    ui.send("target-click fade-seg:fade_out");
    ui.send("target-wheel ease-dropdown -3");
    ui.send("frames 30");
    assert!(
        ui.bounds("ease-dropdown")[1] < button[1],
        "the inspector did not scroll"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_layer_picked_on_the_canvas_scrolls_its_row_into_view() {
    // Forty small layers on top push the others' rows far below the timeline's edge.
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    let layers = comp["layers"].as_array_mut().unwrap();
                    for i in 0..40 {
                        layers.push(json!({
                            "id": format!("speck-{i}"), "kind": "shape",
                            "shape": {"type": "rect", "size": [4, 4]}, "fill": "#ffffff",
                            "transform": {"position": [8, 8]}
                        }));
                    }
                }
            }
        },
        &[("select", "")],
    );
    assert!(
        ui.try_bounds("row:cta-label").is_none(),
        "the row was in view to begin with"
    );

    ui.send("layer-click cta-label");
    let row = ui.bounds("row:cta-label");
    let ruler = ui.bounds("tl-ruler");
    let timeline = ui.bounds("timeline");
    assert!(
        row[1] >= ruler[1] + ruler[3] - 0.5,
        "above the rows: {row:?} {ruler:?}"
    );
    assert!(
        row[1] + row[3] <= timeline[1] + timeline[3] + 0.5,
        "below: {row:?} {timeline:?}"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn expand_in_the_layer_menu_opens_every_selected_layer() {
    let mut ui = Ui::open(|_| {}, &[("select", "card,title,cta,cta-label")]);
    // A layer's property rows sit between its row and the next layer's (top to bottom).
    let below = [
        ("cta-label", "cta"),
        ("cta", "subtitle"),
        ("title", "accent"),
        ("card", "dot-c"),
    ];
    let opened = |ui: &mut Ui, id: &str| {
        let next = below.iter().find(|(l, _)| *l == id).unwrap().1;
        let (row, next) = (
            ui.bounds(&format!("row:{id}")),
            ui.bounds(&format!("row:{next}")),
        );
        next[1] - row[1] > row[3] * 1.5
    };
    for (id, _) in below {
        assert!(!opened(&mut ui, id), "{id} was open to begin with");
    }

    ui.send("target-rclick row:title 0.1 0.5");
    ui.send("target-click layer-menu-expand");
    for id in ["card", "title", "cta"] {
        assert!(opened(&mut ui, id), "{id} did not open");
    }
    // A layer with nothing to show stays one row.
    assert!(!opened(&mut ui, "cta-label"), "cta-label opened");

    // And the same item closes them all again.
    ui.send("target-rclick row:title 0.1 0.5");
    ui.send("target-click layer-menu-expand");
    for (id, _) in below {
        assert!(!opened(&mut ui, id), "{id} did not close");
    }
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn collapsing_at_the_bottom_of_the_timeline_draws_the_rows_at_once() {
    let all = "glow,spinner,dot-a,dot-b,dot-c,card,accent,title,subtitle,cta,cta-label";
    let mut ui = Ui::open(|_| {}, &[("select", all)]);
    ui.send("target-rclick row:title 0.1 0.5");
    ui.send("target-click layer-menu-expand");
    // To the bottom of the long list.
    for _ in 0..6 {
        ui.send("target-wheel timeline -5 0.5 0.8");
        ui.send("frames 30");
    }
    // The first row is scrolled out above the ruler (a row out of view is not drawn).
    let ruler = ui.bounds("tl-ruler");
    let top_before = ui.try_bounds("row:cta-label");
    assert!(
        top_before.is_none_or(|r| r[1] < ruler[1]),
        "the timeline did not scroll: {top_before:?}"
    );

    // Collapsed, the list is shorter than where it was scrolled to. The first frame drawn
    // after it already has the top rows (`write`: no frames after the one the click draws).
    ui.send("target-rclick row:glow 0.1 0.5");
    ui.write("target-click layer-menu-expand");
    // The list now scrolls only a little: the fourth row from the top is in view.
    let row = ui.bounds("row:title");
    let timeline = ui.bounds("timeline");
    assert!(
        row[1] >= timeline[1] && row[1] < timeline[1] + timeline[3],
        "the rows were not drawn in the first frame: {row:?} {timeline:?}"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn focus_is_for_one_layer_not_a_selection_of_several() {
    let mut ui = Ui::open(|_| {}, &[("select", "card,title")]);
    // Neither the key nor the menu (where the item is greyed out) focuses one of several.
    ui.send("key f");
    ui.send("target-rclick row:title 0.1 0.5");
    ui.send("target-click layer-menu-focus");
    ui.send("key escape");
    assert!(
        ui.try_bounds("focus-badge").is_none(),
        "focused with two layers selected"
    );

    // One layer selected: it is focused.
    ui.send("target-click row:title 0.1 0.5");
    ui.send("key f");
    assert!(
        ui.try_bounds("focus-badge").is_some(),
        "one layer was not focused"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_layer_menu_row_runs_from_the_keys_and_undo_reaches_the_document() {
    let mut ui = Ui::open(|_| {}, &[]);
    let hidden = |ui: &Ui| ui.layer("title")["hidden"].as_bool().unwrap_or(false);
    assert!(!hidden(&ui));
    ui.send("target-rclick row:title 0.1 0.5");
    assert!(
        ui.try_bounds("layer-menu-hide").is_some(),
        "the menu opened"
    );
    // ↓ goes to the first row (Hide), Enter runs it and closes the menu.
    ui.send("key down");
    ui.send("key enter");
    assert!(
        ui.try_bounds("layer-menu-hide").is_none(),
        "the menu closed"
    );
    assert!(hidden(&ui), "Hide ran from the keys");
    // The focus is back with the editor: ⌘Z reaches the document.
    ui.send("key cmd-z");
    assert!(!hidden(&ui), "undo reached the document");

    // Escape closes it without running anything.
    ui.send("target-rclick row:title 0.1 0.5");
    ui.send("key escape");
    assert!(ui.try_bounds("layer-menu-hide").is_none());
    assert!(!hidden(&ui));
}

/// How long the main composition is, in seconds, as saved.
fn main_duration(ui: &Ui) -> f64 {
    let project = ui.project();
    let comp = project["compositions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == project["main"])
        .unwrap()
        .clone();
    comp["duration"]
        .as_str()
        .unwrap()
        .trim_end_matches('s')
        .parse()
        .unwrap()
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_duration_is_typed_in_the_inspector_with_nothing_selected() {
    let mut ui = Ui::open(|_| {}, &[("select", ""), ("inspector-scroll", "0")]);
    ui.send("target-click comp-duration 0.6 0.5");
    ui.send("type 4.5");
    ui.send("key enter");
    assert_eq!(main_duration(&ui), 4.5);
    // The keys back to the editor (a press on the ruler), then undo.
    ui.send("target-click tl-ruler 0.1 0.5");
    ui.send("key cmd-z");
    assert_ne!(main_duration(&ui), 4.5, "not one undo step");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_press_on_an_icon_button_writes_the_value_being_typed() {
    let mut ui = Ui::open(|_| {}, &[("select", ""), ("inspector-scroll", "0")]);
    ui.send("target-click comp-duration 0.6 0.5");
    ui.send("type 4.5");
    // gpui-kit's buttons keep a press from moving the focus; the edit is written all the same.
    ui.send("target-click tl-zoom-in");
    assert_eq!(main_duration(&ui), 4.5, "the press did not write the edit");
    // And the keys are the document's again.
    ui.send("key cmd-z");
    assert_ne!(main_duration(&ui), 4.5, "undo did not reach the document");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn made_to_loop_is_a_switch_on_the_composition_and_undone_in_one_step() {
    let mut ui = Ui::open(|_| {}, &[("select", ""), ("inspector-scroll", "0")]);
    let looping = |ui: &Ui| {
        let project = ui.project();
        project["compositions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == project["main"])
            .unwrap()["seamless_loop"]
            == true
    };
    assert!(!looping(&ui));
    ui.send("target-click seamless-loop");
    assert!(looping(&ui));
    ui.send("target-click tl-ruler 0.1 0.5");
    ui.send("key cmd-z");
    assert!(!looping(&ui));
    // A click on the switch itself is the card's too.
    ui.send("target-click seamless-loop-switch");
    assert!(looping(&ui), "a click on the switch did not change it");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_composition_and_the_scene_at_the_playhead_are_saved_as_described_components() {
    // The project is in a workspace, with a storyboard scene "Hook" from 0s on.
    let root = std::env::temp_dir().join(format!("motioon-save-component-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let space = root.join("Acme.motioonspace");
    let dir = space.join("projects/test.motioon");
    motioon_model::bundle::copy_project(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon"),
        &dir,
    )
    .unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version": 1, "name": "Acme"}"#,
    )
    .unwrap();
    let file = dir.join("project.json");
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let main = doc["main"].clone();
    for c in doc["compositions"].as_array_mut().unwrap() {
        if c["id"] == main {
            c["scenes"] = json!([{"name": "Hook", "start": "0s"}]);
        }
    }
    std::fs::write(&file, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    std::fs::write(
        dir.join("storyboard.md"),
        "# Promo\n\n## Hook · 2s\nPurpose: Stop the scroll with the offer.\n",
    )
    .unwrap();
    let mut ui = Ui::launch(
        dir,
        root.join("control"),
        &[
            ("select", ""),
            ("inspector-scroll", "0"),
            ("MOTIOON_DEBUG_WINDOW", "1280x1000"),
        ],
    );
    let components = || -> Vec<Value> {
        let ws: Value =
            serde_json::from_str(&std::fs::read_to_string(space.join("workspace.json")).unwrap())
                .unwrap();
        ws["components"].as_array().cloned().unwrap_or_default()
    };
    ui.send("target-click save-scene-component");
    let saved = components();
    assert_eq!(saved.len(), 1, "{saved:?}");
    // What the agent reads of it is what the storyboard says the scene is for.
    assert_eq!(
        saved[0]["about"], "Stop the scroll with the offer.",
        "{saved:?}"
    );
    ui.send("target-click save-composition-component");
    let saved = components();
    assert_eq!(saved.len(), 2, "{saved:?}");
    assert!(
        saved[1]["about"]
            .as_str()
            .is_some_and(|a| a.contains("saved from the editor")),
        "{saved:?}"
    );
    drop(ui);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_end_of_the_composition_is_dragged_on_the_timeline() {
    let mut ui = Ui::open(|_| {}, &[("select", "")]);
    let before = main_duration(&ui);
    let ruler = ui.bounds("tl-ruler");
    // The ruler shows the composition and 8% more after its end.
    let per_px = before * 1.08 / ruler[2];

    // Shorter: a quarter of the ruler to the left.
    let [x, y, w, h] = ui.bounds("comp-end");
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    ui.send(&format!("drag {cx} {cy} {} {cy}", cx - ruler[2] / 4.0));
    let shorter = main_duration(&ui);
    assert!(
        shorter < before - 0.2 * ruler[2] * per_px,
        "{before} -> {shorter}"
    );

    // Longer, into the room after the end. The ruler fits itself to the shorter
    // composition: its end is read once that is drawn, and the drag stays on the ruler.
    ui.send("frames 3");
    let ruler = ui.bounds("tl-ruler");
    let [x, y, w, h] = ui.bounds("comp-end");
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let to = (cx + ruler[2] / 3.0).min(ruler[0] + ruler[2] - 4.0);
    ui.send(&format!("drag {cx} {cy} {to} {cy}"));
    let longer = main_duration(&ui);
    let per_px = shorter * 1.08 / ruler[2];
    assert!(
        longer > shorter + (to - cx) * per_px * 0.8,
        "{shorter} -> {longer}"
    );

    // Each drag is one undo step.
    ui.send("key cmd-z");
    assert_eq!(main_duration(&ui), shorter);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_platform_ui_takes_the_shape_of_a_vertical_format_switched_to() {
    // The platform UI on (a preference of the machine: here, of a home of the test's own).
    let home = TestHome::new("platform-ui", r#"{"show_safe": true, "reel_ui": true}"#);
    let (k, v) = home.env();
    let mut ui = Ui::open(|_| {}, &[("format", "1x1"), (k, v.as_str())]);
    assert!(
        ui.try_bounds("platform-ui").is_none(),
        "the square format has no platform UI"
    );

    // From the command palette (the format pills sit in the title bar strip, where a click
    // from the control file moves the window). Whether the very first frame after the
    // switch is right cannot be told apart here: a window in the back may draw a frame of
    // its own between the key's press and release.
    ui.send("key cmd-k");
    ui.send("type Format: TikTok");
    ui.write("key enter");
    let [_, _, w, h] = ui.bounds("platform-ui");
    assert!(
        (w / h - 1080.0 / 1920.0).abs() < 0.01,
        "{w}x{h} is not 9:16"
    );
}

/// A preference in `ui.json` at `file` (`null` when it is not there).
fn pref(file: &std::path::Path, key: &str) -> Value {
    let text = std::fs::read_to_string(file).unwrap();
    serde_json::from_str::<Value>(&text).unwrap()[key].clone()
}

/// A home folder of the test's own, so preferences of the machine (`ui.json`) start as given
/// and the user's are not touched. Removed when dropped.
struct TestHome(PathBuf);

impl TestHome {
    fn new(name: &str, prefs: &str) -> TestHome {
        let home = std::env::temp_dir().join(format!("motioon-home-{name}-{}", std::process::id()));
        let dir = home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ui.json"), prefs).unwrap();
        TestHome(home)
    }

    fn env(&self) -> (&'static str, String) {
        ("HOME", self.0.to_str().unwrap().to_string())
    }

    fn prefs(&self) -> Value {
        let text = std::fs::read_to_string(
            self.0
                .join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
                .join("ui.json"),
        )
        .unwrap();
        serde_json::from_str(&text).unwrap()
    }
}

impl Drop for TestHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_format_of_any_size_is_added_from_the_format_menu() {
    let home = TestHome::new("custom-size", "{}");
    let (k, v) = home.env();
    let mut ui = Ui::open(|_| {}, &[("format-menu", ""), (k, v.as_str())]);
    ui.send("target-click format-width");
    ui.send("type 1200");
    // Tab goes on to the height.
    ui.send("key tab");
    // Odd: rounded up, video sizes are even.
    ui.send("type 627");
    ui.send("target-click format-custom-add");
    let project = ui.project();
    let added = project["formats"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["width"] == 1200)
        .cloned()
        .unwrap_or_else(|| panic!("no 1200 wide format: {}", project["formats"]));
    assert_eq!(
        (&added["height"], &added["id"]),
        (&json!(628), &json!("1200x628")),
        "{added}"
    );
    // Remembered on this machine.
    assert_eq!(home.prefs()["custom_sizes"], json!([[1200, 628]]));
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn formats_are_turned_on_and_off_in_the_format_settings() {
    let mut ui = Ui::open(|_| {}, &[("format-menu", "")]);
    let square = |ui: &Ui| ui.project()["formats"][1].clone();
    let overrides = square(&ui)["overrides"].as_array().map_or(0, Vec::len);
    assert!(overrides > 0, "the fixture's square format has overrides");
    let row = ui.bounds("format-preset:1x1");

    // Off: the square format stays, with its overrides, marked off.
    ui.send("target-click format-preset:1x1");
    let off = square(&ui);
    assert_eq!(
        (&off["id"], &off["enabled"]),
        (&json!("1x1"), &json!(false)),
        "{off}"
    );
    assert_eq!(off["overrides"].as_array().map_or(0, Vec::len), overrides);
    // One pill fewer moves the gear, not the open settings (to within rounding).
    let after = ui.bounds("format-preset:1x1");
    assert!(
        (after[0] - row[0]).abs() <= 1.0 && after[1] == row[1],
        "moved: {row:?} -> {after:?}"
    );

    // On again: the same format, as it was.
    ui.send("target-click format-preset:1x1");
    let on = square(&ui);
    assert!(on.get("enabled").is_none(), "{on}");
    assert_eq!(on["overrides"].as_array().map_or(0, Vec::len), overrides);
    assert_eq!(ui.project()["formats"].as_array().unwrap().len(), 2);

    // The main format's size stays on.
    ui.send("target-click format-preset:9x16");
    assert!(ui.project()["formats"][0].get("enabled").is_none());
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_custom_size_from_another_project_is_in_the_format_menu() {
    let home = TestHome::new(
        "recent-sizes",
        r#"{"custom_sizes": [[1200, 628], [1000, 1000]]}"#,
    );
    let (k, v) = home.env();
    let mut ui = Ui::open(|_| {}, &[("format-menu", ""), (k, v.as_str())]);
    ui.send("target-click format-recent:1000x1000");
    let project = ui.project();
    assert!(
        project["formats"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["id"] == "1000x1000"),
        "{}",
        project["formats"]
    );
    // Used: now the most recent.
    assert_eq!(
        home.prefs()["custom_sizes"],
        json!([[1000, 1000], [1200, 628]])
    );

    // In the next project: the × forgets a size.
    drop(ui);
    let mut ui = Ui::open(|_| {}, &[("format-menu", ""), (k, v.as_str())]);
    ui.send("target-move format-recent:1200x628");
    ui.send("target-click format-recent-remove:1200x628");
    assert_eq!(home.prefs()["custom_sizes"], json!([[1000, 1000]]));
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_export_box_writes_one_file_per_ticked_format() {
    let out = std::env::temp_dir().join(format!("motioon-ui-export-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    // A file with the first name is already there: it is kept, the export takes the next name.
    let taken = out.join("Test-projesi-tum-ozellikler-9x16.mp4");
    std::fs::write(&taken, b"keep").unwrap();
    let name = |doc: &mut Value| doc["name"] = json!("Test projesi tum ozellikler");
    let _ui = Ui::open(
        name,
        &[
            ("export", out.to_str().unwrap()),
            ("export-formats", "9x16,1x1"),
        ],
    );
    let files = [
        out.join("Test-projesi-tum-ozellikler-9x16-2.mp4"),
        out.join("Test-projesi-tum-ozellikler-1x1.mp4"),
    ];
    // Done when both files are there and have stopped growing for a second.
    let sizes = || -> Vec<u64> {
        files
            .iter()
            .map(|f| std::fs::metadata(f).map_or(0, |m| m.len()))
            .collect()
    };
    let started = Instant::now();
    let mut last = sizes();
    let mut still = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(200));
        let now = sizes();
        if now != last {
            last = now;
            still = Instant::now();
        } else if last.iter().all(|&n| n > 0) && still.elapsed() > Duration::from_secs(1) {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "the export did not finish: {:?}",
            std::fs::read_dir(&out)
                .unwrap()
                .flatten()
                .map(|e| e.file_name())
                .collect::<Vec<_>>()
        );
    }
    assert_eq!(std::fs::read(&taken).unwrap(), b"keep");
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn clicking_a_caption_line_moves_the_playhead_to_it() {
    let setup = |doc: &mut Value| {
        let main = doc["main"].clone();
        let comp = doc["compositions"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["id"] == main)
            .unwrap();
        comp["duration"] = json!("12s");
        comp["layers"].as_array_mut().unwrap().push(json!({
            "id": "subs", "kind": "captions", "start": "0s", "duration": "11s",
            "cues": [
                {"t": "1s", "d": "1.5s", "text": "Merhaba"},
                {"t": "2.6s", "d": "2.4s", "text": "iki\nsatır"},
                {"t": "7.25s", "d": "0.75s", "text": "Sessizlikten sonra."}
            ]
        }));
    };
    let mut ui = Ui::open(
        setup,
        // The transcript in view (below the font, size and colors).
        &[("select", "subs"), ("inspector-scroll", "600")],
    );
    ui.send("target-click cap-line-2");
    // A marker goes where the playhead is.
    ui.send("key m");
    let project = ui.project();
    let comp = project["compositions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == project["main"])
        .unwrap();
    let times: Vec<&str> = comp["markers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["time"].as_str())
        .collect();
    assert!(times.contains(&"7.25s"), "{times:?}");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_dropped_srt_becomes_a_captions_layer_and_a_bad_one_changes_nothing() {
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/srt");
    let good = fixtures.join("valid.srt");
    let ui = Ui::open(|_| {}, &[("import", good.to_str().unwrap())]);
    let layer = ui.layer("subtitles");
    assert_eq!(layer["kind"], "captions", "{layer}");
    assert_eq!(layer["cues"].as_array().map(Vec::len), Some(5));
    assert_eq!(
        layer["cues"][1]["text"],
        "Çok güzel bir gün,\nışıklı ve sıcak."
    );
    drop(ui);

    let bad = fixtures.join("bad-time.srt");
    let mut ui = Ui::open(|_| {}, &[("import", bad.to_str().unwrap())]);
    ui.send("redraw");
    assert_eq!(ui.layer("subtitles"), Value::Null);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn use_as_mask_toggles_with_its_shortcut() {
    let mut ui = Ui::open(|_| {}, &[]);
    ui.send("layer-click subtitle");
    ui.send("key ctrl-cmd-m");
    assert_eq!(ui.layer("subtitle")["mask"], "alpha");
    // Again on a mask: released.
    ui.send("key ctrl-cmd-m");
    assert_eq!(ui.layer("subtitle")["mask"], Value::Null);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_tool_keys_add_their_elements_as_one_step_each() {
    let mut ui = Ui::open(|_| {}, &[]);
    let main_names = |ui: &Ui| -> Vec<String> {
        let project = ui.project();
        project["compositions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == project["main"])
            .unwrap()["layers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["name"].as_str().unwrap_or_default().to_string())
            .collect()
    };
    let before = main_names(&ui);
    ui.send("key r");
    ui.send("key escape");
    ui.send("key shift-l");
    let after = main_names(&ui);
    assert_eq!(after[before.len()..], ["Rectangle", "Arrow"]);
    ui.send("key cmd-z");
    ui.send("key cmd-z");
    assert_eq!(main_names(&ui), before);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_frame_follows_the_pointer_over_the_timeline_only_with_scrubbing_on() {
    let mut ui = Ui::open(|_| {}, &[("select", "")]);
    // A marker goes to the moment shown, which is how the test reads it.
    let markers = |ui: &Ui| -> Vec<String> {
        let project = ui.project();
        project["compositions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == project["main"])
            .and_then(|c| c["markers"].as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|m| m["time"].as_str().map(str::to_string))
            .collect()
    };
    let saved = |ui: &Ui| -> Value {
        let state: Value = serde_json::from_str(
            &std::fs::read_to_string(ui.dir.join(".cache/editor.json")).unwrap(),
        )
        .unwrap();
        state["scrubbing"].clone()
    };
    // Off (a driven editor starts with it off): the pointer over the ruler changes nothing.
    ui.send("target-move tl-ruler 0.8 0.5");
    ui.send("key m");
    assert_eq!(markers(&ui), ["2.5s"]);

    ui.send("target-click tl-scrubbing");
    assert_eq!(saved(&ui), json!(true));
    // On: the moment under the pointer is shown.
    ui.send("target-move tl-ruler 0.8 0.5");
    ui.send("key m");
    let now = markers(&ui);
    assert_eq!(now.len(), 2, "{now:?}");
    let scrubbed = now.iter().find(|t| *t != "2.5s").cloned().unwrap();
    // The pointer leaves: the playhead is back where it was (its marker is taken off).
    ui.send("move 5 5");
    ui.send("key m");
    assert_eq!(markers(&ui), [scrubbed]);
    // A click on the ruler still moves the playhead, with scrubbing on.
    ui.send("target-click tl-ruler 0.3 0.5");
    ui.send("move 5 5");
    ui.send("key m");
    let now = markers(&ui);
    assert_eq!(now.len(), 2, "{now:?}");
    assert!(!now.contains(&"2.5s".to_string()), "{now:?}");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_project_opens_in_the_precomp_it_was_closed_in() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    comp["layers"].as_array_mut().unwrap().push(json!({
                        "id": "tag", "kind": "precomp", "comp": "price-tag", "start": "0.5s"
                    }));
                }
            }
        },
        &[("select", ""), ("enter", "tag")],
    );
    ui.reopen(&[("select", "")]);
    // A marker goes to the open composition: the precomp's, not the main one's.
    ui.send("key m");
    let project = ui.project();
    let markers = |id: &Value| -> usize {
        project["compositions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| &c["id"] == id)
            .and_then(|c| c["markers"].as_array().map(Vec::len))
            .unwrap_or(0)
    };
    assert_eq!(
        markers(&json!("price-tag")),
        1,
        "{}",
        project["compositions"]
    );
    assert_eq!(markers(&project["main"]), 0);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_double_click_on_a_precomp_on_the_canvas_enters_it() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    comp["layers"].as_array_mut().unwrap().push(json!({
                        "id": "tag", "kind": "precomp", "comp": "price-tag", "start": "0.5s",
                        "transform": {"position": [540, 1110]}
                    }));
                }
            }
        },
        &[("select", "")],
    );
    // A marker goes to the open composition.
    let markers = |ui: &Ui, id: &str| -> usize {
        let project = ui.project();
        project["compositions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .and_then(|c| c["markers"].as_array().map(Vec::len))
            .unwrap_or(0)
    };
    // One click selects it and stays in the composition.
    ui.send("layer-click tag");
    ui.send("key m");
    assert_eq!(markers(&ui, "main"), 1);
    assert_eq!(markers(&ui, "price-tag"), 0);
    ui.send("layer-dblclick tag");
    ui.send("key m");
    assert_eq!(markers(&ui, "price-tag"), 1);
}

/// The canvas view as saved with the project (written a moment after it changes).
fn canvas_view(ui: &mut Ui) -> Value {
    std::thread::sleep(Duration::from_millis(400));
    ui.send("redraw");
    std::fs::read_to_string(ui.dir.join(".cache/editor.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .map_or(Value::Null, |state| state["canvas_view"].clone())
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_canvas_zooms_with_keys_and_a_pinch_and_a_drag_still_moves_a_layer_as_far() {
    let mut ui = Ui::open(|_| {}, &[]);
    let x = |ui: &Ui| {
        ui.layer("title")["transform"]["position"][0]
            .as_f64()
            .unwrap()
    };
    // Fitted: a drag across half the layer's own width.
    let start = x(&ui);
    ui.send("layer-drag title 0.5 0.5 1.0 0.5");
    let moved = x(&ui) - start;
    assert!(moved > 1.0, "the layer did not move: {moved}");

    // Actual size and back to the whole picture (the keys for zooming in and out sit
    // elsewhere on each keyboard layout; these two do not).
    ui.send("key cmd-1");
    let actual = canvas_view(&mut ui)["zoom"].as_f64().unwrap_or(1.0);
    assert!(
        actual > 1.2,
        "the fixture is larger than the canvas area: {actual}"
    );
    ui.send("key cmd-0");
    assert_eq!(canvas_view(&mut ui)["zoom"], json!(1.0));

    // A pinch over the layer zooms there: the layer stays under the pointer.
    ui.send("layer-move title");
    ui.send("magnify 0.5");
    let view = canvas_view(&mut ui);
    assert_eq!(view["zoom"], json!(1.5), "{view}");
    // Zoomed, the same drag (half the layer's width, now larger on screen) moves it as far
    // in the picture.
    let start = x(&ui);
    ui.send("layer-drag title 0.5 0.5 1.0 0.5");
    let zoomed = x(&ui) - start;
    assert!(
        (zoomed - moved).abs() < moved * 0.05 + 2.0,
        "{moved} fitted, {zoomed} zoomed"
    );

    // The zoom menu goes back to the whole picture.
    ui.send("target-click canvas-zoom");
    ui.send("target-click canvas-zoom-fit");
    let view = canvas_view(&mut ui);
    assert_eq!(
        (&view["zoom"], &view["x"]),
        (&json!(1.0), &json!(0.0)),
        "{view}"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_pinch_over_the_timeline_zooms_the_time_at_the_pointer() {
    let mut ui = Ui::open(|_| {}, &[("select", "")]);
    let marker = |ui: &Ui| -> f64 {
        let project = ui.project();
        let comp = project["compositions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == project["main"])
            .unwrap()
            .clone();
        let secs = |v: &Value| -> f64 {
            v.as_str()
                .and_then(|s| s.trim_end_matches('s').parse().ok())
                .unwrap_or(-1.0)
        };
        let at = comp["markers"]
            .as_array()
            .and_then(|m| m.first())
            .map(|m| secs(&m["time"]));
        at.unwrap_or(-1.0) / secs(&comp["duration"])
    };
    // The whole composition: a click a quarter along the ruler is a quarter of the time.
    ui.send("target-click tl-ruler 0.25 0.5");
    ui.send("key m");
    let fitted = marker(&ui);
    assert!((fitted - 0.25).abs() < 0.05, "{fitted}");
    ui.send("key m");

    // Twice as close around the middle: the same place on the ruler is later.
    ui.send("target-move tl-ruler 0.5 0.5");
    ui.send("magnify 1.0");
    ui.send("target-click tl-ruler 0.25 0.5");
    ui.send("key m");
    let zoomed = marker(&ui);
    assert!((zoomed - 0.375).abs() < 0.05, "{zoomed}");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_sound_gets_a_compressor_and_a_reverb_in_the_inspector() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    comp["layers"].as_array_mut().unwrap().push(json!({
                        "id": "music", "kind": "audio", "asset": "beat", "duration": "2s"
                    }));
                }
            }
        },
        &[("select", "music")],
    );
    // Closed at first under the sound's own rows: opened, then scrolled to.
    inspector_reveal(&mut ui, "sound-effects");
    assert!(ui.try_bounds("sound-compressor").is_none(), "shown closed");
    ui.send("target-click sound-effects");
    inspector_reveal(&mut ui, "sound-compressor");
    ui.send("target-click sound-compressor");
    assert_eq!(
        ui.layer("music")["compressor"]["ratio"],
        json!(3.0),
        "{}",
        ui.layer("music")
    );
    inspector_reveal(&mut ui, "sound-reverb");
    ui.send("target-click sound-reverb");
    assert_eq!(
        ui.layer("music")["reverb"]["mix"],
        json!(0.2),
        "{}",
        ui.layer("music")
    );
    // Off again.
    inspector_reveal(&mut ui, "sound-compressor");
    ui.send("target-click sound-compressor");
    assert!(
        ui.layer("music")["compressor"].is_null(),
        "{}",
        ui.layer("music")
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn home_and_end_move_the_playhead_and_shift_space_plays_from_the_start() {
    let mut ui = Ui::open(|_| {}, &[]);
    // Where the playhead is, read from the marker M puts there (taken off again after).
    let playhead = |ui: &mut Ui| -> f64 {
        ui.send("key m");
        let project = ui.project();
        let comp = project["compositions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == project["main"])
            .unwrap()
            .clone();
        let t: motioon_model::Time =
            serde_json::from_value(comp["markers"][0]["time"].clone()).unwrap();
        ui.send("key m");
        t.as_secs_f64()
    };
    ui.send("key end");
    let end = playhead(&mut ui);
    assert!((3.9..4.0).contains(&end), "the last frame of 4s: {end}");
    ui.send("key home");
    assert_eq!(playhead(&mut ui), 0.0);
    // From the end: plays again from the start.
    ui.send("key end");
    ui.send("key shift-space");
    ui.send("frames 3");
    ui.send("key space");
    let t = playhead(&mut ui);
    assert!(t < 1.0, "playing from the start: {t}");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_storyboard_is_written_and_its_scene_placed_from_the_storyboard_tab() {
    let mut ui = Ui::open(|_| {}, &[("left-tab", "storyboard"), ("select", "")]);
    // The text is written in its own window and kept with ⌘S.
    ui.send("target-click storyboard-edit");
    ui.send_code("type ## Hook");
    ui.send_code("key enter");
    ui.send_code("type A glitch.");
    ui.send_code("key cmd-s");
    let board = std::fs::read_to_string(ui.dir.join("storyboard.md")).unwrap();
    assert_eq!(board, "## Hook\nA glitch.");
    ui.send_code_closing("key cmd-w");
    // A scene that is not on the timeline yet is placed at the playhead (2.5 s here).
    ui.send("target-click storyboard-scene:Hook");
    let main = |ui: &Ui| {
        let p = ui.project();
        p["compositions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == p["main"])
            .cloned()
            .unwrap()
    };
    assert_eq!(
        main(&ui)["scenes"],
        json!([{"name": "Hook", "start": "2.5s"}])
    );
    // It shows in the timeline's scene band.
    assert!(
        ui.try_bounds("tl-scene:Hook").is_some(),
        "the scene is in the timeline"
    );
    ui.send("target-click tl-ruler 0.1 0.5");
    ui.send("key cmd-z");
    assert!(main(&ui)["scenes"].is_null(), "placing it is one undo step");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_project_shows_its_workspace_colors_and_overrides_one() {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("motioon-wsui-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let space = root.join("Acme.motioonspace");
    std::fs::create_dir_all(space.join("projects")).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r##"{"schema_version": 1, "name": "Acme", "design_system": {"colors": [{"id": "acme-red", "name": "Acme red", "value": "#e4002b"}], "fonts": [{"id": "heading", "family": "Helvetica Neue", "weight": 700}]}}"##,
    )
    .unwrap();
    let dir = space.join("projects/promo.motioon");
    motioon_model::bundle::copy_project(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon"),
        &dir,
    )
    .unwrap();
    let ctl = root.join("control");
    // No layer selected: the inspector shows the project panel with the brand kit.
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .arg(&dir)
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        .env("MOTIOON_DEBUG_PANES", "360,260")
        .env("HOME", Ui::home(&space))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the editor starts");
    let mut ui = Ui {
        child,
        dir: dir.clone(),
        ctl,
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    ui.send("redraw");
    let own = |ui: &Ui| {
        ui.project()["brand"]["colors"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    };
    assert!(!own(&ui).iter().any(|c| c["id"] == "acme-red"));
    // The brand kit leads the Project tab.
    left_reveal(&mut ui, "override:ws-color-acme-red");
    ui.send("target-click override:ws-color-acme-red");
    let copied = own(&ui)
        .into_iter()
        .find(|c| c["id"] == "acme-red")
        .expect("the color is the project's own now");
    assert_eq!(copied["value"], "#e4002b");
    // The workspace keeps its own value; the project now has its own copy to change.
    assert!(
        std::fs::read_to_string(space.join("workspace.json"))
            .unwrap()
            .contains("#e4002b")
    );
    let known = std::fs::read_to_string(
        Ui::home(&space)
            .join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
    )
    .unwrap();
    assert!(
        known.contains("Acme.motioonspace"),
        "opening a project remembers its workspace"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_conversation_kept_last_is_shown_when_the_window_opens_again() {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("motioon-kept-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = Ui::home(&dir);
    let space = home.join("motioon/Acme.motioonspace");
    std::fs::create_dir_all(space.join("projects")).unwrap();
    std::fs::create_dir_all(space.join("conversations")).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version": 1, "name": "Acme"}"#,
    )
    .unwrap();
    // What the workspace's assistant said before the window was closed.
    std::fs::write(
        space.join("conversations/1794500000-workspace.json"),
        r#"[{"you": "Make the brand calmer"}, {"tool": "Read the design system", "failed": false}, {"agent": "I softened the accent."}, {"changed": "Brand changed", "undone": false}]"#,
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        format!(r#"[{{"path": "{}", "opened": 1}}]"#, space.display()),
    )
    .unwrap();
    let ctl = root.join("control");
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        .env("MOTIOON_DEBUG_OPENED", root.join("opened"))
        .env("HOME", &home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the editor starts");
    let mut ui = Ui {
        child,
        dir,
        ctl,
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    ui.send("redraw");
    // Its last change is in a line over the bar, and the line opens the conversation.
    ui.send("target-click nav-design");
    assert!(
        ui.try_bounds("bar-show").is_some(),
        "the kept conversation's line is not over the bar"
    );
    assert!(
        ui.try_bounds("bar-suggest:0").is_none(),
        "suggestions are drawn under the line"
    );
    // The bar itself has a way to it too, whatever the conversation's last line.
    assert!(
        ui.try_bounds("bar-history").is_some(),
        "the bar has no way to the folded conversation"
    );
    ui.send("target-click bar-show");
    assert!(
        ui.try_bounds("bar-fold").is_some(),
        "the conversation did not open"
    );
    // Its tool calls are a group, as in the editor's chat.
    assert!(
        ui.try_bounds("bar-tools:1").is_some(),
        "the tool calls are not shown as a group"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn each_placed_scene_card_shows_a_frame_of_its_range() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for c in doc["compositions"].as_array_mut().unwrap() {
                if c["id"] == main {
                    c["scenes"] =
                        json!([{"name": "Hook", "start": "0s"}, {"name": "CTA", "start": "2s"}]);
                }
            }
        },
        &[],
    );
    std::fs::write(
        ui.dir.join("storyboard.md"),
        "# Promo\n\n## Hook · 2s\n\n## CTA · 2s\n\n## Later · 1s\n",
    )
    .unwrap();
    ui.reopen(&[("left-tab", "storyboard")]);
    ui.send("redraw");
    // A placed scene has its frame's place; one not on the timeline has none.
    let hook = ui.bounds("storyboard-frame:Hook");
    assert!(hook[3] > 40.0 && hook[2] > 20.0, "{hook:?}");
    ui.bounds("storyboard-frame:CTA");
    assert!(ui.try_bounds("storyboard-frame:Later").is_none());
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_logo_is_picked_from_the_media_on_the_brand_page_and_undone() {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("motioon-logo-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = Ui::home(&dir);
    let space = home.join("motioon/Acme.motioonspace");
    std::fs::create_dir_all(space.join("projects")).unwrap();
    std::fs::create_dir_all(space.join("media")).unwrap();
    let poster = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/assets/poster.png");
    std::fs::copy(&poster, space.join("media/mark.png")).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version": 1, "name": "Acme", "media": [{"file": "mark.png", "kind": "image", "width": 270, "height": 480}]}"#,
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        format!(r#"[{{"path": "{}", "opened": 1}}]"#, space.display()),
    )
    .unwrap();
    let ctl = root.join("control");
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        .env("MOTIOON_DEBUG_OPENED", root.join("opened"))
        .env("HOME", &home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the editor starts");
    let mut ui = Ui {
        child,
        dir,
        ctl,
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    ui.send("redraw");
    let logo = || -> Value {
        serde_json::from_str::<Value>(
            &std::fs::read_to_string(space.join("workspace.json")).unwrap(),
        )
        .unwrap()["logo"]
            .clone()
    };

    // A click on a logo's place offers the workspace's images.
    ui.send("target-click nav-design");
    ui.send("target-click ds-logo:file");
    // Pressed and released as a person does, with the window drawn in between: what the
    // press does must not take the menu away before the release.
    let [x, y, w, h] = ui.bounds("ds-logo-pick:file:mark.png");
    let (x, y) = (x + w / 2., y + h / 2.);
    ui.send(&format!("mdown {x} {y}"));
    ui.send("redraw");
    ui.send(&format!("mup {x} {y}"));
    assert_eq!(logo(), json!({"file": "mark.png"}));
    ui.send("target-click ds-logo:on_dark");
    ui.send("target-click ds-logo-pick:on_dark:mark.png");
    assert_eq!(logo(), json!({"file": "mark.png", "on_dark": "mark.png"}));

    // Remove takes it away; Undo brings it back.
    ui.send("target-click ds-logo:file");
    ui.send("target-click ds-logo-remove:file");
    assert_eq!(logo(), json!({"on_dark": "mark.png"}));
    ui.send("target-click ds-undo");
    assert_eq!(logo(), json!({"file": "mark.png", "on_dark": "mark.png"}));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
#[ignore = "opens the editor and a local Node.js ACP fixture; run with --ignored"]
fn a_video_being_made_shows_each_change_and_what_the_agent_saw_and_plays_and_scrubs() {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("motioon-building-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = Ui::home(&dir);
    let space = home.join("motioon/Acme.motioonspace");
    let project = space.join("projects/promo.motioon");
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
    motioon_model::bundle::copy_project(&fixture, &project).unwrap();
    // Nothing built yet: the main composition is empty.
    let file = project.join("project.json");
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let main = doc["main"].clone();
    for c in doc["compositions"].as_array_mut().unwrap() {
        if c["id"] == main {
            c["layers"] = json!([]);
        }
    }
    std::fs::write(&file, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    std::fs::write(
        project.join("storyboard.md"),
        "# Promo\n\n## Card · 4 s\nThe card.\n",
    )
    .unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version": 1, "name": "Acme"}"#,
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        format!(r#"[{{"path": "{}", "opened": 1}}]"#, space.display()),
    )
    .unwrap();
    // The production's agent is this local adapter: it applies the batches the test releases
    // through the production's own MCP server and keeps its turn open. No provider runs.
    let adapter = motioon_agent::agents_dir(&home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME))
        .join("node_modules/@agentclientprotocol/claude-agent-acp/dist/index.js");
    std::fs::create_dir_all(adapter.parent().unwrap()).unwrap();
    std::fs::write(adapter, include_str!("fixtures/building_agent.cjs")).unwrap();
    let bin = home.join(".local/bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("claude"), "#!/bin/sh\nexit 99\n").unwrap();
    let rect = |id: &str, fill: &str, y: f64, start: &str| {
        json!({"op": "add_layer", "layer": {
            "id": id, "kind": "shape", "shape": {"type": "rect", "size": [1080, 960]},
            "fill": fill, "start": start, "transform": {"position": [540, y]}
        }})
    };
    // First the top half red, and from 2 s the bottom half blue; then the bottom half green
    // from the start. No storyboard scene is placed: an agent places them late, if at all.
    let batches = json!([
        [
            rect("red", "#ff0000", 480., "0s"),
            rect("blue", "#0000ff", 1440., "2s")
        ],
        [rect("green", "#00ff00", 1440., "0s")]
    ]);
    let control = home.join("build-control.json");
    let release = |n: usize| {
        std::fs::write(
            &control,
            json!({"release": n, "batches": batches}).to_string(),
        )
        .unwrap()
    };
    release(0);
    let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .unwrap();
    let ctl = root.join("control");
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        .env("MOTIOON_DEBUG_CANVAS", "1")
        .env("MOTIOON_DEBUG_OPENED", root.join("opened"))
        .env("HOME", &home)
        .env("PATH", path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the editor starts");
    let mut ui = Ui {
        child,
        dir,
        ctl,
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    ui.send("redraw");
    let events = home.join("build-events.jsonl");
    let wait_for = |ui: &mut Ui, what: &str, done: &dyn Fn(&mut Ui) -> bool| {
        let started = Instant::now();
        while !done(ui) {
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "{what}; the agent: {}",
                std::fs::read_to_string(&events).unwrap_or_default()
            );
            ui.send("redraw");
            std::thread::sleep(Duration::from_millis(50));
        }
    };

    ui.send("target-click project:promo");
    ui.send("target-click project-generate");
    wait_for(&mut ui, "the agent did not start building", &|_| {
        std::fs::read_to_string(&events).is_ok_and(|e| e.contains(r#""kind":"ready""#))
    });
    // The player is up on the copy the agent works in, waiting for its first layer.
    wait_for(&mut ui, "the video being made is not shown", &|ui| {
        ui.try_bounds("result-play").is_some()
    });
    let canvas = PathBuf::from(format!("{}.canvas.png", ui.ctl.display()));
    assert!(
        !canvas.exists(),
        "a frame was drawn before anything was built"
    );
    assert!(
        ui.try_bounds("result-looked").is_none(),
        "a picture is shown before the agent looked at one"
    );

    // The agent's first change shows at once, though no storyboard scene is placed.
    let pixel = |y: f64| -> [u8; 4] {
        let Ok(image) = image::open(&canvas) else {
            return [0; 4];
        };
        let image = image.to_rgba8();
        let (w, h) = image.dimensions();
        image.get_pixel(w / 2, ((h as f64) * y) as u32).0
    };
    let is = |p: [u8; 4], rgb: [u8; 3]| (0..3).all(|i| p[i].abs_diff(rgb[i]) < 40);
    release(1);
    wait_for(&mut ui, "the agent's first layers are not drawn", &|_| {
        is(pixel(0.25), [255, 0, 0])
    });
    assert!(
        !is(pixel(0.75), [0, 0, 255]),
        "the layer starting at 2 s shows at the start"
    );
    // What the agent looked at to judge it is shown beside it.
    wait_for(
        &mut ui,
        "the frame the agent looked at is not shown",
        &|ui| ui.try_bounds("result-looked").is_some(),
    );
    // Scrubbed to later in the video, the layer made for then is there.
    ui.send("target-click result-scrub 0.9 0.5");
    wait_for(&mut ui, "scrubbing does not show the later layer", &|_| {
        is(pixel(0.75), [0, 0, 255])
    });
    // It plays while it is being made.
    let knob = |ui: &mut Ui| ui.bounds("result-knob")[0];
    ui.send("target-click result-scrub 0.05 0.5");
    let start = knob(&mut ui);
    ui.send("key space");
    ui.send("frames 20");
    assert!(
        knob(&mut ui) > start + 5.,
        "the video being made does not play"
    );
    ui.send("key space");

    // The agent's next change shows too, without the person doing anything.
    ui.send("target-click result-scrub 0.05 0.5");
    release(2);
    wait_for(&mut ui, "the agent's next change is not drawn", &|_| {
        is(pixel(0.75), [0, 255, 0])
    });
    assert!(
        is(pixel(0.25), [255, 0, 0]),
        "what was built before is still shown"
    );
    let record = std::fs::read_to_string(
        motioon_model::productions::list(&project)
            .first()
            .map(|(dir, _)| motioon_model::productions::record_file(dir))
            .unwrap(),
    )
    .unwrap();
    assert!(
        record.contains(r#""phase": "building""#) || record.contains(r#""phase":"building""#),
        "the video is still being made: {record}"
    );
    drop(ui);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_made_video_is_played_live_in_each_format_and_one_format_downloaded() {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("motioon-result-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = Ui::home(&dir);
    let prefs = home
        .join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
        .join("ui.json");
    let space = home.join("motioon/Acme.motioonspace");
    let project = space.join("projects/promo.motioon");
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
    motioon_model::bundle::copy_project(&fixture, &project).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version": 1, "name": "Acme"}"#,
    )
    .unwrap();
    std::fs::write(
        project.join("storyboard.md"),
        "# Promo\n\n## Card · 4 s\nThe card.\n",
    )
    .unwrap();
    // A production the agent finished: its edit is the fixture, nothing rendered.
    let made = project.join("productions/20261113-090000");
    motioon_model::bundle::copy_project(&fixture, &made.join("edit.motioon")).unwrap();
    let edit = made.join("edit.motioon");
    let fingerprint = {
        let loaded = motioon_model::Loaded::open(&edit).unwrap();
        motioon_model::productions::review_fingerprint(&loaded.project, loaded.inherited(), &edit)
    };
    let record = json!({
        "id": "20261113-090000", "phase": "done", "started": 1, "finished": 2,
        "bundle": made.join("edit.motioon"),
        "formats": [
            {"id": "9x16", "label": "Instagram Story", "width": 1080, "height": 1920, "layout_issues": 0, "layout": "", "overrides": 0},
            {"id": "1x1", "label": "X / Twitter Post", "width": 1080, "height": 1080, "layout_issues": 0, "layout": "", "overrides": 3}
        ],
        "agent": {"kind": "Claude", "tool_calls": 12},
        "motion_review": {
            "fingerprint": fingerprint, "composition": "main", "from": "0s", "to": "6s",
            "formats": ["9x16", "1x1"], "missing": [], "samples": [], "editorial": [],
            "findings": vec![json!({
                "kind": "reading_time", "format": "9x16", "at": "1.6166666667s", "layers": [],
                "detail": "The headline is on screen for less than a second, leaving too little time to read the whole sentence before the next scene begins."
            }); 12]
        }
    });
    std::fs::write(
        made.join("production.json"),
        serde_json::to_string_pretty(&record).unwrap(),
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        format!(r#"[{{"path": "{}", "opened": 1}}]"#, space.display()),
    )
    .unwrap();
    let ctl = root.join("control");
    let saved = root.join("downloads");
    std::fs::create_dir_all(&saved).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        .env("MOTIOON_DEBUG_OPENED", root.join("opened"))
        .env("MOTIOON_DEBUG_SAVE_DIR", &saved)
        .env("MOTIOON_DEBUG_PROMPT_ANSWER", "0")
        .env("MOTIOON_DEBUG_TRASH", root.join("trash"))
        .env("HOME", &home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the editor starts");
    let mut ui = Ui {
        child,
        dir,
        ctl,
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    ui.send("redraw");

    // The project opens with its video: a tab per format, played from the edit.
    ui.send("target-click project:promo");
    ui.bounds("result-tab:9x16");
    ui.bounds("result-tab:1x1");
    // The player fits the window (720 high) above the agent bar's room (150): the page
    // does not scroll. Its card ends 16 below the play button.
    ui.send("redraw");
    let [_, y, _, h] = ui.bounds("result-play");
    assert!(
        y + h + 16. <= 720. - 150. + 1.,
        "the player runs under the agent bar: its controls end at {}",
        y + h
    );

    let knob = |ui: &mut Ui| ui.bounds("result-knob")[0];
    // Reach the end of Checks without moving the player, then use a finding's Preview.
    let player = ui.bounds("result-scrub");
    let settings = ui.bounds("dl-fps:30");
    ui.send("target-wheel dl-fps:30 -5000");
    let [x, y, w, h] = ui.bounds("motion-detail-11");
    assert!(h >= 34., "the check description must wrap");
    assert!(y + h <= 571., "the last check stops above the agent bar");
    let [fx, _, fw, _] = ui.bounds("motion-fix-11");
    assert!(fx + fw <= x + w + 1., "Fix must fit inside the Checks card");
    assert_eq!(
        ui.bounds("result-scrub"),
        player,
        "scrolling Checks must leave the player in place"
    );
    ui.send("target-click motion-preview-11");
    let duration = motioon_model::Loaded::open(&edit)
        .unwrap()
        .project
        .main_composition()
        .unwrap()
        .duration
        .as_secs_f64();
    let [x, _, w, _] = ui.bounds("result-scrub");
    let expected = x + w * 1.6166666667 / duration;
    let actual = knob(&mut ui) + 6.;
    assert!(
        (actual - expected).abs() < 3.,
        "Preview must seek to the finding's time: {actual} instead of {expected}"
    );
    ui.send(&format!(
        "wheel {} {} 5000",
        settings[0] + 8.,
        player[1] - 100.
    ));
    assert_eq!(
        ui.bounds("dl-fps:30"),
        settings,
        "the sidebar can scroll back to its settings"
    );

    ui.send("target-click result-scrub 0 0.5");

    // Space plays and pauses, as in a player; ⇧space plays from the start.
    let start = knob(&mut ui);
    let controls = ui.bounds("result-play");
    let scrub = ui.bounds("result-scrub");
    ui.send("key space");
    ui.send("frames 20");
    let moved = knob(&mut ui);
    assert!(
        moved > start + 5.,
        "space did not play: the playhead is at {moved}, it was at {start}"
    );
    assert_eq!(
        ui.bounds("result-play"),
        controls,
        "playing must keep the controls in place"
    );
    assert_eq!(
        ui.bounds("result-scrub"),
        scrub,
        "playing must keep the scrub track in place"
    );
    ui.send("key space");
    ui.send("frames 2");
    let paused = knob(&mut ui);
    ui.send("frames 20");
    assert_eq!(knob(&mut ui), paused, "space again did not pause");
    ui.send("key shift-space");
    ui.send("key space");
    ui.send("frames 2");
    assert!(
        knob(&mut ui) < paused - 5.,
        "⇧space did not go back to the start"
    );

    // Scrubbing (off in a driven editor): on, the moment under the pointer is shown over the
    // time bar and the scenes; off them, the playhead's own comes back; a press keeps one.
    let home = knob(&mut ui);
    ui.send("target-move result-scrub 0.75 0.5");
    assert!((knob(&mut ui) - home).abs() < 1., "it scrubbed while off");
    ui.send("target-click result-scrubbing");
    ui.send("target-move result-scrub 0.75 0.5");
    let [bx, _, bw, _] = ui.bounds("result-scrub");
    let shown = knob(&mut ui);
    // The knob's box starts half its width (6) before the moment it marks.
    assert!(
        (shown + 6. - (bx + bw * 0.75)).abs() < 3.,
        "the frame under the pointer is not shown: knob at {shown}, home {home}, bar {bx}+{bw}"
    );
    ui.send("target-move result-tab:9x16");
    assert!(
        (knob(&mut ui) - home).abs() < 1.,
        "the playhead did not come back"
    );
    ui.send("target-move result-strip 0.5 0.5");
    assert!((knob(&mut ui) - home).abs() > 3., "the scenes do not scrub");
    ui.send("target-click result-strip 0.5 0.5");
    ui.send("target-move result-tab:9x16");
    let kept = knob(&mut ui);
    assert!(
        (kept - home).abs() > 3.,
        "a press over the scenes did not keep the moment"
    );
    ui.send("target-click result-scrub");
    ui.send("target-click result-tab:1x1");

    // The format's safe area is shown over the frame as in the editor, with its menu at the
    // card's top right: hidden (the editor's choice too), a platform's chosen (a change of
    // the made video's edit), its UI drawn over the frame.
    ui.send("target-click result-safe");
    ui.send("target-click result-safe-hide");
    assert!(
        pref(&prefs, "show_safe") == json!(false),
        "the safe area was not hidden"
    );
    ui.send("target-click result-tab:9x16");
    let edit = made.join("edit.motioon/project.json");
    let before = std::fs::read_to_string(&edit).unwrap();
    ui.send("target-click result-safe");
    ui.send("target-click result-safe:tiktok");
    assert!(
        pref(&prefs, "show_safe") == json!(true),
        "choosing a platform did not show the safe area"
    );
    assert_ne!(
        std::fs::read_to_string(&edit).unwrap(),
        before,
        "the platform's safe area was not set in the edit"
    );
    ui.send("target-click result-safe");
    ui.send("target-click result-safe-ui");
    assert!(
        pref(&prefs, "reel_ui") == json!(true),
        "the platform's UI was not turned on"
    );
    ui.bounds("result-platform-ui");
    // The menu is as wide as its longest platform name, which stays on one line inside it.
    ui.send("target-click result-tab:1x1");
    ui.send("target-click result-safe");
    let [_, _, w, h] = ui.bounds("result-safe:square");
    assert!(w > 300. && h < 40., "the square post row is {w}×{h}");
    // As on the web: ↓ goes into the menu, to Hide, and Enter chooses it.
    ui.send("key down");
    ui.send("key enter");
    ui.send("redraw");
    assert!(
        pref(&prefs, "show_safe") == json!(false),
        "Enter on Hide did not hide the safe area"
    );
    assert!(
        ui.try_bounds("result-safe:square").is_none(),
        "choosing closes the menu"
    );
    // ↓ twice: past Hide to the post, which Enter shows again.
    ui.send("target-click result-safe");
    ui.send("key down");
    ui.send("key down");
    ui.send("key enter");
    ui.send("redraw");
    assert!(
        pref(&prefs, "show_safe") == json!(true),
        "Enter on the post did not choose it"
    );
    ui.send("target-click result-play");
    ui.send("target-click result-play");
    assert!(!made.join("renders").exists(), "watching made no file");

    // The frame at the playhead goes with the next message to the agent.
    ui.send("target-click result-frame");
    ui.bounds("bar-image-off:0");
    ui.send("target-click bar-image-off:0");

    // Every format is ticked for the download at first: with 9:16 unticked, it makes the
    // square one a file, and only that one.
    ui.send("target-click dl-format:9x16");
    ui.send("target-click result-download");
    let started = Instant::now();
    let file = saved.join("Test-projesi-tum-ozellikler-1x1.mp4");
    let file = loop {
        let found: Vec<PathBuf> = std::fs::read_dir(&saved)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "mp4"))
            .collect();
        let record: Value =
            serde_json::from_str(&std::fs::read_to_string(made.join("production.json")).unwrap())
                .unwrap();
        if record["formats"][1]["exported"].is_string() {
            break PathBuf::from(record["formats"][1]["exported"].as_str().unwrap());
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "not exported: {found:?} (expected like {})",
            file.display()
        );
        std::thread::sleep(Duration::from_millis(200));
    };
    assert!(
        file.starts_with(&saved) && file.to_string_lossy().ends_with("-1x1.mp4"),
        "{}",
        file.display()
    );
    assert_eq!(
        std::fs::read_dir(&saved).unwrap().count(),
        1,
        "one format, one file"
    );

    let before_add = ui.bounds("result-knob")[0];
    ui.send("target-click preview-add-format");
    ui.send("target-click preview-format:4x5");
    ui.send("redraw");
    ui.bounds("result-tab:4x5");
    ui.bounds("dl-format:4x5");
    assert_eq!(
        ui.bounds("result-knob")[0],
        before_add,
        "adding a format should keep the playhead"
    );
    let updated = motioon_model::productions::Record::load(&made).unwrap();
    assert!(
        updated
            .formats
            .iter()
            .any(|f| f.id == "4x5" && !f.layout.is_empty())
    );
    assert!(
        updated
            .formats
            .iter()
            .any(|f| f.id == "1x1" && f.exported.as_ref() == Some(&file))
    );
    // Its switch in the same menu turns it off again.
    ui.send("target-click preview-format:4x5");
    ui.send("redraw");
    assert!(
        ui.try_bounds("result-tab:4x5").is_none(),
        "turning the format off removes its tab"
    );
    // Tab goes from the Width box to the Height box (and stays in the menu).
    ui.send("target-click preview-format-width");
    ui.send("type 640");
    ui.send("key tab");
    ui.send("type 480");
    ui.send("target-click preview-format-custom-add");
    ui.send("redraw");
    ui.bounds("result-tab:640x480");
    ui.send("key escape");

    // A later failure explains why this earlier version is shown, without running out
    // of the window or hiding the recovery sentence beyond its right edge.
    let failed = project.join("productions/20261113-100000");
    std::fs::create_dir_all(&failed).unwrap();
    std::fs::write(failed.join("production.json"), json!({
        "id": "20261113-100000", "phase": "failed", "started": 3, "finished": 4,
        "bundle": failed.join("work.motioon"), "formats": [],
        "error": "the agent hit an error (the connection was interrupted before the requested changes were complete) before the video was done. Make it again from the storyboard."
    }).to_string()).unwrap();
    ui.send("redraw");
    let [x, _, w, h] = ui.bounds("result-failure");
    assert!(
        x >= 24. && x + w <= 1080. - 24. + 1.,
        "the failure message runs past the page edge"
    );
    assert!(h >= 56., "the long error did not wrap onto another line");

    // A version is deleted from the version menu, after asking: to the Trash, the project stays.
    ui.send("target-click result-versions");
    ui.send("target-click version-delete:0");
    assert!(
        !made.exists() && root.join("trash/20261113-090000/production.json").is_file(),
        "the version is in the Trash"
    );
    assert!(project.join("project.json").is_file(), "the project stays");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_story_preview_opens_in_the_editor_at_its_format_and_moment() {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("motioon-toeditor-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = Ui::home(&dir);
    let space = home.join("motioon/Acme.motioonspace");
    let project = space.join("projects/promo.motioon");
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
    motioon_model::bundle::copy_project(&fixture, &project).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version": 1, "name": "Acme"}"#,
    )
    .unwrap();
    // The made edit: YouTube (16:9) is the main format, so Instagram Story (9:16) is a
    // format of its own whose changes stay its own.
    let made = project.join("productions/20261113-090000");
    let edit = made.join("edit.motioon");
    motioon_model::bundle::copy_project(&fixture, &edit).unwrap();
    let file = edit.join("project.json");
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    doc["formats"].as_array_mut().unwrap().insert(
        0,
        json!({"id": "16x9", "name": "YouTube", "width": 1920, "height": 1080}),
    );
    // Two scenes, for the strip under the player.
    let main = doc["main"].clone();
    for c in doc["compositions"].as_array_mut().unwrap() {
        if c["id"] == main {
            c["scenes"] = json!([{"name": "One", "start": "0s"}, {"name": "Two", "start": "1.5s"}]);
        }
    }
    // A third scene of the storyboard not built yet: it waits in the strip, after the two.
    std::fs::write(
        edit.join("storyboard.md"),
        "# Promo\n\n## One · 1.5s\n\n## Two · 2.5s\n\n## Three · 1s\n",
    )
    .unwrap();
    std::fs::write(&file, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    let record = json!({
        "id": "20261113-090000", "phase": "done", "started": 1, "finished": 2, "bundle": edit,
        "formats": [
            {"id": "16x9", "label": "YouTube Video", "width": 1920, "height": 1080},
            {"id": "9x16", "label": "Instagram Story", "width": 1080, "height": 1920}
        ]
    });
    std::fs::write(
        made.join("production.json"),
        serde_json::to_string_pretty(&record).unwrap(),
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        format!(r#"[{{"path": "{}", "opened": 1}}]"#, space.display()),
    )
    .unwrap();
    let opened = root.join("opened");
    let ctl = root.join("control");
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        .env("MOTIOON_DEBUG_OPENED", &opened)
        .env("HOME", &home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the editor starts");
    // (A `Ui` removes its folder's parent when dropped: this one's is a folder of its own.)
    let mut start = Ui {
        child,
        dir: root.join("start/none"),
        ctl,
        batches: 0,
        code_batches: 0,
    };
    start.wait_for_window();
    start.send("redraw");

    // The Story tab, its middle (2 s of 4), then Open in editor.
    start.send("target-click project:promo");
    start.send("target-click result-tab:9x16");
    // Where the player is, read from what Open in editor here passes on.
    let at = |start: &mut Ui| -> String {
        let _ = std::fs::remove_file(&opened);
        start.send("target-click project-open-editor");
        let lines: Vec<String> = std::fs::read_to_string(&opened)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        lines[4].clone()
    };
    assert!(
        start.try_bounds("result-scene:2").is_some(),
        "the scene not built yet is in the strip"
    );
    // A scene of the strip goes to its start; the bar follows a drag; play from the start
    // goes back to 0.
    start.send("target-click result-scene:1");
    assert_eq!(at(&mut start), "1.500");
    start.send("target-drag result-scrub 0.1 0.5 0.75 0.5");
    assert_eq!(at(&mut start), "3.000");
    start.send("target-click result-restart");
    start.send("target-click result-play");
    assert!(
        at(&mut start).parse::<f64>().unwrap() < 1.0,
        "played from the start"
    );
    start.send("target-click result-scrub");
    start.send("target-click project-open-editor");
    let lines: Vec<String> = std::fs::read_to_string(&opened)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(
        std::fs::canonicalize(&lines[0]).unwrap(),
        std::fs::canonicalize(&edit).unwrap()
    );
    assert_eq!(lines[1..], ["--format", "9x16", "--at", "2.000"]);
    // The title's Open in editor opens the same: the video, not the project it was made from.
    std::fs::remove_file(&opened).unwrap();
    start.send("target-click project-open-editor");
    let top: Vec<String> = std::fs::read_to_string(&opened)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(top, lines);
    drop(start);

    // The editor, started as the start screen starts it.
    let ctl = root.join("control-editor");
    let reopened = root.join("reopened");
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .args(&lines)
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        .env("MOTIOON_DEBUG_OPENED", &reopened)
        .env("HOME", &home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the editor starts");
    let mut ui = Ui {
        child,
        dir: edit.clone(),
        ctl,
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    ui.send("redraw");
    ui.send("redraw");
    // At 2 s: the button (from 1.4 s) is on the canvas, which it is not at the start.
    ui.bounds("layer:cta");

    // A change made here is the Story's own; the YouTube one stays as it was.
    let story = || -> Vec<Value> {
        let doc: Value =
            serde_json::from_str(&std::fs::read_to_string(edit.join("project.json")).unwrap())
                .unwrap();
        let f = doc["formats"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == "9x16")
            .unwrap()
            .clone();
        f["overrides"].as_array().cloned().unwrap_or_default()
    };
    // Where the two layers under the click are in the main format, as numbers (saving
    // writes 540 as 540.0).
    let places = || -> Vec<String> {
        ["card", "title"]
            .iter()
            .map(|id| {
                ui_layer(&edit, id)["transform"]["position"]
                    .to_string()
                    .replace(".0", "")
            })
            .collect()
    };
    let layers_before = places();
    let before = story();
    ui.send("layer-click card");
    ui.send("key up");
    let after = story();
    assert!(
        after.len() > before.len() || after != before,
        "the Story got its own value: {after:?}"
    );
    assert_eq!(places(), layers_before, "the main format did not change");
    ui.send("key cmd-z");
    assert_eq!(story(), before, "undone");

    // Closing the editor goes back to the start screen, on the project the video was made from.
    // (The window is gone after it: nothing says the command was handled.)
    std::fs::write(&ui.ctl, "key cmd-w\n").unwrap();
    let started = Instant::now();
    while !reopened.exists() {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "closing the editor did not go back to the start screen"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(100));
    let back: Vec<String> = std::fs::read_to_string(&reopened)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    let project = edit
        .ancestors()
        .skip(1)
        .find(|a| a.extension().is_some_and(|e| e == "motioon"))
        .unwrap()
        .to_path_buf();
    assert_eq!(back[..2], ["".to_string(), "--show".to_string()]);
    assert_eq!(
        std::fs::canonicalize(&back[2]).unwrap(),
        std::fs::canonicalize(project).unwrap()
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// A layer of the main composition of the bundle at `bundle`, as saved.
fn ui_layer(bundle: &std::path::Path, id: &str) -> Value {
    let doc: Value =
        serde_json::from_str(&std::fs::read_to_string(bundle.join("project.json")).unwrap())
            .unwrap();
    let main = doc["main"].clone();
    let comp = doc["compositions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == main)
        .unwrap()
        .clone();
    comp["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["id"] == id)
        .unwrap()
        .clone()
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn components_and_skills_are_forked_from_the_library_and_removed_on_the_workspace_screen() {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("motioon-library-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = Ui::home(&dir);
    let space = home.join("motioon/Acme.motioonspace");
    std::fs::create_dir_all(space.join("projects")).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version": 1, "name": "Acme"}"#,
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        format!(r#"[{{"path": "{}", "opened": 1}}]"#, space.display()),
    )
    .unwrap();
    let ctl = root.join("control");
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        .env("MOTIOON_DEBUG_OPENED", root.join("opened"))
        .env("HOME", &home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the editor starts");
    let mut ui = Ui {
        child,
        dir,
        ctl,
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    ui.send("redraw");

    // The app library is beside the workspace's own components.
    ui.send("target-click nav-components");
    ui.send("target-click nav-library");
    // A card opens its item in the item view over the page: a component plays there, with
    // what there is to know about it and its Fork beside it.
    ui.send("target-click library:quote");
    ui.bounds("component-large-picture");
    ui.bounds("library-detail-fork:quote");
    ui.send("key escape");
    assert!(ui.try_bounds("component-large-picture").is_none());
    ui.send("target-click library:lower-third");
    ui.bounds("component-large-picture");
    ui.bounds("library-detail-fork:lower-third");
    // The view goes through the page's items: the arrow beside it, and ← back.
    ui.send("target-click component-large-next");
    assert!(
        ui.try_bounds("library-detail-fork:lower-third").is_none(),
        "the next item is open"
    );
    ui.bounds("item-view-side");
    ui.send("key left");
    ui.bounds("library-detail-fork:lower-third");
    // A press on its progress bar moves the playhead, and leaves the view open.
    ui.send("target-click component-large-seek");
    ui.bounds("component-large-picture");
    ui.send("key escape");
    // A card's own Fork takes it in without opening it.
    ui.send("target-click library-fork:lower-third");
    assert!(ui.try_bounds("item-view-side").is_none());
    ui.send("target-click library-fork:how-to");
    assert!(space.join("components/lower-third.json").is_file());
    assert!(
        std::fs::read_to_string(space.join("skills/how-to/SKILL.md"))
            .unwrap()
            .contains("numbered")
    );
    let doc: Value =
        serde_json::from_str(&std::fs::read_to_string(space.join("workspace.json")).unwrap())
            .unwrap();
    assert_eq!(doc["components"][0]["forked_from"], "lower-third@1");
    // A skill opens in the view too: its text, and its place in the workspace beside it.
    ui.send("target-click library:how-to");
    ui.bounds("item-view-text");
    ui.send("key escape");

    // On its own page a click on its card plays it in the view, as high as the window
    // (720) leaves room for, its first format being 9:16.
    ui.send("target-click nav-components");
    ui.send("target-click ws-component:lower-third");
    let [_, _, w, h] = ui.bounds("component-large-picture");
    assert!(h >= 400., "the large view is {w}×{h}");
    ui.send("target-click component-large-play");
    // What it is shown on is chosen there (a click on it does not close the view).
    ui.send("target-click component-ground:checker");
    ui.bounds("component-large-picture");
    ui.send("key escape");
    assert!(ui.try_bounds("component-large-picture").is_none());
    ui.send("target-click ws-component:lower-third");
    ui.bounds("component-large-picture");
    // The only component of the workspace has nothing to go to.
    assert!(ui.try_bounds("component-large-next").is_none());
    // A press beside it closes it.
    let [x, y, _, h] = ui.bounds("component-large-picture");
    ui.send(&format!("click {} {}", x - 60., y + h / 2.));
    assert!(
        ui.try_bounds("component-large-picture").is_none(),
        "a press beside the large view closes it"
    );

    // Taken out from its view, its file goes and the view closes.
    ui.send("target-click ws-component:lower-third");
    ui.send("target-click ws-component-remove:lower-third");
    assert!(!space.join("components/lower-third.json").exists());
    assert!(ui.try_bounds("component-large-picture").is_none());
    ui.send("target-click nav-skills");
    ui.send("target-click ws-skill-remove:how-to");
    assert!(!space.join("skills/how-to").join("SKILL.md").exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn finishing_canvas_text_returns_shortcuts_to_the_document() {
    let mut ui = Ui::open(|_| {}, &[]);
    ui.send("layer-dblclick title");
    ui.send("type Hello");
    // Typing is on the canvas only: nothing is written until Enter.
    assert_eq!(
        ui.layer("title")["text"],
        "motioon",
        "nothing is written while typing"
    );
    ui.send("key enter");
    assert_eq!(ui.layer("title")["text"], "Hello");

    // No extra click: Enter has ended typing, so these are document undo and redo.
    ui.send("key cmd-z");
    assert_eq!(ui.layer("title")["text"], "motioon");
    ui.send("key cmd-shift-z");
    assert_eq!(ui.layer("title")["text"], "Hello");

    ui.send("layer-dblclick title");
    ui.send("type Discard this");
    ui.send("key escape");
    assert_eq!(ui.layer("title")["text"], "Hello");
    ui.send("key cmd-z");
    assert_eq!(ui.layer("title")["text"], "motioon");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn finishing_a_number_edit_returns_shortcuts_without_breaking_tab() {
    let mut ui = Ui::open(|_| {}, &[("inspector-scroll", "0")]);
    let position = |ui: &Ui| {
        let layer = ui.layer("title");
        let p = &layer["transform"]["position"];
        [p[0].as_f64().unwrap(), p[1].as_f64().unwrap()]
    };
    let original = position(&ui);
    ui.send("target-click field-value-transform.position-Some(0)");
    ui.send("type 420");
    ui.send("key enter");
    assert_eq!(position(&ui)[0], 420.0);
    ui.send("key cmd-z");
    assert_eq!(position(&ui), original);
    ui.send("key cmd-shift-z");
    assert_eq!(position(&ui)[0], 420.0);

    ui.send("target-click field-value-transform.position-Some(0)");
    ui.send("type 460");
    ui.send("key escape");
    assert_eq!(position(&ui)[0], 420.0);
    ui.send("key cmd-z");
    assert_eq!(position(&ui), original);

    // Moving to another input keeps its focus; Enter then finishes that edit.
    ui.send("target-click field-value-transform.position-Some(0)");
    ui.send("type 440");
    ui.send("key tab");
    ui.send("type 500");
    ui.send("key enter");
    assert_eq!(position(&ui), [440.0, 500.0]);
    ui.send("key cmd-z");
    assert_eq!(position(&ui), [440.0, original[1]]);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn an_inspector_number_steps_with_the_arrow_keys_and_stays_open() {
    let mut ui = Ui::open(|_| {}, &[("inspector-scroll", "0")]);
    let x = |ui: &Ui| {
        ui.layer("title")["transform"]["position"][0]
            .as_f64()
            .unwrap()
    };
    let original = x(&ui);
    ui.send("target-click field-value-transform.position-Some(0)");
    ui.send("key up");
    assert_eq!(x(&ui), original + 1.0, "↑ adds one");
    ui.send("key shift-up");
    assert_eq!(x(&ui), original + 11.0, "⇧↑ adds ten");
    ui.send("key alt-down");
    assert!(
        (x(&ui) - (original + 10.9)).abs() < 1e-9,
        "⌥↓ takes a tenth off"
    );
    ui.send("key down");
    assert!((x(&ui) - (original + 9.9)).abs() < 1e-9, "↓ takes one off");
    // The field stayed open: what is typed replaces the stepped value.
    ui.send("type 300");
    ui.send("key enter");
    assert_eq!(x(&ui), 300.0);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn escape_closes_a_caption_menu_before_deselecting_the_layer() {
    let mut ui = Ui::open(
        |_| {},
        &[("inspector-scroll", "0"), ("left-tab", "captions")],
    );
    for (picker, row) in [
        ("captions-source", "captions-source-all"),
        ("captions-language", "captions-lang-auto"),
    ] {
        ui.send(&format!("target-click {picker}"));
        assert!(ui.try_bounds(row).is_some(), "the menu opened");
        ui.send("key escape");
        assert!(ui.try_bounds(row).is_none(), "Escape closed the menu");
        assert!(
            ui.try_bounds("field-value-transform.position-Some(0)")
                .is_some(),
            "the selected layer stayed selected"
        );
    }
    ui.send("key escape");
    assert!(
        ui.try_bounds("field-value-transform.position-Some(0)")
            .is_none(),
        "the next Escape deselects"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn escape_from_popup_inputs_restores_document_shortcuts() {
    let mut ui = Ui::open(|_| {}, &[]);
    let layers = |ui: &Ui| {
        ui.project()["compositions"][0]["layers"]
            .as_array()
            .unwrap()
            .len()
    };
    let count = layers(&ui);
    let font = ui.layer("title")["font"].clone();
    ui.send("target-click font-family");
    ui.send("type Arial");
    ui.send("key escape");
    assert!(ui.try_bounds("font-search").is_none());
    assert_eq!(ui.layer("title")["font"], font);
    ui.send("key cmd-d");
    assert_eq!(
        layers(&ui),
        count + 1,
        "the shortcut reached the document after font search closed"
    );
    ui.send("key cmd-z");

    ui.send("layer-click title");
    ui.send("target-click format-add");
    let formats = ui.project()["formats"].clone();
    ui.send("target-click format-width");
    ui.send("type 777");
    ui.send("key escape");
    assert!(ui.try_bounds("format-width").is_none());
    assert_eq!(ui.project()["formats"], formats);
    ui.send("key cmd-d");
    assert_eq!(
        layers(&ui),
        count + 1,
        "the shortcut reached the document after custom size closed"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_drag_on_a_color_track_is_one_undo_step() {
    let mut ui = Ui::open(
        |_| {},
        &[("select", "card"), ("color-picker", "fills.0.color")],
    );
    // A fill is written as `fill` until it is edited, and as a list of paints after.
    let color = |ui: &Ui| {
        let layer = ui.layer("card");
        layer["fills"][0]["color"]
            .as_str()
            .or(layer["fill"].as_str())
            .unwrap_or_default()
            .to_string()
    };
    for _ in 0..4 {
        ui.send("redraw");
    }
    assert!(ui.try_bounds("color-picker").is_some(), "the picker opened");
    let original = color(&ui);
    assert_eq!(original, "#18181b");

    // The hue track: a drag across it changes the color, a single undo takes it back.
    ui.send("target-drag color-hue 0.1 0.5 0.6 0.5");
    let hued = color(&ui);
    assert_ne!(hued, original);
    assert_eq!(hued.len(), 7, "the hue leaves the opacity alone: {hued}");
    ui.send("key cmd-z");
    assert_eq!(color(&ui), original);

    // The opacity track: down to about a third, one step as well.
    ui.send("target-drag color-alpha 0.9 0.5 0.3 0.5");
    let faded = color(&ui);
    let alpha = u8::from_str_radix(faded.get(7..9).unwrap_or("ff"), 16).unwrap();
    assert!((60..=110).contains(&alpha), "{faded}");
    ui.send("key cmd-z");
    assert_eq!(color(&ui), original);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_pick_in_the_background_color_is_one_undo_step() {
    let mut ui = Ui::open(
        |_| {},
        &[
            ("select", ""),
            ("left-tab", "background"),
            ("color-picker", "fill.color"),
        ],
    );
    let background = |ui: &Ui| {
        let project = ui.project();
        let main = project["compositions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == project["main"])
            .unwrap()
            .clone();
        main["background"].clone()
    };
    for _ in 0..4 {
        ui.send("redraw");
    }
    assert!(ui.try_bounds("color-picker").is_some(), "the picker opened");
    let original = background(&ui);

    // A pick in the square colors the composition's background, and one undo takes it back.
    ui.send("target-drag color-sv 0.9 0.1 0.3 0.6");
    let picked = background(&ui);
    assert_ne!(picked, original, "{picked}");
    ui.send("key cmd-z");
    assert_eq!(background(&ui), original);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_color_track_colors_selected_canvas_text_without_ending_the_edit() {
    let mut ui = Ui::open(|_| {}, &[]);
    ui.send("layer-dblclick title");
    ui.send("target-click pick-color");
    ui.send("target-drag color-hue 0.2 0.5 0.5 0.5");
    let spans = ui.layer("title")["spans"].clone();
    assert_eq!(spans[0]["match"], "motioon", "{spans}");
    assert!(spans[0]["color"].is_string(), "{spans}");
    assert!(
        ui.try_bounds("pick-color").is_some(),
        "text editing stays open"
    );
    // A second drag still reaches the track.
    ui.send("target-drag color-alpha 0.9 0.5 0.4 0.5");
    let faded = ui.layer("title")["spans"][0]["color"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert_eq!(faded.len(), 9, "{faded}");
    ui.send("key escape");
    assert!(ui.try_bounds("color-picker").is_none());
    assert!(
        ui.try_bounds("pick-color").is_some(),
        "Escape closes the picker first"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn escape_closes_the_color_popup_before_cancelling_canvas_text() {
    let mut ui = Ui::open(|_| {}, &[]);
    let text = ui.layer("title")["text"].clone();
    ui.send("layer-dblclick title");
    ui.send("target-click pick-color");
    assert!(ui.try_bounds("color-picker").is_some());
    ui.send("key escape");
    assert!(ui.try_bounds("color-picker").is_none());
    assert!(
        ui.try_bounds("pick-color").is_some(),
        "text editing stays open behind the popup"
    );
    ui.send("key escape");
    assert!(ui.try_bounds("pick-color").is_none());
    assert_eq!(ui.layer("title")["text"], text);
    let count = ui.project()["compositions"][0]["layers"]
        .as_array()
        .unwrap()
        .len();
    ui.send("key cmd-d");
    assert_eq!(
        ui.project()["compositions"][0]["layers"]
            .as_array()
            .unwrap()
            .len(),
        count + 1
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_narrow_editor_keeps_playback_above_the_editing_controls() {
    let mut ui = Ui::open(|_| {}, &[("MOTIOON_DEBUG_WINDOW", "960x620")]);
    ui.assert_compact_viewport();
    let playback = ui.bounds("footer-playback");
    let edits = ui.bounds("footer-edits");
    let actions = ui.bounds("footer-actions");
    assert!(
        playback[1] + playback[3] <= actions[1],
        "playback and actions overlap: {playback:?}, {actions:?}"
    );
    assert!(
        edits[0] + edits[2] <= actions[0],
        "editing and history controls overlap: {edits:?}, {actions:?}"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_project_opens_again_at_the_window_size_it_was_left_at() {
    let mut ui = Ui::open(|_| {}, &[]);
    // The editor keeps its window's place in the project after half a second of quiet.
    let state = ui.dir.join(".cache/editor.json");
    let started = Instant::now();
    let saved = loop {
        ui.send("redraw");
        let read = std::fs::read_to_string(&state)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.get("window").cloned());
        if let Some(window) = read {
            break window;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the window's place was not kept"
        );
        std::thread::sleep(Duration::from_millis(200));
    };
    // Left at another size (on the same display): it opens at that size.
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&state).unwrap()).unwrap();
    doc["window"] = json!({"x": saved["x"], "y": saved["y"], "w": 1100, "h": 700});
    std::fs::write(&state, doc.to_string()).unwrap();
    ui.reopen(&[]);
    assert_eq!(ui.viewport(), [1100., 700.]);
}

#[test]
#[ignore = "opens the editor (background windows); run with --ignored"]
fn opening_the_same_project_returns_to_its_editor_and_undo_history() {
    let root = std::env::temp_dir().join(format!("motioon-reuse-editor-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let home = Ui::home(&root.join("none"));
    let space = home.join("motioon/Acme.motioonspace");
    let project = space.join("projects/promo.motioon");
    motioon_model::bundle::copy_project(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon"),
        &project,
    )
    .unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version":1,"name":"Acme"}"#,
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        serde_json::to_string(&json!([{"path": space, "opened": 1}])).unwrap(),
    )
    .unwrap();
    let ctl = root.join("control");
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        .env("HOME", home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut ui = Ui {
        child,
        dir: project,
        ctl: ctl.clone(),
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    ui.send("redraw");
    let count = |ui: &mut Ui| -> usize {
        ui.send("windows");
        std::fs::read_to_string(format!("{}.windows", ctl.display()))
            .unwrap()
            .parse()
            .unwrap()
    };
    assert_eq!(count(&mut ui), 1);
    ui.send("target-click project:promo");
    ui.send("target-click project-open-editor");
    assert_eq!(
        count(&mut ui),
        2,
        "the workspace stays open beside the editor"
    );
    let editor_ctl = PathBuf::from(format!("{}.editor", ctl.display()));
    let editor_done = PathBuf::from(format!("{}.done", editor_ctl.display()));
    let send_editor = |command: &str| {
        for command in [command, "redraw", "redraw"] {
            let before = std::fs::read_to_string(&editor_done)
                .unwrap()
                .parse::<u64>()
                .unwrap();
            std::fs::write(&editor_ctl, format!("{command}\n")).unwrap();
            let start = Instant::now();
            loop {
                let handled = std::fs::read_to_string(&editor_done)
                    .ok()
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(before);
                if handled > before {
                    break;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(15),
                    "editor did not handle {command}"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    };
    send_editor("layer-click title");
    send_editor("key backspace");
    assert!(
        ui.layer("title").is_null(),
        "the editor changed the same project"
    );
    ui.send("target-click project-open-editor");
    assert_eq!(count(&mut ui), 2, "opening it again reuses the editor");
    send_editor("key cmd-z");
    assert!(
        !ui.layer("title").is_null(),
        "the existing editor's undo history survives"
    );
    ui.send("target-click nav-media");
    assert!(
        ui.try_bounds("project-open-editor").is_none(),
        "the original workspace can still navigate"
    );
    std::fs::write(&editor_ctl, "key cmd-w\n").unwrap();
    let started = Instant::now();
    while count(&mut ui) != 1 {
        assert!(
            started.elapsed() < Duration::from_secs(15),
            "the editor did not close"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    ui.send("target-click nav-projects");
    ui.bounds("project:promo");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn cancelling_a_reference_trim_keeps_its_original_range() {
    let root = std::env::temp_dir().join(format!("motioon-reference-trim-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = Ui::home(&dir);
    let space = home.join("motioon/Studio.motioonspace");
    let project = space.join("projects/promo.motioon");
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
    motioon_model::bundle::copy_project(&fixture, &project).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version":1,"name":"Studio"}"#,
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        json!([{"path":space,"opened":1}]).to_string(),
    )
    .unwrap();
    let mut session = motioon_model::Session::open(&project).unwrap();
    let reference = motioon_model::document::Reference {
        id: "clip-reference".into(),
        asset: "clip".into(),
        url: None,
        from: "0s".parse().unwrap(),
        to: Some("4s".parse().unwrap()),
        note: String::new(),
    };
    session
        .execute(
            "Add reference",
            vec![motioon_model::Command::SetReferences {
                references: vec![reference.clone()],
            }],
        )
        .unwrap();
    drop(session);
    let ctl = root.join("control");
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        .env("MOTIOON_DEBUG_WINDOW", "1080x900")
        .env("HOME", &home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut ui = Ui {
        child,
        dir,
        ctl,
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    ui.send("target-click project:promo");
    ui.send("wheel 850 460 -500");
    // The part is chosen over the page; Esc cancels it.
    ui.send("target-click range-clip-reference");
    let [x, y, w, h] = ui.bounds("reference-trim-track");
    ui.send(&format!(
        "drag {} {} {} {}",
        x + 2.,
        y + h / 2.,
        x + w / 4.,
        y + h / 2.
    ));
    ui.send("key escape");
    std::thread::sleep(Duration::from_millis(175));
    ui.send("redraw");
    assert_eq!(
        motioon_model::Loaded::open(&project)
            .unwrap()
            .project
            .references,
        std::slice::from_ref(&reference)
    );
    assert!(
        ui.try_bounds("reference-trim-track").is_none(),
        "Esc closes the range editor"
    );
    // A press beside it cancels too.
    ui.send("target-click range-clip-reference");
    let [x, y, _, h] = ui.bounds("reference-trim-track");
    ui.send(&format!(
        "drag {} {} {} {}",
        x + 2.,
        y + h / 2.,
        x + 60.,
        y + h / 2.
    ));
    ui.send(&format!("click {} {}", x - 100., y + h / 2.));
    assert!(
        ui.try_bounds("reference-trim-track").is_none(),
        "a press beside the range editor closes it"
    );
    assert_eq!(
        motioon_model::Loaded::open(&project)
            .unwrap()
            .project
            .references,
        [reference]
    );
    // Its start dragged on and saved: one change to the reference, nothing analyzed.
    ui.send("target-click range-clip-reference");
    let [x, y, w, h] = ui.bounds("reference-trim-track");
    ui.send(&format!(
        "drag {} {} {} {}",
        x + 2.,
        y + h / 2.,
        x + w / 4.,
        y + h / 2.
    ));
    ui.send("target-click save-reference-range");
    ui.send("redraw");
    let saved = &motioon_model::Loaded::open(&project)
        .unwrap()
        .project
        .references[0];
    assert!(saved.from > motioon_model::Time::ZERO, "{saved:?}");
    assert!(
        ui.try_bounds("reference-trim-track").is_none(),
        "Save closes the range editor"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_storyboard_draft_and_media_choices_survive_visiting_other_pages_and_projects() {
    let root = std::env::temp_dir().join(format!("motioon-story-draft-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = Ui::home(&dir);
    let space = home.join("motioon/Acme.motioonspace");
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
    let project = space.join("projects/promo.motioon");
    motioon_model::bundle::copy_project(&fixture, &project).unwrap();
    motioon_model::bundle::copy_project(&fixture, &space.join("projects/other.motioon")).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version": 1, "name": "Acme"}"#,
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        serde_json::to_string(&json!([{"path": space, "opened": 1}])).unwrap(),
    )
    .unwrap();
    let ctl = root.join("control");
    let prompt = root.join("storyboard-prompt.txt");
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .arg("--show")
        .arg(&project)
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        // Capture the request at dispatch, without sending a task to an external agent.
        .env("MOTIOON_DEBUG_STORYBOARD_PROMPT", &prompt)
        .env("HOME", &home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the editor starts");
    let mut ui = Ui {
        child,
        dir,
        ctl,
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    ui.send("redraw");
    // The project's footage is offered for the video; its fonts are not footage, and stay
    // in the project for its text.
    for id in ["voice", "beat", "clip", "poster"] {
        ui.bounds(&format!("media:{id}"));
    }
    for id in ["font-figtree-400", "font-figtree-600", "font-figtree-800"] {
        assert!(
            ui.try_bounds(&format!("media:{id}")).is_none(),
            "font {id} was offered as footage"
        );
    }
    ui.send("target-click project-brief");
    ui.send("type A calm product demo with a signup link.");
    ui.send("target-click media:voice");
    ui.send("target-click project-write");
    let original = std::fs::read_to_string(&prompt).unwrap();
    assert!(original.contains("Brief: A calm product demo with a signup link."));
    let saved: Value =
        serde_json::from_str(&std::fs::read_to_string(project.join("project.json")).unwrap())
            .unwrap();
    assert_eq!(
        saved["assets"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|a| a["kind"] == "font")
            .count(),
        3,
        "fonts remain available to text"
    );
    assert!(
        original.contains("clip (video")
            && !original.contains("voice (audio")
            && !original.contains("font-figtree")
    );

    ui.send("target-click nav-media");
    ui.send("target-click nav-projects");
    ui.send("target-click project:other");
    ui.send("target-click project-brief");
    ui.send("type A different video for another audience.");
    ui.send("target-click project-write");
    let other = std::fs::read_to_string(&prompt).unwrap();
    assert!(other.contains("A different video") && other.contains("voice (audio"));

    ui.send("target-click project-back");
    ui.send("target-click project:promo");
    ui.send("target-click project-write");
    assert_eq!(
        std::fs::read_to_string(&prompt).unwrap(),
        original,
        "the original draft or media selection was lost"
    );
    ui.send("target-click nav-projects");
    ui.send("target-click project:other");
    ui.send("target-click project-write");
    assert_eq!(
        std::fs::read_to_string(&prompt).unwrap(),
        other,
        "the other project's draft was replaced"
    );

    for id in ["voice", "beat", "clip", "poster"] {
        ui.send(&format!("target-click media:{id}"));
    }
    ui.send("target-click project-write");
    let none = std::fs::read_to_string(&prompt).unwrap();
    assert!(
        none.contains("Media to use: none."),
        "deselecting the last asset must not select all assets"
    );
    assert!(!none.contains("voice (audio") && !none.contains("clip (video"));
    ui.send("target-click nav-media");
    ui.send("target-click nav-projects");
    ui.send("target-click project:other");
    ui.send("target-click project-write");
    assert_eq!(
        std::fs::read_to_string(&prompt).unwrap(),
        none,
        "explicitly choosing no media survives navigation"
    );
    ui.send("target-click media:clip");
    ui.send("target-click project-write");
    let only_clip = std::fs::read_to_string(&prompt).unwrap();
    assert!(
        only_clip.contains("clip (video") && !only_clip.contains("voice (audio"),
        "selection can restart from no media"
    );
    drop(ui);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn workspace_library_changes_can_be_undone_on_the_same_page() {
    let root = std::env::temp_dir().join(format!("motioon-library-undo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = Ui::home(&dir);
    let space = home.join("motioon/Studio.motioonspace");
    std::fs::create_dir_all(&space).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version": 1, "name": "A workspace with a deliberately long name"}"#,
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        serde_json::to_string(&json!([{"path": space, "opened": 1}])).unwrap(),
    )
    .unwrap();
    let ctl = root.join("control");
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        .env("MOTIOON_DEBUG_WINDOW", "1080x720")
        .env("HOME", &home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the editor starts");
    let mut ui = Ui {
        child,
        dir,
        ctl,
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    ui.send("redraw");
    ui.send("target-click nav-library");
    ui.send("target-click library-show:2");
    ui.send("target-click library-fork:product-launch");
    let skill = space.join("skills/product-launch/SKILL.md");
    assert!(skill.is_file());
    ui.send("target-click nav-skills");
    ui.send("target-click ws-skill-remove:product-launch");
    assert!(!skill.exists());
    ui.send("target-click library-undo");
    assert!(skill.is_file(), "the same page restores a removed skill");
    ui.send("key cmd-shift-z");
    assert!(!skill.exists(), "workspace redo removes the skill again");
    ui.send("key cmd-z");
    assert!(
        skill.is_file(),
        "workspace undo restores the skill from the keyboard"
    );

    ui.send("target-click nav-media");
    ui.bounds("bar-input");
    ui.send("target-click bar-input");
    ui.send("type a draft message");
    ui.send("key cmd-shift-z");
    assert!(
        skill.is_file(),
        "redo in a text field must not change workspace history"
    );
    ui.send("target-click nav-library");
    ui.send("target-click library-undo");
    assert!(
        !skill.exists(),
        "the same history follows navigation between workspace pages"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn choosing_an_agent_that_is_not_installed_in_the_start_window_installs_it() {
    // A fake npm, node and codex first on PATH: the start window runs this npm, never a real
    // install. The fake puts the package it was asked for where npm would.
    let root = std::env::temp_dir().join(format!("motioon-menu-install-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    use std::os::unix::fs::PermissionsExt;
    for (name, script) in [
        (
            "npm",
            "echo \"$@\" > args.txt; for a; do p=\"$a\"; done; n=\"${p%@*}\"; mkdir -p \"node_modules/$n/dist\" && touch \"node_modules/$n/dist/index.js\"",
        ),
        ("node", "exit 0"),
        ("codex", "exit 0"),
    ] {
        let file = bin.join(name);
        std::fs::write(&file, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let dir = root.join("none");
    let home = Ui::home(&dir);
    let ctl = root.join("control");
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        .env("HOME", &home)
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the editor starts");
    let mut ui = Ui {
        child,
        dir,
        ctl,
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    ui.send("redraw");
    ui.send("target-click bar-agent");
    ui.send("target-click bar-agent:codex");
    let args = home
        .join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
        .join("agents/args.txt");
    let started = std::time::Instant::now();
    while !args.exists() {
        assert!(started.elapsed().as_secs() < 30, "the install did not run");
        ui.send("frames 2");
    }
    assert_eq!(
        std::fs::read_to_string(&args).unwrap().trim(),
        "install --omit=optional --save-exact @agentclientprotocol/codex-acp@2.5.0"
    );
    let _ = std::fs::remove_dir_all(&bin);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn escape_closes_the_agent_menu_while_a_welcome_field_is_focused() {
    let root = std::env::temp_dir().join(format!("motioon-welcome-menu-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = Ui::home(&dir);
    let ctl = root.join("control");
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        .env("HOME", &home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the editor starts");
    let mut ui = Ui {
        child,
        dir,
        ctl,
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    ui.send("redraw");
    for input in ["welcome-link", "welcome-name"] {
        if input == "welcome-name" {
            ui.send("target-click welcome-name-only");
        }
        ui.bounds(input);
        ui.send(&format!("target-click {input}"));
        ui.send("target-click bar-agent");
        ui.bounds("bar-agent:codex");
        ui.send("key escape");
        assert!(
            ui.try_bounds("bar-agent:codex").is_none(),
            "Escape left the menu open from {input}"
        );
    }
    ui.send("type A new workspace");
    ui.send("target-click welcome-create");
    ui.bounds("ws-switch");
    assert!(
        home.join("motioon/A new workspace.motioonspace/workspace.json")
            .exists()
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_layers_filter_leaves_the_matching_rows_and_changes_nothing_in_the_document() {
    let mut ui = Ui::open(|_| {}, &[("select", "")]);
    let before = ui.project();
    assert!(ui.try_bounds("row:glow").is_some());
    // By kind: only the text layers.
    ui.send("target-click layer-filter");
    ui.send("type text");
    ui.send("frames 2");
    for id in ["title", "subtitle", "cta-label"] {
        assert!(ui.try_bounds(&format!("row:{id}")).is_some(), "{id} shows");
    }
    assert!(ui.try_bounds("row:glow").is_none(), "a shape is left out");
    // By name, accents left as typed: "Kart" is the card.
    ui.send("key cmd-a");
    ui.send("type kart");
    ui.send("frames 2");
    assert!(ui.try_bounds("row:card").is_some());
    assert!(ui.try_bounds("row:title").is_none());
    // Cleared: every row again, and the document as it was.
    ui.send("key cmd-a");
    ui.send("key backspace");
    ui.send("frames 2");
    assert!(ui.try_bounds("row:glow").is_some() && ui.try_bounds("row:title").is_some());
    assert_eq!(ui.project(), before, "filtering changed the document");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn an_agent_that_is_not_installed_is_installed_from_the_assistant_with_a_click() {
    // A fake npm (and node) first on PATH: the editor runs it, never a real install. The
    // fake puts the adapter where npm would and notes what it was asked.
    let bin = std::env::temp_dir().join(format!("motioon-fake-npm-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&bin);
    std::fs::create_dir_all(&bin).unwrap();
    use std::os::unix::fs::PermissionsExt;
    for (name, script) in [
        (
            "npm",
            "echo \"$@\" > args.txt; mkdir -p node_modules/@agentclientprotocol/claude-agent-acp/dist && touch node_modules/@agentclientprotocol/claude-agent-acp/dist/index.js",
        ),
        ("node", "exit 0"),
    ] {
        let file = bin.join(name);
        std::fs::write(&file, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let mut ui = Ui::open(|_| {}, &[("PATH", path.as_str())]);
    ui.send("right-tab assistant");
    ui.send("frames 4");
    // A card with Install, not a command to copy; the command is under "Run it yourself".
    ui.bounds("assistant-install");
    ui.send("target-click assistant-install-manual");
    ui.send("frames 2");
    ui.send("target-click assistant-install");
    let started = std::time::Instant::now();
    while ui.try_bounds("assistant-install").is_some() {
        assert!(
            started.elapsed().as_secs() < 30,
            "the install did not finish"
        );
        ui.send("frames 2");
    }
    let agents = Ui::home(&ui.dir)
        .join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
        .join("agents");
    let args = std::fs::read_to_string(agents.join("args.txt")).unwrap();
    assert_eq!(
        args.trim(),
        "install --omit=optional --save-exact @agentclientprotocol/claude-agent-acp@0.101.0"
    );
    let _ = std::fs::remove_dir_all(&bin);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_span_color_bound_to_the_brand_shows_as_bound_and_detaches_to_its_color() {
    let mut ui = Ui::open(
        |doc| {
            for comp in doc["compositions"].as_array_mut().unwrap() {
                for layer in comp["layers"].as_array_mut().unwrap() {
                    if layer["id"] == "title" {
                        layer["spans"] =
                            json!([{"match": "moti", "color": {"var": "brand.violet"}}]);
                    }
                }
            }
        },
        &[("select", "title"), ("inspector-scroll", "0")],
    );
    // Shown bound, as a bound fill is: the chip with its detach button.
    inspector_reveal(&mut ui, "detach-title-spans.0.color");
    ui.send("target-click detach-title-spans.0.color");
    assert_eq!(ui.layer("title")["spans"][0]["color"], json!("#8b5cf6"));
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_frame_cost_badge_is_off_until_turned_on_from_the_view_menu() {
    let mut ui = Ui::open(|_| {}, &[]);
    assert!(ui.try_bounds("perf-stats").is_none(), "off at first");
    assert!(ui.try_bounds("mcp-button").is_some(), "the MCP pill stays");
    show_frame_cost(&mut ui);
    assert!(
        ui.try_bounds("perf-stats").is_some(),
        "on from View ▸ Frame Cost"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn escape_closes_toolbar_menus_before_deselecting_the_layer() {
    let mut ui = Ui::open(|_| {}, &[("inspector-scroll", "0")]);
    show_frame_cost(&mut ui);
    for (button, choice) in [
        ("export-button", "export-fps-24"),
        ("mcp-button", "mcp-copy-url"),
        ("format-add", "format-preset:9x16"),
        ("undo-history", "history-step:0"),
        ("perf-stats", "perf-details"),
    ] {
        ui.send(&format!("target-click {button}"));
        assert!(ui.try_bounds(choice).is_some(), "{button} opened");
        ui.send("key escape");
        assert!(ui.try_bounds(choice).is_none(), "Escape closed {button}");
        assert!(
            ui.try_bounds("field-value-transform.position-Some(0)")
                .is_some(),
            "the layer stayed selected"
        );
    }
    ui.send("key escape");
    assert!(
        ui.try_bounds("field-value-transform.position-Some(0)")
            .is_none(),
        "the next Escape deselects"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn storyboard_changes_can_be_undone_after_editing_and_navigation() {
    let root = std::env::temp_dir().join(format!("motioon-story-undo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = Ui::home(&dir);
    let space = home.join("motioon/Acme.motioonspace");
    let project = space.join("projects/promo.motioon");
    motioon_model::bundle::copy_project(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon"),
        &project,
    )
    .unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version": 1, "name": "Acme"}"#,
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        json!([{"path": space, "opened": 1}]).to_string(),
    )
    .unwrap();
    let ctl = root.join("control");
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .arg("--show")
        .arg(&project)
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        .env("HOME", &home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the editor starts");
    let mut ui = Ui {
        child,
        dir,
        ctl,
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    ui.send("redraw");
    let story = || {
        std::fs::read_to_string(project.join("storyboard.md"))
            .unwrap_or_default()
            .trim_end()
            .to_string()
    };
    let original = story();
    ui.send("target-click project-text");
    ui.send("target-click project-text-box");
    ui.send("type # Launch");
    ui.send("key enter");
    ui.send("key enter");
    ui.send("type ## Hook · 2 s");
    ui.send("key enter");
    ui.send("type A cup on a desk.");
    ui.send("target-click project-text-save");
    let written = story();
    assert!(written.contains("A cup on a desk."));
    ui.send("key cmd-z");
    assert_eq!(
        story(),
        original,
        "Undo resumes after saving the whole text"
    );
    ui.send("key cmd-shift-z");
    assert_eq!(story(), written);

    ui.send("target-click project-add-scene");
    let added = story();
    assert!(added.contains("## Scene 2"));
    ui.send("key cmd-z");
    assert_eq!(story(), written);
    ui.send("key cmd-shift-z");
    assert_eq!(story(), added);
    ui.send("target-click scene-remove:2");
    assert_eq!(story(), written);
    ui.send("key cmd-z");
    assert_eq!(story(), added, "a removed scene can be recovered");
    ui.send("key cmd-shift-z");
    assert_eq!(story(), written);

    ui.send("target-click scene:Hook");
    ui.send("key cmd-a");
    ui.send("type A different scene.");
    ui.send("key enter");
    assert!(story().contains("A different scene."));
    ui.send("key cmd-z");
    assert_eq!(
        story(),
        written,
        "Undo resumes after the scene input closes"
    );
    ui.send("key cmd-shift-z");
    assert!(story().contains("A different scene."));
    ui.send("target-click nav-media");
    ui.send("target-click nav-projects");
    ui.send("target-click project:promo");
    ui.send("key cmd-z");
    assert_eq!(story(), written, "history survives leaving the project");
    ui.send("target-click project-text");
    ui.send("target-click project-text-box");
    ui.send("type Unsaved text");
    ui.send("key cmd-z");
    assert_eq!(
        story(),
        written,
        "Undo inside the text field must not change the document"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_download_and_playhead_survive_switching_result_versions() {
    let root =
        std::env::temp_dir().join(format!("motioon-version-download-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = Ui::home(&dir);
    let space = home.join("motioon/Studio.motioonspace");
    let project = space.join("projects/promo.motioon");
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
    motioon_model::bundle::copy_project(&fixture, &project).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version":1,"name":"Acme"}"#,
    )
    .unwrap();
    let mut newest = PathBuf::new();
    for (id, started) in [("20261114-010000", 1), ("20261114-020000", 2)] {
        let made = project.join("productions").join(id);
        let edit = made.join("edit.motioon");
        motioon_model::bundle::copy_project(&fixture, &edit).unwrap();
        let mut session = motioon_model::Session::open(&edit).unwrap();
        let comp = session.project().main.clone();
        session
            .execute(
                "A longer download",
                vec![motioon_model::Command::SetCompValue {
                    comp,
                    path: "duration".into(),
                    value: "20s".into(),
                }],
            )
            .unwrap();
        std::fs::write(made.join("production.json"), json!({
            "id": id, "phase": "done", "started": started, "finished": started + 1,
            "bundle": edit,
            "formats": [{"id": "9x16", "label": "Instagram Story", "width": 1080, "height": 1920, "layout_issues": 0, "layout": "", "overrides": 0}]
        }).to_string()).unwrap();
        newest = made;
    }
    let ctl = root.join("control");
    let saved = root.join("downloads");
    std::fs::create_dir_all(&saved).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .arg("--show")
        .arg(&project)
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        .env("MOTIOON_DEBUG_SAVE_DIR", &saved)
        .env("HOME", &home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the editor starts");
    let mut ui = Ui {
        child,
        dir,
        ctl,
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    ui.send("redraw");
    ui.send("target-click result-scrub 0.5 0.5");
    let moment = ui.bounds("result-knob")[0];
    ui.send("target-click result-download");
    ui.bounds("result-export-running");
    ui.bounds("result-next-download");
    let captured_settings = "download-settings:9:16 (1080×1920) · 30 fps · H.264";
    ui.bounds(captured_settings);
    ui.send("target-click dl-size:0.5");
    ui.send("target-click dl-fps:24");
    ui.send("target-click dl-codec:hevc");
    ui.bounds(captured_settings);
    ui.send("target-click result-versions");
    ui.send("target-click version:1");
    assert!(
        ui.try_bounds("result-export-running").is_none(),
        "another version must not show this download"
    );
    ui.send("target-click result-scrub 0.75 0.5");
    let older_moment = ui.bounds("result-knob")[0];
    ui.send("target-click result-versions");
    ui.send("target-click version:0");
    assert!(
        (ui.bounds("result-knob")[0] - moment).abs() < 1.,
        "returning keeps the version's playhead"
    );
    assert!(
        ui.try_bounds("result-export-running").is_some()
            || ui.try_bounds("result-export-saved").is_some(),
        "the download must remain visible after switching versions"
    );
    if ui.try_bounds("result-export-running").is_some() {
        ui.bounds("result-next-download");
        ui.bounds(captured_settings);
    }

    // Completion while another version is shown is kept too, with one output file.
    ui.send("target-click result-versions");
    ui.send("target-click version:1");
    assert!(
        (ui.bounds("result-knob")[0] - older_moment).abs() < 1.,
        "each version keeps its own playhead"
    );
    let started = Instant::now();
    loop {
        let record: Value =
            serde_json::from_str(&std::fs::read_to_string(newest.join("production.json")).unwrap())
                .unwrap();
        if record["formats"][0]["exported"].is_string() {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(90),
            "the download did not finish while another version was shown"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    ui.send("target-click result-versions");
    ui.send("target-click version:0");
    ui.bounds("result-export-saved");
    assert!(
        ui.try_bounds("result-next-download").is_none(),
        "the next-download cue ends with the active job"
    );
    assert!(
        ui.try_bounds("result-export-details").is_none(),
        "completed jobs do not leave stale active settings"
    );
    assert_eq!(
        std::fs::read_dir(&saved).unwrap().count(),
        1,
        "switching versions does not start another download"
    );
}

#[test]
#[ignore = "opens the editor and a local Node.js ACP fixture; run with --ignored"]
fn queued_result_messages_switch_documents_only_between_turns() {
    queued_result_turns("done");
}

#[test]
#[ignore = "opens the editor and a local Node.js ACP fixture; run with --ignored"]
fn a_failed_turn_keeps_queued_replies_on_their_own_documents() {
    queued_result_turns("error");
}

#[test]
#[ignore = "opens the editor and a local Node.js ACP fixture; run with --ignored"]
fn stopping_a_turn_keeps_the_next_queued_request_separate() {
    queued_result_turns("stop");
}

fn queued_result_turns(ending: &str) {
    let root = std::env::temp_dir().join(format!(
        "motioon-queued-document-{ending}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = Ui::home(&dir);
    let space = home.join("motioon/Studio.motioonspace");
    let project = space.join("projects/promo.motioon");
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
    motioon_model::bundle::copy_project(&fixture, &project).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version":1,"name":"Acme"}"#,
    )
    .unwrap();
    for (id, started) in [("20261114-010000", 1), ("20261114-020000", 2)] {
        let made = project.join("productions").join(id);
        let edit = made.join("edit.motioon");
        motioon_model::bundle::copy_project(&fixture, &edit).unwrap();
        std::fs::write(made.join("production.json"), json!({
            "id": id, "phase": "done", "started": started, "finished": started + 1, "bundle": edit,
            "formats": [{"id": "9x16", "label": "Instagram Story", "width":1080, "height":1920, "layout_issues":0, "layout":"", "overrides":0}]
        }).to_string()).unwrap();
    }
    // Discovery finds only this local adapter and marker; no real provider or CLI runs.
    let adapter = motioon_agent::agents_dir(&home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME))
        .join("node_modules/@agentclientprotocol/claude-agent-acp/dist/index.js");
    std::fs::create_dir_all(adapter.parent().unwrap()).unwrap();
    std::fs::write(adapter, include_str!("fixtures/held_context_agent.cjs")).unwrap();
    let bin = home.join(".local/bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("claude"), "#!/bin/sh\nexit 99\n").unwrap();
    let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .unwrap();
    let control = home.join("context-control.json");
    let events = home.join("context-events.jsonl");
    let release = |probe: &str, finish: u64| {
        let next = control.with_extension("next");
        std::fs::write(&next, json!({"probe":probe,"finish":finish,"error_turn":if ending == "error" { 1 } else { 0 }}).to_string()).unwrap();
        std::fs::rename(next, &control).unwrap();
    };
    release("initial", 0);
    let ctl = root.join("control");
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .arg("--show")
        .arg(&project)
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        .env("MOTIOON_DEBUG_WINDOW", "1080x720")
        .env("HOME", &home)
        .env("PATH", path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the editor starts");
    let mut ui = Ui {
        child,
        dir,
        ctl,
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    ui.send("redraw");
    let probe = |ui: &mut Ui, turn: u64, name: &str| -> Value {
        let started = Instant::now();
        loop {
            let rows: Vec<Value> = std::fs::read_to_string(&events)
                .unwrap_or_default()
                .lines()
                .filter_map(|line| serde_json::from_str(line).ok())
                .collect();
            assert!(
                !rows.iter().any(|row| row["kind"] == "error"),
                "fixture error: {rows:?}"
            );
            if let Some(row) = rows
                .iter()
                .find(|row| row["kind"] == "probe" && row["turn"] == turn && row["probe"] == name)
            {
                return row.clone();
            }
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "no probe for turn {turn}: {name}, events: {rows:?}"
            );
            ui.send("redraw");
            std::thread::sleep(Duration::from_millis(30));
        }
    };
    let send = |ui: &mut Ui, text: &str| {
        ui.send("target-click bar-input");
        ui.send(&format!("type {text}"));
        ui.send("target-click bar-send");
    };
    send(&mut ui, "First on A");
    assert!(
        probe(&mut ui, 1, "initial")["document"]
            .as_str()
            .unwrap()
            .contains("20261114-020000/edit.motioon")
    );
    ui.send("key escape");
    ui.send("target-click result-versions");
    ui.send("target-click version:1");
    send(&mut ui, "Then B");
    send(&mut ui, "More on B");
    ui.bounds("bar-queued:0");
    ui.bounds("bar-queued:1");
    release("queued-b", 0);
    assert!(
        probe(&mut ui, 1, "queued-b")["document"]
            .as_str()
            .unwrap()
            .contains("20261114-020000/edit.motioon"),
        "the queued message must not retarget A's running tools"
    );
    ui.send("key escape");
    ui.send("target-click result-versions");
    ui.send("target-click version:0");
    send(&mut ui, "Back to A");
    let log = || -> Vec<Value> {
        let file = std::fs::read_dir(space.join("conversations"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|e| e == "json"))
            .unwrap();
        serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
    };
    let waiting = log();
    assert_eq!(
        waiting.iter().filter(|e| e["you"].is_string()).count(),
        1,
        "queued words must not become the current turn"
    );
    assert_eq!(
        waiting.iter().filter(|e| e["queued"].is_string()).count(),
        3,
        "queued words are preserved separately"
    );
    if ending == "stop" {
        ui.send("target-click bar-stop");
    }
    ui.send("target-click nav-media");
    release("b-starts", 1);
    let b = probe(&mut ui, 2, "b-starts");
    assert!(
        b["document"]
            .as_str()
            .unwrap()
            .contains("20261114-010000/edit.motioon")
    );
    let text = b["prompt"].to_string();
    assert!(
        text.contains("Then B") && text.contains("More on B") && !text.contains("Back to A"),
        "only adjacent messages for B belong to its turn"
    );
    release("a-resumes", 2);
    let a = probe(&mut ui, 3, "a-resumes");
    assert!(
        a["document"]
            .as_str()
            .unwrap()
            .contains("20261114-020000/edit.motioon")
    );
    assert!(a["prompt"].to_string().contains("Back to A"));
    release("done", 3);
    let started = Instant::now();
    let finished = loop {
        ui.send("redraw");
        let rows = log();
        if rows
            .last()
            .is_some_and(|row| row["agent"] == "Reply for turn 3: complete.")
        {
            break rows;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the final reply did not finish: {rows:?}"
        );
        std::thread::sleep(Duration::from_millis(30));
    };
    let users: Vec<&str> = finished.iter().filter_map(|e| e["you"].as_str()).collect();
    assert_eq!(
        users.len(),
        3,
        "the combined B messages belong to one displayed turn"
    );
    assert!(
        users[0].ends_with("First on A")
            && users[1].contains("Then B")
            && users[1].contains("More on B")
            && users[2].ends_with("Back to A")
    );
    let replies: Vec<&str> = finished
        .iter()
        .filter_map(|e| e["agent"].as_str())
        .collect();
    assert_eq!(
        replies,
        [
            match ending {
                "error" => "Reply for turn 1: ",
                "stop" => "Reply for turn 1: stopped.",
                _ => "Reply for turn 1: complete.",
            },
            "Reply for turn 2: complete.",
            "Reply for turn 3: complete."
        ]
    );
    let mut current = 0;
    for row in &finished {
        if row["you"].is_string() {
            current += 1;
        }
        if let Some(reply) = row["agent"].as_str() {
            assert!(
                reply.starts_with(&format!("Reply for turn {current}:")),
                "a reply is shown under another request: {finished:?}"
            );
        }
    }
    assert!(
        !finished.iter().any(|e| e["queued"].is_string()),
        "dispatched messages leave the queue"
    );
    if ending == "error" {
        ui.send("target-click nav-projects");
        ui.send("target-click project:promo");
        send(&mut ui, "Retry the first request");
        release("retry", 3);
        let retry = probe(&mut ui, 4, "retry");
        assert!(
            retry["document"]
                .as_str()
                .unwrap()
                .contains("20261114-020000/edit.motioon")
        );
        release("retry-done", 4);
        let started = Instant::now();
        loop {
            ui.send("redraw");
            if log()
                .last()
                .is_some_and(|row| row["agent"] == "Reply for turn 4: complete.")
            {
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "retry did not complete"
            );
        }
    }
}

#[test]
#[ignore = "opens the editor (background windows); run with --ignored"]
fn opening_a_result_returns_an_existing_editor_to_the_main_video() {
    let root = std::env::temp_dir().join(format!("motioon-result-precomp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let home = Ui::home(&root.join("none"));
    let space = home.join("motioon/Acme.motioonspace");
    let project = space.join("projects/promo.motioon");
    let made = project.join("productions/20261114-010000");
    let edit = made.join("edit.motioon");
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
    motioon_model::bundle::copy_project(&fixture, &project).unwrap();
    motioon_model::bundle::copy_project(&fixture, &edit).unwrap();
    let file = edit.join("project.json");
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let main = doc["main"].clone();
    doc["compositions"].as_array_mut().unwrap().iter_mut().find(|c| c["id"] == main).unwrap()["layers"]
        .as_array_mut().unwrap().push(json!({"id":"tag", "kind":"precomp", "comp":"price-tag", "start":"0.5s", "transform":{"position":[540,1110]}}));
    std::fs::write(&file, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version":1,"name":"Acme"}"#,
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        serde_json::to_string(&json!([{"path":space,"opened":1}])).unwrap(),
    )
    .unwrap();
    std::fs::write(made.join("production.json"), serde_json::to_string(&json!({
        "id":"20261114-010000", "phase":"done", "started":1, "finished":2, "bundle":edit,
        "formats":[{"id":"9x16","label":"Portrait","width":1080,"height":1920,"layout_issues":0,"layout":"","overrides":0}],
        "agent":{"kind":"Claude","tool_calls":0}
    })).unwrap()).unwrap();
    let ctl = root.join("control");
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .arg("--show")
        .arg(project)
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        .env("HOME", home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut ui = Ui {
        child,
        dir: edit,
        ctl: ctl.clone(),
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    ui.send("redraw");
    ui.send("target-click result-scrub 0.8 0.5");
    ui.send("target-click project-open-editor");
    let editor_ctl = PathBuf::from(format!("{}.editor", ctl.display()));
    let send_editor = |editor_ctl: &std::path::Path, command: &str| {
        let editor_done = PathBuf::from(format!("{}.done", editor_ctl.display()));
        for command in [command, "redraw", "redraw"] {
            let before = std::fs::read_to_string(&editor_done)
                .unwrap()
                .parse::<u64>()
                .unwrap();
            std::fs::write(editor_ctl, format!("{command}\n")).unwrap();
            let start = Instant::now();
            loop {
                let handled = std::fs::read_to_string(&editor_done)
                    .ok()
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(before);
                if handled > before {
                    break;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(15),
                    "editor did not handle {command}"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    };
    send_editor(&editor_ctl, "layer-dblclick tag");
    ui.send("target-click project-open-editor");
    ui.send("windows");
    assert_eq!(
        std::fs::read_to_string(format!("{}.windows", ctl.display()))
            .unwrap()
            .trim(),
        "2"
    );
    send_editor(&editor_ctl, "key m");
    let doc = ui.project();
    let count = |id: &Value| {
        doc["compositions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| &c["id"] == id)
            .and_then(|c| c["markers"].as_array())
            .map_or(0, Vec::len)
    };
    assert_eq!(
        count(&main),
        1,
        "result navigation must leave the nested composition"
    );
    assert_eq!(count(&json!("price-tag")), 0);
    send_editor(&editor_ctl, "key cmd-z");
    send_editor(&editor_ctl, "layer-dblclick tag");
    std::fs::write(&editor_ctl, "key cmd-w\n").unwrap();
    let start = Instant::now();
    loop {
        ui.send("windows");
        if std::fs::read_to_string(format!("{}.windows", ctl.display()))
            .unwrap()
            .trim()
            == "1"
        {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "the editor did not close"
        );
    }
    ui.send("target-click project-open-editor");
    let reopened_ctl = PathBuf::from(format!("{}.editor-2", ctl.display()));
    send_editor(&reopened_ctl, "key m");
    let doc = ui.project();
    let count = |id: &Value| {
        doc["compositions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| &c["id"] == id)
            .and_then(|c| c["markers"].as_array())
            .map_or(0, Vec::len)
    };
    assert_eq!(
        count(&main),
        1,
        "result navigation must override a saved nested view too"
    );
    assert_eq!(count(&json!("price-tag")), 0);
}

#[test]
#[ignore = "opens the editor (background windows); run with --ignored"]
fn every_logo_choice_and_removal_is_reachable_in_a_long_menu() {
    for (width, height) in [(1080, 720), (760, 520)] {
        let root = std::env::temp_dir().join(format!(
            "motioon-long-logo-menu-{}-{width}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("none");
        let home = Ui::home(&dir);
        let space = home.join("motioon/Acme.motioonspace");
        std::fs::create_dir_all(space.join("media")).unwrap();
        let poster = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/full.motioon/assets/poster.png");
        let media = (0..13)
            .map(|i| {
                let file = format!("logo-{i:02}.png");
                std::fs::copy(&poster, space.join("media").join(&file)).unwrap();
                json!({"file":file, "kind":"image", "width":270, "height":480})
            })
            .collect::<Vec<_>>();
        std::fs::write(
            space.join("workspace.json"),
            serde_json::to_string(&json!({
                "schema_version":1, "name":"Acme", "media":media, "logo":{"file":"logo-00.png"}
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
                .join("workspaces.json"),
            serde_json::to_string(&json!([{"path":space,"opened":1}])).unwrap(),
        )
        .unwrap();
        let ctl = root.join("control");
        let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
            .env("MOTIOON_DEBUG_BACKGROUND", "1")
            .env("MOTIOON_RESPONSIBLE", "1")
            .env("MOTIOON_DEBUG_CONTROL", &ctl)
            .env("MOTIOON_DEBUG_WINDOW", format!("{width}x{height}"))
            .env("HOME", home)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut ui = Ui {
            child,
            dir,
            ctl,
            batches: 0,
            code_batches: 0,
        };
        ui.wait_for_window();
        ui.send("redraw");
        ui.send("target-click nav-design");
        let logo = || -> Value {
            serde_json::from_str::<Value>(
                &std::fs::read_to_string(space.join("workspace.json")).unwrap(),
            )
            .unwrap()["logo"]
                .clone()
        };
        let open_menu = |ui: &mut Ui, slot: &str| {
            let target = format!("ds-logo:{slot}");
            for _ in 0..40 {
                let [_, y, _, h] = ui.bounds(&target);
                if y >= 130. && y + h <= height as f64 - 155. {
                    ui.send(&format!("target-click {target}"));
                    return;
                }
                ui.send(&format!(
                    "wheel {} 300 {}",
                    width - 50,
                    if y < 130. { 4 } else { -4 }
                ));
            }
            panic!("the logo tile did not scroll into view at {width}x{height}");
        };
        let scroll_to_bottom = |ui: &mut Ui, slot: &str| {
            let [x, y, w, h] = ui.bounds(&format!("ds-logo-menu:{slot}"));
            assert!(
                x >= 8. && y >= 8. && x + w <= width as f64 - 8. && y + h <= height as f64 - 8.,
                "the menu fits the window: {x},{y},{w},{h}"
            );
            ui.send(&format!("wheel {} {} -100", x + w / 2., y + h / 2.));
            [x, y, w, h]
        };
        for slot in ["file", "on_dark"] {
            open_menu(&mut ui, slot);
            let [_, y, _, h] = scroll_to_bottom(&mut ui, slot);
            let choice = format!("ds-logo-pick:{slot}:logo-12.png");
            let [_, top, _, row_h] = ui.bounds(&choice);
            assert!(
                top >= y && top + row_h <= y + h,
                "the last logo is visible after scrolling"
            );
            ui.send(&format!("target-click {choice}"));
            assert_eq!(logo()[slot], "logo-12.png");
        }
        open_menu(&mut ui, "file");
        let [_, y, _, h] = scroll_to_bottom(&mut ui, "file");
        let [_, top, _, row_h] = ui.bounds("ds-logo-remove:file");
        assert!(
            top >= y && top + row_h <= y + h,
            "Remove is visible after scrolling"
        );
        ui.send("target-click ds-logo-remove:file");
        assert!(logo()["file"].is_null());
        assert_eq!(logo()["on_dark"], "logo-12.png");
        ui.send("key cmd-z");
        assert_eq!(logo()["file"], "logo-12.png");
        open_menu(&mut ui, "file");
        ui.send("key escape");
        assert!(
            ui.try_bounds("ds-logo-menu:file").is_none(),
            "Escape dismisses the logo menu"
        );
    }
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn project_media_thumbnails_follow_replaced_and_restored_files() {
    let mut ui = Ui::open(
        |doc| doc["main"] = json!("media"),
        &[("left-tab", "media"), ("select", "media-poster")],
    );
    let file = ui.dir.join("assets/poster.png");
    let original = std::fs::read(&file).unwrap();
    let before = ui.project();
    let wait_for = |ui: &mut Ui, target: &str| {
        let start = Instant::now();
        while ui.try_bounds(target).is_none() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "{target} did not appear"
            );
            ui.send("redraw");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    wait_for(&mut ui, "asset-preview-ready:poster");
    for replacement in [None, Some(b"not an image".as_slice())] {
        if let Some(bytes) = replacement {
            std::fs::write(&file, bytes).unwrap();
        } else {
            std::fs::remove_file(&file).unwrap();
        }
        ui.send("target-click tab-assistant");
        ui.send("target-click format:1x1");
        wait_for(&mut ui, "asset-preview-unavailable:poster");
        assert!(
            ui.try_bounds("asset-preview-ready:poster").is_none(),
            "a missing or invalid file must not keep its old Media thumbnail"
        );
        std::fs::write(&file, &original).unwrap();
        ui.send("target-click tab-inspector");
        ui.send("target-click format:9x16");
        wait_for(&mut ui, "asset-preview-ready:poster");
        assert!(ui.try_bounds("asset-preview-unavailable:poster").is_none());
        assert_eq!(
            ui.project(),
            before,
            "preview recovery must not edit the document"
        );
    }
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn failed_media_previews_explain_the_problem_and_recover_when_restored() {
    let root = std::env::temp_dir().join(format!("motioon-failed-media-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = Ui::home(&dir);
    let space = home.join("motioon/Acme.motioonspace");
    std::fs::create_dir_all(space.join("media")).unwrap();
    std::fs::write(space.join("media/broken.png"), "not an image").unwrap();
    std::fs::write(
        space.join("workspace.json"),
        serde_json::to_string(&json!({
            "schema_version":1, "name":"Acme", "logo":{"file":"broken.png"},
            "media":[{"file":"broken.png","kind":"image"},{"file":"missing.mp4","kind":"video"}]
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        serde_json::to_string(&json!([{"path":space,"opened":1}])).unwrap(),
    )
    .unwrap();
    let ctl = root.join("control");
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_WINDOW", "1080x720")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        .env("HOME", home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut ui = Ui {
        child,
        dir,
        ctl,
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    ui.send("redraw");
    let wait_for = |ui: &mut Ui, target: &str| {
        let start = Instant::now();
        while ui.try_bounds(target).is_none() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "{target} did not appear"
            );
            ui.send("redraw");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    ui.send("target-click nav-design");
    wait_for(&mut ui, "ds-logo-unavailable:file");
    ui.send("target-click nav-media");
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon/assets");
    for (file, replacement) in [("broken.png", "poster.png"), ("missing.mp4", "clip.mp4")] {
        ui.send(&format!("target-click ws-media:{file}"));
        wait_for(&mut ui, "media-preview-unavailable");
        assert!(ui.try_bounds("media-preview-ready").is_none());
        std::fs::copy(fixture.join(replacement), space.join("media").join(file)).unwrap();
        wait_for(&mut ui, "media-preview-ready");
        assert!(
            ui.try_bounds("media-preview-unavailable").is_none(),
            "the restored file is no longer shown as failed"
        );
        let [bx, by, bw, bh] = ui.bounds("media-preview-ready");
        let [x, y, w, h] = ui.bounds("media-preview-picture");
        assert!(
            x >= bx && y >= by && x + w <= bx + bw + 0.1 && y + h <= by + bh + 0.1,
            "the whole restored picture must fit inside its preview"
        );
        assert!(
            (w / h - 270. / 480.).abs() < 0.01 && (h - bh).abs() < 0.1,
            "portrait image and video previews keep their source aspect instead of being cropped"
        );
        // The file opens in a view over the page: closed, the next card can be pressed.
        ui.send("key escape");
        assert!(ui.try_bounds("media-preview-ready").is_none());
    }
    ui.send("target-click ws-media:broken.png");
    image::RgbaImage::from_pixel(640, 160, image::Rgba([50, 100, 180, 255]))
        .save(space.join("media/broken.png"))
        .unwrap();
    let start = Instant::now();
    loop {
        ui.send("redraw");
        let [bx, by, bw, bh] = ui.bounds("media-preview-ready");
        let [x, y, w, h] = ui.bounds("media-preview-picture");
        if (w / h - 4.).abs() < 0.01 {
            assert!(
                (w - bw).abs() < 0.1 && h < bh,
                "a replaced landscape picture fits the width and leaves vertical room"
            );
            assert!(x >= bx && y >= by && x + w <= bx + bw + 0.1 && y + h <= by + bh + 0.1);
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the preview did not show the replacement's aspect"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    ui.send("key escape");
    ui.send("target-click nav-design");
    let start = Instant::now();
    while ui.try_bounds("ds-logo-unavailable:file").is_some() {
        assert!(start.elapsed() < Duration::from_secs(10));
        ui.send("redraw");
    }
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn two_code_windows_keep_their_edits_separate_after_one_is_reopened() {
    let mut ui = Ui::open(
        |doc| {
            doc["generators"] = json!([
                {"id":"first", "code":"return [];", "params":{}, "layers":[]},
                {"id":"second", "code":"return [];", "params":{}, "layers":[]}
            ]);
        },
        &[],
    );
    let first = PathBuf::from(format!("{}.code", ui.ctl.display()));
    let second = PathBuf::from(format!("{}.code-2", ui.ctl.display()));
    let send_to = |control: &std::path::Path, command: &str| {
        let done = PathBuf::from(format!("{}.done", control.display()));
        for command in [command, "redraw", "redraw"] {
            let start = Instant::now();
            while !done.exists() {
                assert!(
                    start.elapsed() < Duration::from_secs(15),
                    "no control for {}",
                    control.display()
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            let previous = std::fs::read_to_string(&done)
                .unwrap()
                .trim()
                .parse::<u64>()
                .unwrap();
            std::fs::write(control, format!("{command}\n")).unwrap();
            loop {
                let handled = std::fs::read_to_string(&done)
                    .ok()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .unwrap_or(0);
                if handled > previous {
                    break;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(15),
                    "{} did not handle {command}",
                    control.display()
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    };
    let count = |ui: &mut Ui| {
        ui.send("windows");
        std::fs::read_to_string(format!("{}.windows", ui.ctl.display()))
            .unwrap()
            .trim()
            .parse::<usize>()
            .unwrap()
    };
    let code = |ui: &Ui, id: &str| {
        ui.project()["generators"]
            .as_array()
            .unwrap()
            .iter()
            .find(|g| g["id"] == id)
            .unwrap()["code"]
            .as_str()
            .unwrap()
            .to_string()
    };
    for id in ["first", "second"] {
        left_reveal(&mut ui, &format!("script-toggle:{id}"));
        ui.send(&format!("target-click script-toggle:{id} 0.3 0.5"));
        left_reveal(&mut ui, &format!("script-edit:{id}"));
        ui.send(&format!("target-click script-edit:{id}"));
    }
    assert_eq!(count(&mut ui), 3);
    for (path, text) in [
        (&first, "return []; // first"),
        (&second, "return []; // second"),
    ] {
        send_to(path, "key cmd-a");
        send_to(path, &format!("type {text}"));
        send_to(path, "key cmd-s");
    }
    assert_eq!(code(&ui, "first"), "return []; // first");
    assert_eq!(code(&ui, "second"), "return []; // second");

    // Opening an existing script reuses its window; closing it frees only its control.
    left_reveal(&mut ui, "script-edit:first");
    ui.send("target-click script-edit:first");
    assert_eq!(count(&mut ui), 3);
    std::fs::write(&first, "key cmd-w\n").unwrap();
    let start = Instant::now();
    while count(&mut ui) != 2 {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "the first code window did not close"
        );
    }
    left_reveal(&mut ui, "script-edit:first");
    ui.send("target-click script-edit:first");
    assert_eq!(count(&mut ui), 3);
    send_to(&first, "key cmd-a");
    send_to(&first, "type return []; // first reopened");
    send_to(&first, "key cmd-s");
    assert_eq!(code(&ui, "first"), "return []; // first reopened");
    assert_eq!(code(&ui, "second"), "return []; // second");
    send_to(&second, "key cmd-a");
    send_to(&second, "type return []; // second still open");
    send_to(&second, "key cmd-s");
    assert_eq!(code(&ui, "second"), "return []; // second still open");
    assert_eq!(code(&ui, "first"), "return []; // first reopened");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_caption_line_can_be_corrected_cancelled_and_cleared_with_undo() {
    for timed_words in [true, false] {
        let field = if timed_words { "words" } else { "cues" };
        let mut ui = Ui::open(
            |doc| {
                let mut captions = json!({
                    "id":"cc", "kind":"captions", "duration":"4s", "max_words":3,
                    "transform":{"position":[540,1500]}
                });
                captions[field] = if timed_words {
                    json!([
                        {"text":"hello", "t":"0s", "d":"0.4s"},
                        {"text":"world", "t":"0.4s", "d":"0.4s"},
                        {"text":"again", "t":"0.8s", "d":"0.4s"},
                        {"text":"keep", "t":"2s", "d":"0.4s"},
                        {"text":"this", "t":"2.4s", "d":"0.4s"},
                        {"text":"line", "t":"2.8s", "d":"0.4s"}
                    ])
                } else {
                    json!([
                        {"text":"hello world again", "t":"0s", "d":"1.2s"},
                        {"text":"keep this line", "t":"2s", "d":"1.2s"}
                    ])
                };
                let main = doc["main"].clone();
                doc["compositions"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|c| c["id"] == main)
                    .unwrap()["layers"]
                    .as_array_mut()
                    .unwrap()
                    .push(captions);
            },
            &[("select", "cc"), ("time", "0.4")],
        );
        inspector_scroll_to(&mut ui, "cap-line-0");
        let lines = |ui: &Ui| ui.layer("cc")[field].as_array().unwrap().clone();
        let before = lines(&ui);
        ui.send("target-dblclick cap-line-0");
        ui.send("key cmd-a");
        ui.send("type hello world");
        ui.send("key enter");
        let corrected = lines(&ui);
        if timed_words {
            assert_eq!(corrected.len(), 5);
            assert_eq!(corrected[0]["text"], "hello");
            assert_eq!(corrected[1]["text"], "world");
            assert_eq!(corrected[0]["t"], "0s");
            assert_eq!(corrected[1]["t"], "0.6s");
            assert_eq!(
                corrected[2..],
                before[3..],
                "the later line keeps its timing"
            );
        } else {
            assert_eq!(corrected[0]["text"], "hello world");
            assert_eq!(corrected[0]["t"], before[0]["t"]);
            assert_eq!(corrected[0]["d"], before[0]["d"]);
            assert_eq!(corrected[1], before[1]);
        }
        ui.send("key cmd-z");
        assert_eq!(lines(&ui), before);
        ui.send("key cmd-shift-z");
        assert_eq!(lines(&ui), corrected);
        ui.send("target-click tab-assistant");
        ui.send("target-click tab-inspector");
        assert_eq!(lines(&ui), corrected);

        ui.send("target-dblclick cap-line-0");
        ui.send("key cmd-a");
        ui.send("key backspace");
        ui.send("key escape");
        assert_eq!(lines(&ui), corrected, "Escape keeps the caption line");
        ui.send("target-dblclick cap-line-0");
        ui.send("key cmd-a");
        ui.send("key backspace");
        ui.send("key enter");
        let kept = if timed_words {
            before[3..].to_vec()
        } else {
            before[1..].to_vec()
        };
        assert_eq!(lines(&ui), kept, "empty Enter removes only the edited line");
        ui.send("key cmd-z");
        assert_eq!(
            lines(&ui),
            corrected,
            "immediate Undo restores the removed line"
        );
        ui.send("key cmd-shift-z");
        assert_eq!(lines(&ui), kept);
    }
}

#[test]
#[ignore = "opens the editor and renders a local fixture; run with --ignored"]
fn deleting_a_version_stops_only_its_unfinished_download() {
    deleting_a_download_owner("version");
}

#[test]
#[ignore = "opens the editor and renders a local fixture; run with --ignored"]
fn deleting_a_project_stops_downloads_parked_on_other_pages() {
    deleting_a_download_owner("project");
}

#[test]
#[ignore = "opens the editor and renders a local fixture; run with --ignored"]
fn deleting_a_version_cleans_up_a_download_saved_inside_its_folder() {
    deleting_a_download_owner("version-inside");
}

#[test]
#[ignore = "opens the editor and renders a local fixture; run with --ignored"]
fn moving_a_workspace_to_the_trash_stops_its_projects_downloads() {
    deleting_a_download_owner("workspace");
}

fn deleting_a_download_owner(owner: &str) {
    let root = std::env::temp_dir().join(format!(
        "motioon-delete-download-{}-{owner}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = Ui::home(&dir);
    let space = home.join("motioon/Studio.motioonspace");
    let project = space.join("projects/promo.motioon");
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
    motioon_model::bundle::copy_project(&fixture, &project).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version":1,"name":"Acme"}"#,
    )
    .unwrap();
    for (id, started) in [("20261114-010000", 1), ("20261114-020000", 2)] {
        let made = project.join("productions").join(id);
        let edit = made.join("edit.motioon");
        motioon_model::bundle::copy_project(&fixture, &edit).unwrap();
        let mut session = motioon_model::Session::open(&edit).unwrap();
        let comp = session.project().main.clone();
        session
            .execute(
                "Keep the download active during deletion",
                vec![motioon_model::Command::SetCompValue {
                    comp,
                    path: "duration".into(),
                    value: "120s".into(),
                }],
            )
            .unwrap();
        std::fs::write(made.join("production.json"), json!({
            "id": id, "phase": "done", "started": started, "finished": started + 1,
            "bundle": edit,
            "formats": [{"id": "9x16", "label": "Instagram Story", "width": 1080, "height": 1920, "layout_issues": 0, "layout": "", "overrides": 0}]
        }).to_string()).unwrap();
    }
    let inside = owner == "version-inside";
    let newest = project.join("productions/20261114-020000");
    let saved = if inside {
        newest.join("downloads")
    } else {
        root.join("downloads")
    };
    std::fs::create_dir_all(&saved).unwrap();
    let earlier = saved.join("earlier-download.mp4");
    std::fs::copy(fixture.join("assets/clip.mp4"), &earlier).unwrap();
    let earlier_bytes = std::fs::read(&earlier).unwrap();
    let trash = root.join("trash");
    let ctl = root.join("control");
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .arg("--show")
        .arg(&project)
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        .env("MOTIOON_DEBUG_SAVE_DIR", &saved)
        // A workspace's question is Remove from List, Move to Trash or Cancel.
        .env(
            "MOTIOON_DEBUG_PROMPT_ANSWER",
            if owner == "workspace" { "1" } else { "0" },
        )
        .env("MOTIOON_DEBUG_TRASH", &trash)
        .env("HOME", &home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the editor starts");
    let mut ui = Ui {
        child,
        dir,
        ctl,
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    ui.send("redraw");
    if inside {
        ui.send("target-click dl-size:2");
    }
    ui.send("target-click dl-fps:60");
    ui.send("target-click result-download");
    ui.bounds("result-export-running");
    let started = Instant::now();
    let partial = loop {
        if let Some(path) = std::fs::read_dir(&saved)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p != &earlier)
        {
            break path;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the download did not begin writing"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    let record: Value =
        serde_json::from_str(&std::fs::read_to_string(newest.join("production.json")).unwrap())
            .unwrap();
    assert!(
        record["formats"][0]["exported"].is_null(),
        "the download must still be active"
    );
    let deleted = if owner.starts_with("version") {
        // Its download is parked in the version state while another version is visible.
        ui.send("target-click result-versions");
        ui.send("target-click version:1");
        ui.send("target-click result-versions");
        ui.send("target-click version-delete:0");
        assert!(
            project
                .join("productions/20261114-010000/edit.motioon/project.json")
                .exists()
        );
        newest
    } else if owner == "workspace" {
        // From the workspace's settings, with the project's download going on.
        ui.send("target-click ws-switch");
        ui.send("target-click ws-menu-settings");
        ui.send("target-click overview-delete");
        space.clone()
    } else {
        // Its preview is cached on the Projects page when the card is deleted.
        ui.send("target-click nav-projects");
        ui.send("target-click project-delete:promo");
        project
    };
    let stopped = Instant::now();
    while deleted.exists() || partial.exists() {
        assert!(
            stopped.elapsed() < Duration::from_secs(10),
            "deleting {owner} left its render running and partial file behind"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    ui.send("redraw");
    let saved = if inside {
        trash.join("20261114-020000/downloads")
    } else {
        saved
    };
    let earlier = saved.join("earlier-download.mp4");
    assert_eq!(
        std::fs::read(&earlier).unwrap(),
        earlier_bytes,
        "a completed download must stay unchanged"
    );
    assert_eq!(
        std::fs::read_dir(&saved).unwrap().count(),
        1,
        "no orphan output should remain"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_menu_is_used_from_the_keyboard_as_on_the_web() {
    let custom = json!({"top": 111.0, "right": 77.0, "bottom": 133.0, "left": 55.0});
    let mut ui = Ui::open(
        |doc| {
            doc["formats"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|f| f["id"] == "1x1")
                .unwrap()["safe_area"] = custom.clone();
        },
        &[("format", "1x1")],
    );
    let area = |ui: &Ui| {
        ui.project()["formats"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == "1x1")
            .unwrap()["safe_area"]
            .clone()
    };
    ui.send("target-click toggle-safe");
    ui.bounds("safe-menu");
    // Tab goes into the open menu (Hide), ↓ to the first platform, Enter chooses it.
    ui.send("key tab");
    ui.send("key down");
    ui.send("key enter");
    assert_eq!(
        area(&ui),
        json!({"top": 60.0, "right": 60.0, "bottom": 60.0, "left": 60.0}),
        "Enter on the focused platform did not choose it"
    );
    // The keys reach the editor again: ⌘Z takes the choice back.
    ui.send("key cmd-z");
    assert_eq!(area(&ui), custom);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_safe_area_menu_closes_with_escape_a_press_outside_or_its_button() {
    let mut ui = Ui::open(|_| {}, &[]);
    let open = |ui: &mut Ui| ui.try_bounds("safe-menu").is_some();
    ui.send("target-click toggle-safe");
    assert!(open(&mut ui));
    ui.send("key escape");
    assert!(!open(&mut ui), "Escape closes it");
    ui.send("target-click toggle-safe");
    ui.send("target-click tl-ruler 0.1 0.5");
    assert!(!open(&mut ui), "a press outside closes it");
    ui.send("target-click toggle-safe");
    ui.send("target-click toggle-safe");
    assert!(!open(&mut ui), "its button closes it again");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_long_safe_area_option_stays_inside_its_menu_and_is_clickable() {
    for (format, preset) in [("1x1", "square"), ("4x5", "feed")] {
        let custom = json!({"top": 111.0, "right": 77.0, "bottom": 133.0, "left": 55.0});
        let mut ui = Ui::open(
            |doc| {
                if format == "4x5" {
                    doc["formats"].as_array_mut().unwrap().push(json!({
                        "id": "4x5", "name": "Portrait", "width": 1080, "height": 1350,
                        "safe_area": custom
                    }));
                } else {
                    doc["formats"]
                        .as_array_mut()
                        .unwrap()
                        .iter_mut()
                        .find(|f| f["id"] == format)
                        .unwrap()["safe_area"] = custom.clone();
                }
            },
            &[("format", format), ("MOTIOON_DEBUG_WINDOW", "960x620")],
        );
        ui.assert_compact_viewport();
        let area = |ui: &Ui| {
            ui.project()["formats"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["id"] == format)
                .unwrap()["safe_area"]
                .clone()
        };
        ui.send("target-click toggle-safe");
        let [mx, my, mw, mh] = ui.bounds("safe-menu");
        let label = format!("safe-{preset}-label");
        let [x, y, w, h] = ui.bounds(&label);
        assert!(
            h <= 24.0,
            "the long platform name stays on one line, the menu as wide as it: {w}x{h}"
        );
        assert!(
            x >= mx && y >= my && x + w <= mx + mw && y + h <= my + mh,
            "the option must stay inside the menu"
        );
        assert!(
            mx >= 0.0 && my >= 0.0 && mx + mw <= 960.0 && my + mh <= 620.0,
            "the menu must fit the minimum window"
        );
        ui.send(&format!("target-click {label} 0.5 0.5"));
        assert_eq!(
            area(&ui),
            json!({"top": 60.0, "right": 60.0, "bottom": 60.0, "left": 60.0})
        );
        ui.send("key cmd-z");
        assert_eq!(area(&ui), custom);
    }
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn many_formats_keep_toolbar_actions_reachable_and_reveal_the_selected_tab() {
    let check_toolbar = |ui: &mut Ui, making: bool| {
        if !making {
            show_frame_cost(ui);
        }
        let project = ui.bounds("toolbar-project");
        let formats = ui.bounds("toolbar-formats");
        let actions = ui.bounds("toolbar-actions");
        assert!(
            project[0] + project[2] <= formats[0] + 1.0,
            "title and formats overlap"
        );
        assert!(
            formats[0] + formats[2] <= actions[0] + 1.0,
            "formats and actions overlap"
        );
        let gear = ui.bounds("format-add");
        assert!(
            gear[2] >= 24.0 && gear[0] + gear[2] <= actions[0],
            "format gear must remain visible"
        );
        let status = ui.bounds(if making {
            "editor-making"
        } else {
            "perf-stats"
        });
        let mcp = ui.bounds("mcp-button");
        let export = ui.bounds("export-button");
        assert!(status[0] >= actions[0] && status[0] + status[2] <= mcp[0]);
        assert!(
            mcp[0] + mcp[2] <= export[0] && export[0] + export[2] <= 960.0,
            "toolbar actions must fit the compact window: MCP {mcp:?}, export {export:?}"
        );
    };
    let visible = |ui: &mut Ui, id: &str| {
        let strip = ui.bounds("format-tabs");
        let tab = ui.bounds(&format!("format:{id}"));
        assert!(
            tab[0] >= strip[0] - 1.0 && tab[0] + tab[2] <= strip[0] + strip[2] + 1.0,
            "selected tab {id} must be visible: {tab:?} in {strip:?}"
        );
        tab
    };
    for (count, making) in [(3, false), (18, false), (18, true)] {
        let mut env = vec![("MOTIOON_DEBUG_WINDOW", "960x620")];
        if making {
            env.push(("MOTIOON_DEBUG_MAKING", "2/500 Rendering the next scene"));
        }
        let mut ui = Ui::open(
            |doc| {
                doc["name"] =
                    json!("A long project title that still leaves room for its toolbar controls");
                let formats = doc["formats"].as_array_mut().unwrap();
                for i in 2..count {
                    formats.push(json!({"id": format!("qa{i}"),
                    "name": if count == 3 { "Portrait".to_string() } else { format!("Campaign variation {i} with a long descriptive format name") },
                    "width": 1000 + 2 * i, "height": 1000}));
                }
            },
            &env,
        );
        ui.assert_compact_viewport();
        check_toolbar(&mut ui, making);
        ui.send("target-click format-add");
        ui.bounds("format-preset:4x5");
        let [x, y, w, h] = ui.bounds("format-popup");
        assert!(
            x >= 7.5 && y >= 7.5 && x + w <= 952.5 && y + h <= 612.5,
            "format settings must keep their full border inside the compact window: {:?}",
            [x, y, w, h]
        );
        ui.send("target-wheel format-popup -5000");
        for target in ["format-width", "format-height", "format-custom-add"] {
            let [x, y, w, h] = ui.bounds(target);
            assert!(
                x >= 7.5 && y >= 7.5 && x + w <= 952.5 && y + h <= 612.5,
                "the bottom settings control {target} must remain reachable"
            );
        }
        ui.send("key escape");
        if !making {
            ui.send("target-click perf-stats");
            ui.bounds("perf-details");
            ui.send("key escape");
        }
        ui.send("target-click export-button");
        let popup = ui.bounds("export-popup");
        let viewport = ui.viewport();
        assert!(
            popup[0] >= 7.5
                && popup[1] >= 7.5
                && popup[0] + popup[2] <= viewport[0] - 7.5
                && popup[1] + popup[3] <= viewport[1] - 7.5,
            "the full export popup must fit the window: {popup:?} in {viewport:?}"
        );
        ui.send("target-wheel export-popup -5000");
        for target in ["export-codec:h264", "export-fps-60", "export-start"] {
            let [x, y, w, h] = ui.bounds(target);
            assert!(
                x >= popup[0]
                    && y >= popup[1]
                    && x + w <= popup[0] + popup[2]
                    && y + h <= popup[1] + popup[3],
                "the export control {target} must be reachable after scrolling: {:?}",
                [x, y, w, h]
            );
        }
        let last_format = format!("export-format:qa{}", count - 1);
        let [x, y, w, h] = ui.bounds(&last_format);
        assert!(
            x >= popup[0]
                && y >= popup[1]
                && x + w <= popup[0] + popup[2]
                && y + h <= popup[1] + popup[3],
            "the last format must remain reachable alongside the export controls"
        );
        ui.send(&format!("target-click {last_format}"));
        ui.send(&format!("target-click {last_format}"));
        ui.bounds("export-codec:h264");
        ui.send("key escape");

        // Scrolling survives unrelated redraws, and the last tab is still clickable.
        ui.send("target-wheel format-tabs -5000");
        let last = format!("qa{}", count - 1);
        let before = visible(&mut ui, &last);
        ui.send("redraw");
        assert_eq!(visible(&mut ui, &last), before);
        ui.send(&format!("target-click format:{last}"));
        assert_eq!(ui.bounds("format-active"), visible(&mut ui, &last));

        // A keyboard selection reveals a tab that was scrolled away.
        ui.send("key cmd-k");
        ui.send("type Format: TikTok");
        ui.send("key enter");
        assert_eq!(ui.bounds("format-active"), visible(&mut ui, "9x16"));
        // Adding a format also reveals its newly created tab.
        ui.send("target-click format-add");
        ui.send("target-click format-preset:4x5");
        ui.send("key escape");
        assert_eq!(ui.bounds("format-active"), visible(&mut ui, "4x5"));
        assert_eq!(ui.project()["formats"].as_array().unwrap().len(), count + 1);
        check_toolbar(&mut ui, making);
    }
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn moved_keyframes_stay_selected_through_undo_and_redo() {
    let mut ui = Ui::open(|_| {}, &[("MOTIOON_DEBUG_PANES", "360,400")]);
    ui.send("target-click row:title 0.009 0.5");
    let [x0, y0, w, h] = ui.bounds("key:title:transform.scale:0");
    let [x1, _, _, _] = ui.bounds("key:title:transform.scale:1");
    let [ox, oy, ow, oh] = ui.bounds("key:title:opacity:1");
    ui.send(&format!("click {} {}", x0 + w / 2., y0 + h / 2.));
    ui.send(&format!("click {} {} shift", ox + ow / 2., oy + oh / 2.));
    ui.send(&format!(
        "drag {} {} {} {} cmd",
        x0 + w / 2.,
        y0 + h / 2.,
        (x0 + x1 + w) / 2.,
        y0 + h / 2.
    ));
    let moved = ui.layer("title");
    assert_eq!(moved["transform"]["scale"]["keyframes"][0]["t"], "0.7s");
    assert_eq!(moved["opacity"]["keyframes"][1]["t"], "1.1s");
    ui.send("key cmd-z");
    let before = ui.project();
    ui.send("key cmd-shift-z");
    assert_eq!(ui.layer("title"), moved);
    ui.send("key cmd-z");
    assert_eq!(ui.project(), before);
    ui.send("key backspace");
    let title = ui.layer("title");
    assert_eq!(
        title["transform"]["scale"]["keyframes"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(title["transform"]["scale"]["keyframes"][0]["t"], "1.1s");
    assert_eq!(title["opacity"]["keyframes"].as_array().unwrap().len(), 1);
    assert_eq!(title["opacity"]["keyframes"][0]["t"], "0.3s");
    ui.send("key cmd-z");
    assert_eq!(ui.project(), before);

    // Undoing pasted keys removes the selection too. Delete must neither remove the
    // underlying layer nor add a no-op history step that destroys Redo.
    ui.send("target-click key:title:transform.scale:0");
    let [ox, oy, ow, oh] = ui.bounds("key:title:opacity:1");
    ui.send(&format!("click {} {} shift", ox + ow / 2., oy + oh / 2.));
    ui.send("key cmd-c");
    ui.send("key cmd-v");
    let pasted = ui.project();
    assert_eq!(
        ui.layer("title")["transform"]["scale"]["keyframes"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    ui.send("key cmd-z");
    assert_eq!(ui.project(), before);
    ui.send("key backspace");
    assert_eq!(ui.project(), before);
    ui.send("key cmd-shift-z");
    assert_eq!(ui.project(), pasted);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn undo_deselects_equal_keyframes_when_their_identity_is_ambiguous() {
    for collision in [true, false] {
        let mut ui = Ui::open(
            |doc| {
                let title = doc["compositions"][0]["layers"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|layer| layer["id"] == "title")
                    .unwrap();
                title["transform"]["scale"] = json!({"keyframes":[
                    {"t":"0.3s","v":[1,1]}, {"t":"0.7s","v":[1,1]}
                ]});
            },
            &[("MOTIOON_DEBUG_PANES", "360,400")],
        );
        ui.send("target-click row:title 0.009 0.5");
        let [x0, y, w, h] = ui.bounds("key:title:transform.scale:0");
        let [x1, _, _, _] = ui.bounds("key:title:transform.scale:1");
        ui.send("target-click key:title:transform.scale:0");
        if !collision {
            ui.send(&format!("click {} {} shift", x1 + w / 2., y + h / 2.));
        }
        ui.send(&format!(
            "drag {} {} {} {} cmd",
            x0 + w / 2.,
            y + h / 2.,
            x1 + w / 2.,
            y + h / 2.
        ));
        let moved = ui.project();
        assert_eq!(
            ui.layer("title")["transform"]["scale"]["keyframes"]
                .as_array()
                .unwrap()
                .len(),
            if collision { 1 } else { 2 }
        );
        if !collision {
            // Re-select only the first of two moved, equal-valued keys before Undo.
            ui.send("key escape");
            ui.send("target-click key:title:transform.scale:0");
        }
        ui.send("key cmd-z");
        let restored = ui.project();
        assert_eq!(
            ui.layer("title")["transform"]["scale"]["keyframes"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        ui.send("key backspace");
        assert_eq!(
            ui.project(),
            restored,
            "ambiguous key selection must not delete a different key or layer"
        );
        ui.send("key cmd-shift-z");
        assert_eq!(ui.project(), moved, "no-op Delete must preserve Redo");
    }
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn cancelling_a_media_drag_does_not_add_a_layer_on_release() {
    let document = |value: Value| {
        let mut project: motioon_model::Project = serde_json::from_value(value).unwrap();
        // Deleting and restoring a layer appends its overrides; serialization also writes defaults.
        for format in &mut project.formats {
            format
                .overrides
                .sort_by(|a, b| (&a.layer.0, &a.path).cmp(&(&b.layer.0, &b.path)));
        }
        project
    };
    let mut ui = Ui::open(|_| {}, &[("left-tab", "media")]);
    let before = ui.project();
    let before_document = document(before.clone());
    let [x, y, w, h] = ui.bounds("asset-poster");
    let (sx, sy) = (x + w / 2., y + h / 2.);
    ui.send(&format!("drag {sx} {sy} 600 330 hold"));
    ui.send("key escape");
    ui.send("up 600 330");
    assert_eq!(ui.project(), before, "Escape cancels the pending drop");
    // Cancelling the drag preserves the original layer selection.
    ui.send("key backspace");
    assert!(ui.layer("title").is_null());
    ui.send("target-click toast-undo");
    assert_eq!(document(ui.project()), before_document);

    // The next ordinary drag still inserts one layer at the playhead, as one undo step.
    ui.send(&format!("drag {sx} {sy} 600 330"));
    let added = ui.layer("poster");
    assert_eq!(added["asset"], "poster");
    assert_eq!(added["start"], "2.5s");
    ui.send("key cmd-z");
    assert_eq!(document(ui.project()), before_document);
    ui.send("key cmd-shift-z");
    assert_eq!(ui.layer("poster"), added);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn many_workspaces_keep_readable_rows_and_long_names_stay_inside_starter_cards() {
    let root = std::env::temp_dir().join(format!("motioon-many-workspaces-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = Ui::home(&dir);
    let mut known = Vec::new();
    for i in 0..20 {
        let space = home.join(format!("motioon/Workspace-{i:02}.motioonspace"));
        std::fs::create_dir_all(space.join("projects")).unwrap();
        let name = if i == 0 {
            "Worldwide Product Stories for Independent Creators and Small Businesses Across Europe, Asia and the Americas".to_string()
        } else {
            format!("Campaign {i:02}: International Product Story Studio")
        };
        std::fs::write(
            space.join("workspace.json"),
            json!({"schema_version":1,"name":name}).to_string(),
        )
        .unwrap();
        if i == 0 {
            motioon_model::bundle::copy_project(
                &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../tests/fixtures/full.motioon"),
                &space.join("projects/promo.motioon"),
            )
            .unwrap();
        }
        known.push(json!({"path":space,"opened":3000-i}));
    }
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        serde_json::to_string(&known).unwrap(),
    )
    .unwrap();
    let ctl = root.join("control");
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        .env("MOTIOON_DEBUG_WINDOW", "760x520")
        .env("HOME", &home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the editor starts");
    let mut ui = Ui {
        child,
        dir,
        ctl,
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    ui.send("target-click ws-switch");
    assert!(
        ui.bounds("ws-menu:0")[3] >= 36.0,
        "a long menu must scroll without compressing its rows"
    );
    ui.send("wheel 220 280 -100");
    for target in [
        "ws-menu:19",
        "ws-menu-settings",
        "ws-menu-new",
        "ws-menu-open",
    ] {
        let [_, y, _, h] = ui.bounds(target);
        assert!(
            y >= 8.0 && y + h <= 512.0,
            "{target} must be reachable inside the window: y={y}, h={h}"
        );
        assert!(h >= 32.0, "{target} must keep its row height");
    }
    ui.send("target-click ws-menu-settings");
    assert!(
        ui.try_bounds("overview-title").is_some(),
        "the settings action remains usable with a long workspace name"
    );
    ui.send("target-click ws-switch");
    ui.send("wheel 220 280 -100");
    ui.send("target-click ws-menu:19");
    let card = ui.bounds("first-announcement");
    let brand = ui.bounds("first-announcement-brand");
    assert!(
        brand[0] >= card[0] && brand[0] + brand[2] <= card[0] + card[2],
        "the brand label must fit its starter card: {brand:?} in {card:?}"
    );
    assert!(
        brand[3] >= 20.0,
        "the long brand name wraps into its two lines"
    );
    ui.send("target-click ws-switch");
    ui.send("key escape");
    assert!(
        ui.try_bounds("ws-menu:19").is_none(),
        "Escape closes the menu after scrolling"
    );
}

#[test]
#[ignore = "opens the editor and renders a local fixture; run with --ignored"]
fn quitting_cleans_up_home_downloads_before_the_process_ends() {
    for (name, command) in [
        ("shortcut", "key cmd-q\nkey cmd-q"),
        ("appkit", "quit-app"),
        ("close", "close-window"),
        ("close-shortcut", "key cmd-w"),
    ] {
        close_a_download_owner(name, command, false);
    }
}

#[test]
#[ignore = "opens background windows and renders a local fixture; run with --ignored"]
fn closing_home_stops_its_download_and_keeps_the_editor_open() {
    for command in ["key cmd-w", "close-window"] {
        close_a_download_owner("two-windows", command, true);
    }
}

#[test]
#[ignore = "opens the editor, renders, and uses a local ACP fixture; run with --ignored"]
fn quitting_after_generating_again_still_cleans_up_the_previous_download() {
    close_a_download_owner("generate", "key cmd-q", false);
}

#[test]
#[ignore = "opens the editor and kills only its own scratch process; run with --ignored"]
fn a_crashed_download_does_not_publish_a_broken_video_or_take_the_retry_filename() {
    close_a_download_owner("crash", "", false);
}

fn close_a_download_owner(name: &str, command: &str, keep_editor: bool) {
    let root = std::env::temp_dir().join(format!(
        "motioon-close-download-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = Ui::home(&dir);
    let space = home.join("motioon/Studio.motioonspace");
    let project = space.join("projects/promo.motioon");
    let made = project.join("productions/20261114-010000");
    let edit = made.join("edit.motioon");
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
    motioon_model::bundle::copy_project(&fixture, &project).unwrap();
    motioon_model::bundle::copy_project(&fixture, &edit).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version":1,"name":"Close QA"}"#,
    )
    .unwrap();
    let mut session = motioon_model::Session::open(&edit).unwrap();
    let comp = session.project().main.clone();
    session
        .execute(
            "Keep the download active during close",
            vec![motioon_model::Command::SetCompValue {
                comp,
                path: "duration".into(),
                value: "120s".into(),
            }],
        )
        .unwrap();
    drop(session);
    std::fs::write(made.join("production.json"), json!({
        "id":"20261114-010000", "phase":"done", "started":1, "finished":2, "bundle":edit,
        "formats":[{"id":"9x16", "label":"Portrait", "width":1080, "height":1920, "layout_issues":0, "layout":"", "overrides":0}]
    }).to_string()).unwrap();
    let saved = root.join("downloads");
    std::fs::create_dir_all(&saved).unwrap();
    let earlier = saved.join("earlier.mp4");
    std::fs::copy(fixture.join("assets/clip.mp4"), &earlier).unwrap();
    let earlier_bytes = std::fs::read(&earlier).unwrap();
    let generate = name == "generate";
    let crashed = name == "crash";
    let output = saved.join(format!(
        "{}.mp4",
        motioon_media::export_stem(
            &motioon_model::Loaded::open(&edit).unwrap().project.name,
            "9x16"
        )
    ));
    let bin = home.join(".local/bin");
    if generate {
        std::fs::write(
            project.join("storyboard.md"),
            "# Close QA\n\n## Opening · 4 s\nOn screen: Close QA.\n",
        )
        .unwrap();
        let adapter =
            motioon_agent::agents_dir(&home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME))
                .join("node_modules/@agentclientprotocol/claude-agent-acp/dist/index.js");
        std::fs::create_dir_all(adapter.parent().unwrap()).unwrap();
        std::fs::write(adapter, include_str!("fixtures/held_context_agent.cjs")).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("claude"), "#!/bin/sh\nexit 99\n").unwrap();
        std::fs::write(
            home.join("context-control.json"),
            r#"{"probe":"running","finish":0}"#,
        )
        .unwrap();
    }
    let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .unwrap();
    let ctl = root.join("control");
    let start = || {
        Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
            .arg("--show")
            .arg(&project)
            .env("HOME", &home)
            .env("PATH", &path)
            .env("MOTIOON_DEBUG_BACKGROUND", "1")
            .env("MOTIOON_RESPONSIBLE", "1")
            .env("MOTIOON_DEBUG_CONTROL", &ctl)
            .env("MOTIOON_DEBUG_SAVE_DIR", &saved)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    };
    let mut ui = Ui {
        child: start(),
        dir,
        ctl: ctl.clone(),
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    ui.send("redraw");
    if keep_editor {
        ui.send("target-click project-open-editor");
        ui.send("windows");
        assert_eq!(
            std::fs::read_to_string(format!("{}.windows", ctl.display())).unwrap(),
            "2"
        );
    }
    ui.send("target-click dl-fps:60");
    ui.send("target-click result-download");
    ui.bounds("result-export-running");
    let started = Instant::now();
    let partial = loop {
        if let Some(path) = owned_export_staging(&saved) {
            break path;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the render did not create its output"
        );
        std::thread::sleep(Duration::from_millis(30));
    };
    if generate {
        ui.send("target-click ptab-storyboard");
        ui.send("target-click project-generate");
        let started = Instant::now();
        loop {
            let events =
                std::fs::read_to_string(home.join("context-events.jsonl")).unwrap_or_default();
            if events
                .lines()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .any(|row| row["kind"] == "probe")
            {
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "the local production did not start: {events}"
            );
            ui.send("redraw");
        }
        let record: Value =
            serde_json::from_str(&std::fs::read_to_string(made.join("production.json")).unwrap())
                .unwrap();
        assert!(
            record["formats"][0]["exported"].is_null(),
            "the previous download must still be active"
        );
    }
    if crashed {
        // Child is the exact single-process scratch app started above, never another editor.
        ui.child.kill().unwrap();
        assert!(!ui.child.wait().unwrap().success());
        assert!(
            !output.exists(),
            "a crash must not leave a broken file at the final name"
        );
    } else {
        std::fs::write(&ctl, format!("{command}\n")).unwrap();
    }
    if keep_editor {
        let editor_ctl = PathBuf::from(format!("{}.editor", ctl.display()));
        ui.ctl = editor_ctl;
        ui.batches = std::fs::read_to_string(ui.done_file())
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let started = Instant::now();
        loop {
            assert!(
                ui.child.try_wait().unwrap().is_none(),
                "closing Home must keep the other window alive"
            );
            ui.send("windows");
            if std::fs::read_to_string(format!("{}.windows", ui.ctl.display())).unwrap() == "1" {
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(15),
                "Home did not close after {command}"
            );
        }
        assert!(
            !partial.exists(),
            "the closed Home window must finish cleanup first"
        );
        ui.bounds("export-button");
        std::fs::write(&ui.ctl, "key cmd-q\n").unwrap();
    }
    if !crashed {
        wait_for_intentional_exit(&mut ui);
        assert!(
            !partial.exists(),
            "{command} left a partial download behind"
        );
    }
    assert_eq!(std::fs::read(&earlier).unwrap(), earlier_bytes);
    assert_eq!(
        std::fs::read_dir(&saved).unwrap().count(),
        if crashed { 2 } else { 1 }
    );
    // Reopening the same owner does not silently resume its interrupted download.
    ui.ctl = ctl.clone();
    std::fs::remove_file(ui.done_file()).ok();
    std::fs::remove_file(&ctl).ok();
    ui.batches = 0;
    ui.child = start();
    ui.wait_for_window();
    ui.send("redraw");
    if generate {
        // An interrupted latest production opens its storyboard for an explicit retry.
        ui.send("target-click ptab-result");
    }
    ui.bounds("result-download");
    assert!(ui.try_bounds("result-export-running").is_none());
    assert_eq!(
        std::fs::read_dir(&saved).unwrap().count(),
        if crashed { 2 } else { 1 }
    );
    if crashed {
        let read_record = || -> Value {
            serde_json::from_str(&std::fs::read_to_string(made.join("production.json")).unwrap())
                .unwrap()
        };
        assert!(read_record()["formats"][0]["exported"].is_null());
        ui.send("target-click dl-size:0.5");
        ui.send("target-click dl-fps:24");
        ui.send("target-click result-download");
        let started = Instant::now();
        while read_record()["formats"][0]["exported"].is_null() {
            assert!(
                started.elapsed() < Duration::from_secs(90),
                "the explicit retry did not finish"
            );
            ui.send("redraw");
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(
            read_record()["formats"][0]["exported"].as_str(),
            output.to_str()
        );
        assert_eq!(motioon_media::probe(&output).unwrap().width, 540);
        assert_eq!(std::fs::read(&earlier).unwrap(), earlier_bytes);
        assert!(
            partial.exists(),
            "do not delete a crash leftover without a durable ownership record"
        );
    }
    std::fs::write(&ctl, "quit-app\n").unwrap();
    wait_for_intentional_exit(&mut ui);
}

fn wait_for_intentional_exit(ui: &mut Ui) {
    let started = Instant::now();
    loop {
        if let Some(status) = ui.child.try_wait().unwrap() {
            assert!(
                status.success(),
                "intentional close must exit cleanly: {status}"
            );
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(15),
            "intentional close did not finish"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn owned_export_staging(folder: &std::path::Path) -> Option<PathBuf> {
    std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|path| {
            path.is_dir()
                && path
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with(".motioon-export-"))
                && std::fs::read_dir(path)
                    .ok()
                    .is_some_and(|entries| entries.flatten().any(|e| e.path().is_file()))
        })
}

#[test]
#[ignore = "opens the editor and renders a local fixture; run with --ignored"]
fn quitting_cleans_up_editor_exports_before_the_process_ends() {
    for (name, command) in [("shortcut", "key cmd-q\nkey cmd-q"), ("appkit", "quit-app")] {
        let folder = std::env::temp_dir().join(format!(
            "motioon-close-export-{}-{name}",
            std::process::id()
        ));
        std::fs::remove_dir_all(&folder).ok();
        std::fs::create_dir_all(&folder).unwrap();
        let output = folder.join("video.mp4");
        let mut ui = Ui::open(
            |doc| {
                let main = doc["main"].clone();
                doc["compositions"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|c| c["id"] == main)
                    .unwrap()["duration"] = json!("120s");
            },
            &[("export", output.to_str().unwrap())],
        );
        let started = Instant::now();
        while owned_export_staging(&folder).is_none() {
            assert!(
                started.elapsed() < Duration::from_secs(15),
                "the export did not start"
            );
            ui.send("redraw");
        }
        ui.bounds("export-cancel");
        std::fs::write(&ui.ctl, format!("{command}\n")).unwrap();
        wait_for_intentional_exit(&mut ui);
        assert!(
            !output.exists(),
            "{command} left a partial editor export behind"
        );
        assert_eq!(
            std::fs::read_dir(&folder).unwrap().count(),
            0,
            "the owned staging was cleaned"
        );
    }
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn replaced_pictures_refresh_without_reopening_the_editor() {
    let mut ui = Ui::open(
        |doc| doc["main"] = json!("media"),
        &[
            ("select", "media-poster"),
            ("time", "1.5"),
            ("MOTIOON_DEBUG_CANVAS", "1"),
        ],
    );
    let canvas = PathBuf::from(format!("{}.canvas.png", ui.ctl.display()));
    let poster = ui.dir.join("assets/poster.png");
    let original_file = std::fs::read(&poster).unwrap();
    let original_frame = std::fs::read(&canvas).unwrap();
    let original_pixels = image::load_from_memory(&original_frame).unwrap().to_rgba8();
    let original_project = ui.project();
    image::RgbaImage::from_pixel(270, 480, image::Rgba([255, 0, 255, 255]))
        .save(&poster)
        .unwrap();
    // Background windows need an explicit draw. The file watcher changes neither the
    // document nor the playhead; the same live canvas must see the changed pixels.
    std::thread::sleep(Duration::from_millis(300));
    ui.send("redraw");
    let replaced = std::fs::read(&canvas).unwrap();
    assert_ne!(
        replaced, original_frame,
        "a loaded picture must not remain stale after replacement"
    );
    std::fs::remove_file(&poster).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    ui.send("redraw");
    assert_ne!(
        std::fs::read(&canvas).unwrap(),
        replaced,
        "a deleted picture must leave the canvas"
    );
    std::fs::write(&poster, original_file).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    ui.send("redraw");
    let restored = image::load_from_memory(&std::fs::read(&canvas).unwrap())
        .unwrap()
        .to_rgba8();
    assert_eq!(restored.dimensions(), original_pixels.dimensions());
    // Re-uploading into another atlas position can round a sampled channel by one.
    let difference = restored
        .as_raw()
        .iter()
        .zip(original_pixels.as_raw())
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap_or(0);
    assert!(
        difference <= 1,
        "restoring the picture changed a channel by {difference}/255"
    );
    assert_eq!(
        ui.project(),
        original_project,
        "external media changes must not edit the document"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn duplicating_and_splitting_a_parent_run_from_the_keys_as_one_step_each() {
    // How a copy and a cut remap children in every format is the model's
    // (`layer_ops` tests); here ⌘D and ⌘B reach them, and each is one undo step.
    let mut ui = Ui::open(
        |doc| {
            let layers = doc["compositions"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|c| c["id"] == "main")
                .unwrap()["layers"]
                .as_array_mut()
                .unwrap();
            layers.iter_mut().find(|l| l["id"] == "card").unwrap()["duration"] = json!("4s");
            layers.push(
                json!({"id":"qa-late", "kind":"text", "text":"Late child", "size":40,
                "parent":"card", "start":"3s", "duration":"1s"}),
            );
        },
        &[("select", "card"), ("time", "2")],
    );
    let project = |ui: &Ui| serde_json::from_value::<motioon_model::Project>(ui.project()).unwrap();
    let before = project(&ui);
    ui.send("key cmd-d");
    assert_eq!(
        ui.layer("title-2")["parent"],
        "card-2",
        "⌘D copied the card with its children"
    );
    ui.send("key cmd-z");
    assert_eq!(project(&ui), before, "the copy is one undo step");
    // Undone, the copy was the one selected: the card again (its foot, under no child).
    ui.send("layer-click card 0.5 0.95");
    ui.send("key cmd-b");
    let split = project(&ui);
    assert_eq!(
        ui.layer("qa-late")["parent"],
        "card-2",
        "⌘B cut the card, its late child after it"
    );
    ui.send("key cmd-z");
    assert_eq!(project(&ui), before, "the cut is one undo step");
    ui.send("key cmd-shift-z");
    assert_eq!(project(&ui), split);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_split_and_trim_buttons_cut_a_video_as_one_step_each() {
    // How a cut keeps each format's timing is the model's (`layer_ops` tests); here the
    // canvas's split and trim buttons reach it, and each is one undo step.
    let mut ui = Ui::open(
        |doc| {
            doc["main"] = json!("media");
            let layers = doc["compositions"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|c| c["id"] == "media")
                .unwrap()["layers"]
                .as_array_mut()
                .unwrap();
            let clip = layers.iter_mut().find(|l| l["id"] == "media-clip").unwrap();
            clip["duration"] = json!("4s");
        },
        &[("select", "media-clip"), ("time", "2")],
    );
    let project = |ui: &Ui| serde_json::from_value::<motioon_model::Project>(ui.project()).unwrap();
    let before = project(&ui);
    ui.send("target-click layer-split");
    assert!(
        !ui.layer("media-clip-2").is_null(),
        "the split made a second clip"
    );
    ui.send("key cmd-z");
    assert_eq!(project(&ui), before, "the split is one undo step");
    for action in ["layer-trim-start", "layer-trim-end"] {
        ui.send(&format!("target-click {action}"));
        assert_ne!(project(&ui), before, "{action} changed nothing");
        ui.send("key cmd-z");
        assert_eq!(project(&ui), before, "{action} is one undo step");
    }
}

#[test]
#[ignore = "queries the background editor through macOS Accessibility; needs Accessibility permission"]
fn accessibility_can_seek_select_edit_and_undo() {
    let mut ui = Ui::open(|_| {}, &[("select", ""), ("inspector-scroll", "0")]);
    let helper = compile_accessibility_helper(&ui);
    let pid = ui.child.id().to_string();
    let ax = |label: &str, command: &str, value: Option<&str>| {
        let output = Command::new(&helper)
            .args([&pid, label, command])
            .args(value)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    };
    wake_accessibility(&helper, &pid, &mut ui);

    ax("Play", "AXPress", None);
    ui.send("redraw");
    ax("Pause", "AXPress", None);
    ui.send("redraw");
    ax("Playhead, seconds", "set", Some("1.5"));
    ui.send("redraw");
    assert_eq!(ax("Playhead, seconds", "get", None), "1.5");
    ax("Playhead, seconds", "AXIncrement", None);
    ui.send("redraw");
    let time = ax("Playhead, seconds", "get", None).parse::<f64>().unwrap();
    assert!((time - (1.5 + 1. / 30.)).abs() < 1e-8, "{time}");

    // The bottom of the list must be reachable even when the row isn't drawn.
    ax("Arka plan ışığı, layer", "AXPress", None);
    ui.send("redraw");
    assert_eq!(ax("Arka plan ışığı, layer", "selected", None), "true");
    ax("Başlık, layer", "AXPress", None);
    ui.send("redraw");
    assert_eq!(ax("Text content", "get", None), "motioon");
    ax("Text content", "AXPress", None);
    ui.send("type Accessibility scenario");
    ui.send("key enter");
    assert!(ui.project().to_string().contains("Accessibility scenario"));
    ax("Undo", "AXPress", None);
    ui.send("redraw");
    assert!(!ui.project().to_string().contains("Accessibility scenario"));
    ax("Redo", "AXPress", None);
    ui.send("redraw");
    assert!(ui.project().to_string().contains("Accessibility scenario"));

    ax("Assistant", "AXPress", None);
    ui.send("redraw");
    let hidden = Command::new(&helper)
        .args([&pid, "Text content", "get"])
        .output()
        .unwrap();
    assert_eq!(hidden.status.code(), Some(2));
    ax("Inspector", "AXPress", None);
    ui.send("redraw");
    assert_eq!(ax("Text content", "get", None), "Accessibility scenario");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn inspector_number_edits_temporarily_hide_the_canvas_selection() {
    let mut ui = Ui::open(
        |doc| {
            let card = doc["compositions"][0]["layers"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|layer| layer["id"] == "card")
                .unwrap();
            card["transform"]["position"] = json!([540, 850]);
        },
        &[("select", "card")],
    );
    inspector_reveal(&mut ui, "field-value-transform.position-Some(0)");
    // The outline is drawn above the picture with its corner handles.
    let has_outline = |ui: &mut Ui| {
        ui.send("redraw");
        ui.try_bounds("selection-corner-0").is_some()
    };
    let position = "field-value-transform.position-Some(0)";
    assert!(
        has_outline(&mut ui),
        "the selected card starts with an outline"
    );
    ui.send(&format!("target-click {position}"));
    ui.send("type 560");
    assert!(
        has_outline(&mut ui),
        "typing alone does not hide the outline"
    );
    ui.send("key enter");
    assert!(
        !has_outline(&mut ui),
        "Enter hides the outline after applying the value"
    );
    assert_eq!(
        ui.layer("card")["transform"]["position"][0].as_f64(),
        Some(560.)
    );

    std::thread::sleep(Duration::from_millis(2150));
    ui.send("redraw");
    assert!(
        has_outline(&mut ui),
        "the outline returns with the card still selected"
    );

    ui.send(&format!("target-click {position}"));
    ui.send("type 580");
    ui.send("target-click tab-assistant");
    assert_eq!(
        ui.layer("card")["transform"]["position"][0].as_f64(),
        Some(580.)
    );
    assert!(!has_outline(&mut ui), "losing focus hides the outline too");
    ui.send("target-click tab-inspector");

    let [x, y, w, h] = ui.bounds("field-label-transform.position-Some(0)");
    let (x, y) = (x + w / 2., y + h / 2.);
    ui.send(&format!("mdown {x} {y}"));
    ui.send(&format!("mdrag {} {y}", x + 30.));
    std::thread::sleep(Duration::from_millis(2150));
    ui.send("redraw");
    assert!(
        !has_outline(&mut ui),
        "a drag keeps the outline hidden past two seconds"
    );
    ui.send(&format!("mup {} {y}", x + 30.));
    assert!(
        !has_outline(&mut ui),
        "the delay starts when the drag is released"
    );
    assert_ne!(
        ui.layer("card")["transform"]["position"][0].as_f64(),
        Some(580.)
    );
    std::thread::sleep(Duration::from_millis(2150));
    ui.send("redraw");
    assert!(has_outline(&mut ui), "the outline returns after release");

    // The corner control uses the same Inspector edit affordance further down the panel.
    let radius = "field-label-shape.radius-None";
    let [_, y, ..] = ui.bounds(radius);
    let [width, height] = ui.viewport();
    if y > height - 300. {
        ui.send(&format!("wheel {} 300 -12", width - 100.));
        ui.send("frames 30");
    }
    ui.send(&format!("target-drag {radius} 0.5 0.5 6 0.5"));
    assert_ne!(ui.layer("card")["shape"]["radius"].as_f64(), Some(48.));
    assert!(
        !has_outline(&mut ui),
        "corner radius changes also hide the outline"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn overlapping_canvas_layers_can_be_picked_and_zoomed_without_editing_the_project() {
    let mut ui = Ui::open(
        |doc| {
            doc["compositions"][0]["layers"] = json!([
                {"id":"bottom", "name":"Bottom", "kind":"shape", "shape":{"type":"rect","size":[300,400]},
                 "fill":"#ff5500", "transform":{"position":[400,700]}},
                {"id":"top", "name":"Top", "kind":"shape", "shape":{"type":"rect","size":[150,180]},
                 "fill":"#aa33aa", "transform":{"position":[400,700]}},
                {"id":"later", "name":"Later", "kind":"shape", "shape":{"type":"rect","size":[150,180]},
                 "fill":"#eeffff", "start":"3s", "transform":{"position":[400,700]}}
            ]);
        },
        &[("select", "top"), ("MOTIOON_DEBUG_CANVAS", "1")],
    );
    let project = ui.project();
    let image = PathBuf::from(format!("{}.canvas.png", ui.ctl.display()));
    let before = std::fs::read(&image).unwrap();
    ui.send("layer-rclick top");
    assert!(ui.bounds("canvas-pick:top")[1] < ui.bounds("canvas-pick:bottom")[1]);
    assert!(ui.try_bounds("canvas-pick:later").is_none());
    ui.send("target-move canvas-pick:bottom");
    assert_ne!(
        std::fs::read(&image).unwrap(),
        before,
        "hover previews the back layer"
    );
    ui.send("key escape");
    assert!(ui.try_bounds("canvas-pick:bottom").is_none());
    assert_eq!(
        std::fs::read(&image).unwrap(),
        before,
        "Escape restores the selected outline"
    );
    ui.send("layer-rclick top");
    ui.send("target-click canvas-pick:bottom");
    assert!(ui.try_bounds("canvas-pick:top").is_none());
    ui.send("target-click canvas-zoom");
    ui.send("target-click canvas-zoom-selection");
    let view = canvas_view(&mut ui);
    assert!(view["zoom"].as_f64().unwrap() > 1.5, "{view}");
    assert!(
        view["x"].as_f64().unwrap() > 0.0,
        "the off-center layer should be centered: {view}"
    );
    // A right press where no layer is opens no menu and leaves the keys with the editor.
    let [x, y, _, _] = ui.bounds("canvas-zoom");
    ui.send(&format!("rclick {} {}", x - 60.0, y));
    ui.send("key cmd-0");
    assert_eq!(
        canvas_view(&mut ui)["zoom"].as_f64(),
        Some(1.0),
        "the keys reached the canvas"
    );
    assert_eq!(ui.project(), project);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn holding_preview_hides_canvas_adornments_until_the_key_is_released() {
    let mut ui = Ui::open(
        |_| {},
        &[("MOTIOON_DEBUG_CANVAS", "1"), ("inspector-scroll", "0")],
    );
    let image = PathBuf::from(format!("{}.canvas.png", ui.ctl.display()));
    let project = ui.project();
    let before = std::fs::read(&image).unwrap();
    ui.send("keydown v");
    assert_ne!(std::fs::read(&image).unwrap(), before);
    ui.send("keyup v");
    assert_eq!(std::fs::read(&image).unwrap(), before);
    assert_eq!(ui.project(), project);
    ui.send("target-click field-value-transform.position-Some(0)");
    ui.send("keydown v");
    ui.send("keyup v");
    assert_eq!(
        std::fs::read(&image).unwrap(),
        before,
        "typing in the Inspector does not start preview"
    );
    ui.send("key escape");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_motion_recipe_from_the_inspector_is_undoable() {
    let mut ui = Ui::open(
        |_| {},
        &[
            ("inspector-scroll", "0"),
            ("MOTIOON_DEBUG_WINDOW", "1280x900"),
        ],
    );
    ui.send("layer-click title");
    // Closed until asked for, at the Inspector's end.
    ui.send("target-wheel layer-inspector-scroll -5000");
    assert!(
        ui.try_bounds("motion:hero_reveal").is_none(),
        "shown closed"
    );
    ui.send("target-click motion-recipes");
    ui.send("target-wheel layer-inspector-scroll -5000");
    let [_, top, _, height] = ui.bounds("layer-inspector-scroll");
    let [_, y, _, h] = ui.bounds("motion:hero_reveal");
    assert!(
        y >= top && y + h <= top + height,
        "Motion at {y} with height {h} must be visible in the Inspector at {top} with height {height}"
    );
    ui.send("target-click motion:hero_reveal");
    let layer = ui.layer("title");
    assert!(
        layer["expressions"]
            .as_array()
            .is_some_and(|expressions| { expressions.iter().any(|e| e["path"] == "opacity") }),
        "{layer:?}"
    );
    ui.send("key cmd-z");
    assert!(ui.layer("title")["expressions"].is_null());
}

fn workspace_media_fixture(count: usize) -> Vec<Value> {
    (0..count).map(|i| json!({
        "file": format!("İstanbul_👩‍🎨_production_source_with_a_long_common_prefix_{i:04}.png"),
        "kind": "image",
        "description": format!("{} / 漢字 / item {i}", "A long but plausible description. ".repeat(6))
    })).collect()
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_large_media_grid_builds_nearby_cards_and_can_find_the_last_item() {
    let media = workspace_media_fixture(1000);
    let first = format!("ws-media:{}", media[0]["file"].as_str().unwrap());
    let last = format!("ws-media:{}", media[999]["file"].as_str().unwrap());
    let (mut ui, _) = open_workspace_fixture("large-media", &media, 0, &[]);
    ui.send("target-click nav-media");
    ui.send("frames 12");
    ui.write("library-work");
    let [initial, _]: [usize; 2] = serde_json::from_str(
        &std::fs::read_to_string(format!("{}.work", ui.ctl.display())).unwrap(),
    )
    .unwrap();
    assert!(
        (1..=48).contains(&initial),
        "initial viewport started {initial} thumbnail jobs"
    );
    eprintln!("1,000 media entries: {initial} thumbnail jobs started in the initial viewport");
    let [x, y, w, h] = ui.bounds(&first);
    assert!(
        ui.try_bounds(&last).is_none(),
        "offscreen cards should not be built"
    );
    ui.send(&format!("move {} {}", x + w / 2., y + h / 2.));
    ui.send(&format!("wheel {} {} -5000", x + w / 2., y + h / 2.));
    for _ in 0..8 {
        ui.send("redraw");
        if ui.try_bounds(&last).is_some() {
            break;
        }
    }
    ui.bounds(&last);
    // The debug target map tolerates entries from a recently painted frame.
    std::thread::sleep(Duration::from_millis(150));
    ui.send("redraw");
    assert!(
        ui.try_bounds(&first).is_none(),
        "the first row should be recycled"
    );
}

fn open_workspace_fixture(
    name: &str,
    media: &[Value],
    project_count: usize,
    env: &[(&str, &str)],
) -> (Ui, PathBuf) {
    open_workspace_library_fixture(name, media, &[], project_count, env)
}

fn open_workspace_library_fixture(
    name: &str,
    media: &[Value],
    components: &[Value],
    project_count: usize,
    env: &[(&str, &str)],
) -> (Ui, PathBuf) {
    // Valid documents without active formats isolate card and still requests from GPU rendering.
    let doc = json!({
        "schema_version": motioon_model::SCHEMA_VERSION,
        "formats": [], "compositions": [], "main": "main",
    })
    .to_string();
    open_workspace_components_fixture(name, media, components, &doc, project_count, env)
}

/// A workspace whose components are all the document `doc`.
fn open_workspace_components_fixture(
    name: &str,
    media: &[Value],
    components: &[Value],
    doc: &str,
    project_count: usize,
    env: &[(&str, &str)],
) -> (Ui, PathBuf) {
    let root = std::env::temp_dir().join(format!(
        "motioon-workspace-fixture-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = Ui::home(&dir);
    let space = home.join("motioon/Studio.motioonspace");
    std::fs::create_dir_all(space.join("media")).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        json!({
            "schema_version":1, "name":"👩‍🎨 İstanbul 漢字", "media":media, "components":components,
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        json!([{"path":space,"opened":1}]).to_string(),
    )
    .unwrap();
    if !components.is_empty() {
        std::fs::create_dir_all(space.join("components")).unwrap();
        for component in components {
            let id = component["id"].as_str().unwrap();
            std::fs::write(space.join("components").join(format!("{id}.json")), doc).unwrap();
        }
        assert_eq!(
            motioon_model::workspace::Workspace::load(&space)
                .unwrap()
                .components
                .len(),
            components.len()
        );
    }
    for i in 0..project_count {
        motioon_model::workspace::create_project(
            &space,
            &format!("International campaign {} {i:03}", "Ürün".repeat(20)),
            &["9x16".into()],
            2.,
            "",
        )
        .unwrap();
    }
    let ctl = root.join("control");
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        .env("MOTIOON_DEBUG_WINDOW", "960x620")
        .env("HOME", &home)
        .envs(env.iter().copied())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let ui = Ui {
        child,
        dir,
        ctl,
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    (ui, space)
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn workspace_empty_single_and_many_projects_keep_their_actions_reachable() {
    let media = workspace_media_fixture(1);
    let (mut empty, _) = open_workspace_fixture("empty", &[], 0, &[]);
    empty.send("target-click nav-media");
    empty.bounds("ws-media-add");
    assert!(empty.try_bounds("media-find").is_none());
    drop(empty);

    let (mut ui, _) = open_workspace_fixture(
        "many",
        &media,
        100,
        &[
            ("MOTIOON_DEBUG_WINDOW", "760x520"),
            ("MOTIOON_DEBUG_HIGH_CONTRAST", "1"),
            ("MOTIOON_DEBUG_REDUCE_MOTION", "1"),
            ("MOTIOON_DEBUG_APPEARANCE", "light"),
        ],
    );
    let [x, _, w, _] = ui.bounds("projects-new");
    assert!(x + w <= 760.);
    ui.send("target-click nav-media");
    ui.send("target-click media-find");
    ui.send("type no matching file");
    let target = format!("ws-media:{}", media[0]["file"].as_str().unwrap());
    std::thread::sleep(Duration::from_millis(150));
    ui.send("redraw");
    assert!(ui.try_bounds(&target).is_none());
    ui.send("key cmd-a");
    ui.send("type 0000.png");
    ui.bounds(&target);
    ui.send(&format!("target-click {target}"));
    ui.bounds("ws-media-add");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn workspace_components_keep_their_still_work_near_the_viewport() {
    let components: Vec<Value> = (0..500)
        .map(|i| {
            json!({
                "id": format!("component-{i:03}"),
                "name": format!("Component {i:03}"),
                "about": "Reusable for campaign titles",
            })
        })
        .collect();
    let (mut ui, _) = open_workspace_library_fixture("large-components", &[], &components, 0, &[]);
    ui.send("target-click nav-components");
    let first = "ws-component:component-000";
    let last = "ws-component:component-499";
    let [x, y, w, h] = ui.bounds(first);
    assert!(ui.try_bounds(last).is_none());
    ui.write("library-work");
    let [_, initial]: [usize; 2] = serde_json::from_str(
        &std::fs::read_to_string(format!("{}.work", ui.ctl.display())).unwrap(),
    )
    .unwrap();
    assert!(
        (1..=36).contains(&initial),
        "initial viewport made {initial} component stills"
    );
    eprintln!("500 component entries: {initial} still attempts in the initial viewport");
    ui.send(&format!("wheel {} {} -5000", x + w / 2., y + h / 2.));
    for _ in 0..8 {
        ui.send("redraw");
        if ui.try_bounds(last).is_some() {
            break;
        }
    }
    ui.bounds(last);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_app_library_and_the_brand_page_are_worked_with_the_keys() {
    let (mut ui, space) = open_workspace_fixture("keys-library", &[], 0, &[]);
    let components = |space: &PathBuf| -> usize {
        let ws: Value =
            serde_json::from_str(&std::fs::read_to_string(space.join("workspace.json")).unwrap())
                .unwrap();
        ws["components"].as_array().map_or(0, |c| c.len())
    };
    // Tab reaches a library card; Enter opens it in the item view, the keys in it.
    ui.send("target-click nav-library");
    let card = ui.bounds("library:quote");
    let mut reached = false;
    for _ in 0..40 {
        ui.send("key tab");
        if ui.try_bounds("focus-ring") == Some(card) {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab never reached the quote card");
    ui.send("key enter");
    let fork = ui.bounds("library-detail-fork:quote");
    // Tab goes through the view to its Fork: Enter forks it into the workspace.
    let before = components(&space);
    let mut reached = false;
    for _ in 0..20 {
        ui.send("key tab");
        if ui.try_bounds("focus-ring") == Some(fork) {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab never reached the view's Fork");
    ui.send("key enter");
    assert_eq!(
        components(&space),
        before + 1,
        "Enter on the view's Fork did not fork it"
    );
    ui.send("key escape");

    // On the Brand page a round of Tab goes through the page, not only the window's strip.
    ui.send("target-click nav-design");
    let tab = ui.bounds("nav-design");
    let mut stops = 0;
    for _ in 0..80 {
        ui.send("key tab");
        stops += 1;
        if ui.try_bounds("focus-ring") == Some(tab) {
            break;
        }
    }
    assert!(
        stops > 12,
        "a round of Tab on the Brand page has only {stops} stops"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_controls_focus_ring_shows_for_the_keys_only_and_moves_nothing() {
    let (mut ui, _) = open_workspace_fixture("focus-ring", &workspace_media_fixture(4), 0, &[]);
    let tabs = [
        "nav-projects",
        "nav-design",
        "nav-components",
        "nav-media",
        "nav-skills",
    ];
    ui.send("target-click nav-media");
    assert!(
        ui.try_bounds("focus-ring").is_none(),
        "a click showed the focus ring"
    );
    let before: Vec<[f64; 4]> = tabs.iter().map(|t| ui.bounds(t)).collect();
    // The keys reach a control: its ring shows, over it, and nothing moves.
    ui.send("key tab");
    let ring = ui.bounds("focus-ring");
    let after: Vec<[f64; 4]> = tabs.iter().map(|t| ui.bounds(t)).collect();
    assert_eq!(
        after, before,
        "focusing a control moved the workspace's tabs"
    );
    let skills = ui.bounds("nav-skills");
    assert_eq!(ring, skills, "the ring is not on the tab after Media");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_components_stills_come_after_the_page_has_opened() {
    let doc = motioon_model::library::item("lower-third").unwrap().text;
    let components: Vec<Value> = (0..3)
        .map(|i| json!({"id": format!("lower-{i}"), "name": format!("Lower third {i}")}))
        .collect();
    let (mut ui, _) =
        open_workspace_components_fixture("component-stills", &[], &components, doc, 0, &[]);
    ui.send("target-click nav-components");
    // The cards are there at once; each still takes its place when it is drawn.
    ui.bounds("ws-component:lower-0");
    let mut drawn = false;
    for _ in 0..40 {
        ui.send("redraw");
        if (0..3).all(|i| {
            ui.try_bounds(&format!("component-still:lower-{i}"))
                .is_some()
        }) {
            drawn = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(drawn, "the components' stills never came");
    assert!(
        ui.try_bounds("component-still-drawing:lower-0").is_none(),
        "a drawn still kept its placeholder"
    );
}

#[test]
#[ignore = "performance check on an idle Mac using background windows"]
fn a_small_media_page_draws_its_frames_at_most_a_tenth_slower_than_with_every_card_built() {
    let fixture = workspace_media_fixture(8);
    let run = |name: String, env: &[(&str, &str)]| {
        let (mut ui, _) = open_workspace_fixture(&name, &fixture, 0, env);
        ui.send("target-click nav-media");
        ui.write("measure-frames 15");
        ui.write("measure-frames 101");
        let mut values: Vec<u64> = serde_json::from_str(
            &std::fs::read_to_string(format!("{}.timing", ui.ctl.display())).unwrap(),
        )
        .unwrap();
        assert_eq!(values.len(), 101);
        values.sort_unstable();
        values[50]
    };
    // Taken in turns, so a Mac warming up or busy for a moment weighs on both sides alike,
    // and each side by its best median: noise only ever makes a frame slower.
    let (mut before, mut after) = (Vec::new(), Vec::new());
    for round in 0..3 {
        before.push(run(
            format!("perf-eager-{round}"),
            &[("MOTIOON_DEBUG_EAGER_GRID", "1")],
        ));
        after.push(run(format!("perf-window-{round}"), &[]));
    }
    let baseline = *before.iter().min().unwrap();
    let measured = *after.iter().min().unwrap();
    eprintln!(
        "Media frame medians (µs): eager {before:?}, windowed {after:?}; ratio {:.3}",
        measured as f64 / baseline as f64
    );
    assert!(
        baseline > 0 && measured * 100 <= baseline * 110,
        "small media collections exceeded the 10% frame budget"
    );
}

/// GPUI builds its accessibility tree once something first asks for it, in the next frame:
/// a background window draws that frame only when told to.
fn wake_accessibility(helper: &std::path::Path, pid: &str, ui: &mut Ui) {
    let _ = Command::new(helper).args([pid, "", "get"]).output();
    ui.send("redraw");
}

fn compile_accessibility_helper(ui: &Ui) -> PathBuf {
    let helper = ui.dir.parent().unwrap().join("editor-accessibility");
    let source =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/editor-accessibility.swift");
    let output = Command::new("swiftc")
        .arg("-module-cache-path")
        .arg(helper.with_extension("cache"))
        .arg(source)
        .arg("-o")
        .arg(&helper)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    helper
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn workspace_switch_menu_keeps_tab_focus_and_restores_its_trigger() {
    let (mut ui, _) = open_workspace_fixture("keyboard-menu", &[], 1, &[]);
    ui.send("target-click ws-switch");
    ui.bounds("ws-menu-settings");
    ui.send("key shift-tab");
    ui.send("key tab");
    ui.send("key tab");
    ui.send("key enter");
    assert!(ui.try_bounds("ws-menu-settings").is_none());
    ui.send("target-click ws-switch");
    ui.bounds("ws-menu-settings");
    ui.send("key tab");
    ui.send("key escape");
    ui.send("key space");
    ui.bounds("ws-menu-settings");
    ui.send("key escape");
}

#[test]
#[ignore = "queries the Workspace window through macOS Accessibility"]
fn workspace_accessibility_can_navigate_and_filter_media() {
    let fixture = workspace_media_fixture(12);
    let (mut ui, _) =
        open_workspace_fixture("ax", &fixture, 1, &[("MOTIOON_DEBUG_APPEARANCE", "dark")]);
    let helper = compile_accessibility_helper(&ui);
    let pid = ui.child.id().to_string();
    let ax = |label: &str, command: &str, value: Option<&str>| {
        Command::new(&helper)
            .args([&pid, label, command])
            .args(value)
            .output()
            .unwrap()
    };
    let check = |result: std::process::Output| {
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap().trim().to_owned()
    };
    wake_accessibility(&helper, &pid, &mut ui);
    check(ax("Media", "AXPress", None));
    ui.send("redraw");
    assert_eq!(check(ax("Media", "selected", None)), "true");
    check(ax("Find media", "set", Some("0011.png")));
    ui.send("redraw");
    assert_eq!(check(ax("Find media", "get", None)), "0011.png");
    check(ax(fixture[11]["file"].as_str().unwrap(), "AXPress", None));
    ui.send("redraw");
    assert_eq!(
        ax(fixture[0]["file"].as_str().unwrap(), "get", None)
            .status
            .code(),
        Some(2)
    );
    check(ax("Brand", "AXPress", None));
    ui.send("redraw");
    assert_eq!(ax("Find media", "get", None).status.code(), Some(2));
    check(ax("Guidelines", "set", Some("Keep title motion calm.")));
    check(ax("Save guidelines", "AXPress", None));
    ui.send("redraw");
    assert_eq!(
        check(ax("Guidelines", "get", None)),
        "Keep title motion calm."
    );
}

/// Scrolls the Inspector until `name` is in the upper half of its scrolled part (under the
/// layer's header), with room for a menu below it, or as far as it goes.
/// Scrolls the Inspector, by setting its scroll and not with the wheel, until `name` is in
/// the upper part of it: for a control under something that scrolls itself (a transcript),
/// which a wheel turned over it would scroll instead.
fn inspector_scroll_to(ui: &mut Ui, name: &str) {
    let (top, bottom) = ui
        .try_bounds("layer-inspector-scroll")
        .map_or((150.0, 550.0), |area| (area[1], area[1] + area[3]));
    for scroll in (0..=150).map(|i| i * 20) {
        ui.send(&format!("inspector-scroll {scroll}"));
        if let Some([_, y, _, h]) = ui.try_bounds(name)
            && y >= top
            && y + h <= bottom
        {
            return;
        }
    }
    panic!("the Inspector does not scroll {name} into view");
}

/// Scrolls the left panel with the wheel over it until `name` is in its upper part, clear of
/// the timeline below, as a person would scroll to it.
/// Opens the Captions tab's Voiceover section unless it is open already (it opens by itself
/// while the composition has no sound).
fn open_voiceover(ui: &mut Ui) {
    if ui.try_bounds("voiceover-text").is_none() {
        left_reveal(ui, "captions-voiceover");
        ui.send("target-click captions-voiceover");
        ui.send("frames 4");
    }
}

/// The toolbar's frame-cost badge, off until View ▸ Frame Cost turns it on (from the
/// palette here), unless it is on already.
fn show_frame_cost(ui: &mut Ui) {
    if ui.try_bounds("perf-stats").is_none() {
        ui.send("key cmd-k");
        ui.send("type Frame Cost");
        ui.send("key enter");
        ui.send("frames 2");
    }
}

fn left_reveal(ui: &mut Ui, name: &str) {
    let h = ui.viewport()[1];
    let mut last = None;
    for _ in 0..40 {
        let [x, y, w, bh] = ui.bounds(name);
        if y >= 60.0 && y + bh <= h * 0.6 {
            return;
        }
        // The end of the panel: fully in view is enough.
        if last == Some(y) && y >= 60.0 && y + bh <= h - 40.0 {
            return;
        }
        last = Some(y);
        let lines = if y < 60.0 { 3 } else { -3 };
        ui.send(&format!("wheel {} 300 {lines}", x + w / 2.0));
        ui.send("frames 10");
    }
    panic!("the left panel does not scroll {name} into view");
}

/// Opens the Inspector's Tools section (closed until asked for), where a layer's jobs are.
fn open_inspector_tools(ui: &mut Ui) {
    inspector_reveal(ui, "layer-tools");
    ui.send("target-click layer-tools");
}

fn inspector_reveal(ui: &mut Ui, name: &str) {
    let [w, h] = ui.viewport();
    let top = match ui.try_bounds("layer-inspector-scroll") {
        Some(area) => area[1],
        None => {
            let help = ui.bounds("inspector-help");
            help[1] + help[3] + 8.0
        }
    };
    let (mut last, mut step) = (None, 12i32);
    let mut down = None;
    for _ in 0..40 {
        let b = ui.bounds(name);
        if b[1] >= top && b[1] + b[3] <= top + (h - top) * 0.5 {
            return;
        }
        if last == Some(b[1]) {
            // The end of the Inspector: in view is enough (its menu opens above if need be).
            assert!(
                b[1] >= top && b[1] + b[3] <= h - 40.0,
                "the Inspector does not scroll {name} into view: {b:?}"
            );
            return;
        }
        last = Some(b[1]);
        // Big steps, halved each time it goes past.
        let below = b[1] >= top;
        if down.is_some_and(|d| d != below) {
            step = (step / 2).max(1);
        }
        down = Some(below);
        let lines = if below { -step } else { step };
        ui.send(&format!("wheel {} {} {lines}", w - 180.0, (top + h) * 0.5));
        ui.send("frames 10");
    }
    panic!("{name} did not come into view");
}

/// Opens the menu of `trigger`, checks `row` is in it and that `close` (`key escape`, or a
/// press outside: `target-click tl-ruler 0.1 0.5`) closes it without changing the document.
fn a_menu_closes(ui: &mut Ui, trigger: &str, row: &str, close: &str) {
    let before = ui.project();
    ui.send(&format!("target-click {trigger}"));
    assert!(
        ui.try_bounds(row).is_some(),
        "{trigger} did not open its menu"
    );
    ui.send(close);
    assert!(
        ui.try_bounds(row).is_none(),
        "`{close}` did not close the menu of {trigger}"
    );
    assert_eq!(
        ui.project()["compositions"],
        before["compositions"],
        "closing the menu of {trigger} changed the document"
    );
}

const ESCAPE: &str = "key escape";
const OUTSIDE: &str = "target-click tl-ruler 0.1 0.5";

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_stroke_paint_and_effect_menus_of_a_shape_choose_from_the_mouse_and_the_keys() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    let layers = comp["layers"].as_array_mut().unwrap();
                    let card = layers.iter_mut().find(|l| l["id"] == "card").unwrap();
                    card.as_object_mut().unwrap().remove("fill");
                    card["fills"] = json!([{"type": "linear", "stops": [
                        {"position": 0.0, "color": "#18181b"}, {"position": 1.0, "color": "#3f3f46"}
                    ]}]);
                    // An open path: the one shape with caps.
                    layers.push(json!({
                        "id": "line", "kind": "shape",
                        "shape": {"type": "path", "points": [{"position": [0, 0]}, {"position": [400, 0]}]},
                        "transform": {"position": [340, 300]},
                        "strokes": ["#ffffff"], "stroke": {"width": 40}
                    }));
                }
            }
        },
        &[("select", "card"), ("inspector-scroll", "0")],
    );
    let card = |ui: &Ui| ui.layer("card");

    // Paint type, with the mouse: one undo step.
    inspector_reveal(&mut ui, "fills-0-type");
    ui.send("target-click fills-0-type");
    ui.send("target-click paint-type-solid");
    assert!(
        ui.try_bounds("paint-type-solid").is_none(),
        "choosing a row closes the menu"
    );
    assert_eq!(card(&ui)["fills"][0]["type"], "solid", "{}", card(&ui));
    // Solid has a color field in place of the dropdown: ⌘Z still reaches the document.
    ui.send("key cmd-z");
    assert_eq!(
        card(&ui)["fills"][0]["type"],
        "linear",
        "⌘Z undoes the paint type in one step"
    );
    a_menu_closes(&mut ui, "fills-0-type", "paint-type-radial", ESCAPE);

    // Stroke align, with the mouse, then with the keys: ↓ goes into the rows (Inside), on
    // to Center and Outside, and Enter chooses.
    inspector_reveal(&mut ui, "stroke-align");
    ui.send("target-click stroke-align");
    ui.send("target-click align-inside");
    assert_eq!(card(&ui)["stroke"]["align"], "inside", "{}", card(&ui));
    ui.send("key cmd-z");
    assert_eq!(
        card(&ui)["stroke"]["align"],
        Value::Null,
        "⌘Z undoes the align in one step"
    );
    ui.send("target-click stroke-align");
    ui.send("key down");
    ui.send("key down");
    ui.send("key down");
    ui.send("key enter");
    assert!(
        ui.try_bounds("align-outside").is_none(),
        "Enter closes the menu"
    );
    assert_eq!(card(&ui)["stroke"]["align"], "outside", "{}", card(&ui));
    ui.send("key cmd-z");
    assert_eq!(
        card(&ui)["stroke"]["align"],
        Value::Null,
        "⌘Z after a choice from the keys"
    );
    a_menu_closes(&mut ui, "stroke-align", "align-center", OUTSIDE);

    // Width profile, behind the stroke settings button.
    ui.send("target-click stroke-more");
    inspector_reveal(&mut ui, "stroke-profile");
    ui.send("target-click stroke-profile");
    ui.send("target-click profile-taper");
    assert_eq!(
        card(&ui)["stroke"]["width_profile"],
        "taper",
        "{}",
        card(&ui)
    );
    ui.send("key cmd-z");
    assert_eq!(
        card(&ui)["stroke"]["width_profile"],
        Value::Null,
        "⌘Z undoes the profile in one step"
    );
    a_menu_closes(&mut ui, "stroke-profile", "profile-eye", ESCAPE);

    // Add effect, with the keys: the first effect (Gaussian blur).
    inspector_reveal(&mut ui, "effect-add");
    ui.send("target-click effect-add");
    ui.send("key down");
    ui.send("key enter");
    assert_eq!(card(&ui)["effects"][0]["type"], "blur", "{}", card(&ui));
    ui.send("key cmd-z");
    assert!(
        card(&ui)["effects"].as_array().is_none_or(|e| e.is_empty()),
        "⌘Z takes the effect off: {}",
        card(&ui)
    );
    a_menu_closes(&mut ui, "effect-add", "fx-add-blur", OUTSIDE);

    // The caps of an open path, selected from its timeline row: after the steps above, a
    // press on the line on the canvas leaves the card selected (not understood yet).
    ui.send("target-click row:line 0.1 0.5");
    inspector_reveal(&mut ui, "end-cap");
    ui.send("target-click start-cap");
    ui.send("target-click cap-round");
    assert_eq!(
        ui.layer("line")["stroke"]["start_cap"],
        "round",
        "{}",
        ui.layer("line")
    );
    ui.send("target-click end-cap");
    ui.send("key down");
    ui.send("key down");
    ui.send("key enter");
    assert_eq!(
        ui.layer("line")["stroke"]["end_cap"],
        "round",
        "{}",
        ui.layer("line")
    );
    ui.send("key cmd-z");
    assert_eq!(
        ui.layer("line")["stroke"]["end_cap"],
        Value::Null,
        "⌘Z undoes the end cap alone"
    );
    assert_eq!(ui.layer("line")["stroke"]["start_cap"], "round");
    ui.send("key cmd-z");
    assert_eq!(ui.layer("line")["stroke"]["start_cap"], Value::Null);
    a_menu_closes(&mut ui, "start-cap", "cap-square", ESCAPE);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_text_animation_outline_and_blend_menus_of_a_text_choose_from_the_mouse_and_the_keys() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    let title = comp["layers"]
                        .as_array_mut()
                        .unwrap()
                        .iter_mut()
                        .find(|l| l["id"] == "title")
                        .unwrap();
                    title["strokes"] = json!(["#000000"]);
                    title["stroke"] = json!({"width": 4});
                }
            }
        },
        &[("inspector-scroll", "0")],
    );
    let title = |ui: &Ui| ui.layer("title");

    // The "?" in the Inspector's header only shows tips.
    a_menu_closes(&mut ui, "inspector-help", "inspector-tip:Keyframe", ESCAPE);
    a_menu_closes(&mut ui, "inspector-help", "inspector-tip:Keyframe", OUTSIDE);

    // A text animation preset, with the mouse: one undo step.
    inspector_reveal(&mut ui, "text-anim-add");
    a_menu_closes(&mut ui, "text-anim-add", "anim-typewriter", ESCAPE);
    ui.send("target-click text-anim-add");
    ui.send("target-click anim-rise_by_word");
    assert!(
        ui.try_bounds("anim-rise_by_word").is_none(),
        "choosing a preset closes the menu"
    );
    let animators = title(&ui)["animators"].clone();
    assert_eq!(animators[0]["unit"], "word", "{animators}");

    // Its easing, with the keys: ↓ goes into the rows (Linear), on to Hold, Enter chooses.
    inspector_reveal(&mut ui, "ta-ease-0");
    ui.send("target-click ta-ease-0");
    ui.send("key down");
    ui.send("key down");
    ui.send("key enter");
    assert!(
        ui.try_bounds("ta-ease-0-1").is_none(),
        "Enter closes the menu"
    );
    assert_eq!(title(&ui)["animators"][0]["ease"], "hold", "{}", title(&ui));
    ui.send("key cmd-z");
    assert_eq!(
        title(&ui)["animators"],
        animators,
        "⌘Z undoes the easing alone"
    );
    a_menu_closes(&mut ui, "ta-ease-0", "ta-ease-0-0", OUTSIDE);
    ui.send("key cmd-z");
    assert!(
        title(&ui)["animators"]
            .as_array()
            .is_none_or(|a| a.is_empty()),
        "⌘Z takes the preset off: {}",
        title(&ui)
    );

    // The outline's align.
    inspector_reveal(&mut ui, "stroke-align");
    let align = title(&ui)["stroke"]["align"].clone();
    ui.send("target-click stroke-align");
    ui.send("target-click align-inside");
    assert_eq!(title(&ui)["stroke"]["align"], "inside", "{}", title(&ui));
    ui.send("key cmd-z");
    assert_eq!(
        title(&ui)["stroke"]["align"],
        align,
        "⌘Z undoes the align in one step"
    );
    a_menu_closes(&mut ui, "stroke-align", "align-outside", ESCAPE);

    // Blend, with the keys: ↓ into the rows (Normal), on to Darken and Multiply.
    inspector_reveal(&mut ui, "blend-mode");
    ui.send("target-click blend-mode");
    ui.send("key down");
    ui.send("key down");
    ui.send("key down");
    ui.send("key enter");
    assert_eq!(title(&ui)["blend"], "multiply", "{}", title(&ui));
    ui.send("key cmd-z");
    assert_eq!(
        title(&ui)["blend"],
        Value::Null,
        "⌘Z undoes the blend in one step"
    );
    ui.send("target-click blend-mode");
    ui.send("target-click blend-screen");
    assert_eq!(title(&ui)["blend"], "screen", "{}", title(&ui));
    a_menu_closes(&mut ui, "blend-mode", "blend-overlay", OUTSIDE);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn pass_through_is_offered_for_a_precomp_and_not_for_a_shape() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    comp["layers"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"id": "group", "kind": "precomp", "comp": "promo"}));
                }
            }
        },
        &[("select", "group"), ("inspector-scroll", "0")],
    );
    inspector_reveal(&mut ui, "blend-mode");
    ui.send("target-click blend-mode");
    ui.send("target-click blend-pass_through");
    assert_eq!(
        ui.layer("group")["blend"],
        "pass_through",
        "{}",
        ui.layer("group")
    );
    ui.send("key cmd-z");
    assert_eq!(ui.layer("group")["blend"], Value::Null, "⌘Z in one step");

    // A shape blends with a mode of its own: no pass through in its menu.
    ui.send("select title");
    inspector_reveal(&mut ui, "blend-mode");
    ui.send("target-click blend-mode");
    assert!(
        ui.try_bounds("blend-multiply").is_some(),
        "the menu is open"
    );
    assert!(ui.try_bounds("blend-pass_through").is_none());
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn an_effect_is_linked_to_its_layer_and_back_to_the_canvas() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    let title = comp["layers"]
                        .as_array_mut()
                        .unwrap()
                        .iter_mut()
                        .find(|l| l["id"] == "title")
                        .unwrap();
                    title["effects"] = json!([{"type": "drop_shadow"}]);
                }
            }
        },
        &[("inspector-scroll", "0")],
    );
    let space = |ui: &Ui| ui.layer("title")["effects"][0]["space"].clone();
    assert_eq!(space(&ui), Value::Null, "on the canvas by default");
    inspector_reveal(&mut ui, "fx-space-0");
    ui.send("target-click fx-space-0");
    assert_eq!(space(&ui), "layer", "{}", ui.layer("title"));
    ui.send("target-click fx-space-0");
    assert_eq!(
        space(&ui),
        Value::Null,
        "back on the canvas, written by omission"
    );
    ui.send("key cmd-z");
    assert_eq!(space(&ui), "layer", "⌘Z links it again in one step");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_captions_layer_is_exported_as_srt_from_its_menu() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            let comp = doc["compositions"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|c| c["id"] == main)
                .unwrap();
            comp["layers"].as_array_mut().unwrap().push(json!({
                "id": "subs", "kind": "captions", "start": "1s", "duration": "3s",
                "cues": [
                    {"t": "0s", "d": "1.5s", "text": "Merhaba"},
                    {"t": "1.5s", "d": "1s", "text": "iki\nsatır"}
                ]
            }));
        },
        &[("select", "subs")],
    );
    let folder = ui.dir.parent().unwrap().to_path_buf();
    let srts = |folder: &std::path::Path| -> Vec<PathBuf> {
        std::fs::read_dir(folder)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "srt"))
            .collect()
    };
    let before = srts(&folder);
    ui.send("target-rclick row:subs 0.1 0.5");
    ui.send("target-click layer-menu-export-srt");
    let written: Vec<PathBuf> = srts(&folder)
        .into_iter()
        .filter(|p| !before.contains(p))
        .collect();
    assert_eq!(
        written.len(),
        1,
        "one .srt next to the project: {written:?}"
    );
    // The layer's start is added, line breaks kept: the same file an agent's export_captions writes.
    let text = std::fs::read_to_string(&written[0]).unwrap();
    assert!(
        text.starts_with("1\n00:00:01,000 --> 00:00:02,500\nMerhaba\n\n2\n00:00:02,500 --> 00:00:03,500\niki\nsatır"),
        "{text}"
    );
    let _ = std::fs::remove_file(&written[0]);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_preview_is_drawn_at_the_format_size_and_sharper_when_zoomed_past_one_to_one() {
    let mut ui = Ui::open(|_| {}, &[]);
    let render_size = |ui: &mut Ui| -> (u32, u32) {
        ui.send("render-size");
        let text = std::fs::read_to_string(format!("{}.render", ui.ctl.display())).unwrap();
        let v: Vec<u32> = text
            .split_whitespace()
            .map(|n| n.parse().unwrap())
            .collect();
        (v[0], v[1])
    };
    // Fitted, the picture is smaller on screen than the format: drawn at the format's size.
    assert_eq!(render_size(&mut ui), (1080, 1920));
    // Zoomed far in: more pixels, at most twice the format, the same shape.
    ui.send("zoom 8");
    ui.send("redraw");
    let (w, h) = render_size(&mut ui);
    assert!(w > 1080 && w <= 2160, "{w}x{h}");
    assert_eq!(w * 1920, h * 1080, "{w}x{h}");
    // Playing, the format's size (the frame keeps its budget); paused, sharp again.
    ui.send("key space");
    ui.send("frames 3");
    assert_eq!(render_size(&mut ui), (1080, 1920), "while playing");
    ui.send("key space");
    ui.send("redraw");
    assert_eq!(render_size(&mut ui), (w, h), "paused again");
    // Scrubbing the time (the pointer over the ruler, scrubbing on): the format's size too,
    // and sharp again once the pointer leaves.
    ui.send("target-click tl-scrubbing");
    ui.send("target-move tl-ruler 0.6 0.5");
    ui.send("redraw");
    assert_eq!(render_size(&mut ui), (1080, 1920), "while scrubbing");
    ui.send("move 5 5");
    ui.send("redraw");
    ui.send("redraw");
    assert_eq!(render_size(&mut ui), (w, h), "after the scrub");
    // Back to the fit: the format's size again.
    ui.send("zoom 1");
    ui.send("redraw");
    assert_eq!(render_size(&mut ui), (1080, 1920));
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_text_on_a_thin_shape_is_listed_quietly_as_the_agent_is_told() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    let layers = comp["layers"].as_array_mut().unwrap();
                    // A rule drawn across a line of text: fine if meant.
                    layers.push(
                        json!({"id": "struck", "kind": "text", "text": "STRUCK LINE",
                        "size": 90, "transform": {"position": [540, 1400]}}),
                    );
                    layers.push(json!({"id": "rule", "kind": "shape",
                        "shape": {"type": "rect", "size": [700, 6]},
                        "transform": {"position": [540, 1400]}, "fills": ["#ffffff"]}));
                }
            }
        },
        &[("select", "")],
    );
    let format = ui.project()["formats"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let row = format!("layout-on-shape:{format}:struck:rule");
    until_shown(&mut ui, "layout-issues", true);
    ui.send("target-click layout-issues");
    until_shown(&mut ui, &row, true);
    ui.send(&format!("target-click {row}"));
    assert!(ui.try_bounds(&row).is_none(), "a click closes the list");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_layout_issue_is_fixed_from_its_row_with_the_move_the_agent_is_told() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    let title = comp["layers"]
                        .as_array_mut()
                        .unwrap()
                        .iter_mut()
                        .find(|l| l["id"] == "title")
                        .unwrap();
                    // Past the right edge of the safe area (the card's child).
                    title["transform"]["position"] = json!([900, 380]);
                }
            }
        },
        &[("select", "")],
    );
    let format = ui.project()["formats"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let row = format!("layout-issue:{format}:title:text_outside_safe_area");
    let before = ui.layer("title")["transform"]["position"].clone();
    until_shown(&mut ui, "layout-issues", true);
    ui.send("target-click layout-issues");
    until_shown(&mut ui, &row, true);
    ui.send(&format!("target-click {row}:fix"));
    // The title moved in the main format itself (no override), and the issue is gone.
    let after = ui.layer("title")["transform"]["position"].clone();
    assert_ne!(after, before, "the title moved");
    assert_eq!(
        after[1].as_f64(),
        before[1].as_f64(),
        "only across: {after}"
    );
    let started = Instant::now();
    loop {
        if ui.try_bounds("layout-issues").is_none() {
            break;
        }
        ui.send("target-click layout-issues");
        let gone = ui.try_bounds(&row).is_none();
        ui.send("key escape");
        if gone {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the issue is still listed"
        );
    }
    ui.send("key cmd-z");
    let undone = ui.layer("title")["transform"]["position"].clone();
    assert_eq!(
        (undone[0].as_f64(), undone[1].as_f64()),
        (before[0].as_f64(), before[1].as_f64()),
        "⌘Z undoes the fix in one step"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_hovered_fill_blend_shows_on_the_canvas_without_changing_the_document() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    // On top of everything: yellow under cyan.
                    comp["layers"].as_array_mut().unwrap().push(json!({
                        "id": "probe", "kind": "shape",
                        "shape": {"type": "rect", "size": [200, 200]},
                        "transform": {"position": [540, 1000]},
                        "fills": ["#ffff00", "#00ffff"]
                    }));
                }
            }
        },
        &[
            ("select", "probe"),
            ("inspector-scroll", "0"),
            ("MOTIOON_DEBUG_CANVAS", "1"),
        ],
    );
    let canvas = PathBuf::from(format!("{}.canvas.png", ui.ctl.display()));
    let at = |path: &PathBuf| {
        let img = image::load_from_memory(&std::fs::read(path).unwrap())
            .unwrap()
            .to_rgba8();
        let p = img.get_pixel(540, 1000).0;
        [p[0], p[1], p[2]]
    };
    assert_eq!(at(&canvas), [0, 255, 255], "cyan over yellow");
    inspector_reveal(&mut ui, "fills-1-blend");
    ui.send("target-click fills-1-blend");
    // Pointing at Multiply previews it: yellow times cyan.
    let [x, y, w, h] = ui.bounds("blend-multiply");
    ui.send(&format!("move {} {}", x + w / 2.0, y + h / 2.0));
    ui.send("redraw");
    assert_eq!(at(&canvas), [0, 255, 0], "multiply previewed");
    assert_eq!(
        ui.layer("probe")["fills"][1].get("blend"),
        None,
        "the document is not changed by a preview"
    );
    // Off the menu: the fill as it is.
    ui.send("key escape");
    ui.send("redraw");
    assert_eq!(at(&canvas), [0, 255, 255], "the preview goes with the menu");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_keyframed_layer_is_fixed_from_its_row_with_its_motion_kept() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    let sub = comp["layers"]
                        .as_array_mut()
                        .unwrap()
                        .iter_mut()
                        .find(|l| l["id"] == "subtitle")
                        .unwrap();
                    // Its keyframes pushed past the safe area's right edge.
                    for key in sub["transform"]["position"]["keyframes"]
                        .as_array_mut()
                        .unwrap()
                    {
                        let x = key["v"][0].as_f64().unwrap();
                        key["v"][0] = json!(x + 500.0);
                    }
                }
            }
        },
        &[("select", "")],
    );
    let format = ui.project()["formats"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let row = format!("layout-issue:{format}:subtitle:text_outside_safe_area");
    let keys = |ui: &Ui| ui.layer("subtitle")["transform"]["position"]["keyframes"].clone();
    let before = keys(&ui);
    until_shown(&mut ui, "layout-issues", true);
    ui.send("target-click layout-issues");
    until_shown(&mut ui, &row, true);
    ui.send(&format!("target-click {row}:fix"));
    let after = keys(&ui);
    // Every keyframe moved by the same amount: the motion kept.
    let dx = |i: usize| after[i]["v"][0].as_f64().unwrap() - before[i]["v"][0].as_f64().unwrap();
    assert!(dx(0) < 0.0, "moved left: {after}");
    assert_eq!(dx(0), dx(1), "both keyframes alike: {after}");
    let started = Instant::now();
    loop {
        if ui.try_bounds("layout-issues").is_none() {
            break;
        }
        ui.send("target-click layout-issues");
        let gone = ui.try_bounds(&row).is_none();
        ui.send("key escape");
        if gone {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the issue is still listed"
        );
    }
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_layout_badge_checks_the_composition_open_on_the_canvas() {
    let mut ui = Ui::open(
        |doc| {
            doc["main"] = json!("promo");
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == "price-tag" {
                    // A text past the right edge, inside the precomp.
                    comp["layers"].as_array_mut().unwrap().push(json!({
                        "id": "tag-far", "kind": "text", "text": "FAR", "size": 90,
                        "transform": {"position": [1060, 900]}
                    }));
                }
            }
        },
        &[("select", "")],
    );
    let format = ui.project()["formats"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let row = format!("layout-issue:{format}:tag-far:text_outside_safe_area");
    // In the promo scene, its own layers: the precomp's inside is not listed.
    let listed = |ui: &mut Ui| {
        if ui.try_bounds("layout-issues").is_none() {
            return false;
        }
        ui.send("target-click layout-issues");
        let shown = ui.try_bounds(&row).is_some();
        ui.send("key escape");
        shown
    };
    for _ in 0..10 {
        ui.send("redraw");
    }
    assert!(
        !listed(&mut ui),
        "the precomp's own text is not the promo scene's issue"
    );
    // Inside the precomp: its text is.
    ui.send("enter promo-tag");
    let started = Instant::now();
    while !listed(&mut ui) {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the precomp's issue is not listed"
        );
        ui.send("redraw");
    }
}

#[cfg(feature = "window-capture")]
#[test]
#[ignore = "opens the editor (a background window); run with --ignored --features window-capture"]
fn a_linked_effect_shows_its_link_button_in_the_accent_color() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    let title = comp["layers"]
                        .as_array_mut()
                        .unwrap()
                        .iter_mut()
                        .find(|l| l["id"] == "title")
                        .unwrap();
                    title["effects"] = json!([{"type": "drop_shadow"}]);
                }
            }
        },
        &[("inspector-scroll", "0")],
    );
    inspector_reveal(&mut ui, "fx-space-0");
    // The most colorful pixel of the button (max − min of its channels): gray is near 0.
    let colorful = |ui: &mut Ui| -> u8 {
        ui.send("redraw");
        ui.send("window-capture");
        let shot = image::open(format!("{}.window.png", ui.ctl.display()))
            .unwrap()
            .to_rgba8();
        let [vw, _] = ui.viewport();
        let scale = shot.width() as f64 / vw;
        let [x, y, w, h] = ui.bounds("fx-space-0");
        let mut best = 0;
        for py in (y * scale) as u32..((y + h) * scale) as u32 {
            for px in (x * scale) as u32..((x + w) * scale) as u32 {
                let p = shot
                    .get_pixel(px.min(shot.width() - 1), py.min(shot.height() - 1))
                    .0;
                let (hi, lo) = (p[0].max(p[1]).max(p[2]), p[0].min(p[1]).min(p[2]));
                best = best.max(hi - lo);
            }
        }
        best
    };
    let before = colorful(&mut ui);
    ui.send("target-click fx-space-0");
    ui.send("move 5 5");
    let after = colorful(&mut ui);
    assert!(before < 40, "on the canvas the button is gray: {before}");
    assert!(
        after > 80,
        "linked, the icon takes the accent color: {after}"
    );
}

/// Draws frames until `name` is on screen (`true`) or gone (`false`): for what the editor
/// works out off the main thread, like the layout check.
fn until_shown(ui: &mut Ui, name: &str, shown: bool) {
    let started = Instant::now();
    while ui.try_bounds(name).is_some() != shown {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "{name} still {}",
            if shown { "missing" } else { "on screen" }
        );
        ui.send("redraw");
    }
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_layout_check_shows_what_the_agent_sees_and_a_row_goes_to_it() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    let title = comp["layers"]
                        .as_array_mut()
                        .unwrap()
                        .iter_mut()
                        .find(|l| l["id"] == "title")
                        .unwrap();
                    // Far past the right edge, from 2s on.
                    title["transform"]["position"] = json!([4000, 960]);
                    title["start"] = json!("2s");
                }
            }
        },
        &[("select", "")],
    );
    let format = ui.project()["formats"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let row = format!("layout-issue:{format}:title:outside_canvas");

    until_shown(&mut ui, "layout-issues", true);
    ui.send("target-click layout-issues");
    until_shown(&mut ui, &row, true);

    // Pointed at, the row outlines its layer on the canvas; off it, the outline goes.
    assert!(ui.try_bounds("layout-highlight").is_none());
    let [x, y, w, h] = ui.bounds(&row);
    ui.send(&format!("move {} {}", x + w / 2.0, y + h / 2.0));
    until_shown(&mut ui, "layout-highlight", true);
    let [bx, ..] = ui.bounds("layout-highlight");
    let [px, _, pw, _] = ui.bounds("canvas-picture");
    assert!(
        bx > px + pw,
        "the title's box, past the picture's right edge: {bx}"
    );
    ui.send(&format!("move {} {}", x + w / 2.0, y - 200.0));
    until_shown(&mut ui, "layout-highlight", false);

    // The row selects the layer and moves the playhead to where it was first seen.
    assert!(ui.try_bounds("selection-corner-0").is_none());
    ui.send(&format!("target-click {row}"));
    assert!(ui.try_bounds(&row).is_none(), "a row closes the list");
    assert!(
        ui.try_bounds("selection-corner-0").is_some(),
        "the title is selected"
    );
    ui.send("key m");
    let project = ui.project();
    let comp = project["compositions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == project["main"])
        .unwrap()
        .clone();
    let t: motioon_model::Time =
        serde_json::from_value(comp["markers"][0]["time"].clone()).unwrap();
    ui.send("key m");
    assert!((2.0..2.5).contains(&t.as_secs_f64()), "playhead at {t:?}");

    // The check follows the document: the title deleted, its issue goes; undo brings it back.
    ui.send("key backspace");
    let started = Instant::now();
    loop {
        // The badge gone (nothing left to fix), or its list without the title's row.
        if ui.try_bounds("layout-issues").is_none() {
            break;
        }
        ui.send("target-click layout-issues");
        let gone = ui.try_bounds(&row).is_none();
        ui.send("key escape");
        if gone {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the deleted title's issue is still listed"
        );
    }
    ui.send("key cmd-z");
    until_shown(&mut ui, "layout-issues", true);
    ui.send("target-click layout-issues");
    until_shown(&mut ui, &row, true);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_stroke_gets_a_blend_mode_of_its_own() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    let title = comp["layers"]
                        .as_array_mut()
                        .unwrap()
                        .iter_mut()
                        .find(|l| l["id"] == "title")
                        .unwrap();
                    title["strokes"] = json!(["#ffffff"]);
                    title["stroke"] = json!({"width": 4});
                }
            }
        },
        &[("inspector-scroll", "0")],
    );
    let stroke = |ui: &Ui| ui.layer("title")["strokes"][0].clone();
    inspector_reveal(&mut ui, "strokes-0-blend");
    ui.send("target-click strokes-0-blend");
    // A stroke blends with a mode: no pass through in its menu.
    assert!(ui.try_bounds("blend-pass_through").is_none());
    ui.send("target-click blend-difference");
    assert_eq!(stroke(&ui)["blend"], "difference", "{}", stroke(&ui));
    assert_eq!(ui.layer("title")["fills"][0].get("blend"), None);
    ui.send("key cmd-z");
    assert_eq!(
        stroke(&ui).get("blend"),
        None,
        "⌘Z in one step: {}",
        stroke(&ui)
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_fill_gets_a_blend_mode_of_its_own_and_keeps_it_when_its_type_changes() {
    let mut ui = Ui::open(
        |doc| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    let title = comp["layers"]
                        .as_array_mut()
                        .unwrap()
                        .iter_mut()
                        .find(|l| l["id"] == "title")
                        .unwrap();
                    title["fills"] = json!(["#ff0000", {"type": "linear", "stops": [
                        {"position": 0.0, "color": "#00ff00"},
                        {"position": 1.0, "color": "#0000ff"}
                    ]}]);
                }
            }
        },
        &[("inspector-scroll", "0")],
    );
    let fills = |ui: &Ui| ui.layer("title")["fills"].clone();

    // The second fill's own blend, with the mouse; the layer's blend stays normal.
    inspector_reveal(&mut ui, "fills-1-blend");
    ui.send("target-click fills-1-blend");
    ui.send("target-click blend-multiply");
    assert!(
        ui.try_bounds("blend-multiply").is_none(),
        "choosing a mode closes the menu"
    );
    assert_eq!(fills(&ui)[1]["blend"], "multiply", "{}", fills(&ui));
    assert_eq!(fills(&ui)[0].get("blend"), None, "{}", fills(&ui));
    assert_eq!(ui.layer("title")["blend"], Value::Null);

    // Another gradient type in its place keeps the blend.
    inspector_reveal(&mut ui, "fills-1-type");
    ui.send("target-click fills-1-type");
    ui.send("target-click paint-type-radial");
    assert_eq!(fills(&ui)[1]["type"], "radial", "{}", fills(&ui));
    assert_eq!(fills(&ui)[1]["blend"], "multiply", "{}", fills(&ui));
    ui.send("key cmd-z");
    ui.send("key cmd-z");
    assert_eq!(
        fills(&ui)[1].get("blend"),
        None,
        "⌘Z undoes the fill's blend in one step: {}",
        fills(&ui)
    );
    a_menu_closes(&mut ui, "fills-1-blend", "blend-screen", OUTSIDE);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_inspector_scrolls_exactly_to_the_end_of_its_content() {
    // A scrollbar overlay inside the padded scroll box once made the content 12 to 24 px
    // taller than it was: scrolled to the bottom, its end sits one padding (12 px) above
    // the box's bottom, not more.
    for select in ["", "title"] {
        let mut ui = Ui::open(|_| {}, &[("select", select), ("inspector-scroll", "5000")]);
        ui.send("frames 4");
        let end = ui.bounds("inspector-end");
        let Some([_, y, _, h]) = ui.try_bounds("scrollbar:inspector-scrollbar") else {
            continue;
        };
        let gap = y + h - end[1];
        assert!(
            (gap - 12.0).abs() <= 2.0,
            "selected '{select}': the content ends {gap} px above the box's bottom"
        );
    }
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_left_tab_that_fits_its_panel_does_not_scroll() {
    // The Background tab is short: nothing to scroll, so no scrollbar.
    let mut ui = Ui::open(|_| {}, &[("left-tab", "background")]);
    ui.send("frames 4");
    assert!(ui.try_bounds("bg-fill").is_some());
    assert!(
        ui.try_bounds("scrollbar:left-scrollbar").is_none(),
        "a tab that fits does not scroll"
    );
    // A long one still does: Elements, with its components.
    ui.send("left-tab elements");
    ui.send("frames 4");
    assert!(ui.try_bounds("scrollbar:left-scrollbar").is_some());
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn with_no_sound_the_captions_tab_opens_its_voiceover_and_says_why() {
    // A composition with nothing that sounds: no layers, no video behind it.
    let mut ui = Ui::open(
        |doc| {
            for comp in doc["compositions"].as_array_mut().unwrap() {
                comp["layers"] = serde_json::json!([]);
                comp["background"] = serde_json::json!("#000000");
            }
        },
        &[("left-tab", "captions")],
    );
    // Generate is off, and the Voiceover section is already open to make a sound.
    left_reveal(&mut ui, "voiceover-text");
    assert!(ui.try_bounds("voiceover-speak").is_some());
    // It still closes by hand.
    left_reveal(&mut ui, "captions-voiceover");
    ui.send("target-click captions-voiceover");
    ui.send("frames 4");
    assert!(ui.try_bounds("voiceover-text").is_none(), "closed by hand");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_sound_effect_is_described_and_made_with_elevenlabs_where_the_menu_says() {
    let mut ui = Ui::open(|_| {}, &[("left-tab", "sfx")]);

    // The tab is a description, where it goes in, and the way to make it: the button when
    // ElevenLabs is connected, else the way to the Integrations page.
    assert!(ui.try_bounds("sfx-target").is_some());
    assert!(
        ui.try_bounds("sfx-generate").is_some() || ui.try_bounds("sfx-integrations").is_some(),
        "the tab says how a sound is made"
    );
    assert!(
        ui.try_bounds("sfx-cat-whoosh_fast").is_none(),
        "no bank of ready-made sounds"
    );

    // Where a sound goes in is a menu next to the description.
    ui.send("target-click sfx-target");
    ui.send("frames 4");
    ui.send("target-click sfx-target-markers");
    ui.send("frames 4");
    assert!(
        ui.try_bounds("sfx-target-markers").is_none(),
        "choosing closes the menu"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_background_is_set_in_its_left_tab_which_the_inspector_row_and_the_keys_open() {
    let mut ui = Ui::open(
        |_| {},
        &[
            ("select", ""),
            ("left-tab", "media"),
            ("inspector-scroll", "0"),
        ],
    );
    let background = |ui: &Ui| {
        let project = ui.project();
        let main = project["compositions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == project["main"])
            .unwrap()
            .clone();
        main["background"].clone()
    };
    let before = background(&ui);

    // With nothing selected, the inspector shows the background as one row; a click opens
    // the left panel's Background tab, where the presets and the fill are.
    assert!(
        ui.try_bounds("bg-fill").is_none(),
        "the inspector has no fill editor"
    );
    ui.send("target-click inspector-background");
    ui.send("frames 4");
    assert!(
        ui.try_bounds("bg-fill").is_some(),
        "the row opened the Background tab"
    );
    left_reveal(&mut ui, "bg-color-7");
    ui.send("target-click bg-color-7");
    assert_eq!(background(&ui), serde_json::json!("#2563eb"));
    left_reveal(&mut ui, "bg-grad-1");
    ui.send("target-click bg-grad-1");
    assert_eq!(background(&ui)["fill"]["type"], "linear");
    ui.send("key cmd-z");
    ui.send("key cmd-z");
    assert_eq!(background(&ui), before, "each preset is one undo step");

    // ⌥⌘1 opens the left panel on Media, ⌥⌘3 on Background.
    ui.send("key alt-cmd-1");
    ui.send("frames 4");
    assert!(ui.try_bounds("media-add").is_some(), "Media shows");
    assert!(ui.try_bounds("bg-fill").is_none());
    ui.send("key alt-cmd-3");
    ui.send("frames 4");
    assert!(ui.try_bounds("bg-fill").is_some(), "Background shows");
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_background_and_variable_menus_choose_from_the_mouse_and_the_keys() {
    let mut ui = Ui::open(|_| {}, &[("select", ""), ("left-tab", "background")]);
    let background = |ui: &Ui| {
        let project = ui.project();
        let main = project["compositions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == project["main"])
            .unwrap()
            .clone();
        main["background"].clone()
    };
    let before = background(&ui);

    // The fill type, with the keys: ↓ into the rows (Solid), on to Linear, Enter chooses.
    left_reveal(&mut ui, "bg-fill");
    ui.send("target-click bg-fill");
    ui.send("key down");
    ui.send("key down");
    ui.send("key enter");
    assert!(
        ui.try_bounds("bg-fill-linear").is_none(),
        "Enter closes the menu"
    );
    assert_eq!(
        background(&ui)["fill"]["type"],
        "linear",
        "{}",
        background(&ui)
    );
    ui.send("key cmd-z");
    assert_eq!(
        background(&ui),
        before,
        "⌘Z undoes the fill type in one step"
    );
    // And with the mouse.
    ui.send("target-click bg-fill");
    ui.send("target-click bg-fill-radial");
    assert_eq!(
        background(&ui)["fill"]["type"],
        "radial",
        "{}",
        background(&ui)
    );
    ui.send("key cmd-z");
    assert_eq!(background(&ui), before);
    a_menu_closes(&mut ui, "bg-fill", "bg-fill-diamond", ESCAPE);

    // An image behind everything.
    left_reveal(&mut ui, "bg-media");
    ui.send("target-click bg-media");
    ui.send("target-click bg-asset-poster");
    assert_eq!(
        background(&ui)["media"]["asset"],
        "poster",
        "{}",
        background(&ui)
    );
    // The choice took the dropdown away with the menu: ⌘Z still reaches the document.
    ui.send("key cmd-z");
    assert_eq!(
        background(&ui),
        before,
        "⌘Z takes the image off in one step"
    );
    a_menu_closes(&mut ui, "bg-media", "bg-asset-clip", OUTSIDE);

    // A variable of the project (the left panel's Project tab).
    ui.send("left-tab project");
    ui.send("frames 4");
    let variables = |ui: &Ui| ui.project()["variables"].as_array().map_or(0, Vec::len);
    let count = variables(&ui);
    ui.send("target-click add-var");
    ui.send("target-click add-var-color");
    assert_eq!(variables(&ui), count + 1);
    assert_eq!(
        ui.project()["variables"][count]["type"],
        "color",
        "{}",
        ui.project()["variables"]
    );
    ui.send("key cmd-z");
    assert_eq!(
        variables(&ui),
        count,
        "⌘Z takes the variable off in one step"
    );
    ui.send("target-click add-var");
    ui.send("key down");
    ui.send("key enter");
    assert_eq!(
        ui.project()["variables"][count]["type"],
        "text",
        "{}",
        ui.project()["variables"]
    );
    a_menu_closes(&mut ui, "add-var", "add-var-number", ESCAPE);
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn the_captions_source_and_language_are_chosen_from_their_menus() {
    let mut ui = Ui::open(with_music, &[("select", ""), ("left-tab", "captions")]);
    let before = ui.project();
    // What to transcribe: the music layer, with the mouse. (A setting of the tab, not of
    // the document.)
    ui.send("target-click captions-source");
    ui.send("target-click captions-source-music");
    assert!(
        ui.try_bounds("captions-source-music").is_none(),
        "choosing a row closes the menu"
    );
    a_menu_closes(&mut ui, "captions-source", "captions-source-all", OUTSIDE);
    // The language, with the keys: ↓ into the rows (Auto-detect), on to the first language.
    ui.send("target-click captions-language");
    ui.send("key down");
    ui.send("key down");
    ui.send("key enter");
    assert!(
        ui.try_bounds("captions-lang-auto").is_none(),
        "Enter closes the menu"
    );
    a_menu_closes(&mut ui, "captions-language", "captions-lang-auto", ESCAPE);
    assert_eq!(
        ui.project(),
        before,
        "the captions tab's settings are not the document's"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_question_of_the_agent_is_answered_from_the_waiting_menu() {
    let root = std::env::temp_dir().join(format!("motioon-waiting-menu-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = Ui::home(&dir);
    let space = home.join("motioon/Studio.motioonspace");
    let project = space.join("projects/promo.motioon");
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
    motioon_model::bundle::copy_project(&fixture, &project).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version":1,"name":"Acme"}"#,
    )
    .unwrap();
    let made = project.join("productions/20261114-010000");
    let edit = made.join("edit.motioon");
    motioon_model::bundle::copy_project(&fixture, &edit).unwrap();
    std::fs::write(made.join("production.json"), json!({
        "id": "20261114-010000", "phase": "done", "started": 1, "finished": 2, "bundle": edit,
        "formats": [{"id": "9x16", "label": "Instagram Story", "width":1080, "height":1920, "layout_issues":0, "layout":"", "overrides":0}]
    }).to_string()).unwrap();
    // Discovery finds only this local adapter, which asks through its real MCP server; no
    // real provider or CLI runs.
    let adapter = motioon_agent::agents_dir(&home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME))
        .join("node_modules/@agentclientprotocol/claude-agent-acp/dist/index.js");
    std::fs::create_dir_all(adapter.parent().unwrap()).unwrap();
    std::fs::write(adapter, include_str!("fixtures/asking_agent.cjs")).unwrap();
    let bin = home.join(".local/bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("claude"), "#!/bin/sh\nexit 99\n").unwrap();
    let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .unwrap();
    let events = home.join("context-events.jsonl");
    let ctl = root.join("control");
    let child = Command::new(env!("CARGO_BIN_EXE_motioon-editor"))
        .arg("--show")
        .arg(&project)
        .env("MOTIOON_DEBUG_BACKGROUND", "1")
        .env("MOTIOON_RESPONSIBLE", "1")
        .env("MOTIOON_DEBUG_CONTROL", &ctl)
        .env("MOTIOON_DEBUG_WINDOW", "1280x800")
        .env("HOME", &home)
        .env("PATH", path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the editor starts");
    let mut ui = Ui {
        child,
        dir,
        ctl,
        batches: 0,
        code_batches: 0,
    };
    ui.wait_for_window();
    ui.send("redraw");
    let answered = |events: &PathBuf| -> Option<String> {
        let text = std::fs::read_to_string(events).unwrap_or_default();
        text.lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .find(|e| e["kind"] == "answer")
            .map(|e| e["text"].as_str().unwrap_or_default().to_string())
    };

    // The agent asks: the strip says so.
    ui.send("target-click bar-input");
    ui.send("type Make it");
    ui.send("target-click bar-send");
    let started = Instant::now();
    while ui.try_bounds("waiting").is_none() {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "no question waiting: {:?}",
            std::fs::read_to_string(&events)
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    // Escape, a press outside and its trigger close the menu; the question still waits.
    ui.send("target-click waiting");
    assert!(
        ui.try_bounds("waiting:0:0").is_some(),
        "the menu shows the question's choices"
    );
    ui.send("key escape");
    assert!(ui.try_bounds("waiting:0:0").is_none(), "Escape closes it");
    ui.send("target-click waiting");
    ui.send("target-click bar-input");
    assert!(
        ui.try_bounds("waiting:0:0").is_none(),
        "a press outside closes it"
    );
    ui.send("target-click waiting");
    ui.send("target-click waiting");
    assert!(
        ui.try_bounds("waiting:0:0").is_none(),
        "its trigger closes it again"
    );
    assert_eq!(
        answered(&events),
        None,
        "closing the menu answered the question"
    );

    // A choice answers the agent, and with nothing left waiting the trigger goes.
    ui.send("target-click waiting");
    ui.send("target-click waiting:0:1");
    let started = Instant::now();
    while answered(&events).is_none() {
        assert!(
            started.elapsed() < Duration::from_secs(15),
            "the agent got no answer"
        );
        ui.send("redraw");
    }
    assert_eq!(answered(&events).as_deref(), Some("The user chose: Calm"));
    ui.send("redraw");
    assert!(
        ui.try_bounds("waiting").is_none(),
        "the trigger stayed with nothing waiting"
    );
}

#[test]
#[ignore = "opens the editor (a background window); run with --ignored"]
fn a_document_changed_on_disk_is_reloaded_with_an_offer_to_undo_it() {
    let mut ui = Ui::open(|_| {}, &[]);
    let before = ui.layer("title")["text"].clone();
    let file = ui.dir.join("project.json");
    let mut doc = ui.project();
    let main = doc["main"].clone();
    for c in doc["compositions"].as_array_mut().unwrap() {
        if c["id"] == main {
            for l in c["layers"].as_array_mut().unwrap() {
                if l["id"] == "title" {
                    l["text"] = json!("from outside");
                }
            }
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&file, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    ui.send("redraw");
    ui.send("redraw");
    ui.send("target-click toast-undo");
    assert_eq!(ui.layer("title")["text"], before);
}
