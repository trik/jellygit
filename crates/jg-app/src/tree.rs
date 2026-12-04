//! Refs grouped by the prefixes in their names, for the sidebar.
//!
//! `feature/ui/x` sits in a folder `ui` inside a folder `feature`, which is
//! how people name branches precisely so they can be grouped. Pure, and
//! generic over what a leaf carries, so the shape is tested without a
//! repository or a frame.

/// One entry in a level of the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node<T> {
    Folder {
        /// The last segment, which is what the row says.
        name: String,
        /// Every segment down to here, `feature/ui`: what a folder is
        /// remembered by when it is folded away.
        path: String,
        children: Vec<Node<T>>,
    },
    Leaf {
        /// The last segment of the name.
        name: String,
        item: T,
    },
}

impl<T> Node<T> {
    /// Every leaf under this node, however deep.
    pub fn leaves(&self) -> Vec<&T> {
        match self {
            Node::Leaf { item, .. } => vec![item],
            Node::Folder { children, .. } => children.iter().flat_map(Node::leaves).collect(),
        }
    }
}

/// Group `items` by their names' `/`-separated prefixes.
///
/// Folders come before the leaves beside them, each in the order they were
/// first met — the caller's order, which for refs is already by name.
pub fn build<T>(items: impl IntoIterator<Item = (String, T)>) -> Vec<Node<T>> {
    let mut root = Vec::new();
    for (name, item) in items {
        insert(&mut root, "", &name, item);
    }
    sort(&mut root);
    root
}

fn insert<T>(level: &mut Vec<Node<T>>, above: &str, name: &str, item: T) {
    // A leading or doubled slash would make a folder with no name; git does
    // not allow either in a ref, so treating it as part of the name is fine.
    match name
        .split_once('/')
        .filter(|(head, rest)| !head.is_empty() && !rest.is_empty())
    {
        None => level.push(Node::Leaf {
            name: name.to_owned(),
            item,
        }),
        Some((head, rest)) => {
            let path = if above.is_empty() {
                head.to_owned()
            } else {
                format!("{above}/{head}")
            };
            let at = level
                .iter()
                .position(|n| matches!(n, Node::Folder { name, .. } if name == head));
            let at = at.unwrap_or_else(|| {
                level.push(Node::Folder {
                    name: head.to_owned(),
                    path: path.clone(),
                    children: Vec::new(),
                });
                level.len() - 1
            });
            if let Node::Folder { children, .. } = &mut level[at] {
                insert(children, &path, rest, item);
            }
        }
    }
}

/// Folders first, stably, at every level.
fn sort<T>(level: &mut [Node<T>]) {
    level.sort_by_key(|n| matches!(n, Node::Leaf { .. }));
    for node in level {
        if let Node::Folder { children, .. } = node {
            sort(children);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tree as indented text, which is far easier to read in a failure
    /// than the nodes themselves.
    fn shape(nodes: &[Node<u8>], depth: usize, out: &mut String) {
        for node in nodes {
            let pad = "  ".repeat(depth);
            match node {
                Node::Folder {
                    name,
                    path,
                    children,
                } => {
                    out.push_str(&format!("{pad}{name}/ ({path})\n"));
                    shape(children, depth + 1, out);
                }
                Node::Leaf { name, item } => out.push_str(&format!("{pad}{name} = {item}\n")),
            }
        }
    }

    fn drawn(names: &[&str]) -> String {
        let tree = build(
            names
                .iter()
                .enumerate()
                .map(|(i, n)| ((*n).to_owned(), i as u8)),
        );
        let mut out = String::new();
        shape(&tree, 0, &mut out);
        out
    }

    #[test]
    fn names_without_a_slash_stay_flat() {
        assert_eq!(drawn(&["main", "next"]), "main = 0\nnext = 1\n");
    }

    #[test]
    fn a_prefix_becomes_a_folder_and_folders_nest() {
        assert_eq!(
            drawn(&["feature/a", "main", "feature/ui/b", "feature/c"]),
            "feature/ (feature)\n  \
               ui/ (feature/ui)\n    \
                 b = 2\n  \
               a = 0\n  \
               c = 3\n\
             main = 1\n"
        );
    }

    #[test]
    fn a_folder_knows_every_leaf_under_it() {
        let tree = build([
            ("f/a".to_owned(), 1),
            ("f/g/b".to_owned(), 2),
            ("x".to_owned(), 3),
        ]);
        let mut leaves: Vec<u8> = tree[0].leaves().into_iter().copied().collect();
        leaves.sort();
        assert_eq!(leaves, [1, 2]);
    }
}
