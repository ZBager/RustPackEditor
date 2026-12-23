//! Items that change their model with their state.
//!
//! Until 1.21.3, the model of an item could have a list of overrides. The last one whose
//! conditions were all met replaced the model. Since then, a separate file has a tree of
//! decisions that ends with the models.

use serde_json::{Map, Value, json};

/// A property that overrides could depend on, and what became of it.
struct Property {
    name: &'static str,
    /// The items that have the property. Empty if all do.
    items: &'static [&'static str],
    kind: Kind,
}

enum Kind {
    /// Either 0 or 1.
    Flag(&'static str),
    /// A number. The settings tell the game how to calculate the same one as before.
    Number {
        name: &'static str,
        settings: &'static [(&'static str, f64)],
    },
    /// A number that stood for one of several words.
    Choice {
        name: &'static str,
        /// The property of the block, if that is what the choice depends on.
        block_state: Option<&'static str>,
        words: &'static [(&'static str, f64)],
        /// The number for everything else.
        otherwise: f64,
    },
    /// The position of a hand. The game's own files know how to handle other dimensions.
    Dial(&'static str),
}

const LIGHT_LEVELS: &[(&str, f64)] = &[
    ("0", 0.0),
    ("1", 0.0625),
    ("2", 0.125),
    ("3", 0.1875),
    ("4", 0.25),
    ("5", 0.3125),
    ("6", 0.375),
    ("7", 0.4375),
    ("8", 0.5),
    ("9", 0.5625),
    ("10", 0.625),
    ("11", 0.6875),
    ("12", 0.75),
    ("13", 0.8125),
    ("14", 0.875),
    ("15", 0.9375),
];

const TRIM_MATERIALS: &[(&str, f64)] = &[
    ("minecraft:quartz", 0.1),
    ("minecraft:iron", 0.2),
    ("minecraft:netherite", 0.3),
    ("minecraft:redstone", 0.4),
    ("minecraft:copper", 0.5),
    ("minecraft:gold", 0.6),
    ("minecraft:emerald", 0.7),
    ("minecraft:diamond", 0.8),
    ("minecraft:lapis", 0.9),
    ("minecraft:amethyst", 1.0),
];

/// In the order of the decisions, from the outside in.
const PROPERTIES: &[Property] = &[
    Property {
        name: "custom_model_data",
        items: &[],
        kind: Kind::Number {
            name: "custom_model_data",
            settings: &[],
        },
    },
    Property {
        name: "lefthanded",
        items: &[],
        kind: Kind::Choice {
            name: "main_hand",
            block_state: None,
            words: &[("right", 0.0), ("left", 1.0)],
            otherwise: 0.0,
        },
    },
    Property {
        name: "firework",
        items: &["crossbow"],
        kind: Kind::Choice {
            name: "charge_type",
            block_state: None,
            words: &[("none", 0.0), ("arrow", 0.0), ("rocket", 1.0)],
            otherwise: 0.0,
        },
    },
    Property {
        name: "charged",
        items: &["crossbow"],
        kind: Kind::Choice {
            name: "charge_type",
            block_state: None,
            words: &[("none", 0.0), ("arrow", 1.0), ("rocket", 1.0)],
            otherwise: 0.0,
        },
    },
    Property {
        name: "broken",
        items: &["elytra"],
        kind: Kind::Flag("broken"),
    },
    Property {
        name: "cast",
        items: &["fishing_rod"],
        kind: Kind::Flag("fishing_rod/cast"),
    },
    Property {
        name: "blocking",
        items: &["shield"],
        kind: Kind::Flag("using_item"),
    },
    Property {
        name: "throwing",
        items: &["trident"],
        kind: Kind::Flag("using_item"),
    },
    Property {
        name: "tooting",
        items: &["goat_horn"],
        kind: Kind::Flag("using_item"),
    },
    Property {
        name: "pulling",
        items: &["bow", "crossbow"],
        kind: Kind::Flag("using_item"),
    },
    Property {
        name: "pull",
        items: &["bow"],
        kind: Kind::Number {
            name: "use_duration",
            settings: &[("scale", 0.05)],
        },
    },
    Property {
        name: "pull",
        items: &["crossbow"],
        kind: Kind::Number {
            name: "crossbow/pull",
            settings: &[],
        },
    },
    Property {
        name: "brushing",
        items: &["brush"],
        kind: Kind::Number {
            name: "use_cycle",
            settings: &[("period", 10.0), ("scale", 0.1)],
        },
    },
    Property {
        name: "filled",
        items: &["bundle"],
        kind: Kind::Number {
            name: "bundle/fullness",
            settings: &[],
        },
    },
    Property {
        name: "level",
        items: &["light"],
        kind: Kind::Choice {
            name: "block_state",
            block_state: Some("level"),
            words: LIGHT_LEVELS,
            otherwise: 1.0,
        },
    },
    Property {
        name: "honey_level",
        items: &["bee_nest", "beehive"],
        kind: Kind::Choice {
            name: "block_state",
            block_state: Some("honey_level"),
            words: &[("0", 0.0), ("5", 1.0)],
            otherwise: 0.0,
        },
    },
    Property {
        name: "damaged",
        items: &[],
        kind: Kind::Flag("damaged"),
    },
    Property {
        name: "damage",
        items: &[],
        kind: Kind::Number {
            name: "damage",
            settings: &[],
        },
    },
    Property {
        name: "cooldown",
        items: &[],
        kind: Kind::Number {
            name: "cooldown",
            settings: &[],
        },
    },
    Property {
        name: "trim_type",
        items: &[],
        kind: Kind::Choice {
            name: "trim_material",
            block_state: None,
            words: TRIM_MATERIALS,
            otherwise: 0.0,
        },
    },
    Property {
        name: "time",
        items: &["clock"],
        kind: Kind::Dial("time"),
    },
    Property {
        name: "angle",
        items: &["compass", "recovery_compass"],
        kind: Kind::Dial("compass"),
    },
];

