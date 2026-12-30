//! `vm.act`: input, a wait and a look in one call. This is what is asked for; the
//! thread of the VM does it, in `vm_actor.rs`.
//!
//! It has no branches and no loops. Those are for macros.

use serde_json::{json, Map, Value};

type Body = Map<String, Value>;

const MOST_STEPS: usize = 64;
const MOST_FRAMES: u64 = 36_000;
/// Frames for the waits, when no limit is given.
const WAIT_FRAMES: u64 = 600;
const HOLD: u64 = 2;

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// Arguments of `vm.app.run`.
    Start(Body),
    Type {
        text: Vec<char>,
        hold: u64,
    },
    /// Keys, or buttons of a stick, that go down together: a service, and what it
    /// takes but for `action`.
    Hold {
        method: &'static str,
        what: Vec<Body>,
        frames: u64,
    },
    Frames(u64),
    /// Conditions as the worker takes them.
    Until(Vec<Value>),
}

impl Step {
    /// Frames that it takes in any case.
    pub fn frames(&self) -> u64 {
        match self {
            Self::Start(_) | Self::Until(_) => 0,
            Self::Type { text, hold } => text.len() as u64 * (hold + 1),
            Self::Hold { frames, .. } => frames + 1,
            Self::Frames(frames) => *frames,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Text {
    New,
    All,
    None,
}

#[derive(Debug)]
pub struct Plan {
    /// The start, those of the caller, and the last wait, as far as there are any.
    pub steps: Vec<Step>,
    /// How many are before those of the caller, and how many are the caller's.
    pub before: usize,
    pub given: usize,
    pub limit: u64,
    /// Arguments of `vm.screen.capture`.
    pub picture: Option<Body>,
    pub text: Text,
}

impl Plan {
    pub fn new(params: &Body) -> Result<Self, String> {
        let given = params.get("steps").and_then(Value::as_array);
        let given = given.map_or(&[][..], Vec::as_slice);
        if given.len() > MOST_STEPS {
            return Err(format!("`steps` has more than {MOST_STEPS} steps"));
        }
        let mut steps = Vec::new();
        let starts = params.contains_key("start");
        if let Some(start) = params.get("start").and_then(Value::as_object) {
            steps.push(Step::Start(start.clone()));
        }
        for (index, one) in given.iter().enumerate() {
            steps.push(step(one).map_err(|why| format!("`steps[{index}]` {why}"))?);
        }
        let given = given.len();
        if starts && needs_wait(steps.get(1)) {
            // A program that has just been started would not hear the keys.
            steps.insert(1, usual_wait());
        }
        let before = steps.len() - given;
        if let Some(until) = params.get("until") {
            steps.push(Step::Until(
                conditions(until).map_err(|why| format!("`until` {why}"))?,
            ));
        } else if needs_wait(steps.last()) || matches!(steps.last(), Some(Step::Start(_))) {
            // After the others it is said how long to go on.
            steps.push(usual_wait());
        }

        let needs: u64 = steps.iter().map(Step::frames).sum();
        let limit = match params.get("limit_frames").and_then(Value::as_u64) {
            Some(limit) if needs > limit => {
                return Err(format!(
                    "the steps take {needs} frames, which is more than `limit_frames`"
                ))
            }
            Some(limit) => limit,
            None => (needs + WAIT_FRAMES).min(MOST_FRAMES),
        };
        if needs > MOST_FRAMES {
            return Err(format!(
                "the steps take {needs} frames; no more than {MOST_FRAMES} go into one call"
            ));
        }

        let look = params.get("look").and_then(Value::as_object);
        let look = |name: &str| look.and_then(|look| look.get(name));
        let picture = (look("picture") != Some(&Value::Bool(false))).then(|| {
            let scale = look("scale").cloned().unwrap_or(1.into());
            Body::from_iter([("scale".into(), scale)])
        });
        let text = match look("text").and_then(Value::as_str) {
            Some("all") => Text::All,
            Some("none") => Text::None,
            // Nothing is new when nothing was done.
            None if steps.is_empty() => Text::All,
            _ => Text::New,
        };
        Ok(Self {
            steps,
            before,
            given,
            limit,
            picture,
            text,
        })
    }

    /// Names of keys, for the worker to look at before anything is done.
    pub fn keys(&self) -> Vec<Value> {
        let holds = self.steps.iter().filter_map(|step| match step {
            Step::Hold { what, .. } => Some(what),
            _ => None,
        });
        holds
            .flatten()
            .filter_map(|what| what.get("key").cloned())
            .collect()
    }
}

/// Whether it is keys, for which a program may have something to do.
fn needs_wait(step: Option<&Step>) -> bool {
    matches!(
        step,
        Some(Step::Type { .. } | Step::Hold { method: KEY, .. })
    )
}

fn usual_wait() -> Step {
    Step::Until(vec!["ready".into(), json!({"still": 30})])
}

const KEY: &str = "vm.input.key";
const PAD: &str = "vm.input.joystick";

fn step(one: &Value) -> Result<Step, String> {
    let kinds = ["type", "key", "pad", "until"];
    let has: Vec<&str> = kinds.into_iter().filter(|k| !one[k].is_null()).collect();
    let frames = one["frames"].as_u64();
    let hold = frames.unwrap_or(HOLD);
    if has != ["pad"] && !one["port"].is_null() {
        return Err("has a `port` without `pad`".into());
    }
    match has[..] {
        ["type"] => {
            let text: Vec<char> = one["type"].as_str().unwrap_or("").chars().collect();
            if let Some(other) = text.iter().find(|char| !has_key(**char)) {
                return Err(format!("types `{other}`, which has no key"));
            }
            if text.is_empty() {
                return Err("types nothing".into());
            }
            if hold > 60 {
                return Err("holds each key for more than 60 frames".into());
            }
            Ok(Step::Type { text, hold })
        }
        ["key"] => Ok(Step::Hold {
            method: KEY,
            what: vec![Body::from_iter([("key".into(), one["key"].clone())])],
            frames: hold,
        }),
        ["pad"] => {
            let buttons = one["pad"].as_array().map_or(&[][..], Vec::as_slice);
            if buttons.is_empty() {
                return Err("has no button in `pad`".into());
            }
            let port = one["port"].as_u64().unwrap_or(0);
            let button = |button: &Value| {
                Body::from_iter([
                    ("port".into(), port.into()),
                    ("button".into(), button.clone()),
                ])
            };
            Ok(Step::Hold {
                method: PAD,
                what: buttons.iter().map(button).collect(),
                frames: hold,
            })
        }
        ["until"] if frames.is_some() => {
            Err("has `until` and `frames`; the limit of all waits is `limit_frames`".into())
        }
        ["until"] => conditions(&one["until"])
            .map(Step::Until)
            .map_err(|why| format!("`until` {why}")),
        [] => frames
            .map(Step::Frames)
            .ok_or_else(|| "needs one of `type`, `key`, `pad`, `frames` and `until`".to_string()),
        _ => Err(format!(
            "has `{}`; make them steps of their own",
            has.join("` and `")
        )),
    }
}

/// One condition or a list of them.
fn conditions(until: &Value) -> Result<Vec<Value>, String> {
    let all = match until {
        Value::Array(all) => all.clone(),
        one => vec![one.clone()],
    };
    let known = |one: &Value| match one {
        Value::String(name) => name == "ready" || name == "changed",
        Value::Object(map) if map.len() == 1 => {
            let text = one["text"].as_str().is_some_and(|text| !text.is_empty());
            text || one["still"].as_u64().is_some_and(|frames| frames > 0)
        }
        _ => false,
    };
    if all.is_empty() || !all.iter().all(known) {
        return Err(
            r#"must be "ready", "changed", {"text": "..."} or {"still": FRAMES}, or a list of these"#
                .into(),
        );
    }
    Ok(all)
}

pub fn has_key(char: char) -> bool {
    matches!(char, ' '..='~' | '\n' | '\t')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(value: Value) -> Result<Plan, String> {
        Plan::new(value.as_object().unwrap())
    }

    #[test]
    fn a_wait_comes_by_itself_only_after_keys_and_a_start() {
        let last = |value| plan(value).unwrap().steps.last().cloned();
        let waits = |value| matches!(last(value), Some(Step::Until(_)));
        assert!(waits(json!({"steps": [{"type": "a"}]})));
        assert!(waits(json!({"steps": [{"key": "return"}]})));
        assert!(waits(json!({"start": {"path": "A.X"}})));
        let typed = json!({"start": {"path": "A.X"}, "steps": [{"type": "a"}, {"frames": 1}]});
        let typed = plan(typed).unwrap();
        assert!(matches!(typed.steps[1], Step::Until(_)));
        assert_eq!((typed.before, typed.given, typed.steps.len()), (2, 2, 4));
        assert!(!waits(json!({"steps": [{"pad": ["a"]}]})));
        assert!(!waits(json!({"steps": [{"type": "a"}, {"frames": 9}]})));
        assert!(waits(json!({"until": "changed"})));
        let look = plan(json!({})).unwrap();
        assert!(look.steps.is_empty() && look.text == Text::All);
    }

    #[test]
    fn the_limit_has_room_for_the_steps() {
        let steps = json!([{"type": "ab"}, {"pad": ["a", "up"], "frames": 9}, {"frames": 5}]);
        assert_eq!(plan(json!({"steps": steps})).unwrap().limit, 21 + 600);
        let given = plan(json!({"steps": steps, "limit_frames": 21})).unwrap();
        assert_eq!((given.limit, given.given), (21, 3));
        let refused = plan(json!({"steps": steps, "limit_frames": 20})).unwrap_err();
        assert!(refused.contains("21 frames"), "{refused}");
        let long = json!({"steps": [{"frames": 30000}, {"frames": 6001}]});
        assert!(plan(long).unwrap_err().contains("36000"));
    }

    #[test]
    fn what_is_no_step_is_refused_with_its_place() {
        for (step, why) in [
            (json!({}), "needs one of"),
            (json!({"type": "a", "key": "b"}), "steps of their own"),
            (json!({"type": "\u{3042}"}), "no key"),
            (json!({"type": ""}), "types nothing"),
            (json!({"pad": []}), "no button"),
            (json!({"key": "a", "port": 1}), "without `pad`"),
            (json!({"until": "later"}), "must be"),
            (json!({"until": []}), "must be"),
            (json!({"until": {"text": "a", "still": 3}}), "must be"),
            (json!({"until": "ready", "frames": 3}), "limit_frames"),
        ] {
            let refused = plan(json!({"steps": [{"frames": 1}, step]})).unwrap_err();
            assert!(refused.contains("`steps[1]`"), "{refused}");
            assert!(refused.contains(why), "{refused}");
        }
        let many = vec![json!({"frames": 1}); 65];
        assert!(plan(json!({"steps": many})).is_err());
    }
}
