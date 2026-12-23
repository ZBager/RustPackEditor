//! The folder tree on the left.

use egui::{RichText, Ui, collapsing_header::CollapsingState};

/// A folder that contains textures, directly or further down.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Folder {
    pub label: String,
    /// The start of the paths of everything inside, ending in `/`. Empty for the root.
    pub prefix: String,
    /// How many textures are in the pack, including those in subfolders.
    pub present: usize,
    /// The same, but with the textures that the pack is missing.
    pub total: usize,
    pub children: Vec<Folder>,
}

impl Folder {
    /// Builds the tree from sorted paths. The flag says whether the pack has the texture.
    pub fn build<'a>(root: &str, textures: impl Iterator<Item = (&'a str, bool)>) -> Self {
        let mut tree = Self {
            label: root.to_owned(),
            ..Self::default()
        };
        for (path, is_present) in textures {
            let mut folder = &mut tree;
            folder.count(is_present);
            let mut start = 0;
            while let Some(length) = path[start..].find('/') {
                let end = start + length + 1;
                let prefix = &path[..end];
                // The paths are sorted, but a name like `a-b/` sorts between `a.png` and `a/`,
                // so the folder isn't always the last one.
                let position = folder
                    .children
                    .iter()
                    .position(|child| child.prefix == prefix);
                let position = position.unwrap_or_else(|| {
                    folder.children.push(Self {
                        label: path[start..end - 1].to_owned(),
                        prefix: prefix.to_owned(),
                        ..Self::default()
                    });
                    folder.children.len() - 1
                });
                folder = &mut folder.children[position];
                folder.count(is_present);
                start = end;
            }
        }
        tree.children.iter_mut().for_each(Self::compact);
        tree
    }

    /// The prefix of the folder that is most likely of interest: Minecraft's textures, or those
    /// of the only mod. Everything, if there is no such folder.
    pub fn main_folder(&self) -> &str {
        let mut namespaces = Vec::new();
        self.find_texture_folders(&mut namespaces);
        let minecraft = namespaces
            .iter()
            .find(|prefix| prefix.starts_with("assets/minecraft/"));
        match (minecraft, namespaces.as_slice()) {
            (Some(prefix), _) | (None, [prefix]) => prefix,
            _ => &self.prefix,
        }
    }

    fn find_texture_folders<'a>(&'a self, found: &mut Vec<&'a str>) {
        // `assets`, the namespace, and then `textures`.
        if self.prefix.split('/').nth(2) == Some("textures") {
            found.push(&self.prefix);
        } else {
            self.children
                .iter()
                .for_each(|child| child.find_texture_folders(found));
        }
    }

    fn count(&mut self, is_present: bool) {
        self.present += usize::from(is_present);
        self.total += 1;
    }

    /// Merges folders that contain nothing but one other folder, so that
    /// `assets/minecraft/textures` takes one row instead of three.
    fn compact(&mut self) {
        while let [child] = self.children.as_mut_slice()
            && child.total == self.total
        {
            let child = std::mem::take(child);
            *self = Self {
                label: format!("{}/{}", self.label, child.label),
                ..child
            };
        }
        self.children.iter_mut().for_each(Self::compact);
    }
}

/// Shows the tree. Returns the prefix of a folder if it was clicked.
pub fn show(ui: &mut Ui, folder: &Folder, selected: &str) -> Option<String> {
    let main = folder.main_folder();
    show_level(ui, folder, selected, main, 0)
}

fn show_level(
    ui: &mut Ui,
    folder: &Folder,
    selected: &str,
    main: &str,
    depth: usize,
) -> Option<String> {
    let row = |ui: &mut Ui| {
        let clicked = ui
            .selectable_label(folder.prefix == selected, &folder.label)
            .clicked();
        let count = if folder.present == folder.total {
            folder.total.to_string()
        } else {
            format!("{} / {}", folder.present, folder.total)
        };
        ui.label(RichText::new(count).weak().small());
        clicked.then(|| folder.prefix.clone())
    };
    if folder.children.is_empty() {
        return ui
            .horizontal(|ui| {
                // Lines the label up with those of folders that have an arrow.
                ui.add_space(ui.spacing().indent);
                row(ui)
            })
            .inner;
    }

    let id = ui.make_persistent_id(("folder", &folder.prefix));
    let open = depth < 2 || main.starts_with(&folder.prefix);
    let state = CollapsingState::load_with_default_open(ui.ctx(), id, open);
    let (_, header, body) = state.show_header(ui, row).body(|ui| {
        let children = folder.children.iter();
        children.fold(None, |clicked, child| {
            show_level(ui, child, selected, main, depth + 1).or(clicked)
        })
    });
    header.inner.or(body.and_then(|body| body.inner))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_a_compact_tree() {
        let paths = [
            "assets/minecraft/textures/block/dirt.png",
            "assets/minecraft/textures/block/stone.png",
            "assets/minecraft/textures/entity/pig/pig.png",
            "pack.png",
        ];
        let tree = Folder::build("Pack", paths.into_iter().map(|path| (path, true)));
        assert_eq!((tree.present, tree.total), (4, 4));

        let [textures] = tree.children.as_slice() else {
            panic!("expected one folder: {tree:#?}");
        };
        assert_eq!(textures.label, "assets/minecraft/textures");
        assert_eq!(textures.prefix, "assets/minecraft/textures/");
        let children: Vec<_> = textures
            .children
            .iter()
            .map(|child| (child.label.as_str(), child.total))
            .collect();
        assert_eq!(children, [("block", 2), ("entity/pig", 1)]);
    }

    #[test]
    fn finds_the_main_folder() {
        let main = |paths: &[&str]| {
            let tree = Folder::build("Pack", paths.iter().map(|path| (*path, true)));
            tree.main_folder().to_owned()
        };
        let minecraft = [
            "assets/minecraft/textures/block/a.png",
            "assets/minecraft/textures/item/b.png",
        ];
        assert_eq!(main(&minecraft), "assets/minecraft/textures/");
        let optifine = "assets/minecraft/optifine/ctm/0.png";
        assert_eq!(
            main(&[optifine, minecraft[0], minecraft[1]]),
            "assets/minecraft/textures/"
        );
        assert_eq!(
            main(&["assets/a/textures/x.png", minecraft[0]]),
            "assets/minecraft/textures/block/"
        );
        assert_eq!(
            main(&["assets/a/gui/x.png", "assets/a/textures/x.png"]),
            "assets/a/textures/"
        );
        assert_eq!(
            main(&["assets/a/textures/x.png", "assets/b/textures/x.png"]),
            ""
        );
        assert_eq!(main(&["pack.png"]), "");
    }

    #[test]
    fn similar_names_stay_apart() {
        let paths = ["a/b-c/1.png", "a/b.png", "a/b/2.png", "a/b/3.png"];
        let tree = Folder::build("Pack", paths.into_iter().map(|path| (path, true)));
        let labels: Vec<_> = tree.children[0]
            .children
            .iter()
            .map(|child| child.total)
            .collect();
        assert_eq!(labels, [1, 2]);
    }
}