/// A model in the converted pack.
#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    /// The name with its namespace.
    pub name: String,
    /// Whether the game draws the item in a special way, like a shield, so that the model only
    /// tells where.
    pub is_special: bool,
}

/// An entry of the list that chose the model until 1.21.3.
#[derive(Debug, Clone, PartialEq)]
pub struct Override {
    pub conditions: Vec<(String, f64)>,
    pub model: Model,
}

/// Something that is chosen when all conditions are met. They are the smallest numbers that the
/// properties must have.
#[derive(Debug, Clone, PartialEq)]
struct Choice<T> {
    conditions: Vec<(&'static str, f64)>,
    model: T,
}

/// The properties that an item has.
fn properties(item: &str) -> impl Iterator<Item = &'static Property> {
    let has =
        move |property: &&Property| property.items.is_empty() || property.items.contains(&item);
    PROPERTIES.iter().filter(has)
}

fn find_property(item: &str, fits: impl Fn(&Property) -> bool) -> Option<&'static Property> {
    properties(item).find(|property| fits(property))
}

/// Makes the file that chooses the model of an item from the overrides it had. `game` is the
/// file of the game for that item. `None` if that one does the same.
///
/// Whatever the overrides don't depend on stays as it is in the game.
pub fn definition(
    item: &str,
    model: &Model,
    overrides: &[Override],
    game: &Value,
) -> Option<Value> {
    let tree = &game["model"];
    let leaf = |model: &Model| leaf(model, tree).unwrap_or_else(|| tree.clone());
    let choices: Vec<Choice<Value>> = overrides
        .iter()
        .map(|entry| Choice {
            conditions: entry
                .conditions
                .iter()
                .filter_map(|(name, value)| {
                    let property = find_property(item, |known| known.name == name)?;
                    Some((property.name, *value))
                })
                .collect(),
            model: leaf(&entry.model),
        })
        .collect();

    let mut known = Vec::new();
    let is_exact = flatten(item, &with_placed_leaves(tree, None), &[], &mut known);
    let depends_on = |choices: &[Choice<Value>], name: &str| {
        let mut conditions = choices.iter().flat_map(|choice| &choice.conditions);
        conditions.any(|(other, _)| *other == name)
    };
    let properties: Vec<&Property> = properties(item).collect();
    let is_replaced = properties
        .iter()
        .any(|property| depends_on(&choices, property.name) && depends_on(&known, property.name));
    let base = match mentions(tree, &model.name) && !is_replaced {
        true => tree.clone(),
        false => leaf(model),
    };
    let new = decide(&properties, choices, &base, tree);
    // The same decisions can be written in several ways.
    let current = decide(&properties, known, tree, tree);
    if new == *tree || (is_exact && new == current) {
        return None;
    }
    let mut definition = game.clone();
    definition["model"] = new;
    Some(definition)
}

/// The end of a decision that shows a model. The game's own file knows about colors and special
/// models. `None` if this can only be shown the way the game does it.
fn leaf(model: &Model, game: &Value) -> Option<Value> {
    let mut leaves = Vec::new();
    collect_leaves(game, None, &mut leaves);
    if let Some(leaf) = leaves.iter().find(|leaf| shows(leaf, &model.name)) {
        return Some(leaf.clone());
    }
    if model.is_special {
        let mut leaf = leaves.into_iter().find(|leaf| kind(leaf) == "special")?;
        leaf["base"] = model.name.as_str().into();
        return Some(leaf);
    }
    let mut leaf = json!({ "type": "minecraft:model", "model": model.name });
    if let Some(tints) = leaves.iter().find_map(|leaf| leaf.get("tints")) {
        leaf["tints"] = tints.clone();
    }
    Some(leaf)
}

