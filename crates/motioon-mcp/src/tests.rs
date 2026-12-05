use super::*;
use serde_json::json;

/// Opens a server with a temporary copy of the sample project.
fn server() -> (MotioonServer, PathBuf) {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/project.json");
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("motioon-mcp-test-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(src, dir.join("project.json")).unwrap();
    (MotioonServer::open(dir.clone()).unwrap(), dir)
}

fn text(r: &CallToolResult) -> String {
    r.content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect::<Vec<_>>()
        .join("\n")
}

fn is_error(r: &CallToolResult) -> bool {
    r.is_error == Some(true)
}

fn steps(n: u32) -> Parameters<StepsArgs> {
    Parameters(StepsArgs { steps: Some(n) })
}

fn ops(ops: Value) -> Parameters<ApplyOpsArgs> {
    Parameters(serde_json::from_value(json!({ "ops": ops })).unwrap())
}

/// `add_reference` as the agent calls it, with a cancellation token of the test's own.
async fn add_reference(
    s: &MotioonServer,
    args: ReferenceArgs,
    cancel: tokio_util::sync::CancellationToken,
) -> CallToolResult {
    reply(s.add_reference_core(args, false, cancel).await).unwrap()
}

#[tokio::test]
async fn a_layer_is_split_duplicated_trimmed_and_arranged() {
    let (s, dir) = server();
    let file = dir.join("project.json");
    let split = |at: &str| {
        Parameters(SplitLayerArgs {
            layer: "card".into(),
            at: at.into(),
        })
    };
    let card = || {
        Parameters(OneLayerArgs {
            layer: "card".into(),
        })
    };
    let r = s.split_layer(split("1s")).await.unwrap();
    assert!(!is_error(&r), "{r:?}");
    let p = motioon_model::Loaded::open(&file).unwrap().project;
    let comp = p.main_composition().unwrap();
    assert_eq!(
        comp.layer(&"card".into()).unwrap().duration,
        Some(motioon_model::Time::from_secs_f64(1.0))
    );
    let second = comp.layer(&"card-2".into()).expect("second part");
    assert_eq!(second.start, motioon_model::Time::from_secs_f64(1.0));

    // A time that is not one and a time outside the layer are refused.
    let r = s.split_layer(split("soon")).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("Nothing was changed"),
        "{}",
        text(&r)
    );
    assert!(is_error(&s.split_layer(split("99s")).await.unwrap()));

    let r = s.duplicate_layer(card()).await.unwrap();
    assert!(!is_error(&r), "{r:?}");
    let p = motioon_model::Loaded::open(&file).unwrap().project;
    let comp = p.main_composition().unwrap();
    let copy = comp
        .layers
        .iter()
        .find(|l| l.name.ends_with("copy"))
        .expect("copy");
    // Child layers are duplicated too and attached to the copy.
    assert!(
        comp.layers
            .iter()
            .any(|l| l.parent.as_ref() == Some(&copy.id))
    );

    s.undo(steps(1)).await.unwrap();
    s.undo(steps(1)).await.unwrap();
    let p = motioon_model::Loaded::open(&file).unwrap().project;
    assert!(p.find_layer(&"card-2".into()).is_none());

    // Both edges in one call, one undo step: the start later, the end earlier.
    let trim = |start: Option<&str>, end: Option<&str>| {
        Parameters(TrimLayerArgs {
            layer: "card".into(),
            start: start.map(Into::into),
            end: end.map(Into::into),
        })
    };
    assert!(is_error(&s.trim_layer(trim(None, None)).await.unwrap()));
    let edges = |p: &Project| {
        let l = p
            .main_composition()
            .unwrap()
            .layer(&"card".into())
            .unwrap()
            .clone();
        (l.start, l.duration)
    };
    let untrimmed = edges(&motioon_model::Loaded::open(&file).unwrap().project);
    let r = s.trim_layer(trim(Some("0.5s"), Some("2s"))).await.unwrap();
    assert!(!is_error(&r), "{r:?}");
    s.undo(steps(1)).await.unwrap();
    assert_eq!(
        edges(&motioon_model::Loaded::open(&file).unwrap().project),
        untrimmed,
        "one undo step takes back both edges"
    );
    s.redo(steps(1)).await.unwrap();
    let p = motioon_model::Loaded::open(&file).unwrap().project;
    let card = p
        .main_composition()
        .unwrap()
        .layer(&"card".into())
        .unwrap()
        .clone();
    assert_eq!(card.start, motioon_model::Time::from_secs_f64(0.5));
    assert_eq!(card.duration, Some(motioon_model::Time::from_secs_f64(1.5)));

    // Draw order: to the front (to the end of the list together with its child layers).
    let arrange = |to: &str| {
        Parameters(ArrangeLayerArgs {
            layer: "card".into(),
            to: to.into(),
        })
    };
    let r = s.arrange_layer(arrange("sideways")).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("forward, backward, front, back"),
        "{}",
        text(&r)
    );
    let r = s.arrange_layer(arrange("front")).await.unwrap();
    assert!(!is_error(&r), "{r:?}");
    let p = motioon_model::Loaded::open(&file).unwrap().project;
    let comp = p.main_composition().unwrap();
    let pos = |id: &str| comp.layers.iter().position(|l| l.id.0 == id).unwrap();
    let children: Vec<usize> = comp
        .layers
        .iter()
        .enumerate()
        .filter(|(_, l)| l.parent.as_ref().is_some_and(|p| p.0 == "card"))
        .map(|(i, _)| i)
        .collect();
    assert!(children.iter().all(|&i| i > pos("card")));
    assert_eq!(
        *children.iter().max().unwrap_or(&pos("card")),
        comp.layers.len() - 1
    );
}

#[tokio::test]
async fn failed_batch_changes_nothing() {
    let (s, dir) = server();
    let before = std::fs::read_to_string(dir.join("project.json")).unwrap();
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "layer": "title", "path": "text", "value": "X"},
            {"op": "set_layer_value", "layer": "missing", "path": "text", "value": "Y"}
        ])))
        .await
        .unwrap();
    assert!(is_error(&r));
    assert!(text(&r).contains("op #1"), "{}", text(&r));
    assert_eq!(
        std::fs::read_to_string(dir.join("project.json")).unwrap(),
        before
    );
}

