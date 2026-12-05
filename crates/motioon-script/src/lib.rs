//! motioon scripting environment (QuickJS, rquickjs).
//!
//! Two uses:
//! - **Expressions:** short JS that computes a property's value on every frame
//!   (`wiggle(2, 30)`, `loop()`, `value + [0, Math.sin(t * 3) * 20]`).
//! - **Generators:** scripts that run once and return a list of operations (ops) or layers.
//!
//! Sandbox: no file system, network or timers; `Math.random` is seeded, `Date` is fixed;
//! memory limit and time budget (the script is interrupted if exceeded). Contexts are per thread.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use std::borrow::Cow;

use motioon_model::path::LayerTree;
use motioon_model::{Composition, Layer, LayerId, Project, Property, Time, Vec2};
use rquickjs::{CatchResultExt, Context, Function, Runtime};
use serde_json::{Value, json};

const PRELUDE: &str = include_str!("prelude.js");

/// Time budget per expression (so it does not lock up the frame in the preview).
const EXPR_BUDGET: Duration = Duration::from_millis(20);
const GENERATE_BUDGET: Duration = Duration::from_secs(5);
const MEMORY_LIMIT: usize = 64 * 1024 * 1024;

struct Sandbox {
    _rt: Runtime,
    ctx: Context,
    deadline: Rc<Cell<Option<Instant>>>,
}

/// The property currently being evaluated, for `valueAt`.
enum Current {
    Number(Property<f64>),
    Vec2(Property<Vec2>),
}

thread_local! {
    static SANDBOX: RefCell<Option<Sandbox>> = const { RefCell::new(None) };
    static CURRENT: RefCell<Option<Current>> = const { RefCell::new(None) };
}

impl Sandbox {
    fn new() -> Result<Self, String> {
        let rt = Runtime::new().map_err(|e| e.to_string())?;
        rt.set_memory_limit(MEMORY_LIMIT);
        rt.set_max_stack_size(1024 * 1024);
        let deadline: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));
        let d = deadline.clone();
        rt.set_interrupt_handler(Some(Box::new(move || {
            d.get().is_some_and(|end| Instant::now() > end)
        })));
        let ctx = Context::full(&rt).map_err(|e| e.to_string())?;
        ctx.with(|ctx| -> Result<(), String> {
            let value_at = Function::new(ctx.clone(), |t: f64| -> String {
                CURRENT.with(|c| match &*c.borrow() {
                    Some(Current::Number(p)) => json!(p.sample(Time::from_secs_f64(t))).to_string(),
                    Some(Current::Vec2(p)) => {
                        let v = p.sample(Time::from_secs_f64(t));
                        json!([v.x, v.y]).to_string()
                    }
                    None => "null".into(),
                })
            })
            .map_err(|e| e.to_string())?;
            ctx.globals()
                .set("__value_at", value_at)
                .map_err(|e| e.to_string())?;
            ctx.eval::<(), _>(PRELUDE)
                .catch(&ctx)
                .map_err(|e| format!("prelude: {e}"))?;
            Ok(())
        })?;
        Ok(Self {
            _rt: rt,
            ctx,
            deadline,
        })
    }

    fn call(
        &self,
        fn_name: &str,
        code: &str,
        input: &str,
        budget: Duration,
    ) -> Result<Value, ScriptError> {
        self.deadline.set(Some(Instant::now() + budget));
        let out = self.ctx.with(|ctx| -> Result<String, ScriptError> {
            let f: Function = ctx
                .globals()
                .get(fn_name)
                .map_err(|e| ScriptError::Thrown(e.to_string()))?;
            f.call::<_, String>((code, input))
                .catch(&ctx)
                .map_err(|e| ScriptError::of(&e.to_string(), budget))
        });
        self.deadline.set(None);
        serde_json::from_str(&out?)
            .map_err(|e| ScriptError::Thrown(format!("script result is not JSON: {e}")))
    }
}

/// Why a script call failed: the sandbox decides from the kind whether its context can be
/// used again, and the text agents and people see is its `Display`.
#[derive(Debug)]
enum ScriptError {
    /// Interrupted at the end of its time budget.
    Timeout(Duration),
    /// Ran past [`MEMORY_LIMIT`]; the context may be left corrupted.
    OutOfMemory,
    /// Anything else the script threw (or that went wrong around it), readable.
    Thrown(String),
}

