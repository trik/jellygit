//! The function a hunk sits in, for its `@@` header.
//!
//! git's own answer is the nearest line above that starts with a letter, which
//! in any indented language names the `impl` or the `class` rather than the
//! method being changed. Here the line above has to look like a definition in
//! the file's language, and has to be indented less than the code under it: a
//! definition the hunk is not inside — a sibling that has already closed — is
//! at the same depth or deeper, and is passed over.

/// How a file's definitions are recognised, from its extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lang {
    Rust,
    Python,
    Ruby,
    Go,
    /// C, C++, Java, C#, Kotlin, Swift and their kin: braces, and a function
    /// is a name followed by its parameters.
    CLike,
    /// JavaScript and TypeScript, which add `function` and arrow functions.
    Script,
    Shell,
    /// Anything else gets git's own rule.
    Other,
}

fn lang(path: &str) -> Lang {
    let name = path.rsplit('/').next().unwrap_or(path);
    let ext = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "rs" => Lang::Rust,
        "py" | "pyi" | "pyw" => Lang::Python,
        "rb" | "rake" => Lang::Ruby,
        "go" => Lang::Go,
        "c" | "h" | "cc" | "cpp" | "cxx" | "c++" | "hpp" | "hh" | "hxx" | "inl" | "m" | "mm"
        | "java" | "cs" | "kt" | "kts" | "swift" | "scala" | "dart" | "php" | "groovy" => {
            Lang::CLike
        }
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "vue" | "svelte" => {
            Lang::Script
        }
        "sh" | "bash" | "zsh" | "ksh" => Lang::Shell,
        _ => Lang::Other,
    }
}

/// The longest a header's function line is kept to.
const MAX_CHARS: usize = 160;

/// The definition enclosing line `start` (0-based) of `lines`, the first line
/// a hunk shows, tidied for a header. `None` where there is none to name.
pub(crate) fn enclosing(path: &str, lines: &[&str], start: usize) -> Option<String> {
    let start = start.min(lines.len());
    let lang = lang(path);

    if lang == Lang::Other {
        // git's rule: the nearest line above starting with a letter, `_` or
        // `$`.
        return lines[..start]
            .iter()
            .rev()
            .find(|l| l.starts_with(|c: char| c.is_alphabetic() || c == '_' || c == '$'))
            .map(|l| tidy(l));
    }

    // How deep the hunk's own code is. What encloses it is shallower.
    let mut limit = lines[start..]
        .iter()
        .take(64)
        .find(|l| counts(l))
        .map(|l| indent(l))
        .unwrap_or(usize::MAX);

    for line in lines[..start].iter().rev() {
        if !counts(line) {
            continue;
        }
        let depth = indent(line);
        if depth < limit && defines(lang, line.trim()) {
            return Some(tidy(line));
        }
        limit = limit.min(depth);
        if limit == 0 {
            // Nothing can be shallower than the left edge.
            return None;
        }
    }

    None
}

/// Whether a line says how deep the code around it is. Blank lines and
/// comments do not — a comment at the left edge inside a function is common —
/// and nor does a line that only closes something: the `) -> T {` ending a
/// signature sits at the depth of the `fn` that opened it, and a C function's
/// opening brace at the left edge sits below its name.
fn counts(line: &str) -> bool {
    let t = line.trim();
    !(t.is_empty()
        || t.starts_with("//")
        || t.starts_with("/*")
        || t.starts_with('*')
        || t.starts_with('#')
        || t.starts_with(['}', ')', ']'])
        || t == "{")
}

/// Leading whitespace, a tab counted as four.
fn indent(line: &str) -> usize {
    line.chars()
        .take_while(|c| c.is_whitespace())
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum()
}

fn tidy(line: &str) -> String {
    let t = line.trim().trim_end_matches('{').trim_end();
    if t.chars().count() > MAX_CHARS {
        let cut: String = t.chars().take(MAX_CHARS).collect();
        format!("{cut}…")
    } else {
        t.to_owned()
    }
}

