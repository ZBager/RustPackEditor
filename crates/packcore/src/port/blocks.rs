//! Blocks whose states moved to other files, mostly in 1.13.

use std::{collections::BTreeMap, sync::LazyLock};

use serde_json::{Map, Value, json};

/// The values of a block's properties. Words without a value, such as `normal`, have an empty
/// one.
pub type State = BTreeMap<String, String>;

/// Which state of a file a state of another one was before.
#[derive(Debug)]
pub struct Rule {
    /// The first resource format in which it is the new way.
    pub since: u32,
    pub new: Side,
    pub old: Side,
    /// How much further the new model is turned, by axis.
    turn: BTreeMap<String, u64>,
}

#[derive(Debug)]
pub struct Side {
    /// What the file was called over time.
    pub names: Vec<String>,
    /// An asterisk is the same value on both sides.
    state: State,
}

pub static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    let is_content = |line: &&str| !line.is_empty() && !line.starts_with('#');
    let lines = include_str!("../block_states.txt").lines();
    let lines = lines.filter(is_content).flat_map(expand);
    lines
        .map(|line| parse_rule(&line).unwrap_or_else(|| panic!("{line} is not a valid rule")))
        .collect()
});

/// Repeats a line for each of the words in braces.
pub fn expand(line: &str) -> Vec<String> {
    let braces = line.find('{').zip(line.find('}'));
    let Some((start, end)) = braces.filter(|(start, end)| start + 1 < *end) else {
        return vec![line.to_owned()];
    };
    let (words, before, after) = (&line[start + 1..end], &line[..start], &line[end + 1..]);
    words
        .split(',')
        .map(|word| format!("{before}{word}{}", after.replace("{}", word)))
        .collect()
}

fn parse_rule(line: &str) -> Option<Rule> {
    let words: Vec<&str> = line.split(' ').collect();
    let [since, new, new_state, "=", old, old_state, turn @ ..] = words.as_slice() else {
        return None;
    };
    let side = |names: &str, state: &str| Side {
        names: names.split('|').map(str::to_owned).collect(),
        state: parse_state(state),
    };
    Some(Rule {
        since: since.parse().ok()?,
        new: side(new, new_state),
        old: side(old, old_state),
        turn: parse_state(turn.first().unwrap_or(&""))
            .into_iter()
            .map(|(axis, degrees)| Some((axis, degrees.parse().ok()?)))
            .collect::<Option<_>>()?,
    })
}