/// Collects the ends of all decisions. What applies to a whole branch becomes part of them.
fn collect_leaves(node: &Value, transformation: Option<&Value>, leaves: &mut Vec<Value>) {
    let transformation = node.get("transformation").or(transformation);
    match kind(node) {
        "model" | "special" => {
            let mut leaf = node.clone();
            if let Some(transformation) = transformation {
                leaf["transformation"] = transformation.clone();
            }
            leaves.push(leaf);
        }
        // The parts of a composite only make sense together.
        "composite" => {}
        _ => {
            for branch in branches(node) {
                collect_leaves(branch, transformation, leaves);
            }
        }
    }
}

/// Moves what applies to whole branches to the ends of them.
fn with_placed_leaves(node: &Value, transformation: Option<&Value>) -> Value {
    let mut node = node.clone();
    let own = node
        .as_object_mut()
        .and_then(|node| node.shift_remove("transformation"));
    let transformation = own.as_ref().or(transformation);
    match (kind(&node), transformation) {
        ("model" | "special" | "composite", Some(transformation)) => {
            node["transformation"] = transformation.clone();
        }
        _ => {
            for branch in branches_mut(&mut node) {
                *branch = with_placed_leaves(branch, transformation);
            }
        }
    }
    node
}

fn branches(node: &Value) -> impl Iterator<Item = &Value> {
    let direct = ["on_true", "on_false", "fallback"];
    let direct = direct.into_iter().filter_map(|name| node.get(name));
    let lists = ["cases", "entries"].into_iter();
    let lists = lists.filter_map(|name| node.get(name)?.as_array());
    direct.chain(lists.flatten().filter_map(|entry| entry.get("model")))
}

fn branches_mut(node: &mut Value) -> impl Iterator<Item = &mut Value> {
    let fields = node.as_object_mut().into_iter().flatten();
    fields.flat_map(|(name, field)| match (name.as_str(), field) {
        ("on_true" | "on_false" | "fallback", field) => vec![field],
        ("cases" | "entries", Value::Array(entries)) => entries
            .iter_mut()
            .filter_map(|entry| entry.get_mut("model"))
            .collect(),
        ("models", Value::Array(models)) => models.iter_mut().collect(),
        _ => Vec::new(),
    })
}

fn kind(node: &Value) -> &str {
    short(&node["type"])
}

/// A name of the game without its namespace.
fn short(name: &Value) -> &str {
    let name = name.as_str().unwrap_or_default();
    name.strip_prefix("minecraft:").unwrap_or(name)
}

fn is_same(name: &Value, other: &str) -> bool {
    name.is_string() && short(name) == other.strip_prefix("minecraft:").unwrap_or(other)
}

fn shows(leaf: &Value, model: &str) -> bool {
    is_same(&leaf["model"], model) || is_same(&leaf["base"], model)
}

fn mentions(node: &Value, model: &str) -> bool {
    match kind(node) {
        "model" | "special" => shows(node, model),
        _ => branches(node).any(|branch| mentions(branch, model)),
    }
}

/// Turns choices into decisions. The last choice whose conditions are met counts, or `base` if
/// there is none.
fn decide(
    properties: &[&Property],
    mut choices: Vec<Choice<Value>>,
    base: &Value,
    game: &Value,
) -> Value {
    // Nothing before a choice without conditions can count.
    let mut base = base;
    let last;
    if let Some(index) = choices
        .iter()
        .rposition(|choice| choice.conditions.is_empty())
    {
        last = choices
            .drain(..=index)
            .next_back()
            .map(|choice| choice.model);
        base = last.as_ref().unwrap_or(base);
    }
    let Some((property, others)) = properties.split_first().filter(|_| !choices.is_empty()) else {
        return base.clone();
    };
    let mut limits: Vec<f64> = choices
        .iter()
        .flat_map(|choice| &choice.conditions)
        .filter(|(name, _)| *name == property.name)
        .map(|(_, limit)| *limit)
        .collect();
    if limits.is_empty() {
        return decide(others, choices, base, game);
    }
    limits.sort_by(f64::total_cmp);
    limits.dedup();

    let at = |value: f64| {
        let mut left = Vec::new();
        for choice in choices.iter().rev() {
            let (own, conditions): (Vec<_>, Vec<_>) = choice
                .conditions
                .iter()
                .partition(|(name, _)| *name == property.name);
            if own.iter().any(|(_, limit)| *limit > value) {
                continue;
            }
            let is_last = conditions.is_empty();
            let model = choice.model.clone();
            left.push(Choice { conditions, model });
            if is_last {
                break;
            }
        }
        left.reverse();
        decide(others, left, base, game)
    };
    match property.kind {
        Kind::Flag(name) => {
            let (off, on) = (at(0.0), at(1.0));
            if off == on {
                return off;
            }
            json!({
                "type": "minecraft:condition",
                "property": format!("minecraft:{name}"),
                "on_true": on,
                "on_false": off,
            })
        }
        Kind::Number { name, settings } => {
            let (entries, fallback) = range(&limits, 1.0, at);
            if entries.is_empty() {
                return fallback;
            }
            let mut node = json!({
                "type": "minecraft:range_dispatch",
                "property": format!("minecraft:{name}"),
                "entries": entries,
                "fallback": fallback,
            });
            for (name, value) in settings {
                node[*name] = (*value).into();
            }
            node
        }
        Kind::Choice {
            name,
            block_state,
            words,
            otherwise,
        } => {
            let fallback = at(otherwise);
            let mut cases: Vec<(Vec<Value>, Value)> = Vec::new();
            for (word, value) in words {
                let model = at(*value);
                let same = cases.iter_mut().find(|(_, other)| *other == model);
                match same {
                    _ if model == fallback => {}
                    Some((words, _)) => words.push((*word).into()),
                    None => cases.push((vec![(*word).into()], model)),
                }
            }
            // Some words are newer than the overrides, such as the latest trim materials.
            let is_new = |word: &Value| {
                let is_old = |(old, _): &(&str, f64)| is_same(word, old);
                word.is_string() && !words.iter().any(is_old)
            };
            let mut known = Vec::new();
            collect_cases(game, name, block_state, &mut known);
            for (words, model) in known {
                let words: Vec<Value> = words.into_iter().filter(is_new).collect();
                if !words.is_empty() && !cases.is_empty() {
                    cases.push((words, model));
                }
            }
            if cases.is_empty() {
                return fallback;
            }
            let cases: Vec<Value> = cases
                .into_iter()
                .map(|(mut words, model)| match words.len() {
                    1 => json!({ "when": words.remove(0), "model": model }),
                    _ => json!({ "when": words, "model": model }),
                })
                .collect();
            let mut node = json!({
                "type": "minecraft:select",
                "property": format!("minecraft:{name}"),
                "cases": cases,
                "fallback": fallback,
            });
            if let Some(block_state) = block_state {
                node["block_state_property"] = block_state.into();
            }
            node
        }
        Kind::Dial(name) => {
            let mut node = game.clone();
            match replace_dials(&mut node, name, &limits, &at) {
                true => node,
                false => at(0.0),
            }
        }
    }
}

