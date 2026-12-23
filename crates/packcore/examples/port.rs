//! Converts a pack to another version of the game and prints what was done:
//!
//! `cargo run --release --example port -- pack game.jar [new pack]`
//!
//! Without the last argument, nothing is written.

use std::{collections::BTreeMap, path::PathBuf};

use packcore::{Pack, minecraft::InstalledVersion, port::Port};

fn main() -> packcore::Result<()> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [pack, jar, target @ ..] = args.as_slice() else {
        panic!("expected a pack and a game jar");
    };
    let name = jar.file_stem().unwrap_or_default().to_string_lossy();
    let version = InstalledVersion {
        name: name.replace("minecraft-", "").replace("-client", ""),
        launcher: "",
        jar: jar.clone(),
    };
    let format = version.resource_format().expect("a game jar with a format");

    let mut pack = Pack::open(pack)?;
    let port = Port::new(&mut pack, &mut Pack::open(jar)?, format)?;
    let report = port.report();
    println!("format {format}, {} files", port.entries().len());
    println!("{} renamed", report.renamed.len());
    println!("{} cut out of sheets", report.cut.len());
    println!("{} old sheets used again", report.revived.len());
    println!("{} sheets assembled", report.assembled.len());
    println!("{} converted", report.converted.len());
    println!("{} JSON files adapted", report.adapted.len());
    let mut notes: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for note in &report.notes {
        let issue = note.issue.to_string();
        notes.entry(issue).or_default().push(&note.path);
    }
    for (issue, paths) in notes {
        println!("{} × {issue}", paths.len());
        for path in paths {
            println!("    {path}");
        }
    }
    if let Some(target) = target.first() {
        port.write(&mut pack, target)?;
        println!("written to {}", target.display());
    }
    Ok(())
}