fn parse_state(text: &str) -> State {
    let pairs = text.split(',').map(str::trim);
    pairs
        .filter(|pair| !pair.is_empty() && *pair != "normal")
        .map(|pair| pair.split_once('=').unwrap_or((pair, "")))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

impl Rule {
    /// What the old version had for a state of the new one.
    pub fn to_old(&self, state: &State) -> Option<State> {
        translate(&self.new, &self.old, state)
    }

    /// What the new version has for a state of the old one. If there are several, only one of
    /// the rules applies.
    pub fn to_new(&self, state: &State) -> Option<State> {
        let state = translate(&self.old, &self.new, state)?;
        self.turn.is_empty().then_some(state)
    }

    /// Turns a model of the old version like the new one.
    pub fn turn(&self, model: &mut Value) {
        match model {
            Value::Array(models) => models.iter_mut().for_each(|model| self.turn(model)),
            Value::Object(settings) => {
                for (axis, turn) in &self.turn {
                    let degrees = settings.get(axis).and_then(Value::as_u64).unwrap_or(0);
                    match (degrees + turn) % 360 {
                        0 => settings.shift_remove(axis),
                        degrees => settings.insert(axis.clone(), degrees.into()),
                    };
                }
            }
            _ => {}
        }
    }
}

fn translate(from: &Side, to: &Side, state: &State) -> Option<State> {
    let fits = |(name, value): (&String, &String)| {
        state
            .get(name)
            .is_some_and(|actual| value == "*" || value == actual)
    };
    // A word like `all` stands for something else than no word at all.
    let has_word = |state: &State| state.values().any(String::is_empty);
    if !from.state.iter().all(fits) || has_word(state) != has_word(&from.state) {
        return None;
    }
    let value = |name: &String, value: &String| match value.as_str() {
        // If the other side doesn't have the property, any value does.
        "*" => state.get(name).map_or("0", String::as_str).to_owned(),
        value => value.to_owned(),
    };
    let pairs = to.state.iter();
    Some(
        pairs
            .map(|(name, text)| (name.clone(), value(name, text)))
            .collect(),
    )
}

/// The states that a blockstate file tells apart, with the text that stands for each.
pub fn states(json: &Value) -> Vec<(String, State)> {
    if let Some(variants) = json["variants"].as_object() {
        let keys = variants.keys();
        return keys.map(|key| (key.clone(), parse_state(key))).collect();
    }
    let mut values: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for part in json["multipart"].as_array().into_iter().flatten() {
        collect_values(&part["when"], &mut values);
    }
    let mut states = vec![State::new()];
    for (name, values) in values {
        let with = |state: &State, value: &String| {
            let mut state = state.clone();
            state.insert(name.clone(), value.clone());
            state
        };
        states = states
            .iter()
            .flat_map(|state| values.iter().map(|value| with(state, value)))
            .collect();
    }
    let key = |state: &State| {
        let pairs = state.iter().map(|(name, value)| format!("{name}={value}"));
        pairs.collect::<Vec<_>>().join(",")
    };
    states
        .into_iter()
        .map(|state| (key(&state), state))
        .collect()
}

fn collect_values(when: &Value, values: &mut BTreeMap<String, Vec<String>>) {
    for (name, value) in when.as_object().into_iter().flatten() {
        if let Some(conditions) = value.as_array() {
            conditions
                .iter()
                .for_each(|when| collect_values(when, values));
            continue;
        }
        let known = values.entry(name.clone()).or_default();
        let text = text(value);
        let mut add = |value: &str| {
            if !known.iter().any(|known| known == value) {
                known.push(value.to_owned());
            }
        };
        text.trim_start_matches('!').split('|').for_each(&mut add);
        // Something is there or not, even if the file only mentions one of them.
        if text == "true" || text == "false" {
            add("true");
            add("false");
        }
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// The models that a blockstate file has for a state.
pub fn models(json: &Value, state: &State) -> Vec<Value> {
    // Properties that aren't part of the state, such as water in the block, are the usual ones.
    let has = |name: &str, expected: &str| match state.get(name) {
        Some(value) => value == expected,
        None => expected == "false",
    };
    if let Some(variants) = json["variants"].as_object() {
        let fits = |key: &str| {
            let conditions = parse_state(key);
            let all = conditions.iter().all(|(name, value)| has(name, value));
            all.then_some(conditions.len())
        };
        let fitting = variants
            .iter()
            .filter_map(|(key, model)| Some((fits(key)?, model)));
        let closest = fitting.max_by_key(|(conditions, _)| *conditions);
        return closest
            .map(|(_, model)| model.clone())
            .into_iter()
            .collect();
    }
    let parts = json["multipart"].as_array().into_iter().flatten();
    parts
        .filter(|part| applies(&part["when"], &has))
        .map(|part| part["apply"].clone())
        .collect()
}

fn applies(when: &Value, has: &impl Fn(&str, &str) -> bool) -> bool {
    let Some(conditions) = when.as_object() else {
        return true;
    };
    conditions.iter().all(|(name, value)| match value {
        Value::Array(list) if name == "OR" => list.iter().any(|when| applies(when, has)),
        Value::Array(list) => list.iter().all(|when| applies(when, has)),
        value => {
            let text = text(value);
            let (text, expected) = match text.strip_prefix('!') {
                Some(text) => (text, false),
                None => (text.as_str(), true),
            };
            text.split('|').any(|value| has(name, value)) == expected
        }
    })
}

/// Makes a blockstate file from the models of each state.
pub fn build(states: Vec<(String, State, Vec<Value>)>) -> Value {
    if states.iter().all(|(_, _, models)| models.len() == 1) {
        let variants: Map<String, Value> = states
            .into_iter()
            .map(|(key, _, mut models)| (key, models.remove(0)))
            .collect();
        return json!({ "variants": variants });
    }
    let parts: Vec<Value> = states
        .into_iter()
        .flat_map(|(_, state, models)| {
            let part = move |model| match state.is_empty() {
                true => json!({ "apply": model }),
                false => json!({ "when": state, "apply": model }),
            };
            models.into_iter().map(part)
        })
        .collect();
    json!({ "multipart": parts })
}

/// 1.16 has two heights for each side of a wall, which only had a side or none before. Changes
/// the file of a pack to what the file of the game expects. Returns whether that was necessary.
pub fn convert_walls(json: &mut Value, game: &Value) -> bool {
    let is_new = |json: &Value| {
        let mut values = BTreeMap::new();
        for part in json["multipart"].as_array().into_iter().flatten() {
            collect_values(&part["when"], &mut values);
        }
        let sides = ["north", "east", "south", "west"].into_iter();
        let mut values = sides.filter_map(|side| values.get(side)).flatten();
        values.any(|value| ["low", "tall", "none"].contains(&value.as_str()))
    };
    let to_new = is_new(game);
    if is_new(json) == to_new {
        return false;
    }
    let Some(parts) = json["multipart"].as_array_mut() else {
        return false;
    };
    parts.retain_mut(|part| match part.get_mut("when") {
        Some(when) => convert_heights(when, to_new),
        None => true,
    });
    true
}

/// Returns whether anything is left of the condition.
fn convert_heights(when: &mut Value, to_new: bool) -> bool {
    let Some(conditions) = when.as_object_mut() else {
        return true;
    };
    conditions.iter_mut().all(|(name, value)| {
        if let Value::Array(list) = value {
            let count = list.len();
            list.retain_mut(|when| convert_heights(when, to_new));
            return !list.is_empty() && (name == "OR" || list.len() == count);
        }
        if !["north", "east", "south", "west"].contains(&name.as_str()) {
            return true;
        }
        let old = text(value);
        let words: Vec<&str> = old.split('|').collect();
        let new = match (to_new, old.as_str()) {
            (true, "true") => "low|tall",
            (true, "false") => "none",
            // The older versions had only one height, which is the lower one.
            (false, "tall") => return false,
            (false, _) if words.contains(&"low") && words.contains(&"none") => "true|false",
            (false, _) if words.contains(&"low") => "true",
            (false, "none") => "false",
            _ => return true,
        };
        *value = new.into();
        true
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(text: &str) -> State {
        parse_state(text)
    }

    #[test]
    fn rules_apply_in_both_directions() {
        assert!(RULES.len() > 150);
        for rule in RULES.iter() {
            // Both sides must know which values to insert.
            let has_all = |from: &Side, to: &Side| {
                let mut copied = to.state.iter().filter(|(_, value)| *value == "*");
                copied.all(|(name, _)| from.state.get(name).is_some_and(|value| value == "*"))
            };
            let is_detector = rule.new.names[0] == "daylight_detector";
            assert!(has_all(&rule.old, &rule.new), "{rule:?}");
            assert!(has_all(&rule.new, &rule.old) || is_detector, "{rule:?}");
        }
        let rule = RULES
            .iter()
            .find(|rule| rule.old.names[0] == "lit_furnace")
            .unwrap();
        let (new, old) = (state("facing=east,lit=true"), state("facing=east"));
        assert_eq!(rule.to_old(&new), Some(old.clone()));
        assert_eq!(rule.to_new(&old), Some(new));
        assert_eq!(rule.to_old(&state("facing=east,lit=false")), None);

        let turned = |key: &str, mut model: Value| {
            let mut rules = RULES.iter().filter(|rule| rule.new.names[0] == "lever");
            let rule = rules.find(|rule| rule.to_old(&state(key)).is_some());
            rule.unwrap().turn(&mut model);
            model
        };
        let east = "face=ceiling,facing=east,powered=true";
        assert_eq!(
            turned(east, json!({"x": 180, "y": 90})),
            json!({"x": 180, "y": 270})
        );
        assert_eq!(
            turned(east, json!([{"y": 180}, {}])),
            json!([{}, {"y": 180}])
        );
    }

    #[test]
    fn words_without_a_value_are_told_apart() {
        let rules = RULES
            .iter()
            .filter(|rule| rule.old.names[0] == "stone_double_slab");
        let names = |key: &str| {
            let rules = rules.clone();
            let fitting = rules.filter(|rule| rule.to_new(&state(key)).is_some());
            fitting
                .map(|rule| rule.new.names[0].as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(names("normal"), ["stone_slab"]);
        assert_eq!(names("all"), ["smooth_stone"]);
    }

    #[test]
    fn finds_the_models_of_a_state() {
        let variants = json!({"variants": {
            "age=7,facing=up": {"model": "a"},
            "facing=west": {"model": "b"},
        }});
        let found = |json: &Value, key: &str| models(json, &state(key));
        assert_eq!(
            found(&variants, "age=7,facing=west"),
            [json!({"model": "b"})]
        );
        assert_eq!(found(&variants, "age=7,facing=up"), [json!({"model": "a"})]);
        assert!(found(&variants, "age=1,facing=up").is_empty());

        let parts = json!({"multipart": [
            {"apply": {"model": "always"}},
            {"when": {"up": true}, "apply": {"model": "up"}},
            {"when": {"side": "a|b", "waterlogged": "false"}, "apply": {"model": "ab"}},
            {"when": {"OR": [{"side": "!a"}, {"up": "true"}]}, "apply": {"model": "or"}},
        ]});
        let names = |key: &str| {
            let models = found(&parts, key);
            let names = models.iter().map(|model| model["model"].as_str().unwrap());
            names.map(str::to_owned).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(names("side=a,up=false"), "always ab");
        assert_eq!(names("side=c,up=true"), "always up or");
        assert_eq!(states(&parts).len(), 2 * 2 * 2);
    }

    #[test]
    fn walls_get_two_heights_and_lose_them_again() {
        let old = json!({"multipart": [
            {"when": {"up": "true"}, "apply": {"model": "post"}},
            {"when": {"north": "true"}, "apply": {"model": "side"}},
        ]});
        let new = json!({"multipart": [
            {"when": {"up": "true"}, "apply": {"model": "post"}},
            {"when": {"north": "low"}, "apply": {"model": "side"}},
            {"when": {"north": "tall"}, "apply": {"model": "tall_side"}},
        ]});
        let mut converted = old.clone();
        assert!(convert_walls(&mut converted, &new));
        assert_eq!(converted["multipart"][1]["when"]["north"], "low|tall");
        assert!(convert_walls(&mut converted, &old));
        assert_eq!(converted, old);

        let mut converted = new.clone();
        assert!(!convert_walls(&mut converted, &new));
        assert!(convert_walls(&mut converted, &old));
        assert_eq!(converted, old);
    }
}
