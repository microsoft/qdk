use std::fs;
use std::path::{Path, PathBuf};

use super::ProtocolRule;

const RULES_MD: &str = include_str!("../../docs/rules.md");

/// Each rule's id and name, as "id. name".
fn ids_and_names() -> Vec<String> {
    ProtocolRule::ALL
        .iter()
        .map(|rule| format!("{}. {}", rule.id(), rule.name()))
        .collect()
}

/// Errors name a rule by its id and name, and a reader looks it up in
/// `docs/rules.md`: there, each rule is stated under the heading
/// "id. name", in order, and the index lists each by the same id and
/// name. A rule renamed on one side only would send the reader to no
/// section.
#[test]
fn rules_md_states_each_rule_under_its_id_and_name() {
    let headings: Vec<&str> = RULES_MD
        .lines()
        .filter_map(|line| line.strip_prefix("### "))
        .filter(|heading| heading.split_once(". ").is_some_and(|(id, _)| is_id(id)))
        .collect();
    assert_eq!(headings, ids_and_names(), "the rules' headings");

    let index: Vec<String> = RULES_MD
        .lines()
        .filter_map(|line| {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            (cells.len() > 2 && is_id(cells[1])).then(|| format!("{}. {}", cells[1], cells[2]))
        })
        .collect();
    assert_eq!(index, ids_and_names(), "the rules' index");
}

/// Whether `text` is a rule's id: a group in capitals, a dash, a number.
fn is_id(text: &str) -> bool {
    text.split_once('-').is_some_and(|(group, number)| {
        !group.is_empty()
            && group.chars().all(|letter| letter.is_ascii_uppercase())
            && !number.is_empty()
            && number.chars().all(|digit| digit.is_ascii_digit())
    })
}

/// A user whose run fails reads the rule's tag in the error, as in
/// "(rule: one output per shot (CALL-6))", and looks the rule up in
/// `docs/rules.md` by its id or its name. So each rule's tag holds its id
/// in parentheses and its name mid-sentence, its first letter in lower
/// case. A tag that left out the id, or kept the heading's capital, would
/// match no rule a reader can find, and every check's test would still
/// pass, since they look for the same tag.
#[test]
fn each_rules_tag_holds_its_id_and_its_name_mid_sentence() {
    for rule in ProtocolRule::ALL {
        let tag = rule.tag();
        let mut letters = rule.name().chars();
        let first = letters.next().expect("every rule has a name");
        let name_mid_sentence = format!("{}{}", first.to_ascii_lowercase(), letters.as_str());
        assert!(
            tag.contains(&format!("({})", rule.id())),
            "{tag} names {}'s id",
            rule.id()
        );
        assert!(
            tag.contains(&name_mid_sentence),
            "{tag} names {name_mid_sentence:?} mid-sentence"
        );
    }
}