/// Whether `t`, a trimmed line, opens a definition in `lang`.
fn defines(lang: Lang, t: &str) -> bool {
    match lang {
        Lang::Rust => rust(t),
        Lang::Python => {
            let t = t.strip_prefix("async ").unwrap_or(t);
            first_word(t).is_some_and(|w| w == "def" || w == "class")
        }
        Lang::Ruby => first_word(t).is_some_and(|w| matches!(w, "def" | "class" | "module")),
        Lang::Go => t.starts_with("func ") || t.starts_with("type "),
        Lang::Shell => t.starts_with("function ") || shell_function(t),
        Lang::CLike => c_like(t),
        Lang::Script => script(t),
        Lang::Other => false,
    }
}

fn first_word(t: &str) -> Option<&str> {
    t.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .next()
        .filter(|w| !w.is_empty())
}

fn rust(t: &str) -> bool {
    if t.ends_with(';') {
        // `mod tests;`, `fn f();` in a trait, `struct Unit;`: nothing to be
        // inside.
        return false;
    }
    let mut words = t.split_whitespace().peekable();
    while let Some(&w) = words.peek() {
        let qualifier = w == "pub"
            || w.starts_with("pub(")
            || matches!(w, "async" | "unsafe" | "default" | "extern")
            || w.starts_with('"')
            || (w == "const"
                && words
                    .clone()
                    .nth(1)
                    .is_some_and(|n| n == "fn" || n == "unsafe"));
        if !qualifier {
            break;
        }
        words.next();
    }
    words.next().is_some_and(|w| {
        matches!(
            w,
            "fn" | "impl" | "trait" | "mod" | "struct" | "enum" | "union" | "macro_rules!"
        ) || w.starts_with("impl<")
    })
}

/// Modifiers that may come ahead of what a line declares.
const MODIFIERS: &[&str] = &[
    "public",
    "private",
    "protected",
    "internal",
    "static",
    "final",
    "abstract",
    "sealed",
    "open",
    "override",
    "virtual",
    "inline",
    "extern",
    "export",
    "default",
    "async",
    "declare",
    "readonly",
    "partial",
    "suspend",
    "data",
    "synchronized",
    "unsafe",
    "constexpr",
    "explicit",
];

/// Keywords that open a body but are not a definition.
const CONTROL: &[&str] = &[
    "if", "else", "for", "foreach", "while", "switch", "do", "return", "catch", "try", "case",
    "new", "throw", "sizeof", "await", "yield", "delete", "typeof", "match", "when", "using",
    "lock", "with", "elif", "unless", "until", "assert", "print",
];

fn strip_modifiers(t: &str) -> &str {
    let mut t = t;
    loop {
        let Some(w) = first_word(t) else { return t };
        if !MODIFIERS.contains(&w) || !t[w.len()..].starts_with(char::is_whitespace) {
            return t;
        }
        t = t[w.len()..].trim_start();
    }
}

fn c_like(t: &str) -> bool {
    let t = strip_modifiers(t);
    if let Some(w) = first_word(t)
        && matches!(
            w,
            "class"
                | "struct"
                | "interface"
                | "enum"
                | "namespace"
                | "union"
                | "record"
                | "object"
                | "trait"
                | "extension"
                | "protocol"
                | "fun"
                | "func"
                | "def"
                | "function"
                | "init"
        )
        && !t.ends_with(';')
    {
        return true;
    }
    c_function(t)
}

fn script(t: &str) -> bool {
    let t = strip_modifiers(t);
    if let Some(w) = first_word(t)
        && matches!(
            w,
            "function" | "class" | "interface" | "enum" | "namespace" | "module"
        )
    {
        return true;
    }
    // `const load = async (id) => {`
    if let Some(w) = first_word(t)
        && matches!(w, "const" | "let" | "var")
        && t.contains("=>")
        && !t.ends_with(';')
    {
        return true;
    }
    c_function(t)
}