/// What is chosen from each limit on, multiplied with the scale, and before all of them.
fn range(limits: &[f64], scale: f64, at: impl Fn(f64) -> Value) -> (Vec<Value>, Value) {
    let fallback = at(0.0);
    let mut entries: Vec<Value> = Vec::new();
    // All of these properties are at least 0.
    for limit in limits.iter().filter(|limit| **limit > 0.0) {
        let model = at(*limit);
        let previous = entries.last().map_or(&fallback, |entry| &entry["model"]);
        if model != *previous {
            entries.push(json!({ "threshold": limit * scale, "model": model }));
        }
    }
    (entries, fallback)
}

/// Collects the words and models of all decisions that depend on a property.
fn collect_cases(
    node: &Value,
    property: &str,
    block_state: Option<&str>,
    cases: &mut Vec<(Vec<Value>, Value)>,
) {
    if is_choice(node, property, block_state) {
        let own = self::cases(node);
        let own = own.map(|(words, model)| (words.into_iter().cloned().collect(), model.clone()));
        cases.extend(own);
    }
    for branch in branches(node) {
        collect_cases(branch, property, block_state, cases);
    }
}

fn is_choice(node: &Value, property: &str, block_state: Option<&str>) -> bool {
    let has_same_state = match block_state {
        Some(name) => node["block_state_property"] == name,
        None => true,
    };
    kind(node) == "select" && short(&node["property"]) == property && has_same_state
}

/// Puts models into every decision of the game that depends on the position of a hand. Returns
/// whether there is one.
fn replace_dials(
    node: &mut Value,
    property: &str,
    limits: &[f64],
    at: &impl Fn(f64) -> Value,
) -> bool {
    if kind(node) == "range_dispatch" && short(&node["property"]) == property {
        let (entries, fallback) = range(limits, scale(node), at);
        node["entries"] = entries.into();
        node["fallback"] = fallback;
        return true;
    }
    let mut found = false;
    for branch in branches_mut(node) {
        found |= replace_dials(branch, property, limits, at);
    }
    found
}

fn scale(node: &Value) -> f64 {
    node["scale"].as_f64().unwrap_or(1.0)
}

