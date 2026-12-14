//! Every `pub const NAME: bool` in src/rules.rs is a switch the code reads: a bool hypothesis no code takes a branch
//! on would document a choice that flipping it could not change. Choices the code makes with no switch are
//! `// NAME (descriptive...)` notes in rules.rs instead.

use std::path::{Path, PathBuf};

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The source with `//` comments cut (doc comments included), so a name only mentioned in prose does not count.
fn code_of(text: &str) -> String {
    text.lines().map(|l| l.find("//").map_or(l, |i| &l[..i])).collect::<Vec<_>>().join("\n")
}

/// How often `name` occurs as a whole identifier in `code`.
fn uses(code: &str, name: &str) -> usize {
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    code.match_indices(name)
        .filter(|&(i, _)| {
            let before = code[..i].chars().next_back();
            let after = code[i + name.len()..].chars().next();
            !before.is_some_and(ident) && !after.is_some_and(ident)
        })
        .count()
}

#[test]
fn every_bool_hypothesis_in_rules_gates_some_code() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    let rules_path = src.join("rules.rs");
    let rules = std::fs::read_to_string(&rules_path).unwrap();
    let names: Vec<&str> = rules
        .lines()
        .filter_map(|l| l.strip_prefix("pub const ")?.split_once(": bool").map(|(n, _)| n))
        .collect();
    assert!(names.len() > 10, "found only {} bool consts in rules.rs", names.len());
    let codes: Vec<(PathBuf, String)> = files.iter().map(|f| (f.clone(), code_of(&std::fs::read_to_string(f).unwrap()))).collect();
    let idle: Vec<&str> = names
        .iter()
        .copied()
        .filter(|n| {
            let total: usize = codes.iter().map(|(f, c)| uses(c, n) - usize::from(*f == rules_path)).sum();
            total == 0
        })
        .collect();
    assert!(idle.is_empty(), "bool hypotheses no code reads (wire them or make them descriptive notes): {idle:?}");
}