impl ScriptError {
    /// Sorts QuickJS's error text into a kind.
    fn of(err: &str, budget: Duration) -> ScriptError {
        if err.contains("interrupted") {
            return ScriptError::Timeout(budget);
        }
        if err.contains("out of memory") {
            return ScriptError::OutOfMemory;
        }
        let mut out = String::new();
        for line in err.lines() {
            let fixed = fix_line_numbers(line);
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&fixed);
            if out.lines().count() >= 3 {
                break;
            }
        }
        ScriptError::Thrown(out)
    }
}

impl std::fmt::Display for ScriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScriptError::Timeout(budget) => write!(
                f,
                "script exceeded the {}ms time limit (infinite loop?)",
                budget.as_millis()
            ),
            ScriptError::OutOfMemory => f.write_str("script exceeded the memory limit"),
            ScriptError::Thrown(message) => f.write_str(message),
        }
    }
}

fn fix_line_numbers(line: &str) -> String {
    // Like "at <anonymous> (eval_script:3:10)": the Function() body is shifted by 2 lines.
    let marker = ["<anonymous>:", "<input>:"]
        .into_iter()
        .find_map(|m| line.find(m).map(|i| (i, m.len())));
    if let Some((i, len)) = marker
        && let Some(rest) = line.get(i + len..)
    {
        let num: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = num.parse::<i64>() {
            return format!(
                "{}line {}{}",
                &line[..i],
                (n - 2).max(1),
                &rest[num.len()..]
            );
        }
    }
    line.to_string()
}

fn with_sandbox<R>(f: impl FnOnce(&Sandbox) -> Result<R, ScriptError>) -> Result<R, String> {
    SANDBOX.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            *slot = Some(Sandbox::new()?);
        }
        let result = f(slot.as_ref().expect("var"));
        // Past the memory limit the context's state may be corrupted (and is still full):
        // the next call gets a new one. An interrupted script leaves it usable.
        if let Err(ScriptError::OutOfMemory) = &result {
            *slot = None;
        }
        result.map_err(|e| e.to_string())
    })
}

struct ExprInput<'a> {
    pub code: &'a str,
    /// The property's raw JSON in the document (static value or keyframes).
    pub raw: &'a Value,
    /// Layer-local time and composition time (seconds).
    pub t: f64,
    pub time: f64,
    pub index: usize,
    /// Visible duration of the layer (seconds).
    pub duration: f64,
    /// Seed specific to the layer + property (so wiggle/random differ).
    pub seed: u64,
}

/// Evaluates an expression. The result must be of the property's type (number or `[x, y]`).
fn eval_expression(input: &ExprInput) -> Result<Value, String> {
    let local = Time::from_secs_f64(input.t);
    let (current, base, keys) =
        if let Ok(p) = serde_json::from_value::<Property<f64>>(input.raw.clone()) {
            let base = json!(p.sample(local));
            let keys = key_range(&p);
            (Current::Number(p), base, keys)
        } else if let Ok(p) = serde_json::from_value::<Property<Vec2>>(input.raw.clone()) {
            let v = p.sample(local);
            let keys = key_range(&p);
            (Current::Vec2(p), json!([v.x, v.y]), keys)
        } else {
            return Err("expressions can only be used on number and [x, y] properties".into());
        };
    let is_vec = matches!(current, Current::Vec2(_));
    CURRENT.with(|c| *c.borrow_mut() = Some(current));
    let ctx = json!({
        "t": input.t,
        "time": input.time,
        "base": base,
        "index": input.index,
        "duration": input.duration,
        "seed": input.seed % 1_000_000_007,
        "k0": keys.map(|k| k.0),
        "k1": keys.map(|k| k.1),
    });
    let result = with_sandbox(|s| s.call("__expr", input.code, &ctx.to_string(), EXPR_BUDGET));
    CURRENT.with(|c| *c.borrow_mut() = None);
    let v = result?;
    check_kind(v, is_vec)
}

fn key_range<T: motioon_model::Animatable>(p: &Property<T>) -> Option<(f64, f64)> {
    match p {
        Property::Animated { keyframes } if keyframes.len() >= 2 => Some((
            keyframes[0].t.as_secs_f64(),
            keyframes[keyframes.len() - 1].t.as_secs_f64(),
        )),
        _ => None,
    }
}