/// `name(…)` opening a body: a function or a method, as C and everything after
/// it write one. A call is ruled out by what comes before the name — an `=`,
/// a `.`, a keyword — or by the `;` after it.
fn c_function(t: &str) -> bool {
    if t.ends_with(';')
        || t.ends_with(',')
        || !t.starts_with(|c: char| c.is_alphabetic() || c == '_' || c == '~' || c == '$')
    {
        return false;
    }
    if first_word(t).is_some_and(|w| CONTROL.contains(&w)) {
        return false;
    }
    let Some(open) = t.find('(') else {
        return false;
    };
    let head = &t[..open];
    if head.contains(['=', '.', '"', '\'', '!', '?', '+', '|']) || head.contains("->") {
        return false;
    }
    // The name right before the parameters.
    head.trim_end()
        .chars()
        .last()
        .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '>' || c == '$')
}

/// `name() {` or `name ()`.
fn shell_function(t: &str) -> bool {
    let Some(at) = t.find("()") else {
        return false;
    };
    let name = t[..at].trim_end();
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | ':' | '.'))
}

#[cfg(test)]
mod tests {
    use super::enclosing;

    fn at(path: &str, text: &str, start: usize) -> Option<String> {
        let lines: Vec<&str> = text.lines().collect();
        enclosing(path, &lines, start)
    }

    const RUST: &str = "\
impl Repo {
    pub fn first(&self) -> u32 {
        1
    }

    pub(crate) async fn second(
        &self,
        x: u32,
    ) -> u32 {
        let y = x;
        y
    }
}
";

    /// git would say `impl Repo {`: the method is what was changed.
    #[test]
    fn a_rust_method_is_named_rather_than_its_impl() {
        assert_eq!(
            at("src/a.rs", RUST, 2).as_deref(),
            Some("pub fn first(&self) -> u32")
        );
    }

    /// The `) -> u32 {` closing a signature is at the method's own depth and
    /// must not hide it.
    #[test]
    fn a_signature_over_several_lines_is_found_by_its_first() {
        assert_eq!(
            at("src/a.rs", RUST, 10).as_deref(),
            Some("pub(crate) async fn second(")
        );
    }

    /// Between two methods, neither encloses the hunk: what does is the impl.
    #[test]
    fn a_closed_sibling_is_passed_over() {
        assert_eq!(at("src/a.rs", RUST, 4).as_deref(), Some("impl Repo"));
    }

    #[test]
    fn nothing_encloses_the_top_level() {
        assert_eq!(at("src/a.rs", "use x;\n\nconst A: u32 = 1;\n", 2), None);
    }

    #[test]
    fn a_python_method_is_named() {
        // A comment at the left edge says nothing about depth.
        let text = "class A:\n    def run(self):\n# note\n        return 1\n";
        assert_eq!(at("a.py", text, 3).as_deref(), Some("def run(self):"));
        let text = "class A:\n    def run(self):\n        a = 1\n        return a\n";
        assert_eq!(at("a.py", text, 3).as_deref(), Some("def run(self):"));
    }

    #[test]
    fn a_java_method_is_named_and_a_call_is_not() {
        let text = "\
public class A {
    @Override
    public void run(int x) {
        if (x > 0) {
            foo(x);
            list.forEach(y -> {
                bar(y);
            });
        }
    }
}
";
        assert_eq!(
            at("A.java", text, 6).as_deref(),
            Some("public void run(int x)")
        );
    }

    #[test]
    fn a_c_function_with_its_brace_below_is_named() {
        let text = "static int\nadd(int a, int b)\n{\n    return a + b;\n}\n";
        assert_eq!(at("x.c", text, 3).as_deref(), Some("add(int a, int b)"));
    }

    #[test]
    fn a_script_arrow_function_and_method_are_named() {
        let text = "export const load = async (id) => {\n  return id;\n};\n";
        assert_eq!(
            at("a.ts", text, 1).as_deref(),
            Some("export const load = async (id) =>")
        );
        let text =
            "class A {\n  async get(id) {\n    const x = await f(id);\n    return x;\n  }\n}\n";
        assert_eq!(at("a.js", text, 3).as_deref(), Some("async get(id)"));
    }

    #[test]
    fn an_unknown_language_takes_gits_rule() {
        let text = "[section]\nkey = 1\n  indented\nother = 2\n";
        assert_eq!(at("a.ini", text, 3).as_deref(), Some("key = 1"));
    }
}