/// Turns decisions into choices, of which the last one counts. Returns whether they do the same.
fn flatten(
    item: &str,
    node: &Value,
    conditions: &[(&'static str, f64)],
    choices: &mut Vec<Choice<Value>>,
) -> bool {
    let with = |name: &'static str, value: f64| {
        let mut conditions = conditions.to_vec();
        conditions.push((name, value));
        conditions
    };
    match kind(node) {
        "model" | "special" => {
            let conditions = conditions.to_vec();
            let model = node.clone();
            choices.push(Choice { conditions, model });
            return true;
        }
        "condition" => {
            let flag = |known: &Property| matches!(known.kind, Kind::Flag(name) if name == short(&node["property"]));
            if let Some(property) = find_property(item, flag) {
                let is_exact = flatten(item, &node["on_false"], conditions, choices);
                let conditions = with(property.name, 1.0);
                return flatten(item, &node["on_true"], &conditions, choices) && is_exact;
            }
        }
        "range_dispatch" => {
            let number = |known: &Property| match known.kind {
                Kind::Number { name, .. } | Kind::Dial(name) => name == short(&node["property"]),
                _ => false,
            };
            let is_usual =
                node["index"].as_u64().unwrap_or(0) == 0 && node["normalize"] != Value::Bool(false);
            let property = find_property(item, number).filter(|_| is_usual);
            if let Some(property) = property {
                let usual_scale = match property.kind {
                    Kind::Number { settings, .. } => {
                        let scale = settings.iter().find(|(name, _)| *name == "scale");
                        scale.map_or(1.0, |(_, scale)| *scale)
                    }
                    _ => 1.0,
                };
                let mut is_exact = true;
                let entries = node["entries"].as_array().into_iter().flatten();
                let mut entries: Vec<(f64, &Value)> = entries
                    .filter_map(|entry| Some((entry["threshold"].as_f64()?, &entry["model"])))
                    .collect();
                entries.sort_by(|a, b| a.0.total_cmp(&b.0));
                // All of these properties are at least 0, so this can take the place of the
                // fallback.
                let first = entries.iter().rposition(|(threshold, _)| *threshold <= 0.0);
                match first.map(|index| entries.drain(..=index).next_back()) {
                    Some(Some((_, first))) => is_exact &= flatten(item, first, conditions, choices),
                    _ if node["fallback"].is_object() => {
                        is_exact &= flatten(item, &node["fallback"], conditions, choices);
                    }
                    _ => is_exact = false,
                }
                for (threshold, model) in entries {
                    let limit = threshold / scale(node) * usual_scale;
                    is_exact &= flatten(item, model, &with(property.name, limit), choices);
                }
                return is_exact;
            }
        }
        "select" => {
            let case = |word: &str| {
                let has = |words: &[&Value]| words.iter().any(|other| is_same(other, word));
                let case = cases(node).find(|(words, _)| has(words));
                case.map_or(&node["fallback"], |(_, model)| model)
            };
            let property = find_property(item, |known| match known.kind {
                Kind::Choice {
                    name, block_state, ..
                } => is_choice(node, name, block_state),
                _ => false,
            });
            if let Some(property) = property
                && let Kind::Choice {
                    name,
                    words,
                    otherwise,
                    ..
                } = property.kind
                && node["fallback"].is_object()
            {
                if name == "charge_type" {
                    // This was two properties before.
                    let mut is_exact = flatten(item, case("none"), conditions, choices);
                    let arrow = with("charged", 1.0);
                    is_exact &= flatten(item, case("arrow"), &arrow, choices);
                    let rocket = [arrow, vec![("firework", 1.0)]].concat();
                    return flatten(item, case("rocket"), &rocket, choices) && is_exact;
                }
                let mut values: Vec<(f64, &Value)> = words
                    .iter()
                    .map(|(word, value)| (*value, case(word)))
                    .collect();
                values.push((otherwise, &node["fallback"]));
                values.sort_by(|a, b| a.0.total_cmp(&b.0));
                values.dedup_by(|next, previous| next.1 == previous.1);
                let mut is_exact = true;
                for (value, model) in values {
                    let conditions = match value > 0.0 {
                        true => with(property.name, value),
                        false => conditions.to_vec(),
                    };
                    is_exact &= flatten(item, model, &conditions, choices);
                }
                return is_exact;
            }
        }
        _ => return false,
    }

    // The older versions didn't know what this depends on, so only the usual case is left. That
    // makes no difference if all cases are the same.
    let in_window = || {
        let mut cases = cases(node).filter(|_| short(&node["property"]) == "display_context");
        Some(cases.find(|(words, _)| words.contains(&&json!("gui")))?.1)
    };
    let usual = ["on_false", "fallback"].into_iter();
    let mut usual = usual.filter_map(|name| node.get(name));
    let Some(usual) = in_window().or_else(|| usual.next().or_else(|| branches(node).next())) else {
        return false;
    };
    let mut found = Vec::new();
    let mut is_exact = flatten(item, usual, conditions, &mut found);
    for branch in branches(node) {
        let mut other = Vec::new();
        flatten(item, branch, conditions, &mut other);
        is_exact &= other == found;
    }
    choices.append(&mut found);
    is_exact
}

/// The words and the model of each case of a decision.
fn cases(node: &Value) -> impl Iterator<Item = (Vec<&Value>, &Value)> {
    let cases = node["cases"].as_array().into_iter().flatten();
    cases.map(|case| match &case["when"] {
        Value::Array(words) => (words.iter().collect(), &case["model"]),
        word => (vec![word], &case["model"]),
    })
}

/// What the older versions need instead of the file that chooses the model of an item.
#[derive(Debug, Default, PartialEq)]
pub struct Overrides {
    /// The model without any of the overrides.
    pub base: Option<Model>,
    /// In the format of the older versions.
    pub list: Vec<Override>,
    /// Whether they do the same as the file.
    pub is_exact: bool,
}

/// Makes overrides from the file that chooses the model of an item. A few items look different
/// in a hand, and had a separate model for that. The second result is for those.
pub fn overrides(item: &str, definition: &Value) -> (Overrides, Option<Overrides>) {
    let tree = &definition["model"];
    let convert = |tree: &Value| {
        let mut choices = Vec::new();
        let is_exact = flatten(item, tree, &[], &mut choices);
        let model = |leaf: &Value| {
            let is_special = kind(leaf) == "special";
            let name = if is_special { "base" } else { "model" };
            let name = leaf[name].as_str().unwrap_or_default().to_owned();
            Model { name, is_special }
        };
        let mut result = Overrides {
            is_exact,
            ..Overrides::default()
        };
        for choice in choices {
            let model = model(&choice.model);
            if choice.conditions.is_empty() {
                result.base = Some(model);
                result.list.clear();
                continue;
            }
            let conditions = choice.conditions.into_iter();
            result.list.push(Override {
                conditions: conditions
                    .map(|(name, value)| (name.to_owned(), value))
                    .collect(),
                model,
            });
        }
        result
    };
    let is_split = ["trident", "spyglass"].contains(&item)
        && kind(tree) == "select"
        && short(&tree["property"]) == "display_context";
    if is_split {
        let mut cases = cases(tree);
        let in_window = cases.find(|(words, _)| words.contains(&&json!("gui")));
        if let Some((_, in_window)) = in_window {
            return (convert(in_window), Some(convert(&tree["fallback"])));
        }
    }
    (convert(tree), None)
}

impl Override {
    /// Reads an entry of the list. Conditions that the item doesn't have were never met.
    pub fn parse(json: &Value, item: &str) -> Option<(Vec<(String, f64)>, String)> {
        let model = json["model"].as_str()?.to_owned();
        let conditions = json["predicate"].as_object().into_iter().flatten();
        let conditions = conditions.map(|(name, value)| {
            let name = name.strip_prefix("minecraft:").unwrap_or(name);
            let property = find_property(item, |known| known.name == name)?;
            Some((property.name.to_owned(), value.as_f64()?))
        });
        Some((conditions.collect::<Option<_>>()?, model))
    }

    pub fn to_json(&self) -> Value {
        let number = |value: f64| match value.fract() == 0.0 && value.abs() < 1e15 {
            true => Value::from(value as i64),
            false => Value::from(value),
        };
        let conditions = self.conditions.iter();
        let predicate: Map<String, Value> = conditions
            .map(|(name, value)| (name.clone(), number(*value)))
            .collect();
        json!({ "predicate": predicate, "model": self.model.name })
    }
}

/// Changes the special models of a file for another version, which may need to know where they
/// are, and may have other ones. `game` is the file of that version. Returns whether the
/// version has all of them.
pub fn update_special_models(definition: &mut Value, game: &Value) -> bool {
    fn update(node: &mut Value, is_placed: bool, leaves: &[Value]) -> bool {
        let is_placed = is_placed || node.get("transformation").is_some();
        if kind(node) != "special" {
            let mut is_valid = true;
            for branch in branches_mut(node) {
                is_valid &= update(branch, is_placed, leaves);
            }
            return is_valid;
        }
        let same = |leaf: &&Value| short(&leaf["model"]["type"]) == short(&node["model"]["type"]);
        let Some(leaf) = leaves.iter().find(same) else {
            return false;
        };
        if let Some(transformation) = leaf.get("transformation").filter(|_| !is_placed) {
            node["transformation"] = transformation.clone();
        }
        true
    }
    let mut leaves = Vec::new();
    collect_leaves(&game["model"], None, &mut leaves);
    leaves.retain(|leaf| kind(leaf) == "special");
    update(&mut definition["model"], false, &leaves)
}

/// Whether a file mentions a model.
pub fn mentions_model(definition: &Value, model: &str) -> bool {
    mentions(&definition["model"], model)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(name: &str) -> Value {
        json!({"type": "minecraft:model", "model": format!("minecraft:item/{name}")})
    }

    fn model(name: &str) -> Model {
        Model {
            name: format!("minecraft:item/{name}"),
            is_special: false,
        }
    }

    fn list(entries: &[(&[(&str, f64)], &str)]) -> Vec<Override> {
        let conditions = |conditions: &[(&str, f64)]| {
            let conditions = conditions.iter();
            conditions
                .map(|(name, value)| ((*name).to_owned(), *value))
                .collect()
        };
        let entries = entries.iter();
        entries
            .map(|(all, name)| Override {
                conditions: conditions(all),
                model: model(name),
            })
            .collect()
    }

    fn bow() -> Value {
        json!({"model": {
            "type": "minecraft:condition",
            "property": "minecraft:using_item",
            "on_false": plain("bow"),
            "on_true": {
                "type": "minecraft:range_dispatch",
                "property": "minecraft:use_duration",
                "scale": 0.05,
                "entries": [
                    {"threshold": 0.65, "model": plain("bow_pulling_1")},
                    {"threshold": 0.9, "model": plain("bow_pulling_2")},
                ],
                "fallback": plain("bow_pulling_0"),
            },
        }})
    }

    const PULLING: &[(&[(&str, f64)], &str)] = &[
        (&[("pulling", 1.0)], "bow_pulling_0"),
        (&[("pulling", 1.0), ("pull", 0.65)], "bow_pulling_1"),
        (&[("pulling", 1.0), ("pull", 0.9)], "bow_pulling_2"),
    ];

    #[test]
    fn the_usual_overrides_need_no_file() {
        assert_eq!(
            definition("bow", &model("bow"), &list(PULLING), &bow()),
            None
        );
        assert_eq!(definition("bow", &model("bow"), &[], &bow()), None);
    }

    #[test]
    fn items_do_not_mix_up_properties_with_the_same_name() {
        let entries = list(&[
            (&[("pulling", 1.0), ("pull", 0.5)], "drawn"),
            (&[("charged", 1.0)], "arrow"),
            (&[("charged", 1.0), ("firework", 1.0)], "rocket"),
        ]);
        let game = json!({"model": plain("crossbow")});
        let new = definition("crossbow", &model("crossbow"), &entries, &game).unwrap();
        let text = new.to_string();
        assert!(text.contains("minecraft:crossbow/pull"));
        assert!(!text.contains("use_duration"));
        let (old, _) = overrides("crossbow", &new);
        assert!(old.is_exact);
        assert_eq!(
            definition("crossbow", &model("crossbow"), &old.list, &new),
            None
        );
    }

    #[test]
    fn other_overrides_become_decisions() {
        let mut entries = PULLING.to_vec();
        entries.push((&[("custom_model_data", 7.0)], "magic_bow"));
        entries.push((
            &[("custom_model_data", 8.0), ("pulling", 1.0)],
            "magic_pulling",
        ));
        let new = definition("bow", &model("bow"), &list(&entries), &bow()).unwrap();
        assert_eq!(
            new["model"],
            json!({
                "type": "minecraft:range_dispatch",
                "property": "minecraft:custom_model_data",
                "fallback": bow()["model"],
                "entries": [
                    {"threshold": 7.0, "model": plain("magic_bow")},
                    {"threshold": 8.0, "model": {
                        "type": "minecraft:condition",
                        "property": "minecraft:using_item",
                        "on_false": plain("magic_bow"),
                        "on_true": plain("magic_pulling"),
                    }},
                ],
            })
        );
        // The way back leads to overrides that do the same.
        let (back, in_hand) = overrides("bow", &new);
        assert!(back.is_exact && in_hand.is_none());
        assert_eq!(back.base.unwrap().name, "minecraft:item/bow");
        assert_eq!(definition("bow", &model("bow"), &back.list, &new), None);
    }

    #[test]
    fn what_overrides_do_not_mention_stays_as_in_the_game() {
        let entries = list(&[(&[("custom_model_data", 1.0)], "magic_bow")]);
        let new = definition("bow", &model("bow"), &entries, &bow()).unwrap();
        assert_eq!(new["model"]["fallback"], bow()["model"]);
    }

    #[test]
    fn the_last_override_counts() {
        let entries = list(&[
            (&[("damage", 0.5)], "worn"),
            (&[("damaged", 0.0), ("damage", 0.25)], "used"),
        ]);
        let game = json!({"model": plain("sword")});
        let new = definition("sword", &model("sword"), &entries, &game).unwrap();
        assert_eq!(new["model"]["property"], "minecraft:damage");
        assert_eq!(
            new["model"]["entries"],
            json!([{"threshold": 0.25, "model": plain("used")}])
        );
    }

    #[test]
    fn special_models_and_colors_come_from_the_game() {
        let special = |base: &str| {
            json!({
                "type": "minecraft:special",
                "base": format!("minecraft:item/{base}"),
                "model": {"type": "minecraft:shield"},
            })
        };
        let game = json!({"model": {
            "type": "minecraft:condition",
            "property": "minecraft:using_item",
            "transformation": {"scale": [1.0, -1.0, -1.0]},
            "on_false": special("shield"),
            "on_true": special("shield_blocking"),
        }, "hand_animation_on_swap": false});
        let blocking = [("blocking", 1.0)];
        let usual = list(&[(&blocking, "shield_blocking")]);
        assert_eq!(definition("shield", &model("shield"), &usual, &game), None);

        let mut own = list(&[(&blocking, "my_shield")]);
        own[0].model.is_special = true;
        let new = definition("shield", &model("shield"), &own, &game).unwrap();
        assert_eq!(new["hand_animation_on_swap"], false);
        let on_true = &new["model"]["on_true"];
        assert_eq!(on_true["base"], "minecraft:item/my_shield");
        assert_eq!(on_true["model"], json!({"type": "minecraft:shield"}));
        assert_eq!(
            on_true["transformation"],
            json!({"scale": [1.0, -1.0, -1.0]})
        );

        // An older file for the same item gets what it lacks.
        let mut older = json!({"model": special("other")});
        assert!(update_special_models(&mut older, &game));
        assert_eq!(older["model"]["transformation"], on_true["transformation"]);
        older["model"]["model"]["type"] = "minecraft:bed".into();
        assert!(!update_special_models(&mut older, &game));

        let mut colored = plain("boots");
        colored["tints"] = json!([{"type": "minecraft:dye", "default": 1}]);
        let entries = list(&[(&[("custom_model_data", 1.0)], "socks")]);
        let game = json!({"model": colored});
        let new = definition("boots", &model("boots"), &entries, &game).unwrap();
        assert_eq!(
            new["model"]["entries"][0]["model"]["tints"],
            colored["tints"]
        );
    }

    #[test]
    fn newer_words_are_kept() {
        let game = json!({"model": {
            "type": "minecraft:select",
            "property": "minecraft:trim_material",
            "cases": [
                {"when": "minecraft:quartz", "model": plain("boots_quartz")},
                {"when": "minecraft:resin", "model": plain("boots_resin")},
            ],
            "fallback": plain("boots"),
        }});
        let entries = list(&[
            (&[("trim_type", 0.1)], "my_quartz"),
            (&[("trim_type", 0.2)], "my_iron"),
        ]);
        let new = definition("boots", &model("boots"), &entries, &game).unwrap();
        let cases = new["model"]["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 3);
        assert_eq!(
            cases[0],
            json!({"when": "minecraft:quartz", "model": plain("my_quartz")})
        );
        // Everything above the last limit was the same.
        assert_eq!(cases[1]["when"].as_array().unwrap().len(), 9);
        assert_eq!(cases[2]["model"], plain("boots_resin"));

        // Without an override for iron, the older versions would show quartz for it.
        let (old, _) = overrides("boots", &game);
        assert!(old.is_exact);
        let names: Vec<_> = old.list.iter().map(|entry| entry.to_json()).collect();
        assert_eq!(
            names,
            [
                json!({"predicate": {"trim_type": 0.1}, "model": "minecraft:item/boots_quartz"}),
                json!({"predicate": {"trim_type": 0.2}, "model": "minecraft:item/boots"}),
            ]
        );
    }

    #[test]
    fn clocks_work_in_every_dimension() {
        let hand = |source: &str| {
            json!({
                "type": "minecraft:range_dispatch",
                "property": "minecraft:time",
                "source": source,
                "scale": 64.0,
                "entries": [{"threshold": 0.5, "model": plain("clock_01")}],
                "fallback": plain("clock_00"),
            })
        };
        let game = json!({"model": {
            "type": "minecraft:select",
            "property": "minecraft:context_dimension",
            "cases": [{"when": "minecraft:overworld", "model": hand("daytime")}],
            "fallback": hand("random"),
        }});
        let entries = list(&[(&[("time", 0.0)], "clock"), (&[("time", 0.5)], "night")]);
        let new = definition("clock", &model("clock"), &entries, &game).unwrap();
        for hand in [
            &new["model"]["fallback"],
            &new["model"]["cases"][0]["model"],
        ] {
            assert_eq!(hand["fallback"], plain("clock"));
            assert_eq!(
                hand["entries"],
                json!([{"threshold": 32.0, "model": plain("night")}])
            );
        }
        let (old, _) = overrides("clock", &game);
        assert!(old.is_exact);
        assert_eq!(old.list[0].conditions, [("time".to_owned(), 0.0078125)]);

        // The game doesn't have a fallback if the first number is 0.
        let mut without = game.clone();
        for hand in branches_mut(&mut without["model"]) {
            let first = json!({"threshold": 0.0, "model": hand["fallback"]});
            hand["entries"].as_array_mut().unwrap().insert(0, first);
            hand.as_object_mut().unwrap().shift_remove("fallback");
        }
        assert_eq!(overrides("clock", &without), (old, None));
    }

    #[test]
    fn what_older_versions_do_not_know_is_reduced_to_the_usual_case() {
        let split = json!({"model": {
            "type": "minecraft:select",
            "property": "minecraft:display_context",
            "cases": [{"when": ["gui", "ground"], "model": plain("flat")}],
            "fallback": plain("in_hand"),
        }});
        let (old, in_hand) = overrides("sword", &split);
        assert!(!old.is_exact && in_hand.is_none());
        assert_eq!(old.base.unwrap().name, "minecraft:item/flat");
        let (old, in_hand) = overrides("trident", &split);
        assert!(old.is_exact);
        assert_eq!(
            in_hand.unwrap().base.unwrap().name,
            "minecraft:item/in_hand"
        );

        let empty = json!({"model": {"type": "minecraft:empty"}});
        assert_eq!(overrides("sword", &empty).0, Overrides::default());
    }

    #[test]
    fn unknown_conditions_are_never_met() {
        let entry = json!({"predicate": {"minecraft:pull": 1}, "model": "item/a"});
        assert!(Override::parse(&entry, "bow").is_some());
        assert!(Override::parse(&entry, "stick").is_none());
    }
}
