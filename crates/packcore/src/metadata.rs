use std::fmt;

use serde_json::Value;

use crate::Result;

/// What a pack says about itself in `pack.mcmeta`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackInfo {
    /// The description as plain text, without colours or styling.
    pub description: String,
    /// The resource formats the pack supports, if it declares any.
    pub formats: Option<FormatRange>,
}

/// A resource pack format. Recent game versions added a minor part.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Format {
    pub major: u32,
    pub minor: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatRange {
    pub min: Format,
    pub max: Format,
}

impl PackInfo {
    pub fn parse(json: &[u8]) -> Result<Self> {
        let root = parse_json(json)?;
        let pack = &root["pack"];
        let mut description = String::new();
        flatten_text(&pack["description"], &mut description);
        Ok(Self {
            description: strip_formatting_codes(&description),
            formats: FormatRange::from_pack(pack),
        })
    }
}

impl FormatRange {
    /// Newer declarations win over older ones, because packs that support a wide range of
    /// versions carry several of them at once.
    fn from_pack(pack: &Value) -> Option<Self> {
        let min_max = || {
            Some(Self {
                min: Format::from_json(&pack["min_format"])?,
                max: Format::from_json(&pack["max_format"])?,
            })
        };
        let supported = || Self::from_list(&pack["supported_formats"]);
        let single = || {
            let format = Format::from_json(&pack["pack_format"])?;
            Some(Self {
                min: format,
                max: format,
            })
        };
        min_max().or_else(supported).or_else(single)
    }

    /// The versions that a part of a pack is for.
    pub(crate) fn from_overlay(entry: &Value) -> Option<Self> {
        let min = Format::from_json(&entry["min_format"]);
        let max = Format::from_json(&entry["max_format"]);
        let min_max = min.zip(max).map(|(min, max)| Self { min, max });
        min_max.or_else(|| Self::from_list(&entry["formats"]))
    }

    /// Accepts `15`, `[15, 34]` and an object with both ends.
    fn from_list(value: &Value) -> Option<Self> {
        let (min, max) = match value {
            Value::Number(_) => (value, value),
            Value::Array(range) => (range.first()?, range.get(1)?),
            Value::Object(range) => (range.get("min_inclusive")?, range.get("max_inclusive")?),
            _ => return None,
        };
        Some(Self {
            min: Format::from_json(min)?,
            max: Format::from_json(max)?,
        })
    }
}

impl FormatRange {
    /// A bound without a minor part covers every minor version.
    pub fn contains(&self, format: Format) -> bool {
        let minor = format.minor.unwrap_or(0);
        let min = (self.min.major, self.min.minor.unwrap_or(0));
        let max = (self.max.major, self.max.minor.unwrap_or(u32::MAX));
        (min..=max).contains(&(format.major, minor))
    }
}

impl Format {
    /// Reads the resource format from the `version.json` file inside a game jar.
    pub(crate) fn from_version_json(json: &[u8]) -> Option<Self> {
        let version = &parse_json(json).ok()?["pack_version"];
        if let Some(major) = Self::from_json(&version["resource_major"]) {
            let minor = Self::from_json(&version["resource_minor"]);
            return Some(Self {
                minor: minor.map(|minor| minor.major),
                ..major
            });
        }
        // Older versions have no minor part, and the oldest used one format for everything.
        Self::from_json(&version["resource"]).or_else(|| Self::from_json(version))
    }

    /// Accepts `104`, `[104]` and `[104, 1]`.
    fn from_json(value: &Value) -> Option<Self> {
        let number = |value: &Value| u32::try_from(value.as_u64()?).ok();
        match value {
            Value::Array(parts) => Some(Self {
                major: number(parts.first()?)?,
                minor: parts.get(1).and_then(number),
            }),
            _ => Some(Self {
                major: number(value)?,
                minor: None,
            }),
        }
    }
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.major)?;
        match self.minor {
            Some(minor) => write!(f, ".{minor}"),
            None => Ok(()),
        }
    }
}

impl fmt::Display for FormatRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.min == self.max {
            write!(f, "{}", self.min)
        } else {
            write!(f, "{}–{}", self.min, self.max)
        }
    }
}