fn check_kind(v: Value, is_vec: bool) -> Result<Value, String> {
    let finite = |x: &Value| x.as_f64().is_some_and(f64::is_finite);
    if is_vec {
        match &v {
            Value::Array(a) if a.len() == 2 && a.iter().all(finite) => Ok(json!([
                a[0].as_f64().unwrap_or(0.0),
                a[1].as_f64().unwrap_or(0.0)
            ])),
            Value::Number(_) if finite(&v) => {
                let x = v.as_f64().unwrap_or(0.0);
                Ok(json!([x, x]))
            }
            other => Err(format!(
                "expression should return [x, y], but returned {other}"
            )),
        }
    } else if finite(&v) {
        Ok(json!(v.as_f64().unwrap_or(0.0)))
    } else {
        Err(format!(
            "expression should return a number, but returned {v}"
        ))
    }
}

/// An expression that failed: the property keeps its keyframed or static value.
#[derive(Clone, Debug, PartialEq)]
pub struct ExprError {
    pub layer: LayerId,
    pub path: String,
    pub code: String,
    pub message: String,
}

/// The layer with its enabled expressions evaluated `local` into it (layer-local time), as
/// static values; `None` when it has none. `index` is its place in the composition, whose
/// length is `comp_duration`. A failing expression leaves its property as it was and adds
/// to `errors`.
///
/// Paths are read and written the way commands and tools see them
/// ([`motioon_model::path::LayerTree`]): legacy paths redirected, values the document leaves
/// out at their default readable. A path the layer does not have is an error.
pub fn evaluate_layer(
    layer: &Layer,
    index: usize,
    comp_duration: Time,
    local: Time,
    errors: &mut Vec<ExprError>,
) -> Option<Layer> {
    let mut enabled = layer.expressions.iter().filter(|e| e.enabled).peekable();
    enabled.peek()?;
    let mut tree = LayerTree::of(layer);
    let duration = layer.length(comp_duration).as_secs_f64();
    let mut written = Vec::new();
    for e in enabled {
        let error = |message: String| ExprError {
            layer: layer.id.clone(),
            path: e.path.clone(),
            code: e.code.clone(),
            message,
        };
        let Some(raw) = tree.get(&e.path) else {
            errors.push(error(format!(
                "the layer has no property '{}' (a path like transform.position, opacity or effects.0.radius)",
                e.path
            )));
            continue;
        };
        let result = eval_expression(&ExprInput {
            code: &e.code,
            raw: &raw,
            t: local.as_secs_f64(),
            time: (layer.start + local).as_secs_f64(),
            index,
            duration,
            seed: expression_seed(&layer.id.0, &e.path),
        });
        match result.and_then(|v| tree.set(&e.path, v).map_err(|e| e.to_string())) {
            Ok(_) => written.push(e),
            Err(message) => errors.push(error(message)),
        }
    }
    match tree.into_layer() {
        Ok(evaluated) => Some(evaluated),
        Err(reason) => {
            errors.extend(written.into_iter().map(|e| ExprError {
                layer: layer.id.clone(),
                path: e.path.clone(),
                code: e.code.clone(),
                message: format!("its value does not fit the property: {reason}"),
            }));
            None
        }
    }
}

/// The composition at time `t` with every layer's expressions evaluated into it (borrowed
/// when no layer has one), and the expressions that failed.
pub fn evaluate_expressions(comp: &Composition, t: Time) -> (Cow<'_, Composition>, Vec<ExprError>) {
    let mut errors = Vec::new();
    if comp
        .layers
        .iter()
        .all(|l| l.expressions.iter().all(|e| !e.enabled))
    {
        return (Cow::Borrowed(comp), errors);
    }
    let mut out = comp.clone();
    for (index, layer) in out.layers.iter_mut().enumerate() {
        if let Some(evaluated) =
            evaluate_layer(layer, index, comp.duration, t - layer.start, &mut errors)
        {
            *layer = evaluated;
        }
    }
    (Cow::Owned(out), errors)
}

