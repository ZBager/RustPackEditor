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
    show_level(ui, folder, selected, 0)
}

fn show_level(ui: &mut Ui, folder: &Folder, selected: &str, depth: usize) -> Option<String> {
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
    let state = CollapsingState::load_with_default_open(ui.ctx(), id, depth < 2);
    let (_, header, body) = state.show_header(ui, row).body(|ui| {
        let children = folder.children.iter();
        children.fold(None, |clicked, child| {
            show_level(ui, child, selected, depth + 1).or(clicked)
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
