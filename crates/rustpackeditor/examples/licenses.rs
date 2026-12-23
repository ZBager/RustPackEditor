//! Collects the licenses of everything that is part of the finished program:
//!
//! `cargo run --example licenses -- THIRD-PARTY-LICENSES.txt`
//!
//! A second argument names another platform than this one, such as `x86_64-pc-windows-msvc`.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::Value;

const APP: &str = "rustpackeditor";
/// Folders with files that aren't part of the program.
const NOT_INCLUDED: &[&str] = &["tests", "examples", "benches", "assets", "docs"];

/// For libraries that leave out the text of their license.
const MIT: &str = "\
Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the \"Software\"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.";

struct Library {
    /// Name, version, license and address.
    title: String,
    license: String,
    holders: String,
    texts: Vec<String>,
}

fn main() {
    let mut args = env::args().skip(1);
    let output = args
        .next()
        .expect("the first argument is the file to write");
    let platform = args.next().unwrap_or_else(this_platform);
    let mut libraries = libraries(&platform);
    libraries.push(Library {
        title: "The Rust standard library (MIT OR Apache-2.0)\n  \
                https://github.com/rust-lang/rust/blob/master/COPYRIGHT"
            .to_owned(),
        license: "MIT".to_owned(),
        holders: "The Rust Project contributors".to_owned(),
        texts: Vec::new(),
    });

    // Many libraries have the same text.
    let mut by_text: BTreeMap<String, (String, Vec<String>)> = BTreeMap::new();
    let standard: Vec<String> = ["Apache License Version 2.0", "Boost Software License"]
        .iter()
        .filter_map(|start| {
            let mut texts = libraries.iter().flat_map(|library| &library.texts);
            texts.find(|text| words(text).starts_with(start)).cloned()
        })
        .collect();
    let standard = |start: &str| {
        let text = standard.iter().find(|text| words(text).starts_with(start));
        text.unwrap_or_else(|| panic!("no library has the text of the {start}"))
            .clone()
    };
    for library in &libraries {
        let mut texts = library.texts.clone();
        if texts.is_empty() {
            texts.push(match library.license.as_str() {
                license if license.contains("MIT") => {
                    format!("Copyright (c) {}\n\n{MIT}", library.holders)
                }
                license if license.contains("Apache-2.0") => standard("Apache"),
                "BSL-1.0" => standard("Boost"),
                license => panic!("{} needs the text of {license}", library.title),
            });
        }
        for text in texts {
            let (_, titles) = by_text.entry(words(&text)).or_insert((text, Vec::new()));
            titles.push(library.title.clone());
        }
    }

    let mut groups: Vec<(String, Vec<String>)> = by_text.into_values().collect();
    for (_, titles) in &mut groups {
        titles.sort();
        titles.dedup();
    }
    groups.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.1.cmp(&b.1)));
    let line = "=".repeat(80);
    let mut file = format!(
        "RustPackEditor contains the following libraries and fonts. Each license is followed by \
         a line,\nand comes after the list of what it applies to.\n\n{line}\n"
    );
    for (text, titles) in &groups {
        file += &format!("{}\n\n{}\n\n{line}\n", titles.join("\n"), text.trim_end());
    }
    fs::write(&output, file).unwrap();
    println!(
        "{output}: {} libraries, {} texts",
        libraries.len(),
        groups.len()
    );
}

fn this_platform() -> String {
    let output = run("rustc", &["-vV"]);
    let host = output.lines().find_map(|line| line.strip_prefix("host: "));
    host.expect("rustc names its platform").to_owned()
}

fn run(program: &str, arguments: &[&str]) -> String {
    let output = Command::new(program).args(arguments).output().unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{program} failed: {error}");
    String::from_utf8(output.stdout).unwrap()
}

/// The libraries that become part of the program on a platform. Those that are only for building
/// or testing it don't.
fn libraries(platform: &str) -> Vec<Library> {
    let arguments = [
        "metadata",
        "--format-version=1",
        "--locked",
        "--filter-platform",
        platform,
    ];
    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let metadata: Value = serde_json::from_str(&run(&cargo, &arguments)).unwrap();
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let packages: HashMap<String, Value> = list(&metadata["packages"])
        .into_iter()
        .map(|package| (text(&package["id"]), package))
        .collect();
    let uses: HashMap<String, Vec<Value>> = list(&metadata["resolve"]["nodes"])
        .iter()
        .map(|node| (text(&node["id"]), list(&node["deps"])))
        .collect();

    let app = packages.iter().find(|(_, package)| package["name"] == APP);
    let mut open = vec![app.expect("this is a part of the project").0.clone()];
    let mut included = BTreeSet::new();
    while let Some(id) = open.pop() {
        if !included.insert(id.clone()) {
            continue;
        }
        let is_included = |used: &&Value| {
            let kinds = list(&used["dep_kinds"]);
            kinds.iter().any(|kind| kind["kind"].is_null())
        };
        let used = uses[&id].iter().filter(is_included);
        open.extend(used.map(|used| text(&used["pkg"])));
    }

    let packages = included.iter().map(|id| &packages[id]);
    packages
        // The project's own parts have no source.
        .filter(|package| !package["source"].is_null())
        .map(|package| {
            let (name, license) = (text(&package["name"]), text(&package["license"]));
            let folder = PathBuf::from(text(&package["manifest_path"]));
            let mut files = Vec::new();
            find_licenses(folder.parent().unwrap(), &mut files);
            files.sort();
            let authors: Vec<String> = list(&package["authors"])
                .iter()
                .filter_map(Value::as_str)
                // Not everyone wants their address to be spread.
                .map(|author| author.split(" <").next().unwrap_or(author).to_owned())
                .collect();
            Library {
                title: format!(
                    "{name} {} ({license})\n  {}",
                    text(&package["version"]),
                    package["repository"]
                        .as_str()
                        .unwrap_or("https://crates.io")
                ),
                license,
                holders: match authors.is_empty() {
                    true => format!("The {name} contributors"),
                    false => authors.join(", "),
                },
                texts: files
                    .iter()
                    .map(|path| String::from_utf8_lossy(&fs::read(path).unwrap()).into_owned())
                    .map(|text| text.replace("\r\n", "\n"))
                    .collect(),
            }
        })
        .collect()
}

fn find_licenses(folder: &Path, files: &mut Vec<PathBuf>) {
    let is_font = folder.file_name().is_some_and(|name| name == "fonts");
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let name = name.to_lowercase();
        if path.is_dir() {
            if !NOT_INCLUDED.contains(&name.as_str()) {
                find_licenses(&path, files);
            }
            continue;
        }
        let (stem, extension) = name.rsplit_once('.').unwrap_or((&name, ""));
        let starts = [
            "license",
            "licence",
            "copying",
            "copyright",
            "notice",
            "unlicense",
        ];
        let is_license = starts.iter().any(|start| stem.starts_with(start))
            && !["rs", "toml", "json", "html"].contains(&extension);
        if is_license || (is_font && extension == "txt") {
            files.push(path);
        }
    }
}

/// The text without line breaks and indentation, which differ between copies.
fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