/// Runs every enabled expression of the project at its layer's start and middle; the first
/// failure of each expression.
pub fn check_expressions(project: &Project) -> Vec<ExprError> {
    let mut errors = Vec::new();
    for comp in &project.compositions {
        for (index, layer) in comp.layers.iter().enumerate() {
            let middle = Time(layer.length(comp.duration).0 / 2);
            let mut found: Vec<ExprError> = Vec::new();
            for local in [Time::ZERO, middle] {
                evaluate_layer(layer, index, comp.duration, local, &mut found);
            }
            for e in found {
                if !errors
                    .iter()
                    .any(|x: &ExprError| x.layer == e.layer && x.path == e.path)
                {
                    errors.push(e);
                }
            }
        }
    }
    errors
}

/// Runs a generator: `code` is a function body (`project`, `params` are accessible)
/// and must `return` an array.
pub fn run_generator(
    code: &str,
    project: &Value,
    params: &Value,
    seed: u32,
) -> Result<Value, String> {
    let input = json!({ "project": project, "params": params, "seed": seed });
    with_sandbox(|s| s.call("__generate", code, &input.to_string(), GENERATE_BUDGET))
}

/// The expression's seed: layer id + path hash (stable, platform-independent).
fn expression_seed(layer: &str, path: &str) -> u64 {
    // FNV-1a
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in layer.bytes().chain([0u8]).chain(path.bytes()) {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(code: &str, raw: Value, t: f64) -> Result<Value, String> {
        eval_expression(&ExprInput {
            code,
            raw: &raw,
            t,
            time: t,
            index: 0,
            duration: 5.0,
            seed: expression_seed("layer", "transform.position"),
        })
    }

    #[test]
    fn an_expression_works_on_numbers_and_vectors_and_wiggles_the_same_way_twice() {
        assert_eq!(eval("value * 2", json!(3.0), 0.0).unwrap(), json!(6.0));
        assert_eq!(eval("t + 1", json!(0.0), 1.5).unwrap(), json!(2.5));
        let w = eval("wiggle(2, 30)", json!([100.0, 200.0]), 1.3).unwrap();
        let a = w.as_array().unwrap();
        assert!((a[0].as_f64().unwrap() - 100.0).abs() <= 30.0);
        assert!((a[1].as_f64().unwrap() - 200.0).abs() <= 30.0);
        // Deterministic.
        assert_eq!(
            w,
            eval("wiggle(2, 30)", json!([100.0, 200.0]), 1.3).unwrap()
        );
        // Multi-line body.
        assert_eq!(
            eval("const k = 2;\nreturn value + k;", json!(1.0), 0.0).unwrap(),
            json!(3.0)
        );
    }

    #[test]
    fn loop_repeats_the_keyframes_and_pingpong_plays_them_back() {
        let raw = json!({"keyframes": [{"t": "0s", "v": 0}, {"t": "1s", "v": 100}]});
        let at = |t: f64| eval("loop()", raw.clone(), t).unwrap().as_f64().unwrap();
        assert!((at(0.5) - 50.0).abs() < 1e-6);
        assert!((at(1.25) - 25.0).abs() < 1e-6, "{}", at(1.25));
        let pp = eval("loop('pingpong')", raw, 1.25)
            .unwrap()
            .as_f64()
            .unwrap();
        assert!((pp - 75.0).abs() < 1e-6, "{pp}");
    }

    #[test]
    fn errors_are_readable_and_sandbox_is_limited() {
        let e = eval("value +", json!(1.0), 0.0).unwrap_err();
        assert!(e.contains("unexpected token") && e.contains("line"), "{e}");
        let e = eval("'text'", json!(1.0), 0.0).unwrap_err();
        assert!(e.contains("number"), "{e}");
        let e = eval("while (true) {}\nreturn 1;", json!(1.0), 0.0).unwrap_err();
        assert!(e.contains("time limit"), "{e}");
        // The context keeps working after an interrupt.
        assert_eq!(eval("value", json!(4.0), 0.0).unwrap(), json!(4.0));
        // The environment has no file/network API, Date is fixed.
        assert_eq!(
            eval(
                "typeof require === 'undefined' && typeof fetch === 'undefined' ? 1 : 0",
                json!(0.0),
                0.0
            )
            .unwrap(),
            json!(1.0)
        );
        assert_eq!(
            eval("new Date().getUTCFullYear()", json!(0.0), 0.0).unwrap(),
            json!(2026.0)
        );
    }

    #[test]
    fn a_script_past_the_memory_limit_leaves_a_fresh_context_for_the_next() {
        eval("globalThis.marker = 1;\nreturn value;", json!(0.0), 0.0).unwrap();
        let e = run_generator(
            "const a = [];\nwhile (true) a.push(new Array(100000).fill(1.5));\nreturn a;",
            &json!({}),
            &json!({}),
            1,
        )
        .unwrap_err();
        assert_eq!(e, "script exceeded the memory limit");
        // The context was replaced: what the earlier script left is gone, and it works.
        assert_eq!(
            eval("typeof marker === 'undefined' ? 1 : 0", json!(0.0), 0.0).unwrap(),
            json!(1.0)
        );
    }

    #[test]
    fn a_generator_gives_the_same_layers_for_the_same_seed() {
        let code = "const out = [];\nfor (let i = 0; i < params.n; i++) out.push({kind: 'shape', x: Math.random()});\nreturn out;";
        let a = run_generator(code, &json!({}), &json!({"n": 3}), 7).unwrap();
        let b = run_generator(code, &json!({}), &json!({"n": 3}), 7).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.as_array().unwrap().len(), 3);
        let e = run_generator("return [1,\n2,\nfoo.bar];", &json!({}), &json!({}), 1).unwrap_err();
        assert!(e.contains("foo"), "{e}");
    }
}