/// Parses JSON, tolerating the byte order mark that some Windows editors add.
pub(crate) fn parse_json(json: &[u8]) -> Result<Value> {
    let json = json.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(json);
    Ok(serde_json::from_slice(json)?)
}

/// Collects the visible text of a Minecraft text component.
fn flatten_text(component: &Value, out: &mut String) {
    match component {
        Value::String(text) => out.push_str(text),
        Value::Array(parts) => parts.iter().for_each(|part| flatten_text(part, out)),
        Value::Object(fields) => {
            let text = ["text", "fallback", "translate"]
                .iter()
                .find_map(|key| fields.get(*key)?.as_str());
            out.push_str(text.unwrap_or_default());
            if let Some(extra) = fields.get("extra") {
                flatten_text(extra, out);
            }
        }
        _ => {}
    }
}

/// Removes legacy codes such as `§a`.
fn strip_formatting_codes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '§' {
            chars.next();
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn formats(pack: &str) -> Option<String> {
        let json = format!(r#"{{"pack": {pack}}}"#);
        let info = PackInfo::parse(json.as_bytes()).unwrap();
        info.formats.map(|formats| formats.to_string())
    }

    #[test]
    fn reads_every_format_declaration() {
        assert_eq!(formats(r#"{"pack_format": 15}"#).unwrap(), "15");
        assert_eq!(formats(r#"{"supported_formats": 18}"#).unwrap(), "18");
        assert_eq!(
            formats(r#"{"supported_formats": [15, 34]}"#).unwrap(),
            "15–34"
        );
        assert_eq!(
            formats(r#"{"supported_formats": {"min_inclusive": 15, "max_inclusive": 34}}"#)
                .unwrap(),
            "15–34"
        );
        assert_eq!(
            formats(r#"{"min_format": 97, "max_format": 104}"#).unwrap(),
            "97–104"
        );
        assert_eq!(
            formats(r#"{"min_format": [97, 1], "max_format": [104]}"#).unwrap(),
            "97.1–104"
        );
        assert_eq!(formats("{}"), None);
    }

    #[test]
    fn newest_format_declaration_wins() {
        let pack = r#"{"pack_format": 15, "supported_formats": [15, 34], "min_format": 15, "max_format": 104}"#;
        assert_eq!(formats(pack).unwrap(), "15–104");
    }

    #[test]
    fn range_bounds_cover_minor_versions() {
        let range = |json: &str| {
            let json = format!(r#"{{"pack": {json}}}"#);
            PackInfo::parse(json.as_bytes()).unwrap().formats.unwrap()
        };
        let format = |major, minor| Format { major, minor };
        let whole = range(r#"{"min_format": 97, "max_format": 104}"#);
        assert!(whole.contains(format(97, None)) && whole.contains(format(104, Some(3))));
        assert!(!whole.contains(format(96, Some(9))) && !whole.contains(format(105, Some(0))));
        let exact = range(r#"{"min_format": [97, 1], "max_format": [104, 0]}"#);
        assert!(!exact.contains(format(97, Some(0))) && !exact.contains(format(104, Some(1))));
    }

    #[test]
    fn reads_the_format_of_a_game_version() {
        let format = |version: &str| {
            let json = format!(r#"{{"pack_version": {version}}}"#);
            Format::from_version_json(json.as_bytes()).map(|format| format.to_string())
        };
        assert_eq!(
            format(r#"{"resource_major": 104, "resource_minor": 0}"#).unwrap(),
            "104.0"
        );
        assert_eq!(format(r#"{"resource": 34, "data": 48}"#).unwrap(), "34");
        assert_eq!(format("4").unwrap(), "4");
        assert_eq!(format("{}"), None);
    }

    #[test]
    fn description_becomes_plain_text() {
        let json = "\u{feff}{\"pack\": {\"description\": [\"§aMy \", {\"text\": \"pack\", \"color\": \"red\", \"extra\": [\"!\"]}]}}";
        assert_eq!(
            PackInfo::parse(json.as_bytes()).unwrap().description,
            "My pack!"
        );
    }
}