#[tokio::test]
async fn an_operation_missing_a_field_is_refused_with_its_name_and_an_example() {
    let (s, _dir) = server();
    let r = s
        .apply_ops(ops(json!([{"op": "remove_variable", "name": "product"}])))
        .await
        .unwrap();
    assert!(is_error(&r));
    let t = text(&r);
    assert!(t.contains("op #0 (remove_variable)"), "{t}");
    assert!(t.contains("missing field `id`"), "{t}");
    assert!(
        t.contains(r#"{"op": "remove_variable", "id": "product"}"#),
        "{t}"
    );
    assert!(t.contains("nothing was changed"), "{t}");
}

#[tokio::test]
async fn an_operation_without_its_name_is_refused_with_where_to_find_the_names() {
    let (s, _dir) = server();
    let r = s
        .apply_ops(ops(
            json!([{"layer": "title", "path": "text", "value": "X"}]),
        ))
        .await
        .unwrap();
    assert!(is_error(&r));
    assert!(text(&r).contains("needs `op`"), "{}", text(&r));
}

#[tokio::test]
async fn an_operation_that_stands_for_others_is_refused_under_the_name_it_was_sent_with() {
    let (s, _dir) = server();
    let r = s
        .apply_ops(ops(
            json!([{"op": "apply_text_preset", "preset": "rise_by_word"}]),
        ))
        .await
        .unwrap();
    assert!(is_error(&r));
    assert!(
        text(&r).contains("op #0 (apply_text_preset)"),
        "{}",
        text(&r)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn saved_script_reruns_in_place() {
    let (s, dir) = server();
    let code = r##"
        return params.heights.map((h, i) => ({
            id: `bar-${i}`, name: `Bar ${i + 1}`, kind: "shape",
            shape: {type: "rect", size: [100, h]}, fill: "#ffffff",
            transform: {position: [200 + i * 150, 1000], anchor: [0.5, 1]},
        }));
    "##;
    let run = |args: Value| async {
        s.run_script(Parameters(serde_json::from_value(args).unwrap()))
            .await
            .unwrap()
    };
    let r =
        run(json!({"code": code, "params": {"heights": [100, 200, 300]}, "save_as": "bars"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert!(text(&r).contains("saved as"), "{}", text(&r));
    let overview = text(&s.get_overview().await.unwrap());
    assert!(overview.contains("bars: 3 layer(s)"), "{overview}");

    // A layer is added on top afterwards, and one bar is changed.
    let r = s
        .apply_ops(ops(
            json!([{"op": "add_layer", "layer": {"id": "on-top", "kind": "null"}}]),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    s.session
        .lock()
        .unwrap()
        .execute(
            "Opacity",
            vec![Command::SetLayerValue {
                layer: "bar-1".into(),
                path: "opacity".into(),
                value: json!(0.4),
            }],
        )
        .unwrap();
    let before = motioon_model::Loaded::open(&dir).unwrap().project;

    // The same script with other numbers, one bar fewer.
    let r = s
        .rerun_script(Parameters(
            serde_json::from_value(json!({"id": "bars", "params": {"heights": [50, 60]}})).unwrap(),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let p = motioon_model::Loaded::open(&dir).unwrap().project;
    let main = p.main_composition().unwrap();
    let ids: Vec<&str> = main.layers.iter().map(|l| l.id.0.as_str()).collect();
    // The new bars sit where the old ones were: still under the layer added later.
    let at = ids.iter().position(|id| *id == "bar-0").unwrap();
    assert_eq!(&ids[at..], ["bar-0", "bar-1", "on-top"]);
    let layer = |id: &str| {
        serde_json::to_value(main.layers.iter().find(|l| l.id.0 == id).unwrap()).unwrap()
    };
    assert_eq!(layer("bar-0")["shape"]["size"], json!([100.0, 50.0]));
    assert_eq!(layer("bar-1")["shape"]["size"], json!([100.0, 60.0]));
    // The layers are the script's again: a change made to one since is gone.
    assert_eq!(layer("bar-1")["opacity"], json!(1.0));
    assert_eq!(p.generators[0].params, json!({"heights": [50, 60]}));
    assert_eq!(p.generators[0].layers.len(), 2);

    // One undo step.
    assert!(!is_error(&s.undo(steps(1)).await.unwrap()));
    assert_eq!(motioon_model::Loaded::open(&dir).unwrap().project, before);

    // New code is kept only when it runs.
    let stored = |s: &MotioonServer| {
        s.session.lock().unwrap().project().generators[0]
            .code
            .clone()
    };
    let before_code = stored(&s);
    let r = s
        .rerun_script(Parameters(
            serde_json::from_value(json!({"id": "bars", "code": "return oops("})).unwrap(),
        ))
        .await
        .unwrap();
    assert!(is_error(&r), "{}", text(&r));
    assert_eq!(stored(&s), before_code);
    let r = s
        .rerun_script(Parameters(
            serde_json::from_value(json!({"id": "bars", "code": "return [];"})).unwrap(),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(stored(&s), "return [];");

    // A script that makes nothing, with nothing left to replace, still runs and is kept.
    let r = s
        .rerun_script(Parameters(
            serde_json::from_value(json!({"id": "bars", "code": "return [ ];"})).unwrap(),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(stored(&s), "return [ ];");

    let r = s
        .rerun_script(Parameters(
            serde_json::from_value(json!({"id": "nope"})).unwrap(),
        ))
        .await
        .unwrap();
    assert!(is_error(&r) && text(&r).contains("bars"), "{}", text(&r));
}

#[tokio::test]
async fn a_batch_is_saved_and_one_undo_takes_it_back() {
    let (s, dir) = server();
    let file = dir.join("project.json");
    let before = motioon_model::Loaded::open(&file).unwrap().project;
    let r = s
        .apply_ops(ops(json!([
            {"op": "add_layer", "layer": {"name": "Rozet yazısı", "kind": "null"}},
            {"op": "set_comp_value", "path": "duration", "value": "5s"}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(text(&r).contains("rozet-yazisi"));
    let saved = motioon_model::Loaded::open(&file).unwrap().project;
    assert!(saved.find_layer(&"rozet-yazisi".into()).is_some());
    assert_eq!(
        saved.main_composition().unwrap().duration,
        Time::from_millis(5000)
    );

    assert!(!is_error(&s.undo(steps(1)).await.unwrap()));
    assert_eq!(motioon_model::Loaded::open(&file).unwrap().project, before);
    assert!(
        is_error(&s.undo(steps(1)).await.unwrap()),
        "second undo should be empty"
    );
}

#[tokio::test]
async fn a_format_turned_off_is_kept_but_not_checked() {
    let (s, _dir) = server();
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_format_value", "format": "1x1", "path": "enabled", "value": false}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let overview = text(&s.get_overview().await.unwrap());
    assert!(overview.contains("OFF"), "{overview}");
    let all = text(
        &s.check_layout(Parameters(CheckLayoutArgs {
            comp: None,
            format: None,
            samples: None,
        }))
        .await
        .unwrap(),
    );
    assert!(all.contains("9x16") && !all.contains("1x1"), "{all}");

    // The main format can't be turned off: the refusal says why and that nothing changed.
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_format_value", "format": "9x16", "path": "enabled", "value": false}
        ])))
        .await
        .unwrap();
    assert!(is_error(&r) && text(&r).contains("main"), "{}", text(&r));
}

#[tokio::test]
async fn a_captions_layer_gets_a_look_and_a_position_in_one_step() {
    let (s, dir) = server();
    let r = s
        .apply_ops(ops(json!([
            {"op": "style_captions", "layer": "audio-captions", "look": "neon", "position": "top"}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let saved = motioon_model::Loaded::open(&dir.join("project.json"))
        .unwrap()
        .project;
    let (comp, i) = saved.find_layer(&"audio-captions".into()).unwrap();
    let layer = &comp.layers[i];
    let LayerKind::Captions(c) = &layer.kind else {
        panic!()
    };
    assert_eq!(c.font.family, "Futura");
    assert_eq!(layer.effects.len(), 1, "the neon glow");
    assert_eq!(
        motioon_model::CaptionPlace::of(layer),
        motioon_model::CaptionPlace::Top
    );
    // One undo step takes it all back.
    assert!(!is_error(&s.undo(steps(1)).await.unwrap()));
    let back = motioon_model::Loaded::open(&dir.join("project.json"))
        .unwrap()
        .project;
    let (comp, i) = back.find_layer(&"audio-captions".into()).unwrap();
    assert!(comp.layers[i].effects.is_empty());

    // A look that does not exist names the ones that do.
    let r = s
        .apply_ops(ops(json!([
            {"op": "style_captions", "layer": "audio-captions", "look": "flying"}
        ])))
        .await
        .unwrap();
    assert!(is_error(&r) && text(&r).contains("classic"), "{}", text(&r));
}

#[tokio::test]
async fn a_shader_is_deleted_and_taken_off_the_layers_using_it() {
    let (s, dir) = server();
    let code =
        "// @param amount 0.5 0 1\nfn effect(pos: vec2<f32>) -> vec4<f32> { return sample(pos); }";
    let write = |name: &str| WriteShaderArgs {
        name: name.into(),
        code: code.into(),
    };
    let delete = |name: &str| DeleteShaderArgs { name: name.into() };
    assert!(!is_error(
        &s.write_shader(Parameters(write("tint"))).await.unwrap()
    ));
    // Used by a layer: the layer loses the effect, the file goes.
    s.apply_ops(ops(json!([{"op": "set_layer_value", "layer": "title", "path": "effects",
        "value": [{"type": "shader", "name": "tint", "params": {}}, {"type": "blur", "radius": 4}]}])))
        .await
        .unwrap();
    let r = s.delete_shader(Parameters(delete("tint"))).await.unwrap();
    assert!(!is_error(&r) && text(&r).contains("title"), "{}", text(&r));
    assert!(!dir.join("shaders/tint.wgsl").exists());
    let p = s.snapshot().unwrap().0;
    let title = p
        .find_layer(&"title".into())
        .map(|(c, i)| c.layers[i].clone())
        .unwrap();
    assert_eq!(title.effects.len(), 1, "the blur stays");
    assert!(
        is_error(&s.delete_shader(Parameters(delete("tint"))).await.unwrap()),
        "deleting it twice"
    );
}

#[tokio::test]
async fn the_user_is_asked_and_their_choice_comes_back() {
    let (s, _dir) = server();
    let ask = |choices: Vec<&str>| AskUserArgs {
        question: "Which opening?".into(),
        choices: choices
            .into_iter()
            .map(|l| AskChoice {
                label: l.into(),
                detail: None,
            })
            .collect(),
        other: None,
    };
    // No editor showing questions: the agent is told to ask in its reply.
    let r = s
        .ask_user_impl(ask(vec!["Bold", "Calm"]), Default::default())
        .await
        .unwrap();
    assert!(is_error(&r) && text(&r).contains("reply"), "{}", text(&r));

    s.questions.attend();
    // One choice is not a choice.
    let r = s
        .ask_user_impl(ask(vec!["Bold"]), Default::default())
        .await
        .unwrap();
    assert!(is_error(&r) && text(&r).contains("2 to 6"), "{}", text(&r));

    // The editor sees the question and answers it; the tool returns the choice.
    let asking = {
        let s = s.clone();
        tokio::spawn(async move {
            s.ask_user_impl(ask(vec!["Bold", "Calm"]), Default::default())
                .await
                .unwrap()
        })
    };
    let question = loop {
        if let Some(q) = s.questions.waiting().pop() {
            break q;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    };
    assert_eq!(question.choices.len(), 2);
    assert!(
        s.questions
            .answer(question.id, Answer::Chose("Calm".into()))
    );
    let r = asking.await.unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("chose: Calm"),
        "{}",
        text(&r)
    );
    assert!(s.questions.waiting().is_empty());
    // A request cancelled while it waits stops waiting, and its card is taken down.
    let cancel = tokio_util::sync::CancellationToken::new();
    let asking = {
        let (s, cancel) = (s.clone(), cancel.clone());
        tokio::spawn(async move {
            s.ask_user_impl(ask(vec!["Bold", "Calm"]), cancel)
                .await
                .unwrap()
        })
    };
    while s.questions.waiting().is_empty() {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    cancel.cancel();
    tokio::time::timeout(std::time::Duration::from_secs(5), asking)
        .await
        .expect("a cancelled ask_user stops waiting")
        .unwrap();
    assert!(s.questions.waiting().is_empty());
    // How long it waits is what its description says.
    let minutes = format!(
        "(up to {} minutes)",
        crate::questions::ANSWER_WAIT.as_secs() / 60
    );
    let description = s
        .tool_router
        .list_all()
        .into_iter()
        .find(|t| t.name == "ask_user")
        .and_then(|t| t.description)
        .unwrap();
    assert!(description.contains(&minutes), "{description}");
}

#[tokio::test]
async fn external_edits_are_picked_up() {
    let (s, dir) = server();
    let file = dir.join("project.json");
    let mut p = motioon_model::Loaded::open(&file).unwrap().project;
    p.name = "Changed externally".into();
    std::thread::sleep(std::time::Duration::from_millis(20));
    p.save(&file).unwrap();
    let r = s.get_overview().await.unwrap();
    assert!(text(&r).contains("Changed externally"), "{}", text(&r));
}

async fn http_post(addr: std::net::SocketAddr, auth: Option<&str>, body: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let auth = auth
        .map(|t| format!("Authorization: Bearer {t}\r\n"))
        .unwrap_or_default();
    let req = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n\
         Accept: application/json, text/event-stream\r\n{auth}Content-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        stream.read_to_end(&mut out),
    )
    .await;
    String::from_utf8_lossy(&out).to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn http_requires_token_and_shares_session() {
    let (_, dir) = server();
    let session = Arc::new(Mutex::new(Session::open(&dir).unwrap()));
    let handle = serve_http(
        session.clone(),
        "127.0.0.1:0".parse().unwrap(),
        "x".repeat(40),
    )
    .await
    .unwrap();
    let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}"#;

    let r = http_post(handle.addr, None, init).await;
    assert!(r.starts_with("HTTP/1.1 401"), "{r}");
    let r = http_post(handle.addr, Some("wrong"), init).await;
    assert!(r.starts_with("HTTP/1.1 401"), "{r}");
    let r = http_post(handle.addr, Some(&"x".repeat(40)), init).await;
    assert!(r.starts_with("HTTP/1.1 200"), "{r}");
    assert!(r.contains("\"name\":\"motioon\""), "{r}");
    assert!(handle.claude_add_command().contains("--transport http"));

    // A server sharing the same session sees the change made by the editor.
    session
        .locked()
        .execute(
            "From the editor",
            vec![Command::SetLayerValue {
                layer: "title".into(),
                path: "text".into(),
                value: json!("Written in the editor"),
            }],
        )
        .unwrap();
    let s = MotioonServer::shared(session.clone());
    let r = s.get_overview().await.unwrap();
    assert!(text(&r).contains("Written in the editor"), "{}", text(&r));
}

#[tokio::test]
async fn a_format_with_overrides_renders_at_its_size_and_the_layout_check_finds_what_leaves_the_safe_area()
 {
    let (s, _dir) = server();
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_format_value", "format": "9x16", "path": "safe_area", "value": "reels"},
            {"op": "add_format", "format": {"id": "4x5", "name": "Portrait", "width": 1080, "height": 1350, "safe_area": "square"}},
            {"op": "set_override", "format": "4x5", "layer": "title", "path": "text", "value": "Portrait"}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));

    let overview = text(&s.get_overview().await.unwrap());
    assert!(overview.contains("4x5 1080×1350"), "{overview}");
    assert!(overview.contains("1 override(s)"), "{overview}");
    assert!(
        overview.contains("10 override(s)"),
        "the sample project's 1x1 format: {overview}"
    );

    let r = s
        .render_frame(Parameters(RenderFrameArgs {
            comp: None,
            at: "2s".into(),
            scale: Some(0.2),
            format: Some("4x5".into()),
        }))
        .await
        .unwrap();
    assert!(text(&r).contains("216×270"), "{}", text(&r));

    // The test project is laid out inside the safe area: nothing to report about the button.
    let check = || async {
        text(
            &s.check_layout(Parameters(CheckLayoutArgs {
                comp: None,
                format: Some("9x16".into()),
                samples: None,
            }))
            .await
            .unwrap(),
        )
    };
    assert!(!check().await.contains("cta"), "{}", check().await);
    // The test project is clean in both formats: the card that slides in from below and
    // the button label that grows in from nothing are on their way, not out of place.
    let all = text(
        &s.check_layout(Parameters(CheckLayoutArgs {
            comp: None,
            format: None,
            samples: None,
        }))
        .await
        .unwrap(),
    );
    for format in ["9x16 (1080×1920)", "1x1 (1080×1080)"] {
        assert!(
            all.contains(&format!("Format {format}:\n  no issues found")),
            "{all}"
        );
    }

    // Move the button down, under the reels safe area (it ends at 1500).
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "layer": "cta", "path": "transform.position", "value": [540, 1660]}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let report = check().await;
    assert!(report.contains("cta: outside the safe area"), "{report}");
    assert!(
        report.contains("cta-label: TEXT outside the safe area"),
        "{report}"
    );
    assert!(
        !report.contains("glow"),
        "the background glow is smaller than 85% of the canvas but decorative; it may still be reported: {report}"
    );
}

/// What Codex did in the evaluation: a preset on a layer the same batch adds, and operations
/// sent as JSON text.
#[tokio::test]
async fn a_batch_may_style_the_layer_it_adds_and_send_ops_as_text() {
    let (s, dir) = server();
    let r = s
        .apply_ops(ops(json!([
            {"op": "add_layer", "layer": {"id": "fresh", "kind": "text", "text": "Night Signal", "size": 120}},
            {"op": "apply_text_preset", "layer": "fresh", "preset": "rise_by_word"},
            "{\"op\":\"set_comp_value\",\"path\":\"duration\",\"value\":\"4s\"}"
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let p = motioon_model::Loaded::open(&dir).unwrap().project;
    let (comp, i) = p.find_layer(&"fresh".into()).unwrap();
    let LayerKind::Text(t) = &comp.layers[i].kind else {
        panic!()
    };
    assert_eq!(t.animators.len(), 1);
    assert_eq!(comp.duration, Time::from_millis(4000));

    let r = s
        .apply_ops(ops(json!([
            {"op": "add_layer", "layer": {"id": "blank", "kind": "null"}},
            {"op": "apply_text_preset", "layer": "blank", "preset": "rise_by_word"}
        ])))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("is not a text layer"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn a_text_preset_animates_a_text_layer_and_a_wrong_one_changes_nothing() {
    let (s, dir) = server();
    let r = s
        .apply_ops(ops(json!([
            {"op": "apply_text_preset", "layer": "title", "preset": "rise_by_word", "delay": "0.3s", "stagger": "120ms"}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let p = motioon_model::Loaded::open(&dir).unwrap().project;
    let (comp, i) = p.find_layer(&"title".into()).unwrap();
    let LayerKind::Text(t) = &comp.layers[i].kind else {
        panic!()
    };
    assert_eq!(t.animators.len(), 1);
    assert_eq!(t.animators[0].delay, Time::from_millis(300));
    assert_eq!(t.animators[0].stagger, Time::from_millis(120));
    assert_eq!(t.animators[0].unit, motioon_model::TextUnit::Word);

    let before = std::fs::read_to_string(dir.join("project.json")).unwrap();
    let r = s
        .apply_ops(ops(
            json!([{"op": "apply_text_preset", "layer": "title", "preset": "flying"}]),
        ))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("rise_by_word"),
        "{}",
        text(&r)
    );
    let r = s
        .apply_ops(ops(
            json!([{"op": "apply_text_preset", "layer": "card", "preset": "typewriter"}]),
        ))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("is not a text layer"),
        "{}",
        text(&r)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("project.json")).unwrap(),
        before
    );

    let docs = text(
        &s.get_docs(Parameters(GetDocsArgs {
            topic: Some("text".into()),
            find: None,
        }))
        .await
        .unwrap(),
    );
    assert!(docs.contains("drop_by_char"), "{docs}");
}

#[tokio::test]
async fn a_variable_feeds_a_precomp_and_a_composition_in_use_cannot_be_removed() {
    let (s, dir) = server();

    let overview = text(&s.get_overview().await.unwrap());
    assert!(overview.contains("product = "), "{overview}");
    assert!(
        overview.contains("color brand.primary = #f97316"),
        "{overview}"
    );
    assert!(overview.contains("precomp → price-tag"), "{overview}");

    // Convenience for changing an existing variable without specifying the type
    let r = s
        .apply_ops(ops(
            json!([{"op": "set_variable", "id": "price", "value": 64}]),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let p = motioon_model::Loaded::open(&dir).unwrap().project;
    let (resolved, _) = p.for_format(&p.formats[0].id, motioon_model::Brand::empty());
    let (c, i) = resolved.find_layer(&"promo-badge-price".into()).unwrap();
    let LayerKind::Text(t) = &c.layers[i].kind else {
        panic!()
    };
    assert_eq!(t.text, "64₺");

    // A composition used by a precomp cannot be deleted
    let r = s
        .apply_ops(ops(
            json!([{"op": "remove_composition", "comp": "price-tag"}]),
        ))
        .await
        .unwrap();
    assert!(is_error(&r), "{}", text(&r));

    // Bound properties are resolved when sampled
    let r = s
        .sample_properties(Parameters(SamplePropertiesArgs {
            layer: "promo-tagline".into(),
            paths: vec!["color".into()],
            from: Some("1s".into()),
            to: Some("2s".into()),
            count: Some(2),
        }))
        .await
        .unwrap();
    assert!(text(&r).contains("#fbbf24"), "{}", text(&r));
}

#[tokio::test]
async fn a_frame_and_a_contact_sheet_come_back_as_pictures() {
    let (s, _dir) = server();
    let r = s
        .render_frame(Parameters(RenderFrameArgs {
            comp: None,
            at: "2s".into(),
            scale: Some(0.2),
            format: None,
        }))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(r.content.iter().any(|c| c.as_image().is_some()));

    let r = s
        .render_contact_sheet(Parameters(ContactSheetArgs {
            comp: None,
            from: None,
            to: None,
            count: Some(4),
            columns: Some(2),
            scale: Some(0.1),
            format: None,
        }))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(text(&r).contains("4 frames"));
}

/// A conversation that goes on in a video's edit swaps the session the server works on (as the
/// editor does when its work copy is published): pictures come from the bundle it is on now.
#[tokio::test]
async fn pictures_come_from_the_bundle_the_session_is_on_now() {
    let base = std::env::temp_dir().join(format!("motioon-mcp-moved-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (first, second) = (base.join("first.motioon"), base.join("second.motioon"));
    let square = motioon_model::Format {
        id: "1x1".into(),
        name: "Square".into(),
        width: 160,
        height: 160,
        safe_area: None,
        overrides: Vec::new(),
        enabled: true,
    };
    let project = Project::new("Moved", vec![square], Time::from_secs_f64(1.0));
    std::fs::create_dir_all(&first).unwrap();
    std::fs::write(
        first.join(motioon_model::bundle::PROJECT_FILE),
        serde_json::to_string(&project).unwrap(),
    )
    .unwrap();
    let picture = base.join("pic.png");
    image::RgbaImage::from_pixel(16, 16, image::Rgba([255, 0, 0, 255]))
        .save(&picture)
        .unwrap();
    let asset = motioon_media::import_file(&first, &picture, &[]).unwrap();
    let s = MotioonServer::open(first.clone()).unwrap();
    let r = s
        .apply_ops(ops(json!([
            {"op":"add_asset","asset":asset},
            {"op":"add_layer","layer":{"id":"pic","kind":"image","asset":asset.id,
                "transform":{"scale":[40,40]}}}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    // The same document in another bundle, whose picture of that asset is blue.
    motioon_model::bundle::copy_project(&first, &second).unwrap();
    image::RgbaImage::from_pixel(16, 16, image::Rgba([0, 0, 255, 255]))
        .save(second.join(&asset.path))
        .unwrap();
    let centre = |s: &MotioonServer| {
        let s = s.clone();
        async move {
            use base64::Engine as _;
            let r = s
                .render_frame(Parameters(RenderFrameArgs {
                    comp: None,
                    at: "0s".into(),
                    scale: None,
                    format: None,
                }))
                .await
                .unwrap();
            assert!(!is_error(&r), "{}", text(&r));
            let png = base64::engine::general_purpose::STANDARD
                .decode(&r.content.iter().find_map(|c| c.as_image()).unwrap().data)
                .unwrap();
            let picture = image::load_from_memory(&png).unwrap().to_rgba8();
            let [r, g, b, _] = picture
                .get_pixel(picture.width() / 2, picture.height() / 2)
                .0;
            [r, g, b]
        }
    };
    assert_eq!(centre(&s).await, [255, 0, 0]);
    *s.session.lock().unwrap() = Session::open(&second).unwrap();
    assert_eq!(
        centre(&s).await,
        [0, 0, 255],
        "the picture of the bundle moved to"
    );
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_project_reached_through_dot_dot_still_exports_next_to_itself() {
    let (_s, dir) = server();
    let near = dir.join("projects");
    std::fs::create_dir_all(near.join("sub")).unwrap();
    // The project's folder written with "..", as the evaluation opens its bundles.
    let roundabout = near.join("sub/..");
    let places = Places {
        bundle: roundabout.join("p.motioon"),
        next_to_bundle: roundabout.clone(),
        home: None,
    };
    assert_eq!(
        places.video("overlay.mov", motioon_media::Codec::ProRes4444),
        Ok(roundabout.join("overlay.mov"))
    );
    assert!(
        places
            .video("../overlay.mov", motioon_media::Codec::ProRes4444)
            .is_err(),
        "a \"..\" in what was asked for is still refused"
    );
}

#[test]
fn export_path_stays_in_allowed_folders() {
    let (_s, dir) = server();
    let home = dir.join("home");
    std::fs::create_dir_all(home.join("Movies")).unwrap();
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    let near = dir.join("projects");
    std::fs::create_dir_all(&near).unwrap();
    let places = Places {
        bundle: near.join("p.motioon"),
        next_to_bundle: near.clone(),
        home: Some(home.clone()),
    };
    let at = |o: &str| places.video(o, motioon_media::Codec::H264);

    assert_eq!(at("clip"), Ok(near.join("clip.mp4")));
    assert_eq!(at("renders/clip.MP4"), Ok(near.join("renders/clip.MP4")));
    assert_eq!(
        at("~/Movies/new/clip.mp4"),
        Ok(home.join("Movies/new/clip.mp4"))
    );
    let abs = home.join("Movies/clip").to_string_lossy().into_owned();
    assert_eq!(at(&abs), Ok(home.join("Movies/clip.mp4")));

    assert!(at("~/.ssh/authorized_keys").is_err());
    assert!(at("~/.zshrc").is_err());
    assert!(at("~/Movies/notes.txt").is_err());
    assert!(at("../clip.mp4").is_err());
    assert!(at("~/Movies/../.ssh/clip.mp4").is_err());
    assert!(at("/etc/clip.mp4").is_err());

    // ProRes goes in a .mov, whatever video extension was asked for.
    let mov = |o: &str| places.video(o, motioon_media::Codec::ProRes4444);
    assert_eq!(mov("clip.mp4"), Ok(near.join("clip.mov")));
    assert_eq!(mov("clip"), Ok(near.join("clip.mov")));

    // A folder to write into is checked the same way, and named as a folder when refused.
    assert_eq!(places.folder("renders/"), Ok(near.join("renders")));
    assert_eq!(places.folder("~/Movies/new"), Ok(home.join("Movies/new")));
    let refused = places.folder("~/.ssh").unwrap_err();
    assert!(
        refused.starts_with("folder must be in the project's folder"),
        "{refused}"
    );
    assert_eq!(
        places.folder("~/Movies/../.ssh"),
        Err("folder must not contain \"..\"".to_string())
    );

    // A symlink inside an allowed folder must not lead out of it.
    std::os::unix::fs::symlink(home.join(".ssh"), home.join("Movies/link")).unwrap();
    assert!(at("~/Movies/link/clip.mp4").is_err());
    assert!(places.folder("~/Movies/link").is_err());
}

#[tokio::test]
async fn unsaved_change_is_reported_and_saved_later() {
    let (s, dir) = server();
    let moved = dir.with_extension("moved");
    std::fs::rename(&dir, &moved).unwrap();
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "layer": "title", "path": "text", "value": "X"}
        ])))
        .await
        .unwrap();
    assert!(is_error(&r));
    assert!(text(&r).contains("could not be written"), "{}", text(&r));

    // The folder is back: the next call writes the pending change.
    std::fs::rename(&moved, &dir).unwrap();
    let r = s.get_overview().await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(
        std::fs::read_to_string(dir.join("project.json"))
            .unwrap()
            .contains("\"X\"")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_video_is_exported_where_asked_and_prores_goes_in_a_mov() {
    let (s, dir) = server();
    let out = dir.join("out/test");
    let r = s
        .export_video(Parameters(ExportVideoArgs {
            output: Some(out.to_string_lossy().into()),
            format: None,
            scale: Some(0.25),
            fps: Some("12".into()),
            formats: None,
            folder: None,
            preset: None,
            codec: None,
        }))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(std::fs::metadata(dir.join("out/test.mp4")).unwrap().len() > 0);

    let r = s
        .export_video(Parameters(ExportVideoArgs {
            output: None,
            format: Some("missing".into()),
            scale: None,
            fps: None,
            formats: None,
            folder: None,
            preset: None,
            codec: None,
        }))
        .await
        .unwrap();
    assert!(is_error(&r));

    // With transparency, as ProRes in a .mov; an unknown codec is refused with the options.
    let args = |codec: &str| -> ExportVideoArgs {
        serde_json::from_value(json!({
            "output": dir.join("out/alpha.mp4").to_string_lossy(), "scale": 0.25, "fps": "6", "codec": codec
        }))
        .unwrap()
    };
    let r = s.export_video(Parameters(args("prores"))).await.unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("prores4444"),
        "{}",
        text(&r)
    );
    assert!(dir.join("out/alpha.mov").is_file());
    let r = s.export_video(Parameters(args("vp9"))).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("h264, hevc, prores4444"),
        "{}",
        text(&r)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn exports_every_format_in_one_call() {
    let (s, dir) = server();
    let args = |formats: Value| -> ExportVideoArgs {
        serde_json::from_value(json!({
            "formats": formats, "folder": dir.join("out").to_string_lossy(),
            "scale": 0.25, "fps": "6"
        }))
        .unwrap()
    };
    let r = s
        .export_video(Parameters(args(json!(["all"]))))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(text(&r).contains("Exported 2 of 2 formats"), "{}", text(&r));
    let files = |dir: &Path| {
        let mut f: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        f.sort();
        f
    };
    let first = files(&dir.join("out"));
    assert_eq!(first.len(), 2, "{first:?}");

    // Again, with the ids as JSON text: the files already there are kept, new names are used.
    let r = s
        .export_video(Parameters(args(json!("[\"9x16\", \"1x1\"]"))))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(text(&r).contains("-2.mp4"), "{}", text(&r));
    assert_eq!(files(&dir.join("out")).len(), 4);

    let r = s
        .export_video(Parameters(args(json!(["9x16", "nope"]))))
        .await
        .unwrap();
    assert!(is_error(&r));
    assert!(text(&r).contains("Formats: 9x16, 1x1"), "{}", text(&r));
    assert!(text(&r).contains("Nothing was exported"), "{}", text(&r));
}

#[tokio::test]
async fn a_star_with_a_gradient_and_an_arrow_are_drawn_in_one_batch() {
    let (s, _dir) = server();
    let (project, _) = s.snapshot().unwrap();
    let comp = project.main.to_string();
    let r = s
        .apply_ops(ops(json!([
            {"op": "add_layer", "comp": comp, "layer": {"id": "badge", "kind": "shape",
                "shape": {"type": "star", "size": [300, 300], "points": 6, "inner": 0.5, "radius": 6},
                "fills": [{"type": "linear", "stops": [{"position": 0, "color": "#f472b6"}, {"position": 1, "color": "#7c3aed"}]}],
                "strokes": ["#ffffff"], "stroke": {"width": 6, "align": "outside"}}},
            {"op": "add_layer", "comp": comp, "layer": {"id": "pointer", "kind": "shape",
                "shape": {"type": "path", "points": [{"position": [0, 0]}, {"position": [300, 0]}]},
                "strokes": ["#ffffff"], "stroke": {"width": 8, "end_cap": "triangle_arrow"}}},
            {"op": "set_layer_value", "layer": "pointer", "path": "shape.points.1.position", "value": [300, 120]},
            {"op": "set_layer_value", "layer": "badge", "path": "fill", "value": "#22d3ee"}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let (project, _) = s.snapshot().unwrap();
    let (c, i) = project.find_layer(&"badge".into()).unwrap();
    let motioon_model::LayerKind::Shape(badge) = &c.layers[i].kind else {
        panic!()
    };
    // Legacy "fill" path: since the first paint is a gradient, a solid color is prepended.
    assert_eq!(badge.fills.len(), 2);
    assert_eq!(badge.shape.type_name(), "star");
    // An invalid value is rejected with a clear error.
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "layer": "badge", "path": "stroke.end_cap", "value": "rocket"}
        ])))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("triangle_arrow"),
        "{}",
        text(&r)
    );
    assert!(
        crate::docs::find(Some("schema"))
            .unwrap()
            .contains("corner smoothing")
    );
}

#[tokio::test]
async fn a_composition_background_is_a_gradient_and_a_missing_asset_is_refused() {
    let (s, _dir) = server();
    let (project, _) = s.snapshot().unwrap();
    let comp = project.main.to_string();
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_comp_value", "comp": comp, "path": "background", "value": {"fill": {"type": "linear", "start": [0.5, 0], "end": [0.5, 1], "stops": [
                {"position": 0, "color": "#7c3aed"}, {"position": 1, "color": "#0b0b14"}]}}},
            {"op": "set_comp_value", "comp": comp, "path": "background.fill.stops.0.color", "value": "#f472b6"}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let (project, _) = s.snapshot().unwrap();
    let bg = &project.main_composition().unwrap().background;
    assert_eq!(
        bg.color_at(motioon_model::Time::ZERO),
        "#f472b6".parse().unwrap()
    );
    // A nonexistent asset is rejected.
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_comp_value", "comp": comp, "path": "background", "value": {"media": {"asset": "nope"}}}
        ])))
        .await
        .unwrap();
    assert!(is_error(&r) && text(&r).contains("nope"), "{}", text(&r));
    assert!(
        crate::docs::find(Some("schema"))
            .unwrap()
            .contains("blur_fill")
    );
}

#[tokio::test]
async fn a_format_preset_gets_its_size_and_a_safe_area_that_fits_its_shape() {
    let (s, _dir) = server();
    let r = s
        .apply_ops(ops(json!([{"op": "add_format", "preset": "9x16", "id": "story", "safe_area": "instagram_story"}])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let (project, _) = s.snapshot().unwrap();
    let f = project.format(&"story".into()).unwrap();
    assert_eq!((f.width, f.height), (1080, 1920));
    assert_eq!(f.name, "Vertical");
    let safe = f.safe_area.unwrap();
    assert_eq!((safe.top, safe.bottom), (250.0, 250.0));
    // The safe area must match the format's aspect ratio.
    let r = s
        .apply_ops(ops(
            json!([{"op": "add_format", "preset": "16x9", "id": "wide", "safe_area": "reels"}]),
        ))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("no platform preset fits this size"),
        "{}",
        text(&r)
    );
    let r = s
        .apply_ops(ops(json!([{"op": "add_format", "preset": "myspace"}])))
        .await
        .unwrap();
    assert!(is_error(&r) && text(&r).contains("9x16"), "{}", text(&r));
    let docs = crate::docs::find(Some("schema")).unwrap();
    assert!(docs.contains("- 9x16: Vertical 1080×1920") && docs.contains("instagram_story"));
}

#[test]
fn import_source_stays_in_allowed_folders() {
    let (_s, dir) = server();
    let home = dir.join("home");
    let near = dir.join("projects");
    for folder in [home.join("Movies"), home.join(".ssh"), near.clone()] {
        std::fs::create_dir_all(&folder).unwrap();
    }
    for file in [
        home.join("Movies/clip.mov"),
        home.join(".ssh/id"),
        near.join("logo.png"),
    ] {
        std::fs::write(file, b"x").unwrap();
    }
    let bundle = near.join("p.motioon");
    std::fs::create_dir_all(bundle.join("chat/attachments")).unwrap();
    std::fs::write(bundle.join("chat/attachments/shot.png"), b"x").unwrap();
    let places = Places {
        bundle: bundle.clone(),
        next_to_bundle: near.clone(),
        home: Some(home.clone()),
    };
    let at = |p: &str| places.import(p, false);

    assert!(at("logo.png").is_ok());
    // An image attached in the chat, by its path in the bundle.
    assert!(at("chat/attachments/shot.png").is_ok());
    assert!(at("~/Movies/clip.mov").is_ok());
    assert!(at("~/Movies/missing.mov").unwrap_err().contains("no file"));
    assert!(at("~/.ssh/id").is_err());
    assert!(at("~/Movies/../.ssh/id").is_err());
    assert!(at("~/Movies").is_err(), "a folder is not a file");
    // A link inside an allowed folder does not lead out of it.
    std::os::unix::fs::symlink(home.join(".ssh/id"), home.join("Movies/link.mov")).unwrap();
    assert!(at("~/Movies/link.mov").is_err());
}

#[tokio::test]
async fn a_file_on_disk_becomes_an_asset_and_a_layer() {
    let (s, dir) = server();
    let png = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../motioon-engine/tests/golden/hello_1000ms.png");
    let near = dir
        .parent()
        .unwrap()
        .join(format!("shot-{}.png", std::process::id()));
    std::fs::copy(png, &near).unwrap();
    let r = s
        .import_file(Parameters(ImportFileArgs {
            path: near.file_name().unwrap().to_string_lossy().into_owned(),
            add_layer: true,
        }))
        .await
        .unwrap();
    let _ = std::fs::remove_file(&near);
    assert!(!is_error(&r), "{}", text(&r));
    let p = motioon_model::Loaded::open(&dir).unwrap().project;
    let asset = p.assets.last().unwrap();
    assert_eq!(asset.kind, motioon_model::AssetKind::Image);
    assert!(dir.join(&asset.path).is_file(), "copied into the bundle");
    assert!(p.find_layer(&asset.id.0.as_str().into()).is_some());
    // One step: undo takes both away.
    assert!(!is_error(&s.undo(steps(1)).await.unwrap()));
    let p = motioon_model::Loaded::open(&dir).unwrap().project;
    assert!(p.assets.iter().all(|a| a.id != asset.id));

    let r = s
        .import_file(Parameters(ImportFileArgs {
            path: "/etc/hosts".into(),
            add_layer: false,
        }))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("~/Movies"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn history_lists_steps_and_undo_takes_several() {
    let (s, dir) = server();
    for (i, value) in ["One", "Two", "Three"].iter().enumerate() {
        let r = s
            .apply_ops(Parameters(
                serde_json::from_value(json!({
                    "label": format!("step {i}"),
                    "ops": [{"op": "set_layer_value", "layer": "title", "path": "text", "value": value}]
                }))
                .unwrap(),
            ))
            .await
            .unwrap();
        assert!(!is_error(&r), "{}", text(&r));
    }
    let history = text(&s.get_history().await.unwrap());
    assert!(
        history.contains("step 0") && history.contains("(undo steps: 3)"),
        "{history}"
    );
    assert!(
        history.contains("step 2") && history.contains("(undo steps: 1)"),
        "{history}"
    );

    let r = s.undo(steps(2)).await.unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("step 2") && text(&r).contains("step 1"),
        "{}",
        text(&r)
    );
    let title = |dir: &Path| {
        let p = motioon_model::Loaded::open(dir).unwrap().project;
        let (comp, i) = p.find_layer(&"title".into()).unwrap();
        match &comp.layers[i].kind {
            LayerKind::Text(t) => t.text.clone(),
            _ => panic!(),
        }
    };
    assert_eq!(title(&dir), "One");
    let history = text(&s.get_history().await.unwrap());
    assert!(
        history.contains("Can be redone") && history.contains("(redo steps: 2)"),
        "{history}"
    );
    assert!(
        !is_error(&s.redo(steps(5)).await.unwrap()),
        "redoes what there is"
    );
    assert_eq!(title(&dir), "Three");
}

#[tokio::test]
async fn the_overview_says_what_the_editor_shows() {
    let (s, _dir) = server();
    let before = text(&s.get_overview().await.unwrap());
    assert!(
        !before.contains("In the editor right now"),
        "no editor has it open"
    );
    s.session
        .lock()
        .unwrap()
        .set_editor_view(motioon_model::EditorView {
            selected: vec!["title".into(), "gone".into()],
            playhead: Time::from_millis(1500),
            format: Some("1x1".into()),
            comp: None,
            jobs: vec!["Captions".into()],
        });
    let after = text(&s.get_overview().await.unwrap());
    assert!(after.contains("selected: \"title\"\n"), "{after}");
    assert!(after.contains("playhead: 1.5s"), "{after}");
    assert!(after.contains("format on the canvas: 1x1"), "{after}");
    assert!(after.contains("running: Captions"), "{after}");
}

#[test]
fn levels_read_as_silence_and_loud_moments() {
    let levels = motioon_media::AudioLevels {
        start: 1.0,
        step: 0.5,
        db: vec![-80.0, -70.0, -18.0, -12.0, -60.0, -20.0],
        peak_db: -3.0,
    };
    let said = describe_levels(&levels);
    assert!(
        said.contains("Sound from 1.00s to 4.00s, peak -3 dB."),
        "{said}"
    );
    assert!(
        said.contains("Silence (below -50 dB): 1.00s–2.00s, 3.00s–3.50s"),
        "{said}"
    );
    assert!(
        said.contains("Loudest: 2.00s (-18 dB), 2.50s (-12 dB), 3.50s (-20 dB)"),
        "{said}"
    );
    assert!(said.contains("2.50s -12"), "{said}");
}

#[tokio::test]
async fn fonts_are_listed_with_their_weights() {
    let (s, _dir) = server();
    let all = text(
        &s.list_fonts(Parameters(ListFontsArgs { query: None }))
            .await
            .unwrap(),
    );
    assert!(
        all.contains("Brand fonts") && all.contains("heading: Figtree"),
        "{all}"
    );
    assert!(
        all.contains("Installed on this Mac") && all.contains("Helvetica Neue"),
        "{all}"
    );

    let some = text(
        &s.list_fonts(Parameters(ListFontsArgs {
            query: Some("helvetica neue".into()),
        }))
        .await
        .unwrap(),
    );
    let line = some
        .lines()
        .find(|l| l.contains("Helvetica Neue —"))
        .unwrap_or_default();
    assert!(line.contains("400") && line.contains("700"), "{some}");
    assert!(!some.contains("Courier"), "{some}");

    let none = text(
        &s.list_fonts(Parameters(ListFontsArgs {
            query: Some("no such family".into()),
        }))
        .await
        .unwrap(),
    );
    assert!(none.contains("add_font"), "{none}");
}

fn srt_fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/srt")
        .join(name)
}

#[tokio::test]
async fn an_srt_becomes_a_captions_layer_and_goes_back_out_unchanged() {
    let (s, dir) = server();
    // Next to the bundle, where import_file may read.
    let src = dir.with_extension("subs.srt");
    std::fs::copy(srt_fixture("valid.srt"), &src).unwrap();
    let r = s
        .import_file(Parameters(ImportFileArgs {
            path: src.to_string_lossy().into(),
            add_layer: false,
        }))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(text(&r).contains("\"subtitles\""), "{}", text(&r));
    // The lines run to 10.5s, past the main composition's end.
    assert!(
        text(&r).contains("lines after it are not shown"),
        "{}",
        text(&r)
    );
    let (project, _) = s.snapshot().unwrap();
    let (comp, i) = project.find_layer(&"subtitles".into()).unwrap();
    let LayerKind::Captions(c) = &comp.layers[i].kind else {
        panic!("not captions")
    };
    assert_eq!(c.cues.len(), 5);
    assert!(c.words.is_empty());

    let out = dir.with_extension("back.srt");
    let r = s
        .export_captions(Parameters(ExportCaptionsArgs {
            layer: "subtitles".into(),
            output: Some(out.to_string_lossy().into()),
        }))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let original = motioon_model::srt::parse(&std::fs::read_to_string(&src).unwrap()).unwrap();
    let back = motioon_model::srt::parse(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(back, original);

    // The import was one step.
    s.undo(steps(1)).await.unwrap();
    let (project, _) = s.snapshot().unwrap();
    assert!(project.find_layer(&"subtitles".into()).is_none());
    let _ = std::fs::remove_file(src);
    let _ = std::fs::remove_file(out);
}

#[tokio::test]
async fn a_bad_srt_changes_nothing_and_says_where() {
    let (s, dir) = server();
    let before = std::fs::read_to_string(dir.join("project.json")).unwrap();
    let src = dir.with_extension("bad.srt");
    std::fs::copy(srt_fixture("bad-time.srt"), &src).unwrap();
    let r = s
        .import_file(Parameters(ImportFileArgs {
            path: src.to_string_lossy().into(),
            add_layer: false,
        }))
        .await
        .unwrap();
    assert!(is_error(&r));
    assert!(text(&r).contains("line 6 (block 2)"), "{}", text(&r));
    assert!(text(&r).contains("Nothing was changed"), "{}", text(&r));
    assert_eq!(
        std::fs::read_to_string(dir.join("project.json")).unwrap(),
        before
    );
    let (project, _) = s.snapshot().unwrap();
    assert!(project.find_layer(&"subtitles".into()).is_none());
    let _ = std::fs::remove_file(src);
}

#[tokio::test]
async fn automatic_captions_go_out_as_the_groups_shown_on_screen() {
    let (s, dir) = server();
    let (project, _) = s.snapshot().unwrap();
    let (id, pages) = project
        .compositions
        .iter()
        .flat_map(|c| &c.layers)
        .find_map(|l| match &l.kind {
            LayerKind::Captions(c) if c.cues.is_empty() => Some((l.id.0.clone(), c.pages().len())),
            _ => None,
        })
        .expect("the fixture has word-timed captions");
    let out = dir.with_extension("auto.srt");
    let r = s
        .export_captions(Parameters(ExportCaptionsArgs {
            layer: id,
            output: Some(out.to_string_lossy().into()),
        }))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let cues = motioon_model::srt::parse(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(cues.len(), pages);
    let _ = std::fs::remove_file(out);
}

#[tokio::test]
async fn a_mask_is_set_like_any_field_and_shows_in_the_overview() {
    let (s, _dir) = server();
    let (project, _) = s.snapshot().unwrap();
    let comp = project.main.to_string();
    let r = s
        .apply_ops(ops(json!([
            {"op": "add_layer", "comp": comp, "layer": {"id": "sale-mask", "kind": "text",
                "text": "SALE", "size": 300, "mask": "alpha"}},
            {"op": "add_layer", "comp": comp, "layer": {"id": "sale-fill", "kind": "shape",
                "shape": {"type": "rect", "size": [1080, 400]}, "fill": "#f472b6",
                "blend": "color_burn"}}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let overview = text(&s.get_overview().await.unwrap());
    assert!(overview.contains("mask=alpha"), "{overview}");
    assert!(overview.contains("masked_by=sale-mask"), "{overview}");
    assert!(overview.contains("blend=color_burn"), "{overview}");

    // A kind that doesn't exist is refused with the ones that do, and nothing changes.
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "layer": "sale-mask", "path": "mask", "value": "outline"}
        ])))
        .await
        .unwrap();
    assert!(is_error(&r));
    assert!(text(&r).contains("luminance"), "{}", text(&r));
    let (project, _) = s.snapshot().unwrap();
    let (c, i) = project.find_layer(&"sale-mask".into()).unwrap();
    assert_eq!(c.layers[i].mask, Some(motioon_model::MaskKind::Alpha));

    // Null takes the mask off.
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "layer": "sale-mask", "path": "mask", "value": null}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let (project, _) = s.snapshot().unwrap();
    let (c, i) = project.find_layer(&"sale-mask".into()).unwrap();
    assert_eq!(c.layers[i].mask, None);
}

#[tokio::test]
async fn the_layout_check_judges_a_masked_layer_by_what_shows() {
    let (s, _dir) = server();
    let (project, _) = s.snapshot().unwrap();
    let comp = project.main.to_string();
    // A big rectangle reaching past the safe area, seen only through a small mask in the middle.
    let r = s
        .apply_ops(ops(json!([
            {"op": "add_layer", "comp": comp, "layer": {"id": "peep", "kind": "shape",
                "shape": {"type": "ellipse", "size": [300, 300]}, "fill": "#ffffff",
                "transform": {"position": [540, 900]}, "mask": "alpha"}},
            {"op": "add_layer", "comp": comp, "layer": {"id": "behind-peep", "kind": "shape",
                "shape": {"type": "rect", "size": [1000, 1700]}, "fill": "#22c55e",
                "transform": {"position": [540, 900]}}}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let report = text(
        &s.check_layout(Parameters(CheckLayoutArgs {
            comp: None,
            format: Some("9x16".into()),
            samples: None,
        }))
        .await
        .unwrap(),
    );
    assert!(!report.contains("behind-peep"), "{report}");

    // Without the mask the same rectangle is out of place.
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "layer": "peep", "path": "mask", "value": null}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let report = text(
        &s.check_layout(Parameters(CheckLayoutArgs {
            comp: None,
            format: Some("9x16".into()),
            samples: None,
        }))
        .await
        .unwrap(),
    );
    assert!(report.contains("behind-peep"), "{report}");
}

#[tokio::test]
async fn a_voiceover_is_spoken_and_added_as_an_audio_layer() {
    let (s, dir) = server();
    let args = |voice: Option<&str>| AddVoiceoverArgs {
        text: "Fresh bread, every morning.".into(),
        voice: voice.map(Into::into),
        language: Some("en".into()),
        rate: Some(200),
        start: Some("1s".into()),
        // On this Mac whatever key the machine has: the test speaks on device.
        engine: Some("mac".into()),
        model: None,
    };
    let r = s
        .add_voiceover(Parameters(args(Some("Nobody"))))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("Nobody") && text(&r).contains("Nothing"),
        "{}",
        text(&r)
    );
    let r = s.add_voiceover(Parameters(args(None))).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(text(&r).contains("add_captions"), "{}", text(&r));
    let doc = std::fs::read_to_string(dir.join("project.json")).unwrap();
    assert!(doc.contains("\"Voiceover\""), "no voiceover layer");
    assert!(
        dir.join("assets/voiceover.m4a").is_file(),
        "the spoken file is not in the bundle"
    );
}

#[tokio::test]
async fn an_unknown_voice_engine_is_refused_with_the_engines_there_are() {
    let (s, dir) = server();
    let before = std::fs::read_to_string(dir.join("project.json")).unwrap();
    let r = s
        .add_voiceover(Parameters(AddVoiceoverArgs {
            text: "Fresh bread.".into(),
            voice: None,
            language: None,
            rate: None,
            start: None,
            engine: Some("polly".into()),
            model: None,
        }))
        .await
        .unwrap();
    assert!(
        is_error(&r)
            && text(&r).contains("'polly'")
            && text(&r).contains("elevenlabs, mac")
            && text(&r).contains("Nothing was added"),
        "{}",
        text(&r)
    );
    // Engines as agents write them.
    assert_eq!(
        VoiceEngine::from_name("Eleven Labs"),
        Ok(VoiceEngine::ElevenLabs)
    );
    assert_eq!(VoiceEngine::from_name("on-device"), Ok(VoiceEngine::Mac));
    assert_eq!(
        std::fs::read_to_string(dir.join("project.json")).unwrap(),
        before
    );
}

#[tokio::test]
async fn the_integrations_say_what_they_add_and_where_the_person_connects_them() {
    let (s, _) = server();
    let r = s.list_integrations().await.unwrap();
    let t = text(&r);
    assert!(
        !is_error(&r)
            && t.contains("ElevenLabs (elevenlabs): ")
            && t.contains("generate_sfx")
            && t.contains("beside App library")
            && t.contains("never handle keys"),
        "{t}"
    );
}

#[tokio::test]
async fn this_mac_s_voices_are_listed_for_a_language() {
    let (s, _) = server();
    let r = s
        .list_voices(Parameters(ListVoicesArgs {
            engine: Some("mac".into()),
            language: Some("en".into()),
            search: None,
        }))
        .await
        .unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("voice(s) of this Mac") && text(&r).contains("(en"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn a_sound_effect_from_a_description_is_checked_before_anything_is_made() {
    let (s, dir) = server();
    let before = std::fs::read_to_string(dir.join("project.json")).unwrap();
    let r = s
        .generate_sfx(Parameters(GenerateSfxArgs {
            description: "door creak".into(),
            at: Some(json!("marker:Nowhere")),
            align: None,
            duration: Some(2.0),
            looping: false,
            influence: None,
            volume: None,
        }))
        .await
        .unwrap();
    // Not connected, it says where to connect; connected, the marker that is not there.
    assert!(
        is_error(&r)
            && (text(&r).contains("not connected") || text(&r).contains("no marker 'Nowhere'"))
            && text(&r).contains("Nothing was added"),
        "{}",
        text(&r)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("project.json")).unwrap(),
        before
    );
}

#[tokio::test]
async fn a_pause_in_a_voice_is_cut_and_the_gap_closed() {
    let (s, dir) = server();
    let r = s
        .add_voiceover(Parameters(AddVoiceoverArgs {
            text: "Fresh bread. [[slnc 1500]] Every morning.".into(),
            voice: None,
            language: Some("en".into()),
            rate: Some(220),
            start: None,
            engine: Some("mac".into()),
            model: None,
        }))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let length = |dir: &std::path::Path| -> f64 {
        let doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("project.json")).unwrap())
                .unwrap();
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
            .parse::<motioon_model::Time>()
            .unwrap()
            .as_secs_f64()
    };
    let before = length(&dir);
    let cut = |preview: bool| CutSilencesArgs {
        layer: "voiceover".into(),
        silences: None,
        fillers: None,
        words: Vec::new(),
        min_silence: Some(0.8),
        threshold_db: None,
        padding: None,
        locale: None,
        preview,
    };
    let r = s.cut_silences(Parameters(cut(true))).await.unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("Would cut 1 pause"),
        "{}",
        text(&r)
    );
    assert_eq!(length(&dir), before, "a preview changes nothing");
    let r = s.cut_silences(Parameters(cut(false))).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    // The reply says where each piece of the voice is now, so no get_layers is needed.
    assert!(
        text(&r).contains("back to back: voiceover ") && text(&r).contains("voiceover-2 "),
        "{}",
        text(&r)
    );
    let taken = before - length(&dir);
    assert!(taken > 0.9 && taken < 1.6, "{taken}s taken: {}", text(&r));
    let r = s
        .cut_silences(Parameters(CutSilencesArgs {
            layer: "title".into(),
            ..cut(false)
        }))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("not an audio"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn a_voice_longer_than_its_scene_is_said_cut_off_after_its_pauses_go() {
    let (s, dir) = server();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/full.motioon/assets/voice.m4a"),
        dir.join("assets/voice.m4a"),
    )
    .unwrap();
    // The 7 s voice in the 4 s main composition.
    let r = s
        .apply_ops(ops(json!([{"op": "place_asset", "asset": "voice", "comp": "main", "at": "0s", "id": "vo"}])))
        .await
        .unwrap();
    assert!(
        text(&r).contains("Past the end: vo runs to"),
        "{}",
        text(&r)
    );
    let r = s
        .cut_silences(Parameters(CutSilencesArgs {
            layer: "vo".into(),
            silences: None,
            fillers: None,
            words: Vec::new(),
            min_silence: Some(0.2),
            threshold_db: None,
            padding: Some(0.08),
            locale: None,
            preview: false,
        }))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(text(&r).contains("past main's end at"), "{}", text(&r));
}

#[tokio::test]
async fn a_layer_follows_the_subject_of_a_video() {
    let (s, dir) = server();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/full.motioon/assets/clip.mp4"),
        dir.join("assets/clip.mp4"),
    )
    .unwrap();
    // A layer in the media scene, next to its video.
    s.apply_ops(ops(json!([{"op": "add_layer", "comp": "media", "layer":
        {"id": "tag", "kind": "text", "text": "Hi", "size": 40}}])))
        .await
        .unwrap();
    let pin = |layer: &str, point: Option<&str>| PinToSubjectArgs {
        layer: layer.into(),
        video: "media-clip".into(),
        point: point.map(Into::into),
        offset: Some([0.0, -40.0]),
        step: Some(0.5),
    };
    let r = s
        .pin_to_subject(Parameters(pin("tag", Some("above"))))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("center, top, bottom"),
        "{}",
        text(&r)
    );
    let r = s
        .pin_to_subject(Parameters(pin("title", None)))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("not in the composition"),
        "{}",
        text(&r)
    );
    let r = s
        .pin_to_subject(Parameters(pin("tag", Some("top"))))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("project.json")).unwrap()).unwrap();
    let tag = doc["compositions"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|c| c["layers"].as_array().unwrap().iter())
        .find(|l| l["id"] == "tag")
        .unwrap()
        .clone();
    let keys = tag["transform"]["position"]["keyframes"]
        .as_array()
        .expect("position keyframes");
    assert!(keys.len() >= 2, "{tag}");
    // On the video, which is about 430×770 px around (300, 1000), turned a little.
    for k in keys {
        let (x, y) = (k["v"][0].as_f64().unwrap(), k["v"][1].as_f64().unwrap());
        assert!(
            (40.0..560.0).contains(&x) && (560.0..1440.0).contains(&y),
            "{k} is off the video"
        );
    }
}

#[tokio::test]
async fn a_video_is_slowed_down_and_ramped_in_one_operation() {
    let (s, dir) = server();
    let video = |dir: &std::path::Path| -> serde_json::Value {
        let doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("project.json")).unwrap())
                .unwrap();
        doc["compositions"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|c| c["layers"].as_array().unwrap().iter())
            .find(|l| l["id"] == "media-clip")
            .unwrap()
            .clone()
    };
    // Its length is set first, so the new one can be checked.
    s.apply_ops(ops(json!([{"op": "set_layer_value", "layer": "media-clip", "path": "duration", "value": "2s"}])))
        .await.unwrap();
    let r = s
        .apply_ops(ops(
            json!([{"op": "set_speed", "layer": "media-clip", "speed": 0.5}]),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let v = video(&dir);
    assert_eq!(
        (&v["speed"], &v["duration"]),
        (&json!(0.5), &json!("4s")),
        "{v}"
    );
    // A ramp as a bare list of keyframes.
    let r = s
        .apply_ops(ops(
            json!([{"op": "set_speed", "layer": "media-clip", "speed":
        [{"t": "0s", "v": 1}, {"t": "1s", "v": 0.25}]}]),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(video(&dir)["speed"]["keyframes"].is_array());
    let overview = text(&s.get_overview().await.unwrap());
    assert!(overview.contains("speed ramp 1×→0.25×"), "{overview}");
    // Refusals say what is allowed and that nothing changed.
    let r = s
        .apply_ops(ops(
            json!([{"op": "set_speed", "layer": "media-clip", "speed": 40}]),
        ))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("0 (hold) to 16"),
        "{}",
        text(&r)
    );
    let r = s
        .apply_ops(ops(
            json!([{"op": "set_speed", "layer": "title", "speed": 2}]),
        ))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("not a video, audio or precomp"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn caption_words_get_an_entrance_and_an_emoji() {
    let (s, dir) = server();
    let r = s
        .apply_ops(ops(json!([
            {"op": "style_captions", "layer": "audio-captions", "entrance": {"kind": "rise", "by": "page"}},
            {"op": "set_layer_value", "layer": "audio-captions", "path": "words.1.emoji", "value": "🔥"}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("project.json")).unwrap()).unwrap();
    let cc = doc["compositions"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|c| c["layers"].as_array().unwrap().iter())
        .find(|l| l["id"] == "audio-captions")
        .unwrap()
        .clone();
    assert_eq!(
        (&cc["entrance"]["kind"], &cc["entrance"]["by"]),
        (&json!("rise"), &json!("page")),
        "{cc}"
    );
    assert_eq!(cc["words"][1]["emoji"], "🔥");
    let r = s
        .apply_ops(ops(
            json!([{"op": "style_captions", "layer": "audio-captions", "entrance": "zoom"}]),
        ))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("pop, rise, drop"),
        "{}",
        text(&r)
    );
    // A known kind with a wrong field: the refusal names that field, not the kind.
    let r = s
        .apply_ops(ops(
            json!([{"op": "style_captions", "layer": "audio-captions",
            "entrance": {"kind": "pop", "by": "letter"}}]),
        ))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("entrance by \"letter\": unknown variant"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn an_export_preset_picks_the_format_of_its_shape_and_says_when_there_is_none() {
    let (s, _dir) = server();
    let args = |preset: &str| ExportVideoArgs {
        output: None,
        format: None,
        scale: None,
        fps: None,
        formats: None,
        folder: None,
        preset: Some(preset.into()),
        codec: None,
    };
    let r = s.export_video(Parameters(args("cinema"))).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("social, youtube"),
        "{}",
        text(&r)
    );
    // The test project has no landscape format.
    let r = s.export_video(Parameters(args("youtube"))).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("16:9") && text(&r).contains("add_format"),
        "{}",
        text(&r)
    );
    let project = s.snapshot().unwrap().0;
    let feed = motioon_media::export_preset("feed").unwrap();
    assert!(
        feed.format_for(&project, None)
            .is_some_and(|f| f.width == f.height),
        "the square format for feed"
    );
}

#[tokio::test]
async fn the_tool_list_carries_no_schema_dialect_number_formats_or_null_types() {
    let (s, _dir) = server();
    let mut noise = Vec::new();
    for tool in s.tool_router.list_all() {
        let text = serde_json::to_string(&*tool.input_schema).unwrap();
        for word in ["\"$schema\"", "\"format\":\"", "\"null\"]"] {
            if text.contains(word) {
                noise.push(format!("{}: {word}", tool.name));
            }
        }
    }
    assert!(noise.is_empty(), "{noise:?}");
    // A property named "format" is still there (check_layout's).
    let layout = s.tool_router.get("check_layout").unwrap();
    assert!(layout.input_schema["properties"].get("format").is_some());
}

/// A server on the five-minute how-to fixture: 50 titles on 50 cards, a step every 6 s.
fn long_server() -> (MotioonServer, PathBuf) {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/long.motioon/project.json");
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("motioon-mcp-long-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(src, dir.join("project.json")).unwrap();
    (MotioonServer::open(dir.clone()).unwrap(), dir)
}

#[tokio::test]
async fn a_long_composition_is_counted_in_the_overview_but_what_was_just_changed_is_listed() {
    let (s, _dir) = long_server();
    let said = text(&s.get_overview().await.unwrap());
    // 100 layers: counted by kind, with the tool that lists them, not a line each.
    assert!(
        said.contains("100 layers (50 shape, 50 text)") && said.contains("list_layers"),
        "{said}"
    );
    assert!(!said.contains(": t38 [text"), "{said}");
    // A layer the agent has just changed is listed on a line of its own.
    let r = s
        .apply_ops(ops(
            json!([{"op": "set_layer_value", "layer": "t38", "path": "size", "value": 80}]),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let said = text(&s.get_overview().await.unwrap());
    assert!(
        said.contains(": t38 [text \"Step 38: fold the box\"]"),
        "{said}"
    );
    assert!(said.contains("+ 99 more"), "{said}");
}

#[tokio::test]
async fn get_layers_with_a_composition_and_no_ids_lists_its_layers() {
    let (s, _dir) = long_server();
    let r = s
        .get_layers(Parameters(GetLayersArgs {
            ids: Vec::new(),
            comp: Some("main".into()),
        }))
        .await
        .unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("100 of 100 layers") && text(&r).contains("full JSON"),
        "{}",
        text(&r)
    );
    let r = s
        .get_layers(Parameters(GetLayersArgs {
            ids: Vec::new(),
            comp: None,
        }))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("give ids"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn list_layers_finds_layers_by_time_kind_and_words_in_a_long_project() {
    let (s, _dir) = long_server();
    let list = |comp: Option<&str>,
                from: Option<&str>,
                to: Option<&str>,
                kind: Option<&str>,
                find: Option<&str>| {
        Parameters(ListLayersArgs {
            comp: comp.map(Into::into),
            from: from.map(Into::into),
            to: to.map(Into::into),
            kind: kind.map(Into::into),
            find: find.map(Into::into),
        })
    };
    // The titles showing from 2:00 to 2:30: steps 20 to 25 (25 starts at 2:30).
    let r = s
        .list_layers(list(None, Some("120s"), Some("150s"), Some("text"), None))
        .await
        .unwrap();
    let said = text(&r);
    assert!(!is_error(&r) && said.contains("6 of 100 layers"), "{said}");
    for n in 20..=25 {
        assert!(
            said.contains(&format!(": t{n} [text")),
            "t{n} missing: {said}"
        );
    }
    assert!(
        !said.contains(": t19 [") && !said.contains(": s20 ["),
        "{said}"
    );
    // By what a title says, case left aside.
    let said = text(
        &s.list_layers(list(None, None, None, None, Some("FOLD THE BOX")))
            .await
            .unwrap(),
    );
    assert!(
        said.contains("2 of 100") && said.contains("t18 [text") && said.contains("t38 [text"),
        "{said}"
    );
    // Nothing found says so, and what to change.
    let said = text(
        &s.list_layers(list(None, None, None, None, Some("wedding")))
            .await
            .unwrap(),
    );
    assert!(said.contains("none of its 100 layers match"), "{said}");
    // Refusals name the options.
    let r = s
        .list_layers(list(None, None, None, Some("title"), None))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("Options: ") && text(&r).contains("text"),
        "{}",
        text(&r)
    );
    let r = s
        .list_layers(list(Some("intro"), None, None, None, None))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("Options: main"),
        "{}",
        text(&r)
    );
    let r = s
        .list_layers(list(None, Some("30s"), Some("10s"), None, None))
        .await
        .unwrap();
    assert!(is_error(&r) && text(&r).contains("before"), "{}", text(&r));
}

#[tokio::test]
async fn generators_by_a_saved_name_or_an_unknown_one_say_what_to_do() {
    let (s, _dir) = server();
    let use_it = |save_as: &str| {
        serde_json::from_value::<UseGeneratorArgs>(json!({
            "id": "animated-chart", "save_as": save_as, "params": {"items": [1, 2, 3]}
        }))
        .unwrap()
    };
    let r = s.use_generator(Parameters(use_it("sales"))).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    // The same save_as from the same generator again: run again with the new params.
    let r = s.use_generator(Parameters(use_it("sales"))).await.unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("ran it again with these params"),
        "{}",
        text(&r)
    );
    // From another generator: the call to make instead.
    let other = serde_json::from_value::<UseGeneratorArgs>(json!({
        "id": "process-flow", "save_as": "sales", "params": {}
    }))
    .unwrap();
    let r = s.use_generator(Parameters(other)).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("rerun_script {\"id\": \"sales\""),
        "{}",
        text(&r)
    );
    // get_generator by the saved name: its parameters, not a refusal.
    let r = s
        .get_generator(Parameters(
            serde_json::from_value::<GeneratorNameArgs>(json!({"id": "sales"})).unwrap(),
        ))
        .await
        .unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("saved in this project"),
        "{}",
        text(&r)
    );
    // An unknown one: the library's and the saved ones.
    let r = s
        .get_generator(Parameters(
            serde_json::from_value::<GeneratorNameArgs>(json!({"id": "pie"})).unwrap(),
        ))
        .await
        .unwrap();
    assert!(
        is_error(&r)
            && text(&r).contains("Options: ")
            && text(&r).contains("animated-chart")
            && text(&r).contains("sales"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn an_empty_list_of_storyboard_edits_changes_nothing_and_is_not_a_refusal() {
    let (s, _dir) = server();
    let before = s.snapshot().unwrap().0;
    let r = s
        .edit_storyboard(Parameters(EditStoryboardArgs {
            old: None,
            new: None,
            edits: Vec::new(),
        }))
        .await
        .unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("unchanged"),
        "{}",
        text(&r)
    );
    assert_eq!(s.snapshot().unwrap().0, before);
}

#[tokio::test]
async fn a_composition_written_beside_its_op_or_named_on_it_is_added() {
    let (s, _dir) = server();
    let r = s
        .apply_ops(ops(json!([
            {"op": "add_composition", "id": "intro", "duration": "2s", "layers": []},
            {"op": "add_composition", "id": "outro", "composition": {"duration": "3s", "layers": []}}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let project = s.snapshot().unwrap().0;
    assert!(project.composition(&"intro".into()).is_some());
    assert_eq!(
        project.composition(&"outro".into()).map(|c| c.duration),
        Some("3s".parse().unwrap())
    );
}

#[tokio::test]
async fn a_library_component_goes_in_outside_a_workspace_as_a_copy_with_its_variables() {
    let (s, _dir) = server();
    let r = s
        .use_component(Parameters(UseComponentArgs {
            id: "quote".into(),
            comp: None,
            start: Some("1s".into()),
        }))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let project = s.snapshot().unwrap().0;
    let main = project.main_composition().unwrap();
    // One precomp layer in the main composition; the component's layers in its own, which
    // are this project's (not linked to anything).
    assert!(
        main.layer(&"quote".into())
            .is_some_and(|l| l.start == "1s".parse().unwrap())
    );
    let inner = project.composition(&"quote".into()).unwrap();
    assert!(inner.layer(&"quote-text".into()).is_some() && inner.component.is_none());
    assert!(project.variables.iter().any(|v| v.id == "quote"));

    // An unknown one names the library's.
    let r = s
        .use_component(Parameters(UseComponentArgs {
            id: "wedding".into(),
            comp: None,
            start: None,
        }))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("promo (library), quote (library)"),
        "{}",
        text(&r)
    );
    let docs = text(
        &s.get_docs(Parameters(GetDocsArgs {
            topic: Some("schema".into()),
            find: None,
        }))
        .await
        .unwrap(),
    );
    assert!(
        docs.contains("lower-third: Lower third"),
        "the library's components are listed"
    );
}

#[tokio::test]
async fn an_agent_that_sends_insert_template_is_told_to_use_the_library() {
    let (s, _dir) = server();
    let before = s.snapshot().unwrap().0;
    let r = s
        .apply_ops(ops(
            json!([{"op": "insert_template", "template": "promo", "start": "0s"}]),
        ))
        .await
        .unwrap();
    assert!(
        is_error(&r)
            && text(&r).contains("insert_template is gone")
            && text(&r).contains("use_component")
            && text(&r).to_lowercase().contains("nothing"),
        "{}",
        text(&r)
    );
    assert_eq!(s.snapshot().unwrap().0, before, "nothing was changed");
    let r = s
        .list_presets(Parameters(ListPresetsArgs {
            kind: Some("templates".into()),
        }))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("list_library"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn beats_are_kept_on_the_music_and_a_layer_pulses_on_them() {
    let (s, dir) = server();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/full.motioon/assets/beat.m4a"),
        dir.join("assets/beat.m4a"),
    )
    .unwrap();
    let r = s
        .apply_ops(ops(
            json!([{"op": "beat_sync", "layer": "audio-title", "music": "audio-beat"}]),
        ))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("analyze_beats"),
        "{}",
        text(&r)
    );
    let r = s
        .analyze_beats(Parameters(LayerArgs {
            layer: "audio-beat".into(),
        }))
        .await
        .unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("Saved the beats"),
        "{}",
        text(&r)
    );
    let r = s
        .apply_ops(ops(json!([{"op": "beat_sync", "layer": "audio-title", "music": "audio-beat", "style": "bounce", "every": 2}])))
        .await
        .unwrap();
    // It says where the keys landed, so there is no need to read them back.
    assert!(
        !is_error(&r)
            && text(&r).contains(
                "Keyframes now (from the layer's start): audio-title.transform.position: "
            ),
        "{}",
        text(&r)
    );
    let project = s.snapshot().unwrap().0;
    let (c, i) = project.find_layer(&"audio-title".into()).unwrap();
    assert!(c.layers[i].transform.position.is_animated());
    let r = s.apply_ops(ops(json!([{"op": "beat_sync", "layer": "audio-pulse", "music": "audio-beat", "style": "wobble"}]))).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("pulse, bounce, shake, blink"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn the_subject_of_a_video_is_lifted_as_a_mask_and_a_copy_above_it() {
    let (s, dir) = server();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/full.motioon/assets/clip.mp4"),
        dir.join("assets/clip.mp4"),
    )
    .unwrap();
    let started = std::time::Instant::now();
    let r = s
        .lift_subject(Parameters(LayerArgs {
            layer: "media-clip".into(),
        }))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    eprintln!("lifted in {:?}", started.elapsed());
    let project = s.snapshot().unwrap().0;
    let (comp, i) = project.find_layer(&"media-clip".into()).unwrap();
    let (group, matte, copy) = (
        &comp.layers[i + 1],
        &comp.layers[i + 2],
        &comp.layers[i + 3],
    );
    assert_eq!(group.id.0, "media-clip-subject-group");
    assert_eq!(
        (matte.id.0.as_str(), matte.mask),
        (
            "media-clip-subject-matte",
            Some(motioon_model::MaskKind::Luminance)
        )
    );
    assert_eq!(copy.id.0, "media-clip-subject");
    // In the group: the mask masks only the copy, not what is above the video.
    assert_eq!(
        (matte.parent.clone(), copy.parent.clone()),
        (Some(group.id.clone()), Some(group.id.clone()))
    );
    assert!(motioon_model::mask::masked_by(comp, &"media-poster".into()).is_empty());
    assert_eq!(
        copy.transform, comp.layers[i].transform,
        "aligned with the video"
    );
    let motioon_model::LayerKind::Video(m) = &matte.kind else {
        panic!()
    };
    let asset = project.asset(&m.asset).unwrap();
    assert!(
        dir.join(&asset.path).is_file() && asset.duration.is_some(),
        "{asset:?}"
    );
}

#[tokio::test]
async fn an_editing_tool_says_what_it_changed_in_the_layout_as_apply_ops_does() {
    let (s, _) = server();
    // The subtitle brought to the front: the reply says what the check finds now, so no
    // check_layout is needed after it.
    let r = s
        .arrange_layer(Parameters(ArrangeLayerArgs {
            layer: "subtitle".into(),
            to: "front".into(),
        }))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(text(&r).contains(" Layout"), "{}", text(&r));
    // The same words as apply_ops.
    let r = s
        .duplicate_layer(Parameters(OneLayerArgs {
            layer: "title".into(),
        }))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(
        text(&r).contains("Layout to fix") || text(&r).contains("Layout check"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn a_voice_placed_past_the_end_of_its_composition_is_said_cut_off() {
    let (s, _) = server();
    let main = s.snapshot().unwrap().0.main_composition().unwrap().duration;
    let r = s
        .apply_ops(ops(json!([{"op": "add_layer", "comp": "main", "layer": {
            "id": "long-voice", "kind": "audio", "asset": "voice",
            "start": "0s", "duration": format!("{}s", main.as_secs_f64() + 3.0)}}])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(
        text(&r).contains("Past the end: long-voice runs to"),
        "{}",
        text(&r)
    );
    // An edit that leaves it as long says nothing of it again.
    let r = s
        .apply_ops(ops(json!([{"op": "set_layer_value", "layer": "long-voice", "path": "volume", "value": 0.8}])))
        .await
        .unwrap();
    assert!(!text(&r).contains("Past the end"), "{}", text(&r));
}

#[tokio::test]
async fn the_levels_of_a_voice_in_a_scene_of_its_own_are_measured_there() {
    let (s, dir) = server();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/full.motioon/assets/voice.m4a"),
        dir.join("assets/voice.m4a"),
    )
    .unwrap();
    // audio-voice is in the audio composition, not the main one.
    let r = s
        .audio_levels(Parameters(AudioLevelsArgs {
            layer: "audio-voice".into(),
            step: None,
        }))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(text(&r).contains("dB"), "{}", text(&r));
}

#[tokio::test]
async fn the_sound_is_measured_and_brought_to_the_loudness_of_social_platforms() {
    let (s, dir) = server();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    for f in ["beat.m4a", "voice.m4a"] {
        std::fs::copy(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/full.motioon/assets")
                .join(f),
            dir.join("assets").join(f),
        )
        .unwrap();
    }
    let args = |target: Option<f64>| LoudnessArgs {
        comp: Some("audio".into()),
        target,
    };
    let r = s.audio_loudness(Parameters(args(None))).await.unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("LUFS") && text(&r).contains("audio-voice"),
        "{}",
        text(&r)
    );
    let r = s
        .normalize_loudness(Parameters(args(Some(-14.0))))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let after = text(&s.audio_loudness(Parameters(args(None))).await.unwrap());
    let lufs: f64 = after
        .split("Mix: ")
        .nth(1)
        .and_then(|t| t.split(" LUFS").next())
        .and_then(|n| n.parse().ok())
        .unwrap();
    assert!((lufs - -14.0).abs() < 1.0, "{after}");
    let r = s
        .normalize_loudness(Parameters(args(Some(0.0))))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("-40 to -5"),
        "{}",
        text(&r)
    );
}

/// Writes a mono 48 kHz WAV of voice-like tones: (from s, to s, pitch Hz) pieces, silence
/// between them.
fn voices_wav(path: &std::path::Path, pieces: &[(f64, f64, f64)], length: f64) {
    let rate = 48_000u32;
    let samples: Vec<i16> = (0..(length * rate as f64) as usize)
        .map(|i| {
            let t = i as f64 / rate as f64;
            pieces
                .iter()
                .find(|(a, b, _)| t >= *a && t < *b)
                .map_or(0, |(_, _, f)| {
                    let v = (t * f * std::f64::consts::TAU).sin() * 0.3
                        + (t * f * 2.0 * std::f64::consts::TAU).sin() * 0.15
                        + (t * f * 3.0 * std::f64::consts::TAU).sin() * 0.08;
                    (v * 20000.0) as i16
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
    for s in samples {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(path, wav).unwrap();
}

#[tokio::test]
async fn a_low_and_a_high_voice_get_a_color_each_by_pitch_and_by_microphone() {
    // Each voice says a few words (one odd word in a voice is not another speaker).
    let words = json!([
        {"text": "hello", "t": "0.1s", "d": "0.4s"}, {"text": "out", "t": "0.6s", "d": "0.4s"},
        {"text": "there", "t": "1.1s", "d": "0.4s"},
        {"text": "hi", "t": "2.1s", "d": "0.4s"}, {"text": "right", "t": "2.6s", "d": "0.4s"},
        {"text": "back", "t": "3.1s", "d": "0.4s"},
        {"text": "and", "t": "4.05s", "d": "0.35s"}, {"text": "so", "t": "4.45s", "d": "0.3s"}
    ]);
    let speakers = |s: &MotioonServer| -> Vec<Option<u64>> {
        let p = s.snapshot().unwrap().0;
        let (c, i) = p.find_layer(&"talk".into()).unwrap();
        let motioon_model::LayerKind::Captions(cap) = &c.layers[i].kind else {
            panic!()
        };
        assert_eq!(cap.speakers.len(), 2, "a color each");
        cap.words
            .iter()
            .map(|w| w.speaker.map(|n| n as u64))
            .collect()
    };
    // One recording: a low voice, then a high one, then the low one again.
    let (s, dir) = server();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    voices_wav(
        &dir.join("assets/talk.wav"),
        &[(0.0, 1.6, 110.0), (2.0, 3.6, 230.0), (4.0, 4.8, 115.0)],
        5.0,
    );
    s.apply_ops(ops(json!([
        {"op": "add_asset", "asset": {"id": "talk-audio", "path": "assets/talk.wav", "kind": "audio", "duration": "5s"}},
        {"op": "add_layer", "layer": {"id": "talk-sound", "kind": "audio", "asset": "talk-audio"}},
        {"op": "add_layer", "layer": {"id": "talk", "kind": "captions", "words": words}},
        {"op": "set_comp_value", "comp": "main", "path": "duration", "value": "5s"}
    ])))
    .await
    .unwrap();
    let r = s
        .find_speakers(Parameters(FindSpeakersArgs {
            layer: "talk".into(),
            speakers: None,
        }))
        .await
        .unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("sound of the voices"),
        "{}",
        text(&r)
    );
    assert_eq!(
        speakers(&s),
        vec![
            Some(0),
            Some(0),
            Some(0),
            Some(1),
            Some(1),
            Some(1),
            Some(0),
            Some(0)
        ]
    );
    // Two microphones, alike in pitch: by which one speaks.
    let (s, dir) = server();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    voices_wav(
        &dir.join("assets/a.wav"),
        &[(0.0, 1.6, 150.0), (4.0, 4.8, 150.0)],
        5.0,
    );
    voices_wav(&dir.join("assets/b.wav"), &[(2.0, 3.6, 155.0)], 5.0);
    s.apply_ops(ops(json!([
        {"op": "add_asset", "asset": {"id": "mic-a", "path": "assets/a.wav", "kind": "audio", "duration": "5s"}},
        {"op": "add_asset", "asset": {"id": "mic-b", "path": "assets/b.wav", "kind": "audio", "duration": "5s"}},
        {"op": "add_layer", "layer": {"id": "a", "kind": "audio", "asset": "mic-a"}},
        {"op": "add_layer", "layer": {"id": "b", "kind": "audio", "asset": "mic-b"}},
        {"op": "add_layer", "layer": {"id": "talk", "kind": "captions", "words": words}},
        {"op": "set_comp_value", "comp": "main", "path": "duration", "value": "5s"}
    ])))
    .await
    .unwrap();
    let r = s
        .find_speakers(Parameters(FindSpeakersArgs {
            layer: "talk".into(),
            speakers: None,
        }))
        .await
        .unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("layer of sound"),
        "{}",
        text(&r)
    );
    assert_eq!(
        speakers(&s),
        vec![
            Some(0),
            Some(0),
            Some(0),
            Some(1),
            Some(1),
            Some(1),
            Some(0),
            Some(0)
        ]
    );
}

#[tokio::test]
async fn one_voice_over_music_is_one_speaker() {
    // The test project's voice-over with a beat under it: the music is not a second speaker,
    // and one voice's words stay one speaker's.
    let (s, dir) = server();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    for f in ["beat.m4a", "voice.m4a"] {
        std::fs::copy(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/full.motioon/assets")
                .join(f),
            dir.join("assets").join(f),
        )
        .unwrap();
    }
    let r = s
        .find_speakers(Parameters(FindSpeakersArgs {
            layer: "audio-captions".into(),
            speakers: None,
        }))
        .await
        .unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("One speaker"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn a_sound_gets_a_compressor_and_a_reverb_and_the_overview_says_so() {
    let (s, _dir) = server();
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "layer": "audio-beat", "path": "compressor", "value": true},
            {"op": "set_layer_value", "layer": "audio-beat", "path": "reverb", "value": {"mix": 0.3}}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let overview = text(&s.get_overview().await.unwrap());
    assert!(
        overview.contains("sound=[compressor -20 dB 3:1, reverb mix 0.3 size 0.5]"),
        "{overview}"
    );
    // Out of range: refused, with what is allowed.
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "layer": "audio-beat", "path": "compressor", "value": {"ratio": 50}}
        ])))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("between 1 and 20"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn assets_presets_and_the_brand_kit_are_listed_with_where_they_are_used() {
    let (s, _dir) = server();
    let assets = text(
        &s.list_assets(Parameters(ListAssetsArgs { kind: None }))
            .await
            .unwrap(),
    );
    assert!(
        assets.contains("beat audio") && assets.contains("used by"),
        "{assets}"
    );
    // The test server copies only the document: its files are marked as missing.
    assert!(assets.contains("FILE MISSING"), "{assets}");
    let videos = text(
        &s.list_assets(Parameters(ListAssetsArgs {
            kind: Some("videos".into()),
        }))
        .await
        .unwrap(),
    );
    assert!(
        videos.contains("clip video") && !videos.contains("beat audio"),
        "{videos}"
    );
    let r = s
        .list_assets(Parameters(ListAssetsArgs {
            kind: Some("gif".into()),
        }))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("image, video, audio, font"),
        "{}",
        text(&r)
    );

    let all = text(
        &s.list_presets(Parameters(ListPresetsArgs { kind: None }))
            .await
            .unwrap(),
    );
    assert!(
        all.contains("- text:") && all.contains("rise_by_word") && all.contains("- export:"),
        "{all}"
    );
    let looks = text(
        &s.list_presets(Parameters(ListPresetsArgs {
            kind: Some("caption looks".into()),
        }))
        .await
        .unwrap(),
    );
    assert!(looks.starts_with("caption_looks:"), "{looks}");

    let brand = text(&s.get_brand_kit().await.unwrap());
    assert!(
        brand.contains("brand.primary") && brand.contains("used by"),
        "{brand}"
    );
}

#[tokio::test]
async fn a_storyboard_is_written_edited_placed_and_checked() {
    let (s, dir) = server();
    let r = s.get_storyboard().await.unwrap();
    assert!(text(&r).contains("no storyboard yet"), "{}", text(&r));
    let board = "# Teaser\n\nGoal: sign-ups.\n\n## Hook · 1 s\nPurpose: stop the scroll.\n\n## CTA · 3 s\nThe button.\n";
    let write = |t: &str| Parameters(WriteStoryboardArgs { text: t.into() });
    let r = s.write_storyboard(write(board)).await.unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("2 scene(s)"),
        "{}",
        text(&r)
    );
    assert!(
        text(&r).contains("Hook: not on the timeline yet (written 1s)"),
        "{}",
        text(&r)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("storyboard.md")).unwrap(),
        board
    );

    // Scenes are placed with apply_ops; a heading copied with its length names the scene.
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_scene", "name": "Hook · 1 s", "start": "0s"},
            {"op": "set_scene", "scene": "CTA", "start": 1.4}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let r = s.get_storyboard().await.unwrap();
    assert!(
        text(&r).contains("- Hook: 0s–1.4s, 1.4s (written 1s: 0.4s longer)"),
        "{}",
        text(&r)
    );
    assert!(
        text(&r).contains("- CTA: 1.4s–4s, 2.6s (written 3s: 0.4s shorter)"),
        "{}",
        text(&r)
    );
    assert!(
        text(&s.get_overview().await.unwrap())
            .contains("Storyboard: 2 scene(s), 2 on the timeline")
    );

    // A renamed heading takes its scene along; an edit must find its text once.
    let edit = |old: &str, new: &str| {
        Parameters(EditStoryboardArgs {
            old: Some(old.into()),
            new: Some(new.into()),
            edits: Vec::new(),
        })
    };
    let r = s
        .edit_storyboard(edit("## Hook", "## Opening"))
        .await
        .unwrap();
    assert!(
        text(&r).contains("Renamed on the timeline: Hook → Opening"),
        "{}",
        text(&r)
    );
    let r = s.edit_storyboard(edit("s", "x")).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("Nothing was changed"),
        "{}",
        text(&r)
    );
    // Several pieces in one call; one that is not found changes none of them.
    let before = s.session().unwrap().project().storyboard.clone();
    let several = |edits: Value| {
        Parameters(serde_json::from_value::<EditStoryboardArgs>(json!({"edits": edits})).unwrap())
    };
    let r = s
        .edit_storyboard(several(
            json!([{"old": "## Opening", "new": "## Start"}, {"old": "no such text", "new": ""}]),
        ))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).starts_with("edits[1]: "),
        "{}",
        text(&r)
    );
    assert_eq!(s.session().unwrap().project().storyboard, before);
    let r = s
        .edit_storyboard(several(
            json!([{"old": "## Opening", "new": "## Start"}, {"old": "## CTA", "new": "## End"}]),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let now = s.session().unwrap().project().storyboard.clone();
    assert!(now.contains("## Start") && now.contains("## End"), "{now}");
    // Both were one step: one undo takes both back.
    s.undo(steps(1)).await.unwrap();
    assert_eq!(s.session().unwrap().project().storyboard, before);

    let check = |scene: Option<&str>| {
        Parameters(CheckStoryboardArgs {
            scene: scene.map(Into::into),
            format: None,
        })
    };
    let r = s.check_storyboard(check(Some("CTA"))).await.unwrap();
    let t = text(&r);
    assert!(!is_error(&r), "{t}");
    assert!(t.contains("## CTA · 3 s\nThe button."), "{t}");
    assert!(t.contains("Timeline: 1.4s–4s, 2.6s (written 3s)"), "{t}");
    assert!(t.contains("cta-label [text \"Hemen dene\"]"), "{t}");
    assert!(
        r.content.iter().any(|c| c.as_image().is_some()),
        "a frame of the scene"
    );
    let t = text(&s.check_storyboard(check(Some("Opening"))).await.unwrap());
    assert!(
        t.contains("title [text") && !t.contains("cta-label"),
        "the layers of its range only: {t}"
    );
    let r = s.check_storyboard(check(Some("Middle"))).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("scenes: Opening, CTA"),
        "{}",
        text(&r)
    );

    // One undo step each: the rename and the text go back together.
    s.undo(steps(1)).await.unwrap();
    let p = motioon_model::Loaded::open(&dir).unwrap().project;
    assert!(p.storyboard.contains("## Hook"));
    assert_eq!(p.main_composition().unwrap().scenes[0].name, "Hook");
}

/// Opens a server on a project made in a new workspace, with a text layer bound to the brand.
fn workspace_server() -> (MotioonServer, PathBuf, PathBuf) {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("motioon-mcp-ws-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let info = motioon_model::workspace::WorkspaceInfo {
        name: "Acme".into(),
        ..Default::default()
    };
    let ws = motioon_model::workspace::create(&root.join("Acme"), info).unwrap();
    let project =
        motioon_model::workspace::create_project(&ws, "Launch", &["9x16".into()], 6.0, "").unwrap();
    (MotioonServer::open(project.clone()).unwrap(), ws, project)
}

#[tokio::test]
async fn an_agent_sets_a_workspace_design_system_that_projects_follow() {
    let (s, ws, project) = workspace_server();
    let r = s.get_workspace().await.unwrap();
    assert!(text(&r).contains("Workspace \"Acme\""), "{}", text(&r));
    assert!(text(&r).contains("launch (open"), "{}", text(&r));
    assert!(text(&r).contains("Design system: empty"), "{}", text(&r));
    assert!(text(&s.get_overview().await.unwrap()).starts_with("Workspace: Acme (1 project(s)"));

    let set = |colors: Value, remove: Value| {
        Parameters(
            serde_json::from_value::<SetDesignSystemArgs>(
                json!({"colors": colors, "remove": remove}),
            )
            .unwrap(),
        )
    };
    let r = s.set_design_system(set(json!([{"id": "primary", "name": "Acme red", "value": "#e4002b"}, {"id": "ink", "value": "#111111"}]), json!([]))).await.unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("1 project(s)"),
        "{}",
        text(&r)
    );
    assert!(
        text(&r).contains("brand.primary \"Acme red\" = #e4002b (workspace)"),
        "{}",
        text(&r)
    );
    assert!(
        std::fs::read_to_string(ws.join("workspace.json"))
            .unwrap()
            .contains("#e4002b")
    );

    // A layer bound to the brand renders with the workspace's color.
    let r = s
        .apply_ops(ops(json!([{"op": "add_layer", "layer": {"id": "card", "kind": "shape", "shape": {"type": "rect", "size": [400, 400]}, "fill": {"var": "brand.primary"}}}])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let r = s.get_design_system().await.unwrap();
    assert!(text(&r).contains("used by main/card"), "{}", text(&r));

    // The project's own value overrides the workspace's, and says so.
    let r = s.apply_ops(ops(json!([{"op": "set_brand", "brand": {"colors": [{"id": "primary", "value": "#00ff00"}]}}]))).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let r = s.get_brand_kit().await.unwrap();
    assert!(
        text(&r).contains("#00ff00 (this project's override of the workspace's)"),
        "{}",
        text(&r)
    );

    // Refusals say what to do and change nothing.
    let r = s
        .set_design_system(set(json!([]), json!(["accent"])))
        .await
        .unwrap();
    assert!(
        is_error(&r)
            && text(&r).contains("there are: primary, ink")
            && text(&r).contains("Nothing was changed"),
        "{}",
        text(&r)
    );
    let r = s
        .set_design_system(set(json!([{"id": "x", "value": "red"}]), json!([])))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("not \"#rrggbb\""),
        "{}",
        text(&r)
    );

    // Undo goes back through the workspace's change too.
    s.undo(steps(1)).await.unwrap();
    s.undo(steps(1)).await.unwrap();
    s.undo(steps(1)).await.unwrap();
    assert!(
        !std::fs::read_to_string(ws.join("workspace.json"))
            .unwrap()
            .contains("#e4002b")
    );
    let _ = project;
}

#[tokio::test]
async fn guidelines_info_and_new_projects_go_into_the_workspace() {
    let (s, ws, _) = workspace_server();
    let r = s.get_guidelines().await.unwrap();
    assert!(text(&r).contains("no guidelines yet"), "{}", text(&r));
    let r = s
        .write_guidelines(Parameters(WriteGuidelinesArgs {
            text: "# Voice\nShort, warm, no jargon.\n".into(),
        }))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(text(&s.get_guidelines().await.unwrap()).contains("no jargon"));
    assert!(
        std::fs::read_to_string(ws.join("guidelines.md"))
            .unwrap()
            .contains("no jargon")
    );

    let info = serde_json::from_value::<SetWorkspaceInfoArgs>(
        json!({"about": "Coffee for night owls", "platforms": ["TikTok"]}),
    )
    .unwrap();
    let r = s.set_workspace_info(Parameters(info)).await.unwrap();
    assert!(
        text(&r).contains("About: Coffee for night owls") && text(&r).contains("Platforms: TikTok"),
        "{}",
        text(&r)
    );

    let args = |name: &str, formats: Value| {
        Parameters(serde_json::from_value::<CreateProjectArgs>(json!({"name": name, "formats": formats, "seconds": 8, "storyboard": "# Ad\n\n## Hook · 2 s\nA mug.\n"})).unwrap())
    };
    let r = s
        .create_project(args("Night ad", json!(["1x1"])))
        .await
        .unwrap();
    assert!(
        !is_error(&r)
            && text(&r).contains("1 scene(s)")
            && text(&r).contains("It is not the open one"),
        "{}",
        text(&r)
    );
    let made = ws.join("projects/night-ad.motioon");
    assert!(made.join("storyboard.md").is_file());
    assert_eq!(
        motioon_model::Loaded::open(&made).unwrap().project.formats[0].width,
        1080
    );
    let r = s
        .create_project(args("Night ad", json!(["1x1"])))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("already a project"),
        "{}",
        text(&r)
    );
    let r = s
        .create_project(args("Other", json!(["21x9"])))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("Options: 9x16, 4x5, 1x1, 16x9, 4x3"),
        "{}",
        text(&r)
    );
    assert!(text(&s.get_workspace().await.unwrap()).contains("night-ad"));
}

#[tokio::test]
async fn a_project_outside_a_workspace_says_so() {
    let (s, _) = server();
    assert!(text(&s.get_workspace().await.unwrap()).contains("not in a workspace"));
    let r = s
        .write_guidelines(Parameters(WriteGuidelinesArgs { text: "x".into() }))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("not in a workspace"),
        "{}",
        text(&r)
    );
    assert!(!text(&s.get_overview().await.unwrap()).starts_with("Workspace:"));
}

#[tokio::test]
async fn the_overview_names_the_scene_the_editor_is_at() {
    let (s, _dir) = server();
    let board = "# Teaser\n\n## Hook · 1 s\nThe card.\n\n## CTA · 3 s\nThe button.\n";
    s.write_storyboard(Parameters(WriteStoryboardArgs { text: board.into() }))
        .await
        .unwrap();
    s.apply_ops(ops(json!([
        {"op": "set_scene", "name": "Hook", "start": "0s"},
        {"op": "set_scene", "name": "CTA", "start": "1s"}
    ])))
    .await
    .unwrap();
    let at = |ms: i64| {
        s.session
            .lock()
            .unwrap()
            .set_editor_view(motioon_model::EditorView {
                selected: vec![],
                playhead: Time::from_millis(ms),
                format: Some("1x1".into()),
                comp: None,
                jobs: vec![],
            });
    };
    at(2500);
    let overview = text(&s.get_overview().await.unwrap());
    assert!(overview.contains("scene: \"CTA\" (1s–4s"), "{overview}");
    at(400);
    assert!(text(&s.get_overview().await.unwrap()).contains("scene: \"Hook\""));
}

#[tokio::test]
async fn a_font_of_one_project_is_shared_and_brought_into_another_by_its_family() {
    let (s, ws, project) = workspace_server();
    let figtree = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/assets/fonts/figtree-400.ttf");
    let asset = motioon_media::import_file(&project, &figtree, &[]).unwrap();
    assert_eq!(asset.kind, motioon_model::AssetKind::Font);
    assert_eq!(asset.name, "Figtree");
    commit(
        &mut s.session().unwrap(),
        "import",
        vec![Command::AddAsset {
            asset: Box::new(asset.clone()),
        }],
    )
    .unwrap();
    let add = Parameters(
        serde_json::from_value::<AddWorkspaceMediaArgs>(json!({"source": asset.id.0})).unwrap(),
    );
    let r = s.add_workspace_media(add).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let list = Parameters(ListWorkspaceMediaArgs {
        query: Some("figtree".into()),
        kind: None,
    });
    let r = s.list_workspace_media(list).await.unwrap();
    assert!(text(&r).contains("figtree-400.ttf (Font"), "{}", text(&r));

    let other = motioon_model::workspace::create_project(&ws, "Other", &[], 5.0, "").unwrap();
    let s2 = MotioonServer::open(other.clone()).unwrap();
    let use_it = Parameters(
        serde_json::from_value::<UseWorkspaceMediaArgs>(
            json!({"file": "figtree-400.ttf", "add_layer": true}),
        )
        .unwrap(),
    );
    let r = s2.use_workspace_media(use_it).await.unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("the family \"Figtree\""),
        "{}",
        text(&r)
    );
    let p = motioon_model::Loaded::open(&other).unwrap().project;
    let font = &p.assets[0];
    assert_eq!(
        (font.kind, font.name.as_str()),
        (motioon_model::AssetKind::Font, "Figtree")
    );
    assert!(font.path.starts_with("assets/fonts/"), "{}", font.path);
    assert!(other.join(&font.path).is_file());
    assert!(
        p.main_composition().unwrap().layers.is_empty(),
        "a font has no layer"
    );
}

#[tokio::test]
async fn a_font_family_of_the_project_is_shared_with_the_workspace_in_one_call() {
    let (s, _ws, project) = workspace_server();
    let fonts = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/assets/fonts");
    let commands = ["figtree-400.ttf", "figtree-600.ttf", "figtree-800.ttf"]
        .iter()
        .map(|f| Command::AddAsset {
            asset: Box::new(motioon_media::import_file(&project, &fonts.join(f), &[]).unwrap()),
        })
        .collect();
    commit(&mut s.session().unwrap(), "import", commands).unwrap();
    let share = || {
        Parameters(
            serde_json::from_value::<AddWorkspaceFontArgs>(
                json!({"family": "figtree", "tags": ["brand"]}),
            )
            .unwrap(),
        )
    };
    let r = s.add_workspace_font(share()).await.unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("3 file(s)"),
        "{}",
        text(&r)
    );
    let media = s
        .session()
        .unwrap()
        .workspace()
        .unwrap()
        .workspace()
        .media
        .clone();
    assert_eq!(media.len(), 3);
    assert!(
        media[0].tags.contains(&"brand".to_string()),
        "{:?}",
        media[0].tags
    );
    // Asked again: already there, not a second copy and not a failure.
    let r = s.add_workspace_font(share()).await.unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("already in the workspace's media"),
        "{}",
        text(&r)
    );
    assert_eq!(
        s.session()
            .unwrap()
            .workspace()
            .unwrap()
            .workspace()
            .media
            .len(),
        3
    );
    let empty =
        Parameters(serde_json::from_value::<AddWorkspaceFontArgs>(json!({"family": " "})).unwrap());
    let r = s.add_workspace_font(empty).await.unwrap();
    assert!(
        is_error(&r)
            && text(&r).contains("`family` is empty")
            && text(&r).contains("Nothing was changed"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn a_shared_brand_font_missing_from_a_project_is_said_and_brought_in_whole() {
    let (s, ws, project) = workspace_server();
    let fonts = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/assets/fonts");
    let commands = ["figtree-400.ttf", "figtree-600.ttf", "figtree-800.ttf"]
        .iter()
        .map(|f| Command::AddAsset {
            asset: Box::new(motioon_media::import_file(&project, &fonts.join(f), &[]).unwrap()),
        })
        .collect();
    commit(&mut s.session().unwrap(), "import", commands).unwrap();
    let share = Parameters(
        serde_json::from_value::<AddWorkspaceFontArgs>(json!({"family": "Figtree"})).unwrap(),
    );
    assert!(!is_error(&s.add_workspace_font(share).await.unwrap()));
    let set = Parameters(
        serde_json::from_value::<SetDesignSystemArgs>(
            json!({"fonts": [{"id": "heading", "family": "Figtree", "weight": 800}]}),
        )
        .unwrap(),
    );
    let r = s.set_design_system(set).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));

    let other = motioon_model::workspace::create_project(&ws, "Other", &[], 5.0, "").unwrap();
    let s2 = MotioonServer::open(other.clone()).unwrap();
    let overview = text(&s2.get_overview().await.unwrap());
    assert!(
        overview.contains("The type role 'heading' uses Figtree")
            && overview.contains("use_workspace_font"),
        "{overview}"
    );
    let fonts = text(
        &s2.list_fonts(Parameters(ListFontsArgs {
            query: Some("zzz".into()),
        }))
        .await
        .unwrap(),
    );
    assert!(fonts.contains("heading: Figtree 800"), "{fonts}");

    let bring = || {
        Parameters(
            serde_json::from_value::<UseWorkspaceFontArgs>(json!({"family": "figtree"})).unwrap(),
        )
    };
    let r = s2.use_workspace_font(bring()).await.unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("3 font asset(s)"),
        "{}",
        text(&r)
    );
    let p = motioon_model::Loaded::open(&other).unwrap().project;
    assert_eq!(p.assets.len(), 3);
    assert!(
        p.assets
            .iter()
            .all(|a| a.kind == motioon_model::AssetKind::Font && a.name == "Figtree")
    );
    assert!(!text(&s2.get_overview().await.unwrap()).contains("The type role"));
    let r = s2.use_workspace_font(bring()).await.unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("already has every file"),
        "{}",
        text(&r)
    );

    let missing = Parameters(
        serde_json::from_value::<UseWorkspaceFontArgs>(json!({"family": "Poppins"})).unwrap(),
    );
    let r = s2.use_workspace_font(missing).await.unwrap();
    assert!(
        is_error(&r)
            && text(&r).contains("no font \"Poppins\"")
            && text(&r).contains("its font families are Figtree")
            && text(&r).contains("Nothing was changed"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn a_file_named_like_a_font_that_is_not_one_is_not_shared() {
    let (s, _ws, project) = workspace_server();
    let fake = project.join("not-a-font.ttf");
    std::fs::write(&fake, b"hello, this is text").unwrap();
    let add = Parameters(
        serde_json::from_value::<AddWorkspaceMediaArgs>(
            json!({"source": fake.display().to_string()}),
        )
        .unwrap(),
    );
    let r = s.add_workspace_media(add).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("not a supported image, video, audio or font file"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn workspace_media_is_shared_found_by_asking_and_brought_into_a_project() {
    let (s, ws, project) = workspace_server();
    // A picture in this project, shared with the workspace.
    let poster = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/assets/poster.png");
    let asset = motioon_media::import_file(&project, &poster, &[]).unwrap();
    commit(
        &mut s.session().unwrap(),
        "import",
        vec![Command::AddAsset {
            asset: Box::new(asset.clone()),
        }],
    )
    .unwrap();
    let add = |source: &str| {
        Parameters(serde_json::from_value::<AddWorkspaceMediaArgs>(json!({"source": source, "description": "The cold brew poster", "tags": ["product", "poster"]})).unwrap())
    };
    let r = s.add_workspace_media(add(&asset.id.0)).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(ws.join("media/poster.png").is_file());

    let list = |q: Option<&str>| {
        Parameters(ListWorkspaceMediaArgs {
            query: q.map(str::to_string),
            kind: None,
        })
    };
    let r = s
        .list_workspace_media(list(Some("cold poster")))
        .await
        .unwrap();
    // The description given wins; the app's tags join the given ones.
    assert!(
        text(&r).contains("poster.png (Image, 270×480): The cold brew poster [product, poster"),
        "{}",
        text(&r)
    );
    let r = s.list_workspace_media(list(Some("logo"))).await.unwrap();
    assert!(
        text(&r).contains("Nothing in the workspace's 1 media file(s) matches"),
        "{}",
        text(&r)
    );
    // `kind` reads as list_assets reads it: "images" is images, an unknown one is refused.
    let of_kind = |k: &str| {
        Parameters(ListWorkspaceMediaArgs {
            query: None,
            kind: Some(k.into()),
        })
    };
    let r = s.list_workspace_media(of_kind("Images")).await.unwrap();
    assert!(text(&r).contains("poster.png"), "{}", text(&r));
    let r = s.list_workspace_media(of_kind("sound")).await.unwrap();
    assert!(!text(&r).contains("poster.png"), "{}", text(&r));
    let r = s.list_workspace_media(of_kind("pictures")).await.unwrap();
    assert!(
        is_error(&r)
            && text(&r).contains("list_workspace_media: unknown kind 'pictures'. Options: image"),
        "{}",
        text(&r)
    );

    let describe = Parameters(
        serde_json::from_value::<DescribeWorkspaceMediaArgs>(
            json!({"file": "poster.png", "tags": ["logo", "dark"]}),
        )
        .unwrap(),
    );
    assert!(!is_error(
        &s.describe_workspace_media(describe).await.unwrap()
    ));
    assert!(
        text(
            &s.list_workspace_media(list(Some("dark logo")))
                .await
                .unwrap()
        )
        .contains("poster.png")
    );
    let wrong = Parameters(
        serde_json::from_value::<DescribeWorkspaceMediaArgs>(json!({"file": "nope.png"})).unwrap(),
    );
    let r = s.describe_workspace_media(wrong).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("there are: poster.png"),
        "{}",
        text(&r)
    );

    // Another project of the workspace brings it in.
    let other = motioon_model::workspace::create_project(&ws, "Other", &[], 5.0, "").unwrap();
    let s2 = MotioonServer::open(other.clone()).unwrap();
    let use_it = Parameters(
        serde_json::from_value::<UseWorkspaceMediaArgs>(
            json!({"file": "poster.png", "add_layer": true}),
        )
        .unwrap(),
    );
    let r = s2.use_workspace_media(use_it).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let p = motioon_model::Loaded::open(&other).unwrap().project;
    assert_eq!(p.assets.len(), 1);
    assert!(
        other.join(&p.assets[0].path).is_file(),
        "copied into the bundle"
    );
    assert_eq!(p.main_composition().unwrap().layers.len(), 1);

    // Taken out of the workspace, it is gone from its media; the project keeps its copy.
    let remove = |file: &str| Parameters(RemoveWorkspaceMediaArgs { file: file.into() });
    let r = s
        .remove_workspace_media(remove("poster.png"))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(!text(&s.list_workspace_media(list(None)).await.unwrap()).contains("poster.png"));
    assert!(!ws.join("media/poster.png").exists());
    assert!(
        other.join(&p.assets[0].path).is_file(),
        "the project keeps its copy"
    );
    let r = s
        .remove_workspace_media(remove("poster.png"))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("Nothing was changed"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn shared_media_added_without_a_description_says_what_the_app_saw_until_corrected() {
    let (s, _ws, project) = workspace_server();
    let poster = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/assets/poster.png");
    let source = project.parent().unwrap().join("poster.png");
    std::fs::copy(&poster, &source).unwrap();
    let add = Parameters(
        serde_json::from_value::<AddWorkspaceMediaArgs>(
            json!({"source": source.display().to_string()}),
        )
        .unwrap(),
    );
    let r = s.add_workspace_media(add).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(
        text(&r).contains("The app sees:"),
        "the reply shows the guess to correct: {}",
        text(&r)
    );
    let item = s.session().unwrap().workspace().unwrap().workspace().media[0].clone();
    assert!(
        item.auto_described && !item.description.is_empty(),
        "{item:?}"
    );

    let list = || {
        Parameters(ListWorkspaceMediaArgs {
            query: None,
            kind: None,
        })
    };
    assert!(
        text(&s.list_workspace_media(list()).await.unwrap())
            .contains("poster.png (Image, 270×480): seen by the app: ")
    );

    let describe = Parameters(
        serde_json::from_value::<DescribeWorkspaceMediaArgs>(
            json!({"file": "poster.png", "description": "The cold brew poster"}),
        )
        .unwrap(),
    );
    assert!(!is_error(
        &s.describe_workspace_media(describe).await.unwrap()
    ));
    let listed = text(&s.list_workspace_media(list()).await.unwrap());
    assert!(
        listed.contains(": The cold brew poster") && !listed.contains("seen by the app"),
        "{listed}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_overview_says_which_tokens_changed_since_the_last_export() {
    let (s, _ws, project) = workspace_server();
    let set = |colors: Value| {
        Parameters(
            serde_json::from_value::<SetDesignSystemArgs>(json!({"colors": colors})).unwrap(),
        )
    };
    assert!(!is_error(
        &s.set_design_system(set(json!([{"id": "primary", "value": "#e4002b"}])))
            .await
            .unwrap()
    ));
    let export = Parameters(
        serde_json::from_value::<ExportVideoArgs>(json!({"scale": 0.25, "fps": "2"})).unwrap(),
    );
    let r = s.export_video(export).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let history = motioon_model::exports::history(&project).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(
        history[0].tokens.colors[0].id, "primary",
        "the snapshot holds the workspace's colors"
    );
    assert!(
        !text(&s.get_overview().await.unwrap()).contains("since the last export"),
        "nothing changed yet"
    );

    assert!(!is_error(
        &s.set_design_system(set(json!([{"id": "primary", "value": "#0f766e"}])))
            .await
            .unwrap()
    ));
    let overview = text(&s.get_overview().await.unwrap());
    assert!(
        overview.contains("The design system changed since the last export")
            && overview.contains("brand.primary: #e4002b"),
        "{overview}"
    );
}

#[tokio::test]
async fn a_scene_of_the_timeline_becomes_a_workspace_component() {
    let (s, _ws, _) = workspace_server();
    let board = "# Teaser\n\n## Hook · 1 s\nThe card.\n\n## CTA · 2 s\nThe button.\n";
    s.write_storyboard(Parameters(WriteStoryboardArgs { text: board.into() }))
        .await
        .unwrap();
    let r = s
        .apply_ops(ops(json!([
            {"op": "add_layer", "layer": {"id": "card", "kind": "null"}},
            {"op": "set_scene", "name": "Hook", "start": "0s"},
            {"op": "set_scene", "name": "CTA", "start": "1s"}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let save = |scene: &str| {
        Parameters(
            serde_json::from_value::<SaveSceneComponentArgs>(
                json!({"id": "intro", "scene": scene}),
            )
            .unwrap(),
        )
    };
    let r = s.save_scene_component(save("Outro")).await.unwrap();
    assert!(
        is_error(&r)
            && text(&r).contains("Options: Hook, CTA")
            && text(&r).contains("Nothing was changed"),
        "{}",
        text(&r)
    );
    let r = s.save_scene_component(save("Hook")).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let saved = s
        .session()
        .unwrap()
        .workspace()
        .unwrap()
        .workspace()
        .components
        .iter()
        .find(|c| c.id == "intro")
        .cloned()
        .expect("saved");
    assert_eq!(saved.name, "Hook");
    let doc: Value = serde_json::from_str(&saved.doc).unwrap();
    let main = doc["main"].clone();
    let comp = doc["compositions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == main)
        .unwrap();
    assert_eq!(comp["duration"], "1s", "the scene's range only: {comp}");
    assert!(text(&s.list_components().await.unwrap()).contains("intro"));
    // Saved once; a second time without update says how to replace it.
    let r = s.save_scene_component(save("Hook")).await.unwrap();
    assert!(is_error(&r) && text(&r).contains("update"), "{}", text(&r));
}

#[tokio::test]
async fn updating_a_fork_keeps_its_changes_or_says_why_it_could_not() {
    let (s, _ws, _) = workspace_server();
    let fork = |update: bool, discard_changes: bool| {
        Parameters(ForkFromLibraryArgs {
            id: "how-to".into(),
            update,
            discard_changes,
        })
    };
    assert!(!is_error(
        &s.fork_from_library(fork(false, false)).await.unwrap()
    ));
    // The workspace changes its copy.
    let original = motioon_model::library::item("how-to").unwrap().text;
    let changed = format!("{original}\nAlways end on the logo.\n");
    let write = Parameters(
        serde_json::from_value::<WriteSkillArgs>(json!({"id": "how-to", "text": changed})).unwrap(),
    );
    assert!(!is_error(&s.write_skill(write).await.unwrap()));
    let skill = |s: &MotioonServer| {
        s.session()
            .unwrap()
            .workspace()
            .unwrap()
            .workspace()
            .skills
            .iter()
            .find(|k| k.id == "how-to")
            .unwrap()
            .clone()
    };
    let tag = skill(&s).forked_from.clone().unwrap();

    // Already at the library's version: its changes stay, nothing is done.
    let r = s.fork_from_library(fork(true, false)).await.unwrap();
    assert!(
        is_error(&r)
            && text(&r).contains("nothing to update")
            && text(&r).contains("discard_changes"),
        "{}",
        text(&r)
    );
    assert!(skill(&s).text.ends_with("Always end on the logo.\n"));

    // Asked to, it goes back to the library's version.
    let r = s.fork_from_library(fork(true, true)).await.unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("dropped as asked"),
        "{}",
        text(&r)
    );
    assert_eq!(skill(&s).text, original);
    assert_eq!(skill(&s).forked_from.as_deref(), Some(tag.as_str()));
}

#[tokio::test]
async fn a_fork_of_an_older_version_takes_the_new_one_and_keeps_its_rule() {
    let (s, ws, _) = workspace_server();
    // Forked at how-to@1 (before it had a generator), then a rule added by the workspace.
    let old = motioon_model::library::text_at("how-to@1").expect("version 1 is kept");
    let skill = motioon_model::workspace::Skill {
        id: "how-to".into(),
        forked_from: Some("how-to@1".into()),
        text: format!("{old}\nAlways end on the owl logo.\n"),
        generator: String::new(),
    };
    s.session()
        .unwrap()
        .execute_workspace(
            "fork",
            vec![motioon_model::workspace::WorkspaceCommand::SetSkills {
                skills: vec![skill],
            }],
        )
        .unwrap();
    let r = s
        .fork_from_library(Parameters(ForkFromLibraryArgs {
            id: "how-to".into(),
            update: true,
            discard_changes: false,
        }))
        .await
        .unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("keeping the workspace's own changes"),
        "{}",
        text(&r)
    );
    let now = s.session().unwrap().workspace().unwrap().workspace().skills[0].clone();
    assert_eq!(now.forked_from.as_deref(), Some("how-to@2"));
    assert!(
        now.text.contains("Always end on the owl logo.") && now.text.contains("skill's generator"),
        "{}",
        now.text
    );
    assert!(
        now.generator.contains("params.steps") && ws.join("skills/how-to/generator.js").is_file(),
        "the new version's generator arrives"
    );
}

#[tokio::test]
async fn a_skills_generator_is_found_run_and_written() {
    let (s, ws, _) = workspace_server();
    let fork = Parameters(ForkFromLibraryArgs {
        id: "how-to".into(),
        update: false,
        discard_changes: false,
    });
    assert!(!is_error(&s.fork_from_library(fork).await.unwrap()));
    assert!(
        ws.join("skills/how-to/generator.js").is_file(),
        "forked with its generator"
    );
    assert!(
        text(&s.list_skills().await.unwrap())
            .contains("Carries a generator (use_generator \"skill:how-to\")")
    );
    let read = text(
        &s.get_skill(Parameters(GetSkillArgs {
            id: "how-to".into(),
        }))
        .await
        .unwrap(),
    );
    assert!(
        read.contains("\"id\": \"skill:how-to\"")
            && read.contains("it reads params: steps, id, seconds, recap, start"),
        "{read}"
    );
    assert!(text(&s.list_generators().await.unwrap()).contains("skill:how-to"));

    let run = |params: Value| {
        Parameters(
            serde_json::from_value::<UseGeneratorArgs>(
                json!({"id": "skill:how-to", "save_as": "steps", "params": params}),
            )
            .unwrap(),
        )
    };
    let r = s.use_generator(run(json!({}))).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("params.steps"),
        "{}",
        text(&r)
    );
    let r = s
        .use_generator(run(json!({"steps": ["Open Settings", "Turn on sync"]})))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let main = s
        .session()
        .unwrap()
        .project()
        .main_composition()
        .unwrap()
        .clone();
    let names: Vec<&str> = main.layers.iter().map(|l| l.name.as_str()).collect();
    for want in [
        "Step 1 number",
        "Step 1",
        "Step 2 number",
        "Step 2",
        "Recap",
    ] {
        assert!(names.contains(&want), "{names:?}");
    }
    assert!(
        main.layers.iter().any(|l| l.id.0 == "steps-recap"),
        "the saved id is the layers' prefix"
    );

    // Read and written back as it came, the tool's note stays out of SKILL.md.
    let back = Parameters(
        serde_json::from_value::<WriteSkillArgs>(json!({"id": "how-to", "text": read})).unwrap(),
    );
    assert!(!is_error(&s.write_skill(back).await.unwrap()));
    assert!(
        !std::fs::read_to_string(ws.join("skills/how-to/SKILL.md"))
            .unwrap()
            .contains("This skill carries a generator")
    );

    // Written without one, it is gone; a skill without one has no "skill:" generator.
    let write = Parameters(serde_json::from_value::<WriteSkillArgs>(json!({"id": "how-to", "text": "---\nname: how-to\ndescription: Steps.\n---\n", "generator": ""})).unwrap());
    assert!(!is_error(&s.write_skill(write).await.unwrap()));
    assert!(!ws.join("skills/how-to/generator.js").exists());
    let r = s
        .use_generator(Parameters(
            serde_json::from_value::<UseGeneratorArgs>(
                json!({"id": "skill:how-to", "save_as": "again", "params": {"steps": ["a"]}}),
            )
            .unwrap(),
        ))
        .await
        .unwrap();
    assert!(is_error(&r), "{}", text(&r));
}

#[tokio::test]
async fn the_design_system_holds_motion_and_sound() {
    let (s, _ws, _) = workspace_server();
    let set = |v: Value| Parameters(serde_json::from_value::<SetDesignSystemArgs>(v).unwrap());
    let r = s.set_design_system(set(json!({"motion": {"easing": "easeOutBack", "enter": 0.4, "text_animation": "rise_by_word"}, "sound": {"pop": "pop-soft", "loudness": -14}}))).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let r = s.get_design_system().await.unwrap();
    assert!(
        text(&r).contains("- easing: easeOutBack")
            && text(&r).contains("- text animation: rise_by_word")
            && text(&r).contains("- loudness: -14 LUFS"),
        "{}",
        text(&r)
    );
    // Only the fields given change.
    s.set_design_system(set(json!({"motion": {"exit": 0.2}})))
        .await
        .unwrap();
    assert!(text(&s.get_design_system().await.unwrap()).contains("- easing: easeOutBack"));
    let r = s
        .set_design_system(set(json!({"motion": {"easing": "wobbly"}})))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("Options: ") && text(&r).contains("Nothing was changed"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn the_brand_board_shows_the_design_system_in_one_frame() {
    let (s, _ws, _) = workspace_server();
    let set = Parameters(serde_json::from_value::<SetDesignSystemArgs>(json!({
        "colors": [{"id": "background", "value": "#f4efe6"}, {"id": "primary", "value": "#ff5a36"}, {"id": "ink", "value": "#16130f"}],
        "fonts": [{"id": "heading", "family": "Helvetica Neue", "weight": 700}, {"id": "body", "family": "Helvetica Neue"}],
        "motion": {"easing": "easeOutBack", "enter": 0.4}
    }))
    .unwrap());
    s.set_design_system(set).await.unwrap();
    let r = s.render_brand_board().await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(
        text(&r).contains("3 color(s), 2 type role(s)"),
        "{}",
        text(&r)
    );
    let img = r
        .content
        .iter()
        .find_map(|c| c.as_image())
        .expect("a frame");
    if let Some(out) = std::env::var_os("MOTIOON_BOARD_OUT") {
        use base64::Engine as _;
        std::fs::write(
            out,
            base64::engine::general_purpose::STANDARD
                .decode(&img.data)
                .unwrap(),
        )
        .unwrap();
    }
}

#[tokio::test]
async fn check_layout_names_a_title_inside_the_logos_clear_space() {
    let (s, _ws, project) = workspace_server();
    let poster = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/assets/poster.png");
    let asset = motioon_media::import_file(&project, &poster, &[]).unwrap();
    commit(
        &mut s.session().unwrap(),
        "import",
        vec![Command::AddAsset {
            asset: Box::new(asset.clone()),
        }],
    )
    .unwrap();
    let set = |v: Value| Parameters(serde_json::from_value::<SetLogoArgs>(v).unwrap());
    let r = s
        .set_logo(set(json!({"file": asset.id.0, "clear_space": 0.5})))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    // The logo at the top, a title right under it (inside half the logo's height).
    let r = s
        .apply_ops(ops(json!([
            {"op": "add_layer", "layer": {"id": "brand-logo", "kind": "image", "asset": asset.id.0,
             "transform": {"position": [540, 400]}}},
            {"op": "add_layer", "layer": {"id": "headline", "kind": "text", "text": "Big news",
             "size": 80, "transform": {"position": [540, 700]}}}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let r = s
        .check_layout(Parameters(serde_json::from_value(json!({})).unwrap()))
        .await
        .unwrap();
    assert!(
        text(&r).contains("headline is inside the logo's clear space")
            && text(&r).contains("brand-logo"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn the_logo_is_set_from_an_asset_or_the_media_and_shown_on_the_brand_board() {
    let (s, ws, project) = workspace_server();
    let poster = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/assets/poster.png");
    let asset = motioon_media::import_file(&project, &poster, &[]).unwrap();
    commit(
        &mut s.session().unwrap(),
        "import",
        vec![Command::AddAsset {
            asset: Box::new(asset.clone()),
        }],
    )
    .unwrap();
    let set = |v: Value| Parameters(serde_json::from_value::<SetLogoArgs>(v).unwrap());

    // An asset of the project goes into the shared media and becomes the logo, in one step.
    let r = s.set_logo(set(json!({"file": asset.id.0}))).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(
        text(&r).contains("on light backgrounds \"poster.png\"")
            && text(&r).contains("Added to the workspace's media: poster.png"),
        "{}",
        text(&r)
    );
    let w = motioon_model::workspace::Workspace::load(&ws).unwrap();
    assert_eq!(w.logo.file, "poster.png");
    assert_eq!(w.media.len(), 1);
    assert_eq!(w.media[0].tags, vec!["logo".to_string()]);

    // A file already in the media is used as it is.
    let r = s
        .set_logo(set(json!({"on_dark": "poster.png"})))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let w = motioon_model::workspace::Workspace::load(&ws).unwrap();
    assert_eq!((w.logo.on_dark.as_str(), w.media.len()), ("poster.png", 1));
    assert!(
        text(&s.get_design_system().await.unwrap()).contains("on dark backgrounds: poster.png")
    );
    let r = s.render_brand_board().await.unwrap();
    assert!(
        text(&r).contains("light card") && text(&r).contains("dark card"),
        "{}",
        text(&r)
    );
    if let Some(out) = std::env::var_os("MOTIOON_LOGO_BOARD_OUT") {
        use base64::Engine as _;
        let img = r
            .content
            .iter()
            .find_map(|c| c.as_image())
            .expect("a frame");
        std::fs::write(
            out,
            base64::engine::general_purpose::STANDARD
                .decode(&img.data)
                .unwrap(),
        )
        .unwrap();
    }

    // Something that is not there says what is.
    let r = s.set_logo(set(json!({"file": "nope.png"}))).await.unwrap();
    assert!(
        is_error(&r)
            && text(&r).contains("Options: images in the workspace's media: poster.png")
            && text(&r).contains("Nothing was changed"),
        "{}",
        text(&r)
    );
    let r = s.set_logo(set(json!({}))).await.unwrap();
    assert!(is_error(&r) && text(&r).contains("on_dark"), "{}", text(&r));

    // A clear space around it: kept, shown, and refused when it is not a share of the height.
    let r = s.set_logo(set(json!({"clear_space": 0.25}))).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(
        motioon_model::workspace::Workspace::load(&ws)
            .unwrap()
            .logo
            .clear_space,
        Some(0.25)
    );
    assert!(text(&s.get_design_system().await.unwrap()).contains("clear space: 0.25"));
    let r = s.set_logo(set(json!({"clear_space": 5}))).await.unwrap();
    assert!(is_error(&r) && text(&r).contains("0 to 2"), "{}", text(&r));

    // "" removes one.
    assert!(!is_error(
        &s.set_logo(set(json!({"on_dark": ""}))).await.unwrap()
    ));
    assert_eq!(
        motioon_model::workspace::Workspace::load(&ws)
            .unwrap()
            .logo
            .on_dark,
        ""
    );
}

#[tokio::test]
async fn a_component_is_looked_at_without_putting_it_in_a_project() {
    let (s, _ws, project) = workspace_server();
    s.fork_from_library(Parameters(ForkFromLibraryArgs {
        id: "lower-third".into(),
        update: false,
        discard_changes: false,
    }))
    .await
    .unwrap();
    let look = |id: &str, at: Option<&str>, format: Option<&str>| {
        Parameters(RenderComponentArgs {
            id: id.into(),
            at: at.map(|t| Moments::One(t.to_string())),
            format: format.map(str::to_string),
        })
    };
    let r = s
        .render_component(look("lower-third", None, None))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(r.content.iter().any(|c| c.as_image().is_some()), "no frame");
    assert!(
        text(&r).contains("Component 'lower-third' at") && text(&r).contains("its formats:"),
        "{}",
        text(&r)
    );
    let r = s
        .render_component(look("lower-third", Some("1s"), None))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    // Several moments in one image, labelled as a contact sheet's frames.
    let r = s
        .render_component(Parameters(
            serde_json::from_value::<RenderComponentArgs>(
                json!({"id": "lower-third", "at": ["0.2s", "0.6s", "1.6s"]}),
            )
            .unwrap(),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(
        text(&r).contains("3 frames side by side")
            && text(&r).contains("#1 t=0.2s, #2 t=0.6s, #3 t=1.6s"),
        "{}",
        text(&r)
    );
    // A wrong id or format says what there is; the project is untouched.
    let r = s
        .render_component(look("end-card", None, None))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("Options: lower-third"),
        "{}",
        text(&r)
    );
    let r = s
        .render_component(look("lower-third", None, Some("4x5")))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("Options:"),
        "{}",
        text(&r)
    );
    assert!(
        motioon_model::Loaded::open(&project)
            .unwrap()
            .project
            .compositions
            .iter()
            .all(|c| c.component.is_none()),
        "it put the component in the project"
    );
}

#[tokio::test]
async fn components_and_skills_are_forked_from_the_library_used_and_written() {
    let (s, ws, _) = workspace_server();
    let r = s
        .list_library(Parameters(ListLibraryArgs {
            kind: Some("Components".into()),
        }))
        .await
        .unwrap();
    assert!(
        text(&r).contains("lower-third@1 (component)")
            && text(&r).contains("not forked")
            && !text(&r).contains("(skill)"),
        "{}",
        text(&r)
    );
    assert!(text(&s.list_components().await.unwrap()).contains("no components yet"));

    let fork = |id: &str, update: bool| {
        Parameters(ForkFromLibraryArgs {
            id: id.into(),
            update,
            discard_changes: false,
        })
    };
    let r = s
        .fork_from_library(fork("lower-third", false))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(ws.join("components/lower-third.json").is_file());
    let r = s
        .fork_from_library(fork("lower-third", false))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("update: true"),
        "{}",
        text(&r)
    );
    let r = s
        .fork_from_library(fork("lower-third", true))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("already at lower-third@1"),
        "{}",
        text(&r)
    );
    let r = s.fork_from_library(fork("wedding", false)).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("Options: promo (component)"),
        "{}",
        text(&r)
    );

    let r = s.list_components().await.unwrap();
    assert!(
        text(&r).contains("lower-third \"Lower third\"")
            && text(&r).contains("variables: name, role"),
        "{}",
        text(&r)
    );
    let use_it = |id: &str| {
        Parameters(UseComponentArgs {
            id: id.into(),
            comp: None,
            start: Some("1s".into()),
        })
    };
    let r = s.use_component(use_it("lower-third")).await.unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("set_variable"),
        "{}",
        text(&r)
    );
    assert!(
        s.snapshot()
            .unwrap()
            .0
            .composition(&"lower-third".into())
            .is_some()
    );
    let r = s.use_component(use_it("end-card")).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("Options: lower-third"),
        "{}",
        text(&r)
    );
    // It is live: the overview says so, and a change inside it is refused with what to do.
    assert!(
        text(&s.get_overview().await.unwrap())
            .contains("shows the workspace component 'lower-third' live")
    );
    assert!(
        text(&s.list_components().await.unwrap()).contains("live in this project as lower-third")
    );
    let inner = s
        .snapshot()
        .unwrap()
        .0
        .composition(&"lower-third".into())
        .unwrap()
        .layers[0]
        .id
        .clone();
    let r = s
        .apply_ops(ops(
            json!([{"op": "set_layer_value", "layer": inner.0, "path": "opacity", "value": 0.5}]),
        ))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("detach_component"),
        "{}",
        text(&r)
    );

    // The piece, changed in this project, becomes the workspace's own.
    let save = |comp: &str| {
        Parameters(SaveComponentArgs {
            id: "name-tag".into(),
            comp: comp.into(),
            name: Some("Name tag".into()),
            about: "Who is speaking.".into(),
            update: false,
        })
    };
    let r = s.save_component(save("lower-third")).await.unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("3 variable(s)"),
        "{}",
        text(&r)
    );
    let r = s.list_components().await.unwrap();
    assert!(
        text(&r).contains("made from lower-third in Launch"),
        "{}",
        text(&r)
    );
    let r = s.save_component(save("nope")).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("Options: main"),
        "{}",
        text(&r)
    );

    // Detached, it is changed here; saved back over the component, every live copy follows.
    let detach = |comp: &str| Parameters(DetachComponentArgs { comp: comp.into() });
    assert!(!is_error(
        &s.detach_component(detach("lower-third")).await.unwrap()
    ));
    let r = s.detach_component(detach("lower-third")).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("already this project's own"),
        "{}",
        text(&r)
    );
    let r = s.apply_ops(ops(json!([{"op": "set_comp_value", "comp": "lower-third", "path": "duration", "value": "6s"}]))).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(!is_error(
        &s.use_component(use_it("name-tag")).await.unwrap()
    ));
    let update = Parameters(SaveComponentArgs {
        id: "name-tag".into(),
        comp: "lower-third".into(),
        name: None,
        about: String::new(),
        update: true,
    });
    let r = s.save_component(update).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(
        s.snapshot()
            .unwrap()
            .0
            .composition(&"name-tag".into())
            .unwrap()
            .duration,
        motioon_model::Time::from_secs_f64(6.0)
    );

    assert!(!is_error(
        &s.fork_from_library(fork("how-to", false)).await.unwrap()
    ));
    let r = s.list_skills().await.unwrap();
    assert!(
        text(&r).contains("how-to (forked from how-to@2)"),
        "{}",
        text(&r)
    );
    assert!(
        text(
            &s.get_skill(Parameters(GetSkillArgs {
                id: "how-to".into()
            }))
            .await
            .unwrap()
        )
        .contains("numbered steps")
    );
    let write = |t: &str| {
        Parameters(WriteSkillArgs {
            id: "customer-story".into(),
            text: t.into(),
            generator: None,
        })
    };
    let r = s.write_skill(write("Just do it.")).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("description"),
        "{}",
        text(&r)
    );
    let r = s
        .write_skill(write(
            "---\nname: customer-story\ndescription: A customer's own words.\n---\n\n1. Hook.\n",
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(ws.join("skills/customer-story/SKILL.md").is_file());
    let r = s.get_workspace().await.unwrap();
    assert!(
        text(&r).contains("components: 2 (list_components); skills: 2"),
        "{}",
        text(&r)
    );
    let r = s
        .list_library(Parameters(ListLibraryArgs { kind: None }))
        .await
        .unwrap();
    assert!(
        text(&r).contains("how-to@2 (skill)") && text(&r).contains("in the workspace"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn the_brief_names_the_skill_the_video_follows() {
    let (s, _ws, _) = workspace_server();
    let write = |text: &str| Parameters(WriteStoryboardArgs { text: text.into() });
    let story =
        "# Setup guide\n\nGoal: show setup.\nSkill: how-to\n\n## Intro · 2 s\nVisual: the app.\n";
    let r = s.write_storyboard(write(story)).await.unwrap();
    assert!(
        is_error(&r)
            && text(&r).contains("skill 'how-to'")
            && text(&r).contains("fork_from_library"),
        "{}",
        text(&r)
    );

    s.fork_from_library(Parameters(ForkFromLibraryArgs {
        id: "how-to".into(),
        update: false,
        discard_changes: false,
    }))
    .await
    .unwrap();
    s.fork_from_library(Parameters(ForkFromLibraryArgs {
        id: "podcast-clip".into(),
        update: false,
        discard_changes: false,
    }))
    .await
    .unwrap();
    let r = s.get_storyboard().await.unwrap();
    assert!(
        text(&r).contains("skills (how-to, podcast-clip)") && text(&r).contains("Skill: <id>"),
        "{}",
        text(&r)
    );
    let r = s
        .write_storyboard(write(&story.replace("how-to", "launch")))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("Options: how-to, podcast-clip"),
        "{}",
        text(&r)
    );
    let r = s.write_storyboard(write(story)).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let r = s.get_storyboard().await.unwrap();
    assert!(
        text(&r).contains("follows the workspace's skill 'how-to': read it with get_skill"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn the_design_system_names_the_logo_and_the_captions() {
    let (s, _ws, project) = workspace_server();
    let set = |v: Value| Parameters(serde_json::from_value::<SetDesignSystemArgs>(v).unwrap());
    let r = s
        .set_design_system(set(json!({"logo": {"file": "logo.png"}})))
        .await
        .unwrap();
    assert!(
        is_error(&r)
            && text(&r).contains("not in the workspace's media")
            && text(&r).contains("add_workspace_media"),
        "{}",
        text(&r)
    );

    let poster = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/assets/poster.png");
    let asset = motioon_media::import_file(&project, &poster, &[]).unwrap();
    commit(
        &mut s.session().unwrap(),
        "import",
        vec![Command::AddAsset {
            asset: Box::new(asset.clone()),
        }],
    )
    .unwrap();
    let add = Parameters(
        serde_json::from_value::<AddWorkspaceMediaArgs>(
            json!({"source": asset.id.0, "description": "The logo"}),
        )
        .unwrap(),
    );
    assert!(!is_error(&s.add_workspace_media(add).await.unwrap()));

    let r = s
        .set_design_system(set(json!({"captions": {"look": "wobbly"}})))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("Options:"),
        "{}",
        text(&r)
    );
    let r = s.set_design_system(set(json!({"logo": {"file": "poster.png"}, "captions": {"look": "bold", "position": "middle"}}))).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let r = s.get_design_system().await.unwrap();
    assert!(
        text(&r).contains("on light backgrounds: poster.png")
            && text(&r).contains("look bold, at the middle"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn a_folder_of_media_is_shared_in_one_call() {
    let (s, ws, project) = workspace_server();
    // A folder next to the project, with two pictures, one in a folder of its own, and a note.
    let folder = project.parent().unwrap().join("brand-kit");
    std::fs::create_dir_all(folder.join("old")).unwrap();
    let poster = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/assets/poster.png");
    std::fs::copy(&poster, folder.join("logo.png")).unwrap();
    std::fs::copy(&poster, folder.join("old/logo-2019.png")).unwrap();
    std::fs::write(folder.join("readme.txt"), "not media").unwrap();
    let add = Parameters(
        serde_json::from_value::<AddWorkspaceMediaArgs>(
            json!({"source": folder.display().to_string(), "tags": ["brand"]}),
        )
        .unwrap(),
    );
    let r = s.add_workspace_media(add).await.unwrap();
    assert!(
        !is_error(&r)
            && text(&r).contains("Added 2 files")
            && text(&r).contains("1 file in the folder is not media"),
        "{}",
        text(&r)
    );
    assert!(ws.join("media/logo.png").is_file() && ws.join("media/logo-2019.png").is_file());
    let r = s
        .list_workspace_media(Parameters(ListWorkspaceMediaArgs {
            query: Some("brand".into()),
            kind: None,
        }))
        .await
        .unwrap();
    assert!(text(&r).contains("logo-2019.png"), "{}", text(&r));
}

#[test]
fn media_from_the_web_that_is_all_passed_over_is_refused_and_leaves_nothing() {
    let (s, ws, _) = workspace_server();
    let poster = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/assets/poster.png");
    let file = |source: &str| NewMedia {
        path: poster.clone(),
        info: motioon_media::probe(&poster).unwrap(),
        description: String::new(),
        note: format!("Source: {source}"),
        seen: Default::default(),
        source: source.into(),
    };
    let mut session = s.session().unwrap();
    let tool = "import_workspace_media_url";
    let first = share_media(
        &mut session,
        tool,
        "import",
        vec![file("https://example.com/a.png")],
        Vec::new(),
        &[],
        true,
    )
    .unwrap();
    assert_eq!(first.added.len(), 1);
    let media = std::fs::read_dir(ws.join("media")).unwrap().count();
    // The same picture again, and a file the download had passed over already.
    let passed = vec!["readme.txt: not media".to_string()];
    let error = share_media(
        &mut session,
        tool,
        "import",
        vec![file("https://example.com/b.png")],
        passed,
        &[],
        true,
    )
    .err()
    .unwrap();
    assert!(
        error.contains("already in the media as poster.png")
            && error.contains("readme.txt")
            && error.ends_with("Nothing was changed."),
        "{error}"
    );
    assert_eq!(std::fs::read_dir(ws.join("media")).unwrap().count(), media);
    assert_eq!(session.workspace().unwrap().workspace().media.len(), 1);
}

#[tokio::test]
async fn an_agent_sees_the_versions_of_the_video_and_deletes_one_from_another() {
    let (_, _, project) = workspace_server();
    let trash = project.parent().unwrap().join("trash");
    motioon_media::set_trash_folder(Some(trash.clone()));
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
    for (id, phase) in [("20261112-100000", "done"), ("20261113-090000", "done")] {
        let dir = project.join("productions").join(id);
        motioon_model::bundle::copy_project(&fixture, &dir.join("edit.motioon")).unwrap();
        let record = json!({"id": id, "phase": phase, "started": 1, "bundle": dir.join("edit.motioon"),
            "formats": [{"id": "9x16", "label": "Instagram Story", "width": 1080, "height": 1920, "layout_issues": 2}]});
        std::fs::write(dir.join("production.json"), record.to_string()).unwrap();
    }
    // From the project: both versions, the newest first, and that it is on the project.
    let s = MotioonServer::open(project.clone()).unwrap();
    let r = s.list_versions().await.unwrap();
    let t = text(&r);
    assert!(
        t.contains("the project itself")
            && t.find("Version 2 · id 20261113-090000").unwrap()
                < t.find("Version 1 · id 20261112-100000").unwrap()
            && t.contains("2 layout note(s)"),
        "{t}"
    );
    // From the newest version's edit: it is on that one, and deletes the other.
    let s = MotioonServer::open(project.join("productions/20261113-090000/edit.motioon")).unwrap();
    assert!(text(&s.list_versions().await.unwrap()).contains("you are on it"));
    let del = |id: &str| Parameters(DeleteVersionArgs { id: id.into() });
    let r = s.delete_version(del("20261113-090000")).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("working on") && text(&r).contains("Nothing was changed"),
        "{}",
        text(&r)
    );
    let r = s.delete_version(del("nope")).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("20261112-100000"),
        "{}",
        text(&r)
    );
    let r = s.delete_version(del("20261112-100000")).await.unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("1 version(s) left"),
        "{}",
        text(&r)
    );
    assert!(
        trash.join("20261112-100000/production.json").is_file()
            && !project.join("productions/20261112-100000").exists()
    );
}

#[tokio::test]
async fn an_agent_renames_the_project_and_the_workspace_and_undoes_it() {
    let (s, ws, project) = workspace_server();
    let name = |n: &str| Parameters(RenameArgs { name: n.into() });
    let r = s.rename_project(name("  ")).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("Nothing was changed"),
        "{}",
        text(&r)
    );
    let r = s.rename_project(name("Night shift ad")).await.unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("\"Launch\" is now called \"Night shift ad\""),
        "{}",
        text(&r)
    );
    assert_eq!(
        motioon_model::Loaded::open(&project).unwrap().project.name,
        "Night shift ad"
    );
    s.undo(Parameters(serde_json::from_value(json!({})).unwrap()))
        .await
        .unwrap();
    assert_eq!(
        motioon_model::Loaded::open(&project).unwrap().project.name,
        "Launch",
        "one undo step"
    );
    let r = s.rename_workspace(name("Acme Coffee")).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(
        motioon_model::workspace::Workspace::load(&ws).unwrap().name,
        "Acme Coffee"
    );
    assert!(
        ws.ends_with("Acme.motioonspace") && ws.is_dir(),
        "the folder keeps its name"
    );
    // From a version's edit, the project it belongs to is renamed.
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
    let edit = project.join("productions/20261113-090000/edit.motioon");
    motioon_model::bundle::copy_project(&fixture, &edit).unwrap();
    let v = MotioonServer::open(edit.clone()).unwrap();
    let r = v.rename_project(name("Launch v2")).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(
        motioon_model::Loaded::open(&project).unwrap().project.name,
        "Launch v2"
    );
    assert_ne!(
        motioon_model::Loaded::open(&edit).unwrap().project.name,
        "Launch v2",
        "the version's edit is not the project"
    );
}

#[tokio::test]
async fn review_tools_inspect_a_named_composition_without_changing_the_project() {
    use base64::Engine as _;

    let (s, dir) = server();
    let composition: Composition = serde_json::from_value(json!({
        "id": "detached-review", "name": "Separate scene", "duration": "2s", "background": "#ff0000",
        "layers": [{"id":"review-outside", "kind":"text", "text":"OUTSIDE", "size":100,
            "transform":{"position":[-200,250]}}]
    })).unwrap();
    s.session
        .locked()
        .execute(
            "Add review scene",
            vec![Command::AddComposition {
                composition: Box::new(composition),
            }],
        )
        .unwrap();
    let before = std::fs::read(dir.join("project.json")).unwrap();
    let depth = s.session.locked().undo_depth();
    let frame = |comp: Option<&str>| {
        Parameters(RenderFrameArgs {
            comp: comp.map(str::to_string),
            at: "1s".into(),
            scale: Some(0.1),
            format: None,
        })
    };
    let main = s.render_frame(frame(None)).await.unwrap();
    let named = s
        .render_frame(frame(Some("detached-review")))
        .await
        .unwrap();
    assert!(!is_error(&main) && !is_error(&named));
    let png = |r: &CallToolResult| {
        base64::engine::general_purpose::STANDARD
            .decode(
                &r.content
                    .iter()
                    .find_map(|c| c.as_image())
                    .expect("an image")
                    .data,
            )
            .unwrap()
    };
    assert_ne!(
        png(&main),
        png(&named),
        "the selected composition changes the picture"
    );
    let picture = image::load_from_memory(&png(&named)).unwrap().to_rgba8();
    assert_eq!(
        picture
            .get_pixel(picture.width() / 2, picture.height() / 2)
            .0,
        [255, 0, 0, 255]
    );
    assert!(text(&named).contains("composition detached-review"));
    let sheet = s
        .render_contact_sheet(Parameters(ContactSheetArgs {
            comp: Some("detached-review".into()),
            from: None,
            to: None,
            count: Some(2),
            columns: Some(2),
            scale: Some(0.1),
            format: None,
        }))
        .await
        .unwrap();
    assert!(!is_error(&sheet), "{}", text(&sheet));
    assert!(
        text(&sheet).contains("t=1.999s"),
        "the selected duration sets the range: {}",
        text(&sheet)
    );
    let main_layout = s
        .check_layout(Parameters(CheckLayoutArgs {
            comp: None,
            format: None,
            samples: None,
        }))
        .await
        .unwrap();
    let named_layout = s
        .check_layout(Parameters(CheckLayoutArgs {
            comp: Some("detached-review".into()),
            format: None,
            samples: None,
        }))
        .await
        .unwrap();
    assert!(!text(&main_layout).contains("review-outside"));
    assert!(
        text(&named_layout).contains("review-outside: extends beyond the canvas"),
        "{}",
        text(&named_layout)
    );
    assert!(
        text(&named_layout).contains("Format 9x16") && text(&named_layout).contains("Format 1x1")
    );
    let typed: layout::LayoutCheck =
        serde_json::from_value(named_layout.structured_content.unwrap()).unwrap();
    assert_eq!(typed.composition, "detached-review");
    assert_eq!(typed.formats, ["9x16", "1x1"]);
    assert_eq!(typed.samples, 10);
    assert!(typed.issues.iter().all(|i| i.layer == "review-outside"));
    assert!(
        typed
            .issues
            .iter()
            .any(|i| i.kind == layout::IssueKind::OutsideCanvas && i.amount_px > 0.0)
    );
    let reviewed = s.review(Some("detached-review"));
    assert_eq!(reviewed.composition, "detached-review");
    assert!(reviewed.errors.is_empty(), "{:?}", reviewed.errors);
    assert!(reviewed.layout_issues > 0 && reviewed.contact_sheet.is_some());
    assert_eq!(reviewed.layout_issues, typed.issues.len());
    assert_eq!(reviewed.status(), "warnings");
    assert_eq!(std::fs::read(dir.join("project.json")).unwrap(), before);
    assert_eq!(
        s.session.locked().undo_depth(),
        depth,
        "review adds no undo steps"
    );
    assert_eq!(s.session.locked().project().main.0, "main");

    let disabled = s
        .apply_ops(ops(json!([
            {"op":"set_format_value", "format":"1x1", "path":"enabled", "value":false}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&disabled));
    let before = std::fs::read(dir.join("project.json")).unwrap();
    let reviewed = s.review(Some("detached-review"));
    assert_eq!(reviewed.formats, ["9x16"]);
    assert!(reviewed.layout_complete && reviewed.errors.is_empty());
    assert!(
        reviewed
            .issues
            .iter()
            .all(|i| i.format == "9x16" && i.layer == "review-outside")
    );
    assert_eq!(std::fs::read(dir.join("project.json")).unwrap(), before);
}

#[tokio::test]
async fn review_tools_name_valid_compositions_and_do_not_hide_review_errors() {
    let (s, dir) = server();
    let before = std::fs::read(dir.join("project.json")).unwrap();
    let missing = Some("missing-scene".to_string());
    let results = [
        s.render_frame(Parameters(RenderFrameArgs {
            comp: missing.clone(),
            at: "1s".into(),
            scale: None,
            format: None,
        }))
        .await
        .unwrap(),
        s.render_contact_sheet(Parameters(ContactSheetArgs {
            comp: missing.clone(),
            from: None,
            to: None,
            count: None,
            columns: None,
            scale: None,
            format: None,
        }))
        .await
        .unwrap(),
        s.check_layout(Parameters(CheckLayoutArgs {
            comp: missing,
            format: None,
            samples: None,
        }))
        .await
        .unwrap(),
    ];
    for (result, operation) in
        results
            .iter()
            .zip(["render_frame", "render_contact_sheet", "check_layout"])
    {
        let message = text(result);
        assert!(is_error(result), "{message}");
        for expected in [
            operation,
            "missing-scene",
            "Options: main",
            "media",
            "Nothing was changed",
        ] {
            assert!(message.contains(expected), "{message}");
        }
    }
    let reviewed = s.review(Some("missing-scene"));
    assert!(
        !reviewed.errors.is_empty(),
        "an unavailable composition is not a clean review"
    );
    assert!(reviewed.contact_sheet.is_none());
    assert!(!reviewed.layout_complete && reviewed.formats.is_empty());
    assert_eq!(reviewed.status(), "failed");
    assert_eq!(std::fs::read(dir.join("project.json")).unwrap(), before);
    assert_eq!(s.session.locked().undo_depth(), 0);
}

#[tokio::test]
async fn an_agent_changes_format_parents_and_invalid_graphs_leave_the_document_unchanged() {
    let (s, dir) = server();
    let setup = s.apply_ops(ops(json!([
        {"op":"add_layer", "comp":"main", "layer":{"id":"parent-a", "kind":"null"}},
        {"op":"add_layer", "comp":"main", "layer":{"id":"parent-b", "kind":"null"}},
        {"op":"add_layer", "comp":"main", "layer":{"id":"parent-child", "kind":"null", "parent":"parent-a"}},
        {"op":"add_composition", "composition":{"id":"foreign-comp", "duration":"4s", "layers":[{"id":"foreign-parent", "kind":"null"}]}}
    ]))).await.unwrap();
    assert!(!is_error(&setup), "{}", text(&setup));
    let file = dir.join("project.json");
    let base = std::fs::read(&file).unwrap();
    let parent = |layer: &str, value: Value| json!({"op":"set_override", "format":"1x1", "layer":layer, "path":"parent", "value":value});
    let changed = s
        .apply_ops(ops(json!([parent("parent-child", json!("parent-b"))])))
        .await
        .unwrap();
    assert!(!is_error(&changed), "{}", text(&changed));
    let changed = std::fs::read(&file).unwrap();
    let project = motioon_model::Loaded::open(&file).unwrap().project;
    assert_eq!(
        project
            .find_layer(&"parent-child".into())
            .unwrap()
            .0
            .layer(&"parent-child".into())
            .unwrap()
            .parent,
        Some("parent-a".into())
    );
    assert_eq!(
        project
            .for_format(&"1x1".into(), motioon_model::Brand::empty())
            .0
            .find_layer(&"parent-child".into())
            .unwrap()
            .0
            .layer(&"parent-child".into())
            .unwrap()
            .parent,
        Some("parent-b".into())
    );
    s.undo(steps(1)).await.unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), base);
    s.redo(steps(1)).await.unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), changed);
    let removed = s
        .apply_ops(ops(json!([parent("parent-child", Value::Null)])))
        .await
        .unwrap();
    assert!(!is_error(&removed), "{}", text(&removed));
    assert_eq!(std::fs::read(&file).unwrap(), base);
    s.undo(steps(1)).await.unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), changed);
    let depth = s.session.locked().undo_depth();
    for invalid in [
        vec![parent("parent-child", json!("parent-child"))],
        vec![parent("parent-b", json!("parent-child"))],
        vec![parent("parent-child", json!("foreign-parent"))],
        vec![parent("parent-child", json!("missing-parent"))],
        vec![
            parent("parent-a", json!("parent-b")),
            parent("parent-b", json!("parent-a")),
        ],
    ] {
        let mut batch = vec![json!({"op":"set_project_name", "name":"Must not persist"})];
        batch.extend(invalid);
        let refused = s.apply_ops(ops(Value::Array(batch))).await.unwrap();
        assert!(is_error(&refused), "{}", text(&refused));
        assert_eq!(
            std::fs::read(&file).unwrap(),
            changed,
            "the whole invalid batch is refused"
        );
        assert_eq!(s.session.locked().undo_depth(), depth);
    }
    // A rejected batch must not discard the redo of the valid removal.
    s.redo(steps(1)).await.unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), base);

    let restored = s
        .apply_ops(ops(json!([parent("parent-child", json!("parent-b"))])))
        .await
        .unwrap();
    assert!(!is_error(&restored), "{}", text(&restored));
    let reordered = s
        .apply_ops(ops(json!([
            parent("parent-b", json!("parent-child")),
            parent("parent-child", json!("parent-a")),
        ])))
        .await
        .unwrap();
    assert!(
        !is_error(&reordered),
        "only the final graph of the atomic batch matters: {}",
        text(&reordered)
    );
    let reordered = std::fs::read(&file).unwrap();
    s.undo(steps(1)).await.unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), changed);
    s.redo(steps(1)).await.unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), reordered);

    let literal_null = s
        .apply_ops(ops(json!([{
            "op":"add_layer", "comp":"main",
            "layer":{"id":"parent-null-child", "kind":"null", "parent":"parent-a"},
            "overrides":[{"format":"1x1", "path":"parent", "value":null}]
        }])))
        .await
        .unwrap();
    assert!(!is_error(&literal_null), "{}", text(&literal_null));
    let literal_null = std::fs::read(&file).unwrap();
    let replaced = s
        .apply_ops(ops(json!([
            {"op":"set_project_name", "name":"Parent and name together"},
            parent("parent-null-child", json!("parent-b")),
        ])))
        .await
        .unwrap();
    assert!(!is_error(&replaced), "{}", text(&replaced));
    let replaced = std::fs::read(&file).unwrap();
    s.undo(steps(1)).await.unwrap();
    assert_eq!(
        std::fs::read(&file).unwrap(),
        literal_null,
        "undo restores a stored null, not the base parent"
    );
    s.redo(steps(1)).await.unwrap();
    assert_eq!(
        std::fs::read(&file).unwrap(),
        replaced,
        "the whole atomic edit redoes together"
    );
    s.undo(steps(1)).await.unwrap();
    let routed = s.apply_ops(ops(json!([{
        "op":"set_in_format", "format":"1x1", "layer":"parent-null-child", "path":"parent", "value":"parent-b"
    }]))).await.unwrap();
    assert!(!is_error(&routed), "{}", text(&routed));
    let routed = std::fs::read(&file).unwrap();
    s.undo(steps(1)).await.unwrap();
    assert_eq!(
        std::fs::read(&file).unwrap(),
        literal_null,
        "set_in_format uses the same exact undo path"
    );
    s.redo(steps(1)).await.unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), routed);
}

#[tokio::test]
async fn library_generators_build_and_rerun_native_scenes_in_one_edit() {
    for recipe in motioon_model::generators::RECIPES.iter().map(|r| r.id) {
        let (s, _) = server();
        let before = s.snapshot().unwrap().0;
        let r = s
            .use_generator(Parameters(UseGeneratorArgs {
                id: recipe.into(),
                save_as: "example".into(),
                params: None,
            }))
            .await
            .unwrap();
        assert!(!is_error(&r), "{recipe}: {}", text(&r));
        let after = s.snapshot().unwrap().0;
        let saved = after.generators.iter().find(|g| g.id == "example").unwrap();
        assert!(!saved.layers.is_empty(), "{recipe}");
        let layers = saved.layers.clone();
        let r = s
            .rerun_script(Parameters(RerunScriptArgs {
                id: "example".into(),
                params: Some(json!({"duration": "15s"})),
                seed: None,
                code: None,
                dry_run: false,
            }))
            .await
            .unwrap();
        assert!(!is_error(&r), "{recipe}: {}", text(&r));
        assert_eq!(
            s.snapshot().unwrap().0.generators.last().unwrap().layers,
            layers
        );
        let mut session = s.session().unwrap();
        session.undo().unwrap();
        session.undo().unwrap();
        assert_eq!(session.project(), &before, "{recipe}");
    }
}

#[tokio::test]
async fn motion_batch_can_target_the_layer_it_just_created() {
    let (s, _) = server();
    let r = s.apply_ops(ops(json!([
        {"op":"add_layer","layer":{"id":"intro-hero","kind":"text","text":"Hello","size":48}},
        {"op":"apply_motion","recipe":"hero_reveal","targets":[{"layer":"intro-hero","role":"hero"}],"from":"0s","to":"2s"}
    ]))).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let p = s.snapshot().unwrap().0;
    assert_eq!(
        p.find_layer(&"intro-hero".into())
            .unwrap()
            .0
            .layer(&"intro-hero".into())
            .unwrap()
            .expressions
            .len(),
        1
    );
    s.session().unwrap().undo().unwrap();
    assert!(
        s.snapshot()
            .unwrap()
            .0
            .find_layer(&"intro-hero".into())
            .is_none()
    );
}

#[tokio::test]
async fn a_reference_image_has_evidence_and_never_adds_timeline_layers() {
    let (s, bundle) = server();
    let file = bundle.join("sample.png");
    image::RgbaImage::from_pixel(16, 16, image::Rgba([45, 80, 150, 255]))
        .save(&file)
        .unwrap();
    let before = s.snapshot().unwrap().0;
    let invalid = add_reference(
        &s,
        ReferenceArgs {
            id: "still".into(),
            source: file.to_string_lossy().into_owned(),
            from: None,
            to: Some("1s".into()),
            note: None,
        },
        Default::default(),
    )
    .await;
    assert!(is_error(&invalid), "{}", text(&invalid));
    assert_eq!(s.snapshot().unwrap().0, before);
    let result = add_reference(
        &s,
        ReferenceArgs {
            id: "still".into(),
            source: file.to_string_lossy().into_owned(),
            from: None,
            to: None,
            note: Some("Use the colors".into()),
        },
        Default::default(),
    )
    .await;
    assert!(!is_error(&result), "{}", text(&result));
    let after = s.snapshot().unwrap().0;
    assert_eq!(after.compositions, before.compositions);
    assert_eq!(
        motioon_model::Loaded::open(&bundle)
            .unwrap()
            .project
            .references,
        after.references
    );
    let inspected = s
        .inspect_reference(Parameters(InspectReferenceArgs {
            id: "still".into(),
            from: None,
            to: None,
            count: Some(10),
        }))
        .await
        .unwrap();
    assert!(!is_error(&inspected), "{}", text(&inspected));
    assert_eq!(
        inspected
            .content
            .iter()
            .filter(|b| b.as_image().is_some())
            .count(),
        1
    );
    assert!(text(&inspected).contains("Still image"));
    s.session().unwrap().undo().unwrap();
    assert_eq!(s.snapshot().unwrap().0, before);
}

#[tokio::test]
async fn component_media_can_change_in_one_use_and_undo_keeps_the_other() {
    let (s, ws, bundle) = workspace_server();
    for (id, color) in [
        ("source", [10, 20, 30, 255]),
        ("alternate", [20, 40, 60, 255]),
    ] {
        let file = bundle.join(format!("{id}.png"));
        image::RgbaImage::from_pixel(16, 16, image::Rgba(color))
            .save(&file)
            .unwrap();
        let asset = motioon_media::import_file(&bundle, &file, &[]).unwrap();
        let r = s
            .apply_ops(ops(json!([{"op":"add_asset","asset":asset}])))
            .await
            .unwrap();
        assert!(!is_error(&r), "{}", text(&r));
    }
    let r = s
        .apply_ops(ops(json!([
            {"op":"add_composition","composition":{"id":"card","duration":"2s"}},
            {"op":"add_layer","comp":"card","layer":{"id":"screen","kind":"image","asset":"source"}}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let r = s
        .save_component(Parameters(SaveComponentArgs {
            id: "product".into(),
            comp: "card".into(),
            name: None,
            about: String::new(),
            update: false,
        }))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(ws.join("components/product.motioon/project.json").is_file());
    for _ in 0..2 {
        let r = s
            .use_component(Parameters(UseComponentArgs {
                id: "product".into(),
                comp: None,
                start: None,
            }))
            .await
            .unwrap();
        assert!(!is_error(&r), "{}", text(&r));
    }
    let before = s.snapshot().unwrap().0;
    let r = s
        .set_component_asset(Parameters(ComponentAssetArgs {
            comp: "product-2".into(),
            source: "source".into(),
            asset: Some("alternate".into()),
        }))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let after = s.snapshot().unwrap().0;
    assert_eq!(
        after.composition(&"product".into()),
        before.composition(&"product".into())
    );
    assert!(
        matches!(&after.composition(&"product-2".into()).unwrap().layers[0].kind,
        LayerKind::Image(image) if image.asset.0 == "alternate")
    );
    s.session().unwrap().undo().unwrap();
    assert_eq!(s.snapshot().unwrap().0, before);
}

#[tokio::test]
async fn a_review_reports_short_text_and_missing_cues_without_editing() {
    let (s, _) = server();
    let r = s.apply_ops(ops(json!([
        {"op":"add_layer","layer":{"id":"brief-text","kind":"text","text":"Five words need time here","size":48,"start":"0.4s","duration":"0.3s","transform":{"position":[400,480]}}},
        {"op":"set_comp_value","path":"motion_cues","value":[{"id":"missing","at":"0.45s","audio":"no-click"}]}
    ]))).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let before = s.snapshot().unwrap().0;
    let (report, _) = s
        .motion_review(
            MotionReviewArgs {
                formats: Some(vec![before.formats[0].id.0.clone()]),
                from: Some("0s".into()),
                to: Some("1s".into()),
                ..Default::default()
            },
            || false,
        )
        .unwrap();
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.kind == "short_hold" && f.layers == ["brief-text"])
    );
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.kind == "cue_alignment" && f.layers == ["no-click"])
    );
    assert_eq!(s.snapshot().unwrap().0, before);
}

#[tokio::test]
async fn layers_that_jump_together_are_one_review_finding() {
    let (s, _) = server();
    let r = s.apply_ops(ops(json!([
        {"op":"add_layer","layer":{"id":"a","kind":"text","text":"One","size":48,"transform":{"position":{"keyframes":[{"t":"0.5s","value":[300,300],"hold":true},{"t":"0.54s","value":[1500,300]}]}}}},
        {"op":"add_layer","layer":{"id":"b","kind":"text","text":"Two","size":48,"transform":{"position":{"keyframes":[{"t":"0.5s","value":[300,600],"hold":true},{"t":"0.54s","value":[1500,600]}]}}}}
    ]))).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let format = s.snapshot().unwrap().0.formats[0].id.0.clone();
    let (report, _) = s
        .motion_review(
            MotionReviewArgs {
                formats: Some(vec![format]),
                from: Some("0s".into()),
                to: Some("1s".into()),
                ..Default::default()
            },
            || false,
        )
        .unwrap();
    let jumps: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.kind == "jump_candidate")
        .collect();
    assert_eq!(jumps.len(), 1, "{jumps:?}");
    assert_eq!(jumps[0].layers, ["a", "b"]);
    assert!(
        jumps[0].detail.starts_with("2 layers moved together"),
        "{}",
        jumps[0].detail
    );
}

#[tokio::test]
async fn a_video_reference_can_be_sampled_within_its_source_range() {
    let (s, bundle) = server();
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/assets/clip.mp4");
    let path = bundle.join("reference-clip.mp4");
    std::fs::copy(source, &path).unwrap();
    let r = add_reference(
        &s,
        ReferenceArgs {
            id: "video".into(),
            source: path.to_string_lossy().into_owned(),
            from: Some("0.1s".into()),
            to: Some("0.9s".into()),
            note: None,
        },
        Default::default(),
    )
    .await;
    assert!(!is_error(&r), "{}", text(&r));
    let r = s
        .inspect_reference(Parameters(InspectReferenceArgs {
            id: "video".into(),
            from: Some("0.2s".into()),
            to: Some("0.7s".into()),
            count: Some(3),
        }))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(
        r.content.iter().filter(|b| b.as_image().is_some()).count(),
        3
    );
    assert!(text(&r).contains("Source sample at 0.2s"));
    let sample = |from: &str, to: &str| InspectReferenceArgs {
        id: "video".into(),
        from: Some(from.into()),
        to: Some(to.into()),
        count: Some(2),
    };
    // Reaching past the reference: cut to it, and said.
    let r = s
        .inspect_reference(Parameters(sample("0.5s", "3s")))
        .await
        .unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("reaches past 'video', which runs 0.1s–0.9s"),
        "{}",
        text(&r)
    );
    // Wholly outside: the reference's own range and what to send.
    let r = s
        .inspect_reference(Parameters(sample("2s", "3s")))
        .await
        .unwrap();
    assert!(
        is_error(&r)
            && text(&r).contains("which runs 0.1s–0.9s")
            && text(&r).contains("Nothing was read"),
        "{}",
        text(&r)
    );
    let canceled = tokio_util::sync::CancellationToken::new();
    canceled.cancel();
    let before = s.snapshot().unwrap().0;
    let r = add_reference(
        &s,
        ReferenceArgs {
            id: "canceled".into(),
            source: "https://example.com/video.mp4".into(),
            from: None,
            to: None,
            note: None,
        },
        canceled,
    )
    .await;
    assert!(is_error(&r));
    assert_eq!(before, s.snapshot().unwrap().0);
}

#[tokio::test]
async fn only_the_approved_brand_rule_is_saved_and_undoable() {
    let (s, ws, _) = workspace_server();
    s.questions.attend();
    let propose = || super::brand_rule::Proposal {
        rule: "Fade in headlines.".into(),
        scope: "Headlines".into(),
        reason: "Keep the entrance calm.".into(),
        correction: "Don't bounce headlines for this brand.".into(),
        replaces: None,
    };
    let answer = |label| async {
        loop {
            if let Some(q) = s.questions.waiting().first() {
                assert!(q.text.contains("Fade in headlines."));
                assert!(s.questions.answer(q.id, Answer::Chose(label)));
                break;
            }
            tokio::task::yield_now().await;
        }
    };
    let cancel = tokio_util::sync::CancellationToken::new();
    let (result, _) = tokio::join!(
        s.propose_brand_rule_impl(propose(), cancel.clone()),
        answer("Keep for this video".to_string())
    );
    assert!(!is_error(&result.unwrap()));
    assert!(!ws.join("guidelines.md").exists());

    let (result, _) = tokio::join!(
        s.propose_brand_rule_impl(propose(), cancel.clone()),
        answer("Save to brand".to_string())
    );
    assert!(!is_error(&result.unwrap()));
    assert!(
        std::fs::read_to_string(ws.join("guidelines.md"))
            .unwrap()
            .contains("Fade in headlines.")
    );
    let result = s.propose_brand_rule_impl(propose(), cancel).await.unwrap();
    assert!(is_error(&result));
    s.session().unwrap().undo().unwrap();
    assert!(!ws.join("guidelines.md").exists());
    s.session().unwrap().redo().unwrap();
    assert!(ws.join("guidelines.md").exists());
}

#[tokio::test]
async fn brand_rule_approval_cannot_overwrite_a_newer_guidelines_edit() {
    use motioon_model::workspace::WorkspaceCommand;
    let (s, ws, _) = workspace_server();
    s.questions.attend();
    let propose = super::brand_rule::Proposal {
        rule: "Fade in headlines.".into(),
        scope: "Headlines".into(),
        reason: "Keep the entrance calm.".into(),
        correction: "Don't bounce headlines for this brand.".into(),
        replaces: None,
    };
    let edit_then_answer = async {
        loop {
            if let Some(q) = s.questions.waiting().first() {
                s.session()
                    .unwrap()
                    .execute_workspace(
                        "Update brand",
                        vec![WorkspaceCommand::SetGuidelines {
                            text: "An intervening change.".into(),
                        }],
                    )
                    .unwrap();
                assert!(
                    s.questions
                        .answer(q.id, Answer::Chose("Save to brand".into()))
                );
                break;
            }
            tokio::task::yield_now().await;
        }
    };
    let (r, _) = tokio::join!(
        s.propose_brand_rule_impl(propose, Default::default()),
        edit_then_answer
    );
    assert!(is_error(&r.unwrap()));
    assert_eq!(
        std::fs::read_to_string(ws.join("guidelines.md")).unwrap(),
        "An intervening change."
    );
}

#[tokio::test]
async fn cancelling_a_brand_rule_proposal_withdraws_it_without_saving() {
    let (s, ws, _) = workspace_server();
    s.questions.attend();
    let cancel = tokio_util::sync::CancellationToken::new();
    let proposal = super::brand_rule::Proposal {
        rule: "Stay still.".into(),
        scope: "Logo".into(),
        reason: "Keep the mark clear.".into(),
        correction: "Keep the logo still.".into(),
        replaces: None,
    };
    let stop = async {
        while s.questions.waiting().is_empty() {
            tokio::task::yield_now().await;
        }
        cancel.cancel();
    };
    let (result, _) = tokio::join!(s.propose_brand_rule_impl(proposal, cancel.clone()), stop);
    assert!(!is_error(&result.unwrap()));
    assert!(s.questions.waiting().is_empty());
    assert!(!ws.join("guidelines.md").exists());
}

#[tokio::test]
async fn an_impossible_motion_hold_refuses_the_whole_batch() {
    let (s, _) = server();
    let r = s
        .apply_ops(ops(json!([
            {"op":"add_layer","layer":{"id":"new-hero","kind":"text","text":"Hello","size":48}},
            {"op":"apply_motion","recipe":"hero_reveal","role_timing":true,"min_hold":"2s",
             "targets":[{"layer":"new-hero","role":"hero"}],"from":"0s","to":"1s"}
        ])))
        .await
        .unwrap();
    assert!(is_error(&r), "{}", text(&r));
    assert!(text(&r).contains("needs"));
    assert!(
        s.snapshot()
            .unwrap()
            .0
            .find_layer(&"new-hero".into())
            .is_none()
    );
}

#[tokio::test]
async fn grouped_role_timing_keeps_background_and_base_format_unchanged() {
    let (s, _) = server();
    let before = s.snapshot().unwrap().0;
    let add = |id: &str| {
        json!({
            "op":"add_layer","layer":{"id":id,"kind":"text","text":id,"size":48}
        })
    };
    let result = s.apply_ops(ops(json!([
        add("intro-support"), add("intro-back"), add("intro-title"), add("intro-caption"),
        {"op":"apply_motion","recipe":"hero_reveal","role_timing":true,"min_hold":"500ms","format":"1x1",
         "targets":[{"layer":"intro-support","role":"supporting","group":"details"},
                    {"layer":"intro-back","role":"background"},
                    {"layer":"intro-title","role":"hero"},
                    {"layer":"intro-caption","role":"supporting","group":"details"}],
         "from":"0s","to":"2s"}
    ]))).await.unwrap();
    assert!(!is_error(&result), "{}", text(&result));
    let base = s.snapshot().unwrap().0;
    let actual = base
        .for_format(&"1x1".into(), motioon_model::Brand::empty())
        .0;
    let expression = |p: &Project, id: &str| {
        let id = id.into();
        let (comp, i) = p.find_layer(&id).unwrap();
        comp.layers[i].expressions.first().map(|e| e.code.clone())
    };
    assert!(expression(&base, "intro-title").is_none());
    assert!(expression(&actual, "intro-back").is_none());
    assert!(
        expression(&actual, "intro-title")
            .unwrap()
            .starts_with("// motioon role timing: hero at 0s")
    );
    assert!(
        expression(&actual, "intro-support")
            .unwrap()
            .starts_with("// motioon role timing: supporting at 0.08s")
    );
    assert_eq!(
        expression(&actual, "intro-support"),
        expression(&actual, "intro-caption")
    );
    s.session().unwrap().undo().unwrap();
    assert_eq!(s.snapshot().unwrap().0, before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scene_component_looks_like_the_scene_it_was_made_from() {
    let (_, _ws, project) = workspace_server();
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
    let copied = std::process::Command::new("cp")
        .arg("-R")
        .arg(format!("{}/.", fixture.display()))
        .arg(&project)
        .status()
        .unwrap();
    assert!(copied.success());
    let s = MotioonServer::open(project.clone()).unwrap();
    s.apply_ops(ops(json!([{"op": "set_scene", "name": "Intro", "start": "0s"}, {"op": "set_scene", "name": "Tagline", "start": "0.6s"}]))).await.unwrap();
    let r = s
        .save_scene_component(Parameters(
            serde_json::from_value::<SaveSceneComponentArgs>(
                json!({"id": "intro", "scene": "Intro"}),
            )
            .unwrap(),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let picture = |r: &CallToolResult| {
        r.content
            .iter()
            .find_map(|c| c.as_image().map(|i| i.data.clone()))
            .expect("a picture")
    };
    let component = s
        .render_component(Parameters(
            serde_json::from_value::<RenderComponentArgs>(json!({"id": "intro", "at": "0.4s"}))
                .unwrap(),
        ))
        .await
        .unwrap();
    let frame = s
        .render_frame(Parameters(
            serde_json::from_value::<RenderFrameArgs>(json!({"at": "0.4s"})).unwrap(),
        ))
        .await
        .unwrap();
    // Centered on the canvas as in the scene, not at its corner.
    assert!(
        picture(&component) == picture(&frame),
        "the component draws its scene elsewhere than the scene"
    );
}

#[tokio::test]
async fn an_agent_bends_a_text_animates_the_bend_and_is_told_the_range() {
    let (s, dir) = server();
    let title = || -> Value {
        let doc: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("project.json")).unwrap())
                .unwrap();
        doc["compositions"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|c| c["layers"].as_array().unwrap().iter())
            .find(|l| l["id"] == "title")
            .unwrap()
            .clone()
    };
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "layer": "title", "path": "curve", "value": 180}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(title()["curve"], 180.0);

    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "layer": "title", "path": "curve",
             "value": {"keyframes": [{"t": "0s", "v": 0}, {"t": "1s", "v": 360}]}}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(title()["curve"]["keyframes"].is_array(), "{}", title());

    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "layer": "title", "path": "curve", "value": 720}
        ])))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("-360..360"),
        "{}",
        text(&r)
    );
    assert!(
        title()["curve"]["keyframes"].is_array(),
        "the refusal changed nothing"
    );
}

#[tokio::test]
async fn a_text_is_put_on_a_shape_layers_path_where_that_path_is() {
    let (s, dir) = server();
    // A wave drawn turned and anchored at its top left, added in the same batch as the move.
    let r = s
        .apply_ops(ops(json!([
            {"op": "add_layer", "layer": {"id": "wave", "kind": "shape", "parent": "card",
                "transform": {"position": [300, 700], "anchor": [0, 0], "rotation": 20},
                "shape": {"type": "path", "points": [
                    {"position": [0, 100], "handle_out": [120, -120]},
                    {"position": [500, 100], "handle_in": [-120, 120]}]},
                "strokes": ["#ffffff"]}},
            {"op": "put_text_on_path", "layer": "title", "path_layer": "wave"}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));

    let p = motioon_model::Loaded::open(&dir.join("project.json"))
        .unwrap()
        .project;
    assert!(
        p.validate(motioon_model::Brand::empty()).is_empty(),
        "{:?}",
        p.validate(motioon_model::Brand::empty())
    );
    let (comp, _) = p.find_layer(&"title".into()).unwrap();
    let mut compositor = motioon_engine::Compositor::new();
    let t = motioon_model::Time::from_secs_f64(2.0);
    let geo = compositor
        .layer_geometry(&p, comp, &p.formats[0], t)
        .unwrap();
    let g = |id: &str| geo.iter().find(|g| g.id.0 == id).unwrap().clone();
    let (wave, title) = (g("wave"), g("title"));
    // Where a path point is in the composition: `world * (p - origin)`.
    let at = |g: &motioon_engine::LayerGeometry, (x, y): (f64, f64)| {
        let [a, b, c, d, e, f] = g.world.as_coeffs();
        let (x, y) = (x - g.origin.x, y - g.origin.y);
        (a * x + c * y + e, b * x + d * y + f)
    };
    for point in [(0.0, 100.0), (500.0, 100.0)] {
        let (a, b) = (at(&wave, point), at(&title, point));
        assert!(
            (a.0 - b.0).hypot(a.1 - b.1) < 0.5,
            "{point:?}: shape at {a:?}, text's path at {b:?}"
        );
    }

    // The top arc of a circle drawn as a shape layer: its box is the arc's, the text's the
    // whole circle's, and still the arc lands where it was.
    let r = s
        .apply_ops(ops(json!([
            {"op": "add_layer", "layer": {"id": "badge-arc", "kind": "shape", "parent": "card",
                "transform": {"position": [400, 300], "scale": [1.5, 1.5]},
                "shape": {"type": "ellipse", "size": [300, 300], "start": 180, "end": 360},
                "strokes": ["#ffffff"]}},
            {"op": "put_text_on_path", "layer": "title", "path_layer": "badge-arc"}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let p = motioon_model::Loaded::open(&dir.join("project.json"))
        .unwrap()
        .project;
    let (comp, _) = p.find_layer(&"title".into()).unwrap();
    let geo = compositor
        .layer_geometry(&p, comp, &p.formats[0], t)
        .unwrap();
    let g = |id: &str| geo.iter().find(|g| g.id.0 == id).unwrap().clone();
    let (arc, title) = (g("badge-arc"), g("title"));
    for point in [(0.0, 150.0), (150.0, 0.0), (300.0, 150.0)] {
        let (a, b) = (at(&arc, point), at(&title, point));
        assert!(
            (a.0 - b.0).hypot(a.1 - b.1) < 0.5,
            "{point:?}: arc at {a:?}, text's arc at {b:?}"
        );
    }

    // Only a text follows a path, and only a shape gives one.
    let r = s
        .apply_ops(ops(json!([
            {"op": "put_text_on_path", "layer": "wave", "path_layer": "title"}
        ])))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("not a text layer"),
        "{}",
        text(&r)
    );
    let r = s
        .apply_ops(ops(json!([
            {"op": "put_text_on_path", "layer": "title", "path_layer": "card"}
        ])))
        .await
        .unwrap();
    // The title is inside the card, the card is not: their positions mean different things.
    assert!(
        is_error(&r) && text(&r).contains("different parents"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn a_text_on_an_animated_path_moves_with_its_points_when_the_shape_layer_did() {
    let (s, dir) = server();
    // A wave whose middle point rises, on a layer starting a second later than the title.
    let r = s
        .apply_ops(ops(json!([
            {"op": "add_layer", "layer": {"id": "wave", "kind": "shape", "parent": "card",
                "start": "1s", "transform": {"position": [300, 700]},
                "shape": {"type": "path", "points": [
                    {"position": [0, 100]},
                    {"position": {"keyframes": [{"t": "0s", "v": [250, 100]}, {"t": "1s", "v": [250, -100]}]}},
                    {"position": [500, 100]}]},
                "strokes": ["#ffffff"]}},
            {"op": "put_text_on_path", "layer": "title", "path_layer": "wave"}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let overview = text(&s.get_overview().await.unwrap());
    assert!(
        overview.contains("path.shape.points.1.position"),
        "the agent is told the path's point is animated: {overview}"
    );

    let p = motioon_model::Loaded::open(&dir.join("project.json"))
        .unwrap()
        .project;
    assert!(
        p.validate(motioon_model::Brand::empty()).is_empty(),
        "{:?}",
        p.validate(motioon_model::Brand::empty())
    );
    let (comp, _) = p.find_layer(&"title".into()).unwrap();
    let mut compositor = motioon_engine::Compositor::new();
    let at = |g: &motioon_engine::LayerGeometry, (x, y): (f64, f64)| {
        let [a, b, c, d, e, f] = g.world.as_coeffs();
        let (x, y) = (x - g.origin.x, y - g.origin.y);
        (a * x + c * y + e, b * x + d * y + f)
    };
    // The text's path point is where the shape's is, while it rises and after.
    let mut tops = Vec::new();
    for secs in [1.0, 1.5, 2.5] {
        let t = motioon_model::Time::from_secs_f64(secs);
        let geo = compositor
            .layer_geometry(&p, comp, &p.formats[0], t)
            .unwrap();
        let g = |id: &str| geo.iter().find(|g| g.id.0 == id).unwrap().clone();
        let (wave, title) = (g("wave"), g("title"));
        let local = (secs - 1.0).min(1.0);
        let point = (250.0, 100.0 - 200.0 * local);
        let (a, b) = (at(&wave, point), at(&title, point));
        assert!(
            (a.0 - b.0).hypot(a.1 - b.1) < 0.5,
            "{secs}s: shape's point at {a:?}, text's at {b:?}"
        );
        tops.push(a.1);
    }
    assert!(tops[0] > tops[1] && tops[1] > tops[2], "{tops:?}");
}

#[tokio::test]
async fn a_refused_batch_names_the_agents_operation_after_one_that_stands_for_several() {
    let (s, _) = server();
    let r = s
        .apply_ops(ops(json!([
            {"op": "style_captions", "layer": "audio-captions", "look": "neon", "position": "top"},
            {"op": "set_layer_value", "layer": "missing", "path": "text", "value": "Y"}
        ])))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("op #1 (set_layer_value)"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn a_video_added_in_the_batch_is_slowed_down_like_one_already_there() {
    let (s, _) = server();
    let mut clip = {
        let session = s.session().unwrap();
        let (comp, i) = session.project().find_layer(&"media-clip".into()).unwrap();
        serde_json::to_value(&comp.layers[i]).unwrap()
    };
    clip["id"] = json!("clip-copy");
    clip["duration"] = json!("2s");
    let r = s
        .apply_ops(ops(json!([
            {"op": "add_layer", "layer": clip},
            {"op": "set_speed", "layer": "clip-copy", "speed": 0.5}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let session = s.session().unwrap();
    let (comp, i) = session.project().find_layer(&"clip-copy".into()).unwrap();
    assert_eq!(comp.layers[i].duration, Some(Time::from_secs_f64(4.0)));
}

/// A file the person picked in the system's picker may be anywhere; the same path from an
/// agent is outside the allowed folders and refused.
#[tokio::test]
async fn a_picked_reference_file_may_be_outside_the_folders_an_agent_may_read() {
    let (s, _) = server();
    let outside = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("motioon-picked-{}", std::process::id()));
    std::fs::create_dir_all(&outside).unwrap();
    let file = outside.join("still.png");
    image::RgbaImage::from_pixel(16, 16, image::Rgba([45, 80, 150, 255]))
        .save(&file)
        .unwrap();
    let source = file.to_string_lossy().into_owned();
    let refused = add_reference(
        &s,
        ReferenceArgs {
            id: "picked".into(),
            source: source.clone(),
            from: None,
            to: None,
            note: None,
        },
        Default::default(),
    )
    .await;
    assert!(is_error(&refused), "{}", text(&refused));
    let added = s.add_visual_reference("picked".into(), source, true).await;
    assert!(added.is_ok(), "{added:?}");
    assert_eq!(s.snapshot().unwrap().0.references.len(), 1);
    let _ = std::fs::remove_dir_all(&outside);
}

#[tokio::test]
async fn a_shader_that_is_not_written_is_refused_on_a_layer() {
    let (s, dir) = server();
    let before = std::fs::read_to_string(dir.join("project.json")).unwrap();
    let r = s
        .apply_ops(ops(
            json!([{"op": "set_layer_value", "layer": "title", "path": "effects",
            "value": [{"type": "shader", "name": "rippel", "params": {}}]}]),
        ))
        .await
        .unwrap();
    assert!(
        is_error(&r)
            && text(&r).contains("'rippel' not found")
            && text(&r).contains("write_shader"),
        "{}",
        text(&r)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("project.json")).unwrap(),
        before
    );
}

/// Every place that sends an agent to a get_docs topic names one that exists, and an unknown
/// topic is refused with the options instead of answering with everything.
#[tokio::test]
async fn every_docs_topic_an_agent_is_sent_to_exists() {
    let (s, _) = server();
    let mut texts = vec![s.get_info().instructions.unwrap_or_default()];
    texts.extend(
        s.tool_router
            .list_all()
            .iter()
            .map(|t| serde_json::to_string(t).unwrap().replace("\\\"", "\"")),
    );
    texts.push(crate::docs::find(None).unwrap());
    texts.push(include_str!("ops.rs").replace("\\\"", "\""));
    texts.push(include_str!("lib.rs").replace("\\\"", "\""));
    let known = |name: &str| {
        crate::docs::TOPICS
            .iter()
            .any(|t| t.name == name || t.aliases.contains(&name))
    };
    let mut seen = 0;
    for text in &texts {
        for (at, _) in text.match_indices("topic") {
            // What follows up to the end of the clause: quoted names, or one bare name.
            let rest = &text[at + "topic".len()..];
            if rest.starts_with('"') {
                // The `topic` argument's own name in a tool's schema.
                continue;
            }
            let clause = &rest[..rest.find([')', '.', '\n', ';']).unwrap_or(rest.len())];
            let quoted: Vec<&str> = clause.split('"').skip(1).step_by(2).collect();
            let names = if quoted.is_empty() {
                clause
                    .trim_start_matches([':', ' ', '('])
                    .split(|c: char| !(c.is_ascii_lowercase() || c == '_'))
                    .next()
                    .filter(|w| !w.is_empty() && clause.starts_with(' '))
                    .into_iter()
                    .collect()
            } else {
                quoted
            };
            for name in names {
                if ["s", "the", "is", "list", "for", "and", "or"].contains(&name) {
                    continue;
                }
                assert!(
                    known(name),
                    "get_docs topic \"{name}\" does not exist: …{clause}"
                );
                seen += 1;
            }
        }
    }
    assert!(seen > 10, "the scan found the topic names ({seen})");
    let r = s
        .get_docs(Parameters(GetDocsArgs {
            topic: Some("nonsense".into()),
            find: None,
        }))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("schema") && text(&r).contains("motion"),
        "{}",
        text(&r)
    );
}

/// The editor and the start window show every tool the agent uses by the catalog's words, so
/// each tool of the server has an entry and every entry is a tool.
#[test]
fn every_tool_has_the_words_a_person_sees_it_used_by() {
    let (s, _) = server();
    let mut served: Vec<String> = s
        .tool_router
        .list_all()
        .into_iter()
        .map(|t| t.name.to_string())
        .collect();
    served.sort();
    let mut listed: Vec<String> = crate::tools::TOOLS
        .iter()
        .map(|t| t.name.to_string())
        .collect();
    listed.sort();
    assert_eq!(served, listed);
}

/// The server's instructions and every tool's description name only tools, operations and
/// arguments the server has; a name that is not one is caught. (The get_docs topics also
/// name the document's fields, which are not checked here.)
#[test]
fn the_names_agents_read_in_the_instructions_and_descriptions_are_real() {
    let (s, _) = server();
    let mut texts = vec![s.get_info().instructions.unwrap_or_default()];
    texts.extend(
        s.tool_router
            .list_all()
            .iter()
            .map(|t| t.description.as_deref().unwrap_or_default().to_string()),
    );
    let unknown: Vec<String> = texts
        .iter()
        .flat_map(|text| crate::tools::unknown_names(text))
        .collect();
    assert_eq!(unknown, Vec::<String>::new());
    assert_eq!(
        crate::tools::unknown_names("Check it with render_frames, then set_scene (dry_run)."),
        ["render_frames"]
    );
}

/// import_url's description and its `url` argument name every image type the app reads
/// (`media_type`).
#[test]
fn import_url_names_the_image_types_the_app_reads() {
    let (s, _) = server();
    let tool = s
        .tool_router
        .list_all()
        .into_iter()
        .find(|t| t.name == "import_url")
        .unwrap();
    let description = tool
        .description
        .as_deref()
        .unwrap_or_default()
        .to_lowercase();
    let schema = serde_json::to_string(&tool.input_schema)
        .unwrap()
        .to_lowercase();
    let images: Vec<String> = motioon_model::media_type::MEDIA_TYPES
        .iter()
        .filter(|t| t.kind == motioon_model::AssetKind::Image)
        .map(|t| {
            t.mime
                .trim_start_matches("image/")
                .trim_end_matches("+xml")
                .to_string()
        })
        .collect();
    for name in &images {
        assert!(
            description.contains(name.as_str()),
            "description lacks {name}"
        );
        assert!(schema.contains(name.as_str()), "url argument lacks {name}");
    }
}

#[test]
fn arguments_that_do_not_fit_a_tool_are_refused_with_what_it_takes() {
    let (s, _) = server();
    let schema = &s.tool_router.get("render_frame").unwrap().input_schema;
    let text = crate::argument_refusal("render_frame", schema, "missing field `at`");
    assert!(
        text.starts_with("render_frame: the arguments could not be read: missing field `at`.")
            && text.contains("`at` (")
            && text.contains("required)")
            && text.contains("`comp`")
            && text.ends_with("Nothing was changed."),
        "{text}"
    );
}

#[tokio::test]
async fn text_drawn_over_another_text_is_found_by_the_layout_check() {
    let (s, _) = server();
    let check = || {
        Parameters(CheckLayoutArgs {
            comp: None,
            format: Some("9x16".into()),
            samples: None,
        })
    };
    let r = s.check_layout(check()).await.unwrap();
    assert!(!text(&r).contains("overlaps"), "{}", text(&r));
    // A stamp put where the subtitle is, over it.
    let r = s
        .apply_ops(ops(json!([{"op": "add_layer", "layer": {
            "id": "stamp", "kind": "text", "text": "SALE", "size": 90, "parent": "card",
            "transform": {"position": [400, 620]}
        }}])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let r = s.check_layout(check()).await.unwrap();
    assert!(
        text(&r).contains("stamp: TEXT overlaps 'subtitle' by"),
        "{}",
        text(&r)
    );
    let after: layout::LayoutCheck = serde_json::from_value(r.structured_content.unwrap()).unwrap();
    assert!(
        after
            .issues
            .iter()
            .any(|i| i.kind == layout::IssueKind::TextOverlap
                && i.layer == "stamp"
                && i.with.as_deref() == Some("subtitle")),
        "{:?}",
        after.issues
    );
}

#[tokio::test]
async fn a_change_a_format_overrides_says_it_does_not_show_there() {
    let (s, _) = server();
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_override", "format": "1x1", "layer": "title", "path": "size", "value": 120},
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "layer": "title", "path": "size", "value": 128},
        ])))
        .await
        .unwrap();
    assert!(
        !is_error(&r)
            && text(&r).contains("title.size is set in 1x1 on its own")
            && text(&r).contains("set_override with format \"1x1\""),
        "{}",
        text(&r)
    );
    // Set in the same batch for that format too: meant, no note.
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "layer": "title", "path": "size", "value": 130},
            {"op": "set_override", "format": "1x1", "layer": "title", "path": "size", "value": 110},
        ])))
        .await
        .unwrap();
    assert!(!text(&r).contains("Note:"), "{}", text(&r));
    // A value no format sets: no note.
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "layer": "title", "path": "letter_spacing", "value": 2},
        ])))
        .await
        .unwrap();
    assert!(!text(&r).contains("Note:"), "{}", text(&r));
}

#[tokio::test]
async fn an_edit_says_what_it_changed_in_the_layout_check() {
    let (s, _) = server();
    let stamp = |dry: bool| {
        Parameters(
            serde_json::from_value::<ApplyOpsArgs>(json!({"dry_run": dry, "ops": [
                {"op": "add_layer", "layer": {
                    "id": "stamp", "kind": "text", "text": "SALE", "size": 90, "parent": "card",
                    "transform": {"position": [400, 620]}
                }}
            ]}))
            .unwrap(),
        )
    };
    // A dry run says it before anything changes.
    let r = s.apply_ops(stamp(true)).await.unwrap();
    assert!(
        text(&r).contains("Layout to fix: 9x16: stamp TEXT overlaps 'subtitle'"),
        "{}",
        text(&r)
    );
    s.apply_ops(stamp(false)).await.unwrap();
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "layer": "stamp", "path": "transform.position", "value": [400, 120]}
        ])))
        .await
        .unwrap();
    assert!(
        text(&r).contains("Fixed: 9x16: stamp TEXT overlaps 'subtitle'"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn a_layer_value_sent_for_one_format_changes_only_that_format() {
    let (s, dir) = server();
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "format": "1x1", "layer": "title", "path": "letter_spacing", "value": 4},
            {"op": "set_layer_value", "format": "9x16", "layer": "title", "path": "size", "value": 140},
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let p = motioon_model::Loaded::open(&dir).unwrap().project;
    let square = p.formats.iter().find(|f| f.id.0 == "1x1").unwrap();
    assert!(
        square
            .overrides
            .iter()
            .any(|o| o.layer.0 == "title" && o.path == "letter_spacing" && o.value == json!(4)),
        "{:?}",
        square.overrides
    );
    let (comp, i) = p.find_layer(&"title".into()).unwrap();
    let LayerKind::Text(t) = &comp.layers[i].kind else {
        panic!("title is text")
    };
    assert_eq!(
        t.letter_spacing,
        Property::Static(0.0),
        "the other formats keep theirs"
    );
    assert_eq!(
        t.size,
        Property::Static(140.0),
        "in the main format it is the layer's value"
    );
    // A format there is not is refused under the name it was sent with.
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "format": "4x5", "layer": "title", "path": "size", "value": 90},
        ])))
        .await
        .unwrap();
    assert!(
        is_error(&r)
            && text(&r)
                .contains("op #0 (set_layer_value): unknown format '4x5'. Options: 9x16, 1x1"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn a_layers_values_of_its_own_in_a_format_are_shown_with_it() {
    let (s, _) = server();
    s.apply_ops(ops(json!([
        {"op": "set_override", "format": "1x1", "layer": "title", "path": "size", "value": 96},
    ])))
    .await
    .unwrap();
    let r = s
        .get_layers(Parameters(GetLayersArgs {
            ids: vec!["title".into(), "subtitle".into()],
            comp: None,
        }))
        .await
        .unwrap();
    // The JSON, then (the title is animated) how to change its keyframes.
    let reply = text(&r);
    let (json_part, hint) = reply.split_once("\nChange keyframes").unwrap();
    assert!(hint.contains("move_keyframes"), "{hint}");
    let layers: Value = serde_json::from_str(json_part).unwrap();
    assert_eq!(
        layers[0]["overridden_in"]["1x1"]["size"],
        json!(96),
        "{}",
        text(&r)
    );
    assert_eq!(
        layers[0]["size"],
        json!(150.0),
        "the layer's own value is as stored"
    );
}

#[test]
fn an_operation_is_shown_only_by_examples_written_out_whole() {
    let examples = crate::docs::op_examples("add_layer");
    assert!(!examples.is_empty());
    assert!(
        examples
            .iter()
            .all(|e| e.matches('{').count() == e.matches('}').count()),
        "{examples:?}"
    );
}

#[tokio::test]
async fn an_edit_in_another_composition_says_what_it_changed_in_its_layout() {
    let (s, _) = server();
    let r = s
        .apply_ops(ops(json!([{"op": "add_layer", "comp": "media", "layer": {
            "id": "media-word", "kind": "text", "text": "FOCUS", "size": 120,
            "transform": {"position": [540, 60]}
        }}])))
        .await
        .unwrap();
    assert!(
        text(&r).contains("Layout to fix: media/9x16: media-word")
            && text(&r).contains("media/9x16: media-word TEXT outside the safe area")
            && text(&r).contains("px on the top"),
        "{}",
        text(&r)
    );
    // Fixed in 9x16 only: the square format's issue is still said.
    let r = s
        .apply_ops(ops(
            json!([{"op": "set_layer_value", "format": "9x16", "layer": "media-word",
            "path": "transform.position", "value": [540, 960]}]),
        ))
        .await
        .unwrap();
    assert!(
        text(&r).contains("Fixed: media/9x16: media-word")
            && text(&r).contains("Layout to fix: media/1x1: media-word")
            && text(&r).contains("set_layer_value with \"format\": \"1x1\""),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn an_operation_that_makes_several_changes_says_what_it_changed() {
    let (s, _) = server();
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_speed", "layer": "audio-voice", "speed": 1.2, "keep_pitch": true}
        ])))
        .await
        .unwrap();
    assert!(
        text(&r).starts_with("1 op(s) applied and saved. Changed: audio-voice.speed = 1.2")
            && text(&r).contains("audio-voice.duration = ")
            && text(&r).contains("audio-voice.keep_pitch = true"),
        "{}",
        text(&r)
    );
    // A picture moved past the frame is said, not asked to be fixed: it may be meant.
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "layer": "media-poster", "path": "transform.position", "value": [1300, 300]}
        ])))
        .await
        .unwrap();
    assert!(
        text(&r).contains("Past the frame now (fine if meant): media/9x16: media-poster")
            && !text(&r).contains("Layout to fix"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn a_layer_moved_in_the_draw_order_says_where_it_is_now() {
    let (s, dir) = server();
    let r = s
        .arrange_layer(Parameters(
            serde_json::from_value::<ArrangeLayerArgs>(
                json!({"layer": "media-poster", "to": "back"}),
            )
            .unwrap(),
        ))
        .await
        .unwrap();
    let p = motioon_model::Loaded::open(&dir).unwrap().project;
    let (comp, _) = p.find_layer(&"media-poster".into()).unwrap();
    let first = comp.layers.iter().find(|l| l.parent.is_none()).unwrap();
    assert_eq!(first.id.0, "media-poster");
    assert!(
        text(&r).contains("Draw order in media, bottom to top: [media-poster], "),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn text_under_a_video_drawn_above_it_is_found_hidden() {
    let (s, _) = server();
    // Put under the clip, where the clip is drawn: hidden.
    let r = s
        .apply_ops(ops(
            json!([{"op": "add_layer", "comp": "media", "index": 0, "layer": {
                "id": "media-word", "kind": "text", "text": "FOCUS", "size": 90,
                "transform": {"position": [300, 1000]}
            }}]),
        ))
        .await
        .unwrap();
    assert!(
        text(&r)
            .contains("Layout to fix: media/9x16: media-word TEXT is hidden under 'media-clip'"),
        "{}",
        text(&r)
    );
    let r = s
        .check_layout(Parameters(CheckLayoutArgs {
            comp: Some("media".into()),
            format: Some("9x16".into()),
            samples: None,
        }))
        .await
        .unwrap();
    assert!(
        text(&r).contains("media-word: TEXT is hidden under 'media-clip'"),
        "{}",
        text(&r)
    );
    // Brought to the front: not hidden any more.
    let r = s
        .arrange_layer(Parameters(
            serde_json::from_value::<ArrangeLayerArgs>(
                json!({"layer": "media-word", "to": "front"}),
            )
            .unwrap(),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let r = s
        .check_layout(Parameters(CheckLayoutArgs {
            comp: Some("media".into()),
            format: Some("9x16".into()),
            samples: None,
        }))
        .await
        .unwrap();
    assert!(!text(&r).contains("hidden under"), "{}", text(&r));
}

#[tokio::test]
async fn without_a_length_a_voices_own_pauses_are_cut_and_a_length_that_finds_none_says_how() {
    let (s, _) = server();
    let r = s
        .add_voiceover(Parameters(AddVoiceoverArgs {
            text: "Fresh bread. [[slnc 350]] Every morning.".into(),
            voice: None,
            language: Some("en".into()),
            rate: Some(220),
            start: None,
            engine: Some("mac".into()),
            model: None,
        }))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let cut = |min: Option<f64>, padding: Option<f64>| CutSilencesArgs {
        layer: "voiceover".into(),
        silences: None,
        fillers: None,
        words: Vec::new(),
        min_silence: min,
        threshold_db: None,
        padding,
        locale: None,
        preview: true,
    };
    // No length given: the voice has no pause of 0.5s, so its own shorter one is cut, and
    // the reply says the length it used.
    let r = s.cut_silences(Parameters(cut(None, None))).await.unwrap();
    assert!(
        text(&r).contains("No pause of 0.5s or more")
            && text(&r).contains("min_silence 0.")
            && text(&r).contains("Would cut 1 pause"),
        "{}",
        text(&r)
    );
    // A length asked for is kept: nothing that long, so it names the pauses it hears and
    // what cuts them.
    let r = s
        .cut_silences(Parameters(cut(Some(0.5), None)))
        .await
        .unwrap();
    assert!(
        text(&r).contains("Nothing to cut") && text(&r).contains("The longest pauses it hears: 0."),
        "{}",
        text(&r)
    );
    // What it says to send cuts the pause.
    let said: Value = {
        let t = text(&r);
        let from = t.find("{\"min_silence\"").unwrap();
        let to = from + t[from..].find('}').unwrap() + 1;
        serde_json::from_str(&t[from..to]).unwrap()
    };
    let r = s
        .cut_silences(Parameters(cut(
            said["min_silence"].as_f64(),
            said["padding"].as_f64(),
        )))
        .await
        .unwrap();
    assert!(text(&r).contains("Would cut 1 pause"), "{}", text(&r));
}

#[tokio::test]
async fn a_project_outside_a_workspace_reads_the_apps_skills() {
    let (s, _) = server();
    let r = s.list_skills().await.unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("no skills of its own") && text(&r).contains("- "),
        "{}",
        text(&r)
    );
    let first = text(&r)
        .lines()
        .find_map(|l| l.strip_prefix("- "))
        .and_then(|l| l.split(':').next())
        .unwrap()
        .to_string();
    let r = s
        .get_skill(Parameters(GetSkillArgs { id: first.clone() }))
        .await
        .unwrap();
    assert!(
        !is_error(&r) && !text(&r).is_empty(),
        "{first}: {}",
        text(&r)
    );
    let r = s
        .get_skill(Parameters(GetSkillArgs {
            id: "flying".into(),
        }))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains(&format!("Options: {first}")),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn a_sound_with_no_words_says_where_captions_could_come_from() {
    let (s, _) = server();
    let say = |s: &MotioonServer| {
        crate::no_words_to_caption(
            s.session().unwrap().project(),
            "no speech found in layer 'tmp-clip'",
        )
    };
    let text = say(&s);
    assert!(
        text.starts_with("No words to caption: no speech found in layer 'tmp-clip'")
            && text.contains("Nothing was added")
            && text.contains("add a text layer")
            && text.contains("there is none in the main composition"),
        "{text}"
    );
    s.apply_ops(ops(json!([{"op": "add_layer", "layer": {
        "id": "music", "kind": "audio", "asset": "voice"
    }}])))
    .await
    .unwrap();
    assert!(
        say(&s).contains("audio and video layers: music"),
        "{}",
        say(&s)
    );
}

#[tokio::test]
async fn one_keyframe_is_added_or_removed_at_a_time() {
    let (s, dir) = server();
    // A static value becomes an animation from it to the new one.
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_keyframe", "layer": "title", "path": "letter_spacing", "t": "1s", "v": 12, "ease": "easeOutCubic"}
        ])))
        .await
        .unwrap();
    assert!(
        !is_error(&r)
            && text(&r)
                .contains("Keyframes now (from the layer's start): title.letter_spacing: 0s, 1s"),
        "{}",
        text(&r)
    );
    // Without a value: the value it has there, held.
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_keyframe", "layer": "title", "path": "letter_spacing", "t": "0.5s"}
        ])))
        .await
        .unwrap();
    assert!(
        text(&r).contains("title.letter_spacing: 0s, 0.5s, 1s"),
        "{}",
        text(&r)
    );
    let p = motioon_model::Loaded::open(&dir).unwrap().project;
    let (comp, i) = p.find_layer(&"title".into()).unwrap();
    let held = motioon_model::inspect::sample_layer_property(
        &comp.layers[i],
        "letter_spacing",
        Time::from_millis(500),
    )
    .unwrap();
    assert!(held.as_f64().is_some_and(|v| v > 0.0 && v < 12.0), "{held}");
    let r = s
        .apply_ops(ops(json!([
            {"op": "remove_keyframe", "layer": "title", "path": "letter_spacing", "t": "0.5s"}
        ])))
        .await
        .unwrap();
    assert!(
        text(&r).contains("title.letter_spacing: 0s, 1s"),
        "{}",
        text(&r)
    );
    let r = s
        .apply_ops(ops(json!([
            {"op": "remove_keyframe", "layer": "title", "path": "letter_spacing", "t": "2s"}
        ])))
        .await
        .unwrap();
    assert!(
        is_error(&r)
            && text(&r).contains("op #0 (remove_keyframe): title.letter_spacing has no keyframe at 2s (its keyframes: 0s, 1s)"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn keyframes_are_moved_in_time_and_copied_to_another_layer() {
    let (s, dir) = server();
    // The title's entrance (scale and opacity keys from 0.3s) half a second later.
    let r = s
        .apply_ops(ops(
            json!([{"op": "move_keyframes", "layer": "title", "by": "0.5s"}]),
        ))
        .await
        .unwrap();
    assert!(
        !is_error(&r)
            && text(&r).contains("title.transform.scale: 0.8s, 1.6s")
            && text(&r).contains("title.opacity: 0.8s, 1.2s"),
        "{}",
        text(&r)
    );
    // The scale pop copied onto the subtitle, starting at 2s, spacing kept.
    let r = s
        .apply_ops(ops(
            json!([{"op": "copy_keyframes", "layer": "title", "path": "transform.scale",
            "to_layer": "subtitle", "at": "2s"}]),
        ))
        .await
        .unwrap();
    assert!(
        text(&r).contains("subtitle.transform.scale: 2s, 2.8s"),
        "{}",
        text(&r)
    );
    let p = motioon_model::Loaded::open(&dir).unwrap().project;
    let (comp, i) = p.find_layer(&"subtitle".into()).unwrap();
    let v = motioon_model::inspect::sample_layer_property(
        &comp.layers[i],
        "transform.scale",
        Time::from_secs_f64(2.0),
    )
    .unwrap();
    assert_eq!(v, json!([0.8, 0.8]));
    let r = s
        .apply_ops(ops(
            json!([{"op": "move_keyframes", "layer": "title", "path": "size", "by": "1s"}]),
        ))
        .await
        .unwrap();
    assert!(
        is_error(&r)
            && text(&r).contains("op #0 (move_keyframes): title.size has no keyframes (animated: "),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn the_anchor_moves_without_the_layer_moving_on_screen() {
    let (s, _) = server();
    let corners = |s: &MotioonServer| {
        let p = s.session().unwrap().project().clone();
        let f = p.main_format().unwrap().clone();
        let g = s.geometry(&p, &f, Time::from_secs_f64(1.5)).unwrap();
        let g = g.into_iter().find(|g| g.id.0 == "title").unwrap();
        g.drawn_corners()
            .iter()
            .map(|c| ((c.x * 10.0).round(), (c.y * 10.0).round()))
            .collect::<Vec<_>>()
    };
    let before = corners(&s);
    let square = |s: &MotioonServer| {
        let p = s.session().unwrap().project().clone();
        let f = p.formats.iter().find(|f| f.id.0 == "1x1").unwrap().clone();
        let (resolved, _) = p.for_format(&f.id, &Default::default());
        let g = s.geometry(&resolved, &f, Time::from_secs_f64(1.5)).unwrap();
        let g = g.into_iter().find(|g| g.id.0 == "title").unwrap();
        g.drawn_corners()
            .iter()
            .map(|c| ((c.x * 10.0).round(), (c.y * 10.0).round()))
            .collect::<Vec<_>>()
    };
    let square_before = square(&s);
    let r = s
        .set_anchor(Parameters(
            serde_json::from_value::<SetAnchorArgs>(json!({"layer": "title", "anchor": "bottom"}))
                .unwrap(),
        ))
        .await
        .unwrap();
    assert!(
        !is_error(&r)
            && text(&r).contains("transform.anchor = [0.5,1.0]")
            && text(&r).contains("transform.position = ")
            && text(&r).contains("stays where it was"),
        "{}",
        text(&r)
    );
    assert_eq!(corners(&s), before, "the layer stays put on screen");
    assert!(text(&r).contains("its own position in 1x1"), "{}", text(&r));
    assert_eq!(
        square(&s),
        square_before,
        "and in the format that places it on its own"
    );
    let r = s
        .set_anchor(Parameters(
            serde_json::from_value::<SetAnchorArgs>(
                json!({"layer": "title", "anchor": "underneath"}),
            )
            .unwrap(),
        ))
        .await
        .unwrap();
    assert!(
        is_error(&r)
            && text(&r).contains(
                "unknown anchor 'underneath'. Options: [x, y] from 0 to 1, or center, top"
            ),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn an_asset_of_the_project_is_placed_in_a_composition_at_a_time() {
    let (s, dir) = server();
    let r = s
        .apply_ops(ops(json!([{"op": "place_asset", "asset": "poster", "comp": "fx", "at": "1.5s", "id": "fx-poster"}])))
        .await
        .unwrap();
    assert!(
        !is_error(&r)
            && text(&r).contains("Added layers: fx-poster (")
            && text(&r).contains("px on screen: scale 4 is 4× the file's"),
        "{}",
        text(&r)
    );
    let p = motioon_model::Loaded::open(&dir).unwrap().project;
    let (comp, i) = p.find_layer(&"fx-poster".into()).unwrap();
    assert_eq!(comp.id.0, "fx");
    assert_eq!(comp.layers[i].start, Time::from_secs_f64(1.5));
    assert_eq!(i, comp.layers.len() - 1, "on top");
    let r = s
        .apply_ops(ops(json!([{"op": "place_asset", "asset": "poster", "comp": "fx", "index": 0, "id": "fx-back"}])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let p = motioon_model::Loaded::open(&dir).unwrap().project;
    assert_eq!(
        p.find_layer(&"fx-back".into()).unwrap().1,
        0,
        "at the bottom when asked"
    );
    let r = s
        .apply_ops(ops(json!([{"op": "place_asset", "asset": "posterr"}])))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("op #0 (place_asset): no asset 'posterr'. Options: "),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn a_text_is_laid_on_a_half_circle_made_to_its_length() {
    let (s, dir) = server();
    let fit = |shape: &str, layer: &str| {
        Parameters(
            serde_json::from_value::<FitTextPathArgs>(json!({"layer": layer, "shape": shape}))
                .unwrap(),
        )
    };
    let r = s.fit_text_path(fit("top arc", "title")).await.unwrap();
    assert!(
        !is_error(&r)
            && text(&r).contains("now runs along the top half of a")
            && text(&r).contains("px above it")
            && (text(&r).contains("Layout to fix") || text(&r).contains("nothing new to fix")),
        "{}",
        text(&r)
    );
    let p = motioon_model::Loaded::open(&dir).unwrap().project;
    let (comp, i) = p.find_layer(&"title".into()).unwrap();
    let layer = serde_json::to_value(&comp.layers[i]).unwrap();
    let shape = &layer["path"]["shape"];
    assert_eq!(
        (
            shape["type"].as_str(),
            shape["start"].as_f64(),
            shape["end"].as_f64()
        ),
        (Some("ellipse"), Some(180.0), Some(360.0)),
        "{layer}"
    );
    // Half its length is a little more than the text: the text fills the arc, no more.
    let d = shape["size"][0].as_f64().unwrap();
    assert!(d > 150.0, "{d}");
    let r = s.fit_text_path(fit("spiral", "title")).await.unwrap();
    assert!(
        is_error(&r)
            && text(&r)
                .contains("unknown shape 'spiral'. Options: top_arc, bottom_arc, circle, wave"),
        "{}",
        text(&r)
    );
    let r = s.fit_text_path(fit("circle", "card")).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("'card' is not a text layer"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn generator_params_sent_as_json_text_are_read() {
    let (s, dir) = server();
    // As agents send it: the params object written out as a string.
    let r = s
        .use_generator(Parameters(
            serde_json::from_value::<UseGeneratorArgs>(json!({
                "id": "animated-chart",
                "save_as": "sales",
                "params": "{\"title\":\"Monthly sales\",\"items\":[{\"label\":\"Jan\",\"value\":40},{\"label\":\"Apr\",\"value\":90}]}"
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let doc = std::fs::read_to_string(dir.join("project.json")).unwrap();
    assert!(
        doc.contains("\"Jan\"") && doc.contains("\"Apr\"") && doc.contains("\"90\""),
        "the labels are under the bars, the values over them"
    );
}

#[tokio::test]
async fn the_docs_give_only_the_parts_that_mention_a_word() {
    let (s, _) = server();
    let r = s
        .get_docs(Parameters(GetDocsArgs {
            topic: Some("ops".into()),
            find: Some("keep_pitch".into()),
        }))
        .await
        .unwrap();
    let t = text(&r);
    assert!(
        !is_error(&r) && t.contains("part(s) mentioning 'keep_pitch'") && t.contains("set_speed"),
        "{t}"
    );
    let whole = text(
        &s.get_docs(Parameters(GetDocsArgs {
            topic: Some("ops".into()),
            find: None,
        }))
        .await
        .unwrap(),
    );
    assert!(
        t.len() * 5 < whole.len(),
        "much shorter than the page: {} of {}",
        t.len(),
        whole.len()
    );
    // Across every topic without one.
    let r = s
        .get_docs(Parameters(GetDocsArgs {
            topic: None,
            find: Some("set_anchor".into()),
        }))
        .await
        .unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("set_anchor"),
        "{}",
        text(&r)
    );
    let r = s
        .get_docs(Parameters(GetDocsArgs {
            topic: Some("ops".into()),
            find: Some("zzzzz".into()),
        }))
        .await
        .unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("No part of the docs mentions 'zzzzz'"),
        "{}",
        text(&r)
    );
    // Written as JSON with its quotes, or with other spacing: the words are looked for.
    let r = s
        .get_docs(Parameters(GetDocsArgs {
            topic: None,
            find: Some("kind: \"image\"".into()),
        }))
        .await
        .unwrap();
    assert!(!is_error(&r) && text(&r).contains("image"), "{}", text(&r));
    // A tool's name, looked for in a topic that does not have it: the tool's own description.
    let r = s
        .get_docs(Parameters(GetDocsArgs {
            topic: Some("ops".into()),
            find: Some("set_anchor".into()),
        }))
        .await
        .unwrap();
    assert!(
        !is_error(&r) && text(&r).starts_with("set_anchor is a tool: Move a layer's anchor"),
        "{}",
        text(&r)
    );
    // A word in a tool's name brings that tool's description along with the docs' parts.
    let r = s
        .get_docs(Parameters(GetDocsArgs {
            topic: None,
            find: Some("anchor".into()),
        }))
        .await
        .unwrap();
    assert!(
        text(&r).starts_with("set_anchor is a tool: ")
            && text(&r).contains("part(s) mentioning 'anchor'"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn every_format_is_seen_in_one_image() {
    let (s, _) = server();
    let r = s
        .render_frame(Parameters(
            serde_json::from_value::<RenderFrameArgs>(
                json!({"at": "1s", "format": "all", "scale": 0.2}),
            )
            .unwrap(),
        ))
        .await
        .unwrap();
    assert!(
        !is_error(&r)
            && text(&r).contains("every format left to right: 9x16 (")
            && text(&r).contains("1x1 ("),
        "{}",
        text(&r)
    );
    let r = s
        .render_contact_sheet(Parameters(
            serde_json::from_value::<ContactSheetArgs>(json!({"count": 3, "format": "all"}))
                .unwrap(),
        ))
        .await
        .unwrap();
    assert!(
        !is_error(&r)
            && text(&r).contains("one row per format (row 1: 9x16")
            && text(&r).contains("row 2: 1x1"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn all_formats_of_a_project_with_one_is_that_one() {
    let (s, _ws, _project) = workspace_server();
    let r = s
        .render_frame(Parameters(
            serde_json::from_value::<RenderFrameArgs>(
                json!({"at": "1s", "format": "all", "scale": 0.2}),
            )
            .unwrap(),
        ))
        .await
        .unwrap();
    assert!(
        !is_error(&r) && text(&r).contains("format 9x16"),
        "{}",
        text(&r)
    );
    let r = s
        .render_contact_sheet(Parameters(
            serde_json::from_value::<ContactSheetArgs>(json!({"count": 2, "format": "all"}))
                .unwrap(),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
}

#[tokio::test]
async fn a_forked_component_says_what_it_takes() {
    let (s, _ws, _project) = workspace_server();
    let r = s
        .fork_from_library(Parameters(
            serde_json::from_value::<ForkFromLibraryArgs>(json!({"id": "lower-third"})).unwrap(),
        ))
        .await
        .unwrap();
    assert!(
        !is_error(&r)
            && text(&r).contains("its variables: name, role")
            && text(&r).contains(" long;"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn a_component_bound_to_a_new_brand_color_is_used_in_its_project() {
    let (s, _, _) = workspace_server();
    let set = Parameters(
        serde_json::from_value::<SetDesignSystemArgs>(
            json!({"colors": [{"id": "lower-third-surface", "value": "#241e1a"}]}),
        )
        .unwrap(),
    );
    assert!(!is_error(&s.set_design_system(set).await.unwrap()));
    let r = s
        .apply_ops(ops(json!([
            {"op": "add_composition", "composition": {"id": "lt", "duration": "4s", "layers": [
                {"id": "lt-panel", "kind": "shape", "shape": {"type": "rect", "size": [600, 120]},
                 "fills": [{"type": "solid", "color": {"var": "brand.lower-third-surface"}}]}
            ]}}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let save = Parameters(
        serde_json::from_value::<SaveComponentArgs>(json!({"id": "lower-third", "comp": "lt"}))
            .unwrap(),
    );
    let r = s.save_component(save).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let use_it = Parameters(
        serde_json::from_value::<UseComponentArgs>(json!({"id": "lower-third", "start": "1s"}))
            .unwrap(),
    );
    let r = s.use_component(use_it).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
}

#[tokio::test]
async fn a_video_is_shown_whole_in_a_format_over_a_blurred_copy() {
    let (s, _) = server();
    let fit = |layer: &str| {
        Parameters(
            serde_json::from_value::<ReframeArgs>(json!({"layer": layer, "format": "1x1"}))
                .unwrap(),
        )
    };
    let r = s.fit_with_blur(fit("media-clip")).await.unwrap();
    assert!(
        !is_error(&r)
            && text(&r).contains("over \"media-clip-backdrop\"")
            && text(&r).contains("is a copy, not linked"),
        "{}",
        text(&r)
    );
    let r = s
        .get_layers(Parameters(GetLayersArgs {
            ids: vec!["media-clip-backdrop".into()],
            comp: None,
        }))
        .await
        .unwrap();
    assert!(
        text(&r).contains("is a blurred copy of \"media-clip\""),
        "{}",
        text(&r)
    );
    // Drawn in either format without error; shown only in the one it was made for.
    for format in ["1x1", "9x16"] {
        let r = s
            .render_frame(Parameters(
                serde_json::from_value::<RenderFrameArgs>(
                    json!({"comp": "media", "at": "1s", "format": format, "scale": 0.2}),
                )
                .unwrap(),
            ))
            .await
            .unwrap();
        assert!(!is_error(&r), "{format}: {}", text(&r));
    }
    let project = s.session().unwrap().project().clone();
    let shown = |format: &str| {
        let (resolved, _) = project.for_format(&format.into(), &Default::default());
        let (c, i) = resolved.find_layer(&"media-clip-backdrop".into()).unwrap();
        !c.layers[i].hidden
    };
    assert!(shown("1x1") && !shown("9x16"));
    let r = s.fit_with_blur(fit("media-title")).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("'media-title' is not a video layer"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn a_voice_is_made_deeper_and_a_shift_too_far_is_refused() {
    let (s, _) = server();
    let r = s
        .apply_ops(ops(
            json!([{"op": "set_pitch", "layer": "audio-voice", "semitones": -3}]),
        ))
        .await
        .unwrap();
    assert!(
        !is_error(&r)
            && text(&r)
                .contains("audio-voice: pitch -3 semitones (deeper), speed and length unchanged"),
        "{}",
        text(&r)
    );
    let overview = text(&s.get_overview().await.unwrap());
    assert!(overview.contains("pitch -3 semitones"), "{overview}");
    let r = s
        .apply_ops(ops(
            json!([{"op": "set_pitch", "layer": "audio-voice", "semitones": 20}]),
        ))
        .await
        .unwrap();
    assert!(
        is_error(&r)
            && text(&r).contains("op #0 (set_pitch): pitch 20 is outside -12..12 semitones"),
        "{}",
        text(&r)
    );
    let r = s
        .apply_ops(ops(
            json!([{"op": "set_pitch", "layer": "title", "semitones": 2}]),
        ))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("'title' is not a video or audio layer"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn a_fill_is_blended_by_its_path_and_shown_in_the_overview() {
    let (s, _) = server();
    let r = s
        .apply_ops(ops(json!([{"op": "set_layer_value", "layer": "title", "path": "fills.0.blend", "value": "multiply"}])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let overview = text(&s.get_overview().await.unwrap());
    assert!(overview.contains("fill_blend=[0:multiply]"), "{overview}");
    let r = s
        .apply_ops(ops(json!([{"op": "set_layer_value", "layer": "title", "path": "fills.0.blend", "value": "smudge"}])))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("multiply"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn a_fill_is_added_by_the_index_past_the_last_and_undo_takes_it_out() {
    let (s, _) = server();
    let fills = |s: &MotioonServer| {
        let session = s.session.lock().unwrap();
        let (comp, i) = session.project().find_layer(&"cta".into()).unwrap();
        match &comp.layers[i].kind {
            motioon_model::LayerKind::Shape(sh) => sh.fills.len(),
            _ => panic!("cta is a shape"),
        }
    };
    let before = fills(&s);
    let r = s
        .apply_ops(ops(
            json!([{"op": "set_layer_value", "layer": "cta", "path": format!("fills.{before}"),
            "value": {"type": "solid", "color": "#ffffff", "opacity": 0.3, "blend": "screen"}}]),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(fills(&s), before + 1);
    // A field of a fill that is not there says how to add one.
    let r = s
        .apply_ops(ops(json!([{"op": "set_layer_value", "layer": "cta", "path": format!("fills.{}.blend", before + 1), "value": "screen"}])))
        .await
        .unwrap();
    assert!(is_error(&r), "{}", text(&r));
    assert!(
        text(&r).contains(&format!("add one with path 'fills.{}'", before + 1)),
        "{}",
        text(&r)
    );
    s.undo(steps(1)).await.unwrap();
    assert_eq!(fills(&s), before);
}

#[tokio::test]
async fn a_fill_added_by_index_in_one_format_stays_in_that_format() {
    let (s, _) = server();
    let (format, len) = {
        let session = s.session.lock().unwrap();
        let p = session.project();
        let (comp, i) = p.find_layer(&"cta".into()).unwrap();
        let len = match &comp.layers[i].kind {
            motioon_model::LayerKind::Shape(sh) => sh.fills.len(),
            _ => panic!("cta is a shape"),
        };
        (p.formats[1].id.to_string(), len)
    };
    let r = s
        .apply_ops(ops(json!([{"op": "set_layer_value", "layer": "cta", "format": format,
            "path": format!("fills.{len}"), "value": {"type": "solid", "color": "#ffffff", "blend": "screen"}}])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let session = s.session.lock().unwrap();
    let p = session.project();
    let (resolved, _) = p.for_format(&format.as_str().into(), session.inherited());
    let fills = |p: &motioon_model::Project| {
        let (comp, i) = p.find_layer(&"cta".into()).unwrap();
        match &comp.layers[i].kind {
            motioon_model::LayerKind::Shape(sh) => sh.fills.len(),
            _ => 0,
        }
    };
    assert_eq!(fills(&resolved), len + 1, "the format has the new fill");
    assert_eq!(fills(p), len, "the base keeps its fills");
}

#[tokio::test]
async fn an_effect_is_put_in_the_layers_space_by_its_path_and_shown_in_the_overview() {
    let (s, _) = server();
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "layer": "cta", "path": "effects", "value": [{"type": "drop_shadow"}, {"type": "grain"}]},
            {"op": "set_layer_value", "layer": "cta", "path": "effects.0.space", "value": "layer"}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let overview = text(&s.get_overview().await.unwrap());
    assert!(
        overview.contains("effects=[drop_shadow space=layer,grain]"),
        "{overview}"
    );
    let r = s
        .apply_ops(ops(json!([{"op": "set_layer_value", "layer": "cta", "path": "effects.1.space", "value": "screen"}])))
        .await
        .unwrap();
    assert!(is_error(&r), "{}", text(&r));
}

#[tokio::test]
async fn a_layer_named_by_id_in_a_layer_operation_is_read_as_the_layer() {
    let (s, _) = server();
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "id": "cta", "path": "opacity", "value": 0.5},
            {"op": "move_layer", "id": "cta", "index": 0},
            {"op": "remove_layer", "id": "subtitle"}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let session = s.session.lock().unwrap();
    let p = session.project();
    assert!(p.find_layer(&"subtitle".into()).is_none());
    let (comp, i) = p.find_layer(&"cta".into()).unwrap();
    assert_eq!(i, 0);
    assert_eq!(
        serde_json::to_value(&comp.layers[i]).unwrap()["opacity"],
        json!(0.5)
    );
}

#[tokio::test]
async fn a_precomp_passes_through_and_another_layer_is_told_it_cannot() {
    let (s, _) = server();
    let r = s
        .apply_ops(ops(json!([{"op": "set_layer_value", "layer": "promo-tag", "path": "blend", "value": "pass_through"}])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let overview = text(&s.get_overview().await.unwrap());
    assert!(overview.contains("blend=pass_through"), "{overview}");
    let r = s
        .apply_ops(ops(json!([{"op": "set_layer_value", "layer": "cta", "path": "blend", "value": "pass_through"}])))
        .await
        .unwrap();
    assert!(is_error(&r), "{}", text(&r));
    assert!(
        text(&r).contains("pass_through is for a precomp"),
        "{}",
        text(&r)
    );
    let docs = text(
        &s.get_docs(Parameters(GetDocsArgs {
            topic: None,
            find: Some("pass_through".into()),
        }))
        .await
        .unwrap(),
    );
    assert!(docs.contains("\"value\": \"pass_through\""), "{docs}");
}

#[tokio::test]
async fn a_stroke_is_blended_by_its_path_and_shown_in_the_overview() {
    let (s, _) = server();
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "layer": "cta", "path": "strokes", "value": ["#ffffff"]},
            {"op": "set_layer_value", "layer": "cta", "path": "strokes.0.blend", "value": "difference"}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let overview = text(&s.get_overview().await.unwrap());
    assert!(
        overview.contains("stroke_blend=[0:difference]"),
        "{overview}"
    );
}

#[tokio::test]
async fn a_shader_drawing_on_the_layer_is_written_and_a_reserved_param_is_refused() {
    let (s, _) = server();
    let code = "fn effect(pos: vec2<f32>) -> vec4<f32> {\n    let stripe = step(0.5, fract(layer_pos(pos).x / 40.0));\n    return sample(pos) * (0.4 + 0.6 * stripe);\n}";
    let r = s
        .write_shader(Parameters(WriteShaderArgs {
            name: "stripes".into(),
            code: code.into(),
        }))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let r = s
        .write_shader(Parameters(WriteShaderArgs {
            name: "bad".into(),
            code: format!("// @param layer_size 1\n{code}"),
        }))
        .await
        .unwrap();
    assert!(is_error(&r), "{}", text(&r));
    assert!(text(&r).contains("reserved"), "{}", text(&r));
}

#[tokio::test]
async fn a_hidden_text_is_told_the_operation_that_shows_it_and_the_operation_works() {
    let (s, _) = server();
    let r = s
        .apply_ops(ops(
            json!([{"op": "add_layer", "comp": "media", "index": 0, "layer": {
                "id": "media-word", "kind": "text", "text": "FOCUS", "size": 90,
                "transform": {"position": [300, 1000]}
            }}]),
        ))
        .await
        .unwrap();
    let reply = text(&r);
    let hint = "to show 'media-word' above 'media-clip': ";
    let at = reply.find(hint).unwrap_or_else(|| panic!("{reply}")) + hint.len();
    let op = &reply[at..reply[at..].find('}').map(|e| at + e + 1).unwrap()];
    let op: serde_json::Value = serde_json::from_str(op).unwrap();
    let r = s.apply_ops(ops(json!([op]))).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(text(&r).contains("Fixed: "), "{}", text(&r));
    assert!(!text(&r).contains("Layout to fix"), "{}", text(&r));
}

#[test]
fn looking_up_how_to_reorder_layers_finds_move_layer() {
    for word in ["reorder", "above", "front"] {
        let found = crate::docs::find_parts(Some("ops"), word).unwrap();
        assert!(found.contains("\"op\": \"move_layer\""), "{word}: {found}");
    }
}

#[test]
fn the_text_topic_names_the_tool_that_runs_text_along_a_path() {
    let found = crate::docs::find_parts(Some("text"), "fit_text_path").unwrap();
    assert!(found.contains("\"shape\": \"top_arc\""), "{found}");
}

/// The operation a layout note suggests for `layer` ("move it …: {op}"), as sent back.
fn suggested_move(reply: &str, layer: &str) -> serde_json::Value {
    let lead = format!("{{\"op\": \"set_layer_value\", \"layer\": \"{layer}\"");
    let at = reply
        .find(&lead)
        .unwrap_or_else(|| panic!("no move for {layer}: {reply}"));
    let end = at + reply[at..].find('}').unwrap() + 1;
    serde_json::from_str(&reply[at..end]).unwrap()
}

#[tokio::test]
async fn the_move_a_layout_note_suggests_clears_the_issue_in_its_format() {
    let (s, _) = server();
    // Past the right edge of the tall format, and below the square's bottom.
    let r = s
        .apply_ops(ops(
            json!([{"op": "add_layer", "layer": {"id": "far", "kind": "text",
            "text": "FAR OUT", "size": 90, "transform": {"position": [1050, 1250]}}}]),
        ))
        .await
        .unwrap();
    assert!(text(&r).contains("move it left"), "{}", text(&r));
    let op = suggested_move(&text(&r), "far");
    assert!(op.get("format").is_none(), "the main format's move: {op}");
    let r = s.apply_ops(ops(json!([op]))).await.unwrap();
    assert!(text(&r).contains("Fixed: 9x16: far"), "{}", text(&r));
    assert!(
        !text(&r).contains("Layout to fix: 9x16: far"),
        "{}",
        text(&r)
    );

    // What is left is the square's, moved there alone.
    let op = suggested_move(&text(&r), "far");
    assert_eq!(op["format"], "1x1", "{op}");
    let r = s.apply_ops(ops(json!([op]))).await.unwrap();
    assert!(text(&r).contains("Fixed: 1x1: far"), "{}", text(&r));
    assert!(!text(&r).contains("Layout to fix"), "{}", text(&r));
    // The tall format kept its place.
    let check = text(
        &s.check_layout(Parameters(CheckLayoutArgs {
            comp: None,
            format: Some("9x16".into()),
            samples: None,
        }))
        .await
        .unwrap(),
    );
    assert!(!check.contains("- far:"), "{check}");
}

#[tokio::test]
async fn the_move_a_layout_note_suggests_takes_a_text_off_another() {
    let (s, _) = server();
    // Two lines on top of each other in a composition of their own.
    let r = s
        .apply_ops(ops(json!([
            {"op": "add_composition", "composition": {"id": "lines", "duration": "2s", "layers": [
                {"id": "lower-line", "kind": "text", "text": "FIRST LINE", "size": 80,
                 "transform": {"position": [540, 500]}},
                {"id": "upper-line", "kind": "text", "text": "SECOND LINE", "size": 80,
                 "transform": {"position": [540, 530]}}
            ]}}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let check = |s: &MotioonServer| {
        let s = s.clone();
        async move {
            text(
                &s.check_layout(Parameters(CheckLayoutArgs {
                    comp: Some("lines".into()),
                    format: None,
                    samples: None,
                }))
                .await
                .unwrap(),
            )
        }
    };
    let before = check(&s).await;
    assert!(
        before.contains("upper-line: TEXT overlaps 'lower-line'"),
        "{before}"
    );
    let op = suggested_move(&before, "upper-line");
    let r = s.apply_ops(ops(json!([op]))).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let after = check(&s).await;
    assert!(!after.contains("overlaps"), "{after}");
}

#[tokio::test]
async fn a_move_with_no_room_clear_of_other_texts_says_it_may_land_on_one() {
    let (s, _) = server();
    // The frame filled with lines top to bottom, and one more below the frame: wherever it
    // goes back in, it lands on a line.
    let mut layers: Vec<Value> = (0..14)
        .map(|i| {
            json!({"id": format!("row-{i}"), "kind": "text", "text": "WIDE ROW OF TEXT", "size": 110,
                "transform": {"position": [540, 120 + 130 * i]}})
        })
        .collect();
    layers.push(
        json!({"id": "late", "kind": "text", "text": "WIDE ROW OF TEXT", "size": 110,
        "transform": {"position": [540, 2050]}}),
    );
    let r = s
        .apply_ops(ops(json!([
            {"op": "add_composition", "composition": {"id": "full", "duration": "2s", "layers": layers}}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let report = text(
        &s.check_layout(Parameters(CheckLayoutArgs {
            comp: Some("full".into()),
            format: None,
            samples: None,
        }))
        .await
        .unwrap(),
    );
    let line = report
        .lines()
        .find(|l| l.contains("- late:"))
        .unwrap_or_else(|| panic!("{report}"));
    assert!(line.contains("\"op\": \"set_layer_value\""), "{line}");
    assert!(line.contains("so it may land on one"), "{line}");
}

#[tokio::test]
async fn a_layer_inside_a_parent_is_told_its_move_in_the_parents_coordinates() {
    let (s, _) = server();
    // The title is the card's child: pushed above the square's top.
    let r = s
        .apply_ops(ops(
            json!([{"op": "set_layer_value", "layer": "title", "format": "1x1",
            "path": "transform.position", "value": [400, -500]}]),
        ))
        .await
        .unwrap();
    let op = suggested_move(&text(&r), "title");
    assert_eq!(op["format"], "1x1", "{op}");
    let r = s.apply_ops(ops(json!([op]))).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert!(text(&r).contains("Fixed: 1x1: title"), "{}", text(&r));
    assert!(
        !text(&r).contains("Layout to fix: 1x1: title"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn find_takes_several_things_at_once() {
    let (s, _) = server();
    let docs = text(
        &s.get_docs(Parameters(GetDocsArgs {
            topic: Some("ops".into()),
            find: Some("move_keyframes|copy_keyframes".into()),
        }))
        .await
        .unwrap(),
    );
    assert!(docs.contains("{\"op\": \"move_keyframes\""), "{docs}");
    assert!(docs.contains("{\"op\": \"copy_keyframes\""), "{docs}");
    // A comma reads the same, and each tool asked for leads with its description.
    let docs = text(
        &s.get_docs(Parameters(GetDocsArgs {
            topic: None,
            find: Some("fit_text_path, set_anchor".into()),
        }))
        .await
        .unwrap(),
    );
    assert!(docs.contains("fit_text_path is a tool"), "{docs}");
    assert!(docs.contains("set_anchor is a tool"), "{docs}");
}

#[tokio::test]
async fn a_thin_shape_across_a_text_is_said_but_not_counted() {
    let (s, _) = server();
    let check = |s: &MotioonServer| {
        let s = s.clone();
        async move {
            s.check_layout_core(CheckLayoutArgs {
                comp: None,
                format: None,
                samples: None,
            })
            .unwrap()
        }
    };
    let (_, before) = check(&s).await;
    // A thin line straight through the subtitle, not its parent.
    let r = s
        .apply_ops(ops(
            json!([{"op": "add_layer", "layer": {"id": "rule", "kind": "shape",
            "shape": {"type": "rect", "size": [500, 6]}, "fills": ["#ffffff"],
            "parent": "card", "transform": {"position": [400, 620]}}}]),
        ))
        .await
        .unwrap();
    assert!(
        text(&r).contains("On a thin shape (fine if meant): 9x16: subtitle on 'rule'"),
        "{}",
        text(&r)
    );
    let (report, after) = check(&s).await;
    assert!(report.contains("· subtitle sits on 'rule'"), "{report}");
    assert_eq!(after.issues.len(), before.issues.len(), "{report}");
    assert!(
        after
            .on_shapes
            .iter()
            .any(|o| o.text == "subtitle" && o.shape == "rule")
    );
}

#[tokio::test]
async fn nudge_moves_a_keyframed_layer_alike_and_a_format_alone() {
    let (s, _) = server();
    let pos = |s: &MotioonServer, id: &str| {
        let p = s.snapshot().unwrap().0;
        let (c, i) = p.find_layer(&id.into()).unwrap();
        serde_json::to_value(&c.layers[i].transform.position).unwrap()
    };
    // The subtitle's position is keyframed: every keyframe moves alike.
    let before = pos(&s, "subtitle");
    let r = s
        .apply_ops(ops(
            json!([{"op": "nudge", "layer": "subtitle", "by": [10, -20]}]),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let after = pos(&s, "subtitle");
    for (a, b) in before["keyframes"]
        .as_array()
        .unwrap()
        .iter()
        .zip(after["keyframes"].as_array().unwrap())
    {
        assert_eq!(
            b["v"][0].as_f64().unwrap(),
            a["v"][0].as_f64().unwrap() + 10.0
        );
        assert_eq!(
            b["v"][1].as_f64().unwrap(),
            a["v"][1].as_f64().unwrap() - 20.0
        );
    }
    // In one format only: an override there, the main one as it was.
    let r = s
        .apply_ops(ops(
            json!([{"op": "nudge", "layer": "cta", "by": [0, -100], "format": "1x1"}]),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(pos(&s, "cta"), json!([540.0, 1400.0]));
}

#[tokio::test]
async fn nudge_in_a_format_moves_the_motion_that_format_keeps_of_its_own() {
    let (s, _) = server();
    // The cta moves only in 1x1: its keyframes are that format's own.
    let r = s
        .apply_ops(ops(
            json!([{"op": "set_layer_value", "layer": "cta", "format": "1x1",
            "path": "transform.position", "value": {"keyframes": [
                {"t": "0s", "v": [540, 900]}, {"t": "1s", "v": [540, 800]}]}}]),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let r = s
        .apply_ops(ops(
            json!([{"op": "nudge", "layer": "cta", "by": [20, -30], "format": "1x1"}]),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let project = s.snapshot().unwrap().0;
    let own = project
        .format(&"1x1".into())
        .unwrap()
        .overrides
        .iter()
        .find(|o| o.layer.0 == "cta" && o.path == "transform.position")
        .map(|o| o.value.clone())
        .unwrap();
    let keys: Vec<[f64; 2]> = own["keyframes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| [k["v"][0].as_f64().unwrap(), k["v"][1].as_f64().unwrap()])
        .collect();
    assert_eq!(keys, vec![[560.0, 870.0], [560.0, 770.0]], "{own}");
    // The main format's position is as it was.
    let (c, i) = project.find_layer(&"cta".into()).unwrap();
    assert_eq!(
        serde_json::to_value(&c.layers[i].transform.position).unwrap(),
        json!([540.0, 1400.0])
    );
}

#[tokio::test]
async fn a_keyframed_layer_is_told_the_nudge_that_clears_its_issue() {
    let (s, _) = server();
    // The subtitle moves (keyframed): pushed past the square's right edge.
    let r = s
        .apply_ops(ops(
            json!([{"op": "nudge", "layer": "subtitle", "by": [700, 0], "format": "1x1"}]),
        ))
        .await
        .unwrap();
    let reply = text(&r);
    let lead = "{\"op\": \"nudge\", \"layer\": \"subtitle\"";
    let at = reply.find(lead).unwrap_or_else(|| panic!("{reply}"));
    let end = at + reply[at..].find('}').unwrap() + 1;
    let op: serde_json::Value = serde_json::from_str(&reply[at..end]).unwrap();
    assert_eq!(op["format"], "1x1", "{op}");
    let r = s.apply_ops(ops(json!([op]))).await.unwrap();
    assert!(text(&r).contains("Fixed: 1x1: subtitle"), "{}", text(&r));
    assert!(
        !text(&r).contains("Layout to fix: 1x1: subtitle"),
        "{}",
        text(&r)
    );
}

#[test]
fn a_layout_issue_says_its_move_in_words_and_as_an_operation_alike() {
    let issue = layout::LayoutIssue {
        format: "1x1".into(),
        layer: "title".into(),
        kind: layout::IssueKind::TextOutsideSafeArea,
        amount_px: 40.0,
        first_at: motioon_model::Time::ZERO,
        with: None,
        edge: Some("right".into()),
        shift: Some([-42.0, 12.0]),
        position: Some([500.0, 412.0]),
        by: Some([-42.0, 12.0]),
        crowded: false,
    };
    assert_eq!(
        issue.move_words().as_deref(),
        Some("left 42 px and down 12 px")
    );
    let hint = issue.move_hint("9x16");
    assert!(
        hint.starts_with(" (move it left 42 px and down 12 px: "),
        "{hint}"
    );
    assert!(hint.contains("\"format\": \"1x1\""), "{hint}");
    assert!(!hint.contains("may land on"), "{hint}");
    // A move with no clear spot says so, after the operation.
    let crowded = layout::LayoutIssue {
        crowded: true,
        ..issue
    };
    let hint = crowded.move_hint("9x16");
    assert!(
        hint.contains("no spot clear of the other texts was found, so it may land on one"),
        "{hint}"
    );
    assert!(hint.contains("\"op\": \"set_layer_value\""), "{hint}");
}

#[tokio::test]
async fn a_push_between_two_scenes_is_one_op_and_its_slide_is_not_a_layout_issue() {
    let (s, _dir) = server();
    let word = |id: &str, text: &str, start: &str, duration: &str| {
        json!({"op": "add_layer", "layer": {"id": id, "kind": "text", "text": text,
            "size": 120, "align": "center", "transform": {"position": [540, 1300]},
            "start": start, "duration": duration}})
    };
    // The second is short: half of its time is the push.
    let r = s
        .apply_ops(ops(json!([
            word("first", "One", "0s", "2s"),
            word("second", "Two", "2s", "1s"),
            // Carried by its parent's push, not pushed itself.
            {"op": "add_layer", "layer": {"id": "note", "kind": "text", "text": "and more",
                "size": 60, "parent": "second", "transform": {"position": [0, -100]},
                "start": "2s", "duration": "1s"}}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let r = s
        .apply_ops(ops(
            json!([{"op": "transition", "at": "2s", "kind": "push", "duration": 0.5}]),
        ))
        .await
        .unwrap();
    let said = text(&r);
    assert!(!is_error(&r), "{said}");
    assert!(
        said.contains("first goes with slide_left 0.5s, to 2.5s")
            && said.contains("second comes in with slide_left 0.5s"),
        "{said}"
    );
    let overview = text(&s.get_overview().await.unwrap());
    assert!(overview.contains("in=slide_left 0.5s"), "{overview}");
    // Halfway through, both words are partly off the canvas, as a push is meant to be.
    let check = text(
        &s.check_layout(Parameters(CheckLayoutArgs {
            comp: None,
            format: Some("9x16".into()),
            samples: Some(40),
        }))
        .await
        .unwrap(),
    );
    assert!(
        !check.contains("- first")
            && !check.contains("- second")
            && !check.contains("- note: extends beyond the canvas")
            && !check.contains("- note: TEXT outside the safe area"),
        "{check}"
    );

    // A cut where nothing starts or ends says what is near it; an unknown kind lists them.
    let r = s
        .apply_ops(ops(json!([{"op": "transition", "at": 2.3}])))
        .await
        .unwrap();
    assert!(is_error(&r) && text(&r).contains("near it"), "{}", text(&r));
    let r = s
        .apply_ops(ops(json!([{"op": "transition", "at": 2, "kind": "flip"}])))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("Options: fade, slide_left"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn the_brand_check_finds_values_written_out_and_its_fix_binds_them() {
    let (s, _dir) = server();
    let check = |s: &MotioonServer| {
        let s = s.clone();
        async move {
            text(
                &s.check_brand(Parameters(CheckBrandArgs {
                    comp: Some("main".into()),
                }))
                .await
                .unwrap(),
            )
        }
    };
    let said = check(&s).await;
    // The button's purple is the brand's violet written out; the titles are in the brand's
    // family without being bound to it; the glow's purple is no brand color.
    assert!(
        said.contains("main/cta: fills.0.color is #8b5cf6, the brand's brand.violet written out"),
        "{said}"
    );
    assert!(
        said.contains("main/subtitle: font is Figtree written out, the brand's body role"),
        "{said}"
    );
    assert!(
        said.contains("main/glow: fills.0.color is #7c3aed, not a brand color"),
        "{said}"
    );
    // The fix it gives is one apply_ops call that applies as it is.
    let fix = said
        .lines()
        .find_map(|l| {
            l.strip_prefix("To bind what is listed, one apply_ops call (one undo step): ")
        })
        .unwrap();
    let r = s
        .apply_ops(ops(serde_json::from_str(fix).unwrap()))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let after = check(&s).await;
    assert!(
        !after.contains("main/cta") && !after.contains("written out"),
        "{after}"
    );
    assert!(
        after.contains("1 color(s) and 3 font(s) are bound to the brand"),
        "{after}"
    );
    // The subtitle kept its own weight.
    let subtitle = s
        .session
        .locked()
        .project()
        .find_layer(&"subtitle".into())
        .map(|(c, i)| serde_json::to_value(&c.layers[i]).unwrap()["font"].clone());
    assert_eq!(subtitle, Some(json!({"brand": "body", "weight": 400.0})));

    let r = s
        .check_brand(Parameters(CheckBrandArgs {
            comp: Some("nope".into()),
        }))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("Compositions: main"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn captions_in_another_look_than_the_brand_s_are_restyled_by_the_fix_check_brand_gives() {
    let (s, _ws, _project) = workspace_server();
    let r = s
        .set_design_system(Parameters(
            serde_json::from_value::<SetDesignSystemArgs>(json!({
                "colors": [{"id": "primary", "value": "#ff4f9a"}],
                "captions": {"look": "bold", "position": "top"}
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let r = s
        .apply_ops(ops(
            json!([{"op": "add_layer", "layer": {"id": "subs", "kind": "captions",
            "words": [{"text": "hello", "t": 0, "d": 0.5}], "style": "karaoke"}}]),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let check = || async {
        text(
            &s.check_brand(Parameters(CheckBrandArgs { comp: None }))
                .await
                .unwrap(),
        )
    };
    let said = check().await;
    assert!(
        said.contains("subs: captions: the brand's caption look is bold")
            && said.contains("the brand's at the top"),
        "{said}"
    );
    let fix = said
        .lines()
        .find_map(|l| {
            l.strip_prefix("To bind what is listed, one apply_ops call (one undo step): ")
        })
        .unwrap();
    let fixes: Vec<Value> = serde_json::from_str(fix).unwrap();
    let restyle: Vec<Value> = fixes
        .into_iter()
        .filter(|f| f["op"] == "style_captions")
        .collect();
    assert_eq!(restyle.len(), 1, "{fix}");
    let r = s.apply_ops(ops(Value::Array(restyle))).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let after = check().await;
    assert!(!after.contains("captions:"), "{after}");
}

#[tokio::test]
async fn a_type_size_set_in_the_design_system_is_shown_and_a_bound_text_follows_it() {
    let (s, _ws, _project) = workspace_server();
    let set = |size: Value| {
        Parameters(
            serde_json::from_value::<SetDesignSystemArgs>(json!({
                "fonts": [{"id": "heading", "family": "Figtree", "weight": 800, "size": size}]
            }))
            .unwrap(),
        )
    };
    let r = s.set_design_system(set(json!(110))).await.unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let r = s
        .apply_ops(ops(
            json!([{"op": "add_layer", "layer": {"id": "title", "kind": "text",
            "text": "Hi", "font": {"brand": "heading"}, "size": {"var": "brand.heading.size"},
            "transform": {"position": [540, 960]}}}]),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let shown = text(&s.get_design_system().await.unwrap());
    assert!(
        shown.contains("heading: Figtree 800, size 110 px")
            && shown.contains("brand.heading.size")
            && shown.contains("used by main/title"),
        "{shown}"
    );
    // The size changed in the design system reaches the text: read at the main format.
    let r = s
        .set_design_system(Parameters(
            serde_json::from_value::<SetDesignSystemArgs>(json!({
                "fonts": [{"id": "heading", "family": "Figtree", "weight": 800, "size": 90}]
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let resolved = {
        let session = s.session.locked();
        let (p, _) = session
            .project()
            .for_format(&"9x16".into(), session.inherited());
        let (c, i) = p.find_layer(&"title".into()).unwrap();
        serde_json::to_value(&c.layers[i]).unwrap()["size"].clone()
    };
    assert_eq!(resolved, json!(90.0));
    // Out of range is refused with the range.
    let r = s.set_design_system(set(json!(0))).await.unwrap();
    assert!(
        is_error(&r) && text(&r).contains("more than 0"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn sampled_values_and_the_motion_review_see_a_layer_s_transitions() {
    let (s, _) = server();
    let r = s
        .apply_ops(ops(
            json!([{"op": "add_layer", "layer": {"id": "line", "kind": "text",
            "text": "Five words need time here", "size": 60, "start": "0s", "duration": "2.5s",
            "transform": {"position": [540, 700]}}}]),
        ))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let review = |s: &MotioonServer| {
        let format = s.snapshot().unwrap().0.formats[0].id.0.clone();
        let (report, _) = s
            .motion_review(
                MotionReviewArgs {
                    formats: Some(vec![format]),
                    from: Some("0s".into()),
                    to: Some("2.5s".into()),
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        report
            .findings
            .iter()
            .any(|f| f.kind == "short_hold" && f.layers == ["line"])
    };
    // 2.5 s is time enough to read five words…
    assert!(!review(&s));
    let r = s
        .apply_ops(ops(json!([
            {"op": "set_layer_value", "layer": "line", "path": "transition_in",
                "value": {"kind": "fade", "duration": "1.2s", "ease": "linear"}},
            {"op": "set_layer_value", "layer": "line", "path": "transition_out",
                "value": {"kind": "fade", "duration": "1.2s", "ease": "linear"}}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    // …but not while it fades in and out for most of it.
    assert!(review(&s));
    // Sampled, its opacity is what is drawn: half way into the fade in.
    let table = text(
        &s.sample_properties(Parameters(SamplePropertiesArgs {
            layer: "line".into(),
            paths: vec!["opacity".into()],
            from: Some("0.6s".into()),
            to: Some("1.25s".into()),
            count: Some(2),
        }))
        .await
        .unwrap(),
    );
    assert!(
        table.contains("0.6s | yes | 0.5") && table.contains("1.25s | yes | 1"),
        "{table}"
    );
}

#[tokio::test]
async fn check_craft_names_a_frozen_stretch_and_a_banned_crossfade_from_the_brief() {
    let (s, _dir) = server();
    s.write_storyboard(Parameters(WriteStoryboardArgs {
        text: "# Teaser\n\nIdea: one dot becomes everything.\nLook: black, one lime accent.\nRhythm: no hold longer than 1s.\nBanned: crossfades.\n\n## Open · 2 s\nA dot.\n".into(),
    }))
    .await
    .unwrap();
    let r = s
        .apply_ops(ops(json!([
            {"op": "add_composition", "composition": {"id": "craft", "duration": "4s", "layers": [
                {"id": "greeting", "kind": "text", "text": "Hello", "size": 120, "transition_in": "fade"}
            ]}}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let said = text(
        &s.check_craft(Parameters(CheckCraftArgs {
            comp: Some("craft".into()),
            max_still: None,
        }))
        .await
        .unwrap(),
    );
    assert!(said.contains("- still 0.5s–4s [greeting]"), "{said}");
    assert!(
        said.contains("banned_move") && said.contains("\"crossfades\""),
        "{said}"
    );
    assert!(said.contains("Idea: one dot becomes everything."), "{said}");
    let r = s
        .check_craft(Parameters(CheckCraftArgs {
            comp: Some("nope".into()),
            max_still: None,
        }))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("Compositions:"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn check_craft_names_a_move_that_stops_dead_and_one_that_jolts_out_of_rest() {
    let (s, _dir) = server();
    let r = s
        .apply_ops(ops(json!([
            {"op": "add_composition", "composition": {"id": "moves", "duration": "2s", "layers": [
                {"id": "sliding-card", "kind": "shape", "shape": {"type": "rect", "size": [400, 300]},
                 "transform": {"position": {"keyframes": [
                     {"t": "0.5s", "v": [200, 960]}, {"t": "1s", "v": [880, 960]}]}}}
            ]}}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let said = text(
        &s.check_craft(Parameters(CheckCraftArgs {
            comp: Some("moves".into()),
            max_still: None,
        }))
        .await
        .unwrap(),
    );
    assert!(
        said.contains("- dead_stop at 1s [sliding-card]")
            && said.contains("- hard_start 0.5s–1s [sliding-card]"),
        "{said}"
    );
    assert!(
        said.contains("easeOutCubic"),
        "the fix names an easing: {said}"
    );
}

#[tokio::test]
async fn render_transitions_shows_each_scene_change_frame_by_frame() {
    let (s, _dir) = server();
    let r = s
        .apply_ops(ops(json!([
            {"op": "add_composition", "composition": {"id": "joins", "duration": "3s",
             "scenes": [{"name": "Hook", "start": "0s"}, {"name": "Turn", "start": "1.5s"}],
             "layers": [
                {"id": "old-line", "kind": "text", "text": "Before", "size": 120, "duration": "1.5s"},
                {"id": "new-line", "kind": "text", "text": "After", "size": 120, "start": "1.5s",
                 "transition_in": {"kind": "slide_up", "duration": "0.3s"}}
            ]}}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let r = s
        .render_transitions(Parameters(RenderTransitionsArgs {
            comp: Some("joins".into()),
            format: None,
            at: None,
            scale: Some(0.1),
        }))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let images = r.content.iter().filter(|c| c.as_image().is_some()).count();
    assert_eq!(images, 1);
    let said = text(&r);
    assert!(
        said.contains("scene 'Turn' begins") && said.contains("entering: new-line"),
        "{said}"
    );
    let r = s
        .render_transitions(Parameters(RenderTransitionsArgs {
            comp: Some("joins".into()),
            format: None,
            at: Some(vec!["9s".into()]),
            scale: None,
        }))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("Nothing was changed"),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn a_camera_push_and_a_morph_are_one_apply_ops_call() {
    let (s, _dir) = server();
    let r = s
        .apply_ops(ops(json!([
            {"op": "add_composition", "composition": {"id": "shot", "duration": "3s", "layers": [
                {"id": "dot", "kind": "shape", "shape": {"type": "ellipse", "size": [60, 60]},
                 "fills": [{"type": "solid", "color": "#111111"}], "transform": {"position": [540, 1400]}}
            ]}},
            {"op": "morph", "layer": "dot", "to": {"type": "rect", "size": [500, 140], "radius": 70}, "at": "0.5s"},
            {"op": "camera", "comp": "shot", "camera": "shot-camera",
             "keys": [{"t": "0s"}, {"t": "1s", "focus": "dot", "zoom": 2}]}
        ])))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    let comp = s
        .session()
        .unwrap()
        .project()
        .composition(&"shot".into())
        .unwrap()
        .clone();
    assert_eq!(comp.layers[0].id, "shot-camera".into());
    assert_eq!(
        comp.layer(&"dot".into()).unwrap().parent,
        Some("shot-camera".into())
    );
    let r = s
        .apply_ops(ops(json!([
            {"op": "morph", "layer": "dot", "to": {"type": "star"}, "at": "2s"}
        ])))
        .await
        .unwrap();
    assert!(
        is_error(&r) && text(&r).contains("op #0 (morph)") && text(&r).contains("cannot morph"),
        "{}",
        text(&r)
    );
}

#[test]
fn a_picture_too_noisy_for_a_small_png_goes_to_the_agent_as_a_jpeg() {
    // Grain: pixels no two alike, which PNG cannot shrink.
    let (w, h) = (1000, 800);
    let mut seed = 7u32;
    let noise: Vec<u8> = (0..w * h * 4)
        .map(|i| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            if i % 4 == 3 { 255 } else { (seed >> 24) as u8 }
        })
        .collect();
    let block = png_block(noise, w, h).unwrap();
    let picture = block.as_image().unwrap();
    assert_eq!(picture.mime_type, "image/jpeg");
    let flat = png_block(vec![40; (w * h * 4) as usize], w, h).unwrap();
    assert_eq!(flat.as_image().unwrap().mime_type, "image/png");
}