/// A reader who meets a rule's id in a message (an error a part builds,
/// a test's failure report) looks the rule up by it, and trusts that the
/// message meant that rule. A message that cites an id under another
/// rule's wording, left behind when a rule was split or renumbered, sends
/// the reader to the wrong rule, and no other test sees it. So, in the
/// protocol's crates, each string literal that cites a rule's id in
/// parentheses names that rule earlier in the same literal, and each
/// "(rule: …)" tag a Markdown page writes is the rule's own. For
/// instance, a message "a failed part keeps its failure", ending with the
/// order law's id, is refused: the order law is not about failures.
#[test]
fn every_message_citing_a_rules_id_names_that_rule() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the core crate sits in the protocol's workspace");
    let mut faults = Vec::new();
    for file in files_under(root) {
        let text = fs::read_to_string(&file).expect("the workspace's files are readable");
        match file.extension().and_then(|extension| extension.to_str()) {
            Some("rs") => {
                for (line, literal) in string_literals(&text) {
                    for fault in misnamed_ids(&literal) {
                        faults.push(format!("{}:{line}: {fault}", file.display()));
                    }
                }
            }
            Some("md") => {
                for fault in misnamed_tags(&text) {
                    faults.push(format!("{}: {fault}", file.display()));
                }
            }
            _ => {}
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// The `.rs` and `.md` files under `dir`, build output and hidden
/// folders left out.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).expect("the workspace's folders are readable") {
            let path = entry.expect("a folder's entry is readable").path();
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            if path.is_dir() {
                if name != "target" && !name.starts_with('.') {
                    folders.push(path);
                }
            } else if matches!(
                path.extension().and_then(|extension| extension.to_str()),
                Some("rs" | "md")
            ) {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

/// Each "(id)" of a rule in `literal` not preceded, in it, by that rule's
/// name, whatever its case.
fn misnamed_ids(literal: &str) -> Vec<String> {
    let lower = literal.to_lowercase();
    ProtocolRule::ALL
        .iter()
        .flat_map(|rule| {
            let cited = format!("({})", rule.id());
            let name = rule.name().to_lowercase();
            lower
                .match_indices(&cited.to_lowercase())
                .filter(|(at, _)| !lower[..*at].contains(&name))
                .map(|_| format!("{cited} without its name {:?} in {literal:?}", rule.name()))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Each "(rule: … (id))" tag in `page` whose wording, its line breaks
/// read as spaces, is not that rule's.
fn misnamed_tags(page: &str) -> Vec<String> {
    page.match_indices("(rule: ")
        .filter_map(|(start, _)| {
            let end = start + page[start..].find("))")? + 2;
            let tag = page[start..end]
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let rule = ProtocolRule::ALL
                .iter()
                .find(|rule| tag.ends_with(&format!("({}))", rule.id())))?;
            (tag != rule.tag()).then(|| format!("{tag} is not {}", rule.tag()))
        })
        .collect()
}

/// The string literals of the Rust `source`, each with the line it starts
/// on and its text, escapes resolved and a line continued with `\` joined.
/// Comments, character literals and lifetimes are skipped.
fn string_literals(source: &str) -> Vec<(usize, String)> {
    let chars: Vec<char> = source.chars().collect();
    let mut literals = Vec::new();
    let (mut at, mut line) = (0, 1);
    while at < chars.len() {
        match chars[at] {
            '\n' => {
                line += 1;
                at += 1;
            }
            '/' if chars.get(at + 1) == Some(&'/') => {
                while at < chars.len() && chars[at] != '\n' {
                    at += 1;
                }
            }
            '/' if chars.get(at + 1) == Some(&'*') => {
                at += 2;
                while at < chars.len() && !(chars[at] == '*' && chars.get(at + 1) == Some(&'/')) {
                    line += usize::from(chars[at] == '\n');
                    at += 1;
                }
                at += 2;
            }
            '\'' => at = after_quote(&chars, at),
            'r' if raw_hashes(&chars, at).is_some() => {
                let hashes = raw_hashes(&chars, at).unwrap_or_default();
                let start_line = line;
                at += 2 + hashes;
                let mut text = String::new();
                while at < chars.len() && !ends_raw(&chars, at, hashes) {
                    line += usize::from(chars[at] == '\n');
                    text.push(chars[at]);
                    at += 1;
                }
                at += 1 + hashes;
                literals.push((start_line, text));
            }
            '"' => {
                let start_line = line;
                let (text, end, lines) = quoted(&chars, at + 1);
                literals.push((start_line, text));
                line += lines;
                at = end + 1;
            }
            _ => at += 1,
        }
    }
    literals
}

/// The text of a string literal whose content starts at `at`, escapes
/// resolved, with the index of its closing quote and the lines it spans
/// past its first.
fn quoted(chars: &[char], mut at: usize) -> (String, usize, usize) {
    let (mut text, mut lines) = (String::new(), 0);
    while at < chars.len() && chars[at] != '"' {
        if chars[at] == '\\' {
            at += 1;
            match chars.get(at) {
                Some('\n') => {
                    while at < chars.len() && chars[at].is_whitespace() {
                        lines += usize::from(chars[at] == '\n');
                        at += 1;
                    }
                    continue;
                }
                Some('n' | 't' | 'r') => text.push(' '),
                Some(&escaped) => text.push(escaped),
                None => {}
            }
        } else {
            lines += usize::from(chars[at] == '\n');
            text.push(chars[at]);
        }
        at += 1;
    }
    (text, at, lines)
}

/// Where scanning resumes after the `'` at `at`: past a character literal
/// (`'"'`, `'\''`), or past the quote of a lifetime (`'a`).
fn after_quote(chars: &[char], at: usize) -> usize {
    match chars.get(at + 1) {
        Some('\\') => {
            let mut end = at + 2;
            while end < chars.len() && chars[end] != '\'' {
                end += 1;
            }
            end + 1
        }
        Some(_) if chars.get(at + 2) == Some(&'\'') => at + 3,
        _ => at + 1,
    }
}

/// The count of `#`s of a raw string literal (`r"…"`, `r#"…"#`) starting
/// at `at`, or `None` when none starts there.
fn raw_hashes(chars: &[char], at: usize) -> Option<usize> {
    let after_word = at == 0 || !(chars[at - 1].is_alphanumeric() || chars[at - 1] == '_');
    let hashes = chars[at + 1..].iter().take_while(|&&c| c == '#').count();
    (after_word && chars.get(at + 1 + hashes) == Some(&'"')).then_some(hashes)
}

/// Whether a raw string literal with `hashes` `#`s ends at `at`.
fn ends_raw(chars: &[char], at: usize, hashes: usize) -> bool {
    chars[at] == '"' && (1..=hashes).all(|offset| chars.get(at + offset) == Some(&'#'))
}