#[cfg(test)]
mod layer_tests {
    use super::*;

    fn layer(v: Value) -> Layer {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn an_expression_reaches_a_value_the_document_leaves_out() {
        // A straight text writes no `curve`; a legacy path reads the paint list.
        let text = layer(json!({"id": "t", "kind": "text", "text": "Hi", "size": 40,
            "expressions": [{"path": "curve", "code": "t * 10"}]}));
        let mut errors = Vec::new();
        let out = evaluate_layer(
            &text,
            0,
            Time::from_millis(5000),
            Time::from_millis(2000),
            &mut errors,
        )
        .unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        let motioon_model::LayerKind::Text(t) = &out.kind else {
            panic!()
        };
        assert_eq!(t.curve, Property::Static(20.0));
    }

    #[test]
    fn a_path_the_layer_does_not_have_is_an_error_not_a_skip() {
        let text = layer(json!({"id": "t", "kind": "text", "text": "Hi", "size": 40,
            "expressions": [{"path": "transform.nope", "code": "1"}]}));
        let mut errors = Vec::new();
        evaluate_layer(&text, 0, Time::from_millis(5000), Time::ZERO, &mut errors);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].path, "transform.nope");
        assert!(
            errors[0].message.contains("no property"),
            "{}",
            errors[0].message
        );
    }

    #[test]
    fn a_value_that_does_not_fit_the_layer_is_reported_and_nothing_is_applied() {
        // A caption line holds a whole number of words: 2.5 cannot be read back.
        let captions = layer(json!({"id": "c", "kind": "captions", "max_words": 3,
            "expressions": [{"path": "max_words", "code": "2.5"},
                            {"path": "opacity", "code": "0.5"}]}));
        let mut errors = Vec::new();
        let out = evaluate_layer(
            &captions,
            0,
            Time::from_millis(5000),
            Time::ZERO,
            &mut errors,
        );
        assert!(out.is_none());
        let paths: Vec<&str> = errors.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, ["max_words", "opacity"]);
        assert!(
            errors[0].message.contains("does not fit"),
            "{}",
            errors[0].message
        );
    }
}

#[cfg(test)]
mod spring_track_tests {
    use super::*;

    #[test]
    fn retargeting_does_not_jump_in_position_or_velocity() {
        let at = |t| {
            eval_expression(&ExprInput {
                code: "springTrack([0, 0], [[0, [50, 10]], [0.15, [5, 90]]], 3, 0.7)",
                raw: &serde_json::json!([0, 0]),
                t,
                time: t,
                index: 0,
                duration: 1.0,
                seed: 1,
            })
            .unwrap()
        };
        let x = |t| at(t)[0].as_f64().unwrap();
        let dt = 0.000001;
        let (a, b, c) = (x(0.15 - dt), x(0.15), x(0.15 + dt));
        assert!((a - b).abs() < 0.001 && (b - c).abs() < 0.001);
        assert!(((b - a) / dt - (c - b) / dt).abs() < 0.1);
        let late = at(0.7);
        let _ = at(0.01);
        assert_eq!(late, at(0.7));
    }
}
